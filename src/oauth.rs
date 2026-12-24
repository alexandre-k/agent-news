//! OAuth 2.1 sign-in for AI assistants (ChatGPT, Claude, Grok custom connectors).
//!
//! The site is its own authorization server for `/mcp`: an assistant registers
//! itself (RFC 7591), sends the reader here to sign in with the same account
//! number or key as on the site, and gets a short-lived access token and a
//! refresh token (PKCE S256 only, authorization code grant only).
//!
//! Codes and tokens are sealed like the site's cookie, under their own key: the
//! credential travels inside them, encrypted, and is never stored. The database
//! keeps only the registered clients and one row per grant (who, which app, which
//! refresh token is current), so a member can see and disconnect their apps, and
//! a refresh token used twice ends its grant.
//!
//! Endpoints:
//!   GET  /.well-known/oauth-protected-resource[/mcp[/member]]   RFC 9728
//!   GET  /.well-known/oauth-authorization-server               RFC 8414
//!   POST /oauth/register                                        RFC 7591
//!   GET  /oauth/authorize  (the sign-in page), POST /oauth/authorize
//!   POST /oauth/token, POST /oauth/revoke                       RFC 7009
//!   GET  /api/oauth/apps, DELETE /api/oauth/apps/{id}           the member's connected apps

use crate::app::App;
use crate::session::{self, Session};
use crate::util;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub const SCOPE: &str = "news";
const CODE_TTL: i64 = 300;
const REQUEST_TTL: i64 = 900;
pub const ACCESS_TTL: i64 = 3_600;
const REFRESH_TTL: i64 = 30 * 86_400;

const P_CODE: &str = "anc_";
const P_ACCESS: &str = "ana_";
const P_REFRESH: &str = "anr_";
const P_REQUEST: &str = "anq_";

/// What a code or token carries. `k`: c code, a access, r refresh, q a pending sign-in page.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
struct Claims {
    k: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    cred: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sub: String,
    /// client id
    #[serde(default, skip_serializing_if = "String::is_empty")]
    cl: String,
    /// redirect uri
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ru: String,
    /// PKCE code challenge (S256)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ch: String,
    /// the client's state
    #[serde(default, skip_serializing_if = "String::is_empty")]
    st: String,
    /// grant id
    #[serde(default, skip_serializing_if = "String::is_empty")]
    g: String,
    /// refresh generation
    #[serde(default)]
    n: i32,
    exp: i64,
}

/// The OAuth key: derived from SESSION_KEY, so a cookie can never pass for a token.
fn key(app: &App) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"altera-news oauth v1\0");
    h.update(&app.cfg.session_key);
    h.finalize().into()
}

fn seal(app: &App, prefix: &str, c: &Claims) -> String {
    format!("{prefix}{}", session::seal_json(&key(app), c))
}

fn open(app: &App, prefix: &str, kind: &str, tok: &str, now: i64) -> Option<Claims> {
    let c: Claims = session::open_json(&key(app), tok.strip_prefix(prefix)?)?;
    (c.k == kind && c.exp > now).then_some(c)
}

fn random_id(prefix: &str) -> String {
    let mut b = [0u8; 18];
    getrandom::getrandom(&mut b).expect("random");
    format!("{prefix}{}", B64.encode(b))
}

fn issuer(app: &App) -> String {
    app.cfg.public_url.trim_end_matches('/').to_string()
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
    let iss = issuer(&app);
    let resource = match uri.path().strip_prefix("/.well-known/oauth-protected-resource") {
        Some("/mcp/member") => format!("{iss}/mcp/member"),
        _ => format!("{iss}/mcp"),
    };
    json_cors(json!({
        "resource": resource,
        "authorization_servers": [iss],
        "scopes_supported": [SCOPE],
        "bearer_methods_supported": ["header"],
        "resource_name": "Agent News",
        "resource_documentation": format!("{iss}/llms.txt"),
    }))
}

