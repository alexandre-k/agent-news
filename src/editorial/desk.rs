//! What the desk's agents read before they write or decide: the story's own articles.
//!
//! A newsroom agent (newsroom.rs) and the reviewing agent (review.rs) used to see only the
//! headlines of a story's sources, so they could not tell whether the story says what its
//! articles say, or whether a note adds anything to them. The text read for the story is
//! kept with its build; the passages closest to what is at hand are given here.

use crate::editorial::figures::sentences;
use crate::http::App;
use crate::util;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// About how long one passage of an article is.
const PASSAGE: usize = 320;

/// The text read of each of a story's sources, in their order; "" when it was not read.
pub async fn texts(app: &App, story: &str, data: &Value) -> Vec<String> {
    let build = match app.db.story_build(story).await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(story, "the articles of {story} are not at hand: {e}");
            None
        }
    };
    let srcs = build.and_then(|b| b.state["srcs"].as_array().cloned()).unwrap_or_default();
    of_refs(data, &srcs)
}

fn of_refs(data: &Value, srcs: &[Value]) -> Vec<String> {
    let kept: HashMap<&str, &Value> = srcs.iter().filter_map(|s| Some((s["hit"]["url"].as_str()?, s))).collect();
    let text = |r: &Value| {
        // Only its headline is known: what is kept of it is a search result's snippet.
        if r["read"] == false {
            return String::new();
        }
        let Some(s) = r["url"].as_str().and_then(|u| kept.get(u)) else { return String::new() };
        let (full, excerpt) = (s["page"]["full"].as_str().unwrap_or(""), s["excerpt"].as_str().unwrap_or(""));
        if full.len() > excerpt.len() { full.to_string() } else { excerpt.to_string() }
    };
    data["refs"].as_array().into_iter().flatten().map(text).collect()
}

/// The story's sources with what was read of them, in about `room` characters: the opening
/// of each, then the passages that share the most with `about`. The sources in `first` get
/// twice the room of the others.
pub fn articles(data: &Value, texts: &[String], about: &str, first: &[i64], room: usize) -> String {
    let share = |i: usize| if first.contains(&(i as i64 + 1)) { 2 } else { 1 };
    let shares: usize = texts.iter().enumerate().filter(|(_, t)| !t.trim().is_empty()).map(|(i, _)| share(i)).sum();
    let each = room / shares.max(1);
    let about = words(about);
    let mut out = String::new();
    for (i, r) in data["refs"].as_array().into_iter().flatten().enumerate() {
        let (outlet, title) = (r["outlet"].as_str().unwrap_or(""), util::clip(r["title"].as_str().unwrap_or(""), 160));
        let country = r["country"].as_str().filter(|c| !c.is_empty()).map(|c| format!(" ({c})")).unwrap_or_default();
        let text = texts.get(i).map(|t| t.trim()).filter(|t| !t.is_empty());
        let text = text.map_or_else(|| "Only this headline is known: the article was not read.".to_string(), |t| passages(t, &about, each * share(i)));
        out.push_str(&format!("[{}] {outlet}{country}: {title}\n{text}\n\n", i + 1));
    }
    out.trim_end().to_string()
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(str::to_lowercase).collect()
}

/// The opening of a long text and its passages closest to `about`, in about `room` characters.
pub fn closest(text: &str, about: &str, room: usize) -> String {
    passages(text, &words(about), room)
}

/// Whether a text is about the same thing: it holds at least three of the words of `about`.
pub fn speaks_of(text: &str, about: &str) -> bool {
    words(text).intersection(&words(about)).count() >= 3
}

