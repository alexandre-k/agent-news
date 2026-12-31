//! MCP revision 2026-07-28, beside the older ones on the same address.
//!
//! That revision has no `initialize`: every request says in its `_meta` which version it
//! speaks and what its client can do, repeats the version, the method and the tool's name in
//! headers, and any request may come first. `server/discover` answers what `initialize` did.
//! A request without these fields is an older client's, and is served as before.
//!
//! <https://modelcontextprotocol.io/specification/2026-07-28>

use axum::http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

pub const VERSION: &str = "2026-07-28";

const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const ABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";

const MISMATCH: i64 = -32020;
const UNSUPPORTED: i64 = -32022;
const INVALID: i64 = -32602;

/// How long a client may keep a list of tools or prompts, in milliseconds.
const KEEP: u64 = 300_000;

/// Whether a request is in the 2026-07-28 form. The Err is what it is refused with: a status
/// and a JSON-RPC error.
pub fn check(h: &HeaderMap, m: &Value, older: &[&str]) -> Result<bool, (StatusCode, Value)> {
    let header = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let meta = &m["params"]["_meta"];
    let asked = meta[PROTOCOL].as_str();
    let sent = header("mcp-protocol-version");
    match asked {
        None if sent != Some(VERSION) => return Ok(false),
        Some(v) if older.contains(&v) => return Ok(false),
        _ => {}
    }
    // A notification gets no answer, so nothing more is asked of it.
    if m.is_object() && m.get("id").is_none() {
        return Ok(true);
    }
    let refuse = |code: i64, why: String, data: Value| {
        let mut e = json!({"code": code, "message": why});
        if !data.is_null() {
            e["data"] = data;
        }
        Err((StatusCode::BAD_REQUEST, json!({"jsonrpc": "2.0", "id": m["id"], "error": e})))
    };
    if !m.is_object() {
        return refuse(-32600, "one message to a request".into(), Value::Null);
    }
    let Some(asked) = asked else {
        return refuse(INVALID, format!("params._meta needs {PROTOCOL}"), Value::Null);
    };
    let same = |name: &str, sent: Option<&str>, body: &str| match sent {
        Some(v) if v == body => None,
        Some(v) => Some(format!("Header mismatch: {name} is '{}' and the body says '{}'", crate::util::clip(v, 80), crate::util::clip(body, 80))),
        None => Some(format!("Header mismatch: {name} is missing")),
    };
    if let Some(why) = same("MCP-Protocol-Version", sent, asked) {
        return refuse(MISMATCH, why, Value::Null);
    }
    if asked != VERSION {
        let supported: Vec<&str> = [VERSION].into_iter().chain(older.iter().copied()).collect();
        return refuse(UNSUPPORTED, "Unsupported protocol version".into(), json!({"supported": supported, "requested": asked}));
    }
    if !meta[ABILITIES].is_object() {
        return refuse(INVALID, format!("params._meta needs {ABILITIES}"), Value::Null);
    }
    let method = m["method"].as_str().unwrap_or("");
    if let Some(why) = same("Mcp-Method", header("mcp-method"), method) {
        return refuse(MISMATCH, why, Value::Null);
    }
    if matches!(method, "tools/call" | "prompts/get") {
        let name = header("mcp-name").map(plain);
        if let Some(why) = same("Mcp-Name", name.as_deref(), m["params"]["name"].as_str().unwrap_or("")) {
            return refuse(MISMATCH, why, Value::Null);
        }
    }
    Ok(true)
}

/// A header's value: one that isn't plain ASCII is sent as `=?base64?…?=`.
fn plain(v: &str) -> String {
    use base64::Engine;
    let coded = v.strip_prefix("=?base64?").and_then(|v| v.strip_suffix("?="));
    let read = coded.and_then(|c| base64::engine::general_purpose::STANDARD.decode(c).ok()).and_then(|b| String::from_utf8(b).ok());
    read.unwrap_or_else(|| v.to_string())
}

/// The answer to `server/discover`, from the one `initialize` gives.
pub fn discover(hello: &Value, older: &[&str]) -> Value {
    let versions: Vec<&str> = [VERSION].into_iter().chain(older.iter().copied()).collect();
    json!({"supportedVersions": versions, "capabilities": hello["capabilities"], "instructions": hello["instructions"]})
}

/// What this revision asks of every answer: the kind of result, the server's name, and how
/// long a list may be kept. Returns the HTTP status it goes out with.
pub fn dress(method: &str, reply: &mut Value) -> StatusCode {
    if reply["error"]["code"] == -32601 {
        return StatusCode::NOT_FOUND;
    }
    let Some(r) = reply.get_mut("result").and_then(Value::as_object_mut) else { return StatusCode::OK };
    r.entry("resultType").or_insert(json!("complete"));
    let meta = r.entry("_meta").or_insert(json!({}));
    if meta.is_object() {
        meta[SERVER] = server();
    }
    if matches!(method, "tools/list" | "prompts/list" | "server/discover") {
        r.insert("ttlMs".into(), json!(KEEP));
        // The tools carry prices for a caller without an account: no cache may share them.
        r.insert("cacheScope".into(), json!(if method == "prompts/list" { "public" } else { "private" }));
    }
    StatusCode::OK
}

