//! More places to find coverage, beside GDELT, SearXNG and Brave (search.rs):
//!
//! * local: the index of about 1,500 outlets' feeds (index.rs). No key.
//! * googlenews: Google News RSS search, per country and language edition.
//!   No key; Google links go through news.google.com, so the outlet's own site
//!   comes from the item's `<source url>`.
//! * newsmcp: NewsMCP's free event feed (newsmcp.io). No key and no keyword
//!   search: recent events are fetched by region and matched here.
//! * eventregistry: Event Registry / NewsAPI.ai (EVENTREGISTRY_API_KEY).
//! * newscatcher: NewsCatcher v3 (NEWSCATCHER_API_KEY).
//! * perigon: Perigon (PERIGON_API_KEY).
//! * gdeltcloud: gdeltcloud.com events (GDELTCLOUD_API_KEY). It finds events,
//!   not articles: each hit is one of an event's top articles, with the event's
//!   summary. Its country filter is where an event happened, not the outlet's
//!   country, so a country query asks in that country's language and keeps the
//!   articles whose site is not plainly from elsewhere.
//! * bluesky: Bluesky's public post search (api.bsky.app). No key.
//! * mastodon: a Mastodon server's public hashtag timelines, or its full-text
//!   search with MASTODON_TOKEN. No key needed.
//!
//! Social posts have no outlet country. A post counts for a country only when
//! its author's handle or server is a domain of that country, so the rival
//! cross-check is not filled with posts from anywhere.

