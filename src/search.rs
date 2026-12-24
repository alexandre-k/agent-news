//! Finding coverage. Backends, tried in SEARCH_BACKENDS order and merged:
//!
//! * gdeltcloud: gdeltcloud.com (GDELTCLOUD_API_KEY), the default in GDELT's
//!   place: coded events matched by keyword, each with its top articles; see
//!   backends.rs.
//! * currents: currentsapi.services (CURRENTS_API_KEY), keyword news search in
//!   many languages; see backends.rs.
//! * gdelt: the GDELT DOC 2.0 API. Free, no key, worldwide news in 65 languages,
//!   searchable in English and filterable by the outlet's country, which is what
//!   the rival-country cross-check needs (`sourcecountry:iran`). Asks for at most
//!   one request every 5 seconds, so calls are spaced.
//! * searxng: a self-hosted SearXNG (JSON format on) for blogs, official pages,
//!   forums and social posts that news indexes miss.
//! * brave: the Brave Search API (needs BRAVE_API_KEY).
//! * local, googlenews, newsmcp, eventregistry, newscatcher, perigon: see
//!   backends.rs. The first three need no key.
//! * bluesky, mastodon: public posts, for what people on the ground, officials,
//!   reporters and outlets say first (backends.rs). No key; Mastodon searches
//!   hashtags unless MASTODON_TOKEN allows full-text search.
//!
//! SEARCH_MODE=first asks the backends in order and keeps the first that finds
//! something; SEARCH_MODE=merge asks them all at once and interleaves the results.
//! A backend that fails to connect, times out or is refused rests for ten minutes
//! (an hour when its key is refused), so one broken service does not slow every
//! search. `stats()` counts calls, results and errors per backend since start.
//!
//! Page fetches refuse private and in-cluster targets, also after DNS and on
//! redirects (the resolver drops private addresses); the NetworkPolicy blocks them
//! again at the network.

use crate::config::Config;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub snippet: String,
    pub backend: String,
    /// Outlet's country, when the backend knows it (GDELT does).
    #[serde(default)]
    pub country: String,
    /// Language name or code of the page, when known.
    #[serde(default)]
    pub lang: String,
    #[serde(default)]
    pub seen: String,
    /// The outlet's site when the link goes through an aggregator (Google News).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub site: String,
}

impl Hit {
    pub fn domain(&self) -> String {
        clean_site(&self.site, &self.url)
    }

    /// When the source says it was published, as seconds since 1970, whatever
    /// form the source gave it in; None when it gave none or it can't be read.
    pub fn seen_at(&self) -> Option<i64> {
        seen_secs(&self.seen)
    }
}

/// Seconds since 1970 from a source's date: digits, GDELT's "20261215T080157Z",
/// ISO 8601 or RFC 2822.
pub fn seen_secs(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if s.bytes().all(|b| b.is_ascii_digit()) {
        return s.parse::<i64>().ok().filter(|&n| n > 0);
    }
    let b = s.as_bytes();
    let iso = if s.len() >= 15 && b[8] == b'T' && b[..8].iter().chain(&b[9..15]).all(u8::is_ascii_digit) {
        format!("{}-{}-{}T{}:{}:{}Z", &s[..4], &s[4..6], &s[6..8], &s[9..11], &s[11..13], &s[13..15])
    } else {
        s.to_string()
    };
    crate::index::parse_date(&iso).filter(|&n| n > 0)
}

/// A source's site as a bare host: a backend's domain field when it reads as one,
/// else the host of the address. Some backends glue an address to the domain
/// ("chinanews.com.cnhttps://..."): the host is what comes before it.
pub fn clean_site(site: &str, url: &str) -> String {
    let s = site.trim().to_ascii_lowercase();
    let s = s.trim_start_matches("https://").trim_start_matches("http://");
    let s = s.split(['/', '?', '#', ' ', ':']).next().unwrap_or("");
    let s = match s.find("http") {
        Some(i) if i > 0 && s[..i].contains('.') => &s[..i],
        _ => s,
    };
    let s = s.trim_matches('.').trim_start_matches("www.");
    if s.contains('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
        s.to_string()
    } else {
        domain(url)
    }
}

/// Link shorteners: an address on one says nothing of the outlet behind it, so such a
/// hit is no source (a post's t.co link, say).
pub fn is_shortener(site: &str) -> bool {
    matches!(
        site.trim_start_matches("www."),
        "t.co" | "bit.ly" | "ow.ly" | "buff.ly" | "tinyurl.com" | "goo.gl" | "dlvr.it" | "lnkd.in" | "trib.al" | "fb.me" | "is.gd" | "shorturl.at" | "rebrand.ly" | "flip.it" | "ift.tt"
    )
}

pub fn domain(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_default()
}

/// A query, optionally restricted to outlets of one country.
#[derive(Debug, Clone, Default)]
pub struct Query {
    pub q: String,
    pub country: Option<String>,
    /// GDELT timespan, e.g. "3d", "1w".
    pub span: String,
    /// Language the coverage should be in (ISO 639-1), when it matters.
    pub lang: Option<String>,
    /// The same keywords in that language or in the country's own language,
    /// for backends that match words rather than translate (all but GDELT).
    pub native: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub site: String,
    pub description: String,
    pub lang: String,
    pub text: String,
    /// What story signals need from the page (dates, byline, picture, links,
    /// longer text). Not sent to browsers.
    #[serde(skip)]
    pub meta: PageMeta,
}

/// Facts a page states about itself, for the provenance and timing checks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PageMeta {
    pub published: String,
    pub modified: String,
    pub author: String,
    pub image: String,
    pub video: String,
    /// Absolute http(s) links in the page, in order, without repeats.
    pub links: Vec<String>,
    /// The readable text, longer than `Page::text` (for wording statistics).
    pub full: String,
}

struct PublicResolver;

impl reqwest::dns::Resolve for PublicResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let addrs = usable(tokio::net::lookup_host((name.as_str(), 0)).await?, has_ipv6())?;
            Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Can this server send to IPv6 addresses? Most pods cannot. Asks the kernel for a
/// route; a UDP connect sends nothing.
fn has_ipv6() -> bool {
    std::net::UdpSocket::bind("[::]:0").is_ok_and(|s| s.connect("[2000::1]:443").is_ok())
}

/// The addresses to try for a site: public ones this server has a route to, at most
/// two of each kind, since every address tried takes a slot on the line.
fn usable(all: impl Iterator<Item = SocketAddr>, ipv6: bool) -> Result<Vec<SocketAddr>, &'static str> {
    let mut public = all.filter(|a| is_public(&a.ip())).peekable();
    if public.peek().is_none() {
        return Err("host resolves only to private addresses");
    }
    let (mut v4, mut v6) = (0, 0);
    let addrs: Vec<SocketAddr> = public
        .filter(|a| {
            let n = if a.is_ipv4() { &mut v4 } else { &mut v6 };
            *n += 1;
            *n <= 2 && (a.is_ipv4() || ipv6)
        })
        .collect();
    if addrs.is_empty() { Err("host has only IPv6 addresses, and this server has no IPv6") } else { Ok(addrs) }
}

/// The client for every search and page read. Its connections are counted on `line`,
/// and an idle one closes after 15 seconds: long enough for the next request of the
/// same outlet, short enough not to hold a slot on the line.
pub(crate) fn client(line: &Arc<crate::line::Line>) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(6))
        .redirect(reqwest::redirect::Policy::limited(4))
        .dns_resolver(Arc::new(PublicResolver))
        .connector_layer(crate::line::Count(line.clone()))
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(Duration::from_secs(15))
        .user_agent(concat!("Mozilla/5.0 (compatible; altera-news/", env!("CARGO_PKG_VERSION"), ")"))
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Stat {
    pub calls: u64,
    pub found: u64,
    pub empty: u64,
    pub errors: u64,
    pub hits: u64,
    pub ms: u64,
    #[serde(rename = "lastError")]
    pub last_error: String,
}

/// Every search option this build knows.
pub const KNOWN: &[&str] = &["gdeltcloud", "currents", "gdelt", "local", "googlenews", "newsmcp", "eventregistry", "newscatcher", "perigon", "searxng", "brave", "bluesky", "mastodon"];

