//! An article's own address, for a story found through an aggregator.
//!
//! Google News gives each result a link on news.google.com that opens the article only
//! in a browser: read by a server, that page holds no article. A story built from such
//! links was written from headlines alone. Here the outlet's own link to the same article
//! is looked up where it is already published, in this order:
//!
//! 1. the other results of the same search;
//! 2. the site's own index of about 1,500 outlets' feeds (crawl/index), which costs no request;
//! 3. the outlet's feed as it is now, when the index has not read it within the hour
//!    (`index::read_for_story`);
//! 4. web search, when SearXNG or Brave is set up.
//!
//! A link counts only when it is on the outlet's own domain and carries the same headline.
//! When none is found the source stays a headline: the aggregator's page is not fetched,
//! and nothing tries to decode its links.

use crate::crawl::index;
use crate::crawl::search::{Hit, Search, domain};
use std::collections::HashSet;

/// Whether an address is an aggregator's page about an article, not the article.
pub fn is_aggregator(url: &str) -> bool {
    domain(url) == "news.google.com"
}

/// Letters and digits only, for scripts that don't put spaces between words.
fn letters(t: &str) -> String {
    t.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

fn word_set(t: &str) -> HashSet<String> {
    t.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Whether two headlines are the same article's: nearly all the words of the shorter one
/// are in the other. An outlet often adds its name, or changes a word after publishing.
pub fn same_headline(a: &str, b: &str) -> bool {
    if index::query::unspaced(a) || index::query::unspaced(b) {
        let (a, b) = (letters(a), letters(b));
        let (short, long) = if a.chars().count() <= b.chars().count() { (a, b) } else { (b, a) };
        return short.chars().count() >= 10 && long.contains(&short);
    }
    let (a, b) = (word_set(a), word_set(b));
    let least = a.len().min(b.len());
    least >= 4 && a.intersection(&b).count() * 5 >= least * 4
}

/// Whether two hosts belong to one outlet (`edition.cnn.com` and `cnn.com`).
fn same_outlet(a: &str, b: &str) -> bool {
    !a.is_empty() && news_forensics::registrable(a) == news_forensics::registrable(b)
}

/// The words of a headline that find it in the index: its longest ones, in its own order.
fn search_words(title: &str) -> String {
    if index::query::unspaced(title) {
        // The index matches such text as a whole: one unbroken run of it is enough.
        return title.split(|c: char| !c.is_alphanumeric()).max_by_key(|p| p.chars().count()).unwrap_or("").chars().take(16).collect();
    }
    let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).collect();
    let mut longest = words.clone();
    longest.sort_by_key(|w| std::cmp::Reverse(w.chars().count()));
    longest.truncate(4);
    words.into_iter().filter(|w| longest.contains(w)).take(4).collect::<Vec<_>>().join(" ")
}

/// Of these links, the first that is the outlet's own page for this headline.
fn matching<'a>(site: &str, title: &str, found: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    found.filter(|(url, _)| !is_aggregator(url) && same_outlet(&domain(url), site)).find(|(_, t)| same_headline(title, t)).map(|(url, _)| url.to_string())
}

/// The outlet's own page for this headline, among the headlines its feed gave the index.
async fn in_index(db: &crate::storage::Db, site: &str, title: &str) -> Option<String> {
    match index::search(db, &search_words(title), "", "", "2w", 20).await {
        Ok(items) => matching(site, title, items.iter().map(|i| (i.url.as_str(), i.title.as_str()))),
        Err(e) => {
            tracing::debug!("own link of \"{title}\": the index did not answer: {e}");
            None
        }
    }
}

/// The outlet's own address for a hit whose link goes through an aggregator, from what is
/// already here: the other results of the search, then the index.
pub async fn known_link(search: &Search, hit: &Hit, others: &[Hit]) -> Option<String> {
    let site = outlet_site(hit)?;
    if let Some(u) = matching(&site, &hit.title, others.iter().map(|h| (h.url.as_str(), h.title.as_str()))) {
        return Some(u);
    }
    in_index(search.db.as_ref()?, &site, &hit.title).await
}

/// The same from web search, when one is set up.
pub async fn web_link(search: &Search, hit: &Hit) -> Option<String> {
    let site = outlet_site(hit)?;
    let (found, _) = search.web(&format!("site:{site} {}", hit.title), 5).await;
    matching(&site, &hit.title, found.iter().map(|h| (h.url.as_str(), h.title.as_str())))
}

/// The site of the outlet behind an aggregator's link, when the result names it.
pub fn outlet_site(hit: &Hit) -> Option<String> {
    Some(hit.domain()).filter(|s| !s.is_empty() && s != "news.google.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headlines_of_one_article() {
        assert!(same_headline("Russia pounds Kyiv with missiles shortly after ceasefire ends", "Russia pounds Kyiv with missiles shortly after ceasefire ends | Reuters"));
        assert!(same_headline("Central bank holds rates at 4.25 percent", "Central bank holds interest rates at 4.25 percent"));
        assert!(!same_headline("Russia pounds Kyiv with missiles", "Finland buys radar against drones"));
        assert!(!same_headline("Gold falls", "Gold falls again as the dollar climbs"), "two words are not enough to tell");
        assert!(same_headline("俄罗斯新年停火前再袭基辅 至少一死五伤", "俄罗斯新年停火前再袭基辅　至少一死五伤 - 8world"));
        assert!(!same_headline("俄罗斯新年停火前再袭基辅", "芬兰购买反无人机雷达"));
    }

    #[test]
    fn only_the_outlets_own_page_counts() {
        let title = "Ukraine to connect record renewable capacity this year";
        let found = [
            ("https://news.google.com/rss/articles/CBMi1", title),
            ("https://copycat.example/ukraine", title),
            ("https://www.outlet.example/energy/other", "Outlet opens a new office in Lviv today"),
            ("https://edition.outlet.example/energy/ukraine-record", title),
        ];
        assert_eq!(matching("outlet.example", title, found.into_iter()).as_deref(), Some("https://edition.outlet.example/energy/ukraine-record"));
        assert_eq!(matching("outlet.example", title, found.into_iter().take(3)), None);
        assert!(is_aggregator("https://news.google.com/rss/articles/CBMi1?oc=5") && !is_aggregator("https://www.reuters.com/x"));
    }

    #[test]
    fn a_few_long_words_find_a_headline() {
        assert_eq!(search_words("Russia pounds Kyiv with missiles shortly after first ceasefire ends"), "Russia missiles shortly ceasefire");
        assert_eq!(search_words("俄罗斯新年停火前再袭基辅 至少一死五伤"), "俄罗斯新年停火前再袭基辅");
    }

    /// A Google News result is read at the outlet's own address, found in the index.
    #[tokio::test]
    async fn found_in_the_index() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let title = "Russia pounds Kyiv with missiles shortly after first ceasefire ends";
        let now = crate::now();
        let item = |url: &str, title: &str| index::NewsItem { url: url.into(), source: domain(url), lang: "en".into(), title: title.into(), published: now - 3_600, seen: now, via: "feed".into(), ..Default::default() };
        db.insert_items(&[item("https://www.outlet.example/kyiv", title), item("https://other.example/kyiv", title)]).await.unwrap();
        assert_eq!(in_index(&db, "outlet.example", title).await.as_deref(), Some("https://www.outlet.example/kyiv"));
        assert_eq!(in_index(&db, "unknown.example", title).await, None, "another outlet's copy is not this source");
    }
}
