//! How many independent sources stand behind a point.
//!
//! Ten papers that print one agency's report are one source, and so are one government's
//! outlets. Who is who is read from a source's address, its byline and its text, never asked
//! of a model: on 31 December one labelled the New York Times state-owned.
//!
//! `facts` says what a source is, for the story's `refs`. `count` says how many of a point's
//! sources are independent of each other; `rhetoric::enforce_weights` keeps it beside the
//! point (`independent`) and weighs by it.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Outlets that a government runs, by their registered domain or host: the country.
fn state_media() -> &'static HashMap<&'static str, &'static str> {
    static M: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    M.get_or_init(|| {
        include_str!("state_media.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut f = l.split('\t').map(str::trim);
                Some((f.next().filter(|d| !d.is_empty())?, f.next()?))
            })
            .collect()
    })
}

/// The country whose government runs this outlet, if one does.
pub fn state_of(host: &str) -> Option<&'static str> {
    let host = host.trim_start_matches("www.").to_ascii_lowercase();
    let m = state_media();
    let mut rest = host.as_str();
    loop {
        if let Some(c) = m.get(rest) {
            return Some(c);
        }
        rest = rest.split_once('.')?.1;
    }
}

fn under(host: &str, sites: &[&str]) -> bool {
    sites.iter().any(|s| host == *s || host.strip_suffix(s).is_some_and(|h| h.ends_with('.')))
}

/// Works that retell what others reported.
const REFERENCE: &[&str] = &["wikipedia.org", "wikidata.org", "britannica.com"];
const SOCIAL: &[&str] = &[
    "bsky.app", "x.com", "twitter.com", "facebook.com", "instagram.com", "threads.net", "threads.com", "tiktok.com", "t.me", "weibo.com", "truthsocial.com", "mastodon.social",
];
const FORUM: &[&str] = &["reddit.com", "news.ycombinator.com"];
/// Sites whose subdomains belong to different people.
const HOSTS: &[&str] = &["substack.com", "wordpress.com", "blogspot.com", "medium.com", "github.io"];

/// What kind of source an address is, and whether it is first-hand material itself. What
/// the address doesn't tell is taken from the model's label, which never makes it first-hand.
fn kind(url: &str, host: &str, claimed: &str) -> (&'static str, bool) {
    match news_forensics::primary_kind(url) {
        Some("research") => return ("research", true),
        Some("government" | "intergovernmental" | "court") if state_of(host).is_none() => return ("official", true),
        _ => {}
    }
    if under(host, REFERENCE) {
        return ("reference", false);
    }
    if under(host, SOCIAL) {
        return ("social", false);
    }
    if under(host, FORUM) {
        return ("forum", false);
    }
    let known = ["official", "blog", "social", "forum", "research"].into_iter().find(|k| *k == claimed);
    (known.unwrap_or("news"), false)
}

/// What the program knows of a source: `type`, `primary` (first-hand material), `state` (run
/// by a government) with its `country`, and the news `agency` whose report it prints.
pub fn facts(url: &str, host: &str, country: &str, text: &str, author: &str, claimed: &str) -> Value {
    let (kind, primary) = kind(url, host, claimed);
    let state = state_of(host);
    json!({
        "type": kind,
        "primary": primary,
        "state": state.is_some(),
        "country": if country.is_empty() { state.unwrap_or("") } else { country },
        "agency": news_forensics::wire_report(host, text, author),
    })
}

/// Whose voice a source is by its address: the outlet, or the account of a post.
fn speaker(r: &Value) -> String {
    let site = r["site"].as_str().unwrap_or("").trim_start_matches("www.").to_ascii_lowercase();
    if under(&site, SOCIAL) {
        let url = r["url"].as_str().unwrap_or("");
        let path = url.split("://").nth(1).and_then(|u| u.split_once('/')).map_or("", |x| x.1);
        let mut parts = path.split(['/', '?', '#']).filter(|p| !p.is_empty() && *p != "profile");
        let account = parts.next().unwrap_or("").trim_start_matches('@').trim_start_matches("www.").to_ascii_lowercase();
        // An outlet's own account is the outlet (bsky.app/profile/www.cgtn.com).
        return if account.contains('.') && !account.ends_with(".bsky.social") { news_forensics::registrable(&account) } else { format!("{site}/{account}") };
    }
    if site.is_empty() || under(&site, HOSTS) { site } else { news_forensics::registrable(&site) }
}

