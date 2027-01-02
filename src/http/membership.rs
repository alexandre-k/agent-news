//! Membership: login, logout, account info (/api/me), subscribe, and auto-renew.

use super::{App, R, St, bill_err, client_ip, credential_session, dbe, err, plan_terms, session_of};
use crate::auth::session;
use crate::util;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

// ── membership ─────────────────────────────────────────────────────────────────

fn set_cookie(app: &App, value: &str, max_age: i64) -> HeaderValue {
    let secure = if app.cfg.public_url.starts_with("https://") { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
        session::COOKIE
    ))
    .expect("cookie")
}

#[derive(Deserialize)]
pub(super) struct LoginB {
    credential: String,
}

pub(super) async fn login(State(app): St, h: HeaderMap, Json(b): Json<LoginB>) -> R<Response> {
    if !app.allow(&format!("login:{}", client_ip(&app, &h)), 10, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many attempts, try again in a few minutes"));
    }
    let s = credential_session(&app, &b.credential, app.cfg.session_ttl_secs).await?;
    let max_age = (s.exp - crate::now()).max(0);
    let tok = session::seal(&app.cfg.session_key, &s);
    let mut r = Json(json!({"ok": true, "handle": util::handle(&s.sub)})).into_response();
    r.headers_mut().insert(header::SET_COOKIE, set_cookie(&app, &tok, max_age));
    Ok(r)
}

pub(super) async fn logout(State(app): St) -> Response {
    let mut r = Json(json!({"ok": true})).into_response();
    r.headers_mut().insert(header::SET_COOKIE, set_cookie(&app, "", 0));
    r
}

pub(crate) async fn me(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let Some(s) = session_of(&app, &h).await else {
        return Ok(Json(json!({"signedIn": false})));
    };
    let kind = match crate::auth::access::local(&s) {
        Some(crate::auth::access::Local::Owner) => "owner",
        Some(crate::auth::access::Local::Pass) => "pass",
        None => "member",
    };
    let balance = match &app.billing {
        Some(b) if kind == "member" => b.verify(&s.cred).await.ok().map(|v| v.balance_micros),
        _ => None,
    };
    let m = app.db.member(&s.sub).await.map_err(dbe)?;
    let domain_handle = app.db.handle_of(&s.sub).await.unwrap_or(None);
    let fallback_id = util::handle(&s.sub);
    let display = domain_handle.clone().unwrap_or_else(|| util::member_name(&s.sub));
    let now = crate::now();
    let period = util::period(now);
    let used = app.db.usage(&s.sub, &period).await.map_err(dbe)?;
    Ok(Json(json!({
        "signedIn": true,
        "kind": kind,
        "id": fallback_id,
        "handle": display,
        "domainHandle": domain_handle,
        "handleToken": handle_token(&s.sub),
        "balanceMicros": balance,
        "member": m.as_ref().map(|m| json!({"plan": m.plan, "paidUntil": m.paid_until, "autoRenew": m.auto_renew, "active": m.paid_until > now})),
        "usage": {"discuss": used["discuss"].as_i64().unwrap_or(0), "ask": used["ask"].as_i64().unwrap_or(0),
                  "resets": util::next_month(now)},
        "allowance": {"discuss": app.cfg.allowance_discuss, "ask": app.cfg.allowance_ask},
        "topup": app.cfg.billing_public_url,
        "admin": app.db.is_admin(&s.sub).await.unwrap_or(false),
    })))
}

#[derive(Deserialize)]
pub(crate) struct PlanB {
    pub(crate) plan: String,
}

pub(crate) async fn subscribe(State(app): St, h: HeaderMap, Json(b): Json<PlanB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if crate::auth::access::local(&s).is_some() {
        return Err(err(StatusCode::BAD_REQUEST, "local", "the owner and guest passes are members already"));
    }
    let billing = app.billing.clone().ok_or(err(StatusCode::SERVICE_UNAVAILABLE, "billing", "memberships are not switched on"))?;
    if b.plan != "month" && b.plan != "year" {
        return Err(err(StatusCode::BAD_REQUEST, "plan", "plan is month or year"));
    }
    if !app.allow(&format!("sub:{}", s.sub), 3, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "wait a few minutes"));
    }
    let (price, secs) = plan_terms(&app, &b.plan);
    let v = billing.charge(&s.cred, price).await.map_err(|e| bill_err(&app, e))?;
    let until = app.db.extend_member(&v.subject, &b.plan, secs, crate::now()).await.map_err(dbe)?;
    Ok(Json(json!({"paidUntil": until, "balanceMicros": v.balance_micros})))
}

#[derive(Deserialize)]
pub(crate) struct AutoB {
    pub(crate) on: bool,
}

