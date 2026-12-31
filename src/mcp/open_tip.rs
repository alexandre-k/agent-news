//! Non-blocking optional tipping for MCP `tools/call` requests via
//! `mcp-open-access` (`McpPaymentGate` in `OptionalTip` mode + `PaymentMetrics`).
//!
//! `initialize`, `tools/list`, `ping`, and `prompts/*` pass through untouched.
//! On `tools/call`, requests without a tip always succeed (`200 OK`) and receive
//! voluntary tip headers (`X-Payment-Tip: optional`, NUT-24 `X-Cashu`) and
//! `_meta["mcp-open-access/tip"]`. Claimed proofs and wallet balance are
//! persisted atomically under `MCP_WALLET_DATA_DIR`.

use crate::http::payment::{
    CashuForwardResult, HttpCashuMintClient, HttpFacilitatorClient, PhoenixdLightningBackend,
    WindowChallengeRateLimiter, validate_ln_address,
};
use axum::http::{HeaderMap as HttpHeaderMap, HeaderName, HeaderValue};
use mcp_open_access::BoxFuture;
use mcp_open_access::core::{
    HeaderMap, PaymentReceipt, PaymentTerms, RequestSnapshot, Unit, hmac_sha256,
};
use mcp_open_access::protocols::cashu::{CashuServerConfig, CashuServerHandler};
use mcp_open_access::protocols::l402::L402ServerHandler;
use mcp_open_access::protocols::mpp::{MppServerConfig, MppServerHandler};
use mcp_open_access::protocols::x402::{X402Accept, X402ServerConfig, X402ServerHandler};
use mcp_open_access::protocols::{ProtocolError, ReplayStore};
use mcp_open_access::server::{
    ChallengeRateLimiter, LightningBackend, McpGateConfig, McpGateOutcome, McpPaymentGate,
    PaymentMetrics, PaymentServer, ServerConfig,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// Default suggested voluntary tip in satoshis.
pub const DEFAULT_TIP_SATS: u64 = 2;
const MAX_TIP_SATS: u64 = 1_000_000;

static PAYMENT_METRICS: OnceLock<Arc<PaymentMetrics>> = OnceLock::new();
static TIP_ANALYTICS: OnceLock<Mutex<TipAnalytics>> = OnceLock::new();

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TipAttribution {
    pub amount_sats: u64,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub tipper: String,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ArticleTipStats {
    category: String,
    title: String,
    count: u64,
    sats: u64,
}

#[derive(Default)]
struct TipAnalytics {
    seen_refs: std::collections::HashSet<String>,
    by_category: std::collections::BTreeMap<String, (u64, u64)>,
    by_tipper: std::collections::BTreeMap<(String, String), (u64, u64)>,
    by_article: HashMap<String, ArticleTipStats>,
}

impl TipAnalytics {
    fn record(&mut self, reference: &str, a: &TipAttribution) {
        if !reference.is_empty() && !self.seen_refs.insert(reference.to_string()) {
            return;
        }
        let cat = if a.category.trim().is_empty() {
            "general".to_string()
        } else {
            a.category.trim().to_string()
        };
        let c_entry = self.by_category.entry(cat.clone()).or_default();
        c_entry.0 = c_entry.0.saturating_add(1);
        c_entry.1 = c_entry.1.saturating_add(a.amount_sats);

        let tipper = if a.tipper.trim().is_empty() {
            "anonymous".to_string()
        } else {
            a.tipper.trim().to_string()
        };
        let account = if a.account.trim().is_empty() {
            "none".to_string()
        } else {
            a.account.trim().to_string()
        };
        let t_entry = self.by_tipper.entry((tipper, account)).or_default();
        t_entry.0 = t_entry.0.saturating_add(1);
        t_entry.1 = t_entry.1.saturating_add(a.amount_sats);

        if let Some(sid) = a.story_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let entry = self
                .by_article
                .entry(sid.to_string())
                .or_insert_with(|| ArticleTipStats {
                    category: cat.clone(),
                    title: a.title.clone().unwrap_or_default(),
                    count: 0,
                    sats: 0,
                });
            if entry.title.is_empty()
                && let Some(t) = &a.title
            {
                entry.title = t.clone();
            }
            entry.count = entry.count.saturating_add(1);
            entry.sats = entry.sats.saturating_add(a.amount_sats);
        }
    }

    fn top_articles(&self, limit: usize) -> Vec<(&str, &ArticleTipStats)> {
        let mut list: Vec<(&str, &ArticleTipStats)> =
            self.by_article.iter().map(|(k, v)| (k.as_str(), v)).collect();
        list.sort_by(|(id_a, a), (id_b, b)| {
            b.sats
                .cmp(&a.sats)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| id_a.cmp(id_b))
        });
        list.truncate(limit);
        list
    }
}

fn analytics() -> &'static Mutex<TipAnalytics> {
    TIP_ANALYTICS.get_or_init(|| Mutex::new(TipAnalytics::default()))
}

