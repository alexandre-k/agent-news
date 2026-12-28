//! Look up a highlighted word or phrase: a dictionary entry (Wiktionary) and the
//! background on it (Wikipedia, in the reader's language where it exists).
//!
//! Free for everyone and no model is called: both sources are public, read
//! server-side (the page's CSP allows no third-party requests) and cached for a
//! week. Pictures come through `/api/lookup/img`, which serves only Wikimedia's
//! image host.

use crate::http::{App, busy_wait};
use crate::util;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const TTL: i64 = 7 * 86_400;
const MAX_CACHED: usize = 5_000;
pub const IMG_HOST: &str = "upload.wikimedia.org";

#[derive(Clone, Default)]
pub struct Cache(Arc<Mutex<HashMap<String, (i64, Value)>>>);

impl Cache {
    fn get(&self, k: &str, now: i64) -> Option<Value> {
        self.0.lock().unwrap().get(k).filter(|(t, _)| now - *t < TTL).map(|(_, v)| v.clone())
    }
    fn put(&self, k: String, v: Value, now: i64) {
        let mut m = self.0.lock().unwrap();
        if m.len() >= MAX_CACHED {
            m.retain(|_, (t, _)| now - *t < TTL);
            if m.len() >= MAX_CACHED {
                m.clear();
            }
        }
        m.insert(k, (now, v));
    }
}

/// Whether a lookup found anything worth keeping.
pub fn found(v: &Value) -> bool {
    v["definitions"].as_array().is_some_and(|a| !a.is_empty()) || !v["background"].is_null()
}

/// The term as looked up: trimmed of punctuation and spaces, at most 6 words and
/// 80 characters; None when nothing is left or it is too long to be a term.
pub fn term(raw: &str) -> Option<String> {
    let t: String = raw
        .trim()
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let words = t.split(' ').count();
    (!t.is_empty() && t.chars().count() <= 80 && words <= 6).then_some(t)
}

/// Text of a Wiktionary definition, which comes as HTML.
pub fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut depth = 0usize;
    for c in html.chars() {
        match c {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Up to 3 parts of speech with 3 senses each, from Wiktionary's definition API,
/// preferring the entry for a word of `lang`, then English, then any.
pub fn definitions(v: &Value, lang: &str) -> Value {
    let Some(m) = v.as_object() else { return json!([]) };
    let pick = m.get(lang).or_else(|| m.get("en")).or_else(|| m.values().next());
    let out: Vec<Value> = pick
        .and_then(|x| x.as_array())
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let senses: Vec<String> = e["definitions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| util::clip(&strip_tags(d["definition"].as_str().unwrap_or("")), 300))
                .filter(|d| !d.is_empty())
                .take(3)
                .collect();
            (!senses.is_empty()).then(|| {
                json!({
                    "part": e["partOfSpeech"].as_str().unwrap_or(""),
                    "language": e["language"].as_str().unwrap_or(""),
                    "senses": senses,
                })
            })
        })
        .take(3)
        .collect();
    json!(out)
}

fn wiki_url(host: &str, path: &[&str], title: &str) -> String {
    let mut u = reqwest::Url::parse(&format!("https://{host}/")).expect("url");
    {
        let mut p = u.path_segments_mut().expect("base");
        for s in path {
            p.push(s);
        }
        p.push(&title.replace(' ', "_"));
    }
    u.to_string()
}

/// A local address for a Wikimedia picture, or "".
pub fn img_link(src: &str) -> String {
    match reqwest::Url::parse(src) {
        Ok(u) if u.scheme() == "https" && u.host_str() == Some(IMG_HOST) => {
            let q = reqwest::Url::parse_with_params("http://x/", &[("u", src)]).map(|x| x.query().unwrap_or("").to_string()).unwrap_or_default();
            format!("/api/lookup/img?{q}")
        }
        _ => String::new(),
    }
}

async fn get_json(app: &App, url: &str) -> Option<Value> {
    let (_, body) = app.search.get_capped(url, 400_000).await.ok()?;
    serde_json::from_str(&body).ok()
}

async fn summary(app: &App, lang: &str, title: &str) -> Option<Value> {
    let v = get_json(app, &format!("{}?redirect=true", wiki_url(&format!("{lang}.wikipedia.org"), &["api", "rest_v1", "page", "summary"], title))).await?;
    let extract = v["extract"].as_str().unwrap_or("").trim();
    if extract.is_empty() || v["type"] == "disambiguation" {
        return None;
    }
    Some(json!({
        "title": v["title"].as_str().unwrap_or(title),
        "description": v["description"].as_str().unwrap_or(""),
        "extract": util::clip(extract, 900),
        "image": v["thumbnail"]["source"].as_str().map(img_link).unwrap_or_default(),
        "url": v["content_urls"]["desktop"]["page"].as_str().unwrap_or(""),
        "lang": lang,
    }))
}

/// The best-matching article title for a search, from Wikipedia's title search.
async fn search_title(app: &App, lang: &str, q: &str) -> Option<String> {
    let url = reqwest::Url::parse_with_params(
        &format!("https://{lang}.wikipedia.org/w/rest.php/v1/search/title"),
        &[("q", q), ("limit", "1")],
    )
    .ok()?;
    let v = get_json(app, url.as_str()).await?;
    v["pages"][0]["key"].as_str().map(String::from)
}

async fn background(app: &App, lang: &str, t: &str) -> Option<Value> {
    if let Some(v) = summary(app, lang, t).await {
        return Some(v);
    }
    let found = search_title(app, lang, t).await?;
    summary(app, lang, &found).await
}

/// The lookup card: {term, definitions, background, sources}. Empty lists when
/// neither source knows the term.
pub async fn lookup(app: &App, raw: &str, lang: &str) -> Option<Value> {
    let t = term(raw)?;
    let now = crate::now();
    let key = format!("{lang}|{}", t.to_lowercase());
    if let Some(v) = app.lookups.get(&key, now) {
        return Some(v);
    }
    let words = t.split(' ').count();
    let dict = async {
        if words > 3 {
            return json!([]);
        }
        for cand in [t.clone(), t.to_lowercase()] {
            let url = wiki_url("en.wiktionary.org", &["api", "rest_v1", "page", "definition"], &cand);
            if let Some(v) = get_json(app, &url).await {
                let d = definitions(&v, lang);
                if d.as_array().is_some_and(|a| !a.is_empty()) {
                    return d;
                }
            }
            if cand == t.to_lowercase() {
                break;
            }
        }
        json!([])
    };
    let bg = async {
        match background(app, lang, &t).await {
            Some(v) => Some(v),
            None if lang != "en" => background(app, "en", &t).await,
            None => None,
        }
    };
    let (dict, bg) = tokio::join!(dict, bg);
    let dict_url = if dict.as_array().is_some_and(|a| !a.is_empty()) {
        wiki_url("en.wiktionary.org", &["wiki"], &t)
    } else {
        String::new()
    };
    let out = json!({
        "term": t,
        "definitions": dict,
        "dictionaryUrl": dict_url,
        "background": bg,
        "credit": "Wiktionary and Wikipedia, CC BY-SA",
    });
    // An empty answer may only mean Wikipedia was unreachable: don't keep it.
    if found(&out) {
        app.lookups.put(key, out.clone(), now);
    }
    Some(out)
}


// ── HTTP handlers ──────────────────────────────────────────────────────────────

use super::{R, St, client_ip, err};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::Json;

pub(super) async fn lookup_handler(State(app): St, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> R<Response> {
    let lang = super::lang_of(q.get("lang"));
    let raw = q.get("q").map(String::as_str).unwrap_or("");
    if term(raw).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "term", "select a word or a short phrase, up to six words"));
    }
    let key = format!("lookup:{}", client_ip(&app, &h));
    if !app.allow(&key, 40, 60) {
        return Err(busy_wait(app.wait_for(&key, 60), "too many lookups, wait a minute"));
    }
    let v = crate::crawl::polite::why(format!("dictionary: {}", util::clip(raw, 40)), lookup(&app, raw, &lang)).await.unwrap_or(Value::Null);
    let cache = if found(&v) { "public, max-age=86400" } else { "no-store" };
    let mut r = Json(v).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(r)
}

