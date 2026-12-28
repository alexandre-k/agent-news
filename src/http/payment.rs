//! Multi-protocol HTTP 402 ("Payment Required") server built on `mcp-open-access`.
//!
//! Supports simultaneous challenges and verification across:
//! - `x402` (Lightning `lnbtc` + optional EVM/Solana facilitator rails)
//! - `L402` (HMAC-SHA256 macaroons + BOLT11 preimage)
//! - `MPP` (IETF `Payment` scheme with HMAC-SHA256 challenge binding)
//! - `Cashu` (NUT-24 `X-Cashu` with NUT-18/NUT-26 requests and `cashuB` v4 tokens)

use crate::config::Config;
use crate::storage::Db;
use axum::body::Body;
use axum::http::{HeaderMap as HttpHeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, Uri, header};
use axum::response::IntoResponse;
use mcp_open_access::BoxFuture;
use mcp_open_access::core::{
    Amount, HeaderMap, Network, PaymentReceipt, PaymentTerms, RequestSnapshot, hmac_sha256,
};
use mcp_open_access::protocols::cashu::{
    CashuMintClient, CashuServerConfig, CashuServerHandler, CashuTokenV4, Nut10Lock,
};
use mcp_open_access::protocols::l402::L402ServerHandler;
use mcp_open_access::protocols::mpp::{MppServerConfig, MppServerHandler};
use mcp_open_access::protocols::x402::{
    FacilitatorClient, FacilitatorSettleResult, FacilitatorVerifyResult, X402Accept,
    X402PaymentPayload, X402ServerConfig, X402ServerHandler,
};
use mcp_open_access::protocols::{ProtocolError, ReplayStore};
use mcp_open_access::server::axum::{challenge_into_response, outcome_into_result};
use mcp_open_access::server::{
    ChallengeRateLimiter, LightningBackend, PaymentServer, ServerConfig, ServerError,
};
use mcp_open_access::x402_lightning::{Node, Phoenixd, PhoenixdError};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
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

fn is_disallowed_domain(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    d == "localhost"
        || d.ends_with(".localhost")
        || d.ends_with(".local")
        || d.ends_with(".internal")
        || d.ends_with(".arpa")
        || d.parse::<std::net::IpAddr>().is_ok()
}

fn is_public_ip(ip: std::net::IpAddr) -> bool {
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
            for group in &token.token {
                let id_hex = hex::encode(&group.id);
                for proof in &group.proofs {
                    inputs.push(json!({
                        "amount": proof.amount,
                        "id": id_hex,
                        "secret": proof.secret,
                        "C": hex::encode(&proof.c),
                        "witness": proof.witness,
                    }));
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
                                },
                            );
                        }
                    }
                }
            }

            let url = format!("{mint}/v1/swap");
            let rb = self.http.post(&url).json(&json!({
                "inputs": inputs,
                "outputs": [],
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

            Ok(reference)
        })
    }
}

/// Fixed-window [`ChallengeRateLimiter`] to throttle unauthenticated `402` invoice generation.
#[derive(Default)]
pub struct WindowChallengeRateLimiter {
    hits: Mutex<HashMap<String, (i64, u32)>>,
    max_per_window: u32,
    window_secs: i64,
}

impl WindowChallengeRateLimiter {
    pub fn new(max_per_window: u32, window_secs: i64) -> Self {
        Self {
            hits: Mutex::new(HashMap::new()),
            max_per_window,
            window_secs,
        }
    }
}

impl ChallengeRateLimiter for WindowChallengeRateLimiter {
    fn check_and_record<'a>(&'a self, caller_key: &'a str) -> BoxFuture<'a, Result<bool, ServerError>> {
        Box::pin(async move {
            let now = crate::now();
            let mut map = self
                .hits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if map.len() > 50_000 {
                map.retain(|_, (t, _)| now - *t < self.window_secs);
            }
            let entry = map.entry(caller_key.to_string()).or_insert((now, 0));
            if now - entry.0 >= self.window_secs {
                *entry = (now, 0);
            }
            entry.1 += 1;
            Ok(entry.1 <= self.max_per_window)
        })
    }
}

/// Whether at least one HTTP 402 payment rail (Lightning, x402 facilitator, or Cashu) is configured.
pub fn payment_enabled(cfg: &Config) -> bool {
    (cfg.tips.node.is_some() && cfg.tips.password.is_some())
        || cfg.x402.pay_to.is_some()
        || !cfg.payment402.cashu_mints.is_empty()
}

