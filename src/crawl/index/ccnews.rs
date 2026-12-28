//! Common Crawl CC-NEWS WARC reader for outlets without RSS/Atom feeds.

use super::{NewsItem, country_of_host, outlets, parse_date};
use crate::util::civil_from_days;
use futures_util::StreamExt;
use serde_json::{Value, json};
use crate::http::App;
use std::collections::HashMap;
use std::time::Duration;

const CC_LOCK: i64 = 724_118_104;

// ── CC-NEWS ─────────────────────────────────────────────────────────────────

const CC_BASE: &str = "https://data.commoncrawl.org/";

/// A blocking reader over chunks a download task sends, for the gzip decoder.
struct ChanReader {
    rx: std::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    buf: Vec<u8>,
    pos: usize,
}

impl std::io::Read for ChanReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(Ok(b)) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Ok(Err(e)) => return Err(std::io::Error::other(e)),
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// One WARC response record: target URL, date, HTTP payload.
pub struct WarcRecord {
    pub url: String,
    pub date: String,
    pub payload: Vec<u8>,
}

/// Read the next `response` record from a WARC stream; None at the end.
pub fn next_record<R: std::io::BufRead>(r: &mut R) -> std::io::Result<Option<WarcRecord>> {
    loop {
        let mut line = String::new();
        // Skip blank lines between records.
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            if !line.trim().is_empty() {
                break;
            }
        }
        if !line.starts_with("WARC/") {
            continue;
        }
        let (mut len, mut kind, mut url, mut date) = (0usize, String::new(), String::new(), String::new());
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                let v = v.trim();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.parse().unwrap_or(0),
                    "warc-type" => kind = v.to_string(),
                    "warc-target-uri" => url = v.trim_matches(['<', '>']).to_string(),
                    "warc-date" => date = v.to_string(),
                    _ => {}
                }
            }
        }
        let mut payload = vec![0u8; len.min(8_000_000)];
        r.read_exact(&mut payload)?;
        if len > payload.len() {
            std::io::copy(&mut std::io::Read::take(&mut *r, (len - payload.len()) as u64), &mut std::io::sink())?;
        }
        if kind == "response" {
            return Ok(Some(WarcRecord { url, date, payload }));
        }
    }
}

/// A news item from one crawled page: its title and description, nothing more.
pub fn item_from_record(rec: &WarcRecord, outlets_by_host: &HashMap<String, (String, String, String)>, now: i64) -> Option<NewsItem> {
    // The HTTP head is ASCII; the page after it is decoded in its own charset.
    let raw = &rec.payload[..];
    let cut = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, i + 4)).or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| (i, i + 2)))?;
    let head = String::from_utf8_lossy(&raw[..cut.0]).into_owned();
    let ct = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-type")).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
    let status_ok = head.lines().next().is_some_and(|l| l.contains(" 200"));
    let html = head.to_ascii_lowercase().contains("content-type: text/html");
    if !status_ok || !html {
        return None;
    }
    let body_s = crate::crawl::polite::decode(&raw[cut.1..], &ct);
    let body = body_s.as_str();
    let u = reqwest::Url::parse(&rec.url).ok()?;
    if u.path().len() < 12 {
        return None; // home and section pages
    }
    let page = crate::crawl::search::parse_page(&rec.url, body, 0);
    let title = page.title.trim().to_string();
    if title.chars().count() < 15 {
        return None;
    }
    let host = crate::crawl::search::domain(&rec.url);
    let (source, country, lang) = outlets_by_host.get(&host).cloned().unwrap_or_else(|| {
        let l = page.lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        (if page.site.is_empty() { host.clone() } else { page.site.clone() }, country_of_host(&host), l)
    });
    Some(NewsItem {
        url: rec.url.clone(),
        source,
        country,
        lang,
        title: crate::util::clip(&title, 220),
        summary: crate::util::clip(page.description.trim(), 400),
        published: parse_date(&rec.date).unwrap_or(now).min(now),
        seen: now,
        via: "ccnews".into(),
    })
}

