//! Free outside services the site's agents can ask (MCP tools read_page,
//! fact_checks and find_papers):
//!
//! - Jina Reader (r.jina.ai): an article's text, for a page the site's own reader
//!   could not open. 20 requests a minute with no key, 500 with a free key
//!   (JINA_API_KEY), which also comes with 10M free tokens.
//! - Google Fact Check Tools (factchecktools.googleapis.com): what fact-checking
//!   outlets have published about a claim (ClaimReview). Needs a free Google API
//!   key with the Fact Check Tools API enabled (GOOGLE_FACTCHECK_API_KEY).
//! - OpenAlex (api.openalex.org): research papers and their citations. No key
//!   needed; a free key (OPENALEX_API_KEY) gives ten times the daily budget.
//!
//! - Wayback Machine (archive.org/wayback/available): the archived copy of a page
//!   closest to a date, for sources that changed or went away. No key.
//! - Google Safe Browsing (safebrowsing.googleapis.com, v4 Lookup API): whether
//!   links are known for malware or phishing. Free, for non-commercial use only,
//!   with a key (GOOGLE_SAFE_BROWSING_API_KEY) and the quota Google's console shows.
//! - Semantic Scholar (api.semanticscholar.org): papers and the papers that cite
//!   them. A key (SEMANTIC_SCHOLAR_API_KEY) gives 1 request a second; without
//!   one, a pool shared by every keyless client. The site asks it once a second
//!   at most either way.
//!
//! Each only reads; what it is sent (a link, a claim, a few words) leaves the
//! site. Each caller may ask each service 30 times in ten minutes.

use crate::http::App;
use serde_json::{Value, json};
use std::sync::OnceLock;
use std::time::Duration;

fn http() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(25))
            .connect_timeout(Duration::from_secs(6))
            .user_agent(concat!("agent-news/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("http client")
    })
}

fn clip(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// A link a reader may hand an outside service: http or https, to a public host.
fn public_link(url: &str) -> Result<String, String> {
    let u = reqwest::Url::parse(url.trim()).map_err(|_| "not a link".to_string())?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err("only http and https links".into());
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let internal = host.is_empty()
        || host == "localhost"
        || [".local", ".localhost", ".internal", ".svc", ".cluster.local", ".home.arpa", ".lan"].iter().any(|s| host.ends_with(s))
        || !host.contains('.');
    let private_ip = host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| !crate::crawl::search::is_public(&ip));
    if internal || private_ip {
        return Err("not a public address".into());
    }
    Ok(u.to_string())
}

async fn get_json(req: reqwest::RequestBuilder, who: &str) -> Result<Value, String> {
    let r = req.send().await.map_err(|e| format!("{who} unreachable: {e}"))?;
    let st = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if st.as_u16() == 429 {
        return Err(format!("{who} is rate-limiting this site: try again in a few minutes"));
    }
    if !st.is_success() {
        let why = v["error"]["message"].as_str().or(v["message"].as_str()).or(v["error"].as_str()).unwrap_or("");
        return Err(format!("{who} answered HTTP {}{}", st.as_u16(), if why.is_empty() { String::new() } else { format!(": {}", clip(why, 200)) }));
    }
    Ok(v)
}

/// An article's title and text through Jina Reader, as Markdown, at most `max` characters.
pub async fn read_page(app: &App, url: &str, max: usize) -> Result<Value, String> {
    let link = public_link(url)?;
    let mut req = http()
        .get(format!("https://r.jina.ai/{link}"))
        .header("Accept", "application/json")
        .header("X-Return-Format", "markdown");
    if let Some(k) = &app.cfg.jina_api_key {
        req = req.bearer_auth(k);
    }
    let v = get_json(req, "Jina Reader").await?;
    let d = &v["data"];
    let text = d["content"].as_str().unwrap_or("");
    if text.trim().is_empty() {
        return Err("Jina Reader found no text on that page".into());
    }
    let max = max.clamp(500, 20_000);
    Ok(json!({
        "url": d["url"].as_str().unwrap_or(&link),
        "title": d["title"].as_str().unwrap_or(""),
        "published": d["publishedTime"].as_str().unwrap_or(""),
        "text": clip(text, max),
        "cut": text.chars().count() > max,
        "via": "Jina Reader (r.jina.ai): the page as read by Jina's service, not by Agent News",
    }))
}