/// RFC 8414.
pub async fn server_metadata(State(app): State<App>) -> Response {
    let iss = issuer(&app);
    json_cors(json!({
        "issuer": iss,
        "authorization_endpoint": format!("{iss}/oauth/authorize"),
        "token_endpoint": format!("{iss}/oauth/token"),
        "registration_endpoint": format!("{iss}/oauth/register"),
        "revocation_endpoint": format!("{iss}/oauth/revoke"),
        "scopes_supported": [SCOPE],
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
        "revocation_endpoint_auth_methods_supported": ["none", "client_secret_post", "client_secret_basic"],
        "authorization_response_iss_parameter_supported": true,
        "service_documentation": format!("{iss}/llms.txt"),
    }))
}

/// The answer `/mcp/member` gives without a valid token (and `/mcp` for an expired one).
pub fn challenge(app: &App, path: &str, expired: bool) -> Response {
    let iss = issuer(app);
    let meta = if path == "/mcp/member" {
        format!("{iss}/.well-known/oauth-protected-resource/mcp/member")
    } else {
        format!("{iss}/.well-known/oauth-protected-resource/mcp")
    };
    let mut v = format!("Bearer resource_metadata=\"{meta}\", scope=\"{SCOPE}\"");
    if expired {
        v.push_str(", error=\"invalid_token\", error_description=\"the access token has expired or was revoked\"");
    }
    let mut r = json_cors(json!({"error": if expired { "invalid_token" } else { "unauthorized" },
        "error_description": "sign in to Agent News: this address needs an OAuth access token"}));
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

/// Where an assistant may be sent back to: https anywhere, http only to this
/// machine (desktop apps), or an app's own scheme (cursor://, vscode://...).
pub fn redirect_ok(u: &str) -> bool {
    let Ok(p) = reqwest::Url::parse(u) else { return false };
    if u.len() > 500 || p.fragment().is_some() || !p.username().is_empty() || p.password().is_some() {
        return false;
    }
    match p.scheme() {
        "https" => p.host_str().is_some(),
        "http" => matches!(p.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        "javascript" | "data" | "file" | "vbscript" | "blob" | "about" | "ftp" | "ws" | "wss" => false,
        s => s.len() >= 3 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)),
    }
}

pub async fn register(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !app.allow(&format!("oauth-register:{}", crate::app::client_ip(&app, &h)), 20, 3_600) {
        return oauth_err(StatusCode::TOO_MANY_REQUESTS, "slow_down", "too many registrations from this address");
    }
    let Ok(b) = serde_json::from_slice::<Value>(&body) else {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_client_metadata", "send the client metadata as JSON");
    };
    let uris: Vec<String> = b["redirect_uris"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(String::from)).collect();
    if uris.is_empty() || uris.len() > 10 {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_redirect_uri", "give one to ten redirect_uris");
    }
    if let Some(bad) = uris.iter().find(|u| !redirect_ok(u)) {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_redirect_uri", &format!("not an allowed redirect uri: {}", util::clip(bad, 100)));
    }
    for (field, only) in [("grant_types", ["authorization_code", "refresh_token"].as_slice()), ("response_types", ["code"].as_slice())] {
        if let Some(a) = b[field].as_array()
            && a.iter().any(|g| !g.as_str().is_some_and(|g| only.contains(&g)))
        {
            return oauth_err(StatusCode::BAD_REQUEST, "invalid_client_metadata", &format!("{field}: only {} are offered", only.join(", ")));
        }
    }
    let name: String = b["client_name"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(80).collect();
    let name = if name.trim().is_empty() { "An AI assistant".to_string() } else { name.trim().to_string() };
    let method = b["token_endpoint_auth_method"].as_str().unwrap_or("none");
    let secret = match method {
        "none" => None,
        "client_secret_post" | "client_secret_basic" => Some(random_id("ans_")),
        _ => return oauth_err(StatusCode::BAD_REQUEST, "invalid_client_metadata", "token_endpoint_auth_method: none, client_secret_post or client_secret_basic"),
    };
    let id = random_id("anl_");
    let now = crate::now();
    let _ = app.db.oauth_prune(now).await;
    if let Err(e) = app.db.oauth_client_add(&id, &name, &json!(uris), secret.as_deref().map(util::hash).as_deref(), now).await {
        tracing::error!("oauth: register: {e}");
        return oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "storage unavailable, try again shortly");
    }
    tracing::info!("oauth: registered client {name:?} ({method})");
    let mut out = json!({
        "client_id": id,
        "client_id_issued_at": now,
        "client_name": name,
        "redirect_uris": uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": method,
        "scope": SCOPE,
    });
    if let Some(s) = secret {
        out["client_secret"] = json!(s);
        out["client_secret_expires_at"] = json!(0);
    }
    let mut r = json_cors(out);
    *r.status_mut() = StatusCode::CREATED;
    r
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

/// Back to the app with an error, once its redirect is known to be its own.
fn back_with(ru: &str, params: &[(&str, &str)]) -> Response {
    let mut u = match reqwest::Url::parse(ru) {
        Ok(u) => u,
        Err(_) => return error_page("the app's return address is not valid"),
    };
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in params {
            if !v.is_empty() {
                q.append_pair(k, v);
            }
        }
    }
    let mut r = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(u.as_str()) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn host_of(u: &str) -> String {
    reqwest::Url::parse(u)
        .ok()
        .map(|p| match (p.scheme(), p.host_str()) {
            ("https" | "http", Some(h)) => h.to_string(),
            (s, _) => format!("{s}:"),
        })
        .unwrap_or_default()
}

fn valid_challenge(c: &str) -> bool {
    (43..=128).contains(&c.len()) && c.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c))
}

