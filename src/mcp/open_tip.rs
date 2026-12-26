//! Non-blocking optional tipping for MCP `tools/call` requests via
//! `mcp-open-access` (`McpPaymentGate` in `OptionalTip` mode + `PaymentMetrics`).
//!
//! `initialize`, `tools/list`, `ping`, and `prompts/*` pass through untouched.
//! On `tools/call`, requests without a tip always succeed (`200 OK`) and receive
//! voluntary tip headers (`X-Payment-Tip: optional`, NUT-24 `X-Cashu`) and
//! `_meta["mcp-open-access/tip"]`. Claimed proofs and wallet balance are
//! persisted atomically under `MCP_WALLET_DATA_DIR`.

use crate::http::payment::{
    HttpCashuMintClient, HttpFacilitatorClient, PhoenixdLightningBackend, WindowChallengeRateLimiter,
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

/// Process-wide [`PaymentMetrics`] collector shared with `/metrics`.
pub fn shared_metrics() -> Arc<PaymentMetrics> {
    PAYMENT_METRICS
        .get_or_init(|| Arc::new(PaymentMetrics::new()))
        .clone()
}

/// Prometheus text exposition for `mcp-open-access` (`PaymentMetrics` + `global_metrics`).
pub fn metrics() -> String {
    shared_metrics().render_prometheus()
}

/// Settings for non-blocking MCP optional tipping (`MCP_TIP_*`, `MCP_WALLET_DATA_DIR`, `CASHU_*`).
#[derive(Clone)]
pub struct Settings {
    pub enabled: bool,
    pub sats: u64,
    pub cashu_mints: Vec<String>,
    pub cashu_nut26: bool,
    pub wallet_data_dir: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            sats: DEFAULT_TIP_SATS,
            cashu_mints: Vec::new(),
            cashu_nut26: false,
            wallet_data_dir: PathBuf::from("data/mcp-wallet"),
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
    claimed_proofs: HashMap<String, ClaimedProof>,
    #[serde(default)]
    credited_refs: std::collections::HashSet<String>,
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
        if cashu_enabled {
            let cashu_client = HttpCashuMintClient::new(settings.cashu_mints.clone())?;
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

        // Re-open from disk to verify persistence across restarts.
        let reopened = WalletStore::open(&dir).unwrap();
        assert_eq!(reopened.balance_sats(), 2);
        assert!(!reopened.claim_once("cashu:abc123", 300, &receipt).await.unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mcp_optional_tip_and_metrics_end_to_end() {
        use axum::{Router, routing::post};
        use mcp_open_access::protocols::cashu::{CashuProof, CashuTokenGroup, CashuTokenV4};
        use std::collections::{HashSet, BTreeSet};

        // 1. Start a mock Cashu mint that redeems each proof secret once.
        let spent = Arc::new(Mutex::new(HashSet::<String>::new()));
        let spent_ref = spent.clone();
        let mint_app = Router::new().route(
            "/v1/swap",
            post(move |axum::Json(body): axum::Json<serde_json::Value>| {
                let spent = spent_ref.clone();
                async move {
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
}