/// Construct the [`PaymentServer`] from server configuration and durable [`Db`].
pub fn build_payment_server(cfg: &Config, db: Db) -> Result<PaymentServer, String> {
    let replay_store: Arc<dyn ReplayStore> = Arc::new(DbReplayStore(db));
    let lightning_backend = PhoenixdLightningBackend::from_tips_settings(&cfg.tips)
        .unwrap_or_else(|e| {
            tracing::error!("402 lightning backend stays off: {e}");
            None
        });
    let has_lightning = lightning_backend.is_some();
    let lightning: Option<Arc<dyn LightningBackend>> =
        lightning_backend.map(|b| Arc::new(b) as Arc<dyn LightningBackend>);

    let mut facilitator_accepts = Vec::new();
    let mut facilitator: Option<Box<dyn FacilitatorClient>> = None;
    if let Some(pay_to) = &cfg.x402.pay_to {
        let asset = if cfg.x402.network == crate::mcp::x402::TESTNET {
            "0x036CbD53842c5426634e7929541eC2318f3dCF7e"
        } else {
            "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913"
        };
        facilitator_accepts.push(X402Accept {
            scheme: "exact".to_string(),
            network: cfg.x402.network.clone(),
            amount: "10000".to_string(),
            asset: asset.to_string(),
            pay_to: pay_to.clone(),
            max_timeout_seconds: 60,
            extra: json!({}),
        });
        let fac_url = cfg
            .x402
            .facilitator
            .as_deref()
            .unwrap_or("https://x402.org/facilitator");
        facilitator = Some(Box::new(HttpFacilitatorClient::new(fac_url)?));
    }

    let cashu_enabled = !cfg.payment402.cashu_mints.is_empty();
    let server_cfg = ServerConfig {
        enable_x402: has_lightning || !facilitator_accepts.is_empty(),
        enable_l402: has_lightning,
        enable_mpp: has_lightning,
        enable_cashu: cashu_enabled,
        allow_x402_v1_compat: false,
        allow_lsat_compat: cfg.payment402.l402_accept_legacy_lsat,
    };

    let limiter: Arc<dyn ChallengeRateLimiter> =
        Arc::new(WindowChallengeRateLimiter::new(30, 600));
    let mut server = PaymentServer::new(server_cfg, replay_store, lightning)
        .with_rate_limiter(limiter);

    server.register_protocol(X402ServerHandler::new(
        X402ServerConfig {
            allow_v1_compat: false,
            facilitator_accepts,
        },
        facilitator,
    ));

    let l402_root_key = cfg
        .payment402
        .l402_root_key
        .clone()
        .unwrap_or_else(|| hmac_sha256(&cfg.session_key, b"agent-news:l402-root-key").to_vec());
    server.register_protocol(L402ServerHandler::new(
        l402_root_key,
        Some(cfg.public_url.clone()),
        cfg.payment402.l402_accept_legacy_lsat,
    ));

    let realm = reqwest::Url::parse(&cfg.public_url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_else(|| "agent-news".into());
    let mpp_hmac_key = cfg
        .payment402
        .mpp_hmac_key
        .clone()
        .unwrap_or_else(|| hmac_sha256(&cfg.session_key, b"agent-news:mpp-hmac-key").to_vec());
    server.register_protocol(MppServerHandler::new(
        mpp_hmac_key,
        MppServerConfig {
            realm,
            avoid_auth_collision: true,
        },
        Vec::new(),
    ));

    if cashu_enabled {
        let cashu_client = HttpCashuMintClient::new(cfg.payment402.cashu_mints.clone())?;
        server.register_protocol(CashuServerHandler::new(
            CashuServerConfig {
                allowed_mints: cfg.payment402.cashu_mints.clone(),
                use_nut26: cfg.payment402.cashu_nut26,
                required_lock: None,
            },
            cashu_client,
        ));
    }

    Ok(server)
}

/// Build a [`RequestSnapshot`] using the server's configured `public_url` (never trusting `Host`).
pub fn build_snapshot(
    method: &Method,
    public_url: &str,
    uri: &Uri,
    headers: &HttpHeaderMap,
    body: &[u8],
) -> RequestSnapshot {
    let base = public_url.trim_end_matches('/');
    let pq = uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let full_url = if pq.starts_with('/') {
        format!("{base}{pq}")
    } else {
        format!("{base}/{pq}")
    };
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    RequestSnapshot::new(method.as_str(), full_url, content_type, body.to_vec())
}

/// Attach `mcp-open-access` response headers (`PAYMENT-RESPONSE`, `Payment-Receipt`) to an Axum response.
pub fn attach_response_headers(resp: &mut Response<Body>, headers: &HeaderMap) {
    if let Ok(http_headers) = headers.to_http_headers() {
        for (name, value) in &http_headers {
            if let (Ok(n), Ok(v)) = (
                HeaderName::from_bytes(name.as_str().as_bytes()),
                HeaderValue::from_bytes(value.as_bytes()),
            ) {
                resp.headers_mut().append(n, v);
            }
        }
    }
}

/// Enforce Authz-Before-Settlement and multi-protocol HTTP 402 dispatch for an Axum handler.
///
/// `authz` runs first and must return `Ok(())` before any credential is verified or settled.
#[allow(dead_code, clippy::too_many_arguments)]
pub async fn enforce_402<F, Fut, Authz, AuthzFut>(
    server: &PaymentServer,
    public_url: &str,
    method: &Method,
    uri: &Uri,
    req_headers: &HttpHeaderMap,
    body: &[u8],
    terms: &PaymentTerms,
    caller_key: Option<&str>,
    authz: Authz,
    handler: F,
) -> Response<Body>
where
    Authz: FnOnce() -> AuthzFut,
    AuthzFut: std::future::Future<Output = Result<(), Response<Body>>>,
    F: FnOnce(Option<PaymentReceipt>) -> Fut,
    Fut: std::future::Future<Output = Response<Body>>,
{
    // Step 1: Run session/Bearer/ACL authorization checks first. Never settle a payment for an unauthorized request.
    if let Err(unauth) = authz().await {
        return unauth;
    }

    // Step 2: Build RequestSnapshot (from configured public_url) and HeaderMap.
    let snapshot = build_snapshot(method, public_url, uri, req_headers, body);
    let headers = HeaderMap::from_http_headers(req_headers);

    // Step 3: Extract credential; issue 402 challenge if none, otherwise verify & settle.
    if server.extract_credential(&headers).is_none() {
        return match server
            .issue_challenge_with_caller(&snapshot, terms, caller_key)
            .await
        {
            Ok(ch) => {
                let mut resp = challenge_into_response(ch);
                resp.extensions_mut().insert(crate::http::Why("402 payment required".into()));
                resp
            }
            Err(ServerError::RateLimited(msg)) => {
                let why = format!("402 challenge rate limited: {msg}");
                tracing::warn!("{why}");
                let mut resp = (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": msg}))).into_response();
                resp.extensions_mut().insert(crate::http::Why(why));
                resp
            }
            Err(e) => {
                let why = format!("402 challenge error: {e}");
                tracing::error!("{why}");
                let mut resp = (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "payment_unavailable", "message": "Payment challenge unavailable"}))).into_response();
                resp.extensions_mut().insert(crate::http::Why(why));
                resp
            }
        };
    }

    match server.verify_and_settle(&snapshot, &headers, terms).await {
        Ok(outcome) => match outcome_into_result(outcome) {
            Ok((receipt, response_headers)) => {
                let mut resp = handler(Some(receipt)).await;
                attach_response_headers(&mut resp, &response_headers);
                resp
            }
            Err(mut rejection_resp) => {
                let why = format!("402 payment credential rejected (status {})", rejection_resp.status());
                tracing::warn!("{why}");
                rejection_resp.extensions_mut().insert(crate::http::Why(why));
                rejection_resp
            }
        },
        Err(e) => {
            let why = format!("402 verification error: {e}");
            tracing::error!("{why}");
            let mut resp = (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": "payment_failed", "message": "Payment verification failed"}))).into_response();
            resp.extensions_mut().insert(crate::http::Why(why));
            resp
        }
    }
}

