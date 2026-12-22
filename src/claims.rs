//! "Check this claim": a claim weighed against the stories Altera News has already
//! analysed. It finds the published point that says the same thing and reports how
//! that analysis treats it: confirmed (independent sources agree), disputed (sides
//! report it differently) or unsupported (no independent evidence, or no coverage).
//! It reads only published analyses and calls no model, so any site may call it.
//!
//!   GET /api/check?claim=...

use serde_json::{Value, json};
use std::collections::HashSet;

/// How much of the claim's words a point must share to count as the same claim.
const MIN_COVER: f64 = 0.6;
/// Words a claim needs before it can match anything.
const MIN_WORDS: usize = 2;

const STOP: &[&str] = &[
    "the", "and", "for", "are", "was", "were", "has", "have", "had", "that", "this", "these", "those", "with", "from", "into", "onto",
    "its", "his", "her", "their", "they", "them", "she", "him", "you", "your", "our", "not", "but", "can", "will", "would",
    "could", "should", "been", "being", "than", "then", "there", "here", "what", "which", "who", "whom", "when", "where", "why",
    "how", "all", "any", "some", "more", "most", "such", "only", "also", "very", "over", "under", "about", "after", "before",
    "said", "says", "say", "claim", "claims", "claimed", "is", "it", "of", "to", "in", "on", "at", "by", "as", "an", "or", "be",
];

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af)
}

/// A text's words, lower-cased, without the common ones; CJK text by pairs of characters.
pub fn words(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        let w = raw.to_lowercase();
        if w.is_empty() {
            continue;
        }
        if w.chars().any(cjk) {
            let cs: Vec<char> = w.chars().collect();
            if cs.len() == 1 {
                out.insert(w);
            }
            for p in cs.windows(2) {
                out.insert(p.iter().collect());
            }
            continue;
        }
        let digits = w.chars().all(|c| c.is_ascii_digit());
        if !digits && (w.chars().count() < 3 || STOP.contains(&w.as_str())) {
            continue;
        }
        // "tariffs" and "tariff" are one word.
        let w = if !digits && w.chars().count() > 4 && w.ends_with('s') && !w.ends_with("ss") { w[..w.len() - 1].to_string() } else { w };
        out.insert(w);
    }
    out
}

/// The share of the claim's words that `text` has.
fn cover(claim: &HashSet<String>, text: &str) -> f64 {
    if claim.is_empty() {
        return 0.0;
    }
    let t = words(text);
    claim.iter().filter(|w| t.contains(*w)).count() as f64 / claim.len() as f64
}

/// The words to look for in storage: the longest few, longest first.
pub fn search_words(claim: &str) -> Vec<String> {
    let mut w: Vec<String> = words(claim).into_iter().collect();
    w.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
    w.truncate(8);
    w
}

/// One published point that may say the same as the claim.
struct Hit {
    verdict: &'static str,
    note: &'static str,
    score: f64,
    text: String,
    refs: Vec<u64>,
}