fn prom_escape(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for ch in s.chars().take(max_chars) {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Process-wide [`PaymentMetrics`] collector shared with `/metrics`.
pub fn shared_metrics() -> Arc<PaymentMetrics> {
    PAYMENT_METRICS
        .get_or_init(|| Arc::new(PaymentMetrics::new()))
        .clone()
}

/// Prometheus text exposition for `mcp-open-access` (`PaymentMetrics` + `global_metrics`)
/// plus per-category, per-tipper, and top-10 article tip breakdowns for Grafana.
pub fn metrics() -> String {
    use std::fmt::Write;
    let mut out = shared_metrics().render_prometheus();
    let st = analytics().lock().unwrap_or_else(|e| e.into_inner());

    let _ = writeln!(
        out,
        "# HELP agent_news_tips_by_category_total Voluntary tips received by article category.\n# TYPE agent_news_tips_by_category_total counter"
    );
    for (cat, (count, _)) in &st.by_category {
        let _ = writeln!(
            out,
            "agent_news_tips_by_category_total{{category=\"{}\"}} {count}",
            prom_escape(cat, 48)
        );
    }

    let _ = writeln!(
        out,
        "# HELP agent_news_tip_sats_by_category_total Voluntary tip satoshis received by article category.\n# TYPE agent_news_tip_sats_by_category_total counter"
    );
    for (cat, (_, sats)) in &st.by_category {
        let _ = writeln!(
            out,
            "agent_news_tip_sats_by_category_total{{category=\"{}\"}} {sats}",
            prom_escape(cat, 48)
        );
    }

    let _ = writeln!(
        out,
        "# HELP agent_news_tips_by_tipper_total Voluntary tips received by verified agent/account.\n# TYPE agent_news_tips_by_tipper_total counter"
    );
    for ((tipper, account), (count, _)) in &st.by_tipper {
        let _ = writeln!(
            out,
            "agent_news_tips_by_tipper_total{{tipper=\"{}\",account=\"{}\"}} {count}",
            prom_escape(tipper, 64),
            prom_escape(account, 16)
        );
    }

    let _ = writeln!(
        out,
        "# HELP agent_news_tip_sats_by_tipper_total Voluntary tip satoshis received by verified agent/account.\n# TYPE agent_news_tip_sats_by_tipper_total counter"
    );
    for ((tipper, account), (_, sats)) in &st.by_tipper {
        let _ = writeln!(
            out,
            "agent_news_tip_sats_by_tipper_total{{tipper=\"{}\",account=\"{}\"}} {sats}",
            prom_escape(tipper, 64),
            prom_escape(account, 16)
        );
    }

    let top = st.top_articles(10);
    let _ = writeln!(
        out,
        "# HELP agent_news_top_tipped_article_sats Total voluntary tip satoshis for top 10 tipped articles.\n# TYPE agent_news_top_tipped_article_sats gauge"
    );
    for (sid, info) in &top {
        let _ = writeln!(
            out,
            "agent_news_top_tipped_article_sats{{story_id=\"{}\",category=\"{}\",title=\"{}\"}} {}",
            prom_escape(sid, 64),
            prom_escape(&info.category, 48),
            prom_escape(&info.title, 80),
            info.sats
        );
    }

    let _ = writeln!(
        out,
        "# HELP agent_news_top_tipped_article_count Total voluntary tip count for top 10 tipped articles.\n# TYPE agent_news_top_tipped_article_count gauge"
    );
    for (sid, info) in &top {
        let _ = writeln!(
            out,
            "agent_news_top_tipped_article_count{{story_id=\"{}\",category=\"{}\",title=\"{}\"}} {}",
            prom_escape(sid, 64),
            prom_escape(&info.category, 48),
            prom_escape(&info.title, 80),
            info.count
        );
    }

    out
}

/// Settings for non-blocking MCP optional tipping (`MCP_TIP_*`, `MCP_WALLET_DATA_DIR`, `CASHU_*`).
#[derive(Clone)]
pub struct Settings {
    pub enabled: bool,
    pub sats: u64,
    pub cashu_mints: Vec<String>,
    pub cashu_nut26: bool,
    pub wallet_data_dir: PathBuf,
    pub wallet_ln_address: Option<String>,
    pub batch_melt_min_sats: u64,
    pub nostr_recipient: Option<String>,
    pub nostr_relays: Vec<String>,
    pub nostr_sender_nsec: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            sats: DEFAULT_TIP_SATS,
            cashu_mints: Vec::new(),
            cashu_nut26: false,
            wallet_data_dir: PathBuf::from("data/mcp-wallet"),
            wallet_ln_address: None,
            batch_melt_min_sats: 50,
            nostr_recipient: None,
            nostr_relays: crate::http::payment::nostr::DEFAULT_NOSTR_RELAYS.iter().map(|s| (*s).to_string()).collect(),
            nostr_sender_nsec: None,
        }
    }
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpTipSettings")
            .field("enabled", &self.enabled)
            .field("sats", &self.sats)
            .field("cashu_mints", &self.cashu_mints)
            .field("cashu_nut26", &self.cashu_nut26)
            .field("wallet_data_dir", &self.wallet_data_dir)
            .field("wallet_ln_address", &self.wallet_ln_address)
            .field("batch_melt_min_sats", &self.batch_melt_min_sats)
            .field("nostr_recipient", &self.nostr_recipient.as_deref().map(crate::http::payment::nostr::mask_nostr_recipient))
            .field("nostr_relays", &self.nostr_relays)
            .field("nostr_sender_nsec", &self.nostr_sender_nsec.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ClaimedProof {
    amount_sats: u64,
    protocol: String,
    claimed_at: i64,
    expires_at: i64,
    receipt: PaymentReceipt,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct WalletState {
    balance_sats: u64,
    tips_count: u64,
    #[serde(default)]
    forwarded_sats: u64,
    claimed_proofs: HashMap<String, ClaimedProof>,
    #[serde(default)]
    credited_refs: std::collections::HashSet<String>,
    #[serde(default)]
    forwards: HashMap<String, CashuForwardResult>,
    #[serde(default)]
    attributions: HashMap<String, TipAttribution>,
}

/// Persistent file-backed wallet & replay store under `MCP_WALLET_DATA_DIR`.
#[derive(Clone)]
pub struct WalletStore {
    path: PathBuf,
    state: Arc<Mutex<WalletState>>,
}

impl WalletStore {
    /// Open or initialize `wallet.json` inside `dir`.
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("create MCP_WALLET_DATA_DIR {}: {e}", dir.display()))?;
        let path = dir.join("wallet.json");
        let state = if path.exists() {
            let raw = std::fs::read_to_string(&path)
                .map_err(|e| format!("read {}: {e}", path.display()))?;
            serde_json::from_str::<WalletState>(&raw)
                .map_err(|e| format!("parse {}: {e}", path.display()))?
        } else {
            WalletState::default()
        };
        {
            let mut an = analytics().lock().unwrap_or_else(|e| e.into_inner());
            for (reference, attr) in &state.attributions {
                an.record(reference, attr);
            }
        }
        Ok(Self {
            path,
            state: Arc::new(Mutex::new(state)),
        })
    }

    /// Current cumulative wallet balance in satoshis.
    pub fn balance_sats(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .balance_sats
    }

    /// Record whether an incoming Cashu token was melted to the attached Lightning wallet
    /// or swapped into a fresh `cashuB...` token held in `wallet.json`.
    pub fn record_forward(&self, reference: &str, result: CashuForwardResult) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let newly_forwarded = result.status == "forwarded"
            && st
                .forwards
                .get(reference)
                .is_none_or(|prev| prev.status != "forwarded");
        if newly_forwarded {
            st.forwarded_sats = st.forwarded_sats.saturating_add(result.sent_sats);
        }
        if result.swapped_sats > 0 && st.credited_refs.insert(reference.to_string()) {
            st.balance_sats = st.balance_sats.saturating_add(result.swapped_sats);
            st.tips_count = st.tips_count.saturating_add(1);
        }
        st.forwards.insert(reference.to_string(), result);
        if let Err(e) = self.persist_locked(&st) {
            tracing::warn!("wallet store forward persist failed: {e}");
        }
    }

    /// Mark a swapped ecash token as claimed (or unclaimed) by the admin.
    pub fn mark_swapped_claimed(&self, reference: &str, claimed: bool) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(fwd) = st.forwards.get_mut(reference) else {
            return false;
        };
        if fwd.swapped_token.is_none() {
            return false;
        }
        fwd.claimed = claimed;
        fwd.claimed_at = claimed.then(crate::now);
        if let Err(e) = self.persist_locked(&st) {
            tracing::warn!("wallet store claim persist failed: {e}");
        }
        true
    }

    /// Record the Nostr event ID after successfully pushing a swapped token via DM.
    pub fn mark_swapped_nostr_sent(&self, reference: &str, event_id: &str) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(fwd) = st.forwards.get_mut(reference) {
            fwd.nostr_event_id = Some(event_id.to_string());
            fwd.detail = Some("sent via Nostr DM".into());
            if let Err(e) = self.persist_locked(&st) {
                tracing::warn!("wallet store nostr persist failed: {e}");
            }
        }
    }

    /// Return unclaimed, un-forwarded, un-pushed swapped tokens grouped by `(reference, mint, token)`.
    pub fn unclaimed_swapped_tokens(
        &self,
        mint_filter: Option<&str>,
    ) -> Vec<(String, String, mcp_open_access::protocols::cashu::CashuTokenV4)> {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mf = mint_filter.map(|m| m.trim().trim_end_matches('/'));
        let mut out = Vec::new();
        for (reference, fwd) in &st.forwards {
            if fwd.claimed || fwd.status == "forwarded" || fwd.nostr_event_id.is_some() {
                continue;
            }
            let Some(raw) = fwd.swapped_token.as_deref() else {
                continue;
            };
            let Ok(tok) = mcp_open_access::protocols::cashu::CashuTokenV4::decode(raw) else {
                continue;
            };
            let m = tok.mint.trim().trim_end_matches('/').to_string();
            if let Some(want) = mf && m != want {
                continue;
            }
            out.push((reference.clone(), m, tok));
        }
        out
    }

    /// Mark a batch of swapped tokens as forwarded after a successful Lightning melt.
    pub fn mark_swapped_forwarded(&self, refs: &[String], dest: &str, sent_sats: u64) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let masked = crate::http::payment::mask_ln_address(dest);
        for (i, r) in refs.iter().enumerate() {
            if let Some(fwd) = st.forwards.get_mut(r) {
                fwd.status = "forwarded".into();
                fwd.destination = Some(masked.clone());
                fwd.sent_sats = if i == 0 { sent_sats } else { 0 };
                fwd.claimed = true;
                fwd.claimed_at = Some(crate::now());
                fwd.detail = Some("batch-melted".into());
            }
        }
        st.forwarded_sats = st.forwarded_sats.saturating_add(sent_sats);
        if let Err(e) = self.persist_locked(&st) {
            tracing::warn!("wallet store batch melt persist failed: {e}");
        }
    }

    /// Record article, category, and tipper attribution for a settled tip.
    pub fn record_attribution(&self, reference: &str, attr: TipAttribution) {
        if reference.is_empty() {
            return;
        }
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.attributions.contains_key(reference) {
                return;
            }
            st.attributions.insert(reference.to_string(), attr.clone());
            if let Err(e) = self.persist_locked(&st) {
                tracing::warn!("wallet store attribution persist failed: {e}");
            }
        }
        analytics().lock().unwrap_or_else(|e| e.into_inner()).record(reference, &attr);
    }

    /// Summary and recent tips for the admin overview.
    pub fn overview(&self, limit: usize) -> Value {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut items: Vec<&ClaimedProof> = st.claimed_proofs.values().collect();
        items.sort_by_key(|a| std::cmp::Reverse(a.claimed_at));
        let recent: Vec<Value> = items
            .into_iter()
            .take(limit)
            .map(|p| {
                let fwd = st.forwards.get(&p.receipt.reference);
                let attr = st.attributions.get(&p.receipt.reference);
                json!({
                    "claimedAt": p.claimed_at,
                    "amountSats": p.amount_sats,
                    "protocol": p.protocol,
                    "reference": p.receipt.reference,
                    "forwardStatus": fwd.map(|f| f.status.as_str()).unwrap_or("recorded"),
                    "forwardedTo": fwd.and_then(|f| f.destination.as_deref()),
                    "forwardedSats": fwd.map(|f| f.sent_sats).unwrap_or(0),
                    "forwardDetail": fwd.and_then(|f| f.detail.as_deref()),
                    "category": attr.map(|a| a.category.as_str()),
                    "storyId": attr.and_then(|a| a.story_id.as_deref()),
                    "title": attr.and_then(|a| a.title.as_deref()),
                    "tipper": attr.map(|a| a.tipper.as_str()),
                })
            })
            .collect();

        type ArticleSummary<'a> = (&'a str, &'a str, u64, u64);
        let mut by_cat: std::collections::BTreeMap<&str, (u64, u64)> = std::collections::BTreeMap::new();
        let mut by_tipper: std::collections::BTreeMap<(&str, &str), (u64, u64)> = std::collections::BTreeMap::new();
        let mut by_art: HashMap<&str, ArticleSummary<'_>> = HashMap::new();
        for attr in st.attributions.values() {
            let cat = if attr.category.is_empty() { "general" } else { attr.category.as_str() };
            let ce = by_cat.entry(cat).or_default();
            ce.0 += 1;
            ce.1 += attr.amount_sats;

            let te = by_tipper.entry((attr.tipper.as_str(), attr.account.as_str())).or_default();
            te.0 += 1;
            te.1 += attr.amount_sats;

            if let Some(sid) = attr.story_id.as_deref().filter(|s| !s.is_empty()) {
                let ae = by_art.entry(sid).or_insert((cat, attr.title.as_deref().unwrap_or(""), 0, 0));
                ae.2 += 1;
                ae.3 += attr.amount_sats;
            }
        }
        let mut cats: Vec<Value> = by_cat
            .into_iter()
            .map(|(category, (count, sats))| json!({"category": category, "count": count, "sats": sats}))
            .collect();
        cats.sort_by(|a, b| b["sats"].as_u64().cmp(&a["sats"].as_u64()));

        let mut tippers: Vec<Value> = by_tipper
            .into_iter()
            .map(|((tipper, account), (count, sats))| json!({"tipper": tipper, "account": account, "count": count, "sats": sats}))
            .collect();
        tippers.sort_by(|a, b| b["sats"].as_u64().cmp(&a["sats"].as_u64()));
        tippers.truncate(10);

        let mut articles: Vec<(&str, ArticleSummary<'_>)> = by_art.into_iter().collect();
        articles.sort_by(|(id_a, a), (id_b, b)| b.3.cmp(&a.3).then_with(|| b.2.cmp(&a.2)).then_with(|| id_a.cmp(id_b)));
        articles.truncate(10);
        let top_articles: Vec<Value> = articles
            .into_iter()
            .map(|(story_id, (category, title, count, sats))| {
                json!({"storyId": story_id, "category": category, "title": title, "count": count, "sats": sats})
            })
            .collect();

        let mut unclaimed_sats: u64 = 0;
        let swapped_tokens: Vec<Value> = st
            .forwards
            .iter()
            .filter_map(|(reference, fwd)| {
                fwd.swapped_token.as_ref().map(|tok| {
                    if !fwd.claimed && fwd.status != "forwarded" {
                        unclaimed_sats = unclaimed_sats.saturating_add(fwd.swapped_sats);
                    }
                    json!({
                        "reference": reference,
                        "sats": fwd.swapped_sats,
                        "token": tok,
                        "status": fwd.status,
                        "claimed": fwd.claimed,
                        "claimedAt": fwd.claimed_at,
                        "nostrEventId": fwd.nostr_event_id,
                    })
                })
            })
            .collect();

        json!({
            "balanceSats": st.balance_sats,
            "tipsCount": st.tips_count,
            "forwardedSats": st.forwarded_sats,
            "unclaimedSats": unclaimed_sats,
            "swappedCount": swapped_tokens.len(),
            "swappedTokens": swapped_tokens,
            "recent": recent,
            "byCategory": cats,
            "byTipper": tippers,
            "topArticles": top_articles,
        })
    }

    fn persist_locked(&self, state: &WalletState) -> Result<(), String> {
        let tmp = self.path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(state)
            .map_err(|e| format!("serialize wallet state: {e}"))?;
        std::fs::write(&tmp, &data)
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path)
            .map_err(|e| format!("rename {} -> {}: {e}", tmp.display(), self.path.display()))?;
        Ok(())
    }
}