/// The resource an app asks a token for (RFC 8707) must be this site.
fn resource_ok(app: &App, r: Option<&String>) -> bool {
    r.is_none_or(|r| r.is_empty() || r.trim_end_matches('/') == issuer(app) || r.starts_with(&format!("{}/mcp", issuer(app))))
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
You can disconnect it at any time in Settings.</p>{who}{note}\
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
    let get = |k: &str| q.get(k).map(String::as_str).unwrap_or("");
    let client_id = get("client_id");
    let Ok(Some((name, uris, _))) = app.db.oauth_client(client_id).await else {
        return error_page("it is not registered here. Remove the connector and add it again.");
    };
    let ru = match get("redirect_uri") {
        "" if uris.len() == 1 => uris[0].clone(),
        r if uris.iter().any(|u| u == r) => r.to_string(),
        _ => return error_page("the return address it gave is not one it registered."),
    };
    let state = get("state");
    let iss = issuer(&app);
    let fail = |code: &str, msg: &str| back_with(&ru, &[("error", code), ("error_description", msg), ("state", state), ("iss", &iss)]);
    if get("response_type") != "code" {
        return fail("unsupported_response_type", "only response_type=code");
    }
    if get("code_challenge_method") != "S256" || !valid_challenge(get("code_challenge")) {
        return fail("invalid_request", "PKCE with code_challenge_method=S256 is required");
    }
    if !resource_ok(&app, q.get("resource")) {
        return fail("invalid_target", "the resource must be this site's /mcp");
    }
    let scope = get("scope");
    if !scope.is_empty() && scope.split(' ').any(|s| !s.is_empty() && s != SCOPE) {
        return fail("invalid_scope", "the only scope is news");
    }
    if state.len() > 1_000 {
        return fail("invalid_request", "state is too long");
    }
    let req = seal(&app, P_REQUEST, &Claims {
        k: "q".into(),
        cl: client_id.into(),
        ru: ru.clone(),
        ch: get("code_challenge").into(),
        st: state.into(),
        exp: crate::now() + REQUEST_TTL,
        ..Default::default()
    });
    let signed_in = crate::app::session_of(&app, &cookie_only(&h)).await;
    sign_in_form(&name, &ru, &req, signed_in.as_ref(), "")
}

/// Only the site's own cookie: a bearer header never signs anyone in here.
fn cookie_only(h: &HeaderMap) -> HeaderMap {
    let mut out = HeaderMap::new();
    if let Some(c) = h.get(header::COOKIE) {
        out.insert(header::COOKIE, c.clone());
    }
    out
}

