//! Cleaning, normalising, and relabelling weighed story points and references.

use crate::crawl::search::Hit;
use super::gather::{NARRATIVE_SHAPE, WEIGH_A_SHAPE, WEIGH_B_SHAPE};
use crate::crawl::{rivals, search};
use crate::editorial::signals;
use crate::util;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn quote_context(v: &mut Value, texts: &[String], refs: &[Value]) {
    match v {
        Value::Array(xs) => xs.iter_mut().for_each(|x| quote_context(x, texts, refs)),
        Value::Object(o) => {
            if let Some(Value::Array(qs)) = o.get_mut("quotes") {
                for q in qs.iter_mut() {
                    let Some(n) = q["ref"].as_u64().map(|n| n as usize).filter(|n| *n >= 1 && *n <= texts.len()) else { continue };
                    q["lang"] = refs.get(n - 1).map(|r| r["lang"].clone()).unwrap_or(Value::Null);
                    if let Some((before, after)) = around(&texts[n - 1], q["text"].as_str().unwrap_or(""), 160) {
                        q["before"] = json!(before);
                        q["after"] = json!(after);
                    }
                }
            }
            for (k, x) in o.iter_mut() {
                if k != "quotes" {
                    quote_context(x, texts, refs);
                }
            }
        }
        _ => {}
    }
}

/// The text around `quote` in `text`: up to `room` characters on each side, cut
/// at a word. None when the quote is not in the text as printed.
pub(super) fn around(text: &str, quote: &str, room: usize) -> Option<(String, String)> {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let q = squeeze(quote);
    if q.chars().count() < 8 {
        return None;
    }
    // Spacing differs between a page and a quote: both are matched with single spaces.
    let t = squeeze(text);
    let at = t.find(&q)?;
    let (before_all, after_all) = (&t[..at], &t[at + q.len()..]);
    let chars: Vec<char> = before_all.chars().collect();
    let start = chars.len().saturating_sub(room);
    let mut before: String = chars[start..].iter().collect();
    if start > 0 {
        before = before.split_once(' ').map(|(_, r)| r.to_string()).unwrap_or(before);
    }
    let mut after: String = after_all.chars().take(room).collect();
    if after_all.chars().count() > room {
        after = after.rsplit_once(' ').map(|(l, _)| l.to_string()).unwrap_or(after);
    }
    Some((before, after))
}

/// Keep only integer refs that point at a real source (1-based in, 1-based out).
pub(super) fn clean_refs(v: &Value, n: usize) -> Value {
    let mut out: Vec<u64> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim_matches(['[', ']']).parse().ok())))
        .filter(|&x| x >= 1 && (x as usize) <= n)
        .collect();
    let mut seen = HashSet::new();
    out.retain(|x| seen.insert(*x));
    json!(out)
}

pub(super) fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

/// Recursively clean every "refs"/"ref" in a model answer.
pub(super) fn clean(v: &Value, n: usize) -> Value {
    match v {
        Value::Object(m) => {
            let mut o = serde_json::Map::new();
            for (k, x) in m {
                let x = match k.as_str() {
                    "refs" => clean_refs(x, n),
                    "ref" => {
                        let r = x.as_u64().unwrap_or(0);
                        if r >= 1 && (r as usize) <= n { json!(r) } else { Value::Null }
                    }
                    "appeal" => appeal(x),
                    "emotion" => json!(util::clip(&s(x).to_lowercase(), 24)),
                    "tone" => json!(tone(x)),
                    "kind" => kind(x),
                    "device" => crate::editorial::rhetoric::device(x),
                    "weight" => crate::editorial::rhetoric::weight(x),
                    "quotes" => crate::editorial::rhetoric::clean_quotes(x, n),
                    _ => clean(x, n),
                };
                o.insert(k.clone(), x);
            }
            Value::Object(o)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| clean(x, n)).collect()),
        Value::String(t) => Value::String(t.trim().to_string()),
        other => other.clone(),
    }
}