fn refs_of(v: &Value) -> Vec<u64> {
    v["refs"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect()
}

/// Every point of one story that could match, with what each one would mean.
fn points(d: &Value, claim: &HashSet<String>) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut add = |verdict, note, text: &str, refs: Vec<u64>| {
        let score = cover(claim, text);
        if score >= MIN_COVER {
            out.push(Hit { verdict, note, score, text: text.to_string(), refs });
        }
    };
    for p in d["confirmed"].as_array().into_iter().flatten() {
        add("confirmed", "Independent sources in this story agree on it.", p["text"].as_str().unwrap_or(""), refs_of(p));
    }
    for p in d["happened"].as_array().into_iter().flatten() {
        let (verdict, note) = if p["weight"] == "high" {
            ("confirmed", "Reported with primary records or by independent sources.")
        } else {
            ("unsupported", "Reported, but by one source or one side only.")
        };
        add(verdict, note, p["text"].as_str().unwrap_or(""), refs_of(p));
    }
    for p in d["disputed"].as_array().into_iter().flatten() {
        let claims = p["claims"].as_array().cloned().unwrap_or_default();
        let mut refs: Vec<u64> = claims.iter().flat_map(refs_of).collect();
        refs.dedup();
        let says: Vec<String> = claims.iter().filter_map(|c| c["says"].as_str().map(str::to_string)).collect();
        let text = std::iter::once(p["text"].as_str().unwrap_or("").to_string()).chain(says).collect::<Vec<_>>().join(" ");
        add("disputed", "The sides in this story report it differently.", &text, refs);
    }
    // The case for and against: an argument one side makes, with the other side's
    // reply when there is one. Both sides on record make it disputed.
    for side in ["caseFor", "caseAgainst"] {
        for p in d[side].as_array().into_iter().flatten() {
            let rb = &p["rebuttal"];
            let reply = rb["text"].as_str().unwrap_or("").trim();
            let mut refs = refs_of(p);
            refs.extend(refs_of(rb));
            refs.dedup();
            let (verdict, note) = if reply.is_empty() {
                ("unsupported", "One side argues it in this story; the other side does not answer it.")
            } else {
                ("disputed", "One side argues it in this story and the other side replies.")
            };
            let text = format!("{} {}", p["text"].as_str().unwrap_or(""), reply);
            add(verdict, note, &text, refs);
        }
    }
    for p in d["unknowns"].as_array().into_iter().flatten() {
        add("unsupported", "This story lists it as not established yet.", p["text"].as_str().unwrap_or(""), refs_of(p));
    }
    out
}

/// A source as other sites see it: outlet, country and link.
fn source(d: &Value, n: u64) -> Option<Value> {
    let r = d["refs"].as_array()?.get(n.checked_sub(1)? as usize)?;
    Some(json!({"outlet": r["outlet"], "country": r["country"], "rival": r["rival"], "url": r["url"]}))
}

