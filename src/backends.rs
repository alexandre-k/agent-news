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

use crate::index;
use crate::search::{Hit, Query, Search, clip, domain};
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
    let (y, m, d) = index::civil_from_days(t.div_euclid(86_400));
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
    index::title_case(&crate::rivals::canon(c))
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
                    None => return self.googlenews_at("US:en", &format!("{} {}", q.q, country_name(c)), q, n, Some(c)).await,
                }
            }
            None => index::edition_for_lang(q.lang.as_deref().unwrap_or("en")).unwrap_or_else(|| "US:en".into()),
        };
        self.googlenews_at(&edition, &Self::words(q), q, n, q.country.as_deref()).await
    }

    async fn googlenews_at(&self, edition: &str, words: &str, q: &Query, n: usize, country: Option<&str>) -> Result<Vec<Hit>, String> {
        let days = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 86_400).max(1);
        let text = format!("{} when:{days}d", words.trim());
        let (hl, gl, ceid) = index::edition_params(edition);
        let url = reqwest::Url::parse_with_params("https://news.google.com/rss/search", &[("q", text.as_str()), ("hl", &hl), ("gl", &gl), ("ceid", &ceid)])
            .map_err(|e| e.to_string())?;
        let body = self.rss(url.as_str()).await?;
        let lang = index::edition_lang(edition);
        Ok(parse_googlenews(&body, &lang, country, n))
    }

    /// Google News's top stories in one edition: edition candidates.
    pub async fn googlenews_top(&self, edition: &str, n: usize) -> Result<Vec<Hit>, String> {
        let (hl, gl, ceid) = index::edition_params(edition);
        let url = reqwest::Url::parse_with_params("https://news.google.com/rss", &[("hl", hl.as_str()), ("gl", &gl), ("ceid", &ceid)]).map_err(|e| e.to_string())?;
        self.rss(url.as_str()).await.map(|b| parse_googlenews(&b, &index::edition_lang(edition), None, n))
    }

    /// Google News RSS. It answers 429 to a burst from one address, so requests
    /// go one at a time, 2 seconds apart, and each answer is kept 10 minutes (an
    /// edition asks the same edition's top stories for several topics).
    async fn rss(&self, url: &str) -> Result<String, String> {
        const KEEP: Duration = Duration::from_secs(600);
        const GAP: Duration = Duration::from_secs(2);
        if let Ok(m) = self.rss_cache.lock()
            && let Some((at, body)) = m.get(url)
            && at.elapsed() < KEEP
        {
            return Ok(body.clone());
        }
        let mut last = String::new();
        for attempt in 0..2 {
            {
                let mut next = self.gnews_next.lock().await;
                let now = Instant::now();
                if *next > now {
                    tokio::time::sleep(*next - now).await;
                }
                *next = Instant::now() + GAP;
            }
            let r = self.http.get(url).send().await.map_err(|e| crate::search::error_chain(&e))?;
            let st = r.status();
            if st == reqwest::StatusCode::TOO_MANY_REQUESTS {
                // One more try when Google says how long to wait and it is short.
                let wait = r.headers().get(reqwest::header::RETRY_AFTER).and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok());
                last = match wait {
                    Some(s) => format!("HTTP 429: Google News asks to wait {s} s"),
                    None => "HTTP 429: Google News is limiting this address".into(),
                };
                match wait {
                    Some(s) if attempt == 0 && s <= 20 => {
                        tokio::time::sleep(Duration::from_secs(s.max(2))).await;
                        continue;
                    }
                    _ => return Err(last),
                }
            }
            if !st.is_success() {
                return Err(format!("HTTP {}", st.as_u16()));
            }
            let body = r.text().await.map_err(|e| e.to_string())?;
            if let Ok(mut m) = self.rss_cache.lock() {
                m.retain(|_, (at, _)| at.elapsed() < KEEP);
                m.insert(url.to_string(), (Instant::now(), body.clone()));
            }
            return Ok(body);
        }
        Err(last)
    }

    /// NewsMCP: events of the last hours (by region when a country is asked for),
    /// kept when their summary or headlines match the keywords. Cached 10 minutes.
    pub(crate) async fn newsmcp(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let hours = (index::span_secs(if q.span.is_empty() { "1w" } else { &q.span }) / 3_600).clamp(1, 168);
        let geo = q.country.as_deref().map(|c| crate::rivals::canon(c).replace(' ', "-")).unwrap_or_default();
        let events = match self.newsmcp_events(hours, &geo, "-last_seen_at").await {
            Ok(v) => v,
            // An unknown region name: all regions, filtered by the outlets' countries below.
            Err(_) if !geo.is_empty() => self.newsmcp_events(hours, "", "-last_seen_at").await?,
            Err(e) => return Err(e),
        };
        let groups = index::parse_query(&q.q);
        let native = q.native.as_deref().map(index::parse_query).unwrap_or_default();
        let want_country = q.country.as_deref().map(crate::rivals::canon);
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
        let r = self.http.get("https://newsmcp.io/v1/news/").query(&params).send().await.map_err(|e| crate::search::error_chain(&e))?;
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
        let r = self.http.post("https://eventregistry.org/api/v1/article/getArticles").json(&body).send().await.map_err(|e| crate::search::error_chain(&e))?;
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
                    country: q.country.as_deref().map(country_name).unwrap_or_else(|| host_country(&site)),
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
        let r = self
            .http
            .get("https://v3-api.newscatcherapi.com/api/search")
            .query(&params)
            .header("x-api-token", self.nc_key.as_deref().unwrap_or_default())
            .send()
            .await
            .map_err(|e| crate::search::error_chain(&e))?;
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

    pub(crate) async fn perigon(&self, q: &Query, n: usize) -> Result<Vec<Hit>, String> {
        let groups = index::parse_query(&Self::words(q));
        if groups.is_empty() {
            return Ok(vec![]);
        }
        let now = crate::now();
        let since = now - index::span_secs(if q.span.is_empty() { "1w" } else { &q.span });
        let (y, m, d) = index::civil_from_days(since.div_euclid(86_400));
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
        let r = self.http.get("https://api.perigon.io/v1/articles/all").query(&params).send().await.map_err(|e| crate::search::error_chain(&e))?;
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

/// Google News items: " - Outlet" taken off the title, the outlet's site from
/// `<source url>`, its country from the asked country or the site's domain.
pub fn parse_googlenews(xml: &str, lang: &str, country: Option<&str>, n: usize) -> Vec<Hit> {
    crate::feeds::parse(xml)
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
                country: country.map(country_name).unwrap_or_else(|| host_country(&site)),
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
    fn google_news_items() {
        let xml = r#"<rss><channel><title>"taux" - Google Actualités</title><item><title>La BCE relève ses taux - Le Monde</title>
<link>https://news.google.com/rss/articles/CBMiabc?oc=5</link><pubDate>Tue, 15 Dec 2026 08:01:57 GMT</pubDate>
<description>&lt;a href="x"&gt;La BCE&lt;/a&gt;</description><source url="https://www.lemonde.fr">Le Monde</source></item></channel></rss>"#;
        let h = parse_googlenews(xml, "fr", None, 5);
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].title, "La BCE relève ses taux");
        assert_eq!(h[0].domain(), "lemonde.fr");
        assert_eq!(h[0].country, "France");
        assert_eq!(h[0].seen, "20261215T080157Z");
        assert_eq!(h[0].lang, "fr");
    }
}
