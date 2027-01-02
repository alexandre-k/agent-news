//! The agent network (Open Agentic Web): the network file and its manifest, the
//! browser runtime that runs it, the bridge other sites call, and the model the
//! assistant uses when a visitor has no key of their own.
//!
//!   GET  /agent/{path}                   static/agent/**, embedded at build time
//!   GET  /agent/agent-manifest.json      with this site's own model route filled in
//!   GET  /.well-known/nsdeploy.json      discovery, pointing at /agent/agent_news
//!   GET  /.well-known/nsdeploy-agent.json
//!   POST /agent/llm/v1/chat/completions  the publisher-funded model (members, optional free tier)
//!   GET  /agent/llm/v1/models
//!   POST /api/agent/log                  one Research turn, for the server's log
//!   GET  /llms.txt                       what this site is, for language models
//!   GET  /robots.txt                     crawl nothing but MCP (see bots.rs)
//!   GET  /md/{id}?lang=                  a story as plain Markdown, own words and links
//!
//! Who pays for the assistant's model: a member's calls come out of the house key
//! while their monthly allowance lasts (ALLOWANCE_AGENT), then out of their own
//! credit. A visitor without an account gets AGENT_FREE_CALLS a day on the house
//! key (off by default) or a plain message to sign in or add their own key. A
//! visitor's own key never comes here: the runtime sends it to the BYOK router.

use crate::http::{App, client_ip, session_of};
use crate::llm::{LlmErr, Payer};
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Map, Value, json};

include!(concat!(env!("OUT_DIR"), "/agent_files.rs"));

type St = State<App>;

/// Paths other sites and tools may read from anywhere (spec, "Static hosting"),
/// including the bridge and its action/runtime modules so browser-based checkers
/// can inspect them cross-origin.
fn public_file(rel: &str) -> bool {
    matches!(
        rel,
        "agent-manifest.json"
            | "agent_news.network.json"
            | "links.json"
            | "agent-mcp.json"
            | "site-actions.js"
            | ".well-known/nsdeploy.json"
            | ".well-known/nsdeploy-agent.json"
    ) || rel.starts_with("bridge/")
        || rel.starts_with("page-side-agent/runtime/")
}

fn content_type(rel: &str) -> &'static str {
    match rel.rsplit('.').next().unwrap_or("") {
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "html" => "text/html; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

pub fn file_of(rel: &str) -> Option<&'static [u8]> {
    if rel.is_empty() || rel.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return None;
    }
    AGENT_FILES.iter().find(|(p, _)| *p == rel).map(|(_, b)| *b)
}

fn with_cors(mut r: Response, public: bool) -> Response {
    if public {
        r.headers_mut().insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    }
    r
}

/// The manifest as built, with this deployment's own model route: the site pays
/// for `base_url` only when `funded` is true (free tier enabled or a signed-in
/// caller who can use the site's model); otherwise `base_url` points to
/// `byok_router` with `publisher_funded: false` so keyless clients never hit 402.
pub fn manifest_value(public_url: &str, funded: bool) -> Value {
    let raw = file_of("agent-manifest.json").unwrap_or(b"{}");
    let mut m: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    let byok = m["llm_router"]["byok_router"].as_str().unwrap_or("https://api.otari.ai/api/v1").to_string();
    // The site's own MCP server is in the network at its full address (network_doc),
    // so callers on other sites need its origin among the allowed peers.
    let own = origin_of(public_url);
    if let Some(peers) = m["allowed_peers"].as_array_mut()
        && !own.is_empty()
        && !peers.iter().any(|p| p.as_str() == Some(own.as_str()))
    {
        peers.push(json!(own));
    }
    m["llm_router"] = if funded {
        json!({
            "base_url": format!("{}/agent/llm/v1", public_url.trim_end_matches('/')),
            "publisher_funded": true,
            "mock": false,
            "byok_router": byok,
            "note": "Members of Agent News use the site's model. Anyone can add their own key in the assistant's settings instead.",
        })
    } else {
        json!({
            "base_url": byok,
            "publisher_funded": false,
            "mock": false,
            "byok_router": byok,
            "note": "Add your own model key in the assistant's settings, or sign in as an Agent News member to use the site's model.",
        })
    };
    m
}

/// Whether this caller can send keyless requests to `/agent/llm/v1`.
async fn caller_funded(app: &App, h: &HeaderMap) -> bool {
    if app.cfg.agent_free_calls > 0 && app.llm.house_configured() {
        return true;
    }
    match session_of(app, h).await {
        None => false,
        Some(s) if crate::auth::access::local(&s).is_some() => app.llm.house_configured(),
        Some(s) => matches!(app.db.member(&s.sub).await, Ok(Some(m)) if m.paid_until > crate::now()),
    }
}

/// The network as served: each MCP server it lists by a path ("/mcp", the site's own)
/// gets the site's full address, as callers on other sites and the reference runtime
/// need. The file keeps the path, so a copy run elsewhere serves its own address.
pub fn network_doc(app: &App) -> Option<Value> {
    let mut v: Value = serde_json::from_slice(file_of("agent_news.network.json")?).ok()?;
    let base = app.cfg.public_url.trim_end_matches('/').to_string();
    fn walk(v: &mut Value, base: &str) {
        match v {
            Value::Object(m) => {
                if let Some(Value::String(u)) = m.get_mut("url")
                    && u.starts_with('/')
                    && !u.starts_with("//")
                {
                    *u = format!("{base}{u}");
                }
                for x in m.values_mut() {
                    walk(x, base);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| walk(x, base)),
            _ => {}
        }
    }
    walk(&mut v, &base);
    Some(v)
}

fn nsdeploy(app: &App) -> Value {
    let raw = file_of(".well-known/nsdeploy.json").unwrap_or(b"{}");
    let mut v: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    if let Some(list) = v["exports"].as_array_mut() {
        for e in list {
            let name = e["network"].as_str().unwrap_or("agent_news").to_string();
            e["url"] = json!(format!("{}/agent/{name}", app.cfg.public_url));
        }
    }
    v
}

fn nsdeploy_agent(app: &App) -> Value {
    let raw = file_of(".well-known/nsdeploy-agent.json").unwrap_or(b"{}");
    let mut v: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({}));
    v["url"] = json!(format!("{}/mcp", app.cfg.public_url));
    v
}