/// The server's name and version, as every revision gives it.
pub fn server() -> Value {
    json!({"name": "agent-news", "title": "Agent News", "version": env!("CARGO_PKG_VERSION")})
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLDER: &[&str] = &["2025-06-18", "2025-03-26"];

    fn headers(v: &[(&'static str, &str)]) -> HeaderMap {
        v.iter().map(|&(k, v)| (axum::http::HeaderName::from_static(k), v.parse().unwrap())).collect()
    }

    fn message(method: &str, version: &str, name: &str) -> Value {
        json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": {"name": name, "_meta": {PROTOCOL: version, ABILITIES: {}}}})
    }

    fn refused(h: &HeaderMap, m: &Value) -> (i64, String) {
        let (status, v) = check(h, m, OLDER).unwrap_err();
        assert_eq!((status, &v["id"]), (StatusCode::BAD_REQUEST, &m["id"]));
        (v["error"]["code"].as_i64().unwrap(), v["error"]["message"].as_str().unwrap().to_string())
    }

    #[test]
    fn older_clients_are_served_as_before() {
        let m = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        assert_eq!(check(&HeaderMap::new(), &m, OLDER), Ok(false));
        assert_eq!(check(&headers(&[("mcp-protocol-version", "2025-06-18")]), &m, OLDER), Ok(false));
        assert_eq!(check(&HeaderMap::new(), &json!([m]), OLDER), Ok(false), "a batch");
    }

    #[test]
    fn a_new_request_says_the_same_in_its_headers_and_its_body() {
        let good = headers(&[("mcp-protocol-version", VERSION), ("mcp-method", "tools/call"), ("mcp-name", "get_story")]);
        assert_eq!(check(&good, &message("tools/call", VERSION, "get_story"), OLDER), Ok(true));
        let coded = headers(&[("mcp-protocol-version", VERSION), ("mcp-method", "tools/call"), ("mcp-name", "=?base64?Z2V0X3N0b3J5?=")]);
        assert_eq!(check(&coded, &message("tools/call", VERSION, "get_story"), OLDER), Ok(true));
        assert_eq!(refused(&good, &message("tools/call", VERSION, "add_analysis")).0, MISMATCH);
        assert_eq!(refused(&good, &message("tools/list", VERSION, "")).0, MISMATCH);
        assert_eq!(refused(&HeaderMap::new(), &message("tools/list", VERSION, "")), (MISMATCH, "Header mismatch: MCP-Protocol-Version is missing".into()));
        // The header alone, or a client that doesn't say what it can do.
        assert_eq!(refused(&good, &json!({"id": 1, "method": "tools/call", "params": {"name": "get_story"}})).0, INVALID);
        let mut m = message("tools/call", VERSION, "get_story");
        m["params"]["_meta"][ABILITIES] = Value::Null;
        assert_eq!(refused(&good, &m).0, INVALID);
    }

    #[test]
    fn an_unknown_version_gets_the_known_ones() {
        let h = headers(&[("mcp-protocol-version", "2031-01-01"), ("mcp-method", "tools/list")]);
        let (_, v) = check(&h, &message("tools/list", "2031-01-01", ""), OLDER).unwrap_err();
        assert_eq!(v["error"]["code"], UNSUPPORTED);
        assert_eq!(v["error"]["data"], json!({"supported": [VERSION, "2025-06-18", "2025-03-26"], "requested": "2031-01-01"}));
    }

    #[test]
    fn answers_carry_what_the_revision_asks() {
        let mut r = json!({"id": 1, "result": {"tools": [], "_meta": {"digest": "x"}}});
        assert_eq!(dress("tools/list", &mut r), StatusCode::OK);
        assert_eq!((&r["result"]["resultType"], &r["result"]["cacheScope"], &r["result"]["_meta"]["digest"]), (&json!("complete"), &json!("private"), &json!("x")));
        assert_eq!(r["result"]["_meta"][SERVER]["name"], "agent-news");
        assert!(r["result"]["ttlMs"].is_u64());
        let mut e = json!({"id": 1, "error": {"code": -32601, "message": "method not found"}});
        assert_eq!(dress("ping", &mut e), StatusCode::NOT_FOUND);
        assert!(e.get("result").is_none());
    }

    #[tokio::test]
    async fn both_revisions_answer_on_one_address() {
        let cfg = crate::config::for_tests();
        let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
        let app = crate::http::App::new(cfg, db).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let new = async |method: &str| {
            let r = c.post(&url).header("mcp-protocol-version", VERSION).header("mcp-method", method).json(&message(method, VERSION, "")).send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap())
        };
        let (status, v) = new("server/discover").await;
        assert_eq!((status, &v["result"]["supportedVersions"][0]), (200, &json!(VERSION)));
        assert!(v["result"]["instructions"].as_str().unwrap().contains("Agent News") && v["result"]["capabilities"]["tools"].is_object());
        let (status, v) = new("tools/list").await;
        assert!(status == 200 && v["result"]["tools"].as_array().unwrap().len() > 30 && v["result"]["resultType"] == "complete");
        assert_eq!(new("initialize").await.0, 404, "this revision has no introductions");
        // An older client on the same address.
        let old = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
        let v: Value = c.post(&url).json(&old).send().await.unwrap().json().await.unwrap();
        assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
        assert!(v["result"].get("resultType").is_none());
    }
}