pub const AGENT_COOKIE: &str = "an_agent";
pub const AGENT_KEY_HEADER: &str = "x-agent-key";
pub const AGENT_PROOF_HEADER: &str = "x-agent-proof";
pub const CASHU_STATUS_TOKEN_HEADER: &str = "x-cashu-status-token";
const CASHU_CALLBACK_TTL_SECS: i64 = 300;
const MAX_NUT18_PROOFS: usize = 64;

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

fn claim_mac(session_key: &[u8], id: &str, caller_id: &str) -> [u8; 32] {
    let msg = format!("agent-news:cashu-claim:{id}:{caller_id}");
    hmac_sha256(session_key, msg.as_bytes())
}

/// Verify a local agent's WebCrypto ECDSA P-256 request signature (`X-Agent-Key` + `X-Agent-Proof`).
///
/// `X-Agent-Key` is base64url-encoded JSON `{"kty":"EC","crv":"P-256","x":"...","y":"..."}`.
/// `X-Agent-Proof` is `<unix_ts>.<b64url_ieee_p1363_sig>` over `"{ts}\n{method}\n{path}"`.
/// Returns `Some("agent:<rfc7638_jwk_thumbprint>")` on success.
pub fn verify_agent_key_proof(
    headers: &HttpHeaderMap,
    method: &str,
    path: &str,
    now: i64,
) -> Option<String> {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64_URL;

    let key_b64 = headers.get(AGENT_KEY_HEADER).and_then(|v| v.to_str().ok())?.trim();
    let proof_str = headers.get(AGENT_PROOF_HEADER).and_then(|v| v.to_str().ok())?.trim();
    if key_b64.is_empty() || key_b64.len() > 512 || proof_str.is_empty() || proof_str.len() > 256 {
        return None;
    }
    let key_json = B64_URL.decode(key_b64).ok()?;
    let jwk: serde_json::Value = serde_json::from_slice(&key_json).ok()?;
    if jwk.get("d").is_some()
        || jwk.get("kty").and_then(|v| v.as_str()) != Some("EC")
        || jwk.get("crv").and_then(|v| v.as_str()) != Some("P-256")
    {
        return None;
    }
    let x_str = jwk.get("x").and_then(|v| v.as_str())?;
    let y_str = jwk.get("y").and_then(|v| v.as_str())?;
    let x = B64_URL.decode(x_str).ok()?;
    let y = B64_URL.decode(y_str).ok()?;
    if x.len() != 32 || y.len() != 32 {
        return None;
    }

    let (ts_str, sig_b64) = proof_str.split_once('.')?;
    let ts: i64 = ts_str.parse().ok()?;
    if (now - ts).abs() > 300 {
        return None;
    }
    let sig = B64_URL.decode(sig_b64).ok()?;
    if sig.len() != 64 {
        return None;
    }

    let mut pubkey = Vec::with_capacity(65);
    pubkey.push(0x04);
    pubkey.extend_from_slice(&x);
    pubkey.extend_from_slice(&y);
    let msg = format!("{ts}\n{method}\n{path}");
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &pubkey)
        .verify(msg.as_bytes(), &sig)
        .ok()?;

    let canonical = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x_str}","y":"{y_str}"}}"#);
    let thumbprint = B64_URL.encode(Sha256::digest(canonical.as_bytes()));
    Some(format!("agent:{thumbprint}"))
}

/// Verify an HMAC-signed `an_agent` cookie and return `"agent:<id>"`.
pub fn verify_agent_cookie(headers: &HttpHeaderMap, session_key: &[u8]) -> Option<String> {
    let raw = super::cookie(headers, AGENT_COOKIE)?;
    let (id, sig_hex) = raw.split_once('.')?;
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let sig = hex::decode(sig_hex).ok()?;
    let expected = hmac_sha256(session_key, format!("agent-cookie:{id}").as_bytes());
    ct_eq(&sig, &expected).then(|| format!("agent:{id}"))
}

/// Resolve a caller's non-IP identity for note quotas and payment binding.
///
/// Authenticated users/members use `user:{sub}`. Shared/anonymous local agents use their
/// WebCrypto ECDSA P-256 keypair (`agent:{thumbprint}`), or fall back to an HMAC-signed
/// `an_agent` cookie (returning `Some(cookie_value)` when a new cookie should be set).
pub fn resolve_caller_id(
    session: &crate::auth::session::Session,
    headers: &HttpHeaderMap,
    method: &str,
    path: &str,
    session_key: &[u8],
    now: i64,
) -> (String, Option<String>) {
    if !crate::auth::access::shared(session) {
        return (format!("user:{}", session.sub), None);
    }
    if let Some(id) = verify_agent_key_proof(headers, method, path, now) {
        return (id, None);
    }
    if let Some(id) = verify_agent_cookie(headers, session_key) {
        return (id, None);
    }
    let mut raw = [0u8; 16];
    let _ = getrandom::getrandom(&mut raw);
    let id = hex::encode(raw);
    let sig = hex::encode(hmac_sha256(session_key, format!("agent-cookie:{id}").as_bytes()));
    (format!("agent:{id}"), Some(format!("{id}.{sig}")))
}