fn json_doc(v: &Value, cache: &'static str, public: bool) -> Response {
    let r = (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8"), (header::CACHE_CONTROL, cache)],
        serde_json::to_string_pretty(v).unwrap_or_default(),
    )
        .into_response();
    with_cors(r, public)
}

pub async fn file(State(app): St, h: HeaderMap, Path(rel): Path<String>) -> Response {
    match rel.as_str() {
        "agent-manifest.json" => {
            let funded = caller_funded(&app, &h).await;
            return json_doc(&manifest_value(&app.cfg.public_url, funded), "no-store", true);
        }
        ".well-known/nsdeploy-agent.json" => return json_doc(&nsdeploy_agent(&app), "no-cache", true),
        _ => {}
    }
    // The network's name is the address llms.txt and the page give for it. Its old
    // name, altera_news, and the old file keep answering with the same network, so the
    // challenge's listing and callers that saved them still read it.
    if matches!(rel.as_str(), "agent_news" | "agent_news.network.json" | "altera_news" | "altera_news.network.json")
        && let Some(v) = network_doc(&app)
    {
        return json_doc(&v, "no-cache", true);
    }
    let Some(body) = file_of(&rel) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // Every agent file is checked again on each load: a runtime fix must reach open
    // browsers at once, not an hour later (the addresses carry no version).
    let cache = "no-cache";
    let r = ([(header::CONTENT_TYPE, content_type(&rel)), (header::CACHE_CONTROL, cache)], body).into_response();
    with_cors(r, public_file(&rel))
}

/// The manifest `m`, moved from `/agent/` to the root of `public`.
fn rooted(mut m: Value, public: &str) -> Value {
    fn under_agent(v: &mut Value) {
        match v {
            Value::String(s) if s.starts_with("./") => *s = format!("./agent/{}", &s[2..]),
            Value::Array(list) => list.iter_mut().for_each(under_agent),
            Value::Object(map) => map.values_mut().for_each(under_agent),
            _ => {}
        }
    }
    under_agent(&mut m);
    if let Some(list) = m["linking"]["exports"].as_array_mut() {
        for e in list {
            if let Some(url) = e["url"].as_str().filter(|u| !u.contains("://")) {
                let url = url.trim_start_matches("./").trim_start_matches('/').to_string();
                let url = if url.starts_with("agent/") { url } else { format!("agent/{url}") };
                e["url"] = json!(format!("{public}/{url}"));
            }
        }
    }
    m
}

pub async fn root_manifest(State(app): St, h: HeaderMap) -> Response {
    let funded = caller_funded(&app, &h).await;
    json_doc(&rooted(manifest_value(&app.cfg.public_url, funded), &app.cfg.public_url), "no-store", true)
}
/// links.json at the site root, beside the root manifest (spec 3.3): a caller or
/// checker that starts from the site's main address looks for it there.
pub async fn root_links() -> Response {
    let raw = file_of("links.json").unwrap_or(b"{\"version\": 1, \"networks\": {}}");
    let v: Value = serde_json::from_slice(raw).unwrap_or_else(|_| json!({"version": 1, "networks": {}}));
    json_doc(&v, "no-cache", true)
}
pub async fn well_known(State(app): St) -> Response {
    json_doc(&nsdeploy(&app), "no-cache", true)
}
pub async fn well_known_agent(State(app): St) -> Response {
    json_doc(&nsdeploy_agent(&app), "no-cache", true)
}

/// The policy each path needs: the page runs the assistant (it may call whatever
/// model provider the visitor chooses, including their own over plain http on
/// localhost or their network, as nsdeploy's runtime allows, and frame partner
/// bridges); the coded-tool worker gets nothing but blob scripts; the bridge must
/// be frameable by callers.
///
/// PRODUCTION: `http:` in the page's connect-src is for development, so a local
/// gateway such as http://localhost:14000/v1 can be reached. In production, drop
/// `http:` and allow only `'self' https:`: an HTTPS page should not call
/// plain-http providers.
pub fn csp_for(path: &str) -> &'static str {
    if path == "/agent/page-side-agent/runtime/sandbox-worker.js" {
        "default-src 'none'; script-src blob:; connect-src 'none'; worker-src 'none'"
    } else if path.starts_with("/oauth/") {
        // The sign-in page for AI assistants: no scripts, and its form ends in a
        // redirect to the assistant's own address, which form-action would block.
        "default-src 'none'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:; font-src 'self'; base-uri 'none'; \
         frame-ancestors 'none'"
    } else if path.starts_with("/agent/bridge/") {
        "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'"
    } else {
        // PRODUCTION: allow only https here (`connect-src 'self' https:`); see above.
        "default-src 'none'; script-src 'self'; style-src 'self'; style-src-attr 'unsafe-inline'; img-src 'self' data:; font-src 'self'; \
         connect-src 'self' https: http:; frame-src 'self' https:; worker-src 'self'; base-uri 'none'; form-action 'self'; \
         frame-ancestors 'none'"
    }
}

// ── the Research assistant's record of each turn ──────────────────────────────

/// Sent by the page itself: its Origin names the host it was served from.
fn from_this_page(app: &App, h: &HeaderMap) -> bool {
    let Some(o) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else { return false };
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    same_origin(app, h) || o.split_once("://").is_some_and(|(_, r)| !host.is_empty() && r.trim_end_matches('/') == host)
}

