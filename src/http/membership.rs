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
    let now = crate::now();
    let period = util::period(now);
    let used = app.db.usage(&s.sub, &period).await.map_err(dbe)?;
    Ok(Json(json!({
        "signedIn": true,
        "kind": kind,
        "handle": util::handle(&s.sub),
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