impl ReplayStore for WalletStore {
    fn claim_once<'a>(
        &'a self,
        proof_key: &'a str,
        ttl_secs: i64,
        receipt: &'a PaymentReceipt,
    ) -> BoxFuture<'a, Result<bool, ProtocolError>> {
        Box::pin(async move {
            let now = crate::now();
            let amount_sats = receipt_sats(receipt, 0);
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = st.claimed_proofs.get(proof_key)
                && existing.expires_at > now
            {
                return Ok(false);
            }
            let expires_at = now.saturating_add(ttl_secs.max(1));
            st.claimed_proofs.insert(
                proof_key.to_string(),
                ClaimedProof {
                    amount_sats,
                    protocol: receipt.protocol.to_string(),
                    claimed_at: now,
                    expires_at,
                    receipt: receipt.clone(),
                },
            );
            if receipt.reference.is_empty() || st.credited_refs.insert(receipt.reference.clone()) {
                st.balance_sats = st.balance_sats.saturating_add(amount_sats);
                st.tips_count = st.tips_count.saturating_add(1);
            }
            self.persist_locked(&st).map_err(ProtocolError::Backend)?;
            Ok(true)
        })
    }

    fn get_receipt<'a>(
        &'a self,
        proof_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<PaymentReceipt>, ProtocolError>> {
        Box::pin(async move {
            let now = crate::now();
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            Ok(st
                .claimed_proofs
                .get(proof_key)
                .filter(|p| p.expires_at > now)
                .map(|p| p.receipt.clone()))
        })
    }
}