/// application/x-www-form-urlencoded, as forms and token requests send it.
pub fn form(body: &[u8]) -> HashMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{}", String::from_utf8_lossy(body)))
        .map(|u| u.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect())
        .unwrap_or_default()
}

fn from_this_site(app: &App, h: &HeaderMap) -> bool {
    let site = h.get("sec-fetch-site").and_then(|v| v.to_str().ok());
    let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(|o| o.trim_end_matches('/'));
    let iss = issuer(app);
    let own = reqwest::Url::parse(&iss).ok().map(|u| u.origin().ascii_serialization());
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
    let Some(q) = open(&app, P_REQUEST, "q", f.get("req").map(String::as_str).unwrap_or(""), now) else {
        return error_page("this page has expired. Go back to the app and connect again.");
    };
    let iss = issuer(&app);
    if f.get("action").map(String::as_str) != Some("allow") {
        return back_with(&q.ru, &[("error", "access_denied"), ("state", &q.st), ("iss", &iss)]);
    }
    let Ok(Some((name, uris, _))) = app.db.oauth_client(&q.cl).await else {
        return error_page("it is not registered here any more. Remove the connector and add it again.");
    };
    if !uris.contains(&q.ru) {
        return error_page("the return address it gave is not one it registered.");
    }
    let resend = |note: &str, s: Option<&Session>| {
        let req = seal(&app, P_REQUEST, &Claims { exp: now + REQUEST_TTL, ..q.clone() });
        sign_in_form(&name, &q.ru, &req, s, note)
    };
    let typed = f.get("credential").map(|c| c.trim().to_string()).unwrap_or_default();
    let s = if typed.is_empty() {
        match crate::app::session_of(&app, &cookie_only(&h)).await {
            Some(s) => s,
            None => return resend("Enter your account number or key.", None),
        }
    } else {
        if !app.allow(&format!("login:{}", crate::app::client_ip(&app, &h)), 10, 600) {
            return resend("Too many attempts. Try again in a few minutes.", None);
        }
        match crate::app::verify_credential(&app, &typed, REFRESH_TTL).await {
            Ok(s) => s,
            Err(m) => return resend(&m, None),
        }
    };
    let code = seal(&app, P_CODE, &Claims {
        k: "c".into(),
        cred: s.cred.clone(),
        sub: s.sub.clone(),
        cl: q.cl.clone(),
        ru: q.ru.clone(),
        ch: q.ch.clone(),
        exp: now + CODE_TTL,
        ..Default::default()
    });
    tracing::info!("oauth: {} allowed {name:?}", util::handle(&s.sub));
    back_with(&q.ru, &[("code", &code), ("state", &q.st), ("iss", &iss)])
}

// ── tokens ──────────────────────────────────────────────────────────────────────

/// The client behind a token request: public clients send client_id, confidential
/// ones also their secret (in the body or as HTTP Basic).
async fn client_of(app: &App, h: &HeaderMap, f: &HashMap<String, String>) -> Result<String, Response> {
    let basic = h
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic ").or_else(|| v.strip_prefix("basic ")))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| s.split_once(':').map(|(a, b)| (pct(a), pct(b))));
    let (id, secret) = match &basic {
        Some((a, b)) => (a.clone(), Some(b.clone())),
        None => (f.get("client_id").cloned().unwrap_or_default(), f.get("client_secret").cloned()),
    };
    let bad = || oauth_err(StatusCode::UNAUTHORIZED, "invalid_client", "unknown client: register again");
    let Ok(Some((_, _, hash))) = app.db.oauth_client(&id).await else { return Err(bad()) };
    match (hash, secret) {
        (None, _) => Ok(id),
        (Some(h), Some(s)) if util::hash(&s) == h => Ok(id),
        _ => Err(bad()),
    }
}

fn pct(s: &str) -> String {
    form(format!("v={s}").as_bytes()).remove("v").unwrap_or_default()
}