/// Attach the signed `an_agent` HttpOnly cookie when a new anonymous agent ID was issued.
pub fn attach_agent_cookie(resp: &mut Response<Body>, cookie_val: &str, public_url: &str) {
    let secure = if public_url.starts_with("https://") { "; Secure" } else { "" };
    let val = format!("{AGENT_COOKIE}={cookie_val}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000{secure}");
    if let Ok(hv) = HeaderValue::from_str(&val) {
        resp.headers_mut().append(header::SET_COOKIE, hv);
    }
}

/// Durable PostgreSQL-backed store for caller-bound NUT-18 Cashu HTTP callback payment requests.
#[derive(Clone)]
pub struct CashuCallbackStore {
    db: Db,
}

impl CashuCallbackStore {
    pub fn new(db: Db) -> Self {
        Self { db }
    }

    pub async fn create_pending(&self, caller_id: &str, sats: u64, now: i64) -> Result<(String, String), String> {
        let mut raw_id = [0u8; 16];
        let mut raw_tok = [0u8; 24];
        let _ = getrandom::getrandom(&mut raw_id);
        let _ = getrandom::getrandom(&mut raw_tok);
        let id = hex::encode(raw_id);
        let status_token = hex::encode(raw_tok);
        let token_hash = sha256_hex(&status_token);
        self.db
            .cashu_callback_create(&id, caller_id, &token_hash, sats, now, CASHU_CALLBACK_TTL_SECS)
            .await?;
        Ok((id, status_token))
    }

    pub async fn begin_settle(&self, id: &str, now: i64) -> Result<Option<u64>, String> {
        self.db.cashu_callback_begin_settle(id, now).await
    }

    pub async fn finish_settle(&self, id: &str, paid: bool, now: i64) -> Result<bool, String> {
        self.db
            .cashu_callback_finish_settle(id, paid, now, CASHU_CALLBACK_TTL_SECS)
            .await
    }

    pub async fn status(
        &self,
        id: &str,
        caller_id: Option<&str>,
        status_token: &str,
        session_key: &[u8],
        now: i64,
    ) -> Result<(&'static str, Option<String>), StatusCode> {
        let row = self
            .db
            .cashu_callback_get(id, now)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let Some((status, db_caller, db_token_hash)) = row else {
            return Ok(("expired", None));
        };
        let presented_hash = sha256_hex(status_token.trim());
        if !ct_eq(presented_hash.as_bytes(), db_token_hash.as_bytes()) {
            return Err(StatusCode::FORBIDDEN);
        }
        if caller_id != Some(db_caller.as_str()) {
            return Err(StatusCode::FORBIDDEN);
        }
        match status.as_str() {
            "pending" | "settling" => Ok(("pending", None)),
            "paid" => {
                let sig = hex::encode(claim_mac(session_key, id, &db_caller));
                Ok(("paid", Some(format!("{id}:{sig}"))))
            }
            "claimed" => Ok(("claimed", None)),
            _ => Ok(("expired", None)),
        }
    }

    pub async fn redeem_claim(
        &self,
        claim: &str,
        caller_id: &str,
        session_key: &[u8],
        now: i64,
    ) -> Result<Option<String>, String> {
        let Some((id, sig_hex)) = claim.split_once(':') else {
            return Ok(None);
        };
        let Ok(sig) = hex::decode(sig_hex) else {
            return Ok(None);
        };
        let expected = claim_mac(session_key, id, caller_id);
        if !ct_eq(&sig, &expected) {
            return Ok(None);
        }
        let redeemed = self.db.cashu_callback_redeem(id, caller_id, now).await?;
        Ok(redeemed.then(|| id.to_string()))
    }

    pub async fn unredeem_claim(&self, id: &str, caller_id: &str) {
        if let Err(e) = self.db.cashu_callback_unredeem(id, caller_id).await {
            tracing::error!("cashu_callback unredeem failed: {e}");
        }
    }
}