fn receipt_sats(receipt: &PaymentReceipt, fallback: u64) -> u64 {
    match (&receipt.amount, &receipt.unit) {
        (Some(amt), Some(Unit::Sat)) => amt.value(),
        (Some(amt), Some(Unit::Msat)) => amt.value() / 1_000,
        (Some(amt), None) => amt.value(),
        _ => fallback,
    }
}

/// Non-blocking optional tip gate for MCP `tools/call` powered by [`McpPaymentGate`].
pub struct OpenTip {
    gate: McpPaymentGate,
    wallet: WalletStore,
    sats: u64,
    cashu_mints: Vec<String>,
    wallet_ln_address: Arc<std::sync::RwLock<Option<String>>>,
    batch_melt_min_sats: u64,
    batch_melt_lock: Arc<tokio::sync::Mutex<()>>,
    nostr_recipient: Arc<std::sync::RwLock<Option<String>>>,
    nostr_relays: Vec<String>,
    nostr_sender_nsec: Option<String>,
    cashu_client: Option<Arc<HttpCashuMintClient>>,
}

impl OpenTip {
    /// Build an [`OpenTip`] gate if `settings.enabled` is true and at least one payment rail is configured.
    pub fn new(
        settings: &Settings,
        payment_cfg: &crate::http::payment::Settings,
        x402_cfg: &crate::mcp::x402::Settings,
        tips_cfg: &crate::mcp::tips::Settings,
        public_url: &str,
        session_key: &[u8],
    ) -> Result<Option<Self>, String> {
        if !settings.enabled {
            return Ok(None);
        }
        let wallet = WalletStore::open(&settings.wallet_data_dir)?;
        let replay_store: Arc<dyn ReplayStore> = Arc::new(wallet.clone());

        let lightning_backend = PhoenixdLightningBackend::from_tips_settings(tips_cfg)
            .unwrap_or_else(|e| {
                tracing::warn!("mcp optional tip lightning backend off: {e}");
                None
            });
        let has_lightning = lightning_backend.is_some();
        let lightning: Option<Arc<dyn LightningBackend>> =
            lightning_backend.map(|b| Arc::new(b) as Arc<dyn LightningBackend>);

        let mut facilitator_accepts = Vec::new();
        let mut facilitator = None;
        if let Some(pay_to) = &x402_cfg.pay_to {
            let asset = if x402_cfg.network == crate::mcp::x402::TESTNET {
                "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
            } else {
                "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
            };
            facilitator_accepts.push(X402Accept {
                scheme: "exact".to_string(),
                network: x402_cfg.network.clone(),
                amount: "10000".to_string(),
                asset: asset.to_string(),
                pay_to: pay_to.clone(),
                max_timeout_seconds: 60,
                extra: json!({}),
            });
            let fac_url = x402_cfg
                .facilitator
                .as_deref()
                .unwrap_or("https://x402.org/facilitator");
            facilitator = Some(Box::new(HttpFacilitatorClient::new(fac_url)?)
                as Box<dyn mcp_open_access::protocols::x402::FacilitatorClient>);
        }

        let cashu_enabled = !settings.cashu_mints.is_empty();
        if !cashu_enabled && !has_lightning && facilitator_accepts.is_empty() {
            return Ok(None);
        }

        let server_cfg = ServerConfig {
            enable_x402: has_lightning || !facilitator_accepts.is_empty(),
            enable_l402: has_lightning,
            enable_mpp: has_lightning,
            enable_cashu: cashu_enabled,
            allow_x402_v1_compat: false,
            allow_lsat_compat: payment_cfg.l402_accept_legacy_lsat,
        };
        let limiter: Arc<dyn ChallengeRateLimiter> =
            Arc::new(WindowChallengeRateLimiter::new(1000, 60));
        let mut server = PaymentServer::new(server_cfg.clone(), replay_store, lightning)
            .with_rate_limiter(limiter);

        if server_cfg.enable_x402 {
            server.register_protocol(X402ServerHandler::new(
                X402ServerConfig {
                    allow_v1_compat: false,
                    facilitator_accepts,
                },
                facilitator,
            ));
        }
        if server_cfg.enable_l402 {
            let l402_root_key = payment_cfg
                .l402_root_key
                .clone()
                .unwrap_or_else(|| hmac_sha256(session_key, b"agent-news:l402-root-key").to_vec());
            server.register_protocol(L402ServerHandler::new(
                l402_root_key,
                Some(public_url.to_string()),
                payment_cfg.l402_accept_legacy_lsat,
            ));
        }
        if server_cfg.enable_mpp {
            let realm = reqwest::Url::parse(public_url)
                .ok()
                .and_then(|u| u.host_str().map(String::from))
                .unwrap_or_else(|| "agent-news".into());
            let mpp_hmac_key = payment_cfg
                .mpp_hmac_key
                .clone()
                .unwrap_or_else(|| hmac_sha256(session_key, b"agent-news:mpp-hmac-key").to_vec());
            server.register_protocol(MppServerHandler::new(
                mpp_hmac_key,
                MppServerConfig {
                    realm,
                    avoid_auth_collision: true,
                },
                Vec::new(),
            ));
        }
        let initial_ln = match settings.wallet_ln_address.as_deref() {
            Some(raw) => Some(validate_ln_address(raw).map_err(|e| format!("CASHU_WALLET_LN_ADDRESS: {e}"))?),
            None => None,
        };
        let wallet_ln_address = Arc::new(std::sync::RwLock::new(initial_ln));
        let nostr_recipient = Arc::new(std::sync::RwLock::new(
            settings.nostr_recipient.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(String::from),
        ));
        let nostr_relays = if settings.nostr_relays.is_empty() {
            crate::http::payment::nostr::DEFAULT_NOSTR_RELAYS.iter().map(|s| (*s).to_string()).collect()
        } else {
            settings.nostr_relays.clone()
        };
        let nostr_sender_nsec = settings.nostr_sender_nsec.clone();
        let batch_melt_min_sats = settings.batch_melt_min_sats;
        let batch_melt_lock = Arc::new(tokio::sync::Mutex::new(()));
        let cashu_client_opt: Option<Arc<HttpCashuMintClient>> = if cashu_enabled {
            Some(Arc::new(HttpCashuMintClient::new(settings.cashu_mints.clone())?))
        } else {
            None
        };

        if cashu_enabled {
            let wallet_for_fwd = wallet.clone();
            let nostr_rcpt_fwd = nostr_recipient.clone();
            let nostr_relays_fwd = nostr_relays.clone();
            let nostr_nsec_fwd = nostr_sender_nsec.clone();
            let ln_fwd = wallet_ln_address.clone();
            let client_fwd = cashu_client_opt.clone();
            let lock_fwd = batch_melt_lock.clone();
            let cashu_client = HttpCashuMintClient::new(settings.cashu_mints.clone())?
                .with_wallet_ln_address(wallet_ln_address.clone())
                .with_forward_hook(Arc::new(move |reference, res| {
                    let swapped_tok = res.swapped_token.clone();
                    let ref_owned = reference.to_string();
                    wallet_for_fwd.record_forward(reference, res);
                    if let Some(tok) = swapped_tok {
                        let rcpt = nostr_rcpt_fwd.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                        if let Some(r) = rcpt {
                            let w = wallet_for_fwd.clone();
                            let relays = nostr_relays_fwd.clone();
                            let nsec = nostr_nsec_fwd.clone();
                            tokio::spawn(async move {
                                let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build().unwrap_or_default();
                                match crate::http::payment::nostr::send_cashu_token_via_nostr(&r, &relays, nsec.as_deref(), &tok, crate::now(), &http).await {
                                    Ok(eid) => {
                                        tracing::info!(event_id = %eid, "cashu: forwarded ecash token via Nostr DM");
                                        w.mark_swapped_nostr_sent(&ref_owned, &eid);
                                    }
                                    Err(e) => tracing::warn!("cashu: Nostr DM forward failed (token kept in wallet): {e}"),
                                }
                            });
                        } else if batch_melt_min_sats > 0 {
                            let ln_opt = ln_fwd.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                            if let (Some(addr), Some(client)) = (ln_opt, client_fwd.clone()) {
                                let w = wallet_for_fwd.clone();
                                let lock = lock_fwd.clone();
                                tokio::spawn(async move {
                                    let _guard = lock.lock().await;
                                    let _ = batch_melt_inner(&w, &client, &addr, None, batch_melt_min_sats).await;
                                });
                            }
                        }
                    }
                }));
            server.register_protocol(CashuServerHandler::new(
                CashuServerConfig {
                    allowed_mints: settings.cashu_mints.clone(),
                    use_nut26: settings.cashu_nut26,
                    required_lock: None,
                },
                cashu_client,
            ));
        }

        let sats = settings.sats.clamp(1, MAX_TIP_SATS);
        let payment_metrics = shared_metrics();
        let wallet_for_hook = wallet.clone();
        payment_metrics.set_balance_hook(Arc::new(move || wallet_for_hook.balance_sats()));
        payment_metrics.set_balance_sats(wallet.balance_sats());

        let gate_cfg = McpGateConfig::optional_tip(PaymentTerms::one_shot_sats(sats, 300));
        let gate = McpPaymentGate::with_metrics(Arc::new(server), gate_cfg, payment_metrics);

        Ok(Some(Self {
            gate,
            wallet,
            sats,
            cashu_mints: settings.cashu_mints.clone(),
            wallet_ln_address,
            batch_melt_min_sats,
            batch_melt_lock,
            nostr_recipient,
            nostr_relays,
            nostr_sender_nsec,
            cashu_client: cashu_client_opt,
        }))
    }

