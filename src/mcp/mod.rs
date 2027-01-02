//! MCP endpoint: the site's coverage as tools for AI assistants.
//!
//! Streamable HTTP transport, stateless: `POST /mcp` takes one JSON-RPC message
//! (or a batch, for older clients) and answers with JSON. No session id, no
//! server-sent events; every tool answers in one response. Clients of the revision
//! 2026-07-28 and older ones share the address (modern.rs).
//!
//! Reading needs nothing. The member tools (find, discuss, ask, comment) need a
//! signed-in member: an OAuth access token (src/oauth.rs; `/mcp/member` asks for
//! the sign-in up front) or `Authorization: Bearer <billing key>`, the same key a
//! member connects on the site, and cost exactly what they cost on the site: the monthly allowance
//! first, then the member's own credit. Cookies are ignored here, so a web page
//! on another site cannot act for a signed-in reader.
//!
//! Each tool calls the same handler as the REST API, so limits, prices and
//! checks are one code path.

pub mod guard;
pub mod identity;
pub mod inbound;
pub mod lightning;
pub mod modern;
pub mod open_tip;
pub mod partners;
pub mod tips;
pub mod x402;

mod dispatch;
mod prompts;
mod tools;

pub use tools::{tool_names, tools, unpriced};
use dispatch::{call, fail, ok};
use prompts::prompt;
use tools::{ACCOUNT_TOOLS, NO_ACCOUNT};
use crate::http::{self, App};
use axum::Json;
use axum::extract::State;
use crate::auth::agent::Agent;
use crate::mcp::identity::Identity;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Agent News is a balanced news site. Each story lists what happened, what is confirmed, \
what is disputed, who says what, the strongest case for and against with the strongest reply to each, a \
cross-check against media from rival or non-aligned countries, blind spots and framing. Every point carries \
labels from the site's one analysis method (tool analysis_method), the same for every analysis here, the site's and \
readers': `weight`, the evidence weighed the Bayesian way (\"high\" likelihood ratio, \"prior\"-dependent, \"null\"; enforced against \
what the point cites); sentiment (`tone` -2 hostile to 2 approving, `appeal` reason/emotion/both with the `emotion`, `kind` fact/claim/opinion: \
how it reads); how many `independent` sources it rests on; and `device`, the rhetorical device it uses, after Schopenhauer's stratagems and Aristotle, Bacon, Hume and Popper. \
`scale` adds up both cases: how many steps each argument moves the odds of a yes to the question (a step doubles them), \
for a reader who trusts both sides' sources, only the case for, or only the case against. \
Labels weigh evidence; they never rule on truth: the method does no fact-checking, which readers do claim by claim. Signs that a \
picture, quote or account is fake or AI-made are in scope (signals.media.authenticity). Use the method in everything you publish \
here; readers may refine it with any model (add_analysis kind \"method\"), and refinements editors adopt apply to every analysis. \
Each story also has `signals`, measured from the pages and read by a model: sentiment (overall, emotions, tone \
toward each actor); language (stance per source, check-worthy claims with hedging or certainty markers, quotes \
checked word for word, named entities matched in Wikidata, wording statistics and copied text); provenance \
(domain registration, the outlet in Wikidata, look-alike domains, links to primary material, who cites whom, \
first-hand versus rewritten); temporal (publication timeline, bursts, copied text published close together) and \
media (photo metadata, C2PA, the same photo across outlets, reverse image search links); triangulation (wire \
versus independent and local confirmations per claim). `limits` lists what could not be checked. \
Stories are written in one language (`lang`) and shown as written; translations are made only when asked: by \
the reader's own model (prompt translate_story: translation_source, then add_translation) or by the site's \
model (translate_with_site); get_story with `lang` returns a ready translation. \
The site does not rule on truth, and its automated signals can be wrong or incomplete. Readers improve them \
with their own model: check a section and publish the correction or the missing research with improve_story \
(prompt `improve_story` gives the method); publish a wider analysis with add_analysis; \
to have one of the site's own agents do something, such as argue against a claim or explain a decision, use ask_agent (list_agents says who can be asked); \
list_analyses shows what readers added; a story's `complexity` (0 to 100) says when its page needs a rewrite, which the site's repair desk writes, or admins publish \
with rewrite_story (`rewrite` is the current one, in the story's language); translations of readers' analyses and rewrites are \
published once per language with add_text_translation and kept; a story's `additions` are those made part of the story itself, mostly by the reviewing agent, which reads every note and says why it merged or declined it (`decision` in list_analyses). The prompt `weigh_story` weighs a whole story. Every point cites numbered sources in `refs`; `refs` at the top level of a story \
maps each number to an outlet, country and link. Quote the outlet and give the link when you rely on a point. \
Summaries are written by a language model, so check the linked reporting before treating a point as fact. \
Reading is free, and only the account tools (my_account, set_auto_renew, become_member) need a sign-in. To write under a reader's own handle, sign in with OAuth by connecting the address \
/mcp/member (the same server, which asks for the sign-in), or send a billing key as a bearer token.";

/// The server's instructions, and that writing needs no key.
fn instructions(app: &App) -> String {
    if !app.cfg.payment_test {
        return format!(
            "{INSTRUCTIONS} All other tools also work without a key or sign-in and for free, as one member shared by every caller: \
its rate limits are shared too, and what you publish is signed with its handle {}.",
            crate::util::handle(crate::auth::access::OPEN)
        );
    }
    format!(
        "{INSTRUCTIONS} All other tools also work without a key or sign-in, as one member shared by every caller: \
its monthly allowance and rate limits are shared too, one address may add a few new stories a day, and what you publish is signed with its handle {}.",
        crate::util::handle(crate::auth::access::OPEN)
    )
}

fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, GET, OPTIONS"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, accept, mcp-protocol-version, mcp-session-id, signature, signature-input, signature-agent, content-digest, accept-payment, payment-signature, payment-authorization, x-cashu, x-cashu-claim, x-agent-key, x-agent-proof, idempotency-key"),
    );
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("x-payment-tip, x-cashu, payment-required, payment-response, payment-receipt"),
    );
    h.append(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("mcp-method, mcp-name"));
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn options() -> Response {
    cors(StatusCode::NO_CONTENT.into_response())
}