use crate::crawl::index;
use crate::crawl::search::{Hit, Query, Search, clip, domain};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Groups back to query text: `a (b OR "c d")`.
pub fn groups_to_query(groups: &[Vec<String>]) -> String {
    groups
        .iter()
        .map(|g| {
            let terms: Vec<String> = g.iter().map(|t| if t.contains(' ') { format!("\"{t}\"") } else { t.clone() }).collect();
            if terms.len() == 1 { terms[0].clone() } else { format!("({})", terms.join(" OR ")) }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Boolean text for APIs that take AND / OR: `a AND (b OR "c d")`.
pub fn boolean_query(groups: &[Vec<String>]) -> String {
    groups_to_query(groups).split(' ').collect::<Vec<_>>().join(" ").replace(") (", ") AND (").pipe(|s| {
        // Join top-level groups with AND; groups_to_query separates them by one space
        // outside parentheses and quotes.
        let mut out = String::new();
        let (mut depth, mut quoted) = (0, false);
        for c in s.chars() {
            match c {
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => depth -= 1,
                _ => {}
            }
            if c == ' ' && depth == 0 && !quoted {
                out.push_str(" AND ");
            } else {
                out.push(c);
            }
        }
        out.replace(" AND AND ", " AND ")
    })
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl Pipe for String {}

/// Whether text matches enough keyword groups: every group when there are two or
/// fewer, else at least two. Terms match as substrings, case-insensitively.
pub fn matches_groups(text: &str, groups: &[Vec<String>]) -> bool {
    if groups.is_empty() {
        return true;
    }
    let t = text.to_lowercase();
    let hit = groups.iter().filter(|g| g.iter().any(|w| t.contains(w.as_str()))).count();
    hit >= groups.len().min(2)
}

/// Unix seconds → GDELT's "20261215T080157Z", the form the rest of the code shows.
pub fn gdelt_time(t: i64) -> String {
    let (y, m, d) = crate::util::civil_from_days(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", s / 3600, s % 3600 / 60, s % 60)
}

fn iso3(l: &str) -> Option<&'static str> {
    Some(match l {
        "en" => "eng",
        "fr" => "fra",
        "ja" => "jpn",
        "zh" => "zho",
        "pt" => "por",
        "ar" => "ara",
        "hi" => "hin",
        "es" => "spa",
        "de" => "deu",
        "ru" => "rus",
        "ko" => "kor",
        "it" => "ita",
        "tr" => "tur",
        "he" => "heb",
        "fa" => "fas",
        "bn" => "ben",
        "ta" => "tam",
        "ur" => "urd",
        "id" => "ind",
        "vi" => "vie",
        "uk" => "ukr",
        "pl" => "pol",
        "nl" => "nld",
        _ => return None,
    })
}

fn iso1(l3: &str) -> String {
    ["en", "fr", "ja", "zh", "pt", "ar", "hi", "es", "de", "ru", "ko", "it", "tr", "he", "fa", "bn", "ta", "ur", "id", "vi", "uk", "pl", "nl"]
        .iter()
        .find(|c| iso3(c) == Some(l3))
        .map(|c| c.to_string())
        .unwrap_or_else(|| l3.to_string())
}

fn country_name(c: &str) -> String {
    index::title_case(&crate::crawl::rivals::canon(c))
}

fn host_country(site: &str) -> String {
    let c = index::country_of_host(site);
    if c.is_empty() { String::new() } else { index::title_case(&c) }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

impl Search {
    /// The words to send a word-matching backend: the native keywords if any.
    fn words(q: &Query) -> String {
        q.native.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| q.q.clone())
    }

    pub(crate) async fn local(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let Some(db) = &self.db else { return Ok(vec![]) };
        let country = q.country.clone().unwrap_or_default();
        let lang = if q.country.is_some() { String::new() } else { q.lang.clone().unwrap_or_default() };
        let span = if q.span.is_empty() { "1w" } else { q.span.as_str() };
        let mut items = index::search(db, &Self::words(q), &country, &lang, span, n).await?;
        // A country's own press also writes in English: add those when the
        // native keywords found little.
        if q.native.is_some() && items.len() < n.div_ceil(2) && !country.is_empty() {
            for it in index::search(db, &q.q, &country, "", span, n).await? {
                if !items.iter().any(|x| x.url == it.url) {
                    items.push(it);
                }
            }
        }
        Ok(items
            .into_iter()
            .take(n)
            .map(|it| Hit {
                title: it.title,
                snippet: it.summary,
                backend: "local".into(),
                country: if it.country.is_empty() { String::new() } else { index::title_case(&it.country) },
                lang: it.lang,
                seen: gdelt_time(it.published),
                site: domain(&it.url),
                url: it.url,
            })
            .collect())
    }

    /// Google News RSS: the country's edition (or the language's), the keywords
    /// in that language, `when:` for the time span.
    pub(crate) async fn googlenews(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let edition = match &q.country {
            Some(c) => {
                let Some(ct) = index::country(c) else {
                    return Ok(vec![]);
                };
                let want = q.lang.clone().or_else(|| ct.langs.first().cloned()).unwrap_or_default();
                match ct.editions.iter().find(|e| index::edition_lang(e) == want).or(ct.editions.first()) {
                    Some(e) => e.clone(),
                    // No edition for that country: Google News in English, naming it.
                    None => return self.googlenews_at("US:en", &format!("{} {}", q.q, country_name(c)), q, n).await,
                }
            }
            None => index::edition_for_lang(q.lang.as_deref().unwrap_or("en")).unwrap_or_else(|| "US:en".into()),
        };
        self.googlenews_at(&edition, &Self::words(q), q, n).await
    }

    async fn googlenews_at(&self, edition: &str, words: &str, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let days = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 86_400).max(1);
        let text = format!("{} when:{days}d", words.trim());
        let (hl, gl, ceid) = index::edition_params(edition);
        let url = reqwest::Url::parse_with_params("https://news.google.com/rss/search", &[("q", text.as_str()), ("hl", &hl), ("gl", &gl), ("ceid", &ceid)])
            .map_err(|e| e.to_string())?;
        let body = self.rss(url.as_str()).await?;
        let lang = index::edition_lang(edition);
        Ok(parse_googlenews(&body, &lang, n))
    }

    /// Google News's top stories in one edition: edition candidates.
    pub async fn googlenews_top(&self, edition: &str, n: usize) -> Result<Vec<Hit>, String> {
        let (hl, gl, ceid) = index::edition_params(edition);
        let url = reqwest::Url::parse_with_params("https://news.google.com/rss", &[("hl", hl.as_str()), ("gl", &gl), ("ceid", &ceid)]).map_err(|e| e.to_string())?;
        self.rss(url.as_str()).await.map(|b| parse_googlenews(&b, &index::edition_lang(edition), n))
    }

    /// Google News RSS, through the polite layer: one request at a time with a
    /// random pause, answers kept, "changed since?" asked, Retry-After and
    /// growing pauses after a 429 (settings on the admin page, lane google-news).
    async fn rss(&self, url: &str) -> Result<String, String> {
        let u = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
        let f = self.polite.get(&self.http, u, 3_000_000, crate::crawl::polite::ACCEPT_RSS, crate::crawl::polite::Kind::Feed).await?;
        Ok((*f.body).clone())
    }

    /// NewsMCP: events of the last hours (by region when a country is asked for),
    /// kept when their summary or headlines match the keywords. Cached 10 minutes.
    pub(crate) async fn newsmcp(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let hours = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 3_600).clamp(1, 168);
        let geo = q.country.as_deref().map(|c| crate::crawl::rivals::canon(c).replace(' ', "-")).unwrap_or_default();
        let events = match self.newsmcp_events(hours, &geo, "-last_seen_at").await {
            Ok(v) => v,
            // An unknown region name: all regions, filtered by the outlets' countries below.
            Err(_) if !geo.is_empty() => self.newsmcp_events(hours, "", "-last_seen_at").await?,
            Err(e) => return Err(e),
        };
        let groups = index::parse_query(&q.q);
        let native = q.native.as_deref().map(index::parse_query).unwrap_or_default();
        let want_country = q.country.as_deref().map(crate::crawl::rivals::canon);
        let mut out = vec![];
        for ev in events["events"].as_array().into_iter().flatten() {
            let summary = s(&ev["summary"]);
            let entries = ev["entries"].as_array().cloned().unwrap_or_default();
            let all = format!("{summary} {}", entries.iter().map(|e| s(&e["title"])).collect::<Vec<_>>().join(" "));
            if !(matches_groups(&all, &groups) || (!native.is_empty() && matches_groups(&all, &native))) {
                continue;
            }
            for e in entries {
                let url = s(&e["url"]);
                if !url.starts_with("http") {
                    continue;
                }
                let site = if s(&e["domain"]).is_empty() { domain(&url) } else { s(&e["domain"]) };
                let c = index::country_of_host(&site);
                if let Some(w) = &want_country
                    && !c.is_empty()
                    && &c != w
                    && geo.is_empty()
                {
                    continue;
                }
                out.push(Hit {
                    title: clip(&s(&e["title"]), 220),
                    url,
                    snippet: clip(&summary, 500),
                    backend: "newsmcp".into(),
                    country: if c.is_empty() { String::new() } else { index::title_case(&c) },
                    lang: String::new(),
                    seen: s(&e["published_at"]),
                    site,
                });
                if out.len() >= n {
                    return Ok(out);
                }
            }
        }
        Ok(out)
    }

    /// The day's most widely covered events: edition candidates. The title is the
    /// first outlet's headline; the snippet is NewsMCP's summary.
    pub async fn newsmcp_top(&self, n: usize) -> Result<Vec<Hit>, String> {
        let v = self.newsmcp_events(24, "", "-sources_count").await?;
        Ok(v["events"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|ev| {
                let e = ev["entries"].as_array()?.iter().find(|e| s(&e["url"]).starts_with("http"))?;
                let site = s(&e["domain"]);
                Some(Hit {
                    title: clip(&s(&e["title"]), 220),
                    url: s(&e["url"]),
                    snippet: clip(&s(&ev["summary"]), 300),
                    backend: "newsmcp".into(),
                    country: host_country(&site),
                    seen: s(&e["published_at"]),
                    site,
                    ..Default::default()
                })
            })
            .take(n)
            .collect())
    }

    pub async fn newsmcp_events(&self, hours: i64, geo: &str, order: &str) -> Result<Value, String> {
        let key = format!("{hours}:{geo}:{order}");
        if let Some((at, v)) = self.mcp_cache.lock().await.get(&key)
            && at.elapsed() < Duration::from_secs(600)
        {
            return Ok(v.clone());
        }
        let h = hours.to_string();
        let mut params = vec![("hours", h.as_str()), ("per_page", "50"), ("order_by", order)];
        if !geo.is_empty() {
            params.push(("geo", geo));
        }
        let r = crate::qlog::send("newsmcp", "", self.http.get("https://newsmcp.io/v1/news/").query(&params)).await.map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            return Err(format!("HTTP {}", st.as_u16()));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        self.mcp_cache.lock().await.insert(key, (Instant::now(), v.clone()));
        Ok(v)
    }

    pub(crate) async fn eventregistry(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        // One OR group, or the first word of each group ANDed.
        let (keywords, oper): (Vec<String>, &str) = if groups.len() == 1 {
            (groups[0].clone(), "or")
        } else {
            (groups.iter().take(5).map(|g| g[0].clone()).collect(), "and")
        };
        let days = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 86_400).clamp(1, 31);
        let mut body = json!({
            "action": "getArticles",
            "keyword": keywords,
            "keywordOper": oper,
            "articlesCount": n.clamp(1, 100),
            "articlesSortBy": "rel",
            "resultType": "articles",
            "dataType": ["news"],
            "isDuplicateFilter": "skipDuplicates",
            "forceMaxDataTimeWindow": if days <= 7 { 7 } else { 31 },
            "articleBodyLen": 300,
            "apiKey": self.er_key.as_deref().unwrap_or_default(),
        });
        if let Some(l) = q.lang.as_deref().and_then(iso3).filter(|_| q.country.is_none()) {
            body["lang"] = json!(l);
        }
        if let Some(c) = &q.country {
            body["sourceLocationUri"] = json!(format!("http://en.wikipedia.org/wiki/{}", country_name(c).replace(' ', "_")));
        }
        let detail = format!("keywords {}", body["keyword"]);
        let r = crate::qlog::send("eventregistry", &detail, self.http.post("https://eventregistry.org/api/v1/article/getArticles").json(&body)).await.map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        let v: Value = r.json().await.map_err(|e| format!("HTTP {}: {e}", st.as_u16()))?;
        if !st.is_success() || v["error"].is_string() {
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&s(&v["error"]), 160)));
        }
        Ok(v["articles"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| s(&a["url"]).starts_with("http"))
            .take(n)
            .map(|a| {
                let site = if s(&a["source"]["uri"]).is_empty() { domain(&s(&a["url"])) } else { s(&a["source"]["uri"]) };
                Hit {
                    title: clip(&s(&a["title"]), 220),
                    url: s(&a["url"]),
                    snippet: clip(&s(&a["body"]), 300),
                    backend: "eventregistry".into(),
                    // A known outlet's own country first; Event Registry's source-location
                    // filter is only the fallback.
                    country: Some(host_country(&site)).filter(|c| !c.is_empty()).or_else(|| q.country.as_deref().map(country_name)).unwrap_or_default(),
                    lang: iso1(&s(&a["lang"])),
                    seen: s(&a["dateTime"]),
                    site,
                }
            })
            .collect())
    }

    pub(crate) async fn newscatcher(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        let days = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 86_400).clamp(1, 30);
        let text = boolean_query(&groups);
        let from = format!("{days} days ago");
        let size = n.clamp(1, 100).to_string();
        let mut params = vec![("q", text.as_str()), ("from_", from.as_str()), ("page_size", size.as_str()), ("sort_by", "relevancy")];
        let iso = q.country.as_deref().and_then(index::country).map(|c| c.iso2.clone()).unwrap_or_default();
        if !iso.is_empty() {
            params.push(("countries", iso.as_str()));
        }
        let lang = q.lang.clone().filter(|_| q.country.is_none()).unwrap_or_default();
        if !lang.is_empty() {
            params.push(("lang", lang.as_str()));
        }
        let r = crate::qlog::send(
            "newscatcher",
            "",
            self.http
                .get("https://v3-api.newscatcherapi.com/api/search")
                .query(&params)
                .header("x-api-token", self.nc_key.as_deref().unwrap_or_default()),
        )
            .await
            .map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            let t = r.text().await.unwrap_or_default();
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        Ok(v["articles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| s(&a["link"]).starts_with("http"))
            .take(n)
            .map(|a| {
                let site = if s(&a["domain_url"]).is_empty() { domain(&s(&a["link"])) } else { s(&a["domain_url"]) };
                let c = index::country(&s(&a["country"])).map(|c| index::title_case(&c.name)).unwrap_or_else(|| host_country(&site));
                Hit {
                    title: clip(&s(&a["title"]), 220),
                    url: s(&a["link"]),
                    snippet: clip(&s(&a["description"]), 400),
                    backend: "newscatcher".into(),
                    country: c,
                    lang: s(&a["language"]),
                    seen: s(&a["published_date"]),
                    site,
                }
            })
            .collect())
    }

    pub(crate) async fn gdeltcloud(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let words: Vec<String> = index::parse_query(&Self::words(q)).into_iter().filter_map(|g| g.into_iter().next()).collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let days = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 86_400).clamp(1, 30).to_string();
        let limit = n.clamp(1, 50).to_string();
        let country = q.country.as_deref().and_then(index::country);
        let lang = q.lang.clone().or_else(|| country.and_then(|c| c.langs.first().cloned())).unwrap_or_default();
        let search = words.join(" ");
        let mut params = vec![("search", search.as_str()), ("days", days.as_str()), ("limit", limit.as_str())];
        if !lang.is_empty() {
            params.push(("languages", lang.as_str()));
        }
        let r = crate::qlog::send(
            "gdeltcloud",
            "",
            self.http
                .get("https://gdeltcloud.com/api/v2/events")
                .query(&params)
                .bearer_auth(self.gc_key.as_deref().unwrap_or_default()),
        )
            .await
            .map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            let t = r.text().await.unwrap_or_default();
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        let want = country.map(|c| c.name.clone());
        Ok(parse_gdeltcloud(&v, want.as_deref(), &lang, n))
    }

    /// Currents API (currentsapi.services): keyword search over recent news in
    /// many languages. Its country filter is loose, so each article's country
    /// comes from its site, and other countries' articles are dropped.
    pub(crate) async fn currents(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let words: Vec<String> = index::parse_query(&Self::words(q)).into_iter().filter_map(|g| g.into_iter().next()).collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let span = index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }).clamp(86_400, 30 * 86_400);
        let since = {
            let t = crate::now() - span;
            let (y, m, d) = crate::util::civil_from_days(t.div_euclid(86_400));
            format!("{y:04}-{m:02}-{d:02}T00:00:00+00:00")
        };
        let country = q.country.as_deref().and_then(index::country);
        let lang = q.lang.clone().or_else(|| country.and_then(|c| c.langs.first().cloned())).unwrap_or_default();
        let keywords = words.join(" ");
        let size = (n * 2).clamp(5, 100).to_string();
        let mut params = vec![("keywords", keywords.as_str()), ("start_date", since.as_str()), ("page_size", size.as_str())];
        if !lang.is_empty() {
            params.push(("language", lang.as_str()));
        }
        let iso = country.map(|c| c.iso2.to_ascii_uppercase()).unwrap_or_default();
        if !iso.is_empty() {
            params.push(("country", iso.as_str()));
        }
        let r = crate::qlog::send(
            "currents",
            "",
            self.http
                .get("https://api.currentsapi.services/v1/search")
                .query(&params)
                .header("authorization", self.cur_key.as_deref().unwrap_or_default()),
        )
        .await
        .map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            let t = r.text().await.unwrap_or_default();
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        if v["status"].as_str().is_some_and(|x| x != "ok") {
            return Err(clip(&s(&v["msg"]).to_string(), 160));
        }
        let want = country.map(|c| c.name.clone());
        Ok(parse_currents(&v, want.as_deref(), n))
    }

    /// Bluesky's public post search: one term from each of the first keyword
    /// groups (it has no OR), most engaging first, within the span.
    pub(crate) async fn bluesky(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        let text = groups.iter().take(4).filter_map(|g| g.first()).map(|t| if t.contains(' ') { format!("\"{t}\"") } else { t.clone() }).collect::<Vec<_>>().join(" ");
        let since = iso_day(crate::now() - index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }));
        let size = (n * 3).clamp(10, 100).to_string();
        let mut params = vec![("q", text.as_str()), ("sort", "top"), ("since", since.as_str()), ("limit", size.as_str())];
        let lang = q.lang.clone().or_else(|| q.country.as_deref().and_then(index::country).and_then(|c| c.langs.first().cloned())).unwrap_or_default();
        if !lang.is_empty() {
            params.push(("lang", lang.as_str()));
        }
        let r = crate::qlog::send("bluesky", "", self.http.get("https://api.bsky.app/xrpc/app.bsky.feed.searchPosts").query(&params))
            .await
            .map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            let t = r.text().await.unwrap_or_default();
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        let want = q.country.as_deref().and_then(index::country).map(|c| c.name.clone());
        Ok(parse_bluesky(&v, &groups, want.as_deref(), n))
    }

    /// Mastodon: full-text search with a token, else the hashtag timelines of
    /// the first keywords, kept when they match the keywords and the span.
    pub(crate) async fn mastodon(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        let base = self.masto_url.clone();
        let mut statuses: Vec<Value> = vec![];
        if let Some(token) = &self.masto_token {
            let text = groups.iter().take(4).filter_map(|g| g.first()).cloned().collect::<Vec<_>>().join(" ");
            let r = crate::qlog::send(
                "mastodon",
                "",
                self.http.get(format!("{base}/api/v2/search")).query(&[("q", text.as_str()), ("type", "statuses"), ("limit", "40"), ("resolve", "false")]).bearer_auth(token),
            )
            .await
            .map_err(|e| crate::crawl::search::error_chain(&e))?;
            let st = r.status();
            if !st.is_success() {
                let t = r.text().await.unwrap_or_default();
                return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
            }
            let v: Value = r.json().await.map_err(|e| e.to_string())?;
            statuses.extend(v["statuses"].as_array().cloned().unwrap_or_default());
        } else {
            for tag in hashtags(&groups).into_iter().take(2) {
                let r = crate::qlog::send("mastodon", "", self.http.get(format!("{base}/api/v1/timelines/tag/{tag}")).query(&[("limit", "40")]))
                    .await
                    .map_err(|e| crate::crawl::search::error_chain(&e))?;
                let st = r.status();
                if !st.is_success() {
                    let t = r.text().await.unwrap_or_default();
                    return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
                }
                let v: Value = r.json().await.map_err(|e| e.to_string())?;
                statuses.extend(v.as_array().cloned().unwrap_or_default());
            }
        }
        let since = crate::now() - index::span_secs(if q.span.is_empty() { "1w" } else { &q.span });
        let want = q.country.as_deref().and_then(index::country).map(|c| c.name.clone());
        Ok(parse_mastodon(&statuses, &groups, want.as_deref(), since, n))
    }

    pub(crate) async fn perigon(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        let now = crate::now();
        let since = now - index::span_secs(if q.span.is_empty() { "1w" } else { &q.span });
        let (y, m, d) = crate::util::civil_from_days(since.div_euclid(86_400));
        let from = format!("{y:04}-{m:02}-{d:02}");
        let text = boolean_query(&groups);
        let size = n.clamp(1, 100).to_string();
        let mut params = vec![
            ("q", text.as_str()),
            ("from", from.as_str()),
            ("size", size.as_str()),
            ("sortBy", "relevance"),
            ("showReprints", "false"),
            ("apiKey", self.pg_key.as_deref().unwrap_or_default()),
        ];
        let iso = q.country.as_deref().and_then(index::country).map(|c| c.iso2.to_ascii_lowercase()).unwrap_or_default();
        if !iso.is_empty() {
            params.push(("country", iso.as_str()));
        }
        let lang = q.lang.clone().filter(|_| q.country.is_none()).unwrap_or_default();
        if !lang.is_empty() {
            params.push(("language", lang.as_str()));
        }
        let r = crate::qlog::send("perigon", "", self.http.get("https://api.perigon.io/v1/articles/all").query(&params)).await.map_err(|e| crate::crawl::search::error_chain(&e))?;
        let st = r.status();
        if !st.is_success() {
            let t = r.text().await.unwrap_or_default();
            return Err(format!("HTTP {}: {}", st.as_u16(), clip(&t, 160)));
        }
        let v: Value = r.json().await.map_err(|e| e.to_string())?;
        Ok(v["articles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| s(&a["url"]).starts_with("http"))
            .take(n)
            .map(|a| {
                let site = if s(&a["source"]["domain"]).is_empty() { domain(&s(&a["url"])) } else { s(&a["source"]["domain"]) };
                let c = index::country(&s(&a["country"])).map(|c| index::title_case(&c.name)).unwrap_or_else(|| host_country(&site));
                let about = if s(&a["description"]).is_empty() { s(&a["summary"]) } else { s(&a["description"]) };
                Hit {
                    title: clip(&s(&a["title"]), 220),
                    url: s(&a["url"]),
                    snippet: clip(&about, 400),
                    backend: "perigon".into(),
                    country: c,
                    lang: s(&a["language"]),
                    seen: s(&a["pubDate"]),
                    site,
                }
            })
            .collect())
    }
}