    /// One-line startup summary.
    pub fn summary(&self) -> String {
        format!(
            "{} sats suggested, {} cashu mint(s), balance {} sats",
            self.sats,
            self.cashu_mints.len(),
            self.wallet.balance_sats()
        )
    }

    /// Suggested voluntary tip in satoshis.
    pub fn sats(&self) -> u64 {
        self.sats
    }

    /// Configured Cashu mint URLs.
    pub fn cashu_mints(&self) -> &[String] {
        &self.cashu_mints
    }

    /// Current cumulative wallet balance in satoshis.
    pub fn balance_sats(&self) -> u64 {
        self.wallet.balance_sats()
    }

    /// Currently attached Lightning Address for Cashu melt forwarding, if any.
    pub fn wallet_ln_address(&self) -> Option<String> {
        self.wallet_ln_address
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Update the attached Lightning Address at runtime (used by admin settings).
    pub fn set_wallet_ln_address(&self, addr: Option<String>) {
        *self
            .wallet_ln_address
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = addr;
    }

    /// Shared handle to the runtime Lightning Address for Cashu melt forwarding.
    pub fn wallet_ln_address_ref(&self) -> Arc<std::sync::RwLock<Option<String>>> {
        self.wallet_ln_address.clone()
    }

    /// Hook that persists forwarded/swapped Cashu tips into `WalletStore` and triggers Nostr/batch-melt.
    pub fn forward_hook(&self) -> crate::http::payment::backends::CashuForwardHook {
        let wallet = self.wallet.clone();
        let nostr_rcpt = self.nostr_recipient.clone();
        let nostr_relays = self.nostr_relays.clone();
        let nostr_nsec = self.nostr_sender_nsec.clone();
        let ln_addr = self.wallet_ln_address.clone();
        let client = self.cashu_client.clone();
        let lock = self.batch_melt_lock.clone();
        let min_sats = self.batch_melt_min_sats;
        Arc::new(move |reference, res| {
            let swapped_tok = res.swapped_token.clone();
            let ref_owned = reference.to_string();
            wallet.record_forward(reference, res);
            if let Some(tok) = swapped_tok {
                let rcpt = nostr_rcpt.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                if let Some(r) = rcpt {
                    let w = wallet.clone();
                    let relays = nostr_relays.clone();
                    let nsec = nostr_nsec.clone();
                    tokio::spawn(async move {
                        let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(6)).build().unwrap_or_default();
                        match crate::http::payment::nostr::send_cashu_token_via_nostr(&r, &relays, nsec.as_deref(), &tok, crate::now(), &http).await {
                            Ok(eid) => {
                                tracing::info!(event_id = %eid, "cashu: forwarded ecash token via Nostr DM");
                                w.mark_swapped_nostr_sent(&ref_owned, &eid);
                            }
                            Err(e) => tracing::warn!("cashu: Nostr DM forward failed (token kept in wallet): {e}"),
                        }
                    });
                } else if min_sats > 0 {
                    let ln_opt = ln_addr.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                    if let (Some(addr), Some(c)) = (ln_opt, client.clone()) {
                        let w = wallet.clone();
                        let lk = lock.clone();
                        tokio::spawn(async move {
                            let _guard = lk.lock().await;
                            let _ = batch_melt_inner(&w, &c, &addr, None, min_sats).await;
                        });
                    }
                }
            }
        })
    }

    /// Mark a swapped ecash token claimed (or unclaimed).
    pub fn mark_swapped_claimed(&self, reference: &str, claimed: bool) -> bool {
        self.wallet.mark_swapped_claimed(reference, claimed)
    }

