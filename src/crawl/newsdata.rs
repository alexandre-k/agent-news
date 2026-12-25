//! newsdata.io: articles by country, language and category, read into the
//! site's own index (news_items, via "newsdata"), where the `local` search
//! source and the edition find them.
//!
//! It does not poll. A pass runs once for each set of settings an admin saves
//! (and once for the server's defaults), then again only when an admin presses
//! "Fetch now" or sets a repeat interval. Each pass reads at most `pages` pages
//! of 10 articles, one credit each. The key comes from NEWSDATA_API_KEY and goes
//! in a header, never in a URL or a log. Settings live in kv "newsdata_settings",
//! the last pass in kv "newsdata_run", a "Fetch now" request in kv "newsdata_now".

use crate::http::App;
use crate::crawl::index::{self, NewsItem};
use crate::util::clip;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

const LOCK: i64 = 724_118_105;
const API: &str = "https://newsdata.io/api/2/news";
/// What the API takes in one query on the free plan.
const MAX_EACH: usize = 5;
pub const CATEGORIES: &[&str] = &[
    "business", "crime", "domestic", "education", "entertainment", "environment", "food", "health",
    "lifestyle", "other", "politics", "science", "sports", "technology", "top", "tourism", "world",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub on: bool,
    /// ISO 3166 codes: cn, ru, ir, us, cl.
    pub countries: Vec<String>,
    /// ISO 639-1 codes: zh, es, ru, en, ar.
    pub languages: Vec<String>,
    pub categories: Vec<String>,
    /// Words that must be in the title (q_in_title), as newsdata.io reads them:
    /// AND, OR, NOT and "quotes" work. Empty for any title.
    pub title_words: String,
    /// YYYY-MM-DD, or empty for the newest the plan allows.
    pub from_date: String,
    pub to_date: String,
    /// Pages of 10 articles per pass; one credit each.
    pub pages: u32,
    /// Hours between passes; 0 reads once and waits for "Fetch now".
    pub every_hours: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Settings {
            on: true,
            countries: v(&["cn", "ru", "ir", "us", "cl"]),
            languages: v(&["zh", "es", "ru", "en", "ar"]),
            categories: v(&["technology", "top", "world", "science", "politics"]),
            title_words: String::new(),
            from_date: String::new(),
            to_date: String::new(),
            pages: 5,
            every_hours: 0,
        }
    }
}