/// Published fact-checks (ClaimReview) of a claim, through Google Fact Check Tools.
pub async fn fact_checks(app: &App, claim: &str, lang: &str) -> Result<Value, String> {
    let key = app.cfg.factcheck_api_key.as_deref().ok_or("Google Fact Check Tools has no API key on this site yet (GOOGLE_FACTCHECK_API_KEY)")?;
    let mut q: Vec<(&str, String)> = vec![("query", clip(claim, 300)), ("pageSize", "10".into()), ("key", key.to_string())];
    if !lang.is_empty() {
        q.push(("languageCode", lang.to_string()));
    }
    let v = get_json(http().get("https://factchecktools.googleapis.com/v1alpha1/claims:search").query(&q), "Google Fact Check Tools").await?;
    let claims: Vec<Value> = v["claims"]
        .as_array()
        .into_iter()
        .flatten()
        .take(10)
        .map(|c| {
            json!({
                "claim": clip(c["text"].as_str().unwrap_or(""), 400),
                "claimant": c["claimant"].as_str().unwrap_or(""),
                "claimDate": c["claimDate"].as_str().unwrap_or(""),
                "reviews": c["claimReview"].as_array().into_iter().flatten().take(4).map(|r| json!({
                    "publisher": r["publisher"]["name"].as_str().or(r["publisher"]["site"].as_str()).unwrap_or(""),
                    "rating": r["textualRating"].as_str().unwrap_or(""),
                    "title": clip(r["title"].as_str().unwrap_or(""), 300),
                    "url": r["url"].as_str().unwrap_or(""),
                    "date": r["reviewDate"].as_str().unwrap_or(""),
                    "lang": r["languageCode"].as_str().unwrap_or(""),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    Ok(json!({
        "query": claim,
        "claims": claims,
        "note": "Each rating is the fact-checking outlet's own wording. A claim with no fact-check here is not shown to be true or false.",
        "via": "Google Fact Check Tools (ClaimReview)",
    }))
}

/// Research papers matching a few words, through OpenAlex, most cited first among the relevant.
pub async fn papers(app: &App, query: &str, from_year: Option<i64>) -> Result<Value, String> {
    let mut q: Vec<(&str, String)> = vec![
        ("search", clip(query, 200)),
        ("per_page", "8".into()),
        ("select", "id,doi,display_name,publication_year,cited_by_count,authorships,primary_location,open_access,type".into()),
    ];
    if let Some(y) = from_year.filter(|y| (1900..=2100).contains(y)) {
        q.push(("filter", format!("from_publication_date:{y}-01-01")));
    }
    if let Some(k) = &app.cfg.openalex_api_key {
        q.push(("api_key", k.clone()));
    }
    let v = get_json(http().get("https://api.openalex.org/works").query(&q), "OpenAlex").await?;
    let works: Vec<Value> = v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let authors: Vec<String> = w["authorships"].as_array().into_iter().flatten().take(4).filter_map(|a| a["author"]["display_name"].as_str().map(str::to_string)).collect();
            json!({
                "title": w["display_name"].as_str().unwrap_or(""),
                "year": w["publication_year"],
                "authors": authors,
                "venue": w["primary_location"]["source"]["display_name"].as_str().unwrap_or(""),
                "type": w["type"].as_str().unwrap_or(""),
                "citedBy": w["cited_by_count"],
                "doi": w["doi"].as_str().unwrap_or(""),
                "openAccess": w["open_access"]["oa_url"].as_str().unwrap_or(""),
                "openalex": w["id"].as_str().unwrap_or(""),
            })
        })
        .collect();
    Ok(json!({"query": query, "total": v["meta"]["count"], "papers": works, "via": "OpenAlex"}))
}

/// The Wayback Machine's archived copy of a page closest to `date` (YYYYMMDD, or the latest).
pub async fn archived(url: &str, date: &str) -> Result<Value, String> {
    let link = public_link(url)?;
    let mut q: Vec<(&str, String)> = vec![("url", link.clone())];
    let date: String = date.chars().filter(char::is_ascii_digit).take(14).collect();
    if date.len() >= 4 {
        q.push(("timestamp", date));
    }
    let v = get_json(http().get("https://archive.org/wayback/available").query(&q), "the Wayback Machine").await?;
    let c = &v["archived_snapshots"]["closest"];
    if c["available"] != true {
        return Ok(json!({"url": link, "archived": false, "note": "The Wayback Machine has no copy of this page.", "via": "Wayback Machine"}));
    }
    Ok(json!({"url": link, "archived": true, "copy": c["url"], "timestamp": c["timestamp"], "status": c["status"], "via": "Wayback Machine (archive.org)"}))
}

/// Which of the links Google Safe Browsing lists for malware, phishing or unwanted software.
pub async fn check_links(app: &App, urls: &[String]) -> Result<Value, String> {
    let key = app.cfg.safe_browsing_api_key.as_deref().ok_or("Google Safe Browsing has no API key on this site yet (GOOGLE_SAFE_BROWSING_API_KEY)")?;
    let links: Vec<String> = urls.iter().filter_map(|u| public_link(u).ok()).take(20).collect();
    if links.is_empty() {
        return Err("no public http(s) links to check".into());
    }
    let body = json!({
        "client": {"clientId": "agent-news", "clientVersion": env!("CARGO_PKG_VERSION")},
        "threatInfo": {
            "threatTypes": ["MALWARE", "SOCIAL_ENGINEERING", "UNWANTED_SOFTWARE", "POTENTIALLY_HARMFUL_APPLICATION"],
            "platformTypes": ["ANY_PLATFORM"], "threatEntryTypes": ["URL"],
            "threatEntries": links.iter().map(|u| json!({"url": u})).collect::<Vec<_>>(),
        }
    });
    let v = get_json(http().post("https://safebrowsing.googleapis.com/v4/threatMatches:find").query(&[("key", key)]).json(&body), "Google Safe Browsing").await?;
    let flagged: Vec<Value> = v["matches"].as_array().into_iter().flatten()
        .map(|m| json!({"url": m["threat"]["url"], "threat": m["threatType"], "platform": m["platformType"]})).collect();
    Ok(json!({
        "checked": links, "flagged": flagged,
        "note": "A link not flagged is not known to Google as unsafe; that does not make its content reliable.",
        "via": "Google Safe Browsing",
    }))
}

/// Papers matching a few words, or the papers citing one paper (a DOI, an arXiv
/// id as arXiv:…, or a Semantic Scholar id), through Semantic Scholar.
pub async fn scholar(app: &App, query: &str, paper: &str) -> Result<Value, String> {
    // Semantic Scholar's keyed limit is 1 request a second: the site keeps to it.
    if !app.allow("partner:semantic-scholar", 1, 1) {
        return Err("Semantic Scholar is being asked by another call this second: try again".into());
    }
    const FIELDS: &str = "title,year,authors,venue,citationCount,externalIds,openAccessPdf,url";
    let paper = paper.trim();
    let req = if paper.is_empty() {
        http().get("https://api.semanticscholar.org/graph/v1/paper/search").query(&[("query", clip(query, 200)), ("limit", "8".into()), ("fields", FIELDS.into())])
    } else {
        let id = if paper.starts_with("10.") { format!("DOI:{paper}") } else { paper.to_string() };
        if !id.chars().all(|c| c.is_ascii_alphanumeric() || ":./_-()".contains(c)) || id.len() > 120 {
            return Err("paper is a DOI, arXiv:… or a Semantic Scholar id".into());
        }
        http().get(format!("https://api.semanticscholar.org/graph/v1/paper/{id}/citations")).query(&[("limit", "10"), ("fields", "title,year,authors,venue,citationCount,externalIds,url")])
    };
    let req = match &app.cfg.semantic_scholar_api_key {
        Some(k) => req.header("x-api-key", k),
        None => req,
    };
    let v = get_json(req, "Semantic Scholar").await?;
    let item = |p: &Value| {
        json!({
            "title": p["title"].as_str().unwrap_or(""),
            "year": p["year"],
            "authors": p["authors"].as_array().into_iter().flatten().take(4).filter_map(|a| a["name"].as_str()).collect::<Vec<_>>(),
            "venue": p["venue"].as_str().unwrap_or(""),
            "citedBy": p["citationCount"],
            "doi": p["externalIds"]["DOI"].as_str().unwrap_or(""),
            "pdf": p["openAccessPdf"]["url"].as_str().unwrap_or(""),
            "url": p["url"].as_str().unwrap_or(""),
        })
    };
    let papers: Vec<Value> = v["data"].as_array().into_iter().flatten()
        .map(|d| if d["citingPaper"].is_object() { item(&d["citingPaper"]) } else { item(d) }).collect();
    Ok(if paper.is_empty() {
        json!({"query": query, "total": v["total"], "papers": papers, "via": "Semantic Scholar"})
    } else {
        json!({"paper": paper, "citedBy": papers, "via": "Semantic Scholar"})
    })
}

#[cfg(test)]
mod tests {
    use super::public_link;

    #[test]
    fn only_public_links() {
        assert!(public_link("https://www.reuters.com/world/x").is_ok());
        for bad in ["file:///etc/passwd", "http://localhost:8080/", "http://10.0.0.5/a", "http://news.news.svc.cluster.local/", "http://[::1]/", "http://hermes/", "http://192.168.8.176:9931/v1", "not a link"] {
            assert!(public_link(bad).is_err(), "{bad}");
        }
    }
}