/// Unix seconds → "2026-12-16T00:00:00Z", the start of that day.
fn iso_day(t: i64) -> String {
    let (y, m, d) = crate::util::civil_from_days(t.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}T00:00:00Z")
}

/// Hashtags to read for the keywords: one word per group, letters and digits only.
pub fn hashtags(groups: &[Vec<String>]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for g in groups {
        if let Some(tag) = g.iter().map(|t| t.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()).find(|t| t.chars().count() >= 3)
            && !out.contains(&tag)
        {
            out.push(tag);
        }
    }
    out
}

/// A social post as a hit: its first line as the title, the post's text (and
/// the link card it shares) as the snippet, the author as the site.
fn post_hit(backend: &str, url: String, text: &str, card: &str, author_site: &str, lang: &str, created: &str) -> Hit {
    let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let snippet = if card.is_empty() { text.to_string() } else { format!("{text}\n\n{card}") };
    Hit {
        title: clip(first, 200),
        url,
        snippet: clip(&snippet, 600),
        backend: backend.into(),
        country: host_country(author_site),
        lang: lang.to_string(),
        seen: crate::editorial::signals::parse_time(created).map(gdelt_time).unwrap_or_default(),
        site: author_site.to_string(),
    }
}

/// Whether a post counts for `country`: only when its author's domain is from there.
fn post_in_country(site: &str, country: Option<&str>) -> bool {
    country.is_none_or(|c| index::country_of_host(site) == c)
}

