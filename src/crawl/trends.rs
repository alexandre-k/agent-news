//! What people are talking about, from free APIs that need no key:
//!
//! * Google Trends daily RSS per country (TRENDS_GEOS), with its linked articles
//! * Hacker News front page (Algolia API)
//! * Reddit top of the day: r/worldnews, r/technology, r/CryptoCurrency, r/Economics
//! * Wikipedia's most-read articles of yesterday
//! * Mastodon (mastodon.social) trending links, and Bluesky trending topics:
//!   the open social web. X/Twitter has no free API, so it is not used.
//! * Kagi Small Web RSS/Atom feed (independent blogs and creators, no key needed)
//!
//! A fast model clusters the signals into 8–12 named trends, each filed under a
//! built-in topic and given search words; without a house key the raw Google
//! Trends titles are used as is.

use crate::http::App;
use crate::llm::Payer;
use crate::util;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Signal {
    pub source: String,
    pub title: String,
    pub url: String,
    pub weight: i64,
}

fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let i = s.find(&open)? + open.len();
    let e = s[i..].find(&format!("</{name}>"))? + i;
    let v = s[i..e].trim();
    Some(v.strip_prefix("<![CDATA[").and_then(|x| x.strip_suffix("]]>")).unwrap_or(v))
}

/// Google Trends daily RSS: <item><title>…</title><ht:approx_traffic>…
/// <ht:news_item><ht:news_item_title>…<ht:news_item_url>…<ht:news_item_source>…
pub fn parse_google_rss(xml: &str, geo: &str) -> Vec<Signal> {
    let mut out = vec![];
    for item in xml.split("<item>").skip(1) {
        let item = item.split("</item>").next().unwrap_or("");
        let Some(title) = tag(item, "title") else { continue };
        let traffic: i64 = tag(item, "ht:approx_traffic")
            .unwrap_or("0")
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);
        let mut news = vec![];
        for n in item.split("<ht:news_item>").skip(1) {
            let t = tag(n, "ht:news_item_title").unwrap_or("");
            let u = tag(n, "ht:news_item_url").unwrap_or("");
            let src = tag(n, "ht:news_item_source").unwrap_or("");
            if u.starts_with("http") {
                news.push(format!("{} ({src}) {u}", crate::crawl::search::decode_entities(t)));
            }
        }
        let first_url = item
            .split("<ht:news_item_url>")
            .nth(1)
            .and_then(|x| x.split("</ht:news_item_url>").next())
            .unwrap_or("")
            .trim()
            .to_string();
        out.push(Signal {
            source: format!("Google Trends {geo}"),
            title: format!(
                "{}{}",
                crate::crawl::search::decode_entities(title),
                if news.is_empty() { String::new() } else { format!(" — {}", news.join("; ")) }
            ),
            url: if first_url.starts_with("http") {
                first_url
            } else {
                format!("https://trends.google.com/trending?geo={geo}")
            },
            weight: traffic,
        });
    }
    out
}

async fn get_json(app: &App, url: &str) -> Option<Value> {
    let (_, body) = app.search.get_capped(url, 2_000_000).await.ok()?;
    serde_json::from_str(&body).ok()
}