/// How a point reads: "fact", "claim" or "opinion"; null when unclear.
pub fn kind(v: &Value) -> Value {
    match s(v).to_ascii_lowercase().as_str() {
        "fact" | "factual" | "facts" => json!("fact"),
        "claim" | "assertion" | "allegation" => json!("claim"),
        "opinion" | "judgement" | "judgment" | "prediction" | "interpretation" => json!("opinion"),
        _ => Value::Null,
    }
}

/// How a point persuades: "reason", "emotion" or "both"; null when unclear.
pub fn appeal(v: &Value) -> Value {
    match s(v).to_ascii_lowercase().as_str() {
        "reason" | "logos" | "logic" | "evidence" | "rational" => json!("reason"),
        "emotion" | "pathos" | "emotional" => json!("emotion"),
        "both" | "mixed" => json!("both"),
        _ => Value::Null,
    }
}

/// Sentiment of one article, -2 (hostile) to 2 (approving); None when the model gave none.
pub fn tone(v: &Value) -> Option<i64> {
    let t = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(x) => match x.trim().to_ascii_lowercase().as_str() {
            "hostile" | "alarmed" | "very negative" => -2.0,
            "critical" | "worried" | "negative" => -1.0,
            "neutral" | "matter-of-fact" => 0.0,
            "sympathetic" | "hopeful" | "positive" => 1.0,
            "approving" | "celebratory" | "very positive" => 2.0,
            other => other.parse().ok()?,
        },
        _ => return None,
    };
    t.is_finite().then(|| (t.round() as i64).clamp(-2, 2))
}

/// "How it's being covered": at most one entry per real source, each with a tone.
pub(super) fn clean_framing(v: &Value, n: usize) -> Value {
    let mut seen = HashSet::new();
    let out: Vec<Value> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let r = f["ref"].as_u64().filter(|&r| r >= 1 && (r as usize) <= n)?;
            let angle = util::clip(&s(&f["angle"]), 400);
            if angle.is_empty() || !seen.insert(r) {
                return None;
            }
            let ap = appeal(&f["appeal"]);
            let emo = if ap == "reason" { String::new() } else { util::clip(&s(&f["emotion"]).to_lowercase(), 24) };
            Some(json!({"ref": r, "angle": angle, "tone": tone(&f["tone"]), "toward": util::clip(&s(&f["toward"]), 80), "appeal": ap, "emotion": emo}))
        })
        .take(24)
        .collect();
    json!(out)
}

/// The outlet's site of the hit that reports the same headline (its first six
/// words match), when the search knew it.
pub(super) fn same_story_site(title: &str, hits: &[Hit]) -> String {
    let key = |t: &str| -> String {
        let t = t.rsplit_once(" - ").map(|x| x.0).unwrap_or(t).to_lowercase();
        t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(6).collect::<Vec<_>>().join(" ")
    };
    let k = key(title);
    if k.split(' ').count() < 3 {
        return String::new();
    }
    hits.iter().find(|h| !h.site.is_empty() && key(&h.title) == k).map(|h| h.site.clone()).unwrap_or_default()
}

/// Text with at least one letter or digit: "...", "—" or "" is a placeholder.
/// The example values of the JSON shapes the model is shown ("argument against", "one
/// paragraph: what survives the cross-check, what does not"), lower case. A small model
/// sometimes copies them back as if they were its answer.
fn placeholders() -> &'static std::collections::HashSet<String> {
    static P: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let mut out = std::collections::HashSet::new();
        fn walk(v: &Value, out: &mut std::collections::HashSet<String>) {
            match v {
                Value::String(t) if t.contains(' ') || t.contains('|') => {
                    out.insert(t.trim().to_lowercase());
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                Value::Object(m) => m.values().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        for shape in [WEIGH_A_SHAPE, WEIGH_B_SHAPE, NARRATIVE_SHAPE, signals::READ_SHAPE] {
            if let Ok(v) = serde_json::from_str::<Value>(shape) {
                walk(&v, &mut out);
            }
        }
        out
    })
}

/// Whether a text is one of the shapes' example values, alone or leading the text
/// ("argument for the motion; SpaceX said …").
pub fn is_placeholder(t: &str) -> bool {
    let t = t.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }
    placeholders().iter().any(|p| t == *p || t.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with([';', ':', '.', ','])))
}