fn tokens(app: &App, cred: &str, sub: &str, grant: &str, generation: i32, now: i64) -> Response {
    let access = seal(app, P_ACCESS, &Claims {
        k: "a".into(), cred: cred.into(), sub: sub.into(), g: grant.into(), exp: now + ACCESS_TTL, ..Default::default()
    });
    let refresh = seal(app, P_REFRESH, &Claims {
        k: "r".into(), cred: cred.into(), sub: sub.into(), g: grant.into(), n: generation, exp: now + REFRESH_TTL, ..Default::default()
    });
    let mut r = json_cors(json!({
        "access_token": access,
        "token_type": "Bearer",
        "expires_in": ACCESS_TTL,
        "refresh_token": refresh,
        "scope": SCOPE,
    }));
    r.headers_mut().insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    r
}

pub async fn token(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !app.allow(&format!("oauth-token:{}", crate::app::client_ip(&app, &h)), 60, 600) {
        return oauth_err(StatusCode::TOO_MANY_REQUESTS, "slow_down", "too many token requests from this address");
    }
    let f = form(&body);
    let client = match client_of(&app, &h, &f).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    if !resource_ok(&app, f.get("resource")) {
        return oauth_err(StatusCode::BAD_REQUEST, "invalid_target", "the resource must be this site's /mcp");
    }
    let now = crate::now();
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    let invalid = |m: &str| oauth_err(StatusCode::BAD_REQUEST, "invalid_grant", m);
    match get("grant_type") {
        "authorization_code" => {
            let Some(c) = open(&app, P_CODE, "c", get("code"), now) else { return invalid("the code is unknown or has expired") };
            if c.cl != client || (!get("redirect_uri").is_empty() && get("redirect_uri") != c.ru) {
                return invalid("the code was given to another client or return address");
            }
            let verifier = get("code_verifier");
            if !valid_challenge(verifier) || B64.encode(Sha256::digest(verifier.as_bytes())) != c.ch {
                return invalid("code_verifier does not match the code_challenge");
            }
            if !app.first_use(&util::hash(get("code")), now + CODE_TTL) {
                return invalid("the code was already used");
            }
            let grant = random_id("ang_");
            if let Err(e) = app.db.oauth_grant_add(&grant, &client, &c.sub, now, now + REFRESH_TTL).await {
                tracing::error!("oauth: grant: {e}");
                return oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "storage unavailable, try again shortly");
            }
            tokens(&app, &c.cred, &c.sub, &grant, 0, now)
        }
        "refresh_token" => {
            let Some(r) = open(&app, P_REFRESH, "r", get("refresh_token"), now) else { return invalid("the refresh token is unknown or has expired") };
            let Ok(row) = app.db.oauth_grant(&r.g, now).await else {
                return oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "storage unavailable, try again shortly");
            };
            let Some((cl, _, generation)) = row else { return invalid("this app was disconnected: connect it again") };
            if cl != client {
                return invalid("the refresh token was given to another client");
            }
            if generation != r.n {
                // An old refresh token came back: someone else may hold it. End the grant.
                let _ = app.db.oauth_grant_delete(&r.g, None).await;
                tracing::warn!("oauth: refresh token used twice; disconnected grant for {}", util::handle(&r.sub));
                return invalid("this refresh token was already used: connect the app again");
            }
            // A key revoked in billing ends the grant at the next refresh.
            match crate::app::recheck_credential(&app, &r.cred, &r.sub).await {
                Ok(true) => {}
                Ok(false) => {
                    let _ = app.db.oauth_grant_delete(&r.g, None).await;
                    return invalid("the account number or key is no longer valid: connect the app again");
                }
                Err(()) => return oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "sign-in is unavailable right now"),
            }
            match app.db.oauth_grant_turn(&r.g, generation, now, now + REFRESH_TTL).await {
                Ok(true) => tokens(&app, &r.cred, &r.sub, &r.g, generation + 1, now),
                Ok(false) => invalid("this refresh token was already used"),
                Err(_) => oauth_err(StatusCode::SERVICE_UNAVAILABLE, "temporarily_unavailable", "storage unavailable, try again shortly"),
            }
        }
        "" => oauth_err(StatusCode::BAD_REQUEST, "invalid_request", "grant_type is required"),
        _ => oauth_err(StatusCode::BAD_REQUEST, "unsupported_grant_type", "authorization_code or refresh_token"),
    }
}