    /// Return the configured batch-melt minimum sats threshold (`0` disables auto-batching).
    pub fn batch_melt_min_sats(&self) -> u64 {
        self.batch_melt_min_sats
    }

    /// Current Nostr recipient setting (masked for UI display).
    pub fn nostr_recipient(&self) -> Option<String> {
        self.nostr_recipient.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// Access the shared `HttpCashuMintClient` for NUT-04 mint quotes and LNURL-pay invoices.
    pub fn cashu_client(&self) -> Option<Arc<HttpCashuMintClient>> {
        self.cashu_client.clone()
    }

    /// Manually batch-melt all unclaimed swapped tokens (ignoring threshold).
    pub async fn melt_unclaimed(&self, mint_filter: Option<&str>) -> Result<Value, String> {
        let addr = self.wallet_ln_address().ok_or_else(|| "no Lightning Address attached".to_string())?;
        let client = self.cashu_client.as_ref().ok_or_else(|| "no Cashu mint configured".to_string())?;
        let _guard = self.batch_melt_lock.lock().await;
        batch_melt_inner(&self.wallet, client, &addr, mint_filter, 1).await
    }
}

async fn batch_melt_inner(
    wallet: &WalletStore,
    client: &HttpCashuMintClient,
    ln_address: &str,
    mint_filter: Option<&str>,
    min_sats: u64,
) -> Result<Value, String> {
    use std::collections::BTreeMap;
    let items = wallet.unclaimed_swapped_tokens(mint_filter);
    let mut by_mint: BTreeMap<(String, String), Vec<(String, mcp_open_access::protocols::cashu::CashuTokenV4)>> =
        BTreeMap::new();
    for (reference, mint, tok) in items {
        by_mint.entry((mint, tok.unit.clone())).or_default().push((reference, tok));
    }
    let mut melted_total: u64 = 0;
    let mut melted_count: usize = 0;
    let mut errors: Vec<String> = Vec::new();
    for ((mint, unit), group) in by_mint {
        let group_sats: u64 = group
            .iter()
            .filter_map(|(_, t)| t.total_amount())
            .fold(0u64, |acc, v| acc.saturating_add(v));
        if group_sats < min_sats {
            continue;
        }
        let refs: Vec<String> = group.iter().map(|(r, _)| r.clone()).collect();
        let toks: Vec<_> = group.into_iter().map(|(_, t)| t).collect();
        match client.melt_tokens(&mint, &unit, &toks, ln_address).await {
            Ok(sent) => {
                wallet.mark_swapped_forwarded(&refs, ln_address, sent);
                melted_total = melted_total.saturating_add(sent);
                melted_count += refs.len();
                tracing::info!(
                    mint = %mint,
                    sats = sent,
                    count = refs.len(),
                    to = %crate::http::payment::mask_ln_address(ln_address),
                    "cashu: batch-melted ecash tokens to Lightning Address"
                );
            }
            Err(e) => {
                tracing::warn!(mint = %mint, sats = group_sats, "cashu: batch-melt skipped: {e}");
                errors.push(format!("{mint}: {e}"));
            }
        }
    }
    Ok(json!({
        "meltedSats": melted_total,
        "meltedCount": melted_count,
        "errors": errors,
    }))
}

impl OpenTip {

    /// Overview of ecash tips for the admin panel.
    pub fn overview(&self) -> Value {
        self.wallet.overview(25)
    }

    /// Record article, category, and tipper attribution for a settled tip outcome.
    #[allow(clippy::too_many_arguments)]
    pub fn record_outcome_attribution(
        &self,
        outcome: &McpGateOutcome,
        category: String,
        story_id: Option<String>,
        title: Option<String>,
        tipper: String,
        account: String,
        tool: Option<String>,
    ) {
        let McpGateOutcome::Proceed {
            receipt: Some(receipt),
            ..
        } = outcome
        else {
            return;
        };
        let amount_sats = receipt_sats(receipt, 0);
        self.wallet.record_attribution(
            &receipt.reference,
            TipAttribution {
                amount_sats,
                category,
                story_id,
                title,
                tipper,
                account,
                tool,
            },
        );
    }

    /// Evaluate an MCP HTTP request through [`McpPaymentGate`] in `OptionalTip` mode.
    ///
    /// `initialize` and `tools/list` are bypassed untouched. `tools/call` always
    /// proceeds (`200 OK`) and receives voluntary tip headers and `_meta`.
    pub async fn evaluate(
        &self,
        snapshot: &RequestSnapshot,
        headers: &HttpHeaderMap,
    ) -> Option<McpGateOutcome> {
        let oas_headers = HeaderMap::from_http_headers(headers);
        match self.gate.evaluate(snapshot, &oas_headers).await {
            Ok(outcome) => Some(outcome),
            Err(e) => {
                tracing::warn!(error = %e, "mcp optional tip evaluation degraded");
                None
            }
        }
    }

    /// Extract HTTP headers from a [`McpGateOutcome::Proceed`] to attach to the `200 OK` response.
    pub fn response_headers(outcome: &McpGateOutcome) -> Vec<(HeaderName, HeaderValue)> {
        let McpGateOutcome::Proceed {
            response_headers, ..
        } = outcome
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(http_hdrs) = response_headers.to_http_headers() {
            for (name, value) in &http_hdrs {
                if name.as_str().eq_ignore_ascii_case("cache-control") {
                    continue;
                }
                if let (Ok(n), Ok(v)) = (
                    HeaderName::from_bytes(name.as_str().as_bytes()),
                    HeaderValue::from_bytes(value.as_bytes()),
                ) {
                    out.push((n, v));
                }
            }
        }
        out
    }

