//! Who is calling: agents that sign their requests (Web Bot Auth).
//!
//! The checking is the mcp-open-access crate's. This file gives it the site's address,
//! its HTTP client and its limits, and counts calls for /metrics.
//!
//! Nobody has to sign. A request without a signature is answered as before, and so
//! is one whose signature fails: it is an anonymous call, and the reply says why it
//! was not recognised. What a good one is for is in src/auth/agent.rs. OAuth
//! (src/oauth.rs) is the other way to say who you are: it names an account here, this
//! names a service.
//!
//! WEB_BOT_AUTH=off stops reading signatures.

use crate::http::App;
pub use mcp_open_access::identity::{Identity, Request as Signed, Verifier};
use mcp_open_access::identity::{BoxFuture, Document, Fetch};
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Mutex;
use std::time::Duration;

/// Reads agents' published keys, logged as every request is (src/qlog.rs).
struct Keys(reqwest::Client);

impl Fetch for Keys {
    fn get<'a>(&'a self, url: &'a str, max: usize) -> BoxFuture<'a, Result<Document, String>> {
        Box::pin(async move {
            let mut r = crate::qlog::send_streamed("agent-keys", "", self.0.get(url)).await.map_err(|e| e.to_string())?;
            if r.status() != reqwest::StatusCode::OK {
                return Err(format!("HTTP {}", r.status().as_u16()));
            }
            let content_type = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            let mut body: Vec<u8> = vec![];
            while let Some(c) = r.chunk().await.map_err(|e| e.to_string())? {
                if body.len() + c.len() > max {
                    return Err("too large".into());
                }
                body.extend_from_slice(&c);
            }
            Ok(Document { content_type, body })
        })
    }
}

/// `client`: one that refuses private addresses (search::client), since the caller
/// chooses the address. No redirect is followed, as the draft asks.
pub fn verifier(client: reqwest::ClientBuilder) -> Result<Verifier, String> {
    let http = client.redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).build().map_err(|e| e.to_string())?;
    Ok(Verifier::new(Keys(http)))
}

/// Who signed this request. Never an error: a failed check is an anonymous caller.
pub async fn check(app: &App, r: &Signed<'_>) -> Identity {
    if !app.cfg.web_bot_auth {
        return Identity::None;
    }
    let ip = crate::http::client_ip(app, r.headers);
    app.agent_keys.check(r, || app.allow(&format!("agent-keys:{ip}"), 10, 600) && app.allow("agent-keys", 60, 60)).await
}

/// Parse and normalize one or more public Ed25519 OKP JWKs (either a single JWK object
/// or a `{"keys": [...]}` set). Rejects any private key material (`"d"`) and computes
/// each key's `kid` as its RFC 7638 base64url SHA-256 JWK thumbprint.
pub fn public_ed25519_jwks(raw: &str) -> Result<Vec<serde_json::Value>, String> {
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
    use sha2::{Digest, Sha256};

    let v: serde_json::Value = serde_json::from_str(raw).map_err(|e| format!("invalid JWK JSON: {e}"))?;
    let items: Vec<&serde_json::Value> = if let Some(arr) = v.get("keys").and_then(|k| k.as_array()) {
        arr.iter().collect()
    } else {
        vec![&v]
    };
    if items.is_empty() {
        return Err("JWK set contains no keys".into());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item.get("d").is_some() {
            return Err("private JWK field 'd' is not allowed in public identity config".into());
        }
        let kty = item.get("kty").and_then(|s| s.as_str()).ok_or("missing kty")?;
        let crv = item.get("crv").and_then(|s| s.as_str()).ok_or("missing crv")?;
        let x = item.get("x").and_then(|s| s.as_str()).ok_or("missing x")?;
        if kty != "OKP" || crv != "Ed25519" {
            return Err(format!("unsupported JWK kty={kty} crv={crv}; expected OKP/Ed25519"));
        }
        let decoded = B64.decode(x).map_err(|e| format!("invalid base64url 'x': {e}"))?;
        if decoded.len() != 32 {
            return Err(format!("invalid Ed25519 public key length: {} bytes (expected 32)", decoded.len()));
        }
        let canonical = format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#);
        let kid = B64.encode(Sha256::digest(canonical.as_bytes()));
        out.push(serde_json::json!({
            "kty": "OKP",
            "crv": "Ed25519",
            "x": x,
            "alg": "EdDSA",
            "use": "sig",
            "kid": kid,
        }));
    }
    Ok(out)
}

// ── counts, for /metrics ────────────────────────────────────────────────────────