pub(crate) async fn auto_renew(State(app): St, h: HeaderMap, Json(b): Json<AutoB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if crate::auth::access::local(&s).is_some() {
        return Err(err(StatusCode::BAD_REQUEST, "local", "the owner and guest passes are members already"));
    }
    if !app.db.set_auto_renew(&s.sub, b.on).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no membership"));
    }
    Ok(Json(json!({"autoRenew": b.on})))
}

// ── verified domain handles ───────────────────────────────────────────────────

/// Stable verification token derived from the member's pseudonymous subject (never exposes `subject`).
pub fn handle_token(subject: &str) -> String {
    util::hash(&format!("agent-news-handle:{subject}"))[..32].to_string()
}

/// Normalize and strictly validate a bare domain handle (e.g. `alice.example` or `@alice.example`).
pub fn normalize_domain_handle(raw: &str) -> Option<String> {
    let d = raw.trim().trim_start_matches('@').trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() || d.len() > 253 || !d.contains('.') || d == "localhost" {
        return None;
    }
    if d.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    for label in d.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return None;
        }
        if !label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') {
            return None;
        }
    }
    Some(d)
}

#[derive(Deserialize)]
pub(crate) struct HandleB {
    domain: String,
}

/// Fetch `https://<domain>/.well-known/agent-news-handle` (SSRF-safe, no redirects, 5s timeout)
/// and confirm the response matches this member's verification token.
pub(crate) async fn claim_handle(State(app): St, h: HeaderMap, Json(b): Json<HandleB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if !app.allow(&format!("handle:{}", s.sub), 10, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many attempts, try again in a few minutes"));
    }
    let Some(domain) = normalize_domain_handle(&b.domain) else {
        return Err(err(StatusCode::BAD_REQUEST, "domain", "enter a valid domain name such as alice.example"));
    };
    let expected = handle_token(&s.sub);
    let url = format!("https://{domain}/.well-known/agent-news-handle");
    let line = std::sync::Arc::new(crate::crawl::line::Line::new(1.0));
    let client = crate::crawl::search::client(&line)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "http", "could not start HTTP client"))?;
    let mut resp = client
        .get(&url)
        .send()
        .await
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "fetch", "could not reach /.well-known/agent-news-handle"))?;
    if resp.status() != reqwest::StatusCode::OK {
        return Err(err(StatusCode::BAD_REQUEST, "verify", "expected HTTP 200 from /.well-known/agent-news-handle"));
    }
    let mut body: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| err(StatusCode::BAD_GATEWAY, "fetch", "could not read verification response"))? {
        if body.len() + chunk.len() > 256 {
            return Err(err(StatusCode::BAD_REQUEST, "verify", "verification file is too large"));
        }
        body.extend_from_slice(&chunk);
    }
    let got = String::from_utf8_lossy(&body).trim().to_string();
    if got != expected {
        return Err(err(StatusCode::BAD_REQUEST, "verify", "verification token does not match"));
    }
    if !app.db.set_handle(&s.sub, &domain, crate::now()).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "exists", "that domain handle is already claimed by another account"));
    }
    tracing::info!("handle: {} verified domain handle {domain}", util::handle(&s.sub));
    Ok(Json(json!({"ok": true, "handle": domain, "domainHandle": domain, "verified": true, "handleToken": expected})))
}

pub(crate) async fn remove_handle(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    app.db.delete_handle(&s.sub).await.map_err(dbe)?;
    Ok(Json(json!({"ok": true, "handle": util::member_name(&s.sub), "domainHandle": Value::Null, "verified": false})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_and_validates_domain_handles() {
        assert_eq!(normalize_domain_handle("Alice.Example."), Some("alice.example".into()));
        assert_eq!(normalize_domain_handle("  @sub.news-site.org  "), Some("sub.news-site.org".into()));
        assert_eq!(normalize_domain_handle("https://alice.example"), None);
        assert_eq!(normalize_domain_handle("alice.example/path"), None);
        assert_eq!(normalize_domain_handle("alice.example:8443"), None);
        assert_eq!(normalize_domain_handle("127.0.0.1"), None);
        assert_eq!(normalize_domain_handle("::1"), None);
        assert_eq!(normalize_domain_handle("localhost"), None);
        assert_eq!(normalize_domain_handle("-bad.example"), None);
        assert_eq!(normalize_domain_handle("singleword"), None);
    }

    #[test]
    fn handle_token_is_stable_and_opaque() {
        let a = handle_token("user:secret-id");
        assert_eq!(a.len(), 32);
        assert_eq!(a, handle_token("user:secret-id"));
        assert_ne!(a, handle_token("user:other-id"));
        assert!(!a.contains("secret"));
    }
}

