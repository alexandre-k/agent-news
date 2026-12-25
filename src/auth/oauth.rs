//! OAuth 2.1 sign-in for AI assistants (ChatGPT, Claude, Grok custom connectors).
//!
//! The protocol core and sealed tokens live in `mcp-open-access::oauth`; this
//! file wires them to PostgreSQL (`OAuthDb`), Agent News' HTML consent page,
//! rate limits, and credential verification.

use crate::http::App;
use crate::storage::Db;
use crate::auth::session::Session;
use crate::util;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use mcp_open_access::BoxFuture;
pub use mcp_open_access::oauth::{AuthorizeError, Client, Grant, GrantInfo, OAuthError, Prefixes, REFRESH_TTL, Server, Store, bearer, form};
use mcp_open_access::oauth::{append_query, derive_key, host_of};
use serde_json::{Value, json};
use std::collections::HashMap;

pub const SCOPE: &str = "news";

/// PostgreSQL-backed OAuth [`Store`] over `oauth_clients` and `oauth_grants`.
struct OAuthDb(Db);

impl Store for OAuthDb {
    fn client_add<'a>(
        &'a self,
        id: &'a str,
        name: &'a str,
        redirect_uris: &'a Value,
        secret_hash: Option<&'a str>,
        now: i64,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.oauth_client_add(id, name, redirect_uris, secret_hash, now))
    }

    fn client<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<Client>, String>> {
        Box::pin(async move {
            Ok(self.0.oauth_client(id).await?.map(|(name, redirect_uris, secret_hash)| Client { name, redirect_uris, secret_hash }))
        })
    }

    fn prune<'a>(&'a self, now: i64) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let _ = self.0.oauth_prune(now).await?;
            Ok(())
        })
    }

    fn grant_add<'a>(&'a self, id: &'a str, client_id: &'a str, subject: &'a str, now: i64, expires: i64) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.oauth_grant_add(id, client_id, subject, now, expires))
    }

    fn grant<'a>(&'a self, id: &'a str, now: i64) -> BoxFuture<'a, Result<Option<Grant>, String>> {
        Box::pin(async move {
            Ok(self.0.oauth_grant(id, now).await?.map(|(client_id, subject, generation)| Grant { client_id, subject, generation }))
        })
    }

    fn grant_turn<'a>(&'a self, id: &'a str, generation: i32, now: i64, expires: i64) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(self.0.oauth_grant_turn(id, generation, now, expires))
    }

    fn grant_delete<'a>(&'a self, id: &'a str, subject: Option<&'a str>) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(self.0.oauth_grant_delete(id, subject))
    }

    fn grants_of<'a>(&'a self, subject: &'a str, now: i64) -> BoxFuture<'a, Result<Vec<GrantInfo>, String>> {
        Box::pin(async move {
            Ok(self.0.oauth_grants_of(subject, now).await?.into_iter().map(|(id, name, created, used)| GrantInfo { id, name, created, used }).collect())
        })
    }
}

/// Build the shared OAuth [`Server`] using Agent News' existing key derivation and token prefixes.
pub fn new_server(public_url: &str, session_key: &[u8], db: Db) -> Server {
    let key = derive_key(session_key, b"agent-news oauth v1\0");
    let prefixes = Prefixes {
        code: "anc_".into(),
        access: "ana_".into(),
        refresh: "anr_".into(),
        request: "anq_".into(),
        client: "anl_".into(),
        secret: "ans_".into(),
        grant: "ang_".into(),
    };
    Server::new(public_url, "Agent News", SCOPE, key, OAuthDb(db)).prefixes(prefixes)
}

// ── metadata ────────────────────────────────────────────────────────────────────