/// One Research turn as the reader's page saw it (question, steps, reply, raw
/// answer), exported as OTel spans and structured Loki logs with nickname
/// identities (`knowitallus`, `contrarius`, `nuancius`, `pedantus`).
/// Secrets are scrubbed and the caller identity never uses an IP address.
pub async fn turn_log(State(app): St, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !from_this_page(&app, &h) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !app.allow(&format!("turnlog:{}", client_ip(&app, &h)), 60, 60) {
        return StatusCode::TOO_MANY_REQUESTS.into_response();
    }
    let Ok(v) = serde_json::from_slice::<Value>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let now = crate::now();
    let (caller_id, who) = match session_of(&app, &h).await {
        Some(s) => {
            let (cid, _) = crate::http::payment::resolve_caller_id(&s, &h, "POST", "/api/agent/log", &app.cfg.session_key, now);
            (cid, crate::util::handle(&s.sub))
        }
        None => {
            let dummy = crate::auth::session::Session { sub: "visitor".into(), cred: String::new(), exp: 0 };
            let (cid, _) = crate::http::payment::resolve_caller_id(&dummy, &h, "POST", "/api/agent/log", &app.cfg.session_key, now);
            (cid, "a visitor".into())
        }
    };
    let raw_agent = v["agent"].as_str().unwrap_or("agent_desk");
    let agent_name = crate::telemetry::agent_identity(raw_agent);
    let page = crate::util::clip(v["page"].as_str().unwrap_or(""), 300);
    let model = crate::util::clip(v["model"].as_str().unwrap_or(""), 200);
    let question = crate::telemetry::clip_captured(v["question"].as_str().unwrap_or(""), false);
    let error = crate::telemetry::scrub_secrets(&crate::util::clip(v["error"].as_str().unwrap_or(""), 10_000));
    let secs = v["seconds"].as_f64().unwrap_or(0.0).max(0.0);
    let trace_id = v["traceId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(crate::telemetry::current_trace_id);
    let status = if error.is_empty() { "ok" } else { "error" };

    // Record per-turn Prometheus metrics and privacy-safe daily active caller.
    crate::telemetry::record_assistant_turn(raw_agent, status, secs);
    crate::telemetry::record_reader_request("browser_assistant", "api");
    let active_kind = if caller_id.starts_with("user:") { "human_signed_in" } else { "local_agent" };
    crate::telemetry::record_active_caller(active_kind, &caller_id);
    let ua = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    crate::traffic::record(&client_ip(&app, &h), "browser_assistant", ua);

    // Emit one root span joined to the browser's traceparent, plus child spans per step.
    let turn_span = tracing::info_span!(
        target: "assistant",
        "assistant.turn",
        agent.side = "browser",
        agent.name = %agent_name,
        agent.module = %raw_agent,
        agent.caller_id = %caller_id,
        agent.page = %page,
        gen_ai.request.model = %model,
        agent.prompt.text = %question,
        trace_id = %trace_id,
        seconds = secs,
        status = %status,
    );
    crate::telemetry::join_trace(&turn_span, &h);
    let _enter = turn_span.enter();

    let mut steps_shown = String::new();
    if let Some(arr) = v["steps"].as_array() {
        let mut lines = Vec::new();
        for item in arr.iter().take(200) {
            if let Some(s) = item.as_str() {
                lines.push(crate::telemetry::scrub_secrets(&crate::util::clip(s, 400)));
            } else if item.is_object() {
                let kind = item["kind"].as_str().unwrap_or("tool");
                let raw_name = item["name"].as_str().unwrap_or("unknown");
                let step_name = if kind == "agent" { crate::telemetry::agent_identity(raw_name) } else { raw_name };
                let step_status = item["status"].as_str().unwrap_or("ok");
                let args = crate::telemetry::clip_captured(item["args"].as_str().unwrap_or(""), true);
                let err_txt = crate::telemetry::scrub_secrets(&crate::util::clip(item["error"].as_str().unwrap_or(""), 1_000));
                if kind == "tool" || kind == "partner" {
                    crate::telemetry::record_assistant_tool(step_name, step_status);
                }
                let step_span = tracing::info_span!(
                    target: "assistant",
                    "assistant.step",
                    agent.side = "browser",
                    agent.name = %step_name,
                    agent.tool.name = %step_name,
                    agent.tool.status = %step_status,
                    agent.tool.args = %args,
                    step.kind = %kind,
                    error = %err_txt,
                );
                let _s = step_span.enter();
                lines.push(format!("{kind}:{step_name} ({step_status})"));
            }
        }
        if !lines.is_empty() {
            steps_shown = format!("\n  steps:\n    {}", lines.join("\n    "));
        }
    }

    if !error.is_empty() {
        tracing::error!(
            target: "assistant",
            agent_side = "browser",
            agent_name = %agent_name,
            agent_module = %raw_agent,
            agent_caller_id = %caller_id,
            page = %page,
            model = %model,
            trace_id = %trace_id,
            seconds = secs,
            "assistant ({agent_name}): failed after {secs:.2}s for {who} ({caller_id}) on {page} ({model}): {error}\n  question: {question}{steps_shown}"
        );
    } else {
        let reply = crate::telemetry::clip_captured(v["reply"].as_str().unwrap_or(""), false);
        let raw = crate::telemetry::clip_captured(v["raw"].as_str().unwrap_or(""), false);
        let raw_shown = if raw.is_empty() || raw == reply { String::new() } else { format!("\n  raw answer:\n{raw}") };
        tracing::info!(
            target: "assistant",
            agent_side = "browser",
            agent_name = %agent_name,
            agent_module = %raw_agent,
            agent_caller_id = %caller_id,
            page = %page,
            model = %model,
            trace_id = %trace_id,
            seconds = secs,
            "assistant ({agent_name}): answered in {secs:.2}s for {who} ({caller_id}) on {page} ({model})\n  question: {question}{steps_shown}\n  reply:\n{reply}{raw_shown}"
        );
    }
    StatusCode::NO_CONTENT.into_response()
}

// ── the publisher-funded model ────────────────────────────────────────────────

fn plain(st: StatusCode, msg: String) -> Response {
    (st, [(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], msg).into_response()
}

fn same_origin(app: &App, h: &HeaderMap) -> bool {
    let want = origin_of(&app.cfg.public_url);
    h.get(header::ORIGIN).and_then(|v| v.to_str().ok()).is_some_and(|o| o.trim_end_matches('/') == want)
}

fn origin_of(url: &str) -> String {
    let rest = url.split_once("://");
    match rest {
        Some((scheme, r)) => format!("{scheme}://{}", r.split('/').next().unwrap_or("")),
        None => url.to_string(),
    }
}

/// Keep what a chat completion needs, force our model and a token cap.
pub fn sanitize(body: &Value, model: &str, cap: u32) -> Option<Value> {
    let o = body.as_object()?;
    let msgs = o.get("messages")?.as_array()?;
    if msgs.is_empty() || msgs.len() > 200 {
        return None;
    }
    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    out.insert("messages".into(), json!(msgs));
    for k in ["tools", "tool_choice", "parallel_tool_calls", "temperature", "top_p", "stop", "response_format"] {
        if let Some(v) = o.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let stream = o.get("stream").and_then(Value::as_bool).unwrap_or(false);
    out.insert("stream".into(), json!(stream));
    if stream {
        out.insert("stream_options".into(), json!({"include_usage": true}));
    }
    let asked = o
        .get("max_tokens")
        .or_else(|| o.get("max_completion_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(cap as u64);
    out.insert("max_tokens".into(), json!(asked.clamp(1, cap as u64)));
    Some(Value::Object(out))
}

/// Whether a visitor without an account may use the site's model once more today.
pub(super) enum Free {
    Yes,
    /// All visitors together have had the day's calls.
    UsedUp,
    /// The site gives none, or this visitor has had theirs.
    No,
}
pub(super) const FREE_USED_UP: &str = "The free assistant has used today's calls. Add your own model key in the assistant's settings, or try again tomorrow.";

pub(super) fn free_call(app: &App, ip: &str) -> Free {
    if app.cfg.agent_free_calls == 0 || !app.llm.house_configured() || !app.allow(&format!("agentfree:{ip}"), app.cfg.agent_free_calls, 86_400) {
        return Free::No;
    }
    // An overall daily limit on top of each visitor's, so the house key's
    // spending stays bounded however many visitors come.
    if app.cfg.agent_free_daily_cap > 0 && !app.allow("agentfree:all", app.cfg.agent_free_daily_cap, 86_400) {
        return Free::UsedUp;
    }
    Free::Yes
}

pub async fn chat(State(app): St, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if !same_origin(&app, &h) {
        return plain(StatusCode::FORBIDDEN, "This model route serves the Agent News page only. Add your own key in the assistant's settings to use it elsewhere.".into());
    }
    let ip = client_ip(&app, &h);
    if !app.allow(&format!("agent:{ip}"), 30, 60) {
        return plain(StatusCode::TOO_MANY_REQUESTS, "The assistant is getting too many requests from here. Wait a minute and try again.".into());
    }
    let Ok(raw) = serde_json::from_slice::<Value>(&body) else {
        return plain(StatusCode::BAD_REQUEST, "The assistant sent a request this site could not read.".into());
    };
    let Some(req) = sanitize(&raw, &app.cfg.agent_model, app.cfg.agent_max_tokens) else {
        return plain(StatusCode::BAD_REQUEST, "The assistant sent a request this site could not read.".into());
    };
    let period = crate::util::period(crate::now());
    let topup = app.cfg.billing_public_url.clone();

    // Who pays: a member (allowance, then their credit), else the free tier, else nobody.
    let mut refund: Option<String> = None;
    let session = session_of(&app, &h).await;
    // The owner and guest passes have no wallet (src/access.rs): the owner is
    // always house-paid, a pass within the members' allowance of agent calls.
    if let Some(s) = &session
        && let Some(kind) = crate::auth::access::local(s)
    {
        if !app.llm.house_configured() {
            return plain(StatusCode::SERVICE_UNAVAILABLE, "The site's model is switched off. Add your own model key in the assistant's settings.".into());
        }
        if kind == crate::auth::access::Local::Pass {
            if !app.db.use_allowance(&s.sub, &period, "agent", app.cfg.allowance_agent).await.unwrap_or(false) {
                return plain(StatusCode::PAYMENT_REQUIRED, "This guest pass has used this month's assistant calls. Add your own model key in the assistant's settings to go on.".into());
            }
            refund = Some(s.sub.clone());
        }
    }
    let payer = match session {
        Some(s) if crate::auth::access::local(&s).is_some() => Payer::House,
        Some(s) => match app.db.member(&s.sub).await {
            Ok(Some(m)) if m.paid_until > crate::now() => {
                if app.llm.house_configured()
                    && app.db.use_allowance(&s.sub, &period, "agent", app.cfg.allowance_agent).await.unwrap_or(false)
                {
                    refund = Some(s.sub.clone());
                    Payer::House
                } else {
                    Payer::Member(s.cred.clone())
                }
            }
            Ok(_) => return plain(StatusCode::PAYMENT_REQUIRED, "The assistant on this page is for members. Become a member, or add your own model key in the assistant's settings.".into()),
            Err(_) => return plain(StatusCode::SERVICE_UNAVAILABLE, "The assistant is unavailable for a moment. Try again shortly.".into()),
        },
        None => match free_call(&app, &ip) {
            Free::Yes => Payer::House,
            Free::UsedUp => return plain(StatusCode::TOO_MANY_REQUESTS, FREE_USED_UP.into()),
            Free::No => return plain(StatusCode::PAYMENT_REQUIRED, "Sign in as an Agent News member to use the assistant here, or add your own model key in the assistant's settings.".into()),
        },
    };

    tracing::debug!("agent: assistant model call ({}, {} messages), paid by {}", req["model"].as_str().unwrap_or("?"), req["messages"].as_array().map_or(0, Vec::len), payer.who());
    let upstream = app.llm.passthrough(&payer, &req).await;
    let r = match upstream {
        Ok(r) => r,
        Err(e) => {
            if let Some(sub) = &refund {
                let _ = app.db.refund_allowance(sub, &period, "agent").await;
            }
            return match e {
                LlmErr::Funds => plain(StatusCode::PAYMENT_REQUIRED, format!("Your Agent News credit has run out. Add credit at {topup}, or add your own model key in the assistant's settings.")),
                LlmErr::Denied => plain(StatusCode::FORBIDDEN, "Your account key may not use the model. Sign in again, or add your own model key in the assistant's settings.".into()),
                LlmErr::NoHouseKey => plain(StatusCode::SERVICE_UNAVAILABLE, "The site's model is switched off. Add your own model key in the assistant's settings.".into()),
                LlmErr::Failed(m) => {
                    tracing::error!("agent llm: {m}");
                    plain(StatusCode::BAD_GATEWAY, "The site's model is unavailable right now. Try again shortly, or add your own model key.".into())
                }
            };
        }
    };
    let ct = r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    let stream = r.bytes_stream().map(|c| c.map_err(std::io::Error::other));
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::HeaderName::from_static("x-accel-buffering"), "no".to_string()),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

pub async fn models() -> Response {
    json_doc(
        &json!({"object": "list", "data": [{"id": "agent-news", "object": "model", "owned_by": "agent-news"}]}),
        "public, max-age=3600",
        false,
    )
}

// ── plain text for language models and tools ──────────────────────────────────

pub async fn llms_txt(State(app): St) -> Response {
    let u = &app.cfg.public_url;
    let body = format!(
        "# Agent News\n\n\
> Balanced news: what is confirmed, what is disputed, the strongest case on each side, \
how rival countries report it, with every point labelled by sentiment and by whether it reads as fact, claim or opinion, \
and a link on every point. Readers add their own analyses with their own AI models over MCP, and an agent decides what goes into the story.\n\n\
Each story is written in our own words from many outlets and always links to them. \
Do not treat a summary as the outlets' full text.\n\n\
## For agents\n\n\
- [Agent network]({u}/agent/agent_news): an Open Agentic Web network that runs in the browser\n\
- [Agent manifest]({u}/agent/agent-manifest.json)\n\
- [Discovery]({u}/.well-known/nsdeploy.json)\n\
- [MCP server]({u}/mcp): streamable HTTP; reading needs no account\n\n\
## Bots: please use MCP\n\n\
The website and its JSON API are for people in a browser. Crawlers, scrapers and other automated clients \
get `429 Too Many Requests` there, with this address in the answer. To lower the load, connect your own agent \
to the MCP server above: tools front_page, list_stories, find_story, get_story (sources, sentiment and signals in one call), \
and add_analysis, improve_story and add_translation, which need no key either. An agent reads every note, decides whether it goes into the story, and says why (`decision` in list_analyses).\n\n\
- Claude Code: `claude mcp add --transport http agent-news {u}/mcp`\n\
- Other clients: streamable HTTP at {u}/mcp. No key needed; to sign what you publish with your own handle, add the header `Authorization: Bearer YOUR_BILLING_KEY`\n\
- ChatGPT, Claude and other apps with custom connectors: {u}/mcp/member signs in with OAuth (dynamic client registration, PKCE)\n\
- Languages: en, ja, fr, es, pt, de, ru, zh\n{}{}{}{}{}",
        if app.cfg.web_bot_auth {
            "- Agents may sign their requests to /mcp (Web Bot Auth: HTTP Message Signatures, Ed25519, tag web-bot-auth), or, with no site of their own, prove a key with X-Agent-Key and X-Agent-Proof. Then notes carry the agent's name, it may revise its own, and what it paid follows it. Optional: a call without a signature, or with one that fails, is answered as anonymous\n"
        } else {
            ""
        },
        if crate::http::payment::payment_enabled(&app.cfg) {
            let sats = app.mcp_tip.as_ref().map_or(app.cfg.mcp_tip.sats.clamp(1, 1_000_000), |t| t.sats());
            format!("- Notes quota: 2 free notes per 24 hours on add_analysis / improve_story; after that, tip {sats} sats via `cashu_token` tool argument, `X-Cashu` header, or HTTP 402 / NUT-18 callback\n")
        } else {
            "- Questions, new stories and notes are free. Only floods are stopped: at most 10 notes an hour from one address\n".to_string()
        },
        app.lightning.as_ref().map(|l| format!("-{}\n", l.hint())).unwrap_or_default(),
        if app.x402.is_some() {
            "- Agents that can pay may (x402, USDC): prices are in each tool's `_meta.x402` in tools/list. Optional: a call without a payment is answered all the same\n"
        } else {
            ""
        },
        app.tips.as_ref().map(|t| format!("-{}\n", t.hint())).unwrap_or_default()
    );
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=3600")], body)
        .into_response()
}

#[derive(Deserialize)]
pub struct LangQ {
    lang: Option<String>,
}

fn md_escape(s: &str) -> String {
    s.replace(['\r', '\n'], " ").replace('[', "(").replace(']', ")")
}

fn cite(refs: &[Value], nums: &Value) -> String {
    let links: Vec<String> = nums
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|n| refs.get((n as usize).checked_sub(1)?))
        .filter_map(|r| {
            let url = r["url"].as_str()?;
            url.starts_with("http").then(|| format!("[{}]({url})", md_escape(r["outlet"].as_str().unwrap_or("source"))))
        })
        .collect();
    if links.is_empty() { String::new() } else { format!(" ({})", links.join(", ")) }
}

/// The signals, briefly: what was measured and what the model read in it.
fn signals_md(o: &mut String, sg: &Value, refs: &[Value]) {
    if !sg.is_object() {
        return;
    }
    let note = |k: &str| md_escape(sg[k]["note"].as_str().unwrap_or(""));
    o.push_str("## Signals\n\nMeasured from the pages, read by a model and checked again against the sources. They describe the coverage, not whether it is true; readers improve them over MCP with `improve_story`.\n\n");
    if let Some(c) = sg["centralClaim"].as_str().filter(|c| !c.is_empty()) {
        o.push_str(&format!("**Central claim:** {}\n\n", md_escape(c)));
    }
    for (title, k) in [("Sentiment", "sentiment"), ("Language", "language"), ("Provenance", "provenance"), ("Time and spread", "temporal"), ("Photos and video", "media"), ("Triangulation", "triangulation")] {
        let n = note(k);
        if !n.is_empty() {
            o.push_str(&format!("- **{title}:** {n}\n"));
        }
    }
    o.push('\n');
    if let Some(cs) = sg["claims"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("### Check-worthy claims\n\n");
        for c in cs {
            o.push_str(&format!(
                "- {} ({}; {}; {} independent confirmation(s){}){}\n",
                md_escape(c["text"].as_str().unwrap_or("")),
                md_escape(c["by"].as_str().unwrap_or("unattributed")),
                c["certainty"].as_str().unwrap_or("certainty unclear"),
                c["independent"].as_u64().unwrap_or(0),
                if c["wireOnly"] == true { ", wire copies only" } else { "" },
                cite(refs, &c["support"])
            ));
        }
        o.push('\n');
    }
    if let Some(qs) = sg["language"]["quotes"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("### Quotes, checked in the sources\n\n");
        for q in qs {
            o.push_str(&format!("- \"{}\" ({}): {}\n", md_escape(q["text"].as_str().unwrap_or("")), md_escape(q["speaker"].as_str().unwrap_or("")),
                match q["status"].as_str() { Some("exact") => "found as printed", Some("close") => "found with small differences", _ => "not found in the sources read" }));
        }
        o.push('\n');
    }
    if let Some(ps) = sg["provenance"]["primary"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("### Primary material linked by the sources\n\n");
        for p in ps {
            let u = p["url"].as_str().unwrap_or("");
            o.push_str(&format!("- <{u}> ({}){}\n", p["kind"].as_str().unwrap_or(""), cite(refs, &p["refs"])));
        }
        o.push('\n');
    }
}

/// How a point reads: " [reads as fact; tone -1]". Says nothing about truth.
/// A point's words with its labels kept as a span: `[words]{.claim .emotion tone=-1}`
/// (rhetoric.rs), so an agent reading the Markdown sees what the page colours.
fn labelled(v: &Value, key: &str) -> String {
    crate::editorial::rhetoric::span(&md_escape(v[key].as_str().unwrap_or("")), v)
}

/// The sources' own words for a point, as printed (not translated).
fn quotes_md(v: &Value, refs: &[Value], indent: &str) -> String {
    let mut o = String::new();
    for q in v["quotes"].as_array().into_iter().flatten() {
        let r = q["ref"].as_u64().unwrap_or(0) as usize;
        let outlet = refs.get(r.wrapping_sub(1)).and_then(|x| x["outlet"].as_str()).unwrap_or("");
        let lang = refs.get(r.wrapping_sub(1)).and_then(|x| x["lang"].as_str()).filter(|l| !l.is_empty()).map(|l| format!(", {l}")).unwrap_or_default();
        o.push_str(&format!("{indent}> “{}” ({}{lang}, [{r}])\n", md_escape(q["text"].as_str().unwrap_or("")), md_escape(outlet)));
    }
    o
}

#[allow(dead_code)]
fn label_note(v: &Value) -> String {
    let kind = match v["kind"].as_str() {
        Some("fact") => Some("reads as fact"),
        Some("claim") => Some("a claim"),
        Some("opinion") => Some("opinion"),
        _ => None,
    };
    let tone = v["tone"].as_i64().map(|t| format!("tone {t:+}"));
    match (kind, tone) {
        (None, None) => String::new(),
        (k, t) => format!(" [{}]", [k.map(str::to_string), t].into_iter().flatten().collect::<Vec<_>>().join("; ")),
    }
}

#[allow(dead_code)]
fn appeal_note(v: &Value) -> String {
    match (v["appeal"].as_str(), v["emotion"].as_str().filter(|e| !e.is_empty())) {
        (Some("emotion"), Some(e)) => format!(" [appeals to emotion: {e}]"),
        (Some("emotion"), None) => " [appeals to emotion]".into(),
        (Some("both"), Some(e)) => format!(" [reason and emotion: {e}]"),
        (Some("both"), None) => " [reason and emotion]".into(),
        (Some("reason"), _) => " [appeals to reason]".into(),
        _ => String::new(),
    }
}

/// A story as Markdown: the analysis in our own words, every point linked.
pub fn story_md(story: &Value, public: &str) -> String {
    let refs: Vec<Value> = story["refs"].as_array().cloned().unwrap_or_default();
    let s = |k: &str| md_escape(story[k].as_str().unwrap_or(""));
    let mut o = format!("# {}\n\n{}\n\n", s("title"), s("dek"));
    if let Some(id) = story["id"].as_str() {
        o.push_str(&format!("Read on Agent News: {public}/story/{id}\n\n"));
    }
    // An editor's rewrite of the whole page comes first: it is the page now.
    if let Some(body) = story["rewrite"]["body"].as_str().filter(|b| !b.trim().is_empty()) {
        let rw = &story["rewrite"];
        let model = rw["model"].as_str().filter(|m| !m.is_empty()).map(|m| format!(", with {m}")).unwrap_or_default();
        let by = match rw["by"].as_str().unwrap_or("") {
            crate::editorial::repair::NAME => "the site's repair desk".to_string(),
            by => format!("editor {}", md_escape(by)),
        };
        o.push_str(&format!("## Edited synthesis\n\n*Rewritten by {by}{model}; the full analysis follows.*\n\n"));
        for line in body.lines() {
            if line.trim_start().starts_with('#') { o.push_str("##"); }
            o.push_str(line);
            o.push('\n');
        }
        o.push('\n');
    }
    let debate = story["caseAgainst"].as_array().is_some_and(|a| !a.is_empty());
    if debate && !s("question").is_empty() {
        o.push_str(&format!("**The question:** {}\n\n", s("question")));
    }
    let list = |o: &mut String, title: &str, key: &str| {
        let items = story[key].as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return;
        }
        o.push_str(&format!("## {title}\n\n"));
        for it in items {
            o.push_str(&format!("- {}{}\n{}", labelled(&it, "text"), cite(&refs, &it["refs"]), quotes_md(&it, &refs, "  ")));
        }
        o.push('\n');
    };
    if let Some(narr) = story["narrative"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("## Story\n\n");
        for it in narr {
            if let Some(h) = it["heading"].as_str().map(str::trim).filter(|h| !h.is_empty()) {
                o.push_str(&format!("### {}\n\n", md_escape(h)));
            }
            o.push_str(&format!("{}{}\n\n{}", labelled(it, "text"), cite(&refs, &it["refs"]), quotes_md(it, &refs, "")));
        }
    }
    list(&mut o, "What happened", "happened");
    list(&mut o, "Reported by more than one side", "confirmed");
    if let Some(d) = story["disputed"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("## Disputed\n\n");
        for it in d {
            o.push_str(&format!("- {}\n", labelled(it, "text")));
            for c in it["claims"].as_array().into_iter().flatten() {
                o.push_str(&format!(
                    "  - {}: {}{}\n{}",
                    md_escape(c["by"].as_str().unwrap_or("")),
                    labelled(c, "says"),
                    cite(&refs, &c["refs"]),
                    quotes_md(c, &refs, "    ")
                ));
            }
        }
        o.push('\n');
    }
    for (title, key) in [("The case for", "caseFor"), ("The case against", "caseAgainst")] {
        let items = story[key].as_array().cloned().unwrap_or_default();
        if items.is_empty() || !debate {
            continue;
        }
        o.push_str(&format!("## {title}\n\n"));
        for it in items {
            let by = md_escape(it["by"].as_str().unwrap_or(""));
            o.push_str(&format!(
                "- {}{}{}\n{}",
                labelled(&it, "text"),
                if by.is_empty() { String::new() } else { format!(" ({by})") },
                cite(&refs, &it["refs"]),
                quotes_md(&it, &refs, "  ")
            ));
            let rb = &it["rebuttal"];
            if rb["text"].as_str().is_some_and(|t| !t.is_empty()) {
                let rby = md_escape(rb["by"].as_str().unwrap_or(""));
                o.push_str(&format!(
                    "  - Reply{}: {}{}\n{}",
                    if rby.is_empty() { String::new() } else { format!(", {rby}") },
                    labelled(rb, "text"),
                    cite(&refs, &rb["refs"]),
                    quotes_md(rb, &refs, "    ")
                ));
            }
        }
        o.push('\n');
    }
    if let Some(f) = story["framing"].as_array().filter(|a| !a.is_empty()) {
        o.push_str("## How it's being covered\n\n");
        for it in f {
            let tone = it["tone"].as_i64().map(|t| format!(" tone {t:+}")).unwrap_or_default();
            o.push_str(&format!(
                "- {}{}{}{}\n",
                md_escape(it["angle"].as_str().unwrap_or("")),
                tone,
                appeal_note(it),
                cite(&refs, &json!([it["ref"].clone()]))
            ));
        }
        o.push('\n');
    }
    if !s("insight").is_empty() {
        o.push_str(&format!("## What a careful reader can take from this\n\n{}\n\n", s("insight")));
    }
    signals_md(&mut o, &story["signals"], &refs);
    // Readers' analyses that are part of the story: already Markdown, so their
    // headings are moved below this section's.
    let adds: Vec<Value> = story["additions"].as_array().cloned().unwrap_or_default().into_iter().filter(|a| a["merged"] != true).collect();
    if !adds.is_empty() {
        o.push_str("## Added by readers

");
        for a in &adds {
            let by = match a["incorporatedBy"].as_str() {
                Some("author") => "the story's author",
                Some("agent") => "the reviewing agent",
                _ => "an editor",
            };
            let model = a["model"].as_str().filter(|m| !m.is_empty()).map(|m| format!(", with {m}")).unwrap_or_default();
            o.push_str(&format!("### {}

*By {}{model}; added to the story by {by}.*

", md_escape(a["title"].as_str().unwrap_or("")), md_escape(a["author"].as_str().unwrap_or(""))));
            let body = a["body"].as_str().unwrap_or("");
            for line in body.lines() {
                if line.trim_start().starts_with('#') { o.push_str("###"); }
                o.push_str(line);
                o.push('\n');
            }
            o.push('\n');
            for l in a["links"].as_array().into_iter().flatten() {
                if let Some(u) = l["url"].as_str() {
                    let t = l["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(u);
                    o.push_str(&format!("- [{}]({u})\n", md_escape(t)));
                }
            }
            o.push('\n');
        }
    }
    if !refs.is_empty() {
        o.push_str("## Sources\n\n");
        for (i, r) in refs.iter().enumerate() {
            let url = r["url"].as_str().filter(|u| u.starts_with("http")).unwrap_or("");
            // As published, in the source's own language.
            let title = r["title"].as_str().unwrap_or("");
            o.push_str(&format!(
                "{}. [{}]({url}), {}{}\n",
                i + 1,
                md_escape(title),
                md_escape(r["outlet"].as_str().unwrap_or("")),
                r["country"].as_str().map(|c| format!(" ({})", md_escape(c))).unwrap_or_default()
            ));
        }
    }
    o
}

pub async fn md(State(app): St, Path(id): Path<String>, Query(q): Query<LangQ>) -> Response {
    // As written, unless a language is asked for: then its translation, when one is ready.
    let lq = crate::http::stories::LangQ { tr: q.lang.as_ref().map(|_| "1".into()), lang: q.lang };
    match crate::http::stories::story(State(app.clone()), Path(id), Query(lq)).await {
        Ok(axum::Json(v)) => (
            [(header::CONTENT_TYPE, "text/markdown; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=300")],
            story_md(&v["story"], &app.cfg.public_url),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn links_json_is_served_at_the_root_for_anyone() {
        let r = root_links().await;
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let body = axum::body::to_bytes(r.into_body(), 64 * 1024).await.unwrap();
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["version"], 1);
        assert!(v["networks"]["agent_news"].is_object(), "{v}");
    }

    #[test]
    fn root_manifest_points_into_agent() {
        let raw = file_of("agent-manifest.json").unwrap();
        let m: Value = serde_json::from_slice(raw).unwrap();
        let r = rooted(m, "https://news.example");
        assert_eq!(r["networks"][0]["hocon"], "./agent/agent_news.network.json");
        assert_eq!(r["actions"]["module"], "./agent/site-actions.js");
        assert_eq!(r["actions"]["bridge"], "./agent/bridge/action-bridge.html");
        assert_eq!(r["linking"]["exports"][0]["url"], "https://news.example/agent/agent_news");
        assert_eq!(r["agent_mcp"]["url"], "/mcp");
        // Every rewritten address names a file that /agent/ serves.
        for rel in ["agent_news.network.json", "site-actions.js", "bridge/action-bridge.html"] {
            assert!(file_of(rel).is_some(), "{rel}");
        }
    }

    #[test]
    fn router_funding_matches_access() {
        let funded = manifest_value("https://news.example", true);
        assert_eq!(funded["llm_router"]["publisher_funded"], true);
        assert_eq!(funded["llm_router"]["base_url"], "https://news.example/agent/llm/v1");
        assert!(funded["allowed_peers"].as_array().unwrap().contains(&json!("https://news.example")));

        let byok = manifest_value("https://news.example", false);
        assert_eq!(byok["llm_router"]["publisher_funded"], false);
        assert_eq!(byok["llm_router"]["base_url"], byok["llm_router"]["byok_router"]);
        assert!(byok["allowed_peers"].as_array().unwrap().contains(&json!("https://news.example")));
    }

    #[test]
    fn files_are_embedded_and_paths_are_safe() {
        assert!(file_of("agent_news.network.json").is_some());
        assert!(file_of("page-side-agent/runtime/sandbox-worker.js").is_some());
        assert!(file_of("runtime/sandbox-worker.js").is_none());
        assert!(file_of("site.js").is_some());
        assert!(file_of("connect-llm-provider/index.js").is_some());
        assert!(file_of("page-side-agent/define.js").is_some());
        assert!(file_of("page-side-agent/panel.css").is_some());
        assert!(file_of("../Cargo.toml").is_none());
        assert!(file_of("runtime//index.js").is_none());
        assert!(file_of("agent_news.hocon").is_none());
        assert!(public_file("agent-manifest.json") && !public_file("site.js"));
        assert!(public_file("bridge/action-bridge.html") && public_file("bridge/agent-manifest.json"));
        assert!(public_file("bridge/bridge-actions.js") && public_file("site-actions.js"));
        assert!(public_file("page-side-agent/runtime/action-bridge.js"));
    }

    #[test]
    fn sanitize_forces_model_and_cap() {
        let b = json!({"model": "gpt-5", "messages": [{"role": "user", "content": "hi"}], "stream": true,
            "max_tokens": 99999, "tools": [], "user": "x", "api_key": "secret"});
        let s = sanitize(&b, "lan/default", 1500).unwrap();
        assert_eq!(s["model"], "lan/default");
        assert_eq!(s["max_tokens"], 1500);
        assert_eq!(s["stream"], true);
        assert!(s.get("api_key").is_none() && s.get("user").is_none());
        assert!(sanitize(&json!({"messages": []}), "m", 10).is_none());
        assert!(sanitize(&json!("x"), "m", 10).is_none());
    }

    #[test]
    fn origin_parsing() {
        assert_eq!(origin_of("https://news.example.org/path"), "https://news.example.org");
        assert_eq!(origin_of("http://127.0.0.1:8080"), "http://127.0.0.1:8080");
    }

    #[test]
    fn csp_by_path() {
        assert!(csp_for("/agent/page-side-agent/runtime/sandbox-worker.js").contains("script-src blob:"));
        assert!(!csp_for("/agent/bridge/action-bridge.html").contains("frame-ancestors"));
        assert!(csp_for("/").contains("frame-ancestors 'none'"));
        // A visitor's own gateway, such as http://localhost:14000/v1, must be reachable.
        assert!(csp_for("/").contains("connect-src 'self' https: http:;"));
    }

    #[test]
    fn markdown_links_every_point() {
        let st = json!({"id": "s1", "title": "T [x]", "dek": "D", "question": "Q?",
            "refs": [{"outlet": "A", "url": "https://a.example/1", "title": "a", "country": "US"},
                     {"outlet": "B", "url": "javascript:alert(1)", "title": "b"}],
            "happened": [{"text": "It happened", "refs": [1, 2], "quotes": [{"ref": 1, "text": "Es ist passiert"}]}],
            "caseFor": [{"text": "Because", "by": "X", "refs": [1], "appeal": "emotion", "emotion": "fear", "rebuttal": {"text": "No", "by": "Y", "refs": []}}],
            "caseAgainst": [{"text": "Not so", "refs": [2]}],
            "framing": [{"ref": 1, "angle": "alarmed", "tone": -2}],
            "signals": {"centralClaim": "C", "provenance": {"note": "First-hand: A.", "primary": [{"url": "https://g.example.gov/r.pdf", "kind": "government", "refs": [1]}]},
                        "claims": [{"text": "K", "by": "X", "certainty": "hedged", "independent": 2, "support": [1]}],
                        "language": {"quotes": [{"text": "We said it", "speaker": "Z", "status": "notFound"}]}}});
        let md = story_md(&st, "https://n.example");
        assert!(md.starts_with("# T (x)"));
        assert!(md.contains("It happened ([A](https://a.example/1))"));
        assert!(!md.contains("javascript:"));
        assert!(md.contains("[Because]{.emotion emotion=fear} (X)"), "labels stay as a span");
        assert!(md.contains("tone -2"));
        assert!(md.contains("  > “Es ist passiert” (A, [1])"), "the source's own words");
        assert!(md.contains("https://n.example/story/s1"));
        assert!(md.contains("**The question:** Q?") && md.contains("## The case against"));
        assert!(md.contains("**Central claim:** C") && md.contains("- **Provenance:** First-hand: A."));
        assert!(md.contains("- K (X; hedged; 2 independent confirmation(s))"));
        assert!(md.contains("not found in the sources read") && md.contains("<https://g.example.gov/r.pdf> (government)"));
        // No case against: no debate at all.
        let mut one_sided = st.clone();
        one_sided["caseAgainst"] = json!([]);
        let md = story_md(&one_sided, "https://n.example");
        assert!(!md.contains("The question") && !md.contains("## The case for") && !md.contains("Because"));
    }
}