/// A Wikimedia picture for a lookup card, so the page itself never calls a third party.
pub(super) async fn lookup_img(State(app): St, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> R<Response> {
    let u = q.get("u").map(String::as_str).unwrap_or("");
    let ok = reqwest::Url::parse(u).is_ok_and(|x| x.scheme() == "https" && x.host_str() == Some(IMG_HOST));
    if !ok {
        return Err(err(StatusCode::BAD_REQUEST, "img", "only Wikimedia pictures"));
    }
    let key = format!("lookupimg:{}", client_ip(&app, &h));
    if !app.allow(&key, 60, 60) {
        return Err(busy_wait(app.wait_for(&key, 60), "too many pictures, wait a minute"));
    }
    let (ct, body) = app.search.get_bytes(u, 600_000).await.map_err(|_| err(StatusCode::BAD_GATEWAY, "img", "picture unavailable"))?;
    let ct = match ct.split(';').next().unwrap_or("").trim() {
        c @ ("image/jpeg" | "image/png" | "image/gif" | "image/webp") => c.to_string(),
        _ => return Err(err(StatusCode::BAD_GATEWAY, "img", "not a picture")),
    };
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_str(&ct).expect("ct")),
            (header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=604800")),
        ],
        body,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_are_trimmed_and_bounded() {
        assert_eq!(term("  “Ledger,” ").as_deref(), Some("Ledger"));
        assert_eq!(term("cold   wallet").as_deref(), Some("cold wallet"));
        assert_eq!(term("..."), None);
        assert_eq!(term("one two three four five six seven"), None);
        assert_eq!(term("中央銀行").as_deref(), Some("中央銀行"));
    }

    #[test]
    fn wiktionary_definitions_are_plain_text() {
        let v = json!({
            "fr": [{"partOfSpeech": "Noun", "language": "French", "definitions": [{"definition": "<a href=\"/x\">ledger</a> (French)"}]}],
            "en": [
                {"partOfSpeech": "Noun", "language": "English", "definitions": [
                    {"definition": "A book for &amp; <b>accounts</b>."}, {"definition": ""}, {"definition": "b"}, {"definition": "c"}, {"definition": "d"}]},
                {"partOfSpeech": "Verb", "language": "English", "definitions": []}
            ]
        });
        let d = definitions(&v, "ja");
        assert_eq!(d.as_array().unwrap().len(), 1);
        assert_eq!(d[0]["senses"], json!(["A book for & accounts.", "b", "c"]));
        assert_eq!(definitions(&v, "fr")[0]["senses"][0], "ledger (French)");
    }

    #[test]
    fn only_wikimedia_pictures_are_proxied() {
        let l = img_link("https://upload.wikimedia.org/wikipedia/commons/thumb/a/b.jpg/320px-b.jpg");
        assert!(l.starts_with("/api/lookup/img?u=https%3A%2F%2Fupload.wikimedia.org"));
        assert_eq!(img_link("https://evil.example/x.jpg"), "");
        assert_eq!(img_link("http://upload.wikimedia.org/x.jpg"), "");
        assert_eq!(wiki_url("de.wikipedia.org", &["api", "rest_v1", "page", "summary"], "Zentral bank/x"), "https://de.wikipedia.org/api/rest_v1/page/summary/Zentral_bank%2Fx");
    }
}
