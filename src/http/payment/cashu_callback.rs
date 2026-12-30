//! PostgreSQL-backed Cashu NUT-18 HTTP callback store, CBOR encoder, and HTTP handlers.

use super::agent_auth::{
    CASHU_CALLBACK_TTL_SECS, CASHU_STATUS_TOKEN_HEADER, MAX_NUT18_PROOFS, claim_mac, ct_eq,
    sha256_hex, verify_agent_cookie, verify_agent_key_proof,
};
use super::{attach_response_headers, build_snapshot};
use crate::http::{St, session_of};
use crate::storage::Db;
use axum::body::Body;
use axum::http::{HeaderMap as HttpHeaderMap, Method, Response, StatusCode, Uri};
use axum::response::IntoResponse;
use mcp_open_access::core::{HeaderMap, PaymentTerms};
use mcp_open_access::protocols::cashu::CashuTokenV4;
use mcp_open_access::server::VerificationOutcome;
use mcp_open_access::server::axum::rejection_into_response;
use serde::Deserialize;
use serde_json::json;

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

    #[allow(clippy::too_many_arguments)]
    pub async fn create_pending_ext(
        &self,
        caller_id: &str,
        sats: u64,
        kind: &str,
        mint: Option<&str>,
        quote_id: Option<&str>,
        verify_url: Option<&str>,
        now: i64,
    ) -> Result<(String, String), String> {
        let mut raw_id = [0u8; 16];
        let mut raw_tok = [0u8; 24];
        let _ = getrandom::getrandom(&mut raw_id);
        let _ = getrandom::getrandom(&mut raw_tok);
        let id = hex::encode(raw_id);
        let status_token = hex::encode(raw_tok);
        let token_hash = sha256_hex(&status_token);
        self.db
            .cashu_callback_create_ext(
                &id,
                caller_id,
                &token_hash,
                sats,
                kind,
                mint,
                quote_id,
                verify_url,
                now,
                CASHU_CALLBACK_TTL_SECS,
            )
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

    /// Use a payment this caller made and hasn't used, without its claim: an agent on
    /// `/mcp` pays the request it was given and calls the tool again. Returns its id.
    pub async fn redeem_paid(&self, caller_id: &str, now: i64) -> Result<Option<String>, String> {
        self.db.cashu_callback_redeem_paid(caller_id, now).await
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

/// Encode a NUT-18 `creqA...` Cashu payment request with an HTTP POST transport (`t`)
/// and an optional human-readable description (`d`).
pub fn encode_nut18_with_http_post(
    id: &str,
    sats: u64,
    mints: &[String],
    callback_url: &str,
    description: Option<&str>,
) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64_URL;

    let desc = description.map(str::trim).filter(|s| !s.is_empty());
    let mut cbor = Vec::with_capacity(256);
    cbor_uint(&mut cbor, 5, if desc.is_some() { 6 } else { 5 }); // map: i, a, u, m, [d], t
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
    if let Some(d) = desc {
        cbor_text(&mut cbor, "d");
        cbor_text(&mut cbor, d);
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

pub(super) fn payload_to_cashu_token(p: Nut18PayloadIn) -> Result<String, String> {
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
        unit: p.unit.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| "sat".into()),
        memo: p.memo,
        token: groups,
    };
    Ok(token.encode())
}

/// NUT-18 HTTP POST callback: receives `PaymentRequestPayload` from a Cashu wallet,
/// verifies and settles it via `PaymentServer`, and marks the request paid.
pub async fn cashu_callback(
    axum::extract::State(app): St,
    axum::extract::Path(id): axum::extract::Path<String>,
    method: Method,
    uri: Uri,
    req_headers: HttpHeaderMap,
    body: axum::body::Bytes,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("cashu_cb:{ip}"), 30, 60) {
        let mut resp = (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many payment callback requests"}))).into_response();
        resp.extensions_mut().insert(crate::http::Why("cashu callback rate limited".into()));
        return resp;
    }
    let payload: Nut18PayloadIn = match serde_json::from_slice(&body) {
        Ok(p) => p,
        Err(e) => {
            let ct = req_headers
                .get(axum::http::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("none");
            let why = format!("cashu callback {id} invalid json (content-type={ct}): {e}");
            tracing::warn!("{why}");
            let mut resp = (StatusCode::BAD_REQUEST, axum::Json(json!({"error": "malformed", "message": "invalid payment payload"}))).into_response();
            resp.extensions_mut().insert(crate::http::Why(why));
            return resp;
        }
    };
    let now = crate::now();
    if let Some(pid) = payload.id.as_deref() && !pid.is_empty() && pid != id {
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
        Ok(VerificationOutcome::Accepted { response_headers, .. }) => {
            if let Err(e) = app.cashu_callbacks.finish_settle(&id, true, now).await {
                tracing::error!("cashu callback {id} finish_settle error: {e}");
                return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db", "message": "payment recording failed"}))).into_response();
            }
            tracing::info!(id = %id, sats, "cashu NUT-18 callback settled");
            let mut resp = (StatusCode::OK, axum::Json(json!({"ok": true}))).into_response();
            attach_response_headers(&mut resp, &response_headers);
            resp
        }
        Ok(VerificationOutcome::Rejected { status, headers, body, content_type, reason }) => {
            let _ = app.cashu_callbacks.finish_settle(&id, false, now).await;
            let why = format!("cashu callback {id} rejected (status {status}): {reason}");
            tracing::warn!("{why}");
            let mut resp = rejection_into_response(status, &headers, body, &content_type);
            resp.extensions_mut().insert(crate::http::Why(why));
            resp
        }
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
    axum::extract::State(app): St,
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
    let caller_id = if let Some(s) = session_of(&app, &req_headers).await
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

/// Create a Cashu NUT-04 Lightning mint quote (`POST /api/payments/cashu/lightning-quote`).
pub async fn cashu_lightning_quote(
    axum::extract::State(app): St,
    uri: Uri,
    req_headers: HttpHeaderMap,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("cashu_lnq:{ip}"), 20, 60) {
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many payment requests"}))).into_response();
    }
    let Some(tip) = app.mcp_tip.as_ref() else {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "disabled", "message": "ecash tipping is not configured"}))).into_response();
    };
    let Some(mint) = tip.cashu_mints().first().cloned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "no_mint", "message": "no Cashu mint configured"}))).into_response();
    };
    let Some(client) = tip.cashu_client() else {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "no_mint", "message": "no Cashu mint configured"}))).into_response();
    };
    let now = crate::now();
    let s = session_of(&app, &req_headers).await;
    let dummy_s = s.unwrap_or_else(|| crate::http::Session {
        sub: "visitor".into(),
        cred: String::new(),
        exp: 0,
    });
    let (caller_id, new_cookie) =
        super::agent_auth::resolve_caller_id(&dummy_s, &req_headers, "POST", uri.path(), &app.cfg.session_key, now);
    let sats = tip.sats().clamp(1, 1_000_000);
    let (quote_id, bolt11) = match client.create_mint_quote(&mint, sats, "sat").await {
        Ok(q) => q,
        Err(e) => {
            tracing::error!("NUT-04 mint quote error: {e}");
            return (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": "mint_error", "message": "could not create Lightning invoice"}))).into_response();
        }
    };
    let (id, status_token) = match app
        .cashu_callbacks
        .create_pending_ext(&caller_id, sats, "nut04", Some(&mint), Some(&quote_id), None, now)
        .await
    {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("cashu_callbacks create_pending_ext error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db", "message": "payment recording unavailable"}))).into_response();
        }
    };
    let mut resp = axum::Json(json!({
        "id": id,
        "statusToken": status_token,
        "bolt11": bolt11,
        "sats": sats,
        "mint": mint,
    }))
    .into_response();
    if let Some(c) = new_cookie {
        super::agent_auth::attach_agent_cookie(&mut resp, &c, &app.cfg.public_url);
    }
    resp
}