fn json_cors(v: Value) -> Response {
    let mut r = Json(v).into_response();
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type, mcp-protocol-version"));
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn preflight() -> Response {
    let mut r = json_cors(json!({}));
    *r.status_mut() = StatusCode::NO_CONTENT;
    *r.body_mut() = axum::body::Body::empty();
    r
}

/// RFC 9728. `/mcp` and `/mcp/member` are the same resource; the member address
/// only differs in asking for a sign-in before anything else.
pub async fn resource_metadata(State(app): State<App>, uri: axum::http::Uri) -> Response {
    let resource_path = match uri.path().strip_prefix("/.well-known/oauth-protected-resource") {
        Some("/mcp/member") => "/mcp/member",
        _ => "/mcp",
    };
    json_cors(app.oauth.resource_metadata(resource_path))
}

/// RFC 8414.
pub async fn server_metadata(State(app): State<App>) -> Response {
    json_cors(app.oauth.server_metadata())
}

/// The answer `/mcp/member` gives without a valid token (and `/mcp` for an expired one).
pub fn challenge(app: &App, path: &str, expired: bool) -> Response {
    let meta = if path == "/mcp/member" {
        "/.well-known/oauth-protected-resource/mcp/member"
    } else {
        "/.well-known/oauth-protected-resource/mcp"
    };
    let v = app.oauth.www_authenticate(meta, expired);
    let mut r = json_cors(json!({
        "error": if expired { "invalid_token" } else { "unauthorized" },
        "error_description": "sign in to Agent News: this address needs an OAuth access token",
    }));
    *r.status_mut() = StatusCode::UNAUTHORIZED;
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&v) {
        h.insert(header::WWW_AUTHENTICATE, v);
    }
    h.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("www-authenticate"));
    r
}

// ── client registration ─────────────────────────────────────────────────────────

fn oauth_err(st: StatusCode, code: &str, msg: &str) -> Response {
    let mut r = json_cors(json!({"error": code, "error_description": msg}));
    *r.status_mut() = st;
    r
}

fn map_err(e: OAuthError) -> Response {
    oauth_err(e.status, e.code, &e.description)
}

pub async fn register(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !app.allow(&format!("oauth-register:{}", crate::http::client_ip(&app, &h)), 20, 3_600) {
        return oauth_err(StatusCode::TOO_MANY_REQUESTS, "slow_down", "too many registrations from this address");
    }
    match app.oauth.register(&body, crate::now()).await {
        Ok(out) => {
            let mut r = json_cors(out);
            *r.status_mut() = StatusCode::CREATED;
            r
        }
        Err(e) => map_err(e),
    }
}

// ── the sign-in page ────────────────────────────────────────────────────────────

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"robots\" content=\"noindex\">\
<title>{} · Agent News</title><link rel=\"stylesheet\" href=\"/style.css\"></head>\
<body><main class=\"oauth\" style=\"max-width:30rem;margin:3rem auto;padding:0 1rem\">\
<p><a href=\"/\"><img src=\"/brand/logo-96.png\" alt=\"Agent News\" style=\"height:2.5rem;border-radius:.5rem\"></a></p>{body}</main></body></html>",
        esc(title)
    );
    let mut r = (status, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r.headers_mut().insert("x-frame-options", HeaderValue::from_static("DENY"));
    r
}

fn error_page(msg: &str) -> Response {
    page(StatusCode::BAD_REQUEST, "Cannot connect", &format!("<h1>This app cannot connect</h1><p>{}</p>", esc(msg)))
}

