//! Multi-protocol HTTP 402 ("Payment Required") server built on `mcp-open-access`.
//!
//! Supports simultaneous challenges and verification across:
//! - `x402` (Lightning `lnbtc` + optional EVM/Solana facilitator rails)
//! - `L402` (HMAC-SHA256 macaroons + BOLT11 preimage)
//! - `MPP` (IETF `Payment` scheme with HMAC-SHA256 challenge binding)
//! - `Cashu` (NUT-24 `X-Cashu` with NUT-18/NUT-26 requests and `cashuB` v4 tokens)

pub mod agent_auth;
pub mod backends;
pub mod cashu_callback;
pub mod nostr;
pub mod rate_limit;

pub use agent_auth::{
    CASHU_STATUS_TOKEN_HEADER, McpCaller, address_id, attach_agent_cookie, ct_eq, resolve_caller_id, resolve_mcp_caller, verify_agent_key_proof,
};
pub use backends::{
    CashuForwardResult, DbReplayStore, HttpCashuMintClient,
    HttpFacilitatorClient, PhoenixdLightningBackend, Settings, mask_ln_address,
    validate_ln_address,
};
pub use cashu_callback::{
    CashuCallbackStore, cashu_callback, cashu_lightning_quote, cashu_lightning_status,
    cashu_status, encode_nut18_with_http_post, lnurl_invoice, lnurl_status,
};
pub use rate_limit::WindowChallengeRateLimiter;

use crate::config::Config;
use crate::storage::Db;
use axum::body::Body;
use axum::response::IntoResponse;
use axum::http::{HeaderMap as HttpHeaderMap, HeaderName, HeaderValue, Method, Response, StatusCode, Uri, header};
use mcp_open_access::core::{HeaderMap, PaymentReceipt, PaymentTerms, RequestSnapshot, hmac_sha256};
use serde_json::json;
use mcp_open_access::protocols::cashu::{CashuServerConfig, CashuServerHandler};
use mcp_open_access::protocols::l402::L402ServerHandler;
use mcp_open_access::protocols::mpp::{MppServerConfig, MppServerHandler};
use mcp_open_access::protocols::x402::{FacilitatorClient, X402Accept, X402ServerConfig, X402ServerHandler};
use mcp_open_access::protocols::ReplayStore;
use mcp_open_access::server::axum::{challenge_into_response, outcome_into_result};
use mcp_open_access::server::{ChallengeRateLimiter, LightningBackend, PaymentServer, ServerConfig, ServerError};
use std::sync::Arc;

/// Whether at least one HTTP 402 payment rail (Lightning, x402 facilitator, or Cashu) is configured.
pub fn payment_enabled(cfg: &Config) -> bool {
    cfg.payment_test && ((cfg.tips.node.is_some() && cfg.tips.password.is_some())
        || cfg.x402.pay_to.is_some()
        || !cfg.payment402.cashu_mints.is_empty())
}

/// Construct the [`PaymentServer`] from server configuration and durable [`Db`].
pub fn build_payment_server(
    cfg: &Config,
    db: Db,
    mcp_tip: Option<&crate::mcp::open_tip::OpenTip>,
) -> Result<PaymentServer, String> {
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
        let mut cashu_client = HttpCashuMintClient::new(cfg.payment402.cashu_mints.clone())?;
        if let Some(tip) = mcp_tip {
            cashu_client = cashu_client
                .with_wallet_ln_address(tip.wallet_ln_address_ref())
                .with_forward_hook(tip.forward_hook());
        }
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


#[cfg(test)]
mod tests {
    use super::*;
    use super::agent_auth::{AGENT_KEY_HEADER, AGENT_PROOF_HEADER};
    use super::backends::is_public_ip;
    use super::cashu_callback::{Nut18PayloadIn, Nut18ProofIn, payload_to_cashu_token};
    use mcp_open_access::BoxFuture;
    use mcp_open_access::core::Network;
    use mcp_open_access::protocols::ProtocolError;
    use mcp_open_access::protocols::cashu::{CashuMintClient, CashuTokenV4, Nut10Lock};
    use std::time::Duration;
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
            Some("Agent News: publish a review note past the daily free limit"),
        );
        assert!(req.starts_with("creqA"));
        let raw = B64_URL.decode(req.strip_prefix("creqA").unwrap()).unwrap();
        let txt = String::from_utf8_lossy(&raw);
        assert!(txt.contains("abc123") && txt.contains("post") && txt.contains("https://news.example/api/payments/cashu/callback/abc123"));
        assert!(txt.contains("Agent News: publish a review note past the daily free limit"));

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