/// Poll a NUT-04 Lightning mint quote and mint/save the ecash token once paid.
pub async fn cashu_lightning_status(
    axum::extract::State(app): St,
    axum::extract::Path(id): axum::extract::Path<String>,
    uri: Uri,
    req_headers: HttpHeaderMap,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("cashu_lns:{ip}"), 120, 60) {
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many status requests"}))).into_response();
    }
    let Some(status_token) = req_headers.get(CASHU_STATUS_TOKEN_HEADER).and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": "unauthorized", "message": "missing payment status token"}))).into_response();
    };
    let now = crate::now();
    let caller_id = if let Some(s) = session_of(&app, &req_headers).await
        && !crate::auth::access::shared(&s)
    {
        Some(format!("user:{}", s.sub))
    } else {
        verify_agent_key_proof(&req_headers, "GET", uri.path(), now)
            .or_else(|| verify_agent_cookie(&req_headers, &app.cfg.session_key))
    };
    let row = match app.db.cashu_callback_get_ext(&id, now).await {
        Ok(Some(r)) => r,
        Ok(None) => return axum::Json(json!({ "status": "expired", "claim": null })).into_response(),
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db"}))).into_response(),
    };
    let (status, db_caller, db_token_hash, sats, kind, mint_opt, quote_opt, _) = row;
    let presented_hash = sha256_hex(status_token.trim());
    if !ct_eq(presented_hash.as_bytes(), db_token_hash.as_bytes()) || caller_id.as_deref() != Some(db_caller.as_str()) {
        return (StatusCode::FORBIDDEN, axum::Json(json!({"error": "forbidden"}))).into_response();
    }
    if status == "paid" {
        let sig = hex::encode(claim_mac(&app.cfg.session_key, &id, &db_caller));
        return axum::Json(json!({ "status": "paid", "claim": format!("{id}:{sig}") })).into_response();
    }
    if status == "claimed" {
        return axum::Json(json!({ "status": "claimed", "claim": null })).into_response();
    }
    if kind != "nut04" {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    }
    let (Some(tip), Some(mint), Some(quote_id)) = (app.mcp_tip.as_ref(), mint_opt, quote_opt) else {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    };
    let Some(client) = tip.cashu_client() else {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    };
    match client.mint_quote_status(&mint, &quote_id).await {
        Ok(state) if state == "PAID" || state == "ISSUED" => {
            if let Ok(Some(locked_sats)) = app.cashu_callbacks.begin_settle(&id, now).await {
                match client.mint_tokens(&mint, &quote_id, locked_sats.max(sats), "sat").await {
                    Ok((reference, tok)) => {
                        tip.forward_hook()(&reference, super::backends::CashuForwardResult {
                            status: "swapped".into(),
                            destination: None,
                            sent_sats: 0,
                            detail: Some("NUT-04 Lightning mint".into()),
                            swapped_token: Some(tok),
                            swapped_sats: locked_sats.max(sats),
                            claimed: false,
                            claimed_at: None,
                            nostr_event_id: None,
                        });
                        let _ = app.cashu_callbacks.finish_settle(&id, true, now).await;
                        let sig = hex::encode(claim_mac(&app.cfg.session_key, &id, &db_caller));
                        return axum::Json(json!({ "status": "paid", "claim": format!("{id}:{sig}") })).into_response();
                    }
                    Err(e) => {
                        tracing::error!("NUT-04 mint_tokens failed for {id}: {e}");
                        let _ = app.cashu_callbacks.finish_settle(&id, false, now).await;
                    }
                }
            }
            axum::Json(json!({ "status": "pending", "claim": null })).into_response()
        }
        _ => axum::Json(json!({ "status": "pending", "claim": null })).into_response(),
    }
}

