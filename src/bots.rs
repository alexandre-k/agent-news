//! Automated clients are asked to use the MCP server instead of the website.
//!
//! The website and its JSON API are made for people in a browser: every page
//! load fans out to several requests, and crawling it costs the site far more
//! than the same reading over MCP (one call per story, compact, cacheable).
//! So a request from a bot (by its User-Agent) gets `429 Too Many Requests`
//! with a plain explanation and the MCP address, and so does any client that
//! sends more requests than a person reading could. What stays open to bots:
//! the MCP server and the documents that describe it.
//!
//! Settings: BOT_GATE=on|off, BOT_ALLOW (comma-separated User-Agent words let
//! through, e.g. "Googlebot,bingbot"), BOT_RATE (requests per IP per five
//! minutes on the website and API; 0 = no limit).

use axum::{
    body::Body,
    extract::State,
    http::{HeaderValue, Request, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use serde_json::json;

use crate::app::App;

/// Words in a User-Agent that mark a crawler, scraper, AI fetcher or HTTP library.
const BOT_WORDS: &[&str] = &[
    "bot", "crawl", "spider", "slurp", "scrape", "scrapy", "fetcher", "archiver", "headless", "phantomjs",
    "puppeteer", "playwright", "selenium", "curl/", "wget", "httpie", "python-requests", "python-urllib",
    "aiohttp", "httpx", "go-http-client", "java/", "okhttp", "apache-httpclient", "libwww", "lwp::",
    "node-fetch", "undici", "axios", "got (", "ruby", "php/", "guzzle", "dart:io", "reqwest", "postman",
    "insomnia", "gptbot", "chatgpt-user", "oai-searchbot", "claudebot", "claude-web", "anthropic-ai",
    "ccbot", "bytespider", "perplexity", "cohere-ai", "diffbot", "amazonbot", "applebot", "facebookexternalhit",
    "meta-externalagent", "youbot", "imagesiftbot", "omgili", "dataforseo", "semrush", "ahrefs", "mj12",
    "petalbot", "yandex", "baiduspider", "sogou", "google-extended", "googleother", "feedfetcher",
];

/// The User-Agent word that marks this client as a bot, if any. No User-Agent at all counts.
pub fn bot_word(ua: &str, allow: &[String]) -> Option<&'static str> {
    let ua = ua.trim().to_ascii_lowercase();
    if ua.is_empty() {
        return Some("no user agent");
    }
    if allow.iter().any(|a| !a.is_empty() && ua.contains(a.as_str())) {
        return None;
    }
    // Browsers all send "Mozilla/5.0 (...)"; anything else is a program.
    if let Some(w) = BOT_WORDS.iter().find(|w| ua.contains(**w)) {
        return Some(w);
    }
    if !ua.starts_with("mozilla/") && !ua.starts_with("opera/") {
        return Some("not a browser");
    }
    None
}

/// Paths open to every client: the MCP server, what describes it, health probes,
/// and the static agent package (fetched by deploy tools).
pub fn open_path(path: &str) -> bool {
    matches!(path, "/mcp" | "/mcp/member" | "/llms.txt" | "/robots.txt" | "/healthz" | "/readyz" | "/api/version" | "/favicon.ico" | "/agent-manifest.json" | "/links.json")
        || path.starts_with("/.well-known/")
        || path.starts_with("/oauth/")
        || path.starts_with("/agent/")
        || path.starts_with("/brand/")
        || path.starts_with("/fonts/")
}

/// Static files a browser loads with every page; not counted against the rate.
fn asset(path: &str) -> bool {
    matches!(path, "/app.js" | "/style.css") || path.starts_with("/i18n/")
}

pub fn message(public: &str, why: &str) -> String {
    format!(
        "429 Too Many Requests: please use our MCP server instead.\n\n\
This website is made for people reading in a browser. {why}\n\n\
To lower the load, connect your own agent to Agent News over the Model Context Protocol (MCP). \
It gives every story, its sources, sentiment and signals in one compact call, needs no account to read, \
and your agent can also add analyses, corrections and translations for every reader.\n\n\
  MCP server (streamable HTTP): {public}/mcp\n\
  How to connect, and what it offers: {public}/llms.txt\n\
  Claude Code: claude mcp add --transport http agent-news {public}/mcp\n\n\
Thank you for helping keep the site fast and free for everyone.\n"
    )
}

fn refuse(public: &str, path: &str, why: &str, retry: u32) -> Response {
    let text = message(public, why);
    let mut r = if path.starts_with("/api/") || path.starts_with("/md/") {
        let body = json!({
            "error": "bot",
            "message": text,
            "mcp": format!("{public}/mcp"),
            "docs": format!("{public}/llms.txt"),
        });
        (StatusCode::TOO_MANY_REQUESTS, axum::Json(body)).into_response()
    } else {
        (StatusCode::TOO_MANY_REQUESTS, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response()
    };
    let h = r.headers_mut();
    h.insert(header::RETRY_AFTER, HeaderValue::from(retry));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(v) = HeaderValue::from_str(&format!("<{public}/mcp>; rel=\"service\", <{public}/llms.txt>; rel=\"describedby\"")) {
        h.insert(header::LINK, v);
    }
    r
}

/// The refusal, with the reason for the request's log line.
fn gated(mut r: Response, why: String) -> Response {
    r.extensions_mut().insert(crate::app::Why(why));
    r
}

/// Middleware: answer bots, and clients faster than any reader, with 429 and the MCP address.
pub async fn gate(State(app): State<App>, req: Request<Body>, next: Next) -> Response {
    let path = req.uri().path();
    if !app.cfg.bot_gate || open_path(path) || req.method() == axum::http::Method::OPTIONS {
        return next.run(req).await;
    }
    let ua = req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    if let Some(w) = bot_word(ua, &app.cfg.bot_allow) {
        let why = "Automated clients are not served here, so that people reading are not slowed down.";
        return gated(refuse(&app.cfg.public_url, path, why, 3600),
            format!("bot gate (BOT_GATE): the User-Agent looks automated ({w}); let it through with BOT_ALLOW, or use /mcp"));
    }
    if app.cfg.bot_rate > 0 && !asset(path) {
        let ip = crate::app::client_ip(&app, req.headers());
        if !app.allow(&format!("gate:{ip}"), app.cfg.bot_rate, 300) {
            let why = "This address sent more requests than a person reading could, so it looks automated.";
            return gated(refuse(&app.cfg.public_url, path, why, 300),
                format!("bot gate (BOT_RATE): {ip} sent over {} requests in five minutes", app.cfg.bot_rate));
        }
    }
    next.run(req).await
}

/// robots.txt: crawl nothing but the MCP server and what describes it.
pub async fn robots(State(app): State<App>) -> Response {
    let u = &app.cfg.public_url;
    let mut body = format!(
        "# Agent News is made for people in a browser. Automated clients get 429 here.\n\
# Please use our MCP server with your own agent instead: {u}/mcp\n\
# How to connect: {u}/llms.txt\n\n"
    );
    for a in app.cfg.bot_allow.iter().filter(|a| !a.is_empty()) {
        body += &format!("User-agent: {a}\nAllow: /\n\n");
    }
    body += "User-agent: *\nAllow: /llms.txt\nAllow: /mcp\nAllow: /.well-known/\nAllow: /agent-manifest.json\nDisallow: /\n";
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "public, max-age=3600")], body)
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

    #[test]
    fn bots_are_told_apart_from_browsers() {
        let none: Vec<String> = vec![];
        assert_eq!(bot_word(CHROME, &none), None);
        assert_eq!(bot_word("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Safari/604.1", &none), None);
        assert_eq!(bot_word("", &none), Some("no user agent"));
        assert_eq!(bot_word("curl/8.6.0", &none), Some("curl/"));
        assert_eq!(bot_word("python-requests/2.32", &none), Some("python-requests"));
        assert!(bot_word("Mozilla/5.0 (compatible; GPTBot/1.2; +https://openai.com/gptbot)", &none).is_some());
        assert!(bot_word("Mozilla/5.0 (compatible; Googlebot/2.1)", &none).is_some());
        assert!(bot_word("Mozilla/5.0 (X11; Linux) HeadlessChrome/131.0", &none).is_some());
        assert_eq!(bot_word("SomeTool/1.0", &none), Some("not a browser"));
        let allow = vec!["googlebot".to_string()];
        assert_eq!(bot_word("Mozilla/5.0 (compatible; Googlebot/2.1)", &allow), None);
    }

    #[test]
    fn mcp_and_its_docs_stay_open() {
        for p in ["/mcp", "/llms.txt", "/robots.txt", "/.well-known/nsdeploy.json", "/healthz", "/agent/site.js"] {
            assert!(open_path(p), "{p}");
        }
        for p in ["/", "/story/x", "/api/edition", "/api/stories/x", "/md/x"] {
            assert!(!open_path(p), "{p}");
        }
        let m = message("https://news.example", "x");
        assert!(m.contains("https://news.example/mcp") && m.contains("own agent"));
    }

    /// The real router: bots get 429 and the MCP address; browsers and /mcp do not.
    #[tokio::test]
    async fn the_router_sends_bots_to_mcp() {
        // Only this test reads the environment.
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
            std::env::set_var("PUBLIC_URL", "https://news.example");
            std::env::set_var("BOT_RATE", "40");
        }
        let cfg = crate::config::Config::from_env().expect("config");
        let db = crate::db::Db::connect(&cfg.database_url, 1).await.expect("lazy pool");
        let open_cfg = cfg.clone();
        let open_db = db.clone();
        let app = crate::app::App::new(cfg, db).expect("app");
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::app::router(app)).await.unwrap() });
        let c = reqwest::Client::new();
        let get = |path: &str, ua: &str| {
            let mut r = c.get(format!("{base}{path}"));
            if !ua.is_empty() {
                r = r.header("user-agent", ua);
            }
            r.send()
        };
        let r = get("/api/edition", "curl/8.6").await.unwrap();
        assert_eq!(r.status(), 429);
        assert_eq!(r.headers()["retry-after"], "3600");
        assert!(r.headers()["link"].to_str().unwrap().contains("https://news.example/mcp"));
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["error"], "bot");
        assert_eq!(v["mcp"], "https://news.example/mcp");
        let r = get("/story/abc", "").await.unwrap();
        assert_eq!(r.status(), 429);
        assert!(r.text().await.unwrap().contains("please use our MCP server"));
        assert_eq!(get("/story/abc", CHROME).await.unwrap().status(), 200);
        assert_eq!(get("/llms.txt", "GPTBot/1.2").await.unwrap().status(), 200);
        // The agent network, at the address llms.txt gives.
        let net = get("/agent/agent_news", "local-agent/1").await.unwrap();
        assert_eq!(net.status(), 200);
        assert!(net.text().await.unwrap().contains("website_improve_story"));
        // The site's own MCP server is in it at its full address, and its origin is an
        // allowed peer, as callers on other sites and the reference runtime need.
        let net: serde_json::Value = get("/agent/agent_news.network.json", "local-agent/1").await.unwrap().json().await.unwrap();
        assert!(net.to_string().contains("\"https://news.example/mcp\"") && !net.to_string().contains("\"/mcp\""), "{net}");
        let m: serde_json::Value = get("/agent/agent-manifest.json", "local-agent/1").await.unwrap().json().await.unwrap();
        assert!(m["allowed_peers"].as_array().unwrap().iter().any(|p| p == "https://news.example"), "{m}");
        // The folder that holds the manifest is a page that runs the network.
        for page in ["/agent/", "/agent"] {
            let r = get(page, CHROME).await.unwrap();
            assert_eq!(r.status(), 200, "{page}");
            assert!(r.text().await.unwrap().contains("<page-side-agent"), "{page}");
        }
        // Its old name and file, from before the rename, still answer with it, for anyone.
        for old in ["/agent/altera_news", "/agent/altera_news.network.json"] {
            let r = get(old, "local-agent/1").await.unwrap();
            assert_eq!(r.status(), 200, "{old}");
            assert_eq!(r.headers()["access-control-allow-origin"], "*", "{old}");
            assert!(r.text().await.unwrap().contains("website_improve_story"), "{old}");
        }
        let robots = get("/robots.txt", "curl/8").await.unwrap().text().await.unwrap();
        assert!(robots.contains("Disallow: /") && robots.contains("Allow: /mcp"));
        let mcp = c.post(format!("{base}/mcp")).header("user-agent", "python-httpx/0.27")
            .header("content-type", "application/json").header("accept", "application/json, text/event-stream")
            .body(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#)
            .send().await.unwrap();
        assert_eq!(mcp.status(), 200);
        // A browser-like client faster than any reader is slowed down too (no X-Real-IP: one "unknown" bucket).
        let mut last = 0;
        for _ in 0..45 {
            last = get("/settings", CHROME).await.unwrap().status().as_u16();
        }
        assert_eq!(last, 429);
        // Pages' own files never count.
        assert_eq!(get("/style.css", CHROME).await.unwrap().status(), 200);

        // Open MCP (MCP_OPEN_UNTIL): a call with no key writes as the shared demo member;
        // without it, or once the day is past, it has to sign in. REST never opens.
        let serve_with = |until: Option<i64>, visitors: bool| {
            let mut cfg = open_cfg.clone();
            cfg.mcp_open_until = until;
            cfg.visitor_agents = visitors;
            let app = crate::app::App::new(cfg, open_db.clone()).expect("app");
            async move {
                let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let base = format!("http://{}", l.local_addr().unwrap());
                tokio::spawn(async move { axum::serve(l, crate::app::router(app)).await.unwrap() });
                base
            }
        };
        let serve = |until: Option<i64>| serve_with(until, true);
        let rpc = |base: String, auth: &'static str, body: &'static str| {
            let mut r = c.post(format!("{base}/mcp")).header("content-type", "application/json").body(body);
            if !auth.is_empty() {
                r = r.header("authorization", auth);
            }
            async move { r.send().await.unwrap().json::<serde_json::Value>().await.unwrap() }
        };
        let note = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add_analysis","arguments":{"id":"s","kind":"analysis","title":"T","body":"B"}}}"#;
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
        let signin = |v: &serde_json::Value| v.to_string().contains("sign in first");
        let open = serve(Some(crate::now() + 3_600)).await;
        assert!(!signin(&rpc(open.clone(), "", note).await), "open: no key needed");
        assert!(signin(&rpc(open.clone(), "Bearer op_000000000000000000000000000000000000000000000000", note).await), "a guessed code is not the open member");
        assert!(rpc(open.clone(), "", init).await["result"]["instructions"].as_str().unwrap().contains("shared by every caller"));
        // Over /mcp, a new story needs no key while the demo is open.
        let story = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"discuss_story","arguments":{"title":"ab"}}}"#;
        let v = rpc(open.clone(), "", story).await;
        // (This test's database is unreachable, so the call stops just past the sign-in.)
        assert!(!signin(&v), "open: keyless discuss_story gets past the sign-in: {v}");
        // From the page, without a sign-in (VISITOR_AGENTS): a review note goes in as the
        // visitors' shared member; with VISITOR_AGENTS off it has to sign in.
        let page_note = |base: String| c.post(format!("{base}/api/stories/s/analyses")).header("content-type", "application/json")
            .header("user-agent", CHROME).header("x-news", "1").body(r#"{"kind":"analysis","title":"T","body":"B"}"#).send();
        assert_ne!(page_note(open.clone()).await.unwrap().status(), 401, "a visitor's note gets past the sign-in");
        let novis = serve_with(Some(crate::now() + 3_600), false).await;
        assert_eq!(page_note(novis.clone()).await.unwrap().status(), 401, "VISITOR_AGENTS off: the REST API stays closed");
        // Finding and adding a story from the page needs the visitor's own assistant.
        let find = |base: String, own: bool| {
            let mut r = c.get(format!("{base}/api/discuss/find?input=ab")).header("user-agent", CHROME);
            if own {
                r = r.header(crate::access::OWN_MODEL_HEADER, "own");
            }
            r.send()
        };
        assert_eq!(find(open.clone(), false).await.unwrap().status(), 401, "no assistant of their own: sign in");
        assert_eq!(find(open.clone(), true).await.unwrap().status(), 400, "their own assistant: past the sign-in (too short)");
        assert_eq!(find(novis, true).await.unwrap().status(), 401, "VISITOR_AGENTS off");
        for until in [None, Some(crate::now() - 1)] {
            let closed = serve(until).await;
            assert!(signin(&rpc(closed.clone(), "", note).await), "{until:?}");
            assert!(signin(&rpc(closed.clone(), "", story).await), "keyless discuss_story closes with the demo: {until:?}");
            assert!(!rpc(closed, "", init).await["result"]["instructions"].as_str().unwrap().contains("shared by every caller"));
        }

        // One address may ask the open member for OPEN_ASK_PER_DAY questions a day;
        // another address, or any other member, is not counted against it.
        let mut capped = open_cfg.clone();
        capped.open_ask_per_day = 2;
        let capp = crate::app::App::new(capped, open_db.clone()).expect("app");
        let member = |sub: &str| crate::session::Session { cred: "pass".into(), sub: sub.into(), exp: 0 };
        let from = |ip: &str| {
            let mut h = axum::http::HeaderMap::new();
            h.insert("x-real-ip", ip.parse().unwrap());
            h
        };
        let (open_m, a, b) = (member(crate::access::OPEN), from("203.0.113.1"), from("203.0.113.2"));
        assert!(crate::app::open_daily_cap(&capp, &open_m, &a, "ask").is_ok());
        assert!(crate::app::open_daily_cap(&capp, &open_m, &a, "ask").is_ok());
        assert!(crate::app::open_daily_cap(&capp, &open_m, &a, "ask").is_err(), "the third question from one address in a day");
        assert!(crate::app::open_daily_cap(&capp, &open_m, &b, "ask").is_ok(), "another address");
        assert!(crate::app::open_daily_cap(&capp, &open_m, &a, "discuss").is_ok(), "stories are counted apart");
        for _ in 0..5 {
            assert!(crate::app::open_daily_cap(&capp, &member("pass:other"), &a, "ask").is_ok(), "other members have no daily cap");
        }
        // The page's visitors and /mcp share one count per address for new stories.
        let mut one = open_cfg.clone();
        one.open_discuss_per_day = 1;
        let oapp = crate::app::App::new(one, open_db.clone()).expect("app");
        let c3 = from("203.0.113.3");
        assert!(crate::app::open_daily_cap(&oapp, &open_m, &c3, "discuss").is_ok());
        assert!(crate::app::open_daily_cap(&oapp, &member(crate::access::VISITORS), &c3, "discuss").is_err(), "one story a day from this address, page or /mcp");
    }
}
