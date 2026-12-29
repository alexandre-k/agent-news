//! Payment backends: Lightning (phoenixd), PostgreSQL replay store, x402 facilitator, and Cashu mint client.

use crate::storage::Db;
use mcp_open_access::BoxFuture;
use mcp_open_access::core::{Amount, Network, PaymentReceipt};
use serde_json::json;
use mcp_open_access::protocols::cashu::{
    CashuMintClient, CashuProof, CashuTokenGroup, CashuTokenV4, Nut10Lock,
};
use mcp_open_access::protocols::x402::{
    FacilitatorClient, FacilitatorSettleResult, FacilitatorVerifyResult, X402Accept,
    X402PaymentPayload,
};
use mcp_open_access::protocols::{ProtocolError, ReplayStore};
use mcp_open_access::server::{LightningBackend, ServerError};
use mcp_open_access::x402_lightning::{Node, Phoenixd, PhoenixdError};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

/// Settings for multi-protocol HTTP 402 (`L402_*`, `MPP_*`, `CASHU_*`).
#[derive(Clone, Default)]
pub struct Settings {
    pub l402_root_key: Option<Vec<u8>>,
    pub mpp_hmac_key: Option<Vec<u8>>,
    pub l402_accept_legacy_lsat: bool,
    pub cashu_mints: Vec<String>,
    pub cashu_nut26: bool,
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payment402Settings")
            .field("l402_root_key", &self.l402_root_key.as_ref().map(|_| "[REDACTED]"))
            .field("mpp_hmac_key", &self.mpp_hmac_key.as_ref().map(|_| "[REDACTED]"))
            .field("l402_accept_legacy_lsat", &self.l402_accept_legacy_lsat)
            .field("cashu_mints", &self.cashu_mints)
            .field("cashu_nut26", &self.cashu_nut26)
            .finish()
    }
}

/// [`LightningBackend`] backed by the server's `phoenixd` node.
pub struct PhoenixdLightningBackend {
    node: Phoenixd,
    network: Network,
}

impl PhoenixdLightningBackend {
    pub fn from_tips_settings(s: &crate::mcp::tips::Settings) -> Result<Option<Self>, String> {
        let (url, password) = match (&s.node, &s.password) {
            (None, None) => return Ok(None),
            (Some(u), Some(p)) => (u, p),
            _ => return Err("X402_TIP_NODE_URL and X402_TIP_NODE_PASSWORD are needed together".into()),
        };
        let network = match s.network.trim() {
            "testnet3" | "testnet" => Network::BitcoinTestnet3,
            "mainnet" => Network::BitcoinMainnet,
            other => Network::from_caip2(other),
        };
        let node = Phoenixd::new(url, password)
            .map_err(|e| format!("{}: {e}", if e == PhoenixdError::Password { "X402_TIP_NODE_PASSWORD" } else { "X402_TIP_NODE_URL" }))?
            .send_with(|rb| Box::pin(crate::qlog::send("phoenixd", "", rb)));
        Ok(Some(Self { node, network }))
    }
}

impl LightningBackend for PhoenixdLightningBackend {
    fn node_pubkey(&self) -> BoxFuture<'_, Result<String, ServerError>> {
        Box::pin(async move { self.node.key().await.map_err(ServerError::Backend) })
    }

    fn network(&self) -> Network {
        self.network.clone()
    }

    fn create_invoice<'a>(
        &'a self,
        amount_msat: u64,
        description_hash: &'a [u8; 32],
        expiry_secs: i64,
    ) -> BoxFuture<'a, Result<String, ServerError>> {
        Box::pin(async move {
            let sats = Amount::msat_to_sats_ceil(amount_msat).max(1);
            let dur = Duration::from_secs(u64::try_from(expiry_secs.max(1)).unwrap_or(300));
            self.node
                .invoice(sats, description_hash, dur)
                .await
                .map_err(ServerError::Backend)
        })
    }
}

/// Durable PostgreSQL-backed [`ReplayStore`] shared across `x402`, `l402`, `mpp`, and `cashu`.
#[derive(Clone)]
pub struct DbReplayStore(pub Db);

impl ReplayStore for DbReplayStore {
    fn claim_once<'a>(
        &'a self,
        proof_key: &'a str,
        ttl_secs: i64,
        receipt: &'a PaymentReceipt,
    ) -> BoxFuture<'a, Result<bool, ProtocolError>> {
        Box::pin(async move {
            let val = serde_json::to_value(receipt)
                .map_err(|e| ProtocolError::Backend(format!("serialize receipt: {e}")))?;
            self.0
                .replay_claim(proof_key, ttl_secs, &val, crate::now())
                .await
                .map_err(ProtocolError::Backend)
        })
    }

    fn get_receipt<'a>(
        &'a self,
        proof_key: &'a str,
    ) -> BoxFuture<'a, Result<Option<PaymentReceipt>, ProtocolError>> {
        Box::pin(async move {
            let Some(val) = self
                .0
                .replay_get(proof_key, crate::now())
                .await
                .map_err(ProtocolError::Backend)?
            else {
                return Ok(None);
            };
            let receipt = serde_json::from_value(val)
                .map_err(|e| ProtocolError::Backend(format!("deserialize receipt: {e}")))?;
            Ok(Some(receipt))
        })
    }
}