/// Request a direct LNURL-pay BOLT11 invoice from the attached `CASHU_WALLET_LN_ADDRESS`.
pub async fn lnurl_invoice(
    axum::extract::State(app): St,
    uri: Uri,
    req_headers: HttpHeaderMap,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("lnurl_inv:{ip}"), 20, 60) {
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy", "message": "too many invoice requests"}))).into_response();
    }
    let Some(tip) = app.mcp_tip.as_ref() else {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "disabled", "message": "tipping is not configured"}))).into_response();
    };
    let Some(ln_addr) = tip.wallet_ln_address() else {
        return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({"error": "no_wallet", "message": "no Lightning Address attached"}))).into_response();
    };
    let client = match super::backends::HttpCashuMintClient::new(Vec::new()) {
        Ok(c) => c,
        Err(e) => {
            tracing::error!("lnurl client init error: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "init"}))).into_response();
        }
    };
    let sats = tip.sats().clamp(1, 1_000_000);
    let (bolt11, verify_url) = match client.request_lnurl_invoice_with_verify(&ln_addr, sats.saturating_mul(1_000)).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!("direct lnurl invoice error: {e}");
            return (StatusCode::BAD_GATEWAY, axum::Json(json!({"error": "lnurl_error", "message": e}))).into_response();
        }
    };
    let now = crate::now();
    let s = session_of(&app, &req_headers).await;
    let dummy_s = s.unwrap_or_else(|| crate::http::Session {
        sub: "visitor".into(),
        cred: String::new(),
        exp: 0,
    });
    let (caller_id, new_cookie) =
        super::agent_auth::resolve_caller_id(&dummy_s, &req_headers, "POST", uri.path(), &app.cfg.session_key, now);
    let verifiable = verify_url.is_some();
    let (id, status_token) = if let Some(vu) = verify_url.as_deref() {
        match app.cashu_callbacks.create_pending_ext(&caller_id, sats, "lud21", None, None, Some(vu), now).await {
            Ok((i, t)) => (Some(i), Some(t)),
            Err(_) => (None, None),
        }
    } else {
        (None, None)
    };
    let mut resp = axum::Json(json!({
        "bolt11": bolt11,
        "sats": sats,
        "verifiable": verifiable,
        "id": id,
        "statusToken": status_token,
    }))
    .into_response();
    if let Some(c) = new_cookie {
        super::agent_auth::attach_agent_cookie(&mut resp, &c, &app.cfg.public_url);
    }
    resp
}

