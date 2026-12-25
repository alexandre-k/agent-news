//! Feeds: the edition's starting point and each reader's own sources.
//!
//! Parsing, discovery, and URL normalisation live in `gentle-crawl::feed`; this
//! module adds 15-minute `kv` caching and marks items with existing stories.

use crate::http::App;
use crate::util;
pub use gentle_crawl::feed::{Feed, discover, normalise, parse};
use serde_json::{Value, json};

const CACHE_SECS: i64 = 900;

/// Fetch a feed (or a page that names one), cached for 15 minutes in kv.
/// Returns {url, feed, title, site, items:[{title,url,summary,published}], fetched}.
pub async fn fetch(app: &App, url: &str) -> Result<Value, String> {
    let url = normalise(url).ok_or("not a public web address")?;
    let key = format!("feed:{}", &util::hash(&url)[..24]);
    let now = crate::now();
    if let Some((v, at)) = app.db.kv_get(&key).await?
        && now - at < CACHE_SECS
    {
        return if v["error"].is_string() { Err(v["error"].as_str().unwrap_or("").to_string()) } else { Ok(v) };
    }
    let r = fetch_live(app, &url).await;
    let v = match &r {
        Ok(v) => v.clone(),
        Err(e) => json!({"error": e}),
    };
    let _ = app.db.kv_set(&key, &v, now).await;
    r
}

async fn fetch_live(app: &App, url: &str) -> Result<Value, String> {
    let (fin, body) = app.search.get_capped(url, 3_000_000).await?;
    let mut feed_url = fin.clone();
    let mut f = parse(&body);
    if f.items.is_empty() {
        let Some(found) = discover(&body, &fin) else {
            return Err("no RSS or Atom feed found at that address".into());
        };
        let (fin2, body2) = app.search.get_capped(&found, 3_000_000).await?;
        f = parse(&body2);
        feed_url = fin2;
        if f.items.is_empty() {
            return Err("the feed this site names has no items".into());
        }
    }
    let site = if f.site.is_empty() { crate::crawl::search::domain(&feed_url) } else { crate::crawl::search::domain(&f.site) };
    Ok(json!({
        "url": url,
        "feed": feed_url,
        "title": if f.title.is_empty() { site.clone() } else { f.title },
        "site": site,
        "items": f.items.iter().map(|i| json!({"title": i.title, "url": i.url, "summary": i.summary, "published": i.published})).collect::<Vec<_>>(),
        "fetched": crate::now(),
    }))
}

/// Mark each item with the id of a story already built from it (last 30 days).
pub async fn mark(app: &App, feed: &mut Value) {
    let since = crate::now() - 30 * 86_400;
    if let Some(items) = feed["items"].as_array_mut() {
        for it in items {
            let u = it["url"].as_str().unwrap_or("");
            let skey = util::story_key(Some(u), "");
            if let Ok(Some(r)) = app.db.story_by_skey(&skey, since).await {
                it["story"] = json!(r.id);
            }
        }
    }
}