/// Sources that need nothing set up, which the admin page suggests adding.
pub const SUGGESTED: &[&str] = &["bluesky", "mastodon"];

/// What an admin can change while the site runs: which options, in which
/// order, how they combine, and the languages every story is searched in.
///
/// Modes: `first` tries the options in order and keeps the first that finds
/// something (fallbacks); `merge` asks them all and takes their results in turns
/// (an OR); `agree` asks them all and puts first the stories that several
/// options found, then the rest in turns.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Settings {
    pub backends: Vec<String>,
    pub mode: String,
    pub langs: Vec<String>,
}

impl Settings {
    /// Known options once each, a known mode, language codes only.
    pub fn clean(mut self) -> Result<Settings, String> {
        let mut seen = std::collections::HashSet::new();
        self.backends = self.backends.iter().map(|b| b.trim().to_ascii_lowercase()).filter(|b| KNOWN.contains(&b.as_str()) && seen.insert(b.clone())).collect();
        if self.backends.is_empty() {
            return Err("choose at least one search option".into());
        }
        self.mode = match self.mode.trim().to_ascii_lowercase().as_str() {
            m @ ("merge" | "agree") => m.to_string(),
            _ => "first".into(),
        };
        let mut seen = std::collections::HashSet::new();
        self.langs = self
            .langs
            .iter()
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| (2..=3).contains(&l.len()) && l.bytes().all(|c| c.is_ascii_lowercase()) && seen.insert(l.clone()))
            .take(12)
            .collect();
        if self.langs.is_empty() {
            self.langs = vec!["en".into()];
        }
        Ok(self)
    }
}

#[derive(Clone)]
pub struct Search {
    settings: Arc<std::sync::RwLock<Settings>>,
    defaults: Arc<Settings>,
    pub(crate) searxng: Option<String>,
    pub(crate) brave_key: Option<String>,
    pub(crate) er_key: Option<String>,
    pub(crate) nc_key: Option<String>,
    pub(crate) pg_key: Option<String>,
    pub(crate) gc_key: Option<String>,
    pub(crate) cur_key: Option<String>,
    pub(crate) masto_url: String,
    pub(crate) masto_token: Option<String>,
    pub(crate) db: Option<crate::db::Db>,
    pub(crate) http: reqwest::Client,
    gdelt_next: Arc<Mutex<Instant>>,
    /// Every request to a news site, Google News, Google Trends or a trend
    /// source: paced, cached and logged (see polite.rs).
    pub polite: Arc<crate::polite::Polite>,
    /// Backend → how many times in a row it said "too many requests".
    strikes: Arc<std::sync::Mutex<std::collections::HashMap<String, u32>>>,
    /// Backend → (resting until, why).
    rest: Arc<std::sync::Mutex<std::collections::HashMap<String, (Instant, String)>>>,
    stats: Arc<std::sync::Mutex<std::collections::HashMap<String, Stat>>>,
    pub(crate) mcp_cache: Arc<Mutex<std::collections::HashMap<String, (Instant, Value)>>>,
}

/// Minutes a backend rests after its nth "too many requests" in a row.
pub(crate) fn rest_mins(n: u32) -> u64 {
    (1u64 << n.clamp(1, 5)).min(30)
}

impl Search {
    pub fn new(cfg: &Config) -> Self {
        let defaults = Settings { backends: cfg.search_backends.clone(), mode: cfg.search_mode.clone(), langs: cfg.search_langs.clone() };
        let defaults = defaults.clone().clean().unwrap_or(Settings { backends: vec!["gdelt".into()], ..defaults });
        let line = Arc::new(crate::line::Line::new(cfg.index_connects_per_sec));
        Search {
            settings: Arc::new(std::sync::RwLock::new(defaults.clone())),
            defaults: Arc::new(defaults),
            searxng: cfg.searxng_url.clone(),
            brave_key: cfg.brave_api_key.clone(),
            er_key: cfg.eventregistry_key.clone(),
            nc_key: cfg.newscatcher_key.clone(),
            pg_key: cfg.perigon_key.clone(),
            gc_key: cfg.gdeltcloud_key.clone(),
            cur_key: cfg.currents_key.clone(),
            masto_url: cfg.mastodon_url.clone(),
            masto_token: cfg.mastodon_token.clone(),
            db: None,
            http: client(&line).build().expect("http client"),
            gdelt_next: Arc::new(Mutex::new(Instant::now())),
            polite: Arc::new(crate::polite::Polite::new(line)),
            strikes: Arc::default(),
            rest: Default::default(),
            stats: Default::default(),
            mcp_cache: Default::default(),
        }
    }

    /// Give the local index backend its database.
    pub fn with_db(mut self, db: crate::db::Db) -> Self {
        self.polite.set_db(db.clone());
        self.db = Some(db);
        self
    }

    /// The settings in force now.
    pub fn settings(&self) -> Settings {
        self.settings.read().map(|s| s.clone()).unwrap_or_else(|e| e.into_inner().clone())
    }

    /// The settings from the environment (configmap), before any admin change.
    pub fn defaults(&self) -> Settings {
        (*self.defaults).clone()
    }