/// No server-to-client stream is offered.
pub async fn get() -> Response {
    cors((StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST, OPTIONS")]).into_response())
}

/// `/mcp/member`: the same server, but it asks for an OAuth sign-in first, which
/// is how ChatGPT, Claude and Grok connectors know to show their sign-in button.
/// A member's billing key as a bearer token is accepted here too.
pub async fn post_member(State(app): State<App>, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, true).await {
        return r;
    }
    serve(app, uri, h, body).await
}

pub async fn get_member(State(app): State<App>, h: HeaderMap) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, true).await {
        return r;
    }
    get().await
}

/// The OAuth challenge when it applies: on `/mcp/member` without a token, and on
/// either address for one of our access tokens that expired or was disconnected
/// (so the assistant refreshes it instead of failing quietly).
async fn needs_sign_in(app: &App, h: &HeaderMap, member: bool) -> Option<Response> {
    let path = if member { "/mcp/member" } else { "/mcp" };
    match crate::auth::oauth::bearer(h) {
        None if member => Some(crate::auth::oauth::challenge(app, path, false)),
        Some(b) if crate::auth::oauth::is_ours(app, &b) => match crate::auth::oauth::access(app, &b).await {
            Some(Ok(_)) => None,
            _ => Some(crate::auth::oauth::challenge(app, path, true)),
        },
        _ => None,
    }
}

pub async fn post(State(app): State<App>, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, false).await {
        return r;
    }
    serve(app, uri, h, body).await
}