/// The claim weighed against `stories` (id, title and analysis of each).
pub fn check(claim: &str, stories: &[(String, String, Value)], public_url: &str) -> Value {
    let cw = words(claim);
    let method = "Matched against the analyses Altera News has published, which weigh reporting from rival countries. Altera News does not rule on claims itself: the verdict says how its sources treat the claim.";
    if cw.len() < MIN_WORDS {
        return json!({"claim": claim, "verdict": "unsupported", "basis": "too_short",
            "note": "The claim is too short to match. Give it as a full sentence.", "sources": [], "method": method});
    }
    let mut hits: Vec<(Hit, usize)> = Vec::new();
    for (i, (_, _, d)) in stories.iter().enumerate() {
        for h in points(d, &cw) {
            hits.push((h, i));
        }
    }
    // Best match first; on a tie, the more cautious verdict.
    let rank = |v: &str| match v {
        "disputed" => 0,
        "unsupported" => 1,
        _ => 2,
    };
    hits.sort_by(|(a, _), (b, _)| b.score.total_cmp(&a.score).then(rank(a.verdict).cmp(&rank(b.verdict))));
    let base = public_url.trim_end_matches('/');
    let shown = |h: &Hit, i: usize| {
        let (id, title, d) = &stories[i];
        json!({"verdict": h.verdict, "point": h.text, "match": (h.score * 100.0).round() / 100.0,
            "story": {"id": id, "title": title, "link": format!("{base}/story/{id}")},
            "sources": h.refs.iter().filter_map(|n| source(d, *n)).take(8).collect::<Vec<_>>()})
    };
    let Some((best, i)) = hits.first() else {
        return json!({"claim": claim, "verdict": "unsupported", "basis": "no_coverage",
            "note": "No story Altera News has analysed reports this claim. That is not evidence against it.", "sources": [], "method": method});
    };
    let mut out = shown(best, *i);
    out["claim"] = json!(claim);
    out["basis"] = json!("matched");
    out["note"] = json!(best.note);
    out["method"] = json!(method);
    let others: Vec<Value> = hits.iter().skip(1).filter(|(_, j)| j != i).take(2).map(|(h, j)| shown(h, *j)).collect();
    if !others.is_empty() {
        out["others"] = json!(others);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story() -> (String, String, Value) {
        let d = json!({
            "refs": [
                {"outlet": "CBS News", "country": "United States", "rival": false, "url": "https://cbs.example/1"},
                {"outlet": "Xinhua", "country": "China", "rival": true, "url": "https://xinhua.example/2"},
                {"outlet": "TASS", "country": "Russia", "rival": true, "url": "https://tass.example/3"}
            ],
            "confirmed": [{"text": "Senator Slotkin introduced a bill setting 18-year term limits for Supreme Court justices.", "refs": [1, 2]}],
            "disputed": [{"text": "Whether the bill would force sitting justices off the Court",
                          "claims": [{"by": "critics", "says": "It would remove Alito and Thomas", "refs": [3]},
                                     {"by": "sponsors", "says": "It applies only to future justices", "refs": [1]}]}],
            "unknowns": [{"text": "Whether the Senate will hold a vote on the term limits bill this year", "refs": []}]
        });
        ("2026-12-22-slotkin".into(), "Slotkin bill".into(), d)
    }

    #[test]
    fn verdicts() {
        let s = [story()];
        let c = check("Slotkin introduced a bill for 18-year Supreme Court term limits", &s, "https://news.example/");
        assert_eq!(c["verdict"], "confirmed", "{c}");
        assert_eq!(c["story"]["link"], "https://news.example/story/2026-12-22-slotkin");
        assert_eq!(c["sources"].as_array().unwrap().len(), 2);
        assert_eq!(c["sources"][1]["outlet"], "Xinhua");

        let d = check("The bill would force Alito and Thomas off the Court", &s, "https://news.example");
        assert_eq!(d["verdict"], "disputed", "{d}");
        assert_eq!(d["sources"].as_array().unwrap().len(), 2);

        let u = check("The Senate will vote on the term limits bill this year", &s, "https://news.example");
        assert_eq!(u["verdict"], "unsupported", "{u}");
        assert_eq!(u["basis"], "matched");
    }

    #[test]
    fn no_coverage_is_not_a_refutation() {
        let s = [story()];
        let c = check("Volcano erupts near Reykjavik airport", &s, "https://news.example");
        assert_eq!(c["verdict"], "unsupported");
        assert_eq!(c["basis"], "no_coverage");
        assert_eq!(check("the", &s, "x")["basis"], "too_short");
        assert_eq!(check("Volcano erupts", &[], "x")["basis"], "no_coverage");
    }

    #[test]
    fn a_debated_argument_is_disputed() {
        let d = json!({
            "refs": [
                {"outlet": "The Star", "country": "Malaysia", "rival": false, "url": "https://star.example/1"},
                {"outlet": "TradingView", "country": "Taiwan", "rival": true, "url": "https://tv.example/2"}
            ],
            "caseFor": [{"text": "Huawei's Kirin 9000S processor, manufactured domestically on a 7nm FinFET process by SMIC, demonstrates China has already achieved advanced-node production despite US export controls.",
                         "refs": [1],
                         "rebuttal": {"by": "IO Fund", "text": "The 7nm chip relies on deprecated DUV equipment and yields remain low.", "refs": [2]}}],
            "caseAgainst": [{"text": "China's macroeconomic weakness undermines the fiscal capacity to sustain semiconductor subsidies.", "refs": [1]}]
        });
        let s = [("2026-12-16-china".to_string(), "China seeks advances".to_string(), d)];
        let c = check("China already makes 7nm chips despite US export controls", &s, "https://news.example");
        assert_eq!(c["verdict"], "disputed", "{c}");
        assert_eq!(c["basis"], "matched");
        let outlets: Vec<&str> = c["sources"].as_array().unwrap().iter().filter_map(|x| x["outlet"].as_str()).collect();
        assert_eq!(outlets, ["The Star", "TradingView"]);

        let u = check("Macroeconomic weakness undermines China's semiconductor subsidies", &s, "https://news.example");
        assert_eq!(u["verdict"], "unsupported", "{u}");
        assert_eq!(u["basis"], "matched");
    }

    #[test]
    fn word_forms() {
        let w = words("Tariffs on the U.S. steel, 25% and 日本経済");
        assert!(w.contains("tariff") && w.contains("steel") && w.contains("25"));
        assert!(w.contains("日本") && w.contains("経済") && !w.contains("the"));
        assert_eq!(search_words("a big bigger biggest")[0], "biggest");
    }
}