fn codes(list: &[String], len: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for c in list.iter().map(|c| c.trim().to_ascii_lowercase()) {
        if c.len() == len && c.bytes().all(|b| b.is_ascii_lowercase()) && !out.contains(&c) {
            out.push(c);
        }
    }
    out.truncate(MAX_EACH);
    out
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

impl Settings {
    pub fn clean(mut self) -> Result<Settings, String> {
        self.countries = codes(&self.countries, 2);
        self.languages = codes(&self.languages, 2);
        let mut cats: Vec<String> = vec![];
        for c in self.categories.iter().map(|c| c.trim().to_ascii_lowercase()) {
            if CATEGORIES.contains(&c.as_str()) && !cats.contains(&c) {
                cats.push(c);
            }
        }
        cats.truncate(MAX_EACH);
        self.categories = cats;
        self.title_words = self.title_words.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.title_words.chars().count() > 512 {
            return Err("the title words are longer than newsdata.io takes (512 characters)".into());
        }
        for d in [&mut self.from_date, &mut self.to_date] {
            *d = d.trim().to_string();
            if !d.is_empty() && !is_date(d) {
                return Err(format!("{d}: write dates as YYYY-MM-DD"));
            }
        }
        if !self.from_date.is_empty() && !self.to_date.is_empty() && self.from_date > self.to_date {
            return Err("the start date is after the end date".into());
        }
        self.pages = self.pages.clamp(1, 50);
        self.every_hours = self.every_hours.min(24 * 7);
        Ok(self)
    }

    /// The query, without the key.
    pub fn params(&self) -> Vec<(&'static str, String)> {
        let mut p = vec![];
        for (k, v) in [("country", &self.countries), ("language", &self.languages), ("category", &self.categories)] {
            if !v.is_empty() {
                p.push((k, v.join(",")));
            }
        }
        if !self.title_words.is_empty() {
            p.push(("q_in_title", self.title_words.clone()));
        }
        if !self.from_date.is_empty() {
            p.push(("from_date", self.from_date.clone()));
        }
        if !self.to_date.is_empty() {
            p.push(("to_date", self.to_date.clone()));
        }
        p
    }

    /// What decides whether a pass already ran for these settings.
    fn sig(&self) -> String {
        crate::util::sig(&json!([self.params(), self.pages]))
    }
}

/// newsdata.io names languages in full ("english"); the index keeps codes.
fn lang_code(name: &str) -> String {
    let n = name.trim().to_ascii_lowercase();
    let code = match n.as_str() {
        "english" => "en", "chinese" => "zh", "russian" => "ru", "spanish" => "es", "arabic" => "ar",
        "french" => "fr", "japanese" => "ja", "portuguese" => "pt", "german" => "de", "hindi" => "hi",
        "korean" => "ko", "italian" => "it", "turkish" => "tr", "hebrew" => "he", "persian" | "farsi" => "fa",
        "bengali" => "bn", "tamil" => "ta", "urdu" => "ur", "indonesian" => "id", "vietnamese" => "vi",
        "ukrainian" => "uk", "polish" => "pl", "dutch" => "nl",
        other if other.len() == 2 => other,
        _ => "",
    };
    code.to_string()
}

/// The plan's placeholders, such as "ONLY AVAILABLE IN PAID PLANS", are not text.
fn text(v: &Value) -> String {
    let s = v.as_str().unwrap_or("").trim();
    if s.to_ascii_uppercase().starts_with("ONLY AVAILABLE") { String::new() } else { s.to_string() }
}

/// One article as an index item. Reads API version 2 names, and version 1's.
pub fn item(a: &Value, now: i64) -> Option<NewsItem> {
    let url = text(if a["url"].is_string() { &a["url"] } else { &a["link"] });
    let title = text(&a["title"]);
    if !url.starts_with("http") || title.is_empty() {
        return None;
    }
    let country_raw = a["country"].as_array().and_then(|l| l.first()).map(text).unwrap_or_else(|| text(&a["country"]));
    let country = if country_raw.is_empty() {
        index::country_of_host(&crate::crawl::search::domain(&url))
    } else {
        index::country(&country_raw).map(|c| c.name.clone()).unwrap_or_else(|| crate::crawl::rivals::canon(&country_raw))
    };
    let source = [&a["source"]["name"], &a["source_name"], &a["source_id"]]
        .into_iter()
        .map(text)
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| crate::crawl::search::domain(&url));
    let summary = [&a["meta_description"], &a["description"], &a["ai"]["summary"]]
        .into_iter()
        .map(text)
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    let when = [&a["published_at"], &a["pubDate"]].into_iter().map(text).find(|s| !s.is_empty()).unwrap_or_default();
    Some(NewsItem {
        url,
        source: clip(&source, 120),
        country,
        lang: lang_code(&text(&a["language"])),
        title: clip(&title, 220),
        summary: clip(&summary, 400),
        published: index::parse_date(&when).unwrap_or(now).min(now),
        seen: now,
        via: "newsdata".into(),
    })
}

/// The settings in force: what an admin saved, else the defaults.
pub async fn settings(app: &App) -> Settings {
    app.db
        .kv_get("newsdata_settings")
        .await
        .ok()
        .flatten()
        .and_then(|(v, _)| serde_json::from_value::<Settings>(v["settings"].clone()).ok())
        .and_then(|s| s.clean().ok())
        .unwrap_or_default()
}