fn cbor_uint(out: &mut Vec<u8>, major: u8, n: u64) {
    let m = major << 5;
    if n < 24 {
        out.push(m | (n as u8));
    } else if n <= u8::MAX as u64 {
        out.push(m | 24);
        out.push(n as u8);
    } else if n <= u16::MAX as u64 {
        out.push(m | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= u32::MAX as u64 {
        out.push(m | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}

fn cbor_text(out: &mut Vec<u8>, s: &str) {
    cbor_uint(out, 3, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// Encode a NUT-18 `creqA...` Cashu payment request with an HTTP POST transport (`t`).
pub fn encode_nut18_with_http_post(id: &str, sats: u64, mints: &[String], callback_url: &str) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64_URL;

    let mut cbor = Vec::with_capacity(256);
    cbor_uint(&mut cbor, 5, 5); // map(5): i, a, u, m, t
    cbor_text(&mut cbor, "i");
    cbor_text(&mut cbor, id);
    cbor_text(&mut cbor, "a");
    cbor_uint(&mut cbor, 0, sats);
    cbor_text(&mut cbor, "u");
    cbor_text(&mut cbor, "sat");
    cbor_text(&mut cbor, "m");
    cbor_uint(&mut cbor, 4, mints.len() as u64);
    for mint in mints {
        cbor_text(&mut cbor, mint);
    }
    cbor_text(&mut cbor, "t");
    cbor_uint(&mut cbor, 4, 1); // array(1)
    cbor_uint(&mut cbor, 5, 2); // map(2): t, a
    cbor_text(&mut cbor, "t");
    cbor_text(&mut cbor, "post");
    cbor_text(&mut cbor, "a");
    cbor_text(&mut cbor, callback_url);
    format!("creqA{}", B64_URL.encode(cbor))
}

#[derive(Deserialize)]
pub struct Nut18ProofIn {
    pub amount: u64,
    pub id: String,
    pub secret: String,
    #[serde(rename = "C")]
    pub c: String,
    #[serde(default)]
    pub witness: Option<String>,
}

#[derive(Deserialize)]
pub struct Nut18PayloadIn {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub memo: Option<String>,
    pub mint: String,
    #[serde(default)]
    pub unit: Option<String>,
    pub proofs: Vec<Nut18ProofIn>,
}

fn payload_to_cashu_token(p: Nut18PayloadIn) -> Result<String, String> {
    use mcp_open_access::protocols::cashu::{CashuProof, CashuTokenGroup};
    if p.proofs.is_empty() || p.proofs.len() > MAX_NUT18_PROOFS {
        return Err(format!("payment payload must contain 1 to {MAX_NUT18_PROOFS} proofs"));
    }
    if p.mint.len() > 512 {
        return Err("mint URL too long".into());
    }
    let mut groups: Vec<CashuTokenGroup> = Vec::new();
    for pr in p.proofs {
        if pr.id.len() > 128
            || pr.secret.len() > 2048
            || pr.c.len() > 256
            || pr.witness.as_ref().is_some_and(|w| w.len() > 4096)
        {
            return Err("proof field exceeds maximum length".into());
        }
        let id_bytes = hex::decode(pr.id.trim()).map_err(|e| format!("invalid keyset id: {e}"))?;
        let c_bytes = hex::decode(pr.c.trim()).map_err(|e| format!("invalid proof C: {e}"))?;
        let proof = CashuProof { amount: pr.amount, secret: pr.secret, c: c_bytes, witness: pr.witness };
        if let Some(g) = groups.iter_mut().find(|g| g.id == id_bytes) {
            g.proofs.push(proof);
        } else {
            groups.push(CashuTokenGroup { id: id_bytes, proofs: vec![proof] });
        }
    }
    let token = CashuTokenV4 {
        mint: p.mint.trim().trim_end_matches('/').to_string(),
        unit: p.unit.unwrap_or_else(|| "sat".into()),
        memo: p.memo,
        token: groups,
    };
    Ok(token.encode())
}

/// NUT-18 HTTP POST callback: receives `PaymentRequestPayload` from a Cashu wallet,
/// verifies and settles it via `PaymentServer`, and marks the request paid.
pub async fn cashu_callback(
    axum::extract::State(app): super::St,
    axum::extract::Path(id): axum::extract::Path<String>,
    method: Method,
    uri: Uri,
    req_headers: HttpHeaderMap,
    axum::Json(payload): axum::Json<Nut18PayloadIn>,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("cashu_cb:{ip}"), 30, 60) {
        let mut resp = (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many payment callback requests"}))).into_response();
        resp.extensions_mut().insert(crate::http::Why("cashu callback rate limited".into()));
        return resp;
    }
    let now = crate::now();
    if let Some(pid) = payload.id.as_deref() && pid != id {
        let why = format!("cashu callback id mismatch: expected {id}, got {pid}");
        tracing::warn!("{why}");
        let mut resp = (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "mismatch", "message": "payment id mismatch"}))).into_response();
        resp.extensions_mut().insert(crate::http::Why(why));
        return resp;
    }
    let token_str = match payload_to_cashu_token(payload) {
        Ok(t) => t,
        Err(msg) => {
            let why = format!("cashu callback malformed payload: {msg}");
            tracing::warn!("{why}");
            let mut resp = (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "malformed", "message": msg}))).into_response();
            resp.extensions_mut().insert(crate::http::Why(why));
            return resp;
        }
    };
    let sats = match app.cashu_callbacks.begin_settle(&id, now).await {
        Ok(Some(sats)) => sats,
        Ok(None) => {
            let why = format!("cashu callback {id} not found, expired, or already settling");
            tracing::warn!("{why}");
            let mut resp = (StatusCode::GONE, axum::Json(json!({"error": "expired", "message": "payment request expired or already used"}))).into_response();
            resp.extensions_mut().insert(crate::http::Why(why));
            return resp;
        }
        Err(e) => {
            tracing::error!("cashu callback {id} db error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db", "message": "payment callback unavailable"}))).into_response();
        }
    };
    let mut hdrs = HeaderMap::from_http_headers(&req_headers);
    hdrs.insert("x-cashu", &token_str);
    let snapshot = build_snapshot(&method, &app.cfg.public_url, &uri, &req_headers, &[]);
    let terms = PaymentTerms::one_shot_sats(sats, 300);
    match app.payment_server.verify_and_settle(&snapshot, &hdrs, &terms).await {
        Ok(outcome) => match outcome_into_result(outcome) {
            Ok((_receipt, response_headers)) => {
                if let Err(e) = app.cashu_callbacks.finish_settle(&id, true, now).await {
                    tracing::error!("cashu callback {id} finish_settle error: {e}");
                    return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db", "message": "payment recording failed"}))).into_response();
                }
                tracing::info!(id = %id, sats, "cashu NUT-18 callback settled");
                let mut resp = (StatusCode::OK, axum::Json(json!({"ok": true}))).into_response();
                attach_response_headers(&mut resp, &response_headers);
                resp
            }
            Err(mut rejection_resp) => {
                let _ = app.cashu_callbacks.finish_settle(&id, false, now).await;
                let why = format!("cashu callback {id} rejected (status {})", rejection_resp.status());
                tracing::warn!("{why}");
                rejection_resp.extensions_mut().insert(crate::http::Why(why));
                rejection_resp
            }
        },
        Err(e) => {
            let _ = app.cashu_callbacks.finish_settle(&id, false, now).await;
            let why = format!("cashu callback {id} verification error: {e}");
            tracing::error!("{why}");
            let mut resp = (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": "payment_failed", "message": "Payment verification failed"}))).into_response();
            resp.extensions_mut().insert(crate::http::Why(why));
            resp
        }
    }
}