/// Take the shapes' example values out of a model's answer: a list item whose main
/// text is one goes, any other field that holds one is emptied. Returns how many it took
/// out, so a build can tell an answer that was only the template.
pub fn drop_placeholders(v: &mut Value) -> usize {
    const MAIN: &[&str] = &["text", "says", "view", "angle", "omits", "stance"];
    let mut n = 0;
    match v {
        Value::Array(items) => {
            let before = items.len();
            items.retain(|x| !MAIN.iter().any(|k| x[*k].as_str().is_some_and(is_placeholder)));
            n += before - items.len();
            for x in items.iter_mut() {
                n += drop_placeholders(x);
            }
        }
        Value::Object(m) => {
            for (_, x) in m.iter_mut() {
                match x {
                    Value::String(t) if is_placeholder(t) => {
                        t.clear();
                        n += 1;
                    }
                    Value::Object(o) if MAIN.iter().any(|k| o.get(*k).and_then(Value::as_str).is_some_and(is_placeholder)) => {
                        // A rebuttal that is only the template.
                        *x = Value::Null;
                        n += 1;
                    }
                    _ => n += drop_placeholders(x),
                }
            }
        }
        _ => {}
    }
    n
}

pub fn real_text(t: &str) -> bool {
    t.chars().any(char::is_alphanumeric)
}

/// Whether an analysis gives a reader anything: a point in what happened, what is
/// confirmed or disputed, a perspective, or a case for or against.
/// The first pass, as it is kept: refs checked, placeholders dropped.
pub(super) fn weigh_points(v: &Value, n: usize) -> Value {
    let mut a = clean(v, n);
    drop_placeholders(&mut a);
    a
}

/// Whether the first pass says anything: one real point on what happened, what is
/// confirmed or disputed, or who says what.
pub fn weighed(a: &Value) -> bool {
    says_something(a, &Value::Null)
}

pub fn says_something(a: &Value, b: &Value) -> bool {
    let has = |v: &Value, k: &str| v[k].as_array().is_some_and(|x| x.iter().any(|p| real_text(&s(&p["text"])) || real_text(&s(p))));
    ["happened", "confirmed", "disputed", "perspectives"].iter().any(|k| has(a, k)) || ["caseFor", "caseAgainst"].iter().any(|k| has(b, k))
}

/// Whether the debate holds an argument, for either side.
pub(super) fn argued(b: &Value, n: usize) -> bool {
    let b = weigh_points(b, n);
    ["caseFor", "caseAgainst"].iter().any(|k| b[k].as_array().is_some_and(|x| x.iter().any(|p| real_text(&s(&p["text"])))))
}

/// Whether an answer is the shape's example given back, rather than an answer that left an
/// example or two in it.
pub(super) fn is_example(v: &Value) -> bool {
    drop_placeholders(&mut v.clone()) >= 3
}

/// The side with no argument, when the other has one.
pub(super) fn missing_side(b: &Value, n: usize) -> Option<&'static str> {
    let b = weigh_points(b, n);
    let has = |k: &str| b[k].as_array().is_some_and(|x| x.iter().any(|p| real_text(&s(&p["text"]))));
    match (has("caseFor"), has("caseAgainst")) {
        (false, true) => Some("caseFor"),
        (true, false) => Some("caseAgainst"),
        _ => None,
    }
}

/// What the model is asked when it argued one side only.
pub(super) fn ask_side(side: &str, b: &Value) -> String {
    let (other, answer) = if side == "caseFor" { ("caseAgainst", "yes") } else { ("caseFor", "no") };
    let said: Vec<String> = b[other].as_array().into_iter().flatten().map(|p| format!("- {}", s(&p["text"]))).collect();
    format!(
        "You have argued one side only:\n{}\nNow give \"{side}\": 1 to 3 reasons to answer {answer} to the motion, each with its rebuttal, \
from what people in these sources say or from the facts they report. Return the same shape with only \"{side}\" filled. \
If the sources hold no such reason, return it as [].",
        said.join("\n")
    )
}