/// Whether a source only retells what others reported. Stories from before the program set the
/// types can call an encyclopedia research, so its address decides too.
pub fn retells(r: &Value) -> bool {
    r["type"] == "reference" || under(r["site"].as_str().unwrap_or("").trim_start_matches("www."), REFERENCE)
}

/// Whether two sources are one voice: the same outlet, one agency's report, one text or
/// headline, or outlets of one government. Which government is taken from the list and not
/// from the source's own mark, which a model set in older stories.
fn same_voice(a: (usize, &Value), b: (usize, &Value)) -> bool {
    let ((i, a), (j, b)) = (a, b);
    let copy = |r: &Value| r["copyOf"].as_u64().map(|k| k as usize);
    let text = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_string();
    let (sa, sb) = (speaker(a), speaker(b));
    let (ga, gb) = (text(a, "agency"), text(b, "agency"));
    let state = |r: &Value| state_of(r["site"].as_str().unwrap_or(""));
    (!sa.is_empty() && sa == sb)
        || copy(a) == Some(j)
        || copy(b) == Some(i)
        || (copy(a).is_some() && copy(a) == copy(b))
        || (!ga.is_empty() && ga == gb)
        || (state(a).is_some() && state(a) == state(b))
        || crate::crawl::direct::same_headline(&text(a, "title"), &text(b, "title"))
}

/// The voice behind each of these sources (numbers from 1): sources with the same number are
/// not independent of each other. An article that could not be opened is no voice: its headline
/// shows a claim, not what supports it. A reference work is none beside others, because it
/// retells them.
pub fn voices(nums: &[usize], refs: &[Value]) -> HashMap<usize, usize> {
    let mut read: Vec<(usize, &Value)> = nums.iter().filter_map(|n| Some((*n, refs.get(n.wrapping_sub(1))?))).filter(|(_, r)| r["read"] != false).collect();
    read.sort_by_key(|x| x.0);
    read.dedup_by_key(|x| x.0);
    if read.iter().any(|(_, r)| !retells(r)) {
        read.retain(|(_, r)| !retells(r));
    }
    let mut groups = news_forensics::Groups::new(read.len());
    for i in 0..read.len() {
        for j in i + 1..read.len() {
            if same_voice(read[i], read[j]) {
                groups.join(i + 1, j + 1);
            }
        }
    }
    read.iter().enumerate().map(|(k, (n, _))| (*n, groups.find(k + 1))).collect()
}