/// Poll a LUD-21 `verify` URL for a direct LNURL-pay invoice.
pub async fn lnurl_status(
    axum::extract::State(app): St,
    axum::extract::Path(id): axum::extract::Path<String>,
    uri: Uri,
    req_headers: HttpHeaderMap,
) -> Response<Body> {
    let ip = crate::http::client_ip(&app, &req_headers);
    if !app.allow(&format!("lnurl_st:{ip}"), 120, 60) {
        return (StatusCode::TOO_MANY_REQUESTS, axum::Json(json!({"error": "busy"}))).into_response();
    }
    let Some(status_token) = req_headers.get(CASHU_STATUS_TOKEN_HEADER).and_then(|v| v.to_str().ok()) else {
        return (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": "unauthorized"}))).into_response();
    };
    let now = crate::now();
    let caller_id = if let Some(s) = session_of(&app, &req_headers).await
        && !crate::auth::access::shared(&s)
    {
        Some(format!("user:{}", s.sub))
    } else {
        verify_agent_key_proof(&req_headers, "GET", uri.path(), now)
            .or_else(|| verify_agent_cookie(&req_headers, &app.cfg.session_key))
    };
    let row = match app.db.cashu_callback_get_ext(&id, now).await {
        Ok(Some(r)) => r,
        Ok(None) => return axum::Json(json!({ "status": "expired", "claim": null })).into_response(),
        Err(_) => return (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({"error": "db"}))).into_response(),
    };
    let (status, db_caller, db_token_hash, _, kind, _, _, verify_opt) = row;
    let presented_hash = sha256_hex(status_token.trim());
    if !ct_eq(presented_hash.as_bytes(), db_token_hash.as_bytes()) || caller_id.as_deref() != Some(db_caller.as_str()) {
        return (StatusCode::FORBIDDEN, axum::Json(json!({"error": "forbidden"}))).into_response();
    }
    if status == "paid" {
        let sig = hex::encode(claim_mac(&app.cfg.session_key, &id, &db_caller));
        return axum::Json(json!({ "status": "paid", "claim": format!("{id}:{sig}") })).into_response();
    }
    if status == "claimed" {
        return axum::Json(json!({ "status": "claimed", "claim": null })).into_response();
    }
    if kind != "lud21" {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    }
    let Some(verify_url) = verify_opt else {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    };
    let domain = reqwest::Url::parse(&verify_url)
        .ok()
        .and_then(|u| u.host_str().map(String::from))
        .unwrap_or_default();
    let Ok(client) = super::backends::HttpCashuMintClient::new(Vec::new()) else {
        return axum::Json(json!({ "status": "pending", "claim": null })).into_response();
    };
    match client.check_lud21_verify(&verify_url, &domain).await {
        Ok(true) => {
            if let Ok(Some(_)) = app.cashu_callbacks.begin_settle(&id, now).await {
                let _ = app.cashu_callbacks.finish_settle(&id, true, now).await;
            }
            let sig = hex::encode(claim_mac(&app.cfg.session_key, &id, &db_caller));
            axum::Json(json!({ "status": "paid", "claim": format!("{id}:{sig}") })).into_response()
        }
        _ => axum::Json(json!({ "status": "pending", "claim": null })).into_response(),
    }
}