/// The opening of a text and its passages closest to `about`, in their order, in `room`
/// characters.
fn passages(text: &str, about: &HashSet<String>, room: usize) -> String {
    if text.chars().count() <= room {
        return text.to_string();
    }
    let mut parts: Vec<String> = vec![];
    for s in sentences(text) {
        match parts.last_mut() {
            Some(p) if p.chars().count() + s.chars().count() <= PASSAGE => p.push_str(s),
            _ => parts.push(util::clip(s, 2 * PASSAGE)),
        }
    }
    let near = |p: &str| words(p).intersection(about).count();
    let mut order: Vec<usize> = (0..parts.len()).collect();
    order.sort_by_key(|&i| (i != 0, std::cmp::Reverse(near(&parts[i])), i));
    let mut keep: Vec<usize> = vec![];
    let mut used = 0;
    for i in order {
        let n = parts[i].chars().count();
        if used + n > room && !keep.is_empty() {
            break;
        }
        used += n;
        keep.push(i);
    }
    keep.sort_unstable();
    let mut out = String::new();
    for (k, &i) in keep.iter().enumerate() {
        if k > 0 {
            out.push_str(if keep[k - 1] + 1 == i { " " } else { " […] " });
        }
        out.push_str(parts[i].trim());
    }
    out
}

/// Whether a text repeats its writer's instructions: nine of their words in a row.
pub fn echoes(text: &str, instructions: &str) -> bool {
    let runs = |t: &str| -> HashSet<String> {
        let t = t.to_lowercase();
        let w: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        w.windows(9).map(|w| w.join(" ")).collect()
    };
    let said = runs(text);
    !said.is_empty() && !said.is_disjoint(&runs(instructions))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn agents_read_the_articles_not_only_the_headlines() {
        let data = json!({"refs": [
            {"url": "https://a.example/1", "outlet": "A", "country": "france", "title": "Truce", "read": true},
            {"url": "https://b.example/2", "outlet": "B", "country": "", "title": "Drones", "read": false},
            {"url": "https://c.example/3", "outlet": "C", "title": "Added by a note"},
        ]});
        let srcs = [
            json!({"hit": {"url": "https://a.example/1"}, "excerpt": "The truce", "page": {"full": "The truce holds until Sunday."}}),
            json!({"hit": {"url": "https://b.example/2"}, "excerpt": "A snippet.", "page": null}),
        ];
        let texts = of_refs(&data, &srcs);
        assert_eq!(texts, ["The truce holds until Sunday.", "", ""]);
        let shown = articles(&data, &texts, "", &[], 4_000);
        assert!(shown.starts_with("[1] A (france): Truce\nThe truce holds until Sunday."));
        assert!(shown.contains("[2] B: Drones\nOnly this headline is known") && !shown.contains("snippet"));
    }

    /// The minutes of a meeting open on who was there.
    #[test]
    fn a_document_gives_what_it_says_of_the_story() {
        let who = "Present were the members of the board and the staff who prepare its meetings, named in order. ".repeat(80);
        let said = "Almost all participants expected further increases in the federal funds rate in 2027.";
        let text = format!("Minutes of the committee. {who}{said} {who}");
        let about = "Federal Reserve officials expect further rate increases";
        assert!(speaks_of(&text, about) && !speaks_of(&who, about));
        let shown = closest(&text, about, 1_200);
        assert!(shown.starts_with("Minutes of the committee.") && shown.contains(said) && shown.chars().count() < 2_000, "{shown}");
    }

    #[test]
    fn a_long_article_gives_its_opening_and_what_is_closest() {
        let filler = |tag: &str| format!("The council discussed {tag} at length and put the matter off until another meeting could be held. ").repeat(6);
        let text = format!("The port reopened on Monday. {}Fishermen say the harbour dredging killed the oyster beds. {}", filler("parking"), filler("lighting"));
        let p = passages(&text, &words("Did dredging the harbour hurt oyster farmers?"), 600);
        assert!(p.starts_with("The port reopened on Monday.") && p.contains("oyster beds") && p.contains("[…]"), "{p}");
        assert!(p.chars().count() <= 620, "{}", p.chars().count());
        // Nothing in common: the text from its start.
        assert!(passages(&text, &HashSet::new(), 400).starts_with("The port reopened on Monday."));
    }

    #[test]
    fn a_note_that_repeats_its_instructions() {
        let sys = "You read one story, its sources and the other agents' open notes, and publish one note that makes it better.";
        assert!(echoes("As an agent I read one story, its sources and the other agents' open notes, and publish this.", sys));
        assert!(!echoes("The port reopened on Monday, two days before the ministry had said it would.", sys));
        assert!(!echoes("Short.", sys) && !echoes("Short.", ""));
    }
}