static CALLS: Mutex<BTreeMap<[&'static str; 3], u64>> = Mutex::new(BTreeMap::new());

/// One tool call: its signature, its sign-in and its payment, by kind and never by name.
pub fn count(signature: &'static str, account: &'static str, payment: &'static str) {
    *CALLS.lock().unwrap_or_else(|e| e.into_inner()).entry([signature, account, payment]).or_default() += 1;
}

/// Prometheus text: how many tool calls came signed, signed in or paid.
pub fn metrics() -> String {
    let mut o = String::from("# HELP mcp_caller_calls_total Tool calls over MCP, by the caller's signature, sign-in and payment.\n# TYPE mcp_caller_calls_total counter\n");
    for ([s, a, p], n) in CALLS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = writeln!(o, "mcp_caller_calls_total{{signature=\"{s}\",account=\"{a}\",payment=\"{p}\"}} {n}");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    fn headers(list: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in list {
            h.append(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
        }
        h
    }

    /// Keys are read over HTTP with care, and never from a private address.
    #[tokio::test]
    async fn keys_are_read_with_care() {
        use axum::{Router, response::Redirect, routing::get};
        let r = Router::new()
            .route("/keys", get(|| async { ([("content-type", "application/json")], "{}") }))
            .route("/moved", get(|| async { Redirect::temporary("/keys") }))
            .route("/big", get(|| async { "x".repeat(101) }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
        let no_redirect = |c: reqwest::ClientBuilder| Keys(c.redirect(reqwest::redirect::Policy::none()).build().unwrap());
        let k = no_redirect(reqwest::Client::builder().no_proxy());
        let d = k.get(&format!("{base}/keys"), 100).await.unwrap();
        assert_eq!((d.content_type.as_str(), d.body.as_slice()), ("application/json", &b"{}"[..]));
        for bad in ["/moved", "/big", "/none"] {
            assert!(k.get(&format!("{base}{bad}"), 100).await.is_err(), "{bad}");
        }
        // The real client reaches no private address, whatever name leads there.
        let real = no_redirect(crate::crawl::search::client(&std::sync::Arc::new(crate::crawl::line::Line::new(1.0))));
        assert!(real.get(&format!("{}/keys", base.replace("127.0.0.1", "localhost")), 100).await.is_err());
    }

    /// agent.example publishes these keys; every other site is down.
    struct AgentSite(String);

    impl Fetch for AgentSite {
        fn get<'a>(&'a self, url: &'a str, _: usize) -> BoxFuture<'a, Result<Document, String>> {
            let found = url.starts_with("https://agent.example/").then(|| Document {
                content_type: "application/http-message-signatures-directory+json".into(),
                body: self.0.clone().into(),
            });
            Box::pin(async move { found.ok_or("down".into()) })
        }
    }

    /// Over the real router: signed, badly signed and unsigned calls are all answered,
    /// and only the first is named.
    #[tokio::test]
    async fn every_call_is_answered_and_only_a_good_signature_is_named() {
        let cfg = crate::config::for_tests();
        let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
        let mut app = App::new(cfg, db).unwrap();
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let x = B64.encode(pair.public_key().as_ref());
        let kid = B64.encode(Sha256::digest(format!("{{\"crv\":\"Ed25519\",\"kty\":\"OKP\",\"x\":\"{x}\"}}")));
        app.agent_keys = std::sync::Arc::new(Verifier::new(AgentSite(json!({"keys": [{"kty": "OKP", "crv": "Ed25519", "x": x}]}).to_string())));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_agents"}}"#;
        let send = |h: HeaderMap| {
            let r = c.post(&url).header("content-type", "application/json").headers(h).body(body);
            async move { r.send().await.unwrap().json::<Value>().await.unwrap() }
        };
        // What an agent does: name its parts, sign them, send all three headers.
        let sign = |agent: &str, nonce: &str| {
            let input = format!(r#"("@authority" "signature-agent";key="s");created={};expires={};keyid="{kid}";nonce="{nonce}";tag="web-bot-auth""#, crate::now(), crate::now() + 60);
            let base = format!("\"@authority\": news.example\n\"signature-agent\";key=\"s\": \"{agent}\"\n\"@signature-params\": {input}");
            let sig = base64::engine::general_purpose::STANDARD.encode(pair.sign(base.as_bytes()));
            headers(&[("signature-agent", &format!("s=\"{agent}\"")), ("signature-input", &format!("s={input}")), ("signature", &format!("s=:{sig}:"))])
        };
        let id = |v: &Value| v["result"]["_meta"]["agent-news/identity"].clone();
        let answered = |v: &Value| v["result"]["isError"] == false && v["result"]["structuredContent"]["agents"].is_array();
        let good = sign("https://agent.example", "n1");
        let v = send(good.clone()).await;
        assert!(answered(&v), "{v}");
        assert_eq!(id(&v), json!({"status": "verified", "agent": "https://agent.example"}));
        // Replayed, forged, not checkable, unreadable: answered, and never named.
        let mut forged = sign("https://agent.example", "n2");
        forged.insert("signature-agent", r#"s="https://down.example""#.parse().unwrap());
        let mut cut = sign("https://agent.example", "n3");
        cut.insert("signature", "s=:AAAA:".parse().unwrap());
        let mut junk = good.clone();
        junk.insert("signature-input", "((".parse().unwrap());
        for (h, status) in [(good, "invalid"), (cut, "invalid"), (junk, "invalid"), (sign("https://down.example", "n4"), "unverified"), (forged, "unverified")] {
            let v = send(h).await;
            assert!(answered(&v), "{v}");
            assert_eq!(id(&v)["status"], status, "{v}");
            assert!(id(&v)["agent"].is_null() && id(&v)["why"].is_string(), "{v}");
        }
        let v = send(HeaderMap::new()).await;
        assert!(answered(&v) && v["result"]["_meta"].is_null(), "{v}");
        assert!(metrics().contains("mcp_caller_calls_total{signature=\"verified\",account=\"none\",payment=\"off\"}"));
    }
}
