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

/// HTTP [`CashuMintClient`] that redeems/swaps proofs against allowlisted Cashu mints.
pub struct HttpCashuMintClient {
    allowed_mints: Vec<String>,
    http: reqwest::Client,
}

impl HttpCashuMintClient {
    pub fn new(allowed_mints: Vec<String>) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| format!("cashu http client: {e}"))?;
        let allowed_mints = allowed_mints
            .into_iter()
            .map(|m| m.trim().trim_end_matches('/').to_string())
            .filter(|m| !m.is_empty())
            .collect();
        Ok(Self { allowed_mints, http })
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

            let mut hasher = Sha256::new();
            hasher.update(mint.as_bytes());
            for group in &token.token {
                for proof in &group.proofs {
                    hasher.update(proof.secret.as_bytes());
                }
            }
            Ok(format!("cashu:{}", hex::encode(hasher.finalize())))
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
            Ok(ch) => challenge_into_response(ch),
            Err(ServerError::RateLimited(msg)) => {
                (StatusCode::TOO_MANY_REQUESTS, msg).into_response()
            }
            Err(e) => {
                tracing::error!("402 challenge error: {e}");
                (StatusCode::SERVICE_UNAVAILABLE, "payment challenge unavailable").into_response()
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
            Err(rejection_resp) => rejection_resp,
        },
        Err(e) => {
            tracing::error!("402 verification error: {e}");
            (StatusCode::BAD_GATEWAY, "payment verification failed").into_response()
        }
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
}