    pub fn set_settings(&self, s: Settings) {
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// Apply what an admin saved (kv "search_settings"), or the environment's
    /// settings when nothing is saved. Run at start and every minute, so every
    /// pod follows a change.
    pub async fn load_settings(&self, db: &crate::db::Db) {
        let saved = db.kv_get("search_settings").await.ok().flatten().and_then(|(v, _)| serde_json::from_value::<Settings>(v["settings"].clone()).ok());
        let s = saved.and_then(|s| s.clean().ok()).unwrap_or_else(|| self.defaults());
        if s != self.settings() {
            tracing::info!("search: {} ({}), languages {}", s.backends.join(","), s.mode, s.langs.join(","));
            self.set_settings(s);
        }
        self.polite.load(db).await;
    }

    pub fn langs(&self) -> Vec<String> {
        self.settings().langs
    }

    pub fn configured(&self) -> Vec<String> {
        self.settings().backends.into_iter().filter(|b| self.available(b)).collect()
    }

    pub fn available(&self, b: &str) -> bool {
        match b {
            "gdelt" | "googlenews" | "newsmcp" | "bluesky" | "mastodon" => true,
            "local" => self.db.is_some(),
            "searxng" => self.searxng.is_some(),
            "brave" => self.brave_key.is_some(),
            "eventregistry" => self.er_key.is_some(),
            "newscatcher" => self.nc_key.is_some(),
            "perigon" => self.pg_key.is_some(),
            "gdeltcloud" => self.gc_key.is_some(),
            "currents" => self.cur_key.is_some(),
            _ => false,
        }
    }

    /// Counts per backend since the server started, and which ones are resting.
    pub fn stats(&self) -> Value {
        let stats = self.stats.lock().map(|m| m.clone()).unwrap_or_default();
        let rest = self.rest.lock().map(|m| m.clone()).unwrap_or_default();
        let now = Instant::now();
        let mut out = serde_json::Map::new();
        let chosen = self.settings().backends;
        for b in KNOWN {
            let st = stats.get(*b).cloned().unwrap_or_default();
            let mut v = serde_json::to_value(&st).unwrap_or_default();
            v["configured"] = Value::Bool(self.available(b));
            v["chosen"] = Value::Bool(chosen.iter().any(|c| c == b));
            v["avgMs"] = serde_json::json!(st.ms.checked_div(st.calls).unwrap_or(0));
            if let Some((until, why)) = rest.get(*b).filter(|(u, _)| *u > now) {
                v["restingSecs"] = serde_json::json!(until.duration_since(now).as_secs());
                v["restingAfter"] = Value::String(why.clone());
            }
            out.insert(b.to_string(), v);
        }
        Value::Object(out)
    }

    fn resting(&self, b: &str) -> Option<String> {
        let m = self.rest.lock().ok()?;
        let (until, why) = m.get(b)?;
        (*until > Instant::now()).then(|| format!("resting {} more min after: {why}", until.duration_since(Instant::now()).as_secs() / 60 + 1))
    }

    fn record(&self, b: &str, r: &Result<Vec<Hit>, String>, ms: u64) {
        if let Ok(mut m) = self.stats.lock() {
            let st = m.entry(b.to_string()).or_default();
            st.calls += 1;
            st.ms += ms;
            match r {
                Ok(h) if h.is_empty() => st.empty += 1,
                Ok(h) => {
                    st.found += 1;
                    st.hits += h.len() as u64;
                }
                Err(e) => {
                    st.errors += 1;
                    st.last_error = clip(e, 200);
                }
            }
        }
        let limited = matches!(r, Err(e) if e.contains("429"));
        let strikes = match self.strikes.lock() {
            Ok(mut m) => {
                let n = m.entry(b.to_string()).or_default();
                *n = if limited { *n + 1 } else if r.is_ok() { 0 } else { *n };
                *n
            }
            Err(_) => 1,
        };
        if let Err(e) = r {
            let l = e.to_ascii_lowercase();
            let mins = if l.contains("401") || l.contains("403") || l.contains("unauthorized") || l.contains("invalid api key") {
                60
            } else if limited {
                // Too many requests: 2 minutes, then 4, 8, 16, up to 30.
                rest_mins(strikes)
            } else if l.contains("timed out") || l.contains("connect") || l.contains("dns") || l.contains("reset") {
                10
            } else {
                0
            };
            if mins > 0
                && let Ok(mut m) = self.rest.lock()
            {
                // Name the source, so the log says which one is left out and why.
                let fresh = m.get(b).is_none_or(|(until, _)| *until <= Instant::now());
                if fresh {
                    let key = if mins == 60 { " (its key was refused: check it)" } else { "" };
                    tracing::warn!("search: skipping news source {b} for {mins} min{key}: {}", clip(e, 160));
                }
                m.insert(b.to_string(), (Instant::now() + Duration::from_secs(mins * 60), clip(e, 160)));
            }
        }
    }

    /// One backend, timed and counted. Keyword backends get a second try with
    /// the first two keyword groups when every keyword together finds nothing.
    pub async fn one(&self, b: &str, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        if let Some(why) = self.resting(b) {
            return Err(why);
        }
        let started = Instant::now();
        let mut r = self.dispatch(b, q, n).await;
        if matches!(&r, Ok(h) if h.is_empty()) && matches!(b, "local" | "googlenews" | "gdeltcloud" | "currents" | "eventregistry" | "newscatcher" | "perigon" | "bluesky" | "mastodon") {
            let text = q.native.clone().unwrap_or_else(|| q.q.clone());
            let groups = crate::index::parse_query(&text);
            if groups.len() > 2 {
                let short = crate::backends::groups_to_query(&groups[..2]);
                let q2 = Query { q: if q.native.is_some() { q.q.clone() } else { short.clone() }, native: q.native.as_ref().map(|_| short), ..q.clone() };
                r = self.dispatch(b, &q2, n).await;
            }
        }
        let ms = started.elapsed().as_millis() as u64;
        self.record(b, &r, ms);
        // What was asked of which source, and what came back: the search side
        // of LOG_QUERIES (the HTTP side is logged by qlog).
        if crate::qlog::level() > crate::qlog::Level::Off {
            let (country, lang, native) = (q.country.as_deref().unwrap_or("-"), q.lang.as_deref().unwrap_or("-"), q.native.as_deref().unwrap_or("-"));
            match &r {
                Ok(h) => tracing::info!(target: "search", source = b, q = %q.q, native, country, lang, span = %q.span, hits = h.len(), ms,
                    "search {b}: {:?} (native {native:?}, country {country}, language {lang}, span {}) → {} hits in {ms} ms", q.q, q.span, h.len()),
                Err(e) => tracing::error!(target: "search", source = b, q = %q.q, native, country, lang, span = %q.span, ms, error = %e,
                    "search {b}: {:?} (native {native:?}, country {country}, language {lang}, span {}) → failed in {ms} ms: {e}", q.q, q.span),
            }
        }
        r
    }

    /// One backend, timed, without the rest rules or the counters: for `compare`.
    pub async fn probe(&self, b: &str, q: &Query, n: usize) -> (Result<Vec<Hit>, String>, u64) {
        let started = Instant::now();
        let r = if self.available(b) { self.dispatch(b, q, n).await } else { Err("not configured".into()) };
        (r, started.elapsed().as_millis() as u64)
    }

    async fn dispatch(&self, b: &str, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        match b {
            "gdelt" => self.gdelt(q, n).await,
            "gdeltcloud" => self.gdeltcloud(q, n).await,
            "currents" => self.currents(q, n).await,
            "bluesky" => self.bluesky(q, n).await,
            "mastodon" => self.mastodon(q, n).await,
            "local" => self.local(q, n).await,
            "googlenews" => self.googlenews(q, n).await,
            "newsmcp" => self.newsmcp(q, n).await,
            "eventregistry" => self.eventregistry(q, n).await,
            "newscatcher" => self.newscatcher(q, n).await,
            "perigon" => self.perigon(q, n).await,
            // Web backends have no country filter: name the country in the query.
            "searxng" | "brave" => {
                let base = q.native.clone().unwrap_or_else(|| q.q.clone());
                let text = match &q.country {
                    Some(c) => format!("{base} {c}"),
                    None => base,
                };
                if b == "searxng" { self.searxng(&text, n, "news").await } else { self.brave(&text, n).await }
            }
            other => Err(format!("unknown backend {other}")),
        }
    }

    /// News coverage from the configured backends, in SEARCH_MODE.
    pub async fn news(&self, q: &Query, n: usize) -> (Vec<Hit>, Vec<String>) {
        let mut errors = vec![];
        let backends = self.configured();
        let mode = self.settings().mode;
        if mode == "merge" || mode == "agree" {
            let runs = backends.iter().map(|b| async move { (b.as_str(), self.one(b, q, n).await) });
            let results = futures_util::future::join_all(runs).await;
            let mut lists = vec![];
            for (b, r) in results {
                match r {
                    Ok(h) if !h.is_empty() => lists.push(h),
                    Ok(_) => errors.push(format!("{b}: no results")),
                    Err(e) => errors.push(format!("{b}: {e}")),
                }
            }
            return (if mode == "agree" { agree(lists, n) } else { interleave(lists, n) }, errors);
        }
        for b in backends {
            match self.one(&b, q, n).await {
                Ok(h) if !h.is_empty() => return (h, errors),
                Ok(_) => errors.push(format!("{b}: no results")),
                Err(e) => errors.push(format!("{b}: {e}")),
            }
        }
        (vec![], errors)
    }

    /// The open web (blogs, official statements, forums): SearXNG, then Brave.
    pub async fn web(&self, q: &str, n: usize) -> (Vec<Hit>, Vec<String>) {
        let mut errors = vec![];
        for b in self.configured() {
            let r = match b.as_str() {
                "searxng" => self.searxng(q, n, "general").await,
                "brave" => self.brave(q, n).await,
                _ => continue,
            };
            match r {
                Ok(h) if !h.is_empty() => return (h, errors),
                Ok(_) => errors.push(format!("{b}: no results")),
                Err(e) => errors.push(format!("{b}: {e}")),
            }
        }
        (vec![], errors)
    }

    async fn gdelt(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        // A query that starts with '(' is already in GDELT syntax (an OR group).
        let raw = q.q.trim_start().starts_with('(');
        let terms = if raw { q.q.trim().to_string() } else { gdelt_terms(&q.q) };
        if terms.is_empty() {
            return Ok(vec![]);
        }
        let hits = self.gdelt_once(&terms, q, n).await?;
        // GDELT ANDs every word: a long keyword list can match nothing. Try again
        // with the first two words, which the planner puts first as the strongest.
        let words: Vec<&str> = terms.split_whitespace().collect();
        if hits.is_empty() && !raw && words.len() > 2 {
            return self.gdelt_once(&words[..2].join(" "), q, n).await;
        }
        Ok(hits)
    }

    async fn gdelt_once(&self, terms: &str, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        {
            let mut next = self.gdelt_next.lock().await;
            let now = Instant::now();
            if *next > now {
                tokio::time::sleep(*next - now).await;
            }
            *next = Instant::now() + Duration::from_millis(5_500);
        }
        let mut query = terms.to_string();
        if let Some(c) = &q.country {
            let c = gdelt_country(c);
            if !c.is_empty() {
                query.push_str(&format!(" sourcecountry:{c}"));
            }
        } else if let Some(l) = q.lang.as_deref().and_then(gdelt_lang) {
            query.push_str(&format!(" sourcelang:{l}"));
        }
        let span = if q.span.is_empty() { "1w" } else { q.span.as_str() };
        let max = n.clamp(1, 75).to_string();
        let params = [
            ("query", query.as_str()),
            ("mode", "artlist"),
            ("format", "json"),
            ("sort", "hybridrel"),
            ("maxrecords", max.as_str()),
            ("timespan", span),
        ];
        // GDELT closes idle connections and answers 429 when the address it sees
        // (shared by the whole homelab) asked within the last 5 seconds. Both are
        // worth one more try after a pause; anything else is reported as is.
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let mut next = self.gdelt_next.lock().await;
                let now = Instant::now();
                if *next > now {
                    tokio::time::sleep(*next - now).await;
                }
                *next = Instant::now() + Duration::from_millis(5_500);
            }
            let r = match crate::qlog::send("gdelt", "", self.http.get("https://api.gdeltproject.org/api/v2/doc/doc").query(&params)).await {
                Ok(r) => r,
                Err(e) => {
                    last = error_chain(&e);
                    continue;
                }
            };
            let status = r.status();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                last = "HTTP 429: GDELT asks for one request every 5 seconds".into();
                continue;
            }
            let text = r.text().await.map_err(|e| error_chain(&e))?;
            return parse_gdelt(&text, n).map_err(|e| format!("HTTP {}: {e}", status.as_u16()));
        }
        Err(last)
    }

    async fn searxng(&self, q: &str, n: usize, category: &str) -> Result<Vec<Hit>, String> {
        let url = self.searxng.as_deref().unwrap_or_default();
        let v: Value = crate::qlog::send(
            "searxng",
            "",
            self.http
                .get(format!("{url}/search"))
                .query(&[("q", q), ("format", "json"), ("safesearch", "1"), ("categories", category)]),
        )
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| format!("{e} (enable the json format in searxng settings.yml)"))?;
        Ok(v["results"]
            .as_array()
            .into_iter()
            .flatten()
            .take(n)
            .map(|r| Hit {
                title: clip(r["title"].as_str().unwrap_or(""), 220),
                url: r["url"].as_str().unwrap_or("").to_string(),
                snippet: clip(r["content"].as_str().unwrap_or(""), 500),
                backend: "searxng".into(),
                seen: r["publishedDate"].as_str().unwrap_or("").to_string(),
                ..Default::default()
            })
            .collect())
    }

    async fn brave(&self, q: &str, n: usize) -> Result<Vec<Hit>, String> {
        let v: Value = crate::qlog::send(
            "brave",
            "",
            self.http
                .get("https://api.search.brave.com/res/v1/web/search")
                .query(&[("q", q), ("count", &n.min(20).to_string())])
                .header("X-Subscription-Token", self.brave_key.as_deref().unwrap_or_default())
                .header("Accept", "application/json"),
        )
            .await
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?
            .json()
            .await
            .map_err(|e| e.to_string())?;
        Ok(v["web"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .take(n)
            .map(|r| Hit {
                title: clip(r["title"].as_str().unwrap_or(""), 220),
                url: r["url"].as_str().unwrap_or("").to_string(),
                snippet: clip(r["description"].as_str().unwrap_or(""), 500),
                backend: "brave".into(),
                ..Default::default()
            })
            .collect())
    }

    /// GET a public URL with a size cap, politely (paced per host, kept for a
    /// while, robots.txt followed where the admin page says so); returns
    /// (final URL, body).
    pub async fn get_capped(&self, url: &str, cap: usize) -> Result<(String, String), String> {
        let u = public_url(url)?;
        let f = self.polite.get(&self.http, u, cap, crate::polite::ACCEPT_ANY, crate::polite::Kind::Feed).await?;
        Ok((f.url, (*f.body).clone()))
    }

    /// Start a long download (CC-NEWS files): a public URL, a long timeout.
    pub async fn get_stream(&self, url: &str, timeout: Duration) -> Result<reqwest::Response, String> {
        let u = public_url(url)?;
        let r = crate::qlog::send_streamed("download", "", self.http.get(u).timeout(timeout)).await.map_err(|e| error_chain(&e))?;
        if !r.status().is_success() {
            return Err(r.status().to_string());
        }
        Ok(r)
    }

    /// Fetch raw bytes (an image), with its content type; refuses anything larger than `cap`.
    pub async fn get_bytes(&self, url: &str, cap: usize) -> Result<(String, Vec<u8>), String> {
        let u = public_url(url)?;
        let r = crate::qlog::send_streamed("download", "", self.http.get(u)).await.map_err(|e| error_chain(&e))?;
        if !r.status().is_success() {
            return Err(r.status().to_string());
        }
        let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let mut body = Vec::with_capacity(32 * 1024);
        let mut stream = r.bytes_stream();
        while let Some(chunk) = stream.next().await {
            body.extend_from_slice(&chunk.map_err(|e| e.to_string())?);
            if body.len() > cap {
                return Err("too large".into());
            }
        }
        Ok((ct, body))
    }

    /// Fetch an article page, politely: metadata and the first `max_chars` of its text.
    pub async fn page(&self, url: &str, max_chars: usize) -> Result<Page, String> {
        let u = public_url(url)?;
        let f = self.polite.get(&self.http, u, 600 * 1024, crate::polite::ACCEPT_HTML, crate::polite::Kind::Page).await?;
        let ct = f.content_type;
        if !ct.is_empty() && !ct.contains("html") && !ct.contains("text") {
            return Err(format!("unsupported content-type {ct}"));
        }
        Ok(parse_page(&f.url, &f.body, max_chars))
    }
}