/// HTTP [`FacilitatorClient`] for EVM/Solana x402 rails, logged via `qlog`.
pub struct HttpFacilitatorClient {
    base_url: String,
    http: reqwest::Client,
}

impl HttpFacilitatorClient {
    pub fn new(base_url: impl Into<String>) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("facilitator http client: {e}"))?;
        Ok(Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        })
    }
}

impl FacilitatorClient for HttpFacilitatorClient {
    fn verify<'a>(
        &'a self,
        payment_payload: &'a X402PaymentPayload,
        requirements: &'a X402Accept,
    ) -> BoxFuture<'a, Result<FacilitatorVerifyResult, ProtocolError>> {
        Box::pin(async move {
            let url = format!("{}/verify", self.base_url);
            let body = json!({
                "x402Version": 2,
                "paymentPayload": payment_payload,
                "paymentRequirements": requirements,
            });
            let rb = self.http.post(&url).json(&body);
            let resp = crate::qlog::send("x402", "verify", rb)
                .await
                .map_err(|e| ProtocolError::Backend(format!("facilitator verify: {e}")))?;
            let status = resp.status();
            let v: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| ProtocolError::Backend(format!("facilitator verify json ({status}): {e}")))?;
            Ok(FacilitatorVerifyResult {
                valid: v["isValid"].as_bool().unwrap_or(false),
                payer: v["payer"].as_str().map(String::from),
                invalid_reason: v["invalidReason"].as_str().map(String::from),
            })
        })
    }

    fn settle<'a>(
        &'a self,
        payment_payload: &'a X402PaymentPayload,
        requirements: &'a X402Accept,
    ) -> BoxFuture<'a, Result<FacilitatorSettleResult, ProtocolError>> {
        Box::pin(async move {
            let url = format!("{}/settle", self.base_url);
            let body = json!({
                "x402Version": 2,
                "paymentPayload": payment_payload,
                "paymentRequirements": requirements,
            });
            let rb = self.http.post(&url).json(&body);
            let resp = crate::qlog::send("x402", "settle", rb)
                .await
                .map_err(|e| ProtocolError::Backend(format!("facilitator settle: {e}")))?;
            let status = resp.status();
            let v: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| ProtocolError::Backend(format!("facilitator settle json ({status}): {e}")))?;
            Ok(FacilitatorSettleResult {
                success: v["success"].as_bool().unwrap_or(false),
                transaction: v["transaction"].as_str().unwrap_or("").to_string(),
                network: v["network"]
                    .as_str()
                    .unwrap_or(&requirements.network)
                    .to_string(),
                payer: v["payer"].as_str().map(String::from),
                error_reason: v["errorReason"].as_str().map(String::from),
            })
        })
    }
}

/// Result of forwarding a redeemed Cashu token to an attached Lightning Address.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CashuForwardResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    #[serde(default)]
    pub sent_sats: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swapped_token: Option<String>,
    #[serde(default)]
    pub swapped_sats: u64,
    #[serde(default)]
    pub claimed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_event_id: Option<String>,
}

pub type CashuForwardHook = Arc<dyn Fn(&str, CashuForwardResult) + Send + Sync>;

/// Mask a Lightning Address for logs and disk history (e.g. `a***@minibits.cash`).
pub fn mask_ln_address(addr: &str) -> String {
    let Some((local, domain)) = addr.trim().split_once('@') else {
        return "[redacted]".into();
    };
    let first = local.chars().next().unwrap_or('*');
    format!("{first}***@{domain}")
}

pub(super) fn is_disallowed_domain(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    d == "localhost"
        || d.ends_with(".localhost")
        || d.ends_with(".local")
        || d.ends_with(".internal")
        || d.ends_with(".arpa")
        || d.parse::<std::net::IpAddr>().is_ok()
}

pub(super) fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_multicast()
                || v4.is_unspecified()
                // CGNAT 100.64.0.0/10
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64))
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_ip(std::net::IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique local fc00::/7
                || (seg0 & 0xfe00) == 0xfc00
                // Link-local fe80::/10
                || (seg0 & 0xffc0) == 0xfe80)
        }
    }
}

async fn verify_public_https_url(
    raw: &str,
    expected_domain: &str,
) -> Result<(reqwest::Url, String, Vec<std::net::SocketAddr>), String> {
    let url = reqwest::Url::parse(raw).map_err(|e| format!("invalid url: {e}"))?;
    if url.scheme() != "https" {
        return Err("lnurl endpoint must use https".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("lnurl endpoint must not contain credentials".into());
    }
    if url.port().is_some_and(|p| p != 443) {
        return Err("lnurl endpoint must use standard port 443".into());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "lnurl endpoint missing host".to_string())?
        .to_ascii_lowercase();
    let expected = expected_domain.to_ascii_lowercase();
    if host != expected && !host.ends_with(&format!(".{expected}")) {
        return Err("lnurl callback host does not match Lightning Address domain".into());
    }
    if is_disallowed_domain(&host) {
        return Err("lnurl endpoint host is not public".into());
    }
    let addrs = tokio::net::lookup_host((host.as_str(), 443))
        .await
        .map_err(|e| format!("lnurl dns lookup: {e}"))?;
    let mut public_addrs = Vec::new();
    for addr in addrs {
        if !is_public_ip(addr.ip()) {
            return Err("lnurl endpoint resolved to a non-public IP".into());
        }
        public_addrs.push(addr);
    }
    if public_addrs.is_empty() {
        return Err("lnurl endpoint resolved to no addresses".into());
    }
    Ok((url, host, public_addrs))
}

fn pinned_https_client(host: &str, addrs: &[std::net::SocketAddr]) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(4))
        .redirect(reqwest::redirect::Policy::none())
        .resolve_to_addrs(host, addrs)
        .build()
        .map_err(|e| format!("lnurl pinned client: {e}"))
}

