//! MCP endpoint: the site's coverage as tools for AI assistants.
//!
//! Streamable HTTP transport, stateless: `POST /mcp` takes one JSON-RPC message
//! (or a batch, for older clients) and answers with JSON. No session id, no
//! server-sent events; every tool answers in one response.
//!
//! Reading needs nothing. The member tools (find, discuss, ask, comment) take
//! `Authorization: Bearer <billing key>`, the same key a member connects on the
//! site, and cost exactly what they cost on the site: the monthly allowance
//! first, then the member's own credit. Cookies are ignored here, so a web page
//! on another site cannot act for a signed-in reader.
//!
//! Each tool calls the same handler as the REST API, so limits, prices and
//! checks are one code path.

use crate::app::{self, ApiError, App};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Altera News is a balanced news site. Each story lists what happened, what is confirmed, \
what is disputed, who says what, the strongest case for and against with the strongest reply to each, a \
cross-check against media from rival or non-aligned countries, blind spots and framing. Every point carries \
two labels about how it reads, not whether it is true: `tone` (-2 hostile to 2 approving, its sentiment) and \
`kind` (\"fact\" when it reads as a plain checkable statement, \"claim\" for one party's assertion, \"opinion\"). \
The site does not fact-check claims itself. Readers do, with their own model: read a story with get_story, \
follow its links and do your own research, then publish your analysis, research, sentiment reading or fact \
check with add_analysis, citing links; list_analyses shows what readers added. The prompt `weigh_story` \
gives a ready-made method. Every point cites numbered sources in `refs`; `refs` at the top level of a story \
maps each number to an outlet, country and link. Quote the outlet and give the link when you rely on a point. \
Summaries are written by a language model, so check the linked reporting before treating a point as fact. \
Reading is free. add_analysis needs any reader's billing key as a bearer token and costs nothing; find_story, \
discuss_story, ask_story and post_comment need a member's key.";

fn tools() -> Value {
    let lang = json!({"type": "string", "enum": ["en", "ja", "fr", "es", "pt", "de", "ru", "zh"],
        "description": "reader's language; stories are translated on first request and cached (default en)"});
    let topic = json!({"type": "string", "enum": crate::pipeline::TOPICS});
    let ro = json!({"readOnlyHint": true, "openWorldHint": false});
    json!([
        {"name": "front_page", "title": "Front page",
         "description": "The latest edition: the day's main stories, each with headline, summary, motion and source counts.",
         "inputSchema": {"type": "object", "properties": {"lang": lang}}, "annotations": ro},
        {"name": "list_stories", "title": "List or search stories",
         "description": "Stories newest first, filtered by topic, kind (edition = picked by the editor, discussed = brought by readers) or trend slug; or search headlines and summaries with `query` (English words match best). Page with `before` = the `created` of the last story.",
         "inputSchema": {"type": "object", "properties": {
            "topic": topic, "kind": {"type": "string", "enum": ["edition", "discussed"]},
            "trend": {"type": "string"}, "query": {"type": "string", "maxLength": 200},
            "before": {"type": "integer"}, "lang": lang}}, "annotations": ro},
        {"name": "get_story", "title": "Read a story's full analysis",
         "description": "The whole brief of one story: facts, disputes, perspectives, case for and against with rebuttals, rival-country cross-check, blind spots, framing, unknowns, each point labelled with `tone` (-2..2 sentiment) and `kind` (fact, claim or opinion: how it reads, not a verdict), and the numbered sources with links. If `translation` is \"pending\", call again in a minute for the translated text; \"unavailable\" means it stays in English.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}, "lang": lang}}, "annotations": ro},
        {"name": "trends", "title": "Trending topics",
         "description": "What people are discussing now, clustered from Google Trends, Hacker News, Reddit, Wikipedia, Mastodon and Bluesky, with the signals behind each trend.",
         "inputSchema": {"type": "object", "properties": {"lang": lang}}, "annotations": ro},
        {"name": "get_comments", "title": "Members' comments on a story",
         "description": "Comments on a story, best liked first, with like and dislike counts.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}, "annotations": ro},
        {"name": "find_story", "title": "Find a story to discuss (members)",
         "description": "Given a link or a few words, find matching coverage. Returns an existing story if one covers it, else candidates to pass to discuss_story. Costs nothing.",
         "inputSchema": {"type": "object", "required": ["input"], "properties": {"input": {"type": "string", "minLength": 3, "maxLength": 500}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "discuss_story", "title": "Weigh a story for everyone (members)",
         "description": "Build a full balanced analysis of a story and publish it on the site for every reader. Counts against the member's monthly allowance, then their credit. Returns a job id; poll job_status (about 1 to 3 minutes).",
         "inputSchema": {"type": "object", "required": ["title"], "properties": {
            "title": {"type": "string", "maxLength": 220}, "url": {"type": "string"},
            "query": {"type": "string", "maxLength": 300}, "trend": {"type": "string"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}},
        {"name": "job_status", "title": "Progress of discuss_story",
         "description": "Status (running, done, failed), current step, and the story id once done.",
         "inputSchema": {"type": "object", "required": ["job"], "properties": {"job": {"type": "string"}}}, "annotations": ro},
        {"name": "ask_story", "title": "Ask about a story (members)",
         "description": "A follow-up question answered from the story's sources, citing them. Counts against the member's monthly questions, then their credit.",
         "inputSchema": {"type": "object", "required": ["id", "question"], "properties": {
            "id": {"type": "string"}, "question": {"type": "string", "minLength": 3, "maxLength": 600}, "lang": lang}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "read_feeds", "title": "Read news feeds",
         "description": "Without `url`: the feeds the front page starts from, newest items first. With `url`: any public RSS or Atom feed, or a news site whose feed is found for you. Each item that has already been weighed carries its `story` id for get_story; pass the others to discuss_story.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string", "maxLength": 2000}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "list_analyses", "title": "Readers' analyses of a story",
         "description": "What readers added to a story with their own AI models: analyses, research, sentiment readings and fact checks, each with its author's handle, the model they used, and links. These are readers' work, not the site's: weigh them like any source.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}, "annotations": ro},
        {"name": "add_analysis", "title": "Publish your analysis of a story",
         "description": "Publish analysis or research you did with your own model on a story, for every reader, under the reader's handle and with the model named. Use kind \"factcheck\" to test claims against evidence, \"research\" for background you found, \"sentiment\" for how coverage feels, \"analysis\" for anything else. Write plainly in the reader's language, keep facts apart from opinion, and cite every source in `links`. Costs nothing; needs any reader's billing key as a bearer token. At most ten an hour.",
         "inputSchema": {"type": "object", "required": ["id", "title", "body"], "properties": {
            "id": {"type": "string"},
            "kind": {"type": "string", "enum": crate::app::ANALYSIS_KINDS, "description": "default analysis"},
            "title": {"type": "string", "minLength": 1, "maxLength": 200},
            "body": {"type": "string", "minLength": 1, "maxLength": 12000, "description": "plain text; blank lines separate paragraphs"},
            "links": {"type": "array", "maxItems": 20, "items": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}, "title": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80, "description": "the model that wrote it, such as claude-opus-5-5"},
            "lang": lang}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "post_comment", "title": "Comment on a story (members)",
         "description": "Post a public comment under the member's pseudonym. Visible to everyone. At most ten per ten minutes.",
         "inputSchema": {"type": "object", "required": ["id", "body"], "properties": {
            "id": {"type": "string"}, "body": {"type": "string", "minLength": 1, "maxLength": 2000}, "lang": lang}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
    ])
}

fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, GET, OPTIONS"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, accept, mcp-protocol-version, mcp-session-id"),
    );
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

pub async fn post(State(app): State<App>, h: HeaderMap, body: axum::body::Bytes) -> Response {
    let msg: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return cors(Json(rpc_err(Value::Null, -32700, "parse error")).into_response()),
    };
    // Only the bearer key and the client address go to the handlers.
    let mut hh = HeaderMap::new();
    for k in [header::AUTHORIZATION.as_str(), app.cfg.client_ip_header.as_str(), "x-real-ip"] {
        if let Some(v) = h.get(k) {
            hh.insert(header::HeaderName::from_bytes(k.as_bytes()).expect("header name"), v.clone());
        }
    }
    let out = match msg {
        Value::Array(list) if !list.is_empty() => {
            let mut res = vec![];
            for m in list.into_iter().take(20) {
                if let Some(r) = one(&app, &hh, m).await {
                    res.push(r);
                }
            }
            if res.is_empty() { None } else { Some(Value::Array(res)) }
        }
        m => one(&app, &hh, m).await,
    };
    cors(match out {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    })
}

fn rpc_err(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// One JSON-RPC message; None for a notification (or a response we never asked for).
async fn one(app: &App, h: &HeaderMap, m: Value) -> Option<Value> {
    let Some(method) = m["method"].as_str() else {
        return m.get("id").filter(|_| m.get("result").is_none() && m.get("error").is_none())
            .map(|id| rpc_err(id.clone(), -32600, "invalid request"));
    };
    let id = m.get("id")?.clone();
    let p = &m["params"];
    let result = match method {
        "initialize" => {
            let asked = p["protocolVersion"].as_str().unwrap_or("");
            let v = if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] };
            json!({
                "protocolVersion": v,
                "capabilities": {"tools": {"listChanged": false}, "prompts": {"listChanged": false}},
                "serverInfo": {"name": "altera-news", "title": "Altera News", "version": env!("CARGO_PKG_VERSION")},
                "instructions": INSTRUCTIONS,
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "prompts/list" => json!({"prompts": prompts()}),
        "prompts/get" => match prompt(p["name"].as_str().unwrap_or(""), &p["arguments"]) {
            Some(r) => r,
            None => return Some(rpc_err(id, -32602, "unknown prompt")),
        },
        "tools/call" => {
            let name = p["name"].as_str().unwrap_or("");
            let args = if p["arguments"].is_object() { p["arguments"].clone() } else { json!({}) };
            match call(app, h, name, args).await {
                Some(r) => r,
                None => return Some(rpc_err(id, -32602, &format!("unknown tool: {name}"))),
            }
        }
        _ => return Some(rpc_err(id, -32601, "method not found")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn prompts() -> Value {
    json!([{
        "name": "weigh_story",
        "title": "Weigh a story with your own model",
        "description": "Read an Altera News story, research it, and publish your own analysis or fact check on it.",
        "arguments": [
            {"name": "id", "description": "the story id (from front_page or list_stories)", "required": true},
            {"name": "focus", "description": "what to look at: factcheck, research, sentiment or analysis (default factcheck)", "required": false},
        ],
    }])
}

fn prompt(name: &str, a: &Value) -> Option<Value> {
    if name != "weigh_story" {
        return None;
    }
    let id = a["id"].as_str().unwrap_or("").trim();
    let focus = a["focus"].as_str().map(|f| f.trim().to_ascii_lowercase()).filter(|f| crate::app::ANALYSIS_KINDS.contains(&f.as_str())).unwrap_or_else(|| "factcheck".into());
    let text = format!(
        "Weigh the Altera News story `{id}` with your own judgement, then publish what you found.\n\n\
1. Read it with get_story (id `{id}`), and what readers already added with list_analyses.\n\
2. Its points carry `kind` (fact, claim, opinion) and `tone` (-2..2): how they read, not whether they hold. \
Pick the claims that matter most, especially those labelled fact or claim.\n\
3. Check them: open the numbered sources' links, look for primary material (records, data, documents) and for \
reporting from different countries and camps. Agreement across rival camps is strong evidence; one camp, or one \
government's media, counts as one voice; a claimant is not evidence for itself.\n\
4. Publish with add_analysis: id `{id}`, kind `{focus}`, a short title, a plain-text body that keeps what is \
established apart from what is not, and every source you used in `links`. Name your model in `model`.\n\
Do not invent sources, numbers or quotes. Say plainly what you could not check."
    );
    Some(json!({
        "description": "Weigh a story with your own model",
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
    }))
}

fn ok(v: Value) -> Value {
    json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})
}
fn fail(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": msg}], "isError": true})
}

/// A handler's answer as a tool result. Errors carry the reason and, for
/// money, where to add credit, so the assistant can tell its user.
fn done(r: Result<Json<Value>, ApiError>) -> Value {
    match r {
        Ok(Json(v)) => ok(v),
        Err(ApiError(st, v)) => {
            let code = v["error"].as_str().unwrap_or("error");
            let mut msg = format!("{} ({code}, HTTP {})", v["message"].as_str().unwrap_or("failed"), st.as_u16());
            if code == "signin" {
                msg.push_str(": send a member's billing key as `Authorization: Bearer <key>`");
            }
            if let Some(u) = v["topup_url"].as_str() {
                msg.push_str(&format!("; credit can be added at {u}"));
            }
            fail(&msg)
        }
    }
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, Value> {
    serde_json::from_value(v).map_err(|e| fail(&format!("invalid arguments: {e}")))
}

fn text(a: &Value, k: &str) -> String {
    a[k].as_str().unwrap_or("").to_string()
}

async fn call(app: &App, h: &HeaderMap, name: &str, a: Value) -> Option<Value> {
    let st = || State(app.clone());
    let hh = || h.clone();
    let lang = json!({"lang": a["lang"]});
    Some(match name {
        "front_page" => match args(lang) {
            Ok(q) => done(app::edition(st(), Query(q)).await),
            Err(e) => e,
        },
        "list_stories" => {
            let q = json!({"kind": a["kind"], "topic": a["topic"], "trend": a["trend"], "before": a["before"],
                           "lang": a["lang"], "q": a["query"]});
            match args(q) {
                Ok(q) => done(app::stories(st(), Query(q)).await),
                Err(e) => e,
            }
        }
        "get_story" => {
            let id = text(&a, "id");
            let q = match args::<app::LangQ>(lang.clone()) {
                Ok(q) => q,
                Err(e) => return Some(e),
            };
            let r = app::story(st(), Path(id.clone()), Query(q)).await;
            if let Ok(Json(v)) = &r
                && v["translation"] == "missing"
                && let Ok(b) = args(json!({"lang": a["lang"]}))
            {
                // Start the translation; the next call gets it.
                let mut v = v.clone();
                v["translation"] = match app::translate_story(st(), hh(), Path(id), Json(b)).await {
                    Ok(Json(t)) => t["status"].clone(),
                    Err(_) => json!("unavailable"),
                };
                return Some(ok(v));
            }
            done(r)
        }
        "trends" => match args(lang) {
            Ok(q) => done(app::trends(st(), Query(q)).await),
            Err(e) => e,
        },
        "get_comments" => done(app::comments(st(), HeaderMap::new(), Path(text(&a, "id"))).await),
        "find_story" => match args(json!({"input": a["input"]})) {
            Ok(b) => done(app::discuss_find(st(), hh(), Json(b)).await),
            Err(e) => e,
        },
        "discuss_story" => {
            let b = json!({"title": a["title"], "url": a["url"], "query": a["query"].as_str().unwrap_or(""),
                           "trend": a["trend"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(app::discuss(st(), hh(), Json(b)).await),
                Err(e) => e,
            }
        }
        "job_status" => done(app::job(st(), Path(text(&a, "job"))).await),
        "ask_story" => {
            let b = json!({"question": a["question"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(app::ask(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "post_comment" => {
            let b = json!({"body": a["body"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(app::add_comment(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "read_feeds" => match a["url"].as_str().filter(|u| !u.trim().is_empty()) {
            None => done(app::feeds(st()).await),
            Some(u) => match args(json!({"url": u})) {
                Ok(q) => done(app::feed(st(), hh(), Query(q)).await),
                Err(e) => e,
            },
        },
        "list_analyses" => done(app::analyses(st(), hh(), Path(text(&a, "id"))).await),
        "add_analysis" => {
            let b = json!({"kind": a["kind"].as_str().unwrap_or("analysis"), "title": a["title"], "body": a["body"],
                           "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(app::add_analysis(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_are_objects() {
        let t = tools();
        let list = t.as_array().unwrap();
        assert_eq!(list.len(), 13);
        assert!(list.iter().any(|x| x["name"] == "add_analysis") && !list.iter().any(|x| x["name"] == "vote_claim"));
        for x in list {
            assert!(x["name"].as_str().unwrap().chars().all(|c| c.is_ascii_lowercase() || c == '_'));
            assert_eq!(x["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn weigh_prompt_names_the_story() {
        let p = prompt("weigh_story", &json!({"id": "d-1", "focus": "research"})).unwrap();
        let t = p["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(t.contains("`d-1`") && t.contains("kind `research`") && t.contains("add_analysis"));
        assert!(prompt("weigh_story", &json!({"id": "x", "focus": "nonsense"})).unwrap()["messages"][0]["content"]["text"].as_str().unwrap().contains("kind `factcheck`"));
        assert!(prompt("other", &json!({})).is_none());
    }

    #[test]
    fn errors_explain_themselves() {
        let r = done(Err(ApiError(StatusCode::UNAUTHORIZED, json!({"error": "signin", "message": "sign in first"}))));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Bearer"));
    }
}