pub fn parse_page(url: &str, html: &str, max_chars: usize) -> Page {
    let title = meta(html, "og:title")
        .or_else(|| tag_text(html, "title"))
        .unwrap_or_default();
    // The article as Markdown, like everything else the site keeps and hands on;
    // the signals read plain text (meta.full).
    let mut text = html_to_markdown(html, url);
    if text.len() > max_chars {
        let mut cut = max_chars;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    Page {
        url: url.to_string(),
        title: clip(&decode_entities(&title), 220),
        site: decode_entities(&meta(html, "og:site_name").unwrap_or_else(|| domain(url))),
        description: clip(
            &decode_entities(
                &meta(html, "og:description")
                    .or_else(|| meta(html, "description"))
                    .unwrap_or_default(),
            ),
            500,
        ),
        lang: html_lang(html),
        text,
        meta: page_meta(url, html),
    }
}

/// Dates, byline, main picture or video, and outbound links, from the page's
/// meta tags, JSON-LD and anchors.
pub fn page_meta(url: &str, html: &str) -> PageMeta {
    let base = reqwest::Url::parse(url).ok();
    let abs = |u: &str| -> String {
        let u = decode_entities(u.trim());
        let joined = match &base {
            Some(b) => b.join(&u).ok(),
            None => reqwest::Url::parse(&u).ok(),
        };
        joined.filter(|x| matches!(x.scheme(), "http" | "https")).map(|x| x.to_string()).unwrap_or_default()
    };
    let first = |keys: &[&str]| keys.iter().find_map(|k| meta(html, k)).unwrap_or_default();
    let published = {
        let m = first(&["article:published_time", "og:published_time", "datePublished", "pubdate", "publishdate", "date", "dc.date", "sailthru.date", "parsely-pub-date"]);
        if !m.is_empty() { m } else { json_ld_str(html, "datePublished").or_else(|| time_datetime(html)).unwrap_or_default() }
    };
    let modified = {
        let m = first(&["article:modified_time", "og:updated_time", "dateModified"]);
        if !m.is_empty() { m } else { json_ld_str(html, "dateModified").unwrap_or_default() }
    };
    let author = {
        let m = first(&["author", "article:author", "byl", "parsely-author", "dc.creator", "sailthru.author"]);
        let m = if m.is_empty() || m.starts_with("http") { json_ld_author(html).unwrap_or(m) } else { m };
        clip(&decode_entities(&m), 160)
    };
    let image = abs(&first(&["og:image", "og:image:url", "og:image:secure_url", "twitter:image", "twitter:image:src"]));
    let video = abs(&first(&["og:video", "og:video:url", "og:video:secure_url", "twitter:player"]));
    let mut links = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut from = 0;
    while let Some(i) = find_ci(html, "<a ", from) {
        let end = html[i..].find('>').map(|e| i + e).unwrap_or(html.len());
        if let Some(h) = attr(&html[i..end], "href") {
            let u = abs(&h);
            if !u.is_empty() && seen.insert(u.clone()) {
                links.push(u);
                if links.len() >= 300 {
                    break;
                }
            }
        }
        from = end;
    }
    let mut full = html_to_text(html);
    if full.len() > 40_000 {
        let mut cut = 40_000;
        while !full.is_char_boundary(cut) {
            cut -= 1;
        }
        full.truncate(cut);
    }
    PageMeta { published: clip(&published, 60), modified: clip(&modified, 60), author, image, video, links, full }
}

/// The first `"key": "value"` in the page's JSON-LD (or any inline JSON).
fn json_ld_str(html: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let i = html.find(&k)? + k.len();
    let rest = html[i..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let e = rest.find('"')?;
    Some(rest[..e].to_string()).filter(|v| !v.is_empty())
}

/// JSON-LD `"author": {"name": ...}` or `"author": [{"name": ...}]`.
fn json_ld_author(html: &str) -> Option<String> {
    let i = html.find("\"author\"")?;
    let win = &html[i..html.len().min(i + 400)];
    let j = win.find("\"name\"")?;
    let rest = win[j + 6..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string()).filter(|v| !v.is_empty())
}

fn time_datetime(html: &str) -> Option<String> {
    let i = find_ci(html, "<time", 0)?;
    let end = html[i..].find('>').map(|e| i + e)?;
    attr(&html[i..end], "datetime")
}

/// Refuse non-http(s), IP literals in private ranges and obviously internal names.
pub fn public_url(url: &str) -> Result<reqwest::Url, String> {
    let u = reqwest::Url::parse(url.trim()).map_err(|e| e.to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("only http(s) links".into());
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || !host.contains('.')
        || [".local", ".svc", ".internal", ".lan", ".home.arpa", ".localhost"]
            .iter()
            .any(|s| host.ends_with(s))
        || host.contains(".svc.")
    {
        return Err("internal host".into());
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>()
        && !is_public(&ip)
    {
        return Err("private address".into());
    }
    Ok(u)
}

/// GDELT's JSON article list. It answers query problems in plain text, and an
/// empty result can be `{}`; raw control characters in titles are dropped first,
/// since they make the JSON invalid.
pub fn parse_gdelt(text: &str, n: usize) -> Result<Vec<Hit>, String> {
    let t = text.trim();
    if t.is_empty() || t == "{}" {
        return Ok(vec![]);
    }
    let clean: String = t.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t')).collect();
    let v: Value = serde_json::from_str(&clean).map_err(|_| t.chars().take(160).collect::<String>())?;
    Ok(v["articles"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| Hit {
            title: clip(a["title"].as_str().unwrap_or(""), 220),
            url: a["url"].as_str().unwrap_or("").to_string(),
            snippet: String::new(),
            backend: "gdelt".into(),
            country: a["sourcecountry"].as_str().unwrap_or("").to_string(),
            lang: a["language"].as_str().unwrap_or("").to_string(),
            seen: a["seendate"].as_str().unwrap_or("").to_string(),
            site: String::new(),
        })
        .filter(|h| h.url.starts_with("http"))
        .take(n)
        .collect())
}

/// GDELT wants plain keywords: drop punctuation it rejects, quote nothing, keep
/// non-Latin text as is (GDELT searches translated text too).
pub fn gdelt_terms(q: &str) -> String {
    let words: Vec<String> = q
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '\'')
                .collect::<String>()
        })
        .filter(|w| w.chars().count() >= 2 || !w.is_ascii())
        .take(8)
        .collect();
    if words.is_empty() {
        return String::new();
    }
    if words.len() == 1 {
        return words[0].clone();
    }
    // OR-groups would need parentheses; plain AND of the strongest words works best.
    words.join(" ")
}

/// "United States" / "US" / "usa" → "unitedstates" (GDELT sourcecountry names).
pub fn gdelt_country(c: &str) -> String {
    let k = c.trim().to_ascii_lowercase();
    let mapped = match k.as_str() {
        "us" | "usa" | "u.s." | "america" | "united states of america" => "unitedstates",
        "uk" | "gb" | "britain" | "great britain" | "england" => "unitedkingdom",
        "south korea" | "korea" | "republic of korea" | "kr" => "southkorea",
        "north korea" | "dprk" | "kp" => "northkorea",
        "uae" | "united arab emirates" => "unitedarabemirates",
        "prc" | "cn" => "china",
        "ru" => "russia",
        "ir" => "iran",
        "jp" => "japan",
        "fr" => "france",
        "de" => "germany",
        "in" => "india",
        "il" => "israel",
        "tw" => "taiwan",
        "ua" => "ukraine",
        "tr" | "türkiye" | "turkiye" => "turkey",
        "sa" | "saudi" => "saudiarabia",
        "br" => "brazil",
        "pk" => "pakistan",
        "qa" => "qatar",
        "za" => "southafrica",
        other => other,
    };
    mapped.chars().filter(|c| c.is_ascii_alphabetic()).collect()
}

/// GDELT's `sourcelang:` names for the languages the site searches in.
pub fn gdelt_lang(code: &str) -> Option<&'static str> {
    Some(match code {
        "en" => "english",
        "fr" => "french",
        "ja" => "japanese",
        "zh" => "chinese",
        "pt" => "portuguese",
        "ar" => "arabic",
        "hi" => "hindi",
        "es" => "spanish",
        "de" => "german",
        "ru" => "russian",
        "ko" => "korean",
        "it" => "italian",
        "tr" => "turkish",
        "fa" => "persian",
        "he" => "hebrew",
        "id" => "indonesian",
        "vi" => "vietnamese",
        "bn" => "bengali",
        "ta" => "tamil",
        "ur" => "urdu",
        "uk" => "ukrainian",
        "pl" => "polish",
        "nl" => "dutch",
        "th" => "thai",
        _ => return None,
    })
}