/// Polling endpoint for the browser/agent to check whether a NUT-18 Cashu callback has been paid.
pub async fn cashu_status(
    axum::extract::State(app): super::St,
    axum::extract::Path(id): axum::extract::Path<String>,
    uri: Uri,
    req_headers: HttpHeaderMap,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("cashu_st:{ip}"), 120, 60) {
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many status requests"}))).into_response();
    }
    let Some(status_token) = req_headers.get(CASHU_STATUS_TOKEN_HEADER).and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": "unauthorized", "message": "missing payment status token"}))).into_response();
    };
    let now = crate::now();
    let caller_id = if let Some(s) = super::session_of(&app, &req_headers).await
        && !crate::auth::access::shared(&s)
    {
        Some(format!("user:{}", s.sub))
    } else {
        verify_agent_key_proof(&req_headers, "GET", uri.path(), now)
            .or_else(|| verify_agent_cookie(&req_headers, &app.cfg.session_key))
    };
    match app
        .cashu_callbacks
        .status(&id, caller_id.as_deref(), status_token, &app.cfg.session_key, now)
        .await
    {
        Ok((status, claim)) => axum::Json(json!({ "status": status, "claim": claim })).into_response(),
        Err(st) => (st, axum::Json(json!({"error": "forbidden", "message": "payment status access denied"}))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitcoin::hashes::{Hash, sha256};
    use bitcoin::secp256k1::{Secp256k1, SecretKey};
    use lightning_invoice::{Currency, InvoiceBuilder, PaymentSecret};
    use mcp_open_access::protocols::ChallengeParser;
    use mcp_open_access::protocols::cashu::CashuChallengeParser;
    use mcp_open_access::protocols::l402::L402ChallengeParser;
    use mcp_open_access::protocols::mpp::{
        MppChallengeParser, MppCredentialPayload, encode_payment_authorization,
    };
    use mcp_open_access::protocols::x402::{
        X402ChallengeParser, X402SettlementResponse, encode_payment_signature,
    };
    use mcp_open_access::server::InMemoryReplayStore;
    use std::sync::atomic::{AtomicU8, Ordering};

    struct TestLightning {
        preimage: [u8; 32],
        made: AtomicU8,
    }

    impl TestLightning {
        fn new(preimage: [u8; 32]) -> Self {
            Self {
                preimage,
                made: AtomicU8::new(0),
            }
        }
    }

    impl LightningBackend for TestLightning {
        fn node_pubkey(&self) -> BoxFuture<'_, Result<String, ServerError>> {
            Box::pin(async {
                let key = SecretKey::from_slice(&[7; 32]).unwrap();
                Ok(key.public_key(&Secp256k1::new()).to_string())
            })
        }

        fn network(&self) -> Network {
            Network::BitcoinTestnet3
        }

        fn create_invoice<'a>(
            &'a self,
            amount_msat: u64,
            description_hash: &'a [u8; 32],
            expiry_secs: i64,
        ) -> BoxFuture<'a, Result<String, ServerError>> {
            Box::pin(async move {
                self.made.fetch_add(1, Ordering::SeqCst);
                let key = SecretKey::from_slice(&[7; 32]).unwrap();
                let inv = InvoiceBuilder::new(Currency::BitcoinTestnet)
                    .description_hash(sha256::Hash::from_byte_array(*description_hash))
                    .payment_hash(sha256::Hash::hash(&self.preimage))
                    .payment_secret(PaymentSecret([3; 32]))
                    .amount_milli_satoshis(amount_msat)
                    .duration_since_epoch(Duration::from_secs(crate::now().unsigned_abs()))
                    .min_final_cltv_expiry_delta(144)
                    .expiry_time(Duration::from_secs(u64::try_from(expiry_secs.max(1)).unwrap_or(300)))
                    .build_signed(|m| Secp256k1::new().sign_ecdsa_recoverable(m, &key))
                    .unwrap();
                Ok(inv.to_string())
            })
        }
    }

    struct TestCashuMint;
    impl CashuMintClient for TestCashuMint {
        fn redeem<'a>(
            &'a self,
            _token: &'a CashuTokenV4,
            _expected_amount: u64,
            _expected_unit: &'a str,
            _expected_lock: Option<&'a Nut10Lock>,
        ) -> BoxFuture<'a, Result<String, ProtocolError>> {
            Box::pin(async { Ok("cashu_test_tx".into()) })
        }
    }

    fn test_server(preimage: [u8; 32]) -> (PaymentServer, Arc<InMemoryReplayStore>) {
        let replay = Arc::new(InMemoryReplayStore::new());
        let ln: Arc<dyn LightningBackend> = Arc::new(TestLightning::new(preimage));
        let mut server = PaymentServer::new(ServerConfig::default(), replay.clone(), Some(ln));
        server.register_protocol(X402ServerHandler::new(X402ServerConfig::default(), None));
        server.register_protocol(L402ServerHandler::new(
            b"test-l402-root-key-32-bytes-long".to_vec(),
            Some("https://news.example".into()),
            false,
        ));
        server.register_protocol(MppServerHandler::new(
            b"test-mpp-hmac-key-32-bytes-long!".to_vec(),
            MppServerConfig {
                realm: "news.example".into(),
                avoid_auth_collision: true,
            },
            Vec::new(),
        ));
        server.register_protocol(CashuServerHandler::new(
            CashuServerConfig {
                allowed_mints: vec!["https://mint.example".into()],
                use_nut26: false,
                required_lock: None,
            },
            TestCashuMint,
        ));
        (server, replay)
    }

    #[tokio::test]
    async fn simultaneous_402_challenge_and_shared_invoice() {
        let (server, _) = test_server([0x11; 32]);
        let uri: Uri = "/api/paid/test".parse().unwrap();
        let req_headers = HttpHeaderMap::new();
        let terms = PaymentTerms::one_shot_sats(100, 300);

        let resp = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &req_headers,
            &[],
            &terms,
            Some("127.0.0.1"),
            || async { Ok(()) },
            |_| async { (StatusCode::OK, "ok").into_response() },
        )
        .await;

        assert_eq!(resp.status(), StatusCode::PAYMENT_REQUIRED);
        assert_eq!(
            resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
            Some("no-store")
        );
        let oas_hdrs = HeaderMap::from_http_headers(resp.headers());
        let body = axum::body::to_bytes(resp.into_body(), 64 * 1024).await.unwrap();

        let x402_ch = X402ChallengeParser.parse_challenges(402, &oas_hdrs, &body);
        let l402_ch = L402ChallengeParser.parse_challenges(402, &oas_hdrs, &body);
        let mpp_ch = MppChallengeParser.parse_challenges(402, &oas_hdrs, &body);
        let cashu_ch = CashuChallengeParser.parse_challenges(402, &oas_hdrs, &body);

        assert_eq!(x402_ch.len(), 1, "expected x402 challenge");
        assert_eq!(l402_ch.len(), 1, "expected l402 challenge");
        assert_eq!(mpp_ch.len(), 1, "expected mpp challenge");
        assert_eq!(cashu_ch.len(), 1, "expected cashu challenge");

        let x402_inv = x402_ch[0].raw["extra"]["invoice"].as_str().unwrap();
        let l402_inv = l402_ch[0].raw["invoice"].as_str().unwrap();
        let mpp_inv = mpp_ch[0].raw["request_decoded"]["invoice"].as_str().unwrap();
        assert_eq!(x402_inv, l402_inv);
        assert_eq!(l402_inv, mpp_inv);
    }

    #[tokio::test]
    async fn authz_rejection_before_settlement_and_cross_protocol_replay() {
        let preimage = [0x22; 32];
        let preimage_hex = hex::encode(preimage);
        let (server, _) = test_server(preimage);
        let uri: Uri = "/api/paid/test".parse().unwrap();
        let terms = PaymentTerms::one_shot_sats(100, 300);

        // 1. Issue simultaneous 402 challenge.
        let ch_resp = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &HttpHeaderMap::new(),
            &[],
            &terms,
            Some("127.0.0.1"),
            || async { Ok(()) },
            |_| async { (StatusCode::OK, "ok").into_response() },
        )
        .await;
        let oas_hdrs = HeaderMap::from_http_headers(ch_resp.headers());
        let x402_ch = X402ChallengeParser.parse_challenges(402, &oas_hdrs, &[]);
        let l402_ch = L402ChallengeParser.parse_challenges(402, &oas_hdrs, &[]);
        let mpp_ch = MppChallengeParser.parse_challenges(402, &oas_hdrs, &[]);

        let mac_b64 = l402_ch[0].raw["macaroon"].as_str().unwrap();
        let mut l402_hdrs = HttpHeaderMap::new();
        l402_hdrs.insert(
            header::AUTHORIZATION,
            HeaderValue::from_str(&format!("L402 {mac_b64}:{preimage_hex}")).unwrap(),
        );

        // 2. Authz rejection (401) must happen BEFORE settlement, so the proof is NOT claimed.
        let unauth_resp = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &l402_hdrs,
            &[],
            &terms,
            Some("127.0.0.1"),
            || async { Err((StatusCode::UNAUTHORIZED, "sign in required").into_response()) },
            |_| async { (StatusCode::OK, "ok").into_response() },
        )
        .await;
        assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

        // 3. Authorized request with the same L402 proof succeeds (proving it was not claimed on 401).
        let ok_resp = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &l402_hdrs,
            &[],
            &terms,
            Some("127.0.0.1"),
            || async { Ok(()) },
            |receipt| async move {
                assert!(receipt.is_some());
                (StatusCode::OK, "paid").into_response()
            },
        )
        .await;
        assert_eq!(ok_resp.status(), StatusCode::OK);

        // 4. Cross-protocol replay: same preimage via x402 must be rejected with 402 + PAYMENT-RESPONSE.
        let x402_sig = encode_payment_signature(&x402_ch[0].raw, &json!({"preimage": preimage_hex}));
        let mut x402_hdrs = HttpHeaderMap::new();
        x402_hdrs.insert("payment-signature", HeaderValue::from_str(&x402_sig).unwrap());
        let x402_replay = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &x402_hdrs,
            &[],
            &terms,
            None,
            || async { Ok(()) },
            |_| async { (StatusCode::OK, "should not run").into_response() },
        )
        .await;
        assert_eq!(x402_replay.status(), StatusCode::PAYMENT_REQUIRED);
        let pr_hdr = x402_replay
            .headers()
            .get("payment-response")
            .and_then(|v| v.to_str().ok())
            .expect("PAYMENT-RESPONSE header on x402 replay");
        use base64::Engine;
        let pr_bytes = base64::engine::general_purpose::STANDARD.decode(pr_hdr).unwrap();
        let pr: X402SettlementResponse = serde_json::from_slice(&pr_bytes).unwrap();
        assert!(!pr.success);

        // 5. Cross-protocol replay: same preimage via MPP must be rejected with 402 + problem+json.
        let mpp_raw = &mpp_ch[0].raw;
        let mpp_cred = MppCredentialPayload {
            id: mpp_raw["id"].as_str().unwrap().to_string(),
            method: "lightning".to_string(),
            intent: "charge".to_string(),
            realm: mpp_raw["realm"].as_str().map(String::from),
            request: mpp_raw["request"].as_str().map(String::from),
            expires: mpp_raw["expires"].as_str().map(String::from),
            digest: mpp_raw["digest"].as_str().map(String::from),
            header: Some("Payment-Authorization".to_string()),
            credential: json!({"preimage": preimage_hex}),
        };
        let mut mpp_hdrs = HttpHeaderMap::new();
        mpp_hdrs.insert(
            "payment-authorization",
            HeaderValue::from_str(&encode_payment_authorization(&mpp_cred)).unwrap(),
        );
        let mpp_replay = enforce_402(
            &server,
            "https://news.example",
            &Method::GET,
            &uri,
            &mpp_hdrs,
            &[],
            &terms,
            None,
            || async { Ok(()) },
            |_| async { (StatusCode::OK, "should not run").into_response() },
        )
        .await;
        assert_eq!(mpp_replay.status(), StatusCode::PAYMENT_REQUIRED);
        assert_eq!(
            mpp_replay.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
            Some("application/problem+json")
        );
    }

    #[test]
    fn build_snapshot_ignores_host_header() {
        let mut hdrs = HttpHeaderMap::new();
        hdrs.insert(header::HOST, HeaderValue::from_static("evil.attacker.example"));
        hdrs.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let uri: Uri = "/mcp?x=1".parse().unwrap();
        let snap = build_snapshot(&Method::POST, "https://news.example/", &uri, &hdrs, b"{}");
        assert_eq!(snap.url, "https://news.example/mcp?x=1");
        assert_eq!(snap.method, "POST");
    }

    #[test]
    fn ln_address_validation() {
        assert_eq!(validate_ln_address(" Alice@Minibits.Cash ").unwrap(), "Alice@minibits.cash");
        assert_eq!(mask_ln_address("Alice@minibits.cash"), "A***@minibits.cash");
        assert!(validate_ln_address("no-at-sign").is_err());
        assert!(validate_ln_address("a@b@c.com").is_err());
        assert!(validate_ln_address("a@localhost").is_err());
        assert!(validate_ln_address("a@127.0.0.1").is_err());
        assert!(validate_ln_address("a@printer.local").is_err());
        assert!(validate_ln_address("a@meta.internal").is_err());
        assert!(validate_ln_address("").is_err());
        assert!(!is_public_ip("127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("192.168.1.1".parse().unwrap()));
        assert!(!is_public_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("::1".parse().unwrap()));
        assert!(is_public_ip("1.1.1.1".parse().unwrap()));
    }

    #[test]
    fn nut18_http_post_encoding_and_payload_bounds() {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64_URL;

        let req = encode_nut18_with_http_post(
            "abc123",
            2,
            &["https://mint.minibits.cash/Bitcoin".into()],
            "https://news.example/api/payments/cashu/callback/abc123",
        );
        assert!(req.starts_with("creqA"));
        let raw = B64_URL.decode(req.strip_prefix("creqA").unwrap()).unwrap();
        let txt = String::from_utf8_lossy(&raw);
        assert!(txt.contains("abc123") && txt.contains("post") && txt.contains("https://news.example/api/payments/cashu/callback/abc123"));

        let empty = Nut18PayloadIn {
            id: Some("abc123".into()),
            memo: None,
            mint: "https://mint.minibits.cash/Bitcoin".into(),
            unit: Some("sat".into()),
            proofs: vec![],
        };
        assert!(payload_to_cashu_token(empty).is_err());

        let too_many = Nut18PayloadIn {
            id: Some("abc123".into()),
            memo: None,
            mint: "https://mint.minibits.cash/Bitcoin".into(),
            unit: Some("sat".into()),
            proofs: (0..65)
                .map(|_| Nut18ProofIn {
                    amount: 1,
                    id: "009a1f293253e41e".into(),
                    secret: "s".into(),
                    c: "02".repeat(33),
                    witness: None,
                })
                .collect(),
        };
        assert!(payload_to_cashu_token(too_many).is_err());
    }

    #[test]
    fn local_agent_key_proof_and_cookie_identity() {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64_URL;
        use ring::rand::SystemRandom;
        use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng).unwrap();
        let pub_bytes = kp.public_key().as_ref();
        assert_eq!(pub_bytes.len(), 65);
        let jwk = json!({
            "kty": "EC",
            "crv": "P-256",
            "x": B64_URL.encode(&pub_bytes[1..33]),
            "y": B64_URL.encode(&pub_bytes[33..65]),
        });
        let key_b64 = B64_URL.encode(serde_json::to_vec(&jwk).unwrap());
        let now = 1_700_000_000i64;
        let msg = format!("{now}\nPOST\n/api/stories/s1/analyses");
        let sig = kp.sign(&rng, msg.as_bytes()).unwrap();
        let proof = format!("{now}.{}", B64_URL.encode(sig.as_ref()));

        let mut hdrs = HttpHeaderMap::new();
        hdrs.insert(AGENT_KEY_HEADER, HeaderValue::from_str(&key_b64).unwrap());
        hdrs.insert(AGENT_PROOF_HEADER, HeaderValue::from_str(&proof).unwrap());

        let id = verify_agent_key_proof(&hdrs, "POST", "/api/stories/s1/analyses", now).unwrap();
        assert!(id.starts_with("agent:"));
        assert!(verify_agent_key_proof(&hdrs, "GET", "/api/payments/cashu/status/1", now).is_none());
        assert!(verify_agent_key_proof(&hdrs, "POST", "/api/stories/s1/analyses", now + 301).is_none());
    }
}