/// CC-NEWS once a day, `CCNEWS_FILES_PER_DAY` files (about 1 GB each), started by `serve`.
pub async fn ccnews_loop(app: App) {
    tokio::time::sleep(Duration::from_secs(600)).await;
    loop {
        match ccnews_pass(&app, app.cfg.ccnews_files).await {
            Ok(v) => tracing::info!("ccnews: {v}"),
            Err(e) if e.contains("another CC-NEWS") => {}
            Err(e) => tracing::error!("ccnews: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(86_400)).await;
    }
}

/// Import the newest CC-NEWS files not imported yet; at most `files` of them.
pub async fn ccnews_pass(app: &App, files: usize) -> Result<Value, String> {
    let Some(lock) = app.db.try_lock(CC_LOCK).await? else {
        return Err("another CC-NEWS import is running".into());
    };
    let r = ccnews_locked(app, files).await;
    crate::storage::Db::unlock(lock, CC_LOCK).await;
    r
}

async fn ccnews_paths(app: &App, now: i64) -> Result<Vec<String>, String> {
    let days = now.div_euclid(86_400);
    let mut out = vec![];
    // This month's list, and last month's in the first days of a month.
    for back in [0i64, 3] {
        let (y, m, _) = civil_from_days(days - back);
        let url = format!("{CC_BASE}crawl-data/CC-NEWS/{y}/{m:02}/warc.paths.gz");
        let Ok((_, gz)) = app.search.get_bytes(&url, 2_000_000).await else { continue };
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut flate2::read::MultiGzDecoder::new(&gz[..]), &mut s);
        for l in s.lines().filter(|l| l.ends_with(".warc.gz")) {
            if !out.iter().any(|x: &String| x == l) {
                out.push(l.to_string());
            }
        }
    }
    out.sort();
    Ok(out)
}

async fn ccnews_locked(app: &App, files: usize) -> Result<Value, String> {
    let now = crate::now();
    let done: Vec<String> = app
        .db
        .kv_get("ccnews_done")
        .await?
        .and_then(|(v, _)| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let paths = ccnews_paths(app, now).await?;
    if paths.is_empty() {
        return Err("could not read the CC-NEWS file list".into());
    }
    let todo: Vec<String> = paths.iter().rev().filter(|p| !done.contains(p)).take(files).cloned().collect();
    let by_host: HashMap<String, (String, String, String)> = outlets()
        .into_iter()
        .map(|o| (crate::crawl::search::domain(&o.home), (o.name, o.country, o.lang)))
        .collect();
    let keep = app.cfg.index_keep_days.max(1) * 86_400;
    let mut report = vec![];
    let mut done = done;
    for path in todo {
        let r = import_warc(app, &format!("{CC_BASE}{path}"), &by_host, now, keep).await;
        match &r {
            Ok(n) => report.push(json!({"file": path, "new": n})),
            Err(e) => report.push(json!({"file": path, "error": e})),
        }
        if r.is_ok() {
            done.push(path);
            let keep_from = done.len().saturating_sub(500);
            done.drain(..keep_from);
            app.db.kv_set("ccnews_done", &json!(done), now).await?;
        }
    }
    Ok(json!({"files": report}))
}

async fn import_warc(app: &App, url: &str, by_host: &HashMap<String, (String, String, String)>, now: i64, keep: i64) -> Result<u64, String> {
    let resp = app.search.get_stream(url, Duration::from_secs(3_600)).await?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Vec<u8>, String>>(64);
    let (itx, mut irx) = tokio::sync::mpsc::channel::<Vec<NewsItem>>(4);
    let by_host = by_host.clone();
    let parser = tokio::task::spawn_blocking(move || {
        let reader = ChanReader { rx, buf: vec![], pos: 0 };
        let mut r = std::io::BufReader::with_capacity(1 << 16, flate2::read::MultiGzDecoder::new(reader));
        let mut batch = vec![];
        loop {
            match next_record(&mut r) {
                Ok(Some(rec)) => {
                    if let Some(it) = item_from_record(&rec, &by_host, now).filter(|i| i.published >= now - keep) {
                        batch.push(it);
                    }
                    if batch.len() >= 500 && itx.blocking_send(std::mem::take(&mut batch)).is_err() {
                        return Err("stopped".to_string());
                    }
                }
                Ok(None) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        if !batch.is_empty() {
            let _ = itx.blocking_send(batch);
        }
        Ok(())
    });
    let download = async move {
        let mut s = resp.bytes_stream();
        while let Some(c) = s.next().await {
            let c = c.map_err(|e| crate::crawl::search::error_chain(&e));
            let stop = c.is_err();
            let tx2 = tx.clone();
            if tokio::task::spawn_blocking(move || tx2.send(c.map(|b| b.to_vec()))).await.map(|r| r.is_err()).unwrap_or(true) || stop {
                break;
            }
        }
    };
    let store = async {
        let mut n = 0u64;
        while let Some(batch) = irx.recv().await {
            n += app.db.insert_items(&batch).await?;
        }
        Ok::<u64, String>(n)
    };
    let (_, stored) = tokio::join!(download, store);
    parser.await.map_err(|e| e.to_string())??;
    stored
}

