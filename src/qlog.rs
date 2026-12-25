//! Every request this server sends to another service, in the log, so a query
//! can be followed when something goes wrong. LOG_QUERIES:
//!
//! * `on` (the default): one line per request: the service, the method, the
//!   address with its query, the answer's status, the time it took, and what it
//!   was for (the `polite::why` label, such as `discuss: "…"`).
//! * `full`: also the request body and the start of the answer, such as a
//!   model's prompt and reply. Long, and it holds what readers typed.
//! * `off`: nothing.
//!
//! Keys never reach the log: headers are not logged, and query parameters and
//! JSON fields named like a key, a token or a credential are masked. Page and
//! feed fetches have their own log (polite.rs, "fetch …").

use serde_json::Value;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Off = 0,
    On = 1,
    Full = 2,
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::On as u8);
/// How much of a body `full` shows.
const BODY_CHARS: usize = 4_000;

pub fn parse_level(s: &str) -> Level {
    match s.trim().to_ascii_lowercase().as_str() {
        "off" | "0" | "false" | "no" => Level::Off,
        "full" | "2" | "debug" | "verbose" => Level::Full,
        _ => Level::On,
    }
}

pub fn set_level(l: Level) {
    LEVEL.store(l as u8, Ordering::Relaxed);
}

pub fn level() -> Level {
    match LEVEL.load(Ordering::Relaxed) {
        0 => Level::Off,
        2 => Level::Full,
        _ => Level::On,
    }
}

/// A parameter or field that holds a secret, whatever its spelling.
pub fn secret(name: &str) -> bool {
    let n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    matches!(
        n.as_str(),
        "key" | "apikey" | "accesskey" | "xaccesskey" | "token" | "accesstoken" | "apitoken" | "secret" | "password"
            | "auth" | "authorization" | "cred" | "credential" | "credentials" | "accountkey" | "sessionkey" | "servicetoken"
            | "sig" | "signature"
    )
}

pub fn redact_url(u: &reqwest::Url) -> String {
    let mut u = u.clone();
    let _ = u.set_username("");
    let _ = u.set_password(None);
    if u.query().is_some() {
        let pairs: Vec<(String, String)> = u
            .query_pairs()
            .map(|(k, v)| (k.to_string(), if secret(&k) { "***".to_string() } else { v.to_string() }))
            .collect();
        u.query_pairs_mut().clear().extend_pairs(pairs);
    }
    u.to_string()
}

pub fn redact_json(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if secret(k) && !x.is_object() && !x.is_array() {
                    *x = Value::String("***".into());
                } else {
                    redact_json(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact_json),
        _ => {}
    }
}

/// A body for the log: JSON with secrets masked, else text, cut to `BODY_CHARS`.
pub fn body_text(b: &[u8]) -> String {
    let s = match serde_json::from_slice::<Value>(b) {
        Ok(mut v) => {
            redact_json(&mut v);
            v.to_string()
        }
        Err(_) => String::from_utf8_lossy(b).into_owned(),
    };
    let s = s.replace(['\n', '\r'], " ");
    let n = s.chars().count();
    if n > BODY_CHARS {
        format!("{}… ({n} characters)", s.chars().take(BODY_CHARS).collect::<String>())
    } else {
        s
    }
}

/// Send a request and log it. `detail` says what the address does not, such
/// as the model and who pays; it may be empty. With `full`, the answer is read
/// for the log and handed back whole, so use this for API answers, not for
/// streams or large downloads.
pub async fn send(service: &str, detail: &str, rb: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    go(service, detail, rb, true).await
}

/// `send` for an answer that streams (a model's reply passed through to the
/// browser) or is large: its body is never read for the log.
pub async fn send_streamed(service: &str, detail: &str, rb: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    go(service, detail, rb, false).await
}

/// Services of ours that join the trace (they receive `traceparent`). Outside
/// services do not get it.
const TRACED: &[&str] = &["llm", "billing"];