/// Round-robin over result lists, dropping repeated links, at most `n`.
pub fn interleave(lists: Vec<Vec<Hit>>, n: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    let mut seen = std::collections::HashSet::new();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for l in &lists {
            if let Some(h) = l.get(i)
                && seen.insert(h.url.clone())
            {
                out.push(h.clone());
                if out.len() >= n {
                    return out;
                }
            }
        }
    }
    out
}

/// The same story as two options report it: its link, or else the first words
/// of its headline (Google News links go through news.google.com).
fn story_keys(h: &Hit) -> [String; 2] {
    let url = h.url.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_ascii_lowercase();
    let words: Vec<String> = h
        .title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(8)
        .map(str::to_string)
        .collect();
    // Headlines in scripts without spaces are compared by their first characters.
    let title = if words.len() <= 2 { h.title.chars().filter(|c| c.is_alphanumeric()).take(16).collect() } else { words.join(" ") };
    [url, title]
}

/// Results that several options found come first (most options first), then
/// the rest in turns. Each story is kept once, as the first option gave it.
pub fn agree(lists: Vec<Vec<Hit>>, n: usize) -> Vec<Hit> {
    // story key → (first hit, set of lists that found it, first position in turns)
    let mut groups: Vec<(Hit, std::collections::HashSet<usize>, usize)> = vec![];
    let mut key_to: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut pos = 0;
    for i in 0..longest {
        for (li, l) in lists.iter().enumerate() {
            let Some(h) = l.get(i) else { continue };
            let keys = story_keys(h);
            let found = keys.iter().filter(|k| k.len() >= 8).find_map(|k| key_to.get(k).copied());
            let g = match found {
                Some(g) => g,
                None => {
                    groups.push((h.clone(), Default::default(), pos));
                    pos += 1;
                    groups.len() - 1
                }
            };
            groups[g].1.insert(li);
            for k in keys.into_iter().filter(|k| k.len() >= 8) {
                key_to.entry(k).or_insert(g);
            }
        }
    }
    groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.2.cmp(&b.2)));
    groups.into_iter().take(n).map(|g| g.0).collect()
}