/// RFC 7009: either token ends the whole grant. Always 200.
pub async fn revoke(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    let f = form(&body);
    if let Err(r) = client_of(&app, &h, &f).await {
        return r;
    }
    let t = f.get("token").map(String::as_str).unwrap_or("");
    let now = crate::now();
    let g = open(&app, P_REFRESH, "r", t, now).or_else(|| open(&app, P_ACCESS, "a", t, now)).map(|c| c.g);
    if let Some(g) = g {
        let _ = app.db.oauth_grant_delete(&g, None).await;
    }
    json_cors(json!({}))
}

/// What `/mcp` makes of a bearer token: Some(Ok) a live access token,
/// Some(Err) one of ours that expired or whose app was disconnected, None not ours.
pub async fn access(app: &App, bearer: &str) -> Option<Result<Session, ()>> {
    if !bearer.starts_with(P_ACCESS) {
        return None;
    }
    let now = crate::now();
    let Some(c) = open(app, P_ACCESS, "a", bearer, now) else { return Some(Err(())) };
    match app.db.oauth_grant(&c.g, now).await {
        Ok(Some((_, sub, _))) if sub == c.sub => Some(Ok(Session { cred: c.cred, sub: c.sub, exp: c.exp })),
        _ => Some(Err(())),
    }
}

/// An access token of this site's (valid or not), as opposed to a billing key.
pub fn is_ours(bearer: &str) -> bool {
    bearer.starts_with(P_ACCESS)
}

pub fn bearer(h: &HeaderMap) -> Option<String> {
    h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(|v| v.trim().to_string())
}

// ── the member's connected apps ─────────────────────────────────────────────────

pub async fn apps(State(app): State<App>, h: HeaderMap) -> Response {
    let Some(s) = crate::app::session_of(&app, &cookie_only(&h)).await else {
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
    let Some(s) = crate::app::session_of(&app, &cookie_only(&h)).await else {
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
    fn redirects() {
        for ok in ["https://claude.ai/api/mcp/auth_callback", "https://chatgpt.com/connector_platform_oauth_redirect",
                   "http://localhost:6274/oauth/callback", "http://127.0.0.1:33418/cb", "cursor://anysphere.cursor-retrieval/oauth/callback"] {
            assert!(redirect_ok(ok), "{ok}");
        }
        for bad in ["http://evil.example/cb", "javascript:alert(1)", "data:text/html,x", "https://a.example/cb#frag",
                    "https://user:pw@a.example/cb", "file:///etc/passwd", "not a url"] {
            assert!(!redirect_ok(bad), "{bad}");
        }
    }

    #[test]
    fn forms_decode() {
        let f = form(b"grant_type=authorization_code&code=anc_a%2Bb&redirect_uri=https%3A%2F%2Fx.example%2Fcb&n=a+b");
        assert_eq!(f["grant_type"], "authorization_code");
        assert_eq!(f["code"], "anc_a+b");
        assert_eq!(f["redirect_uri"], "https://x.example/cb");
        assert_eq!(f["n"], "a b");
        assert_eq!(pct("a%3Ab"), "a:b");
    }

    #[test]
    fn pkce_shape() {
        // RFC 7636 appendix B.
        let v = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(B64.encode(Sha256::digest(v.as_bytes())), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert!(valid_challenge(v));
        assert!(!valid_challenge("short"));
    }

    #[test]
    fn escapes() {
        assert_eq!(esc("<a href=\"x\">'&'</a>"), "&lt;a href=&quot;x&quot;&gt;&#39;&amp;&#39;&lt;/a&gt;");
    }
}