pub async fn signals(app: &App) -> Vec<Signal> {
    let mut out: Vec<Signal> = vec![];
    for geo in &app.cfg.trends_geos {
        let url = format!("https://trends.google.com/trending/rss?geo={geo}");
        if let Ok((_, xml)) = crate::crawl::polite::why(format!("Google Trends {geo}"), app.search.get_capped(&url, 1_000_000)).await {
            out.extend(parse_google_rss(&xml, geo).into_iter().take(10));
        }
    }
    if let Some(v) = crate::crawl::polite::why("Hacker News front page", get_json(app, "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=30")).await {
        for h in v["hits"].as_array().into_iter().flatten() {
            let id = h["objectID"].as_str().unwrap_or("");
            let url = h["url"].as_str().filter(|u| u.starts_with("http")).map(String::from)
                .unwrap_or_else(|| format!("https://news.ycombinator.com/item?id={id}"));
            out.push(Signal {
                source: "Hacker News".into(),
                title: h["title"].as_str().unwrap_or("").to_string(),
                url,
                weight: h["points"].as_i64().unwrap_or(0) * 50,
            });
        }
    }
    for sub in ["worldnews", "technology", "CryptoCurrency", "Economics"] {
        let url = format!("https://www.reddit.com/r/{sub}/top.json?t=day&limit=12&raw_json=1");
        if let Some(v) = crate::crawl::polite::why(format!("Reddit r/{sub}"), get_json(app, &url)).await {
            for c in v["data"]["children"].as_array().into_iter().flatten() {
                let d = &c["data"];
                if d["stickied"].as_bool() == Some(true) {
                    continue;
                }
                let permalink = d["permalink"].as_str().unwrap_or("");
                out.push(Signal {
                    source: format!("Reddit r/{sub}"),
                    title: d["title"].as_str().unwrap_or("").to_string(),
                    url: format!("https://www.reddit.com{permalink}"),
                    weight: d["score"].as_i64().unwrap_or(0) * 20,
                });
            }
        }
    }
    let (y, m, d) = util::ymd(crate::now() - 86_400);
    let url = format!("https://api.wikimedia.org/feed/v1/wikipedia/en/featured/{y:04}/{m:02}/{d:02}");
    if let Some(v) = crate::crawl::polite::why("Wikipedia most read", get_json(app, &url)).await {
        for a in v["mostread"]["articles"].as_array().into_iter().flatten().take(25) {
            let t = a["titles"]["normalized"].as_str().unwrap_or("");
            if t.is_empty() || t.contains(':') {
                continue;
            }
            out.push(Signal {
                source: "Wikipedia most read".into(),
                title: format!("{t}: {}", a["extract"].as_str().map(|e| util::clip(e, 160)).unwrap_or_default()),
                url: a["content_urls"]["desktop"]["page"].as_str().unwrap_or("").to_string(),
                weight: a["views"].as_i64().unwrap_or(0) / 4,
            });
        }
    }
    if let Some(v) = crate::crawl::polite::why("Mastodon trending links", get_json(app, "https://mastodon.social/api/v1/trends/links?limit=20")).await {
        for l in v.as_array().into_iter().flatten() {
            let uses: i64 = l["history"]
                .as_array()
                .into_iter()
                .flatten()
                .take(2)
                .filter_map(|h| h["uses"].as_str().and_then(|u| u.parse::<i64>().ok()))
                .sum();
            out.push(Signal {
                source: format!("Mastodon ({})", l["provider_name"].as_str().unwrap_or("link")),
                title: l["title"].as_str().unwrap_or("").to_string(),
                url: l["url"].as_str().unwrap_or("").to_string(),
                weight: uses * 200,
            });
        }
    }
    if let Some(v) = crate::crawl::polite::why("Bluesky trending topics", get_json(app, "https://public.api.bsky.app/xrpc/app.bsky.unspecced.getTrendingTopics?limit=15")).await {
        for t in v["topics"].as_array().into_iter().flatten() {
            let link = t["link"].as_str().unwrap_or("");
            out.push(Signal {
                source: "Bluesky".into(),
                title: t["topic"].as_str().unwrap_or("").to_string(),
                url: if link.starts_with('/') { format!("https://bsky.app{link}") } else { link.to_string() },
                weight: 5_000,
            });
        }
    }
    if let Ok(feed) = crate::crawl::polite::why("Kagi Small Web", crate::crawl::feeds::fetch(app, KAGI_SMALLWEB_FEED)).await {
        out.extend(smallweb_signals(&feed));
    }
    out.retain(|s| !s.title.trim().is_empty() && s.url.starts_with("https://"));
    out
}

pub const KAGI_SMALLWEB_FEED: &str = "https://kagi.com/api/v1/smallweb/feed/";

fn smallweb_signals(feed: &Value) -> Vec<Signal> {
    feed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .enumerate()
        .filter_map(|(i, it)| {
            let title = it["title"].as_str()?.trim();
            let url = it["url"].as_str()?.trim();
            if title.is_empty() || !url.starts_with("http") {
                return None;
            }
            let summary = it["summary"].as_str().unwrap_or("").trim();
            let label = if summary.is_empty() {
                title.to_string()
            } else {
                format!("{title} — {}", util::clip(summary, 140))
            };
            Some(Signal {
                source: "Kagi Small Web".into(),
                title: label,
                url: url.to_string(),
                weight: 4_000 - (i as i64 * 50),
            })
        })
        .collect()
}

const CLUSTER_SYS: &str = "You group trending signals from several countries and platforms into news trends. \
Ignore sport fixtures, celebrity gossip, games and shopping unless they are major news. Merge signals about the same event. \
Return JSON only: {\"trends\": [{\"name\": \"2 to 5 word English name\", \"topic\": \"world|politics|economy|security|tech|science|climate|health|society|crypto\", \
\"query\": \"3 to 6 English keywords to find coverage\", \"summary\": \"one neutral sentence: what people are discussing\", \"signals\": [signal numbers]}]}. \
Give 8 to 12 trends, most discussed first.";

/// Interleave signals round-robin across sources (each source sorted by weight desc)
/// so high-traffic countries like the US do not crowd out smaller countries.
fn balance_signals(sig: Vec<Signal>, max: usize) -> Vec<Signal> {
    let mut groups: Vec<(String, Vec<Signal>)> = vec![];
    for s in sig {
        match groups.iter_mut().find(|(src, _)| *src == s.source) {
            Some((_, g)) => g.push(s),
            None => groups.push((s.source.clone(), vec![s])),
        }
    }
    for (_, g) in &mut groups {
        g.sort_by_key(|x| std::cmp::Reverse(x.weight));
    }
    let longest = groups.iter().map(|(_, g)| g.len()).max().unwrap_or(0);
    let mut out = Vec::with_capacity(max);
    'outer: for k in 0..longest {
        for (_, g) in &groups {
            if let Some(item) = g.get(k) {
                out.push(item.clone());
                if out.len() >= max {
                    break 'outer;
                }
            }
        }
    }
    out
}