/// An error with its causes: reqwest's own text ("error sending request for url")
/// hides whether the connection timed out, was refused or was reset.
pub fn error_chain(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut src = e.source();
    while let Some(c) = src {
        let t = c.to_string();
        if !out.contains(&t) {
            out.push_str(": ");
            out.push_str(&t);
        }
        src = c.source();
    }
    out
}

pub(crate) fn clip(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

pub fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_broadcast()
                || v.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1])))
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return is_public(&IpAddr::V4(m));
            }
            let s = v.segments();
            !(v.is_loopback()
                || v.is_unspecified()
                || v.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn find_ci(hay: &str, needle: &str, from: usize) -> Option<usize> {
    hay.get(from..)?
        .to_ascii_lowercase()
        .find(&needle.to_ascii_lowercase())
        .map(|i| i + from)
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(&format!("{name}=")) {
        let i = from + i;
        // Whole attribute name only (not data-content=).
        let ok = i == 0 || !lower.as_bytes()[i - 1].is_ascii_alphanumeric() && lower.as_bytes()[i - 1] != b'-';
        let rest = &tag[i + name.len() + 1..];
        if ok {
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                return rest[1..].find(q).map(|e| rest[1..1 + e].to_string());
            }
            return Some(rest.split(|c: char| c.is_whitespace() || c == '>').next()?.to_string());
        }
        from = i + 1;
    }
    None
}

fn meta(html: &str, key: &str) -> Option<String> {
    let mut from = 0;
    let head_end = find_ci(html, "</head>", 0).unwrap_or(html.len().min(200_000));
    while let Some(i) = find_ci(html, "<meta", from) {
        if i > head_end {
            break;
        }
        let end = html[i..].find('>').map(|e| i + e).unwrap_or(html.len());
        let tag = &html[i..end];
        let k = attr(tag, "property").or_else(|| attr(tag, "name"));
        if k.as_deref().map(|k| k.eq_ignore_ascii_case(key)) == Some(true)
            && let Some(c) = attr(tag, "content")
            && !c.trim().is_empty()
        {
            return Some(c.trim().to_string());
        }
        from = end;
    }
    None
}

fn tag_text(html: &str, tag: &str) -> Option<String> {
    let s = find_ci(html, &format!("<{tag}"), 0)?;
    let s = s + html[s..].find('>')? + 1;
    let e = find_ci(html, &format!("</{tag}>"), s)?;
    Some(html[s..e].split_whitespace().collect::<Vec<_>>().join(" "))
}

fn html_lang(html: &str) -> String {
    find_ci(html, "<html", 0)
        .and_then(|i| {
            let end = html[i..].find('>').map(|e| i + e)?;
            attr(&html[i..end], "lang")
        })
        .map(|l| l.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Look for ';' in the next 12 bytes. Bytes, not a str slice: byte 12 can fall
        // inside a multi-byte character ("&ç…"), and ';' is ASCII, so the index found
        // is always a character boundary.
        let Some(end) = rest.as_bytes().iter().take(12).position(|&b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "#39" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => {
                u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32)
            }
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Crude, allocation-light HTML → text (drops script/style/nav/footer/head).
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 4);
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut last_space = true;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            let rest = &lower[i..];
            let mut skipped = false;
            for tag in ["script", "style", "noscript", "svg", "nav", "footer", "head", "aside", "form"] {
                if rest.starts_with(&format!("<{tag}"))
                    && rest.as_bytes().get(tag.len() + 1).is_some_and(|c| !c.is_ascii_alphanumeric())
                {
                    let close = format!("</{tag}>");
                    i = match rest.find(&close) {
                        Some(p) => i + p + close.len(),
                        None => bytes.len(),
                    };
                    skipped = true;
                    break;
                }
            }
            if !skipped {
                i = match rest.find('>') {
                    Some(p) => i + p + 1,
                    None => bytes.len(),
                };
            }
            if !last_space {
                out.push(' ');
                last_space = true;
            }
            continue;
        }
        let ch = html[i..].chars().next().unwrap_or(' ');
        i += ch.len_utf8();
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    decode_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// HTML → Markdown, for what the site keeps and hands on from a news page or a
/// feed: headings, paragraphs, lists, quotes, tables, emphasis and links
/// (absolute, http(s) only) survive; scripts, styles, menus, footers, forms and
/// pictures do not. The article (or main part) is taken when the page marks one.
/// `base` resolves relative links; "" keeps only absolute ones.
pub fn html_to_markdown(html: &str, base: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let region = |open: &str, close: &str| -> Option<&str> {
        let a = find_tag(&lower, open, 0)?;
        let b = lower.rfind(close)?;
        (b > a).then(|| &html[a..b + close.len()])
    };
    let whole = md_convert(html, base);
    for (open, close) in [("article", "</article>"), ("main", "</main>")] {
        if let Some(part) = region(open, close) {
            let m = md_convert(part, base);
            // A teaser <article> is not the article: keep the part only when it holds most of the text.
            if m.chars().count() >= 200 && m.chars().count() * 3 >= whole.chars().count() {
                return m;
            }
        }
    }
    whole
}

/// Where `<tag` (followed by a space, `>` or `/`) first appears at or after `from`.
fn find_tag(lower: &str, tag: &str, mut from: usize) -> Option<usize> {
    let open = format!("<{tag}");
    while let Some(p) = lower[from..].find(&open) {
        let at = from + p;
        if lower.as_bytes().get(at + open.len()).is_some_and(|c| matches!(c, b' ' | b'>' | b'/' | b'\n' | b'\t' | b'\r')) {
            return Some(at);
        }
        from = at + open.len();
    }
    None
}

struct MdFrame {
    tag: &'static str,
    buf: String,
    href: String,
    rows: Vec<Vec<String>>,
    row: Vec<String>,
}

fn md_frame(tag: &'static str) -> MdFrame {
    MdFrame { tag, buf: String::new(), href: String::new(), rows: vec![], row: vec![] }
}

/// End the current line, or the paragraph (`n` = 2), unless at the start already.
fn md_break(buf: &mut String, n: usize) {
    while buf.ends_with(' ') {
        buf.pop();
    }
    if buf.is_empty() {
        return;
    }
    let have = buf.len() - buf.trim_end_matches('\n').len();
    for _ in have..n {
        buf.push('\n');
    }
}

fn md_text(buf: &mut String, text: &str, pre: bool) {
    if pre {
        buf.push_str(text);
        return;
    }
    let at_start = buf.is_empty() || buf.ends_with('\n');
    let mut last_space = at_start || buf.ends_with(' ');
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_space {
                buf.push(' ');
                last_space = true;
            }
        } else {
            // Characters that would start Markdown by accident are escaped.
            if matches!(ch, '*' | '_' | '`' | '[' | ']' | '\\') {
                buf.push('\\');
            }
            buf.push(ch);
            last_space = false;
        }
    }
}