/// The last pass, for the admin page and to decide the next one.
pub async fn last_run(app: &App) -> Option<Value> {
    app.db.kv_get("newsdata_run").await.ok().flatten().map(|(v, _)| v)
}

/// Whether a pass is due: never ran for these settings, an admin asked for one
/// since the last, or the repeat interval has passed.
pub fn due(s: &Settings, last: Option<&Value>, asked: i64, now: i64) -> bool {
    if !s.on {
        return false;
    }
    let Some(last) = last else { return true };
    let at = last["at"].as_i64().unwrap_or(0);
    last["sig"].as_str() != Some(s.sig().as_str())
        || asked > at
        || (s.every_hours > 0 && now >= at + s.every_hours as i64 * 3600)
}

/// Read the pages and store what is new. Returns counts.
async fn pass(app: &App, key: &str, s: &Settings) -> Result<Value, String> {
    let now = crate::now();
    let mut params = s.params();
    let (mut read, mut new, mut pages, mut total) = (0usize, 0u64, 0u32, 0u64);
    let mut stopped = String::new();
    while pages < s.pages {
        if pages > 0 {
            // The free plan allows 30 requests in 15 minutes.
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let r = crate::qlog::send(
            "newsdata",
            &format!("page {}", pages + 1),
            app.search.http.get(API).query(&params).header("X-ACCESS-KEY", key).timeout(Duration::from_secs(30)),
        )
            .await
            .map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if !st.is_success() || v["status"] != "success" {
            let why = v["results"]["message"].as_str().or(v["message"].as_str()).unwrap_or("no reason given");
            let msg = format!("HTTP {}: {}", st.as_u16(), clip(why, 200));
            if pages == 0 {
                return Err(msg);
            }
            stopped = msg;
            break;
        }
        pages += 1;
        total = v["total_results"].as_u64().unwrap_or(total);
        let items: Vec<NewsItem> = v["results"].as_array().into_iter().flatten().filter_map(|a| item(a, now)).collect();
        read += items.len();
        new += app.db.insert_items(&items).await?;
        let next = v["next_page"].as_str().or(v["nextPage"].as_str()).unwrap_or("").to_string();
        if next.is_empty() || items.is_empty() {
            break;
        }
        params.retain(|(k, _)| *k != "page");
        params.push(("page", next));
    }
    let mut out = json!({"pages": pages, "read": read, "new": new, "available": total});
    if !stopped.is_empty() {
        out["stopped"] = json!(stopped);
    }
    Ok(out)
}

/// Run a pass if one is due, on one pod at a time.
pub async fn tick(app: &App) -> Result<Option<Value>, String> {
    let Some(key) = app.cfg.newsdata_key.clone() else { return Ok(None) };
    let s = settings(app).await;
    let asked = || async { app.db.kv_get("newsdata_now").await.ok().flatten().and_then(|(v, _)| v["at"].as_i64()).unwrap_or(0) };
    if !due(&s, last_run(app).await.as_ref(), asked().await, crate::now()) {
        return Ok(None);
    }
    let Some(lock) = app.db.try_lock(LOCK).await? else { return Ok(None) };
    // Another pod may have run it while this one waited.
    let now = crate::now();
    let r = if due(&s, last_run(app).await.as_ref(), asked().await, now) {
        let r = pass(app, &key, &s).await;
        let mut rec = json!({"at": now, "sig": s.sig(), "settings": s});
        match &r {
            Ok(v) => rec["result"] = v.clone(),
            // Recorded like a success, so a failing pass is not retried every
            // minute; an admin can press "Fetch now".
            Err(e) => rec["error"] = json!(e),
        }
        let _ = app.db.kv_set("newsdata_run", &rec, crate::now()).await;
        Some(r.map(|v| json!({"newsdata": v})).unwrap_or_else(|e| json!({"newsdata": {"error": e}})))
    } else {
        None
    };
    crate::storage::Db::unlock(lock, LOCK).await;
    Ok(r)
}

/// The background check, started by `serve` when NEWSDATA_API_KEY is set. It
/// looks each minute whether a pass is due; it calls newsdata.io only then.
pub async fn run_loop(app: App) {
    tokio::time::sleep(Duration::from_secs(30)).await;
    loop {
        match tick(&app).await {
            Ok(Some(v)) => tracing::info!("newsdata: {v}"),
            Ok(None) => {}
            Err(e) => tracing::error!("newsdata: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_clean_up() {
        let s = Settings {
            countries: vec!["CN".into(), "ru".into(), "usa".into(), "ru".into()],
            languages: vec!["zh".into(), " en ".into()],
            categories: vec!["World".into(), "gossip".into()],
            from_date: "2026-12-14".into(),
            to_date: "2026-12-15".into(),
            title_words: "  climate   AND test ".into(),
            pages: 900,
            every_hours: 0,
            on: true,
        }
        .clean()
        .unwrap();
        assert_eq!(s.countries, ["cn", "ru"]);
        assert_eq!(s.languages, ["zh", "en"]);
        assert_eq!(s.categories, ["world"]);
        assert_eq!(s.pages, 50);
        let p = s.params();
        assert!(p.contains(&("country", "cn,ru".into())));
        assert!(p.contains(&("from_date", "2026-12-14".into())));
        assert!(p.contains(&("q_in_title", "climate AND test".into())));
        assert!(Settings { from_date: "15/12/2026".into(), ..Settings::default() }.clean().is_err());
        assert!(Settings { from_date: "2026-12-16".into(), to_date: "2026-12-15".into(), ..Settings::default() }.clean().is_err());
    }

    #[test]
    fn once_unless_asked() {
        let s = Settings::default();
        assert!(due(&s, None, 0, 1000));
        let last = json!({"at": 1000, "sig": s.sig()});
        assert!(!due(&s, Some(&last), 0, 999_999), "no polling");
        assert!(due(&s, Some(&last), 1001, 1002), "Fetch now");
        let changed = Settings { countries: vec!["cl".into()], ..s.clone() };
        assert!(due(&changed, Some(&last), 0, 1002), "new settings run once");
        let hourly = Settings { every_hours: 1, ..s.clone() };
        assert!(!due(&hourly, Some(&last), 0, 1000 + 3599));
        assert!(due(&hourly, Some(&last), 0, 1000 + 3600));
        assert!(!due(&Settings { on: false, ..s }, None, 5, 6));
    }

    #[test]
    fn articles_become_items() {
        let a = json!({"title": "Nvidia's deals", "meta_description": null, "content": "ONLY AVAILABLE IN PAID PLANS",
            "url": "https://www.barrons.com/articles/x", "published_at": "2026-12-15T11:32:00Z", "language": "english",
            "country": ["united states of america"], "source": {"name": "Barron", "url": "https://www.barrons.com"},
            "ai": {"summary": "ONLY AVAILABLE IN PAID PLANS"}});
        let i = item(&a, 2_000_000_000).unwrap();
        assert_eq!((i.country.as_str(), i.lang.as_str(), i.source.as_str(), i.summary.as_str()), ("united states", "en", "Barron", ""));
        assert_eq!(i.published, index::parse_date("2026-12-15T11:32:00Z").unwrap());
        assert_eq!(i.via, "newsdata");
        let v1 = json!({"title": "Hola", "link": "https://emol.cl/a", "pubDate": "2026-12-15 10:00:00", "language": "spanish",
            "country": ["chile"], "source_id": "emol", "description": "Texto"});
        let i = item(&v1, 2_000_000_000).unwrap();
        assert_eq!((i.country.as_str(), i.lang.as_str(), i.source.as_str()), ("chile", "es", "emol"));
        assert!(item(&json!({"title": "x", "url": "ftp://a"}), 0).is_none());
    }
}