/// Put the side that was missing into the debate, if the second answer holds it.
pub(super) fn take_side(b: &mut Value, second: &Value, side: &str) {
    if second[side].as_array().is_some_and(|x| x.iter().any(|p| real_text(&s(&p["text"])))) {
        b[side] = second[side].clone();
    }
}

/// Whether a shorter text would fail as the long one did: no model answers just now, or
/// the payer can't pay.
pub(super) fn no_use_asking(e: &crate::llm::LlmErr) -> bool {
    match e {
        crate::llm::LlmErr::Failed(why) => crate::llm::away(why),
        _ => true,
    }
}

/// A passage already in the story's language needs no translation: some models give one
/// anyway, and in a third language.
pub(super) fn drop_needless_gloss(v: &mut Value, langs: &[String], lang: &str) {
    match v {
        Value::Array(xs) => xs.iter_mut().for_each(|x| drop_needless_gloss(x, langs, lang)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if k != "quotes" {
                    drop_needless_gloss(x, langs, lang);
                    continue;
                }
                for q in x.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
                    let from = q.get("ref").and_then(Value::as_u64).and_then(|r| langs.get((r as usize).checked_sub(1)?));
                    if from.is_some_and(|l| l == lang) {
                        q.remove("gloss");
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn list(v: &Value, max: usize) -> Value {
    json!(v.as_array().cloned().unwrap_or_default().into_iter().take(max).collect::<Vec<_>>())
}

/// Build a story in stages, keeping each in the build's record when `id` names
/// one (table builds): 1. the articles found and read, 2. those from rival
/// countries' press, then the model's passes: 3. plan (and fill the gaps it
/// finds), 4. weigh, 5. debate, 6. signals. A build resumes after the last
pub(super) fn count_refs(v: &Value, m: &mut HashMap<u64, usize>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k == "refs" {
                    for r in x.as_array().into_iter().flatten().filter_map(|r| r.as_u64()) {
                        *m.entry(r).or_default() += 1;
                    }
                } else if k != "refs_all" {
                    count_refs(x, m);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| count_refs(x, m)),
        _ => {}
    }
}

/// One source whose label `relabel` would change: (n, site, old country, new country,
/// old rival, new rival).
pub type Relabel = (u64, String, String, String, bool, bool);

/// Recompute a built story's source labels with today's rules: a known outlet's own
/// country (data/outlets.tsv), else the country its address ends in, else unknown when
/// the old label is one of the story's rival countries and nothing else backs it (that
/// label came from the country that was searched, not from the outlet). Rival again only
/// for a known country in the story's rival list. Reader sources are left alone. Returns
/// what changed; the story's text, debate and cross-check are not touched.
pub fn relabel_refs(data: &mut Value) -> Vec<Relabel> {
    let rival_list: Vec<String> = data["rivals"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).map(rivals::canon).collect();
    let origin = rivals::canon(&s(&data["origin"]["country"]));
    let mut out = vec![];
    for r in data["refs"].as_array_mut().into_iter().flatten() {
        if r["reader"] == true {
            continue;
        }
        let raw = s(&r["site"]);
        let site = search::clean_site(&raw, &s(&r["url"]));
        let old = rivals::canon(&s(&r["country"]));
        let host = if search::is_shortener(&site) { String::new() } else { crate::crawl::index::country_of_host(&site) };
        let new = if !host.is_empty() {
            rivals::canon(&host)
        } else if rival_list.contains(&old) {
            String::new()
        } else {
            old.clone()
        };
        let old_rival = r["rival"] == true;
        let new_rival = !new.is_empty() && rival_list.contains(&new);
        if site != raw && !site.is_empty() {
            r["site"] = json!(site);
        }
        if new == old && new_rival == old_rival {
            continue;
        }
        out.push((r["n"].as_u64().unwrap_or(0), site, old, new.clone(), old_rival, new_rival));
        r["country"] = json!(new);
        r["bloc"] = json!(if new.is_empty() { "" } else { rivals::bloc(&new) });
        r["rival"] = json!(new_rival);
        r["origin"] = json!(!new.is_empty() && new == origin);
    }
    out
}