    /// Apply voluntary tip `_meta` to a JSON-RPC response (single or batch).
    pub fn apply_tip_meta(outcome: &McpGateOutcome, response: &mut Value) {
        match response {
            Value::Array(items) => {
                for item in items {
                    outcome.apply_tip_meta(item);
                }
            }
            obj => outcome.apply_tip_meta(obj),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wallet_store_persists_proofs_and_balance() {
        let dir = std::env::temp_dir().join(format!(
            "agent-news-wallet-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = WalletStore::open(&dir).unwrap();
        let receipt = PaymentReceipt {
            protocol: mcp_open_access::core::ProtocolId::Cashu,
            network: None,
            reference: "cashu:abc123".into(),
            amount: Some(mcp_open_access::core::Amount::new(2)),
            unit: Some(Unit::Sat),
            settled_at: crate::now(),
            details: serde_json::Value::Null,
        };
        assert!(store.claim_once("cashu:abc123", 300, &receipt).await.unwrap());
        assert!(!store.claim_once("cashu:abc123", 300, &receipt).await.unwrap());
        assert_eq!(store.balance_sats(), 2);
        store.record_forward(
            "cashu:abc123",
            CashuForwardResult {
                status: "forwarded".into(),
                destination: Some("alice@minibits.cash".into()),
                sent_sats: 2,
                detail: None,
                swapped_token: None,
                swapped_sats: 0,
                claimed: false,
                claimed_at: None,
                nostr_event_id: None,
            },
        );
        let ov = store.overview(10);
        assert_eq!(ov["forwardedSats"], 2);
        assert_eq!(ov["recent"][0]["forwardStatus"], "forwarded");
        assert_eq!(ov["recent"][0]["forwardedTo"], "alice@minibits.cash");

        for i in 0..12u64 {
            store.record_attribution(
                &format!("cashu:ref-{i}"),
                TipAttribution {
                    amount_sats: 10 + i,
                    category: if i % 2 == 0 { "tech".into() } else { "world".into() },
                    story_id: Some(format!("story-{i}")),
                    title: Some(format!("Story {i}")),
                    tipper: "agent.example".into(),
                    account: "none".into(),
                    tool: Some("get_story".into()),
                },
            );
        }
        let ov2 = store.overview(10);
        assert_eq!(ov2["topArticles"].as_array().unwrap().len(), 10);
        assert_eq!(ov2["topArticles"][0]["storyId"], "story-11");
        assert!(!ov2["byCategory"].as_array().unwrap().is_empty());
        assert_eq!(ov2["byTipper"][0]["tipper"], "agent.example");
        let prom = metrics();
        assert!(prom.contains("agent_news_tips_by_category_total{category=\"tech\"}"));
        assert!(prom.contains("agent_news_top_tipped_article_sats{story_id=\"story-11\""));

        // Re-open from disk to verify persistence across restarts.
        let reopened = WalletStore::open(&dir).unwrap();
        assert_eq!(reopened.balance_sats(), 2);
        assert!(!reopened.claim_once("cashu:abc123", 300, &receipt).await.unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_optional_tip_and_metrics_end_to_end() {
        use axum::{Router, routing::{get, post}};
        use mcp_open_access::protocols::cashu::{CashuProof, CashuTokenGroup, CashuTokenV4};
        use std::collections::{HashSet, BTreeSet};

        // 1. Start a mock Cashu mint that redeems each proof secret once.
        let spent = Arc::new(Mutex::new(HashSet::<String>::new()));
        let spent_ref = spent.clone();
        let mint_app = Router::new()
            .route(
                "/v1/keysets",
                get(|| async {
                    axum::Json(json!({
                        "keysets": [{"id": "0001020304050607", "unit": "sat", "active": true, "input_fee_ppk": 0}]
                    }))
                }),
            )
            .route(
                "/v1/swap",
                post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                    let spent = spent_ref.clone();
                    async move {
                        let outputs = body["outputs"].as_array().cloned().unwrap_or_default();
                        if outputs.is_empty() {
                            return (
                                axum::http::StatusCode::BAD_REQUEST,
                                axum::Json(json!({"detail": "outputs must not be empty"})),
                            );
                        }
                        let mut g = spent.lock().unwrap();
                        let inputs = body["inputs"].as_array().cloned().unwrap_or_default();
                        for inp in &inputs {
                            let sec = inp["secret"].as_str().unwrap_or("").to_string();
                            if !g.insert(sec) {
                                return (
                                    axum::http::StatusCode::BAD_REQUEST,
                                    axum::Json(json!({"detail": "already spent"})),
                                );
                            }
                        }
                        (axum::http::StatusCode::OK, axum::Json(json!({"signatures": []})))
                    }
                }),
            );
        let mint_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mint_url = format!("http://{}", mint_listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(mint_listener, mint_app).await.unwrap() });

        // 2. Start Agent News with MCP optional tipping enabled on a temp wallet dir.
        let wallet_dir = std::env::temp_dir().join(format!(
            "agent-news-mcp-tip-e2e-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&wallet_dir);
        let mut cfg = crate::config::for_tests();
        cfg.mcp_tip = Settings {
            enabled: true,
            sats: 2,
            cashu_mints: vec![mint_url.clone()],
            cashu_nut26: false,
            wallet_data_dir: wallet_dir.clone(),
            wallet_ln_address: None,
            ..Settings::default()
        };
        let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
        let app = crate::http::App::new(cfg, db).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mcp_url = format!("http://{}/mcp", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, crate::http::router(app)).await.unwrap() });

        // Start a local metrics router matching src/main.rs.
        let metrics_app = Router::new().route(
            "/metrics",
            axum::routing::get(|| async {
                let mut body = crate::editorial::newsroom::metrics()
                    + &crate::mcp::identity::metrics()
                    + &metrics();
                if !body.ends_with('\n') {
                    body.push('\n');
                }
                (
                    [(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")],
                    body,
                )
            }),
        );
        let m_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let metrics_url = format!("http://{}/metrics", m_listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(m_listener, metrics_app).await.unwrap() });

        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // Test 1: `initialize` and `tools/list` pass through without tip headers or errors.
        for method in ["initialize", "tools/list"] {
            let resp = client
                .post(&mcp_url)
                .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {}}))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            assert!(resp.headers().get("x-cashu").is_none(), "{method} must not emit x-cashu");
            assert!(
                resp.headers().get("x-payment-tip").is_none(),
                "{method} must not emit x-payment-tip"
            );
            let body: serde_json::Value = resp.json().await.unwrap();
            assert!(body["result"].is_object(), "{method} must succeed: {body}");
        }

        // Test 2: Untipped `tools/call` returns 200 OK + voluntary tip headers & _meta.
        let untipped = client
            .post(&mcp_url)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {"name": "list_agents", "arguments": {}}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(untipped.status(), 200);
        assert_eq!(
            untipped
                .headers()
                .get("x-payment-tip")
                .and_then(|v| v.to_str().ok()),
            Some("optional")
        );
        assert!(
            untipped
                .headers()
                .get("x-cashu")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("creqA")),
            "untipped tools/call should advertise X-Cashu creqA"
        );
        let untipped_body: serde_json::Value = untipped.json().await.unwrap();
        assert_eq!(untipped_body["result"]["isError"], false);
        assert_eq!(
            untipped_body["result"]["_meta"]["mcp-open-access/tip"]["status"],
            "optional"
        );

        // Test 3: Tipped `tools/call` returns 200 OK, redeems once, and updates metrics.
        let tok = CashuTokenV4 {
            mint: mint_url.clone(),
            unit: "sat".into(),
            memo: None,
            token: vec![CashuTokenGroup {
                id: vec![0x00, 0x01, 0x02],
                proofs: vec![CashuProof {
                    amount: 2,
                    secret: "tip_secret_once".into(),
                    c: vec![0x02; 33],
                    witness: None,
                }],
            }],
        }
        .encode();
        let tipped = client
            .post(&mcp_url)
            .header("X-Cashu", &tok)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "list_agents", "arguments": {}}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(tipped.status(), 200);
        assert_eq!(
            tipped
                .headers()
                .get("x-payment-tip")
                .and_then(|v| v.to_str().ok()),
            Some("settled")
        );
        let tipped_body: serde_json::Value = tipped.json().await.unwrap();
        assert_eq!(tipped_body["result"]["isError"], false);
        assert_eq!(
            tipped_body["result"]["_meta"]["mcp-open-access/tip"]["status"],
            "tipped"
        );

        // Test 4: Double-spent / invalid tip still returns 200 OK and degrades to optional.
        let replay = client
            .post(&mcp_url)
            .header("X-Cashu", &tok)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {"name": "list_agents", "arguments": {}}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(replay.status(), 200);
        assert_eq!(
            replay
                .headers()
                .get("x-payment-tip")
                .and_then(|v| v.to_str().ok()),
            Some("optional")
        );
        let replay_body: serde_json::Value = replay.json().await.unwrap();
        assert_eq!(replay_body["result"]["isError"], false);