/// Validate a Lightning Address (`user@domain`) for Cashu melt forwarding.
pub fn validate_ln_address(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 254 {
        return Err("enter a Lightning Address like you@minibits.cash".into());
    }
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err("Lightning Address must look like user@domain.com".into());
    };
    let domain_lc = domain.to_ascii_lowercase();
    if local.is_empty()
        || domain_lc.is_empty()
        || domain_lc.contains('@')
        || !domain_lc.contains('.')
        || domain_lc.starts_with('.')
        || domain_lc.ends_with('.')
        || is_disallowed_domain(&domain_lc)
        || !local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
        || !domain_lc
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
    {
        return Err("Lightning Address must look like user@domain.com".into());
    }
    Ok(format!("{local}@{domain_lc}"))
}

/// HTTP [`CashuMintClient`] that redeems/swaps proofs against allowlisted Cashu mints.
pub struct HttpCashuMintClient {
    allowed_mints: Vec<String>,
    http: reqwest::Client,
    wallet_ln_address: Arc<std::sync::RwLock<Option<String>>>,
    forward_hook: Option<CashuForwardHook>,
}

impl HttpCashuMintClient {
    pub fn new(allowed_mints: Vec<String>) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("cashu http client: {e}"))?;
        let allowed_mints: Vec<String> = allowed_mints
            .into_iter()
            .map(|m| m.trim().trim_end_matches('/').to_string())
            .filter(|m| !m.is_empty())
            .collect();
        for m in &allowed_mints {
            let u = reqwest::Url::parse(m).map_err(|e| format!("invalid cashu mint URL {m}: {e}"))?;
            let is_local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "::1" | "[::1]"));
            if u.scheme() != "https" && !(is_local && u.scheme() == "http") {
                return Err(format!("cashu mint URL must use https: {m}"));
            }
        }
        Ok(Self {
            allowed_mints,
            http,
            wallet_ln_address: Arc::new(std::sync::RwLock::new(None)),
            forward_hook: None,
        })
    }

    pub fn with_wallet_ln_address(
        mut self,
        wallet_ln_address: Arc<std::sync::RwLock<Option<String>>>,
    ) -> Self {
        self.wallet_ln_address = wallet_ln_address;
        self
    }

    pub fn with_forward_hook(mut self, hook: CashuForwardHook) -> Self {
        self.forward_hook = Some(hook);
        self
    }

    async fn fetch_lnurl_invoice(
        &self,
        ln_address: &str,
        amount_msat: u64,
    ) -> Result<(String, String, u64, u64), String> {
        let (local, domain) = ln_address
            .split_once('@')
            .ok_or_else(|| "invalid Lightning Address".to_string())?;
        let meta_url = format!("https://{domain}/.well-known/lnurlp/{local}");
        let (verified_meta, host, addrs) = verify_public_https_url(&meta_url, domain).await?;
        let pinned = pinned_https_client(&host, &addrs)?;
        let resp = crate::qlog::send("cashu", "lnurlp", pinned.get(verified_meta))
            .await
            .map_err(|e| format!("lnurlp fetch: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("lnurlp HTTP {}", resp.status()));
        }
        let meta: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("lnurlp json: {e}"))?;
        if meta["status"].as_str() == Some("ERROR") {
            return Err(meta["reason"].as_str().unwrap_or("lnurlp error").to_string());
        }
        let callback = meta["callback"]
            .as_str()
            .filter(|s| s.starts_with("https://"))
            .ok_or_else(|| "lnurlp missing https callback".to_string())?
            .to_string();
        verify_public_https_url(&callback, domain).await?;
        let min_sendable = meta["minSendable"].as_u64().unwrap_or(1_000);
        let max_sendable = meta["maxSendable"].as_u64().unwrap_or(u64::MAX);
        if amount_msat < min_sendable || amount_msat > max_sendable {
            return Err(format!(
                "amount {} sats outside wallet range ({}-{} sats)",
                amount_msat / 1_000,
                min_sendable.div_ceil(1_000),
                max_sendable / 1_000
            ));
        }
        let pr = self.request_lnurl_callback(&callback, domain, amount_msat).await?;
        Ok((pr, callback, min_sendable, max_sendable))
    }

    async fn request_lnurl_callback(
        &self,
        callback: &str,
        expected_domain: &str,
        amount_msat: u64,
    ) -> Result<String, String> {
        let (mut url, host, addrs) = verify_public_https_url(callback, expected_domain).await?;
        url.query_pairs_mut()
            .append_pair("amount", &amount_msat.to_string());
        let pinned = pinned_https_client(&host, &addrs)?;
        let resp = crate::qlog::send("cashu", "lnurlp_cb", pinned.get(url))
            .await
            .map_err(|e| format!("lnurlp callback: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("lnurlp callback HTTP {}", resp.status()));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("lnurlp callback json: {e}"))?;
        if v["status"].as_str() == Some("ERROR") {
            return Err(v["reason"].as_str().unwrap_or("lnurlp callback error").to_string());
        }
        v["pr"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "lnurlp callback missing invoice".to_string())
    }

    async fn melt_quote(
        &self,
        mint: &str,
        pr: &str,
        unit: &str,
    ) -> Result<(String, u64, u64), String> {
        let url = format!("{mint}/v1/melt/quote/bolt11");
        let rb = self.http.post(&url).json(&json!({
            "request": pr,
            "unit": unit,
        }));
        let resp = crate::qlog::send("cashu", "melt_quote", rb)
            .await
            .map_err(|e| format!("melt quote: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("melt quote HTTP {status}: {text}"));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("melt quote json: {e}"))?;
        let quote = v["quote"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "melt quote missing id".to_string())?;
        let amount = v["amount"]
            .as_u64()
            .ok_or_else(|| "melt quote missing amount".to_string())?;
        let fee_reserve = v["fee_reserve"].as_u64().unwrap_or(0);
        Ok((quote, amount, fee_reserve))
    }

    async fn try_melt_to_ln_address(
        &self,
        mint: &str,
        unit: &str,
        total_sats: u64,
        inputs: &[serde_json::Value],
        ln_address: &str,
    ) -> Result<u64, String> {
        let (_, domain) = ln_address
            .split_once('@')
            .ok_or_else(|| "invalid Lightning Address".to_string())?;
        let (pr, callback, min_sendable, _max_sendable) =
            self.fetch_lnurl_invoice(ln_address, total_sats.saturating_mul(1_000)).await?;
        let (mut quote_id, mut quote_amt, mut fee_reserve) =
            self.melt_quote(mint, &pr, unit).await?;

        if quote_amt.saturating_add(fee_reserve) > total_sats {
            let net = total_sats.saturating_sub(fee_reserve);
            let net_msat = net.saturating_mul(1_000);
            if net == 0 || net_msat < min_sendable {
                return Err(format!(
                    "tip ({total_sats} sats) too small for mint fee reserve ({fee_reserve} sats)"
                ));
            }
            let pr2 = self.request_lnurl_callback(&callback, domain, net_msat).await?;
            let (q2, a2, f2) = self.melt_quote(mint, &pr2, unit).await?;
            if a2.saturating_add(f2) > total_sats {
                return Err(format!(
                    "tip ({total_sats} sats) below melt total ({} + {} sats)",
                    a2, f2
                ));
            }
            quote_id = q2;
            quote_amt = a2;
            fee_reserve = f2;
        }

        let _ = fee_reserve;
        let url = format!("{mint}/v1/melt/bolt11");
        let rb = self.http.post(&url).json(&json!({
            "quote": quote_id,
            "inputs": inputs,
        }));
        let resp = crate::qlog::send("cashu", "melt", rb)
            .await
            .map_err(|e| format!("melt bolt11: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("mint rejected melt ({status}): {text}"));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("melt bolt11 json: {e}"))?;
        let paid = v["paid"].as_bool().unwrap_or(false)
            || v["state"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("PAID"));
        if !paid {
            return Err(format!(
                "melt state {}",
                v["state"].as_str().unwrap_or("unpaid")
            ));
        }
        Ok(quote_amt)
    }
}

impl CashuMintClient for HttpCashuMintClient {
    fn redeem<'a>(
        &'a self,
        token: &'a CashuTokenV4,
        expected_amount: u64,
        expected_unit: &'a str,
        _expected_lock: Option<&'a Nut10Lock>,
    ) -> BoxFuture<'a, Result<String, ProtocolError>> {
        Box::pin(async move {
            let mint = token.mint.trim().trim_end_matches('/');
            if !self.allowed_mints.iter().any(|m| m == mint) {
                return Err(ProtocolError::VerificationFailed(format!(
                    "cashu mint {mint} is not allowlisted"
                )));
            }
            if !token.unit.eq_ignore_ascii_case(expected_unit) {
                return Err(ProtocolError::VerificationFailed(format!(
                    "cashu unit mismatch: got {}, expected {expected_unit}",
                    token.unit
                )));
            }
            let total = token
                .total_amount()
                .ok_or_else(|| ProtocolError::Malformed("cashu token amount overflow".into()))?;
            if total < expected_amount {
                return Err(ProtocolError::VerificationFailed(format!(
                    "insufficient cashu amount: got {total}, expected {expected_amount}"
                )));
            }

            let mut inputs = Vec::new();
            let mut input_ids = Vec::new();
            for group in &token.token {
                let id_hex = hex::encode(&group.id);
                for proof in &group.proofs {
                    input_ids.push(id_hex.clone());
                    let mut obj = json!({
                        "amount": proof.amount,
                        "id": id_hex,
                        "secret": proof.secret,
                        "C": hex::encode(&proof.c),
                    });
                    if let Some(w) = &proof.witness {
                        obj["witness"] = json!(w);
                    }
                    inputs.push(obj);
                }
            }

            let mut hasher = Sha256::new();
            hasher.update(mint.as_bytes());
            for group in &token.token {
                for proof in &group.proofs {
                    hasher.update(proof.secret.as_bytes());
                }
            }
            let reference = format!("cashu:{}", hex::encode(hasher.finalize()));

            let ln_target = self
                .wallet_ln_address
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();

            if let Some(ref addr) = ln_target {
                let masked = mask_ln_address(addr);
                match self
                    .try_melt_to_ln_address(mint, &token.unit, total, &inputs, addr)
                    .await
                {
                    Ok(sent_sats) => {
                        tracing::info!(
                            mint = %mint,
                            sats = sent_sats,
                            to = %masked,
                            "cashu: melted ecash tip to attached wallet"
                        );
                        if let Some(hook) = &self.forward_hook {
                            hook(
                                &reference,
                                CashuForwardResult {
                                    status: "forwarded".into(),
                                    destination: Some(masked),
                                    sent_sats,
                                    detail: None,
                                    swapped_token: None,
                                    swapped_sats: 0,
                                    claimed: false,
                                    claimed_at: None,
                                    nostr_event_id: None,
                                },
                            );
                        }
                        return Ok(reference);
                    }
                    Err(why) => {
                        tracing::warn!(
                            mint = %mint,
                            sats = total,
                            to = %masked,
                            "cashu: melt skipped, falling back to swap: {why}"
                        );
                        if let Some(hook) = &self.forward_hook {
                            hook(
                                &reference,
                                CashuForwardResult {
                                    status: "recorded".into(),
                                    destination: Some(masked),
                                    sent_sats: 0,
                                    detail: Some(why),
                                    swapped_token: None,
                                    swapped_sats: 0,
                                    claimed: false,
                                    claimed_at: None,
                                    nostr_event_id: None,
                                },
                            );
                        }
                    }
                }
            }

            let (keyset_id, fee) = self.fetch_keyset_and_fee(mint, &token.unit, &input_ids).await?;
            let swap_amount = total.saturating_sub(fee);
            if swap_amount == 0 {
                return Err(ProtocolError::VerificationFailed(format!(
                    "cashu tip ({total} sats) too small after mint input fee ({fee} sats)"
                )));
            }
            let outputs = cashu_blinded_outputs(&keyset_id, swap_amount)?;
            let outputs_json: Vec<serde_json::Value> = outputs.iter().map(|o| o.json.clone()).collect();
            let url = format!("{mint}/v1/swap");
            let rb = self.http.post(&url).json(&json!({
                "inputs": inputs,
                "outputs": outputs_json,
            }));
            let resp = crate::qlog::send("cashu", "swap", rb)
                .await
                .map_err(|e| ProtocolError::Backend(format!("cashu mint swap: {e}")))?;
            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(ProtocolError::VerificationFailed(format!(
                    "cashu mint rejected swap ({status}): {text}"
                )));
            }
            let swap_body: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| ProtocolError::Backend(format!("cashu mint swap json: {e}")))?;
            let sigs = swap_body["signatures"].as_array().cloned().unwrap_or_default();
            if !sigs.is_empty() {
                let keys = self.fetch_keyset_keys(mint, &keyset_id).await?;
                let proofs = unblind_cashu_signatures(&outputs, &sigs, &keys)?;
                let id_bytes = hex::decode(&keyset_id)
                    .map_err(|e| ProtocolError::Backend(format!("cashu keyset id hex: {e}")))?;
                let encoded = CashuTokenV4 {
                    mint: mint.to_string(),
                    unit: token.unit.clone(),
                    memo: Some("Agent News tip".into()),
                    token: vec![CashuTokenGroup { id: id_bytes, proofs }],
                }
                .encode();
                tracing::info!(
                    mint = %mint,
                    sats = swap_amount,
                    "cashu: swapped ecash saved to wallet"
                );
                if let Some(hook) = &self.forward_hook {
                    hook(
                        &reference,
                        CashuForwardResult {
                            status: "swapped".into(),
                            destination: None,
                            sent_sats: 0,
                            detail: None,
                            swapped_token: Some(encoded),
                            swapped_sats: swap_amount,
                            claimed: false,
                            claimed_at: None,
                            nostr_event_id: None,
                        },
                    );
                }
            }

            Ok(reference)
        })
    }
}

impl HttpCashuMintClient {
    /// Fetch the active keyset ID for `unit` and compute total NUT-02 input fees for `input_ids`.
    async fn fetch_keyset_and_fee(
        &self,
        mint: &str,
        unit: &str,
        input_ids: &[String],
    ) -> Result<(String, u64), ProtocolError> {
        let url = format!("{mint}/v1/keysets");
        let rb = self.http.get(&url);
        let resp = crate::qlog::send("cashu", "keysets", rb)
            .await
            .map_err(|e| ProtocolError::Backend(format!("cashu mint keysets: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ProtocolError::Backend(format!(
                "cashu mint keysets ({status}): {text}"
            )));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ProtocolError::Backend(format!("cashu mint keysets json: {e}")))?;
        let keysets = body["keysets"]
            .as_array()
            .ok_or_else(|| ProtocolError::Backend("cashu mint keysets missing array".into()))?;
        let active_id = keysets
            .iter()
            .find(|k| {
                k["active"].as_bool().unwrap_or(false)
                    && k["unit"].as_str().is_some_and(|u| u.eq_ignore_ascii_case(unit))
                    && k["id"].as_str().is_some()
            })
            .and_then(|k| k["id"].as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                ProtocolError::VerificationFailed(format!("no active cashu keyset for unit {unit}"))
            })?;
        let mut total_ppk: u64 = 0;
        for id in input_ids {
            if let Some(ppk) = keysets
                .iter()
                .find(|k| k["id"].as_str() == Some(id.as_str()))
                .and_then(|k| k["input_fee_ppk"].as_u64())
            {
                total_ppk = total_ppk.saturating_add(ppk);
            }
        }
        Ok((active_id, total_ppk.div_ceil(1000)))
    }

    /// Fetch the mint's public keys for `keyset_id` (`GET /v1/keys/{keyset_id}`).
    async fn fetch_keyset_keys(
        &self,
        mint: &str,
        keyset_id: &str,
    ) -> Result<std::collections::HashMap<u64, secp256k1::PublicKey>, ProtocolError> {
        let url = format!("{mint}/v1/keys/{keyset_id}");
        let rb = self.http.get(&url);
        let resp = crate::qlog::send("cashu", "keys", rb)
            .await
            .map_err(|e| ProtocolError::Backend(format!("cashu mint keys: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ProtocolError::Backend(format!("cashu mint keys ({status}): {text}")));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| ProtocolError::Backend(format!("cashu mint keys json: {e}")))?;
        let keys_obj = body["keysets"]
            .as_array()
            .and_then(|arr| arr.iter().find(|k| k["id"].as_str() == Some(keyset_id)).or_else(|| arr.first()))
            .and_then(|k| k["keys"].as_object())
            .ok_or_else(|| ProtocolError::Backend("cashu mint keys missing keyset map".into()))?;
        let mut map = std::collections::HashMap::new();
        for (amt_str, pk_val) in keys_obj {
            let Ok(amt) = amt_str.parse::<u64>() else { continue };
            let Some(pk_hex) = pk_val.as_str() else { continue };
            let Ok(pk_bytes) = hex::decode(pk_hex.trim()) else { continue };
            if let Ok(pk) = secp256k1::PublicKey::from_slice(&pk_bytes) {
                map.insert(amt, pk);
            }
        }
        Ok(map)
    }

    /// Batch-melt multiple unclaimed `CashuTokenV4`s from the same `mint` and `unit` to `ln_address`.
    pub async fn melt_tokens(
        &self,
        mint: &str,
        unit: &str,
        tokens: &[CashuTokenV4],
        ln_address: &str,
    ) -> Result<u64, String> {
        let mint = mint.trim().trim_end_matches('/');
        if !self.allowed_mints.iter().any(|m| m == mint) {
            return Err(format!("cashu mint {mint} is not allowlisted"));
        }
        let mut seen = std::collections::HashSet::new();
        let mut inputs = Vec::new();
        let mut total: u64 = 0;
        for tok in tokens {
            for group in &tok.token {
                let id_hex = hex::encode(&group.id);
                for proof in &group.proofs {
                    if !seen.insert(proof.secret.clone()) {
                        continue;
                    }
                    total = total.saturating_add(proof.amount);
                    let mut obj = json!({
                        "amount": proof.amount,
                        "id": id_hex,
                        "secret": proof.secret,
                        "C": hex::encode(&proof.c),
                    });
                    if let Some(w) = &proof.witness {
                        obj["witness"] = json!(w);
                    }
                    inputs.push(obj);
                }
            }
        }
        if inputs.is_empty() || total == 0 {
            return Err("no unclaimed proofs to melt".into());
        }
        self.try_melt_to_ln_address(mint, unit, total, &inputs, ln_address).await
    }

    /// Create a Cashu NUT-04 Lightning mint quote (`POST {mint}/v1/mint/quote/bolt11`).
    pub async fn create_mint_quote(
        &self,
        mint: &str,
        amount_sats: u64,
        unit: &str,
    ) -> Result<(String, String), String> {
        let mint = mint.trim().trim_end_matches('/');
        if !self.allowed_mints.iter().any(|m| m == mint) {
            return Err(format!("cashu mint {mint} is not allowlisted"));
        }
        let url = format!("{mint}/v1/mint/quote/bolt11");
        let rb = self.http.post(&url).json(&json!({
            "amount": amount_sats,
            "unit": unit,
        }));
        let resp = crate::qlog::send("cashu", "mint_quote", rb)
            .await
            .map_err(|e| format!("cashu mint quote: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("cashu mint quote HTTP {status}: {text}"));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("cashu mint quote json: {e}"))?;
        let quote = v["quote"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "cashu mint quote missing quote id".to_string())?;
        let request = v["request"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "cashu mint quote missing bolt11 request".to_string())?;
        Ok((quote, request))
    }

    /// Check the status of a NUT-04 mint quote (`GET {mint}/v1/mint/quote/bolt11/{quote_id}`).
    pub async fn mint_quote_status(&self, mint: &str, quote_id: &str) -> Result<String, String> {
        let mint = mint.trim().trim_end_matches('/');
        let url = format!("{mint}/v1/mint/quote/bolt11/{quote_id}");
        let rb = self.http.get(&url);
        let resp = crate::qlog::send("cashu", "mint_quote_status", rb)
            .await
            .map_err(|e| format!("cashu mint quote status: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("cashu mint quote status HTTP {status}: {text}"));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("cashu mint quote status json: {e}"))?;
        let state = v["state"]
            .as_str()
            .map(|s| s.to_ascii_uppercase())
            .or_else(|| v["paid"].as_bool().map(|p| if p { "PAID".into() } else { "UNPAID".into() }))
            .unwrap_or_else(|| "UNPAID".into());
        Ok(state)
    }

    /// Mint fresh Cashu proofs for a paid NUT-04 quote (`POST {mint}/v1/mint/bolt11`),
    /// unblind them, encode as `cashuB...`, and record them via `forward_hook`.
    pub async fn mint_tokens(
        &self,
        mint: &str,
        quote_id: &str,
        amount_sats: u64,
        unit: &str,
    ) -> Result<(String, String), String> {
        let mint = mint.trim().trim_end_matches('/');
        if !self.allowed_mints.iter().any(|m| m == mint) {
            return Err(format!("cashu mint {mint} is not allowlisted"));
        }
        let (keyset_id, _) = self
            .fetch_keyset_and_fee(mint, unit, &[])
            .await
            .map_err(|e| e.to_string())?;
        let outputs = cashu_blinded_outputs(&keyset_id, amount_sats).map_err(|e| e.to_string())?;
        let outputs_json: Vec<serde_json::Value> = outputs.iter().map(|o| o.json.clone()).collect();
        let url = format!("{mint}/v1/mint/bolt11");
        let rb = self.http.post(&url).json(&json!({
            "quote": quote_id,
            "outputs": outputs_json,
        }));
        let resp = crate::qlog::send("cashu", "mint_bolt11", rb)
            .await
            .map_err(|e| format!("cashu mint bolt11: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("cashu mint rejected bolt11 ({status}): {text}"));
        }
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("cashu mint bolt11 json: {e}"))?;
        let sigs = body["signatures"].as_array().cloned().unwrap_or_default();
        let keys = self
            .fetch_keyset_keys(mint, &keyset_id)
            .await
            .map_err(|e| e.to_string())?;
        let proofs = unblind_cashu_signatures(&outputs, &sigs, &keys).map_err(|e| e.to_string())?;
        let id_bytes = hex::decode(&keyset_id).map_err(|e| format!("cashu keyset id hex: {e}"))?;
        let encoded = CashuTokenV4 {
            mint: mint.to_string(),
            unit: unit.to_string(),
            memo: Some("Agent News tip".into()),
            token: vec![CashuTokenGroup { id: id_bytes, proofs }],
        }
        .encode();
        let mut h = Sha256::new();
        h.update(mint.as_bytes());
        h.update(b":mint:");
        h.update(quote_id.as_bytes());
        let reference = format!("cashu:{}", hex::encode(h.finalize()));
        tracing::info!(mint = %mint, sats = amount_sats, "cashu: minted ecash from Lightning saved to wallet");
        if let Some(hook) = &self.forward_hook {
            hook(
                &reference,
                CashuForwardResult {
                    status: "swapped".into(),
                    destination: None,
                    sent_sats: 0,
                    detail: Some("NUT-04 Lightning mint".into()),
                    swapped_token: Some(encoded.clone()),
                    swapped_sats: amount_sats,
                    claimed: false,
                    claimed_at: None,
                    nostr_event_id: None,
                },
            );
        }
        Ok((reference, encoded))
    }

    /// Fetch a BOLT11 invoice from a Lightning Address and return `(bolt11, optional_lud21_verify_url)`.
    pub async fn request_lnurl_invoice_with_verify(
        &self,
        ln_address: &str,
        amount_msat: u64,
    ) -> Result<(String, Option<String>), String> {
        let (_, domain) = ln_address
            .split_once('@')
            .ok_or_else(|| "invalid Lightning Address".to_string())?;
        let (_, callback, min_sendable, max_sendable) =
            self.fetch_lnurl_invoice(ln_address, amount_msat).await?;
        if amount_msat < min_sendable || (max_sendable > 0 && amount_msat > max_sendable) {
            return Err(format!("amount outside LNURL limits ({min_sendable}..={max_sendable} msat)"));
        }
        let mut url = reqwest::Url::parse(&callback).map_err(|e| format!("invalid lnurl callback: {e}"))?;
        url.query_pairs_mut().append_pair("amount", &amount_msat.to_string());
        let (url, host, addrs) = verify_public_https_url(url.as_str(), domain).await?;
        let pinned = pinned_https_client(&host, &addrs)?;
        let resp = crate::qlog::send("cashu", "lnurlp_cb_verify", pinned.get(url))
            .await
            .map_err(|e| format!("lnurlp callback: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("lnurlp callback HTTP {}", resp.status()));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("lnurlp callback json: {e}"))?;
        if v["status"].as_str() == Some("ERROR") {
            return Err(v["reason"].as_str().unwrap_or("lnurlp callback error").to_string());
        }
        let pr = v["pr"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| "lnurlp callback missing invoice".to_string())?;
        let verify = v["verify"].as_str().map(String::from).filter(|s| s.starts_with("https://"));
        Ok((pr, verify))
    }

    /// Poll a LUD-21 `verify` URL (SSRF-checked against `domain`) and return whether the invoice is settled.
    pub async fn check_lud21_verify(&self, verify_url: &str, domain: &str) -> Result<bool, String> {
        let (url, host, addrs) = verify_public_https_url(verify_url, domain).await?;
        let pinned = pinned_https_client(&host, &addrs)?;
        let resp = crate::qlog::send("cashu", "lud21_verify", pinned.get(url))
            .await
            .map_err(|e| format!("lud21 verify: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("lud21 verify HTTP {}", resp.status()));
        }
        let v: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| format!("lud21 verify json: {e}"))?;
        Ok(v["settled"].as_bool().unwrap_or(false))
    }
}

struct BlindedOutput {
    amount: u64,
    secret: String,
    blinding: secp256k1::SecretKey,
    json: serde_json::Value,
}

/// Cashu NUT-00 `hash_to_curve`: maps a secret to a valid compressed secp256k1 point.
fn cashu_hash_to_curve(msg: &[u8]) -> Result<secp256k1::PublicKey, ProtocolError> {
    const DOMAIN: &[u8] = b"Secp256k1_HashToCurve_Cashu_";
    let mut h = Sha256::new();
    h.update(DOMAIN);
    h.update(msg);
    let msg_hash = h.finalize();
    let mut compressed = [0u8; 33];
    compressed[0] = 0x02;
    for counter in 0u32..65536 {
        let mut ch = Sha256::new();
        ch.update(msg_hash);
        ch.update(counter.to_le_bytes());
        compressed[1..].copy_from_slice(&ch.finalize());
        if let Ok(pk) = secp256k1::PublicKey::from_slice(&compressed) {
            return Ok(pk);
        }
    }
    Err(ProtocolError::Backend("cashu hash_to_curve exhausted".into()))
}

/// Build power-of-two NUT-00 `BlindedMessage` outputs for `amount` under `keyset_id`.
fn cashu_blinded_outputs(keyset_id: &str, amount: u64) -> Result<Vec<BlindedOutput>, ProtocolError> {
    let secp = secp256k1::Secp256k1::new();
    let mut outputs = Vec::new();
    for bit in 0..64u32 {
        let amt = 1u64 << bit;
        if (amount & amt) == 0 {
            continue;
        }
        let mut secret_bytes = [0u8; 32];
        getrandom::getrandom(&mut secret_bytes)
            .map_err(|e| ProtocolError::Backend(format!("rng: {e}")))?;
        let secret = hex::encode(secret_bytes);
        let y = cashu_hash_to_curve(secret.as_bytes())?;
        let r = loop {
            let mut r_bytes = [0u8; 32];
            getrandom::getrandom(&mut r_bytes)
                .map_err(|e| ProtocolError::Backend(format!("rng: {e}")))?;
            if let Ok(sk) = secp256k1::SecretKey::from_slice(&r_bytes) {
                break sk;
            }
        };
        let r_g = secp256k1::PublicKey::from_secret_key(&secp, &r);
        let b_blinded = y
            .combine(&r_g)
            .map_err(|e| ProtocolError::Backend(format!("cashu blind combine: {e}")))?;
        outputs.push(BlindedOutput {
            amount: amt,
            secret,
            blinding: r,
            json: json!({
                "amount": amt,
                "id": keyset_id,
                "B_": hex::encode(b_blinded.serialize()),
            }),
        });
    }
    Ok(outputs)
}

/// Unblind NUT-00 `BlindSignature`s (`C = C_ - r * K`) into spendable `CashuProof`s.
fn unblind_cashu_signatures(
    outputs: &[BlindedOutput],
    sigs: &[serde_json::Value],
    keys: &std::collections::HashMap<u64, secp256k1::PublicKey>,
) -> Result<Vec<CashuProof>, ProtocolError> {
    if sigs.len() != outputs.len() {
        return Err(ProtocolError::Backend(format!(
            "cashu swap signature count mismatch: expected {}, got {}",
            outputs.len(),
            sigs.len()
        )));
    }
    let secp = secp256k1::Secp256k1::new();
    let mut proofs = Vec::with_capacity(outputs.len());
    for (out, sig) in outputs.iter().zip(sigs.iter()) {
        let amt = sig["amount"].as_u64().unwrap_or(out.amount);
        let c_hex = sig["C_"]
            .as_str()
            .ok_or_else(|| ProtocolError::Backend("cashu swap signature missing C_".into()))?;
        let c_bytes = hex::decode(c_hex.trim())
            .map_err(|e| ProtocolError::Backend(format!("cashu swap C_ hex: {e}")))?;
        let c_blinded = secp256k1::PublicKey::from_slice(&c_bytes)
            .map_err(|e| ProtocolError::Backend(format!("cashu swap C_ pubkey: {e}")))?;
        let mint_k = keys
            .get(&amt)
            .ok_or_else(|| ProtocolError::Backend(format!("cashu keyset missing key for {amt}")))?;
        let rk = mint_k
            .mul_tweak(&secp, &secp256k1::Scalar::from(out.blinding))
            .map_err(|e| ProtocolError::Backend(format!("cashu unblind tweak: {e}")))?;
        let c_unblinded = c_blinded
            .combine(&rk.negate(&secp))
            .map_err(|e| ProtocolError::Backend(format!("cashu unblind combine: {e}")))?;
        proofs.push(CashuProof {
            amount: amt,
            secret: out.secret.clone(),
            c: c_unblinded.serialize().to_vec(),
            witness: None,
        });
    }
    Ok(proofs)
}