async fn go(service: &str, detail: &str, rb: reqwest::RequestBuilder, peek: bool) -> reqwest::Result<reqwest::Response> {
    let (client, req) = rb.build_split();
    let mut req = req?;
    let lvl = level();
    let method = req.method().to_string();
    let url = redact_url(req.url());
    let span = tracing::info_span!("query", service, method = %method, url = %url, detail, status = tracing::field::Empty, ms = tracing::field::Empty);
    if TRACED.contains(&service) {
        let _e = span.enter();
        for (k, v) in crate::telemetry::trace_headers() {
            if let (Ok(k), Ok(v)) = (reqwest::header::HeaderName::from_bytes(k.as_bytes()), reqwest::header::HeaderValue::from_str(&v)) {
                req.headers_mut().insert(k, v);
            }
        }
    }
    let shown = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
    let why = crate::crawl::polite::current_why();
    if lvl == Level::Full
        && let Some(b) = req.body().and_then(|b| b.as_bytes())
    {
        let body = body_text(b);
        span.in_scope(|| tracing::info!(target: "query", service, method = %method, url = %url, detail, why = %why, body = %body, "{service}: {method} {url}{shown} sends {body}"));
    }
    let started = Instant::now();
    let r = tracing::Instrument::instrument(client.execute(req), span.clone()).await;
    let ms = started.elapsed().as_millis() as u64;
    span.record("ms", ms);
    let _e = span.enter();
    match r {
        Err(e) => {
            let err = crate::crawl::search::error_chain(&e);
            if lvl > Level::Off {
                tracing::error!(target: "query", service, method = %method, url = %url, detail, why = %why, ms, error = %err,
                    "{service}: {method} {url}{shown} → failed after {ms} ms: {err} [for {why}]");
            }
            Err(e)
        }
        Ok(resp) => {
            let status = resp.status().as_u16();
            span.record("status", status);
            if lvl == Level::Off {
                return Ok(resp);
            }
            let (resp, answer) = if lvl == Level::Full && peek {
                let st = resp.status();
                let version = resp.version();
                let headers = resp.headers().clone();
                let bytes = resp.bytes().await?;
                let text = body_text(&bytes);
                let mut b = axum::http::Response::builder().status(st).version(version);
                if let Some(h) = b.headers_mut() {
                    *h = headers;
                }
                (reqwest::Response::from(b.body(bytes).expect("response parts")), Some(text))
            } else {
                (resp, None)
            };
            let tail = answer.as_deref().map(|a| format!(": {a}")).unwrap_or_default();
            // Any 4xx or 5xx answer is an ERROR, whoever sent it.
            if status >= 400 {
                tracing::error!(target: "query", service, method = %method, url = %url, detail, why = %why, status, ms, answer = answer.as_deref(),
                    "{service}: {method} {url}{shown} → {status} in {ms} ms [for {why}]{tail}");
            } else {
                tracing::info!(target: "query", service, method = %method, url = %url, detail, why = %why, status, ms, answer = answer.as_deref(),
                    "{service}: {method} {url}{shown} → {status} in {ms} ms [for {why}]{tail}");
            }
            Ok(resp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_masked() {
        let u = reqwest::Url::parse("https://user:pw@newsdata.io/api/2/news?apikey=pub_123&country=cn,ru&q=climate").unwrap();
        let s = redact_url(&u);
        assert!(!s.contains("pub_123") && !s.contains("pw@"), "{s}");
        assert!(s.contains("apikey=***") && s.contains("country=cn%2Cru") && s.contains("q=climate"), "{s}");
        let body = br#"{"apiKey":"er-secret","keyword":"ledger","credential":"bk_9","nested":{"token":"t"},"messages":[{"content":"hi"}]}"#;
        let t = body_text(body);
        assert!(!t.contains("er-secret") && !t.contains("bk_9") && !t.contains("\"t\""), "{t}");
        assert!(t.contains("ledger") && t.contains("hi"), "{t}");
        assert!(body_text(&vec![b'a'; 5000]).ends_with("(5000 characters)"));
    }

    #[test]
    fn levels() {
        assert_eq!(parse_level("FULL"), Level::Full);
        assert_eq!(parse_level("off"), Level::Off);
        assert_eq!(parse_level(""), Level::On);
    }
}