pub fn parse_bluesky(v: &Value, groups: &[Vec<String>], country: Option<&str>, n: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    for p in v["posts"].as_array().into_iter().flatten() {
        let text = s(&p["record"]["text"]);
        let handle = s(&p["author"]["handle"]);
        let rkey = s(&p["uri"]).rsplit('/').next().unwrap_or("").to_string();
        if handle.is_empty() || rkey.is_empty() {
            continue;
        }
        let ext = &p["embed"]["external"];
        let card = [s(&ext["title"]), s(&ext["description"]), s(&ext["uri"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        if text.chars().count() + card.chars().count() < 40 || !matches_groups(&format!("{text} {card}"), groups) {
            continue;
        }
        // A handle that is a domain names its owner (nytimes.com); others are bsky.social.
        let site = if handle.ends_with(".bsky.social") { "bsky.app".to_string() } else { handle.clone() };
        if !post_in_country(&site, country) {
            continue;
        }
        let url = format!("https://bsky.app/profile/{handle}/post/{rkey}");
        let lang = p["record"]["langs"][0].as_str().unwrap_or("").to_string();
        out.push(post_hit("bluesky", url, &text, &card, &site, &lang, &s(&p["record"]["createdAt"])));
        if out.len() >= n {
            break;
        }
    }
    out
}

pub fn parse_mastodon(statuses: &[Value], groups: &[Vec<String>], country: Option<&str>, since: i64, n: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    for st in statuses {
        // A boost stands for the post it shares.
        let p = if st["reblog"].is_object() { &st["reblog"] } else { st };
        let url = [s(&p["url"]), s(&p["uri"])].into_iter().find(|u| u.starts_with("https://")).unwrap_or_default();
        if url.is_empty() || out.iter().any(|h| h.url == url) || p["visibility"].as_str().is_some_and(|v| v != "public") {
            continue;
        }
        let created = s(&p["created_at"]);
        if crate::editorial::signals::parse_time(&created).is_some_and(|t| t < since) {
            continue;
        }
        let text = crate::crawl::search::html_to_markdown(&s(&p["content"]), &url);
        let card = [s(&p["card"]["title"]), s(&p["card"]["url"])].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
        if text.chars().count() + card.chars().count() < 40 || !matches_groups(&format!("{text} {card}"), groups) {
            continue;
        }
        let site = domain(&s(&p["account"]["url"]));
        if !post_in_country(&site, country) {
            continue;
        }
        out.push(post_hit("mastodon", url, &text, &card, &site, &s(&p["language"]), &created));
        if out.len() >= n {
            break;
        }
    }
    out.sort_by_key(|h| std::cmp::Reverse(h.seen.clone()));
    out
}

/// Google News items: " - Outlet" taken off the title, the outlet's site from
/// `<source url>`, its country from the asked country or the site's domain.
/// Each event's top articles as hits, best events first, one link once. With
/// `country`, articles whose site is plainly from another country are left out.
pub fn parse_currents(v: &Value, country: Option<&str>, n: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    for a in v["news"].as_array().into_iter().flatten() {
        let url = s(&a["url"]);
        if !url.starts_with("http") || out.iter().any(|h| h.url == url) {
            continue;
        }
        let site = domain(&url);
        let host = index::country_of_host(&site);
        if let Some(c) = country
            && host != c
        {
            continue;
        }
        let published = s(&a["published"]);
        out.push(Hit {
            title: clip(&s(&a["title"]), 220),
            url,
            snippet: clip(&s(&a["description"]), 400),
            backend: "currents".into(),
            country: if host.is_empty() { String::new() } else { index::title_case(&host) },
            lang: s(&a["language"]),
            seen: crate::editorial::signals::parse_time(&published).map(gdelt_time).unwrap_or_default(),
            site,
        });
        if out.len() >= n {
            break;
        }
    }
    out
}

pub fn parse_gdeltcloud(v: &Value, country: Option<&str>, lang: &str, n: usize) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    for e in v["data"].as_array().into_iter().flatten() {
        let seen = index::parse_date(&s(&e["observed_at"])).or_else(|| index::parse_date(&s(&e["event_date"]))).map(gdelt_time).unwrap_or_default();
        let elang = if lang.is_empty() { s(&e["top_language"]) } else { lang.to_string() };
        for a in e["top_articles"].as_array().into_iter().flatten() {
            let url = s(&a["url"]);
            if !url.starts_with("http") || out.iter().any(|h| h.url == url) {
                continue;
            }
            let site = if s(&a["domain"]).is_empty() { domain(&url) } else { s(&a["domain"]) };
            let host = index::country_of_host(&site);
            if let Some(c) = country
                && !host.is_empty()
                && host != c
            {
                continue;
            }
            // Article titles come cut at 60 characters; the event's own title is whole.
            let t = s(&a["title"]);
            let title = if t.chars().count() >= 60 || t.is_empty() { s(&e["title"]) } else { t };
            out.push(Hit {
                title: clip(&title, 220),
                url,
                snippet: clip(&s(&e["summary"]), 400),
                backend: "gdeltcloud".into(),
                country: if host.is_empty() { String::new() } else { index::title_case(&host) },
                lang: elang.clone(),
                seen: seen.clone(),
                site,
            });
            if out.len() >= n {
                return out;
            }
        }
    }
    out
}

pub fn parse_googlenews(xml: &str, lang: &str, n: usize) -> Vec<Hit> {
    crate::crawl::feeds::parse(xml)
        .items
        .into_iter()
        .take(n)
        .map(|it| {
            let site = domain(&it.source);
            let title = match it.title.rfind(" - ") {
                Some(i) if i > 10 => it.title[..i].trim().to_string(),
                _ => it.title.clone(),
            };
            Hit {
                title: clip(&title, 220),
                url: it.url,
                snippet: String::new(),
                backend: "googlenews".into(),
                // The outlet's own country, never the edition searched: a Google News
                // edition lists outlets from anywhere. Unknown stays empty.
                country: host_country(&site),
                lang: lang.to_string(),
                seen: index::parse_date(&it.published).map(gdelt_time).unwrap_or(it.published),
                site,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn social_posts_become_hits() {
        let groups = index::parse_query("ledger flaw");
        let bsky = json!({"posts": [
            {"uri": "at://did:plc:a/app.bsky.feed.post/3abc", "author": {"handle": "reporter.bsky.social"},
             "record": {"text": "Ledger confirms a signing flaw in older Bitcoin apps\nUpdate now.", "createdAt": "2026-12-16T08:00:00.000Z", "langs": ["en"]}},
            {"uri": "at://did:plc:b/app.bsky.feed.post/3def", "author": {"handle": "lemonde.fr"},
             "record": {"text": "Faille chez Ledger", "createdAt": "2026-12-16T09:00:00Z", "langs": ["fr"]},
             "embed": {"external": {"uri": "https://www.lemonde.fr/a", "title": "Ledger reconnaît une flaw", "description": ""}}},
            {"uri": "at://did:plc:c/app.bsky.feed.post/3ghi", "author": {"handle": "x.bsky.social"}, "record": {"text": "unrelated post about the weather today", "createdAt": "2026-12-16T09:00:00Z"}}]});
        let h = parse_bluesky(&bsky, &groups, None, 10);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].url, "https://bsky.app/profile/reporter.bsky.social/post/3abc");
        assert_eq!((h[0].title.as_str(), h[0].site.as_str(), h[0].backend.as_str()), ("Ledger confirms a signing flaw in older Bitcoin apps", "bsky.app", "bluesky"));
        assert_eq!((h[1].site.as_str(), h[1].country.as_str()), ("lemonde.fr", "France"));
        // For a country, only authors whose domain is from there.
        let fr = parse_bluesky(&bsky, &groups, Some("france"), 10);
        assert_eq!(fr.len(), 1);

        let masto = vec![
            json!({"url": "https://mastodon.social/@a/1", "visibility": "public", "created_at": "2026-12-16T08:00:00Z", "language": "en",
                   "content": "<p>Ledger <b>flaw</b>: update your app, see <a href=\"https://ledger.example/x\">advisory</a></p>", "account": {"url": "https://mastodon.social/@a"}}),
            json!({"reblog": {"url": "https://infosec.exchange/@b/2", "visibility": "public", "created_at": "2026-12-15T08:00:00Z",
                   "content": "<p>The Ledger flaw is worse than it looks, researchers say</p>", "account": {"url": "https://infosec.exchange/@b"}}}),
            json!({"url": "https://mastodon.social/@c/3", "visibility": "public", "created_at": "2020-01-01T00:00:00Z", "content": "<p>Old Ledger flaw post from long ago here</p>", "account": {"url": "https://mastodon.social/@c"}}),
        ];
        let since = crate::editorial::signals::parse_time("2026-12-10T00:00:00Z").unwrap();
        let m = parse_mastodon(&masto, &groups, None, since, 10);
        assert_eq!(m.len(), 2, "the old post is out of the span");
        assert_eq!(m[0].url, "https://mastodon.social/@a/1");
        assert!(m[0].snippet.contains("[advisory](https://ledger.example/x)") && m[0].snippet.contains("**flaw**"));
        assert_eq!(m[1].site, "infosec.exchange");
        assert_eq!(hashtags(&index::parse_query("\"Ledger Live\" (bitcoin OR btc) ok")), vec!["ledgerlive", "bitcoin"]);
    }

    #[test]
    fn currents_items_become_hits() {
        let v = json!({"status": "ok", "news": [
            {"title": "Trade talks", "description": "d", "url": "https://www.scmp.com/a", "language": "en", "published": "2026-12-16 00:00:18 +0000"},
            {"title": "Other", "description": "", "url": "https://www.cnn.com/b", "language": "en", "published": "2026-12-15 22:16:08 +0000"},
            {"title": "No link", "url": "ftp://x"}]});
        let all = parse_currents(&v, None, 10);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].seen, "20261216T000018Z");
        assert_eq!(all[0].backend, "currents");
        let us = parse_currents(&v, Some("United States"), 10);
        assert!(us.iter().all(|h| h.url.contains("cnn.com")), "the outlet's own country decides, not the API's filter");
    }

    #[test]
    fn query_shapes() {
        let g = index::parse_query("(inflation OR \"central bank\") tariffs");
        assert_eq!(groups_to_query(&g), "(inflation OR \"central bank\") tariffs");
        assert_eq!(boolean_query(&g), "(inflation OR \"central bank\") AND tariffs");
        assert_eq!(boolean_query(&index::parse_query("ledger wallet flaw")), "ledger AND wallet AND flaw");
        assert!(matches_groups("Ledger patches a wallet flaw", &index::parse_query("ledger wallet taproot flaw")));
        assert!(!matches_groups("Wallet sales rise", &index::parse_query("ledger wallet taproot")));
        assert_eq!(gdelt_time(1_797_321_717), "20261215T080157Z");
        assert_eq!(iso1("jpn"), "ja");
    }

    #[test]
    fn gdeltcloud_events() {
        let v = json!({"success": true, "data": [
            {"title": "Nvidia suspends chip shipments to customers in China", "summary": "Nvidia said...", "observed_at": "2026-12-15T19:45:00.000Z",
             "top_language": "en", "top_articles": [
                {"url": "https://www.hindustantimes.com/a", "title": "Nvidia halts China chips", "domain": "hindustantimes.com"},
                {"url": "https://www.tovima.gr/b", "title": "0123456789012345678901234567890123456789012345678901234567890", "domain": "tovima.gr"}]},
            {"title": "Other", "summary": "", "event_date": "2026-12-14", "top_articles": [
                {"url": "https://www.hindustantimes.com/a", "title": "dup", "domain": "hindustantimes.com"},
                {"url": "ftp://x", "title": "bad"}]}]});
        let h = parse_gdeltcloud(&v, None, "", 10);
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].title.as_str(), h[0].lang.as_str(), h[0].backend.as_str()), ("Nvidia halts China chips", "en", "gdeltcloud"));
        assert_eq!(h[0].seen, "20261215T194500Z");
        assert_eq!(h[1].title, "Nvidia suspends chip shipments to customers in China", "a cut title gives way to the event's");
        assert_eq!(h[1].country, "Greece");
        let only = parse_gdeltcloud(&v, Some("india"), "en", 10);
        assert_eq!(only.len(), 1, "the .gr site is plainly not Indian; .com is unknown and kept");
        assert_eq!(parse_gdeltcloud(&v, None, "", 1).len(), 1);
    }

    #[test]
    fn google_news_items() {
        let xml = r#"<rss><channel><title>"taux" - Google Actualités</title><item><title>La BCE relève ses taux - Le Monde</title>
<link>https://news.google.com/rss/articles/CBMiabc?oc=5</link><pubDate>Tue, 15 Dec 2026 08:01:57 GMT</pubDate>
<description>&lt;a href="x"&gt;La BCE&lt;/a&gt;</description><source url="https://www.lemonde.fr">Le Monde</source></item></channel></rss>"#;
        let h = parse_googlenews(xml, "fr", 5);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].title, "La BCE relève ses taux");
        assert_eq!(h[0].domain(), "lemonde.fr");
        assert_eq!(h[0].country, "France");
        assert_eq!(h[0].seen, "20261215T080157Z");
        assert_eq!(h[0].lang, "fr");
    }

    #[test]
    fn a_google_news_edition_does_not_name_the_outlets_country() {
        // Found while searching Iran's edition: the outlets' own countries, or unknown.
        let item = |title: &str, src: &str| format!("<item><title>{title}</title><link>https://news.google.com/rss/articles/x{}</link><pubDate>Tue, 23 Dec 2026 08:00:00 GMT</pubDate><source url=\"{src}\">S</source></item>", title.len());
        let xml = format!(
            "<rss><channel>{}{}{}{}{}</channel></rss>",
            item("US weighs options on Cuba - PBS", "https://www.pbs.org"),
            item("Cuba warns against invasion - BBC", "https://www.bbc.com"),
            item("Cuba and the United States - Al Jazeera", "https://www.aljazeera.com"),
            item("Planes over the Caribbean - Some blog", "https://someblog.com"),
            item("Cuba: what we know so far - Startup", "https://news.example.io"),
        );
        let h = parse_googlenews(&xml, "fa", 10);
        let got: Vec<&str> = h.iter().map(|x| x.country.as_str()).collect();
        assert_eq!(got, ["United States", "United Kingdom", "Qatar", "", ""]);
    }
}