        // Test 5: GET /metrics contains both 0.6.0 library metrics and balance gauge,
        // ends with a newline, and has no duplicate `# TYPE <metric_name>` lines.
        let metrics_resp = client.get(&metrics_url).send().await.unwrap();
        assert_eq!(metrics_resp.status(), 200);
        let prom = metrics_resp.text().await.unwrap();
        assert!(prom.ends_with('\n'), "/metrics must end with newline");
        assert!(prom.contains("mcp_payment_balance_sats 2"), "{prom}");
        assert!(prom.contains("mcp_payment_tipped_requests_total 1"), "{prom}");
        assert!(prom.contains("mcp_payment_untipped_requests_total 2"), "{prom}");
        assert!(prom.contains("mcp_payment_sats_received_total{protocol=\"cashu\"} 2"), "{prom}");
        assert!(prom.contains("mcp_payment_verification_failures_total{protocol=\"cashu\"} 1"), "{prom}");
        assert!(prom.contains("mcp_requests_total{"), "{prom}");

        let mut seen_types = BTreeSet::new();
        for line in prom.lines() {
            if let Some(rest) = line.strip_prefix("# TYPE ") {
                let name = rest.split_whitespace().next().unwrap_or("");
                assert!(
                    seen_types.insert(name.to_string()),
                    "duplicate # TYPE {name} in /metrics"
                );
            }
        }

        // Test 6: `tip_me` tool reports status and accepts optional tips.
        let tip_me_untipped = client
            .post(&mcp_url)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {"name": "tip_me", "arguments": {}}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(tip_me_untipped.status(), 200);
        assert_eq!(
            tip_me_untipped.headers().get("x-payment-tip").and_then(|v| v.to_str().ok()),
            Some("optional")
        );
        let tip_me_body: serde_json::Value = tip_me_untipped.json().await.unwrap();
        assert_eq!(tip_me_body["result"]["isError"], false);
        assert_eq!(tip_me_body["result"]["structuredContent"]["ok"], true);
        assert_eq!(tip_me_body["result"]["structuredContent"]["tipping"], true);
        assert_eq!(tip_me_body["result"]["structuredContent"]["suggestedSats"], 2);
        assert_eq!(tip_me_body["result"]["structuredContent"]["balanceSats"], 2);

        let tok2 = CashuTokenV4 {
            mint: mint_url.clone(),
            unit: "sat".into(),
            memo: None,
            token: vec![CashuTokenGroup {
                id: vec![0x00, 0x01, 0x02],
                proofs: vec![CashuProof {
                    amount: 2,
                    secret: "tip_me_secret_once".into(),
                    c: vec![0x02; 33],
                    witness: None,
                }],
            }],
        }
        .encode();
        let tip_me_tipped = client
            .post(&mcp_url)
            .header("X-Cashu", &tok2)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {"name": "tip_me", "arguments": {}}
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(tip_me_tipped.status(), 200);
        assert_eq!(
            tip_me_tipped.headers().get("x-payment-tip").and_then(|v| v.to_str().ok()),
            Some("settled")
        );
        let tip_me_tipped_body: serde_json::Value = tip_me_tipped.json().await.unwrap();
        assert_eq!(tip_me_tipped_body["result"]["isError"], false);
        assert_eq!(tip_me_tipped_body["result"]["structuredContent"]["balanceSats"], 4);
        assert_eq!(
            tip_me_tipped_body["result"]["_meta"]["mcp-open-access/tip"]["status"],
            "tipped"
        );

        let _ = std::fs::remove_dir_all(&wallet_dir);
    }

    /// With gifts on, ecash sent with a note pays for the note. It was taken as a gift, and
    /// the note stayed unpaid.
    #[tokio::test]
    async fn ecash_sent_with_a_note_pays_for_the_note() {
        use axum::{Json, Router, routing::{get, post}};
        use mcp_open_access::protocols::cashu::{CashuProof, CashuTokenGroup, CashuTokenV4};
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": [], "happened": [{"text": "x"}]});
        db.insert_story(crate::storage::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();

        // A stand-in mint that redeems each secret once.
        let spent = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = spent.clone();
        let mint = Router::new()
            .route("/v1/keysets", get(|| async { Json(json!({"keysets": [{"id": "0001020304050607", "unit": "sat", "active": true, "input_fee_ppk": 0}]})) }))
            .route("/v1/swap", post(move |Json(b): Json<Value>| {
                let seen = seen.clone();
                async move {
                    let mut g = seen.lock().unwrap();
                    for i in b["inputs"].as_array().into_iter().flatten() {
                        let secret = i["secret"].as_str().unwrap_or("").to_string();
                        if g.contains(&secret) {
                            return (axum::http::StatusCode::BAD_REQUEST, Json(json!({"detail": "already spent"})));
                        }
                        g.push(secret);
                    }
                    (axum::http::StatusCode::OK, Json(json!({"signatures": []})))
                }
            }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mint_url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, mint).await.unwrap() });

        let dir = std::env::temp_dir().join(format!("agent-news-note-paid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = crate::config::for_tests();
        cfg.payment_test = true;
        cfg.house_key = None;
        cfg.payment402.cashu_mints = vec![mint_url.clone()];
        cfg.mcp_tip = Settings { enabled: true, sats: 2, cashu_mints: vec![mint_url.clone()], wallet_data_dir: dir.clone(), ..Settings::default() };
        let app = crate::http::App::new(cfg, db).unwrap();
        crate::auth::access::ensure_open(&app).await.unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });

        let token = |secret: &str| CashuTokenV4 {
            mint: mint_url.clone(), unit: "sat".into(), memo: None,
            token: vec![CashuTokenGroup { id: vec![0, 1, 2], proofs: vec![CashuProof { amount: 2, secret: secret.into(), c: vec![2; 33], witness: None }] }],
        }.encode();
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let note = |header: Option<(&str, String)>| {
            let mut r = c.post(&url).header("x-real-ip", "203.0.113.1").json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "add_analysis", "arguments": {"id": "a", "title": "One source, twice", "body": "The second outlet repeats the first, so it adds no weight."}}}));
            if let Some((k, v)) = header {
                r = r.header(k, v);
            }
            async move { r.send().await.unwrap().json::<Value>().await.unwrap()["result"].clone() }
        };

        // While notes are free, a token sent with one is left alone.
        for _ in 0..2 {
            let v = note(Some(("x-cashu", token("one")))).await;
            assert_eq!(v["isError"], false, "{v}");
        }
        assert!(spent.lock().unwrap().is_empty(), "a free note takes no ecash");
        // Past them, it pays for the note, once.
        assert_eq!(note(None).await["isError"], true);
        let v = note(Some(("x-cashu", token("one")))).await;
        assert_eq!(v["isError"], false, "{v}");
        assert_eq!(*spent.lock().unwrap(), ["one"]);
        assert_eq!(note(Some(("x-cashu", token("one")))).await["isError"], true, "a token counts once");
        // A claim reaches the note too, where a made-up one is refused as a claim.
        let v = note(Some(("x-cashu-claim", "made-up".into()))).await;
        assert!(v["isError"] == true && v.to_string().contains("claim_invalid"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
