//! What a note may cite. A model writing a note can make up an address that looks
//! right (a BBC link ending in a made-up number, a Reuters link from another year),
//! or fall back on a site's home page. A note may cite only one of the story's own
//! sources or a page the site opens now that is an article, not a site's front page.
//! The agents' notes lose the links that fail before they are published, and the
//! reviewing agent works only the links that pass into a story.

use crate::crawl::search::Search;
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// The most links checked for one note.
pub const MAX_CHECKED: usize = 12;

/// A site's front page or a section's root (`bbc.com`, `reuters.com/`, `lemonde.fr/en/`,
/// `example.com/index.html`): it backs no claim.
pub fn is_home_page(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url.trim()) else { return false };
    let segs: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    match segs.as_slice() {
        [] => true,
        [one] => {
            let one = one.to_ascii_lowercase();
            one.len() <= 5 && one.chars().all(|c| c.is_ascii_alphabetic() || c == '-') || one.starts_with("index.") || one == "home" || one == "news"
        }
        _ => false,
    }
}

/// The http(s) addresses written in a text, in order, without repeats.
pub fn urls_in(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut seen = HashSet::new();
    for start in text.match_indices("http").map(|(i, _)| i) {
        let rest = &text[start..];
        if !(rest.starts_with("https://") || rest.starts_with("http://")) {
            continue;
        }
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '<')).unwrap_or(rest.len());
        let url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if url.len() > 10 && seen.insert(url.to_string()) {
            out.push(url.to_string());
        }
    }
    out
}

/// The addresses of a note: its links, then those in its text.
pub fn note_urls(links: &Value, body: &str) -> Vec<String> {
    let mut out: Vec<String> = links.as_array().into_iter().flatten().filter_map(|l| l["url"].as_str().map(|u| u.trim().to_string())).collect();
    for u in urls_in(body) {
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// The story's own sources' addresses.
fn source_urls(data: &Value) -> HashSet<String> {
    data["refs"].as_array().into_iter().flatten().filter_map(|r| r["url"].as_str().map(|u| u.trim().to_string())).collect()
}

/// For each address: None when it may be cited, else why not. Sources of the story
/// pass as they are; any other address must open now as a page that is not a
/// front page, also after its redirects.
pub async fn check(search: &Search, data: &Value, urls: &[String]) -> HashMap<String, Option<String>> {
    let sources = source_urls(data);
    let mut out = HashMap::new();
    let mut to_fetch = vec![];
    for u in urls.iter().take(MAX_CHECKED) {
        if sources.contains(u) {
            out.insert(u.clone(), None);
        } else if is_home_page(u) {
            out.insert(u.clone(), Some("a site's home page, not an article".to_string()));
        } else {
            to_fetch.push(u.clone());
        }
    }
    for u in urls.iter().skip(MAX_CHECKED) {
        out.insert(u.clone(), Some("not checked: too many links".to_string()));
    }
    let search = search.clone();
    let fetched: Vec<(String, Option<String>)> = stream::iter(to_fetch)
        .map(|u| {
            let search = search.clone();
            async move {
                let why = match crate::crawl::polite::why("check a note's link", search.page(&u, 400)).await {
                    Err(e) => Some(format!("did not open ({})", util_clip(&e, 80))),
                    Ok(p) if is_home_page(&p.url) => Some("leads to a site's home page".to_string()),
                    Ok(p) if p.text.trim().is_empty() && p.title.trim().is_empty() => Some("opened with nothing in it".to_string()),
                    Ok(_) => None,
                };
                (u, why)
            }
        })
        .buffer_unordered(4)
        .collect()
        .await;
    out.extend(fetched);
    out
}

fn util_clip(s: &str, n: usize) -> String {
    crate::util::clip(s, n)
}

/// A note's links that passed `check`, in order.
pub fn keep_links(links: &Value, verdict: &HashMap<String, Option<String>>) -> Value {
    Value::Array(
        links
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["url"].as_str().is_some_and(|u| matches!(verdict.get(u.trim()), Some(None))))
            .cloned()
            .collect(),
    )
}

/// The text without the addresses that failed: a Markdown link keeps its words, a
/// bare address goes.
pub fn strip_urls(text: &str, bad: &[String]) -> String {
    let mut t = text.to_string();
    for u in bad {
        let needle = format!("]({u})");
        while let Some(i) = t.find(&needle) {
            // The words of [words](url) stay.
            let open = t[..i].rfind('[');
            match open {
                Some(o) => {
                    let words = t[o + 1..i].to_string();
                    t.replace_range(o..i + needle.len(), &words);
                }
                None => t.replace_range(i..i + needle.len(), "]"),
            }
        }
        t = t.replace(&format!("<{u}>"), "").replace(u.as_str(), "");
    }
    // Tidy what the removal left: "( )", doubled spaces.
    let t = t.replace("()", "").replace("( )", "").replace(" ,", ",").replace(" .", ".");
    let mut out = String::with_capacity(t.len());
    let mut prev_space = false;
    for c in t.chars() {
        if c == ' ' {
            if prev_space {
                continue;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// The addresses that failed, with why.
pub fn failed(verdict: &HashMap<String, Option<String>>) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = verdict.iter().filter_map(|(u, w)| w.clone().map(|w| (u.clone(), w))).collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_pages_back_no_claim() {
        for u in ["https://www.bbc.com", "https://reuters.com/", "https://www.lemonde.fr/en/", "https://example.com/index.html", "https://apnews.com/news"] {
            assert!(is_home_page(u), "{u}");
        }
        for u in ["https://www.bbc.com/news/world-67890123", "https://www.reuters.com/world/2023-12-23/some-story/", "https://example.com/article"] {
            assert!(!is_home_page(u), "{u}");
        }
    }

    #[test]
    fn addresses_are_found_in_a_note_and_taken_out() {
        let body = "Ukraine says so ([BBC](https://www.bbc.com/news/world-67890123)). See https://www.reuters.com/world/2023-12-23/x/, and [Kyiv Independent](https://kyivindependent.com/a-real-story/).";
        let urls = urls_in(body);
        assert_eq!(urls, ["https://www.bbc.com/news/world-67890123", "https://www.reuters.com/world/2023-12-23/x/", "https://kyivindependent.com/a-real-story/"]);
        let out = strip_urls(body, &urls[..2]);
        assert_eq!(out, "Ukraine says so (BBC). See, and [Kyiv Independent](https://kyivindependent.com/a-real-story/).");
        let links = serde_json::json!([{"url": "https://www.bbc.com"}, {"url": "https://kyivindependent.com/a-real-story/"}]);
        let all = note_urls(&links, body);
        assert_eq!(all.len(), 4);
        let mut verdict = HashMap::new();
        verdict.insert("https://www.bbc.com".to_string(), Some("home".to_string()));
        verdict.insert("https://kyivindependent.com/a-real-story/".to_string(), None);
        assert_eq!(keep_links(&links, &verdict), serde_json::json!([{"url": "https://kyivindependent.com/a-real-story/"}]));
    }
}