/// Back to the app with an error or code, once its redirect is known to be its own.
fn back_with(ru: &str, params: &[(&str, &str)]) -> Response {
    let Some(target) = append_query(ru, params) else {
        return error_page("the app's return address is not valid");
    };
    let mut r = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(&target) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn sign_in_form(name: &str, ru: &str, req: &str, signed_in: Option<&Session>, note: &str) -> Response {
    let host = host_of(ru);
    let who = match signed_in {
        Some(s) => format!(
            "<p>You are signed in here as <strong>{}</strong>. Allow it to use this account, or enter another account number or key.</p>",
            esc(&util::handle(&s.sub))
        ),
        None => "<p>Sign in with the account number or the key you use on this site.</p>".to_string(),
    };
    let note = if note.is_empty() { String::new() } else { format!("<p role=\"alert\"><strong>{}</strong></p>", esc(note)) };
    let cred_required = if signed_in.is_some() { "" } else { " required" };
    let body = format!(
        "<h1>Connect an app to Agent News</h1>\
<p><strong>{name}</strong> (the name the app gave itself) asks to use your Agent News account. \
After you allow it, you will be sent back to <strong>{host}</strong>.</p>\
<p>It will be able to read stories and to do what members do here: find and discuss stories, ask questions about them, \
comment and vote. Those cost what they cost on the site, from your monthly allowance first, then your own credit. \
It can also see the account's membership and change it, from your credit as well. \
You can disconnect it at any time at /settings on this site.</p>{who}{note}\
<form method=\"post\" action=\"/oauth/authorize\">\
<input type=\"hidden\" name=\"req\" value=\"{req}\">\
<p><label>Account number or key<br><input name=\"credential\" type=\"password\" autocomplete=\"current-password\" \
minlength=\"8\" maxlength=\"200\" style=\"width:100%\"{cred_required}></label></p>\
<p><button type=\"submit\" name=\"action\" value=\"allow\">Allow</button> \
<button type=\"submit\" name=\"action\" value=\"deny\" formnovalidate>Cancel</button></p></form>\
<p><small>Only allow apps you set up yourself. The site never shows your key to the app.</small></p>",
        name = esc(name),
        host = esc(&host),
        req = esc(req),
        who = who,
        note = note,
        cred_required = cred_required,
    );
    page(StatusCode::OK, "Connect an app", &body)
}

pub async fn authorize_page(State(app): State<App>, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> Response {
    match app.oauth.start_authorize(&q, crate::now()).await {
        Ok(req) => {
            let signed_in = crate::http::session_of(&app, &cookie_only(&h)).await;
            sign_in_form(&req.client_name, &req.redirect_uri, &req.token, signed_in.as_ref(), "")
        }
        Err(AuthorizeError::Page(msg)) => error_page(&msg),
        Err(AuthorizeError::Redirect { redirect_uri, code, description, state, issuer }) => {
            back_with(&redirect_uri, &[("error", code), ("error_description", description), ("state", &state), ("iss", &issuer)])
        }
    }
}

/// Only the site's own cookie: a bearer header never signs anyone in here.
fn cookie_only(h: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    if let Some(c) = h.get(header::COOKIE) {
        out.insert(header::COOKIE, c.clone());
    }
    out
}

fn from_this_site(app: &App, h: &HeaderMap) -> bool {
    let site = h.get("sec-fetch-site").and_then(|v| v.to_str().ok());
    let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(|o| o.trim_end_matches('/'));
    let own = reqwest::Url::parse(app.oauth.issuer()).ok().map(|u| u.origin().ascii_serialization());
    match (site, origin) {
        (Some(s), _) if s != "same-origin" => false,
        (_, Some(o)) => Some(o.to_string()) == own,
        (Some(_), None) => true,
        (None, None) => false,
    }
}

pub async fn authorize_submit(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !from_this_site(&app, &h) {
        return error_page("the form was not sent from this site's own page.");
    }
    let f = form(&body);
    let now = crate::now();
    let req = match app.oauth.open_authorize_request(f.get("req").map(String::as_str).unwrap_or(""), now).await {
        Ok(r) => r,
        Err(msg) => return error_page(&msg),
    };
    let iss = app.oauth.issuer();
    if f.get("action").map(String::as_str) != Some("allow") {
        return back_with(&req.redirect_uri, &[("error", "access_denied"), ("state", &req.state), ("iss", iss)]);
    }
    let resend = |note: &str, s: Option<&Session>| {
        let token = app.oauth.refresh_request_token(&req, now);
        sign_in_form(&req.client_name, &req.redirect_uri, &token, s, note)
    };
    let typed = f.get("credential").map(|c| c.trim().to_string()).unwrap_or_default();
    let s = if typed.is_empty() {
        match crate::http::session_of(&app, &cookie_only(&h)).await {
            Some(s) => s,
            None => return resend("Enter your account number or key.", None),
        }
    } else {
        if !app.allow(&format!("login:{}", crate::http::client_ip(&app, &h)), 10, 600) {
            return resend("Too many attempts. Try again in a few minutes.", None);
        }
        match crate::http::verify_credential(&app, &typed, REFRESH_TTL).await {
            Ok(s) => s,
            Err(m) => return resend(&m, None),
        }
    };
    let code = app.oauth.issue_code(&req, &s.cred, &s.sub, now);
    tracing::info!("oauth: {} allowed {:?}", util::handle(&s.sub), req.client_name);
    back_with(&req.redirect_uri, &[("code", &code), ("state", &req.state), ("iss", iss)])
}

// ── tokens ──────────────────────────────────────────────────────────────────────

fn token_ok(v: Value) -> Response {
    let mut r = json_cors(v);
    r.headers_mut().insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    r
}

pub async fn token(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !app.allow(&format!("oauth-token:{}", crate::http::client_ip(&app, &h)), 60, 600) {
        return oauth_err(StatusCode::TOO_MANY_REQUESTS, "slow_down", "too many token requests from this address");
    }
    let f = form(&body);
    let client = match app.oauth.authenticate_client(&h, &f).await {
        Ok(c) => c,
        Err(e) => return map_err(e),
    };
    if !app.oauth.resource_ok(f.get("resource")) {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_target", "the resource must be this site's /mcp");
    }
    let now = crate::now();
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    match get("grant_type") {
        "authorization_code" => match app.oauth.exchange_code(&client, &f, now).await {
            Ok(v) => token_ok(v),
            Err(e) => map_err(e),
        },
        "refresh_token" => {
            let pending = match app.oauth.check_refresh(&client, get("refresh_token"), now).await {
                Ok(p) => p,
                Err(e) => return map_err(e),
            };
            // A key revoked in billing ends the grant at the next refresh.
            match crate::http::recheck_credential(&app, &pending.cred, &pending.subject).await {
                Ok(true) => {}
                Ok(false) => {
                    let _ = app.oauth.revoke_grant(&pending.grant_id).await;
                    return oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", "the account number or key is no longer valid: connect the app again");
                }
                Err(()) => return oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "sign-in is unavailable right now"),
            }
            match app.oauth.finish_refresh(&pending, now).await {
                Ok(v) => token_ok(v),
                Err(e) => map_err(e),
            }
        }
        "" => oauth_err(StatusCode::BAD_REQUEST, "invalid_request", "grant_type is required"),
        _ => oauth_err(StatusCode::BAD_REQUEST, "unsupported_grant_type", "authorization_code or refresh_token"),
    }
}

/// RFC 7009: either token ends the whole grant. Always 200.
pub async fn revoke(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    let f = form(&body);
    if let Err(e) = app.oauth.revoke(&h, &f, crate::now()).await {
        return map_err(e);
    }
    json_cors(json!({}))
}

/// What `/mcp` makes of a bearer token: Some(Ok) a live access token,
/// Some(Err) one of ours that expired or whose app was disconnected, None not ours.
pub async fn access(app: &App, bearer: &str) -> Option<Result<Session, ()>> {
    app.oauth
        .verify_access(bearer, crate::now())
        .await
        .map(|r| r.map(|t| Session { cred: t.cred, sub: t.subject, exp: t.exp }))
}

/// An access token of this site's (valid or not), as opposed to a billing key.
pub fn is_ours(app: &App, bearer: &str) -> bool {
    app.oauth.is_access_token(bearer)
}

// ── the member's connected apps ─────────────────────────────────────────────────

pub async fn apps(State(app): State<App>, h: HeaderMap) -> Response {
    let Some(s) = crate::http::session_of(&app, &cookie_only(&h)).await else {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "signin", "message": "sign in first"}))).into_response();
    };
    match app.db.oauth_grants_of(&s.sub, crate::now()).await {
        Ok(list) => Json(json!({"apps": list.into_iter().map(|(id, name, created, used)| json!({
            "id": id, "name": name, "connected": created, "used": used})).collect::<Vec<_>>()})).into_response(),
        Err(e) => {
            tracing::error!("db: {e}");
            (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "db", "message": "storage unavailable, try again shortly"}))).into_response()
        }
    }
}

pub async fn disconnect(State(app): State<App>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let Some(s) = crate::http::session_of(&app, &cookie_only(&h)).await else {
        return (StatusCode::UNAUTHORIZED, Json(json!({"error": "signin", "message": "sign in first"}))).into_response();
    };
    match app.db.oauth_grant_delete(&id, Some(&s.sub)).await {
        Ok(true) => Json(json!({"ok": true})).into_response(),
        Ok(false) => (StatusCode::NOT_FOUND, Json(json!({"error": "missing", "message": "no such connected app"}))).into_response(),
        Err(e) => {
            tracing::error!("db: {e}");
            (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "db", "message": "storage unavailable, try again shortly"}))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        assert_eq!(esc("<a href=\"x\">'&'</a>"), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    }
}
