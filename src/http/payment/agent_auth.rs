//! Local-agent cryptographic identity (`X-Agent-Key`/`X-Agent-Proof`) and signed cookie fallback.

use crate::http::cookie;
use axum::body::Body;
use axum::http::{HeaderMap as HttpHeaderMap, HeaderValue, Response, header};
use mcp_open_access::core::hmac_sha256;
use sha2::{Digest, Sha256};

pub const AGENT_COOKIE: &str = "an_agent";
pub const AGENT_KEY_HEADER: &str = "x-agent-key";
pub const AGENT_PROOF_HEADER: &str = "x-agent-proof";
pub const CASHU_STATUS_TOKEN_HEADER: &str = "x-cashu-status-token";
pub(super) const CASHU_CALLBACK_TTL_SECS: i64 = 300;
pub(super) const MAX_NUT18_PROOFS: usize = 64;

pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub(super) fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

pub(super) fn claim_mac(session_key: &[u8], id: &str, caller_id: &str) -> [u8; 32] {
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
    let raw = cookie(headers, AGENT_COOKIE)?;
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

/// The address a call came from, as a keyed hash, so that the address itself isn't kept.
pub fn address_id(session_key: &[u8], ip: &str) -> String {
    format!("ip:{}", hex::encode(&hmac_sha256(session_key, format!("agent-news:address:{ip}").as_bytes())[..16]))
}

/// Who a tool call on `/mcp` counts as: for its free notes, and for what it paid. An agent
/// there keeps no cookies, so a new id for each call would never reach a limit: without a
/// cookie of this site's own page it counts by address, as questions and stories do.
///
/// What an agent pays follows its identity (src/auth/agent.rs). Its free notes do only when
/// it has an address of its own, since a new key costs nothing.
pub fn resolve_mcp_caller(session: &crate::auth::session::Session, headers: &HttpHeaderMap, session_key: &[u8], ip: &str) -> McpCaller {
    if !crate::auth::access::shared(session) {
        let id = format!("user:{}", session.sub);
        return McpCaller { free: id.clone(), payer: id };
    }
    let here = verify_agent_cookie(headers, session_key).unwrap_or_else(|| address_id(session_key, ip));
    match crate::auth::agent::Agent::sealed(session_key, headers) {
        Some(a) => McpCaller { free: if a.has_address() { a.id.clone() } else { here }, payer: a.id },
        None => McpCaller { free: here.clone(), payer: here },
    }
}

/// See [`resolve_mcp_caller`].
pub struct McpCaller {
    pub free: String,
    pub payer: String,
}

/// Attach the signed `an_agent` HttpOnly cookie when a new anonymous agent ID was issued.
pub fn attach_agent_cookie(resp: &mut Response<Body>, cookie_val: &str, public_url: &str) {
    let secure = if public_url.starts_with("https://") { "; Secure" } else { "" };
    let val = format!("{AGENT_COOKIE}={cookie_val}; Path=/; HttpOnly; SameSite=Lax; Max-Age=31536000{secure}");
    if let Ok(hv) = HeaderValue::from_str(&val) {
        resp.headers_mut().append(header::SET_COOKIE, hv);
    }
}