/// How many of these sources are independent of each other.
pub fn count(nums: &[usize], refs: &[Value]) -> usize {
    voices(nums, refs).into_values().collect::<HashSet<_>>().len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_runs_an_outlet_is_not_asked_of_a_model() {
        let of = |host: &str, claimed: &str| facts(&format!("https://{host}/a/story-of-today"), host, "", "", "", claimed);
        assert_eq!(of("nytimes.com", "news")["state"], false);
        assert_eq!((of("english.news.cn", "news")["state"].clone(), of("english.news.cn", "news")["country"].clone()), (json!(true), json!("china")));
        assert_eq!(state_of("notrt.com"), None);
        assert_eq!(state_of("bbc.co.uk"), None);
        // The Cuba story of 31 December counted Wikipedia as an original record.
        assert_eq!((of("en.wikipedia.org", "research")["type"].clone(), of("en.wikipedia.org", "research")["primary"].clone()), (json!("reference"), json!(false)));
        assert_eq!((of("bbc.com", "official")["type"].clone(), of("bbc.com", "official")["primary"].clone()), (json!("official"), json!(false)));
        assert_eq!((of("federalreserve.gov", "news")["type"].clone(), of("federalreserve.gov", "news")["primary"].clone()), (json!("official"), json!(true)));
        assert_eq!(of("spa.gov.sa", "official")["primary"], false, "a state news agency is press, not a record");
        assert_eq!(of("example.org", "vibes")["type"], "news");
        for l in include_str!("state_media.tsv").lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = l.split('\t').collect();
            assert_eq!(f.len(), 3, "{l}");
            assert_eq!(crate::crawl::rivals::canon(f[1]), f[1], "{l}");
        }
    }

    #[test]
    fn one_report_is_one_source_however_many_print_it() {
        let r = |site: &str, title: &str, more: Value| {
            let mut v = json!({"site": site, "title": title, "url": format!("https://{site}/x"), "type": "news", "read": true, "state": false, "country": "", "agency": null});
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let refs = vec![
            r("npr.org", "Russia and Ukraine enter a two-day ceasefire", json!({"agency": "AP"})),
            r("apnews.com", "Truce begins at midnight as prisoners go home", json!({"agency": "AP"})),
            r("meduza.io", "What the New Year pause means for the front", json!({})),
            r("rt.com", "Kremlin confirms holiday silence on all lines", json!({"state": true, "country": "russia"})),
            r("tass.com", "Moscow keeps its word, ministry says", json!({"state": true, "country": "russia"})),
            r("cgtn.com", "Beijing welcomes the pause in fighting", json!({"state": true, "country": "china"})),
            r("en.wikipedia.org", "2026 ceasefire", json!({"type": "reference"})),
            r("lemonde.fr", "Une trêve de deux jours", json!({"read": false})),
            r("bsky.app", "Our correspondent on the truce", json!({"url": "https://bsky.app/profile/www.cgtn.com/post/1", "type": "social"})),
            r("bsky.app", "A quiet night here in Kharkiv", json!({"url": "https://bsky.app/profile/olena.bsky.social/post/2", "type": "social"})),
            r("world.meduza.io", "Letters from readers", json!({"copyOf": 5})),
        ];
        assert_eq!(count(&[1, 2], &refs), 1, "two that carry one agency's report");
        assert_eq!(count(&[1, 3], &refs), 2);
        assert_eq!(count(&[4, 5], &refs), 1, "one government");
        assert_eq!(count(&[4, 6], &refs), 2, "two governments");
        assert_eq!(count(&[3, 7], &refs), 1, "a reference work retells the others");
        assert_eq!(count(&[7], &refs), 1);
        assert_eq!(count(&[3, 8], &refs), 1, "an article that was not opened");
        assert_eq!(count(&[8], &refs), 0);
        assert_eq!(count(&[6, 9], &refs), 1, "an outlet and its own account");
        assert_eq!(count(&[9, 10], &refs), 2, "two accounts of one network");
        assert_eq!(count(&[3, 11, 5], &refs), 1, "each joined to the next");
        assert_eq!(count(&[3, 3, 99, 0], &refs), 1);
        assert_eq!(count(&[], &refs), 0);
    }

    #[test]
    fn what_a_model_once_marked_does_not_join_private_outlets() {
        let refs = [
            json!({"site": "motherjones.com", "title": "Most Americans oppose the strikes", "state": true, "country": "united states"}),
            json!({"site": "washingtonexaminer.com", "title": "Insiders leaked weapons intelligence", "state": true, "country": "united states"}),
            json!({"site": "en.wikipedia.org", "title": "2026 attack", "type": "research", "primary": true}),
            json!({"site": "rt.com", "title": "Moscow condemns the strikes"}),
            json!({"site": "tass.com", "title": "Ministry calls for calm"}),
        ];
        assert_eq!(count(&[1, 2], &refs), 2);
        assert_eq!(count(&[1, 3], &refs), 1, "an encyclopedia, whatever it was called");
        assert_eq!(count(&[4, 5], &refs), 1, "one government, marked or not");
    }
}