/// What a request says of its sender, for every message in it.
struct Caller {
    /// The agent that signed it, if one did (src/identity.rs). Grants nothing.
    identity: Identity,
    /// The agent, however it proved who it is (src/auth/agent.rs).
    agent: Option<Agent>,
    /// How it signed in: oauth, key, page (this site's own page) or none.
    account: &'static str,
    /// Tells one caller from another when asking for a payment.
    who: String,
    /// The address it calls from.
    address: String,
    /// The headers as sent; the tools get only a few of them.
    sent: HeaderMap,
}

/// How a note past the free ones is paid in a header: a token, or the claim of a paid request.
const PAID_WITH: [&str; 2] = ["x-cashu", "x-cashu-claim"];

/// Whether the ecash in a request's headers is for a note it publishes. While the note is
/// free the token isn't spent, and stays the agent's.
fn pays_for_a_note(msg: &Value, h: &HeaderMap) -> bool {
    let note = |m: &Value| m["method"] == "tools/call" && matches!(m["params"]["name"].as_str(), Some("add_analysis" | "improve_story"));
    PAID_WITH.iter().any(|k| h.contains_key(*k))
        && match msg {
            Value::Array(list) => list.iter().any(note),
            m => note(m),
        }
}

async fn serve(app: App, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    // Strict: a duplicate key is a parse error (src/guard.rs).
    let msg: Value = match crate::mcp::guard::parse(&body) {
        Ok(v) => v,
        Err(_) => return cors(Json(rpc_err(Value::Null, -32700, "parse error")).into_response()),
    };
    let new_form = match modern::check(&h, &msg, VERSIONS) {
        Ok(m) => m,
        Err((status, e)) => return cors((status, Json(e)).into_response()),
    };
    let method = msg["method"].as_str().unwrap_or("").to_string();

    // Non-blocking optional tipping via `mcp-open-access` `McpPaymentGate`
    // (`initialize` and `tools/list` are bypassed; `tools/call` always proceeds 200 OK).
    // Ecash sent with a note is the note's price, not a gift: the note's own handler takes it.
    let for_note = pays_for_a_note(&msg, &h);
    let tip_outcome = if let Some(tip) = app.mcp_tip.as_ref().filter(|_| !for_note) {
        let snapshot = crate::http::payment::build_snapshot(
            &axum::http::Method::POST,
            &app.cfg.public_url,
            &uri,
            &h,
            &body,
        );
        tip.evaluate(&snapshot, &h).await
    } else {
        None
    };
    // Only the bearer key and the client address go to the handlers, and the
    // reader's sign-in cookie when the browser says the call comes from this
    // site's own page (its Research assistant): never from another site.
    let mut hh = HeaderMap::new();
    for k in [header::AUTHORIZATION.as_str(), app.cfg.client_ip_header.as_str(), "x-real-ip"] {
        if let Some(v) = h.get(k) {
            hh.insert(header::HeaderName::from_bytes(k.as_bytes()).expect("header name"), v.clone());
        }
    }
    if for_note {
        for k in PAID_WITH {
            if let Some(v) = h.get(k) {
                hh.insert(k, v.clone());
            }
        }
    }
    let page = h.get("sec-fetch-site").and_then(|v| v.to_str().ok()) == Some("same-origin");
    let identity = crate::mcp::identity::check(&app, &crate::mcp::identity::Signed {
        headers: &h, body: &body, method: "POST", path: uri.path(), query: uri.query(), public_url: &app.cfg.public_url,
    }).await;
    // The page's own assistant is its reader, not an agent with a name of its own.
    let agent = if page { None } else { Agent::of(&identity, &h, "POST", uri.path(), crate::now()) };
    if let Some(a) = &agent {
        crate::telemetry::record_active_caller("mcp_caller", &a.id);
        a.seal(&app.cfg.session_key, &mut hh);
    }
    let caller = Caller {
        identity,
        agent,
        account: match crate::auth::oauth::bearer(&h) {
            Some(b) if crate::auth::oauth::is_ours(&app, &b) => "oauth",
            Some(_) => "key",
            None if page => "page",
            None => "none",
        },
        address: http::client_ip(&app, &h),
        who: format!("{} {:?}", http::client_ip(&app, &h), h.get(header::USER_AGENT)),
        sent: h.clone(),
    };
    if page && let Some(c) = h.get(header::COOKIE) {
        hh.insert(header::COOKIE, c.clone());
    }
    // Open MCP: a call that brings no key and no sign-in acts as the shared member
    // (access::OPEN).
    if !hh.contains_key(header::AUTHORIZATION) && http::session_of(&app, &hh).await.is_none() {
        let v = HeaderValue::from_str(&format!("Bearer {}", crate::auth::access::open_code())).expect("header value");
        hh.insert(header::AUTHORIZATION, v);
    }
    if let (Some(tip), Some(outcome)) = (&app.mcp_tip, &tip_outcome)
        && matches!(
            outcome,
            mcp_open_access::server::McpGateOutcome::Proceed {
                receipt: Some(_),
                ..
            }
        )
    {
        let call_obj = match &msg {
            Value::Array(items) => items
                .iter()
                .find(|x| x["method"].as_str() == Some("tools/call")),
            obj if obj["method"].as_str() == Some("tools/call") => Some(obj),
            _ => None,
        };
        let tool = call_obj
            .and_then(|c| c["params"]["name"].as_str())
            .map(String::from);
        let args = call_obj.map(|c| &c["params"]["arguments"]);
        let story_id = args
            .and_then(|a| a["id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let mut category = args
            .and_then(|a| a["topic"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("general")
            .to_string();
        let mut title = None;
        if let Some(ref sid) = story_id
            && let Ok(Some((topic, t))) = app.db.story_brief(sid).await
        {
            category = if topic.trim().is_empty() {
                "uncategorized".to_string()
            } else {
                topic
            };
            if !t.trim().is_empty() {
                title = Some(t);
            }
        }
        let tipper = caller
            .identity
            .agent()
            .map(String::from)
            .unwrap_or_else(|| match caller.account {
                "oauth" | "key" => "account".to_string(),
                "page" => "page".to_string(),
                _ => "anonymous".to_string(),
            });
        tip.record_outcome_attribution(
            outcome,
            category,
            story_id,
            title,
            tipper,
            caller.account.to_string(),
            tool,
        );
    }

    let mut out = match msg {
        Value::Array(list) if !list.is_empty() => {
            let mut res = vec![];
            for m in list.into_iter().take(20) {
                if let Some(r) = one(&app, &hh, &caller, m, new_form).await {
                    res.push(r);
                }
            }
            if res.is_empty() { None } else { Some(Value::Array(res)) }
        }
        m => one(&app, &hh, &caller, m, new_form).await,
    };
    if let (Some(outcome), Some(val)) = (&tip_outcome, &mut out) {
        crate::mcp::open_tip::OpenTip::apply_tip_meta(outcome, val);
    }
    let status = match &mut out {
        Some(v) if new_form => modern::dress(&method, v),
        _ => StatusCode::OK,
    };
    let mut resp = cors(match out {
        Some(v) => (status, Json(v)).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    });
    if let Some(outcome) = &tip_outcome {
        for (name, value) in crate::mcp::open_tip::OpenTip::response_headers(outcome) {
            resp.headers_mut().append(name, value);
        }
    }
    resp
}

fn rpc_err(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// One JSON-RPC message; None for a notification (or a response we never asked for).
/// `new_form`: it is of the revision 2026-07-28 (modern.rs).
async fn one(app: &App, h: &HeaderMap, who: &Caller, m: Value, new_form: bool) -> Option<Value> {
    let Some(method) = m["method"].as_str() else {
        return m.get("id").filter(|_| m.get("result").is_none() && m.get("error").is_none())
            .map(|id| rpc_err(id.clone(), -32600, "invalid request"));
    };
    let id = m.get("id")?.clone();
    let p = &m["params"];
    let result = match method {
        // One introduction, which each revision asks for by its own name.
        "initialize" | "server/discover" if (method == "server/discover") == new_form => {
            let asked = p["protocolVersion"].as_str().unwrap_or("");
            let v = if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] };
            let mut r = json!({
                "protocolVersion": v,
                "capabilities": {"tools": {"listChanged": false}, "prompts": {"listChanged": false}},
                "serverInfo": modern::server(),
                "instructions": instructions(app) + if app.x402.is_some() { crate::mcp::x402::HINT } else { "" },
            });
            if let Some(l) = &app.lightning {
                l.connected(&who.who, p);
                if l.sells() {
                    r["capabilities"]["experimental"] = crate::mcp::lightning::Lightning::capability();
                }
                r["instructions"] = json!(r["instructions"].as_str().unwrap_or("").to_string() + &l.hint());
            }
            if let Some(t) = &app.tips {
                r["instructions"] = json!(r["instructions"].as_str().unwrap_or("").to_string() + &t.hint());
            }
            if new_form { modern::discover(&r, VERSIONS) } else { r }
        }
        "ping" if !new_form => json!({}),
        "tools/list" => {
            let mut t = tools::tools();
            if !app.cfg.payment_test {
                tools::unpriced(&mut t);
            }
            // A price, where one is set, for callers who may be asked to pay it.
            if who.account == "none" && let Some(x) = &app.x402 {
                x.list(&mut t);
            }
            if let Some(l) = &app.lightning {
                if who.account == "none" && l.sells() {
                    l.argument(&mut t);
                }
                if let Some(t) = t.as_array_mut() {
                    t.push(l.tool());
                }
            }
            if let (Some(tips), Some(t)) = (&app.tips, t.as_array_mut()) {
                t.push(tips.tool());
            }
            json!({"_meta": {"digest": crate::mcp::guard::digest(&t)}, "tools": t})
        }
        "prompts/list" => json!({"prompts": prompts::prompts()}),
        "prompts/get" => match prompt(p["name"].as_str().unwrap_or(""), &p["arguments"]) {
            Some(mut r) => {
                crate::mcp::guard::clean_reply(app, &mut r);
                r
            }
            None => return Some(rpc_err(id, -32602, "unknown prompt")),
        },
        "tools/call" => {
            let name = p["name"].as_str().unwrap_or("");
            let args = if p["arguments"].is_object() { p["arguments"].clone() } else { json!({}) };
            // Which tool and on what (a story id), never the texts sent.
            tracing::info!(tool = name, agent = who.agent.as_ref().map_or("", |a| a.id.as_str()), "mcp: {name} called{}{}",
                args["id"].as_str().map(|i| format!(" on {i}")).unwrap_or_default(),
                who.agent.as_ref().map(|a| format!(" by {} (signed)", a.id)).unwrap_or_default());
            // What a write tool would store is screened first, and every reply is
            // cleaned of invisible characters and keys before it goes out (src/guard.rs).
            if let Some(why) = crate::mcp::guard::check_args(app, name, &args) {
                tracing::warn!(tool = name, "mcp: {name} refused: {why}");
                return Some(json!({"jsonrpc": "2.0", "id": id, "result": fail(&why)}));
            }
            // The account's own settings answer only a caller that signed in with its
            // own account: never the shared open member, and never the site's page.
            if ACCOUNT_TOOLS.contains(&name) && !matches!(who.account, "oauth" | "key") {
                return Some(json!({"jsonrpc": "2.0", "id": id, "result": fail(NO_ACCOUNT)}));
            }
            if name == "donate" && let Some(l) = &app.lightning {
                let r = l.donate(&who.address, &args).await;
                crate::mcp::identity::count(who.identity.label(), who.account, if r.is_ok() { "invoice" } else { "off" });
                return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": r.map_or_else(|e| fail(&e), ok)})));
            }
            // A gift, and the only tool that speaks of one (src/mcp/tips.rs).
            if name == "tip" && let Some(t) = &app.tips {
                use tips::Reply::{Asked, Thanks};
                let (r, paid) = match t.tip(&who.address, p).await {
                    Ok(Thanks(v, receipt)) => (tips::with_receipt(ok(v), receipt), "paid"),
                    Ok(Asked(v)) => (v, "asked"),
                    Err(e) => (fail(&e), "off"),
                };
                crate::mcp::identity::count(who.identity.label(), who.account, paid);
                return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": r})));
            }
            // A proof of a Lightning payment (src/lightning.rs): what it paid for is
            // used only when this call is past the free limits.
            let mut hh = h.clone();
            let mut redeemed = Ok(None);
            if let (Some(l), Some(c), "none") = (&app.lightning, crate::mcp::lightning::credential(&m), who.account) {
                redeemed = l.redeem(c).await.map(|r| {
                    hh.insert(crate::mcp::lightning::NAMED, HeaderValue::from_str(&r.hash).expect("hex"));
                    r.receipt
                });
                if let Err(why) = &redeemed {
                    tracing::info!("lightning: a payment proof didn't count: {why}");
                }
            } else if let Some(v) = args["payment"].as_str().and_then(|p| HeaderValue::from_str(p.trim()).ok()) {
                hh.insert(crate::mcp::lightning::NAMED, v);
            }
            // USDC is optional: this stops only a caller that can pay, once (src/x402.rs).
            let turn = match crate::mcp::x402::open(app, &who.sent, &who.who, who.account != "none", name, &p["_meta"]).await {
                Ok(t) => t,
                Err(asked) => {
                    crate::mcp::identity::count(who.identity.label(), who.account, "asked");
                    return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": asked})));
                }
            };
            match call(app, &hh, name, args).await {
                // Past a free limit: how to pay, in the form this caller reads.
                Some(r) if r["_meta"][crate::mcp::lightning::REQUIRED].is_object() => {
                    crate::mcp::identity::count(who.identity.label(), who.account, "asked");
                    let ask = &r["_meta"][crate::mcp::lightning::REQUIRED];
                    // The new revision keeps the error -32042 for itself: there the answer says how to pay.
                    if !new_form && app.lightning.as_ref().is_some_and(|l| l.pays_by_itself(&who.sent, &who.who, &m)) {
                        let detail = ask["problem"]["detail"].as_str().unwrap_or("");
                        let e = crate::mcp::lightning::error(&ask["challenges"][0], detail, redeemed.err());
                        return Some(json!({"jsonrpc": "2.0", "id": id, "error": e}));
                    }
                    r
                }
                Some(mut r) => {
                    crate::mcp::guard::clean_reply(app, &mut r);
                    let usdc = crate::mcp::x402::close(turn, app, name, &mut r).await;
                    let paid = matches!(redeemed, Ok(Some(_))) || r["structuredContent"]["paidBy"] == "lightning";
                    crate::mcp::identity::count(who.identity.label(), who.account, if paid { "paid" } else { usdc });
                    crate::mcp::lightning::note(&mut r, redeemed);
                    r
                }
                None => return Some(rpc_err(id, -32602, &format!("unknown tool: {name}"))),
            }
        }
        _ => return Some(rpc_err(id, -32601, "method not found")),
    };
    Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": result})))
}

/// Tell a caller that signed its request how the signature was read.
fn signed(who: &Caller, mut reply: Value) -> Value {
    if let Some(m) = who.identity.meta() {
        reply["result"]["_meta"]["agent-news/identity"] = m;
    } else if let Some(a) = &who.agent {
        reply["result"]["_meta"]["agent-news/identity"] = json!({"status": "verified", "agent": a.id});
    }
    reply
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::dispatch::done;
    use super::prompts::prompt;
    use crate::http::ApiError;

    #[test]
    fn tool_schemas_are_objects() {
        let t = tools::tools();
        let list = t.as_array().unwrap();
        assert_eq!(list.len(), 38);
        assert!(list.iter().any(|x| x["name"] == "repair_story" && x["annotations"]["readOnlyHint"] == false));
        assert!(list.iter().any(|x| x["name"] == "tip_me" && x["annotations"]["readOnlyHint"] == true));
        assert!(list.iter().any(|x| x["name"] == "my_account" && x["annotations"]["readOnlyHint"] == true));
        assert!(ACCOUNT_TOOLS.iter().all(|n| list.iter().any(|x| x["name"] == *n)));
        assert!(list.iter().any(|x| x["name"] == "reopen_debate" && x["annotations"]["readOnlyHint"] == false));
        assert!(["read_page", "fact_checks", "find_papers", "archived_copy", "check_links", "scholar_papers", "get_story_log", "get_agent_log", "list_agents"].iter().all(|n| list.iter().any(|x| x["name"] == *n && x["annotations"]["readOnlyHint"] == true)));
        assert!(list.iter().any(|x| x["name"] == "ask_agent" && x["annotations"]["readOnlyHint"] == false));
        let asked = list.iter().find(|x| x["name"] == "ask_agent").unwrap()["description"].as_str().unwrap();
        assert!(crate::editorial::asked::AGENTS.iter().all(|a| asked.contains(a.name)), "the tool names everyone who can be asked");
        assert!(list.iter().any(|x| x["name"] == "check_claim" && x["annotations"]["readOnlyHint"] == true));
        assert!(list.iter().any(|x| x["name"] == "get_sources" && x["annotations"]["readOnlyHint"] == true));
        assert!(["translation_source", "add_translation", "translate_with_site"].iter().all(|n| list.iter().any(|x| x["name"] == *n)));
        assert!(list.iter().any(|x| x["name"] == "improve_story" && x["inputSchema"]["properties"]["cashu_token"].is_object()));
        assert!(list.iter().any(|x| x["name"] == "add_analysis" && x["inputSchema"]["properties"]["cashu_token"].is_object()) && !list.iter().any(|x| x["name"] == "vote_claim"));
        for x in list {
            assert!(x["name"].as_str().unwrap().chars().all(|c| c.is_ascii_lowercase() || c == '_'));
            assert_eq!(x["inputSchema"]["type"], "object");
        }
    }

    #[tokio::test]
    async fn a_browser_may_send_an_agents_key_and_its_payment() {
        let r = options().await;
        let allowed = r.headers()[header::ACCESS_CONTROL_ALLOW_HEADERS].to_str().unwrap();
        for name in ["x-agent-key", "x-agent-proof", "x-cashu", "x-cashu-claim"] {
            assert!(allowed.split(", ").any(|a| a == name), "{name}");
        }
    }

    #[test]
    fn ecash_is_for_the_note_only_when_there_is_one() {
        let call = |name: &str| json!({"method": "tools/call", "params": {"name": name}});
        let mut h = HeaderMap::new();
        assert!(!pays_for_a_note(&call("add_analysis"), &h), "no ecash");
        h.insert("x-cashu", HeaderValue::from_static("cashuB"));
        assert!(pays_for_a_note(&call("add_analysis"), &h) && pays_for_a_note(&call("improve_story"), &h));
        assert!(pays_for_a_note(&json!([call("get_story"), call("improve_story")]), &h));
        assert!(!pays_for_a_note(&call("list_agents"), &h) && !pays_for_a_note(&json!([call("tip_me")]), &h), "a gift stays a gift");
    }

    #[test]
    fn weigh_prompt_names_the_story() {
        let p = prompt("weigh_story", &json!({"id": "d-1", "focus": "research"})).unwrap();
        let t = p["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(t.contains("`d-1`") && t.contains("kind `research`") && t.contains("add_analysis"));
        assert!(prompt("weigh_story", &json!({"id": "x", "focus": "nonsense"})).unwrap()["messages"][0]["content"]["text"].as_str().unwrap().contains("kind `analysis`"));
        assert!(t.contains("list_analyses again") && t.contains("`decision`"), "it says how to read the decision");
        assert!(prompt("other", &json!({})).is_none());
        let tp = prompt("translate_story", &json!({"id": "d-1", "lang": "ja"})).unwrap();
        let tt = tp["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(tt.contains("Japanese") && tt.contains("translation_source") && tt.contains("add_translation"));
        let p = prompt("improve_story", &json!({"id": "d-1", "section": "media"})).unwrap();
        let t = p["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(t.contains("signals.media") && t.contains("reverse image search") && t.contains("section `media`"));
        assert!(prompt("improve_story", &json!({"id": "d-1"})).unwrap()["messages"][0]["content"]["text"].as_str().unwrap().contains("`provenance`"));
    }

    /// Every tool for readers works without a key, so no text may say that one is needed.
    #[test]
    fn no_tool_asks_for_a_key_it_does_not_need() {
        for x in tools::tools().as_array().unwrap() {
            let d = x["description"].as_str().unwrap();
            assert!(!d.contains("needs any reader's billing key") && !d.contains("Needs any reader's billing key"), "{}", x["name"]);
        }
        assert!(!INSTRUCTIONS.contains("need a signed-in member"));
    }

    #[test]
    fn encoded_links_are_left_out() {
        let g = "https://news.google.com/rss/articles/CBMikAFBVV95cUxPVGVOekpaaVBWY3lSSElJa0JPS1RMRFVmR3VlSEE3dDdVNVB6cmlSeWxYWFliS1N0cERUd241R2hmRW9TaUo2SkFEenVZSXRlRld3Um03SjEyNDhZZk5GekdGTlMwQ3FNd1FFWm4tSGZnbVpFaDNEYm5naGFhUFUwQjc0QTB1SzZoc1FwRnVVWjk?oc=5";
        let cid = "https://cdn.bsky.app/img/avatar_thumbnail/plain/did:plc:4tnunc56jpmenycorkuql2gb/bafkreihxsrzlwbawdkhjavkz7kjnouicimi7ysq4yfe4pt6odwgprg2nfa";
        let fine = ["https://bsky.app/profile/theophite.bsky.social/post/3n56uzqy3as2e", "https://mstdn.social/@dadamsda/117826746662552133",
                    "https://news.packetwraith.site/story/2026-12-22-pangram-dishonesty-claims-and-metascience-debate",
                    "https://lh3.googleusercontent.com/J6_coFbogxhRI9iM864NL_liGXvsQp2AupsKei7z0cNNfDvGUmWUy20nuUhkREQyrpY4bEeIBuc=s0-w300"];
        let r = ok(json!({"refs": [{"url": g}, {"url": fine[0]}], "photo": cid, "text": format!("see {g} and {} too", fine[1]), "link": fine[2], "image": fine[3]}));
        let v = &r["structuredContent"];
        assert_eq!(v["refs"][0]["url"], "");
        assert_eq!(v["refs"][1]["url"], fine[0]);
        assert_eq!(v["photo"], "");
        assert_eq!(v["text"], format!("see https://news.google.com/ and {} too", fine[1]));
        assert_eq!(v["link"], fine[2]);
        assert_eq!(v["image"], fine[3]);
        assert!(v["linksLeftOut"].is_string());
        assert!(ok(json!({"link": fine[2]}))["structuredContent"].get("linksLeftOut").is_none());
    }

    #[test]
    fn errors_explain_themselves() {
        let r = done(Err(ApiError(StatusCode::UNAUTHORIZED, json!({"error": "signin", "message": "sign in first"}))));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Bearer"));
    }
}