fn md_convert(html: &str, base: &str) -> String {
    const SKIP: &[&str] = &["script", "style", "noscript", "svg", "nav", "footer", "head", "aside", "form", "button", "select", "template", "iframe", "object"];
    let base = reqwest::Url::parse(base).ok();
    let lower = html.to_ascii_lowercase();
    let mut st: Vec<MdFrame> = vec![md_frame("")];
    let mut lists: Vec<(bool, usize)> = vec![];
    let mut pre = 0usize;
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if bytes[i] != b'<' {
            let next = html[i..].find('<').map(|p| i + p).unwrap_or(html.len());
            let text = decode_entities(&html[i..next]);
            let top = st.last_mut().expect("root frame");
            md_text(&mut top.buf, &text, pre > 0);
            i = next;
            continue;
        }
        if lower[i..].starts_with("<!--") {
            i = lower[i..].find("-->").map(|p| i + p + 3).unwrap_or(bytes.len());
            continue;
        }
        let end = match html[i..].find('>') {
            Some(p) => i + p,
            None => break,
        };
        let raw = &html[i + 1..end];
        let closing = raw.starts_with('/');
        let name: String = raw.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        i = end + 1;
        if !closing && let Some(skip) = SKIP.iter().find(|s| **s == name) {
            let close = format!("</{skip}>");
            i = lower[i..].find(&close).map(|p| i + p + close.len()).unwrap_or(bytes.len());
            continue;
        }
        let top = st.last_mut().expect("root frame");
        match (name.as_str(), closing) {
            ("br", _) => {
                if pre > 0 { top.buf.push('\n') } else { md_break(&mut top.buf, 1) }
            }
            ("hr", false) => {
                md_break(&mut top.buf, 2);
                top.buf.push_str("---\n\n");
            }
            ("p" | "div" | "section" | "article" | "main" | "header" | "figure" | "figcaption" | "dl" | "dt" | "dd" | "address" | "details" | "summary", _) => md_break(&mut top.buf, 2),
            (h @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6"), false) => {
                md_break(&mut top.buf, 2);
                let n = h[1..].parse::<usize>().unwrap_or(2);
                top.buf.push_str(&"#".repeat(n));
                top.buf.push(' ');
            }
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => md_break(&mut top.buf, 2),
            (l @ ("ul" | "ol"), false) => {
                md_break(&mut top.buf, if lists.is_empty() { 2 } else { 1 });
                lists.push((l == "ol", 0));
            }
            ("ul" | "ol", true) => {
                lists.pop();
                md_break(&mut top.buf, if lists.is_empty() { 2 } else { 1 });
            }
            ("li", false) => {
                md_break(&mut top.buf, 1);
                let depth = lists.len().max(1);
                top.buf.push_str(&"  ".repeat(depth - 1));
                match lists.last_mut() {
                    Some((true, k)) => {
                        *k += 1;
                        top.buf.push_str(&format!("{k}. "));
                    }
                    _ => top.buf.push_str("- "),
                }
            }
            ("li", true) => md_break(&mut top.buf, 1),
            ("blockquote", false) => st.push(md_frame("blockquote")),
            ("pre", false) => {
                pre += 1;
                st.push(md_frame("pre"));
            }
            ("strong" | "b", false) => st.push(md_frame("strong")),
            ("em" | "i", false) => st.push(md_frame("em")),
            ("code", false) if pre == 0 => st.push(md_frame("code")),
            ("a", false) => {
                let href = attr(raw, "href").unwrap_or_default();
                let href = decode_entities(href.trim());
                let joined = match &base {
                    Some(b) => b.join(&href).ok(),
                    None => reqwest::Url::parse(&href).ok(),
                };
                let mut f = md_frame("a");
                f.href = joined.filter(|u| matches!(u.scheme(), "http" | "https")).map(|u| u.to_string()).unwrap_or_default();
                st.push(f);
            }
            ("table", false) => st.push(md_frame("table")),
            ("td" | "th", false) => st.push(md_frame("cell")),
            ("tr", true) => {
                // A row ends: cells still open are closed first.
                while st.last().is_some_and(|f| f.tag == "cell") {
                    close_frame(&mut st);
                }
                if let Some(t) = st.iter_mut().rev().find(|f| f.tag == "table") {
                    let row = std::mem::take(&mut t.row);
                    if !row.is_empty() {
                        t.rows.push(row);
                    }
                }
            }
            (n @ ("blockquote" | "pre" | "strong" | "b" | "em" | "i" | "code" | "a" | "table" | "td" | "th"), true) => {
                let want = match n {
                    "b" => "strong",
                    "i" => "em",
                    "td" | "th" => "cell",
                    other => other,
                };
                // Close up to the matching frame; a stray closing tag is ignored.
                if st.iter().skip(1).any(|f| f.tag == want) {
                    while let Some(f) = st.last() {
                        let done = f.tag == want;
                        if f.tag == "pre" {
                            pre = pre.saturating_sub(1);
                        }
                        close_frame(&mut st);
                        if done {
                            break;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    while st.len() > 1 {
        close_frame(&mut st);
    }
    let out = st.pop().map(|f| f.buf).unwrap_or_default();
    // Tidy: no trailing spaces, at most one blank line in a row.
    let mut tidy = String::with_capacity(out.len());
    let mut blank = 0;
    for line in out.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !tidy.is_empty() {
            tidy.push_str(if blank > 0 { "\n\n" } else { "\n" });
        }
        blank = 0;
        tidy.push_str(line);
    }
    tidy
}

/// Close the innermost frame, writing what it holds into the one around it.
fn close_frame(st: &mut Vec<MdFrame>) {
    let Some(f) = st.pop() else { return };
    let Some(parent) = st.last_mut() else { return };
    let inner = f.buf.trim().to_string();
    let one_line = || inner.split_whitespace().collect::<Vec<_>>().join(" ");
    match f.tag {
        "strong" | "em" | "code" if inner.is_empty() => {}
        "strong" => md_inline(&mut parent.buf, &format!("**{}**", one_line())),
        "em" => md_inline(&mut parent.buf, &format!("*{}*", one_line())),
        "code" => md_inline(&mut parent.buf, &format!("`{}`", one_line().replace("\\`", "'").replace('`', "'"))),
        "a" => {
            let text = one_line();
            if text.is_empty() {
            } else if f.href.is_empty() {
                md_inline(&mut parent.buf, &text);
            } else {
                md_inline(&mut parent.buf, &format!("[{text}]({})", f.href.replace(' ', "%20").replace(')', "%29")));
            }
        }
        "blockquote" if !inner.is_empty() => {
            md_break(&mut parent.buf, 2);
            for line in inner.lines() {
                parent.buf.push_str(if line.trim().is_empty() { ">" } else { "> " });
                parent.buf.push_str(line.trim_end());
                parent.buf.push('\n');
            }
            parent.buf.push('\n');
        }
        "pre" if !f.buf.trim().is_empty() => {
            md_break(&mut parent.buf, 2);
            parent.buf.push_str("```\n");
            parent.buf.push_str(f.buf.trim_matches('\n'));
            parent.buf.push_str("\n```\n\n");
        }
        "cell" => {
            if let Some(t) = st.iter_mut().rev().find(|x| x.tag == "table") {
                t.row.push(one_line().replace('|', "\\|"));
            }
        }
        "table" => {
            let mut rows = f.rows;
            if !f.row.is_empty() {
                rows.push(f.row);
            }
            let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
            if cols == 0 {
                md_inline(&mut parent.buf, &inner);
                return;
            }
            md_break(&mut parent.buf, 2);
            for (k, r) in rows.iter().enumerate() {
                let cells: Vec<&str> = (0..cols).map(|c| r.get(c).map(String::as_str).unwrap_or("")).collect();
                parent.buf.push_str(&format!("| {} |\n", cells.join(" | ")));
                if k == 0 {
                    parent.buf.push_str(&format!("|{}\n", " --- |".repeat(cols)));
                }
            }
            parent.buf.push('\n');
        }
        _ => md_inline(&mut parent.buf, &inner),
    }
}

/// An inline piece, written as is: the spaces around it are the HTML's own.
fn md_inline(buf: &mut String, s: &str) {
    buf.push_str(s);
}

#[cfg(test)]
mod tests {
    #[test]
    fn sites_are_bare_hosts() {
        use super::{clean_site, is_shortener};
        assert_eq!(clean_site("chinanews.com.cnhttps", "https://www.chinanews.com.cn/a"), "chinanews.com.cn");
        assert_eq!(clean_site("www.BBC.co.uk", ""), "bbc.co.uk");
        assert_eq!(clean_site("https://example.org/news", ""), "example.org");
        assert_eq!(clean_site("", "https://www.reuters.com/world/x"), "reuters.com");
        assert_eq!(clean_site("Reuters", "https://www.reuters.com/world/x"), "reuters.com");
        assert!(is_shortener("t.co") && is_shortener("www.bit.ly") && !is_shortener("reuters.com"));
    }

    #[test]
    fn article_html_becomes_markdown() {
        let html = r#"<html><head><title>T</title><style>p{}</style></head><body><nav><a href="/">Home</a></nav>
<article><h1>Ledger confirms a flaw</h1><p>Ledger said on <b>Tuesday</b> that older apps are
affected, see <a href="/advisory?id=1">the advisory</a> and <a href="javascript:x()">this</a>.</p>
<ul><li>Update to <code>2.6.0</code></li><li>Move funds<ul><li>if exposed</li></ul></li></ul>
<ol><li>One</li><li>Two</li></ol>
<blockquote><p>We fixed it weeks ago.</p></blockquote>
<table><tr><th>Bloc</th><th>Outlet</th></tr><tr><td>Russia</td><td>Kakeru | x</td></tr></table>
<p>snake_case and 2*3 stay text.<br>New line.</p><script>bad()</script></article>
<footer>© Example</footer></body></html>"#;
        let md = html_to_markdown(html, "https://news.example/2026/a.html");
        let want = "# Ledger confirms a flaw\n\nLedger said on **Tuesday** that older apps are affected, see [the advisory](https://news.example/advisory?id=1) and this.\n\n- Update to `2.6.0`\n- Move funds\n  - if exposed\n\n1. One\n2. Two\n\n> We fixed it weeks ago.\n\n| Bloc | Outlet |\n| --- | --- |\n| Russia | Kakeru \\| x |\n\nsnake\\_case and 2\\*3 stay text.\nNew line.";
        assert_eq!(md, want);
        assert!(!md.contains("Home") && !md.contains("Example") && !md.contains("bad"));
        // Without an article element, the whole body; a relative link with no base is dropped.
        assert_eq!(html_to_markdown("<p>A <a href=\"/x\">b</a> <i>c</i></p><p>d</p>", ""), "A b *c*\n\nd");
    }

    #[test]
    fn too_many_requests_backs_off() {
        assert_eq!([1, 2, 3, 4, 5, 9].map(super::rest_mins), [2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn agreement_first() {
        use super::{Hit, agree, interleave};
        let h = |title: &str, url: &str, b: &str| Hit { title: title.into(), url: url.into(), backend: b.into(), ..Default::default() };
        let a = vec![h("Ledger patches a wallet flaw found by researchers", "https://x.example/a", "gdelt"), h("Unrelated story about trade talks", "https://y.example/b", "gdelt")];
        let b = vec![
            h("Rain in Tokyo again for the fifth day", "https://z.example/c", "googlenews"),
            h("Ledger patches a wallet flaw found by researchers - Example", "https://news.google.com/rss/articles/1", "googlenews"),
        ];
        let c = vec![h("Something else entirely happening today", "https://x.example/a/", "local")];
        let out = agree(vec![a.clone(), b.clone(), c.clone()], 10);
        assert_eq!(out[0].url, "https://x.example/a", "found by three options, by link and by headline");
        assert_eq!(out.len(), 3);
        assert_eq!(interleave(vec![a, b, c], 10).len(), 5);
    }


    #[test]
    fn addresses_worth_trying() {
        let a = |s: &str| -> Vec<SocketAddr> { s.split(' ').map(|x| SocketAddr::new(x.parse().unwrap(), 0)).collect() };
        let all = a("2606:4700::1 2606:4700::2 2606:4700::3 104.16.0.1 104.16.0.2 104.16.0.3");
        assert_eq!(usable(all.iter().copied(), false).unwrap(), a("104.16.0.1 104.16.0.2"));
        assert_eq!(usable(all.iter().copied(), true).unwrap(), a("2606:4700::1 2606:4700::2 104.16.0.1 104.16.0.2"));
        assert!(usable(a("2606:4700::1").into_iter(), false).unwrap_err().contains("no IPv6"));
        assert!(usable(a("10.0.0.1 ::1").into_iter(), true).unwrap_err().contains("private"));
    }

    #[test]
    fn error_chain_names_the_cause() {
        let inner = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset by peer");
        #[derive(Debug)]
        struct Outer(std::io::Error);
        impl std::fmt::Display for Outer {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("error sending request")
            }
        }
        impl std::error::Error for Outer {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        assert_eq!(error_chain(&Outer(inner)), "error sending request: connection reset by peer");
    }
    use super::*;

    #[test]
    fn gdelt_json() {
        let j = "{\"articles\": [ { \"url\": \"https://a.example/x\", \"title\": \"Bank\u{1}rates\", \"seendate\": \"20261215T043000Z\", \"domain\": \"a.example\", \"language\": \"Chinese\", \"sourcecountry\": \"China\" }] }";
        let h = parse_gdelt(j, 5).unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].country, "China");
        assert_eq!(h[0].title, "Bankrates");
        assert!(parse_gdelt("{}", 5).unwrap().is_empty());
        assert!(parse_gdelt("", 5).unwrap().is_empty());
        assert!(parse_gdelt("Please limit requests to one every 5 seconds", 5).unwrap_err().starts_with("Please limit"));
    }

    #[test]
    fn entities_near_multibyte_text() {
        // An '&' with a multi-byte character across byte 12 used to panic
        // (seen in production on a French page).
        assert_eq!(decode_entities("&amp ça français"), "&amp ça français");
        assert_eq!(decode_entities("a & façonnée ç"), "a & façonnée ç");
        assert_eq!(decode_entities("&eacute;té &amp; ç"), "&eacute;té & ç");
        assert_eq!(decode_entities("日本&語の記事です&#233;"), "日本&語の記事です\u{e9}");
        assert_eq!(html_to_text("<p>Le & ça, très bien</p>"), "Le & ça, très bien");
    }

    #[test]
    fn html_text() {
        let t = html_to_text(
            "<html><head><title>x</title></head><body><script>var a=1</script><p>Hello&nbsp;<b>world</b> &#233;</p>\n<style>p{}</style>ok</body>",
        );
        assert_eq!(t, "Hello world é ok");
    }

    #[test]
    fn page_metadata() {
        let p = parse_page(
            "https://www.example.org/a",
            r#"<html lang="fr-FR"><head><meta property="og:title" content="Le titre &amp; plus"><meta name="description" content="Résumé"><meta property="og:site_name" content="Exemple"></head><body>Texte</body></html>"#,
            100,
        );
        assert_eq!(p.title, "Le titre & plus");
        assert_eq!(p.site, "Exemple");
        assert_eq!(p.description, "Résumé");
        assert_eq!(p.lang, "fr");
        assert_eq!(p.text, "Texte");
    }

    #[test]
    fn private_targets() {
        assert!(!is_public(&"192.168.8.1".parse().unwrap()));
        assert!(!is_public(&"10.43.0.1".parse().unwrap()));
        assert!(!is_public(&"100.100.1.1".parse().unwrap()));
        assert!(!is_public(&"::ffff:127.0.0.1".parse().unwrap()));
        assert!(is_public(&"1.1.1.1".parse().unwrap()));
        assert!(public_url("http://billing.billing.svc.cluster.local:8081/").is_err());
        assert!(public_url("http://127.0.0.1/").is_err());
        assert!(public_url("file:///etc/passwd").is_err());
        assert!(public_url("http://intranet/").is_err());
        assert!(public_url("https://www.reuters.com/world/").is_ok());
    }

    #[test]
    fn seen_dates_in_every_form() {
        let want = Some(1_797_321_717); // 2026-12-15T08:01:57Z
        assert_eq!(seen_secs("20261215T080157Z"), want);
        assert_eq!(seen_secs("2026-12-15T08:01:57Z"), want);
        assert_eq!(seen_secs("2026-12-15T17:01:57+09:00"), want);
        assert_eq!(seen_secs("Tue, 15 Dec 2026 08:01:57 GMT"), want);
        assert_eq!(seen_secs("1797321717"), want);
        for bad in ["", "  ", "yesterday", "0", "2026-13-40"] {
            assert_eq!(seen_secs(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn gdelt_helpers() {
        assert_eq!(gdelt_country("United States"), "unitedstates");
        assert_eq!(gdelt_country("UK"), "unitedkingdom");
        assert_eq!(gdelt_country("Iran"), "iran");
        assert_eq!(gdelt_terms("Ledger: wallet \"vulnerability\" (2026)"), "Ledger wallet vulnerability 2026");
        assert_eq!(domain("https://www.lemonde.fr/x"), "lemonde.fr");
    }
}