pub async fn refresh(app: &App) -> Result<Value, String> {
    let raw = crate::crawl::polite::why("trends", signals(app)).await;
    if raw.is_empty() {
        return Err("no trend source answered".into());
    }
    let sig = balance_signals(raw, 120);
    let trends: Vec<Value> = if app.llm.house_configured() {
        let listing: String = sig
            .iter()
            .enumerate()
            .map(|(i, s)| format!("[{}] {}: {}\n", i + 1, s.source, util::clip(&s.title, 220)))
            .collect();
        let v = app
            .llm
            .json(&Payer::House, &app.cfg.model_fast, CLUSTER_SYS, &listing, 2_500)
            .await
            .map_err(|e| e.to_string())?;
        v["trends"]
            .as_array()
            .into_iter()
            .flatten()
            .take(12)
            .filter_map(|t| {
                let name = t["name"].as_str()?.trim().to_string();
                let topic = t["topic"].as_str().unwrap_or("world").to_lowercase();
                let signals: Vec<Value> = t["signals"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|n| n.as_u64())
                    .filter_map(|n| sig.get((n as usize).checked_sub(1)?))
                    .take(6)
                    .map(|s| json!({"source": s.source, "title": util::clip(&s.title, 160), "url": s.url}))
                    .collect();
                (!name.is_empty() && !signals.is_empty()).then(|| {
                    json!({
                        "slug": util::slug(&name),
                        "name": util::clip(&name, 60),
                        "topic": if crate::editorial::pipeline::TOPICS.contains(&topic.as_str()) { topic } else { "world".into() },
                        "query": t["query"].as_str().unwrap_or(&name),
                        "summary": util::clip(t["summary"].as_str().unwrap_or(""), 240),
                        "signals": signals,
                    })
                })
            })
            .collect()
    } else {
        sig.iter()
            .filter(|s| s.source.starts_with("Google Trends"))
            .take(10)
            .map(|s| {
                let name = s.title.split(" — ").next().unwrap_or(&s.title).to_string();
                json!({"slug": util::slug(&name), "name": util::clip(&name, 60), "topic": "world", "query": name,
                       "summary": "", "signals": [{"source": s.source, "title": util::clip(&s.title, 160), "url": s.url}]})
            })
            .collect()
    };
    let v = json!({"trends": trends, "sources": ["Google Trends", "Hacker News", "Reddit", "Wikipedia", "Mastodon", "Bluesky", "Kagi Small Web"]});
    app.db.kv_set("trends", &v, crate::now()).await?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_rss() {
        let xml = r#"<rss><channel><item><title>Ledger</title><ht:approx_traffic>20,000+</ht:approx_traffic>
          <ht:news_item><ht:news_item_title>Ledger flaw &amp; fix</ht:news_item_title><ht:news_item_url>https://example.com/a</ht:news_item_url><ht:news_item_source>Example</ht:news_item_source></ht:news_item>
          </item><item><title><![CDATA[Rates]]></title></item></channel></rss>"#;
        let s = parse_google_rss(xml, "US");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].weight, 20_000);
        assert_eq!(s[0].url, "https://example.com/a");
        assert!(s[0].title.contains("Ledger flaw & fix (Example)"));
        assert_eq!(s[1].title, "Rates");
        assert!(s[1].url.starts_with("https://trends.google.com/"));
    }

    #[test]
    fn balance_signals_interleaves_sources() {
        let sig = vec![
            Signal { source: "Google Trends US".into(), title: "us1".into(), url: "https://a".into(), weight: 500_000 },
            Signal { source: "Google Trends US".into(), title: "us2".into(), url: "https://b".into(), weight: 400_000 },
            Signal { source: "Google Trends JP".into(), title: "jp1".into(), url: "https://c".into(), weight: 10_000 },
            Signal { source: "Google Trends FR".into(), title: "fr1".into(), url: "https://d".into(), weight: 5_000 },
        ];
        let out = balance_signals(sig, 3);
        let titles: Vec<&str> = out.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["us1", "jp1", "fr1"]);
    }

    #[test]
    fn smallweb_feed_items_become_signals() {
        let feed = json!({
            "items": [
                {"title": "Independent Essay", "url": "https://blog.example.org/essay", "summary": "Deep dive on protocols"},
                {"title": "Missing url", "url": "not-a-url", "summary": ""}
            ]
        });
        let sigs = smallweb_signals(&feed);
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].source, "Kagi Small Web");
        assert!(sigs[0].title.contains("Independent Essay — Deep dive on protocols"));
        assert_eq!(sigs[0].url, "https://blog.example.org/essay");
    }
}
