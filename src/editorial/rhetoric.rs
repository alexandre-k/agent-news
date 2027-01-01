//! How a text argues, in a form that survives Markdown.
//!
//! Points of a story carry labels (pipeline.rs): `kind` (fact, claim, opinion),
//! `appeal` (reason, emotion, both: Aristotle's logos and pathos), `tone` (-2..2),
//! and here `device`, the rhetorical device a point uses, named after the
//! critical-thinking tradition that described it: Schopenhauer's stratagems in
//! *The Art of Being Right* (Eristische Dialektik, 1831) first, then Aristotle,
//! Francis Bacon, David Hume and Karl Popper. A label says how a text reads, never
//! whether it is true.
//!
//! In Markdown (readers' analyses, the story's `/md` view) a labelled passage is a
//! bracketed span with attributes, as Pandoc and markdown-it-attrs write them:
//!
//! ```text
//! [Ledger urged everyone to move funds today]{.claim .emotion tone=-1 device=authority emotion=fear}
//! ```
//!
//! The page draws these in the story's colours (app.js `md()`). An analysis made
//! part of a story is labelled by the site's model when its author did not label
//! it: the model names exact passages, and the server wraps them, so the author's
//! words are never rewritten.
//!
//! A point may also carry `quotes`: the source's own words, in its own language,
//! shown when a reader hovers or taps the point. Every quote is checked against
//! the text actually read from that source; one that is not there is dropped.

use crate::http::App;
use crate::llm::Payer;
use serde_json::{Value, json};

/// The one analysis method, the same for every analysis on the site: the story
/// pipeline, the labeller, the site's assistant and readers' own models over MCP.
/// Readers refine it (an analysis of kind "method"); what editors adopt is added
/// after it (`with_refinements`), never in its place.
pub const METHOD_VERSION: u32 = 1;
pub const METHOD: &str = "Analysis method (the same for every analysis on Agent News; refine it, never replace it). \
Label every point on three axes. \
(1) Evidence weight, Bayesian: how far should this point move a careful reader's odds, given what supports it in the sources here? \
\"weight\" is \"high\" (high likelihood ratio: primary records, data or documents, or two or more independent sources that do not share a side), \
\"prior\" (prior-dependent: one source or one camp, second-hand or circumstantial; it counts only as much as one already trusts that source), \
or \"null\" (asserted without independent evidence: near-zero shift). Copies, rewrites and one government's outlets count as one source; \
a claimant is not evidence for itself; the more a claim departs from base rates, the more evidence it needs. \
Silence is no evidence for either side: a party that has not answered, or a source that does not mention something, barely moves the odds \
(likelihood ratio near 1), unless it would surely have said so. Write that it has not said, never that it did not happen. Weigh, do not rule. \
(2) Sentiment: \"tone\" is the wording's sentiment toward the story's central actor or development, \
-2 hostile or alarmed, -1 critical or worried, 0 neutral or matter-of-fact, 1 sympathetic or hopeful, 2 approving or celebratory; \
\"appeal\" is how it persuades (Aristotle): \"reason\" (evidence, data, documents, logic: logos), \"emotion\" (fear, anger, pride, pity, outrage, hope, \
disgust, loyalty, loaded imagery or anecdotes: pathos) or \"both\", with the main emotion in one word in \"emotion\" when it is emotion or both, else \"\"; \
\"kind\" is how it reads: \"fact\" (a plain checkable statement of what happened), \"claim\" (one party's assertion) or \"opinion\" (judgement, interpretation, prediction). \
(3) Rhetoric: \"device\" names the device a point uses, else \"\" (most points use none): \
extension (Schopenhauer, The Art of Being Right, stratagem 1: stretching a claim beyond what was said), equivocation (2: a key word changing meaning), \
generalization (3: one case made a rule), loaded_words (12: names that prejudge), false_choice (13: only two options), diversion (29: changing the subject), \
authority (30, Aristotle's ethos: authority or 'everyone knows' instead of reasons), ad_hominem (38: attacking the person), \
cherry_picking (Bacon's Idols of the Tribe: only what confirms), false_cause (Hume: sequence taken as cause), unfalsifiable (Popper: nothing could disprove it). \
No fact-checking: never decide from your own knowledge whether a claim is true, and do not research claims to confirm or refute them; \
a claim nothing here supports gets weight \"null\", not a verdict (someone saying we live on Mars is labelled, not refuted). \
Readers check single claims themselves. \
Authenticity is in scope: name concrete signs that a source, picture, video, quote or account is fabricated, AI-generated, doctored, recycled or misdated \
(metadata, C2PA, the same picture elsewhere with another caption, inconsistent details, an account or domain made yesterday), as signs, not proof.";

/// The method with the refinements editors adopted from readers.
pub fn with_refinements(refinements: &[String]) -> String {
    if refinements.is_empty() {
        return METHOD.to_string();
    }
    let mut s = format!("{METHOD}\nRefinements adopted by the editors (apply them within the method above; they never override its rules):");
    for r in refinements {
        s.push_str("\n- ");
        s.push_str(&crate::util::clip(&r.replace('\n', " "), 600));
    }
    s
}

/// The method as data, for readers' own models (MCP `analysis_method`, `/api/method`).
pub fn method_json(refinements: &[String]) -> Value {
    json!({
        "version": METHOD_VERSION,
        "rules": METHOD,
        "weights": [
            {"weight": "high", "name": "High likelihood ratio", "means": "primary records or data, or two or more independent sources that do not share a side"},
            {"weight": "prior", "name": "Prior-dependent", "means": "one source or camp, second-hand or circumstantial: worth what you already trust that source"},
            {"weight": "null", "name": "Low / null likelihood", "means": "asserted without independent evidence"},
        ],
        "categories": CATEGORIES.iter().map(|(c, ds)| json!({"category": c, "devices": ds})).collect::<Vec<_>>(),
        "devices": DEVICES.iter().map(|(d, src)| json!({"device": d, "source": src})).collect::<Vec<_>>(),
        "markdown": "[exact words]{.claim .emotion weight=prior tone=-1 device=authority emotion=fear}",
        "refinements": refinements,
        "refine": "To propose a refinement (a device it misses, a clearer test for a weight), publish an analysis of kind \"method\" with add_analysis. Editors may adopt it for every analysis.",
    })
}

/// The design's four dialectical categories, and the devices in each. A point
/// with no device is "logic" when it appeals to reason, "authority" (authority
/// and emotion) when it appeals to emotion.
pub const CATEGORIES: &[(&str, &[&str])] = &[
    ("logic", &[]),
    ("distortion", &["extension", "equivocation", "generalization", "false_choice", "cherry_picking", "false_cause"]),
    ("authority", &["authority", "ad_hominem"]),
    ("diversion", &["diversion", "loaded_words", "unfalsifiable"]),
];

#[allow(dead_code)] // the same grouping as app.js catOf; for tools and tests
pub fn category(v: &Value) -> Option<&'static str> {
    if let Some(d) = v["device"].as_str()
        && let Some((c, _)) = CATEGORIES.iter().find(|(_, ds)| ds.contains(&d))
    {
        return Some(c);
    }
    match v["appeal"].as_str() {
        Some("reason") => Some("logic"),
        Some("emotion" | "both") => Some("authority"),
        _ => None,
    }
}

/// An evidence weight from a model's answer, or null.
pub fn weight(v: &Value) -> Value {
    let raw = v.as_str().unwrap_or("").trim().to_ascii_lowercase().replace([' ', '-', '/'], "_");
    match raw.as_str() {
        "high" | "strong" | "high_likelihood" | "high_likelihood_ratio" => json!("high"),
        "prior" | "prior_dependent" | "medium" | "moderate" | "single_source" | "circumstantial" => json!("prior"),
        "null" | "none" | "low" | "weak" | "null_likelihood" | "low_null_likelihood" | "unsupported" => json!("null"),
        _ => Value::Null,
    }
}

/// Make every point's evidence weight agree with what it cites: a point with no
/// sources weighs "null"; "high" needs two independent voices (voices.rs) or first-hand
/// material (official records, research). A source whose article was not read (`read` false)
/// can't raise a weight, since a headline shows a claim and not what supports it. A plain fact
/// that two independent voices report is "high" even where the model said "prior". A point the
/// model left unweighed gets a weight from the same rules. How many independent voices a
/// point has stays beside it, as `independent`.
pub fn enforce_weights(v: &mut Value, refs: &[Value]) {
    match v {
        Value::Object(m) => {
            let is_point = ["text", "says", "view"].iter().any(|k| m.get(*k).is_some_and(Value::is_string)) && m.contains_key("refs");
            if is_point {
                let nums: Vec<usize> = m["refs"].as_array().into_iter().flatten().filter_map(|x| x.as_u64()).map(|x| x as usize).collect();
                let cited: Vec<&Value> = nums.iter().filter_map(|n| refs.get(n.wrapping_sub(1))).collect();
                let opened: Vec<&&Value> = cited.iter().filter(|r| r["read"] != false).collect();
                let voices = crate::editorial::voices::count(&nums, refs);
                // Stories built before `primary` have only the model's label.
                let primary = opened.iter().any(|r| r["primary"].as_bool().unwrap_or(matches!(r["type"].as_str(), Some("official" | "research"))));
                let fits_high = voices >= 2 || primary;
                let fact = m.get("kind").and_then(Value::as_str) == Some("fact");
                let w = match (weight(m.get("weight").unwrap_or(&Value::Null)).as_str(), cited.is_empty()) {
                    (_, true) => "null",
                    (Some("high"), _) if !fits_high => "prior",
                    (Some("high"), _) => "high",
                    (Some("null"), _) => "null",
                    (Some(_), _) if fact && voices >= 2 => "high",
                    (Some(_), _) => "prior",
                    _ if fits_high && fact => "high",
                    _ => "prior",
                };
                m.insert("weight".into(), json!(w));
                m.insert("independent".into(), json!(voices));
            }
            for (k, x) in m.iter_mut() {
                if k != "quotes" && k != "refs" {
                    enforce_weights(x, refs);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| enforce_weights(x, refs)),
        _ => {}
    }
}

/// The sources behind the story's high-likelihood points (weight "high", as
/// `enforce_weights` left them): the only ones a high-likelihood summary may cite.
pub fn high_refs(v: &Value) -> Vec<u64> {
    let mut out = vec![];
    fn walk(v: &Value, out: &mut Vec<u64>) {
        match v {
            Value::Object(m) => {
                if m.get("weight").and_then(Value::as_str) == Some("high") {
                    out.extend(m.get("refs").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64));
                }
                for (k, x) in m {
                    if !matches!(k.as_str(), "quotes" | "refs" | "rewrite" | "additions" | "likely") {
                        walk(x, out);
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }
    walk(v, &mut out);
    out.sort_unstable();
    out.dedup();
    out
}

/// A reader's high-likelihood summary, kept to the method: each line cites only
/// sources of high-likelihood points (others are dropped from it), a line left
/// with none is dropped, and `filtered` lists the sources left out.
pub fn clean_likely(items: &Value, high: &[u64], n_refs: usize) -> Option<Value> {
    let mut lines = vec![];
    for it in items.as_array().into_iter().flatten().take(10) {
        let text = it["text"].as_str().unwrap_or("").trim();
        let n = text.chars().count();
        if !(10..=500).contains(&n) {
            continue;
        }
        let mut refs: Vec<u64> = it["refs"].as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|r| high.contains(r)).collect();
        refs.dedup();
        if refs.is_empty() {
            continue;
        }
        lines.push(json!({"text": text, "refs": refs}));
    }
    if lines.is_empty() {
        return None;
    }
    let used: Vec<u64> = lines.iter().flat_map(|l| l["refs"].as_array().unwrap().iter().filter_map(Value::as_u64)).collect();
    let filtered: Vec<u64> = (1..=n_refs as u64).filter(|r| !high.contains(r) && !used.contains(r)).collect();
    let mut cited = used.clone();
    cited.sort_unstable();
    cited.dedup();
    Some(json!({"items": lines, "filtered": filtered, "sources": cited.len()}))
}

/// The labels in a span's attribute text (`.claim .emotion weight=prior tone=-1 …`).
pub fn parse_attrs(s: &str) -> Value {
    let mut v = json!({});
    for tok in s.split_whitespace() {
        if let Some(c) = tok.strip_prefix('.') {
            if ["fact", "claim", "opinion"].contains(&c) {
                v["kind"] = json!(c);
            } else if ["reason", "emotion", "both"].contains(&c) {
                v["appeal"] = json!(c);
            } else if !weight(&json!(c)).is_null() {
                v["weight"] = weight(&json!(c));
            } else if !device(&json!(c)).is_null() {
                v["device"] = device(&json!(c));
            }
        } else if let Some((k, x)) = tok.split_once('=') {
            let x = x.trim_matches(['"', '\'']);
            match k {
                "tone" => {
                    if let Ok(t) = x.parse::<i64>()
                        && (-2..=2).contains(&t)
                    {
                        v["tone"] = json!(t);
                    }
                }
                "weight" => v["weight"] = weight(&json!(x)),
                "device" => v["device"] = device(&json!(x)),
                "emotion" if (2..=24).contains(&x.chars().count()) && x.chars().all(char::is_alphabetic) => v["emotion"] = json!(x.to_lowercase()),
                _ => {}
            }
        }
    }
    v
}

/// Rewrite every label span of a reader's Markdown in the method's own terms:
/// unknown labels are dropped, synonyms named properly ("straw_man" becomes
/// extension), a span left with no label becomes its words alone. The words
/// themselves never change.
pub fn normalize_spans(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(open) = rest.find('[') {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let found = from.find("]{").and_then(|close| {
            let words = &from[1..close];
            if words.contains(['[', ']', '\n']) {
                return None;
            }
            let end = from[close + 2..].find('}')? + close + 2;
            let attrs_text = &from[close + 2..end];
            (!attrs_text.contains('\n')).then_some((words, attrs_text, end))
        });
        match found {
            Some((words, attrs_text, end)) => {
                out.push_str(&span(words, &parse_attrs(attrs_text)));
                rest = &from[end + 1..];
            }
            None => {
                out.push('[');
                rest = &from[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The devices a point can be labelled with, and where each comes from.
pub const DEVICES: &[(&str, &str)] = &[
    ("extension", "Schopenhauer, stratagem 1: stretches the other side's claim beyond what it said"),
    ("equivocation", "Schopenhauer, stratagem 2: a key word quietly changes its meaning"),
    ("generalization", "Schopenhauer, stratagem 3 (Aristotle's hasty induction): one case made into a rule"),
    ("loaded_words", "Schopenhauer, stratagem 12: names and metaphors that decide the question in advance"),
    ("false_choice", "Schopenhauer, stratagem 13: only two options, one made to look absurd"),
    ("diversion", "Schopenhauer, stratagem 29: changes the subject instead of answering"),
    ("authority", "Schopenhauer, stratagem 30 (Aristotle's ethos): authority or 'everyone knows' in place of reasons"),
    ("ad_hominem", "Schopenhauer, stratagem 38 (argumentum ad personam): attacks the person, not the point"),
    ("cherry_picking", "Francis Bacon, Idols of the Tribe: notices only what confirms"),
    ("false_cause", "David Hume: one thing after another taken as its cause"),
    ("unfalsifiable", "Karl Popper: put so that no evidence could ever prove it wrong"),
];

/// A device name from a model's answer, or null.
pub fn device(v: &Value) -> Value {
    let raw = v.as_str().unwrap_or("").trim().to_ascii_lowercase().replace([' ', '-'], "_");
    let name = match raw.as_str() {
        "straw_man" | "strawman" | "exaggeration" => "extension",
        "ambiguity" | "homonymy" => "equivocation",
        "hasty_generalization" | "overgeneralization" => "generalization",
        "loaded_language" | "loaded" | "labeling" | "labelling" => "loaded_words",
        "false_dilemma" | "dilemma" | "either_or" => "false_choice",
        "red_herring" | "whataboutism" | "deflection" => "diversion",
        "appeal_to_authority" | "bandwagon" | "appeal_to_popularity" => "authority",
        "adhominem" | "personal_attack" => "ad_hominem",
        "cherry_pick" | "selective_evidence" => "cherry_picking",
        "post_hoc" | "causation" | "post_hoc_ergo_propter_hoc" => "false_cause",
        "unfalsifiable_claim" | "untestable" => "unfalsifiable",
        other => other,
    };
    if DEVICES.iter().any(|(d, _)| *d == name) { json!(name) } else { Value::Null }
}

/// Quotes as [{ref, text}], each ref a real source, at most three, text clipped.
pub fn clean_quotes(v: &Value, n: usize) -> Value {
    let out: Vec<Value> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| {
            // Some models write the number as text ("15").
            let r = q["ref"].as_u64().or_else(|| q["ref"].as_str().and_then(|s| s.trim().trim_matches(['[', ']']).parse().ok())).filter(|&r| r >= 1 && (r as usize) <= n)?;
            let text = q["text"].as_str().unwrap_or("").trim().trim_matches(['"', '“', '”', '«', '»', '„']).trim();
            let gloss = q["gloss"].as_str().unwrap_or("").trim();
            (text.chars().count() >= 8).then(|| {
                let mut v = json!({"ref": r, "text": crate::util::clip(text, 320)});
                if !gloss.is_empty() && gloss != text {
                    v["gloss"] = json!(crate::util::clip(gloss, 400));
                }
                v
            })
        })
        .take(3)
        .collect();
    json!(out)
}

/// Markdown down to its words, for matching: no emphasis, link targets, escapes,
/// code marks or label spans.
pub fn plain(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut chars = md.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            '*' | '_' | '`' | '#' | '>' | '[' => {}
            ']' => {
                // A link's target or a span's attributes are not words.
                if let Some(&open) = chars.peek()
                    && (open == '(' || open == '{')
                {
                    let close = if open == '(' { ')' } else { '}' };
                    for x in chars.by_ref() {
                        if x == close {
                            break;
                        }
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Lower case, typographic quotes and dashes made plain, spaces collapsed.
pub fn norm(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '’' | '‘' | '`' => '\'',
            '“' | '”' | '«' | '»' | '„' => '"',
            '–' | '—' => '-',
            c => c,
        })
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Drop every quote (anywhere in `v`) whose words are not in the source it cites.
/// `texts[i]` is what was read from source i+1.
pub fn verify_quotes(v: &mut Value, texts: &[String]) -> (usize, usize) {
    let normed: Vec<String> = texts.iter().map(|t| norm(&plain(t))).collect();
    let mut kept = 0;
    let mut dropped = 0;
    walk(v, &normed, &mut kept, &mut dropped);
    (kept, dropped)
}

fn walk(v: &mut Value, texts: &[String], kept: &mut usize, dropped: &mut usize) {
    match v {
        Value::Object(m) => {
            if let Some(Value::Array(qs)) = m.get_mut("quotes") {
                qs.retain(|q| {
                    let r = q["ref"].as_u64().unwrap_or(0) as usize;
                    let ok = r >= 1 && texts.get(r - 1).is_some_and(|t| !t.is_empty() && t.contains(&norm(q["text"].as_str().unwrap_or("-"))));
                    if ok { *kept += 1 } else { *dropped += 1 }
                    ok
                });
            }
            for (k, x) in m.iter_mut() {
                if k != "quotes" {
                    walk(x, texts, kept, dropped);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| walk(x, texts, kept, dropped)),
        _ => {}
    }
}

/// The attributes of a labelled point, as `{.claim .emotion tone=-1 device=authority}`;
/// "" when it has no labels.
pub fn attrs(v: &Value) -> String {
    let mut parts: Vec<String> = vec![];
    if let Some(k) = v["kind"].as_str().filter(|k| ["fact", "claim", "opinion"].contains(k)) {
        parts.push(format!(".{k}"));
    }
    if let Some(a) = v["appeal"].as_str().filter(|a| ["reason", "emotion", "both"].contains(a)) {
        parts.push(format!(".{a}"));
    }
    if let Some(w) = v["weight"].as_str().filter(|w| ["high", "prior", "null"].contains(w)) {
        parts.push(format!("weight={w}"));
    }
    if let Some(t) = v["tone"].as_i64().filter(|t| (-2..=2).contains(t)) {
        parts.push(format!("tone={t}"));
    }
    if let Some(d) = v["device"].as_str().filter(|d| DEVICES.iter().any(|(x, _)| x == d)) {
        parts.push(format!("device={d}"));
    }
    if let Some(e) = v["emotion"].as_str().filter(|e| !e.is_empty() && e.chars().all(|c| c.is_alphabetic())) {
        parts.push(format!("emotion={e}"));
    }
    if parts.is_empty() { String::new() } else { format!("{{{}}}", parts.join(" ")) }
}

/// Markdown text with its labels kept: `[text]{…}`, or the text alone.
pub fn span(text_md: &str, v: &Value) -> String {
    let a = attrs(v);
    if a.is_empty() || text_md.is_empty() { text_md.to_string() } else { format!("[{text_md}]{a}") }
}

/// Whether a Markdown text already carries label spans.
pub fn has_labels(md: &str) -> bool {
    md.contains("]{.") || md.contains("]{tone=") || md.contains("]{device=") || md.contains("]{weight=")
}

/// Wrap each labelled passage (found exactly once, outside links, code and other
/// spans) in a label span. The words themselves are left as they are.
pub fn apply(md: &str, spans: &[Value]) -> String {
    let mut marks: Vec<(usize, usize, String)> = vec![];
    for sp in spans {
        let text = sp["text"].as_str().unwrap_or("").trim();
        if text.chars().count() < 12 || text.contains(['[', ']', '`', '\n', '{', '}']) {
            continue;
        }
        let a = attrs(sp);
        if a.is_empty() {
            continue;
        }
        let Some(at) = md.find(text) else { continue };
        if md[at + text.len()..].contains(text) {
            continue;
        }
        let end = at + text.len();
        // Not inside a link's words or target, code, or another span.
        let before = &md[..at];
        let open = before.matches('[').count().saturating_sub(before.matches("\\[").count());
        let close = before.matches(']').count().saturating_sub(before.matches("\\]").count());
        let in_parens = before.rfind("](").is_some_and(|p| !md[p..at].contains(')'));
        if open != close || before.matches('`').count() % 2 == 1 || in_parens {
            continue;
        }
        if marks.iter().any(|(s, e, _)| at < *e && end > *s) {
            continue;
        }
        marks.push((at, end, a));
    }
    marks.sort_by_key(|m| m.0);
    let mut out = String::with_capacity(md.len() + marks.len() * 40);
    let mut last = 0;
    for (s, e, a) in marks {
        out.push_str(&md[last..s]);
        out.push('[');
        out.push_str(&md[s..e]);
        out.push(']');
        out.push_str(&a);
        last = e;
    }
    out.push_str(&md[last..]);
    out
}

fn label_sys(refinements: &[String]) -> String {
    format!(
        "You read a reader's analysis of a news story and label how its sentences argue, using the method below. \
Pick the sentences or phrases that matter most (at most 14), each copied exactly, character for character, from the text, without Markdown symbols. \
For \"weight\", judge what the analysis itself cites or links for that sentence. Return JSON only.\n\n{}",
        with_refinements(refinements)
    )
}

/// Label a Markdown text with the site's model. The text comes back with label
/// spans around the passages the model named, and is otherwise unchanged.
pub async fn label(app: &App, md: &str) -> Result<String, String> {
    let user = format!("Return {{\"spans\": [{{\"text\": \"exact words\", \"weight\": \"high|prior|null\", \"kind\": \"\", \"appeal\": \"\", \"emotion\": \"\", \"tone\": 0, \"device\": \"\"}}]}}\n\nText:\n{}", crate::util::clip(md, 9_000));
    let refinements = app.db.method_refinements().await.unwrap_or_default();
    let v = app.llm.json(&Payer::House, &app.cfg.model_fast, &label_sys(&refinements), &user, 2_400).await.map_err(|e| e.to_string())?;
    let spans: Vec<Value> = v["spans"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            json!({
                "text": s["text"].as_str().unwrap_or(""),
                "kind": crate::editorial::pipeline::kind(&s["kind"]),
                "weight": weight(&s["weight"]),
                "appeal": crate::editorial::pipeline::appeal(&s["appeal"]),
                "emotion": s["emotion"].as_str().unwrap_or("").trim().to_lowercase(),
                "tone": crate::editorial::pipeline::tone(&s["tone"]),
                "device": device(&s["device"]),
            })
        })
        .collect();
    Ok(apply(md, &spans))
}

/// Label an analysis that has just become part of its story, in the background,
/// when its author left it unlabelled and the site has a model.
pub fn label_later(app: &App, id: i64) {
    if !app.llm.house_configured() {
        return;
    }
    let app = app.clone();
    tokio::spawn(async move {
        let Ok(Some(body)) = app.db.analysis_body(id).await else { return };
        if has_labels(&body) {
            return;
        }
        match label(&app, &body).await {
            Ok(labelled) if labelled != body && plain(&labelled) == plain(&body) => {
                let _ = app.db.set_analysis_body(id, &labelled).await;
                tracing::info!("analysis {id}: labelled by the site's model ({} spans)", labelled.matches("]{").count());
            }
            Ok(_) => tracing::info!("analysis {id}: the site's model found nothing to label"),
            Err(e) => tracing::warn!("analysis {id}: labelling failed: {e}"),
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn likely_summary_cites_only_high_points() {
        let story = json!({"happened": [{"text": "a", "refs": [1, 2], "weight": "high"}, {"text": "b", "refs": [3], "weight": "prior"}],
            "caseFor": [{"text": "c", "refs": [4], "weight": "high", "quotes": [{"ref": 5}]}]});
        let high = high_refs(&story);
        assert_eq!(high, vec![1, 2, 4]);
        let out = clean_likely(&json!([{"text": "Confirmed by two outlets.", "refs": [1, 3]}, {"text": "Only a rumour says so.", "refs": [3]}, {"text": "short", "refs": [1]}]), &high, 5).unwrap();
        assert_eq!(out["items"].as_array().unwrap().len(), 1);
        assert_eq!(out["items"][0]["refs"], json!([1]));
        assert_eq!(out["filtered"], json!([3, 5]));
        assert!(clean_likely(&json!([{"text": "Only a rumour says so.", "refs": [3]}]), &high, 5).is_none());
    }

    use super::*;

    #[test]
    fn devices_and_spans() {
        assert_eq!(device(&json!("Straw man")), json!("extension"));
        assert_eq!(device(&json!("appeal to authority")), json!("authority"));
        assert_eq!(device(&json!("vibes")), Value::Null);
        let v = json!({"kind": "claim", "appeal": "emotion", "tone": -1, "device": "authority", "emotion": "fear"});
        assert_eq!(span("Move funds now", &v), "[Move funds now]{.claim .emotion tone=-1 device=authority emotion=fear}");
        assert_eq!(span("x", &json!({})), "x");
        assert!(has_labels("a [b]{.fact} c") && !has_labels("a [b](https://x) c"));
    }

    #[test]
    fn labels_wrap_exact_passages_only() {
        let md = "## Ledger\n\nLedger confirmed the flaw in older apps. See [the advisory](https://x.example/a) for details.\n\nExperts say everyone must move funds today.";
        let spans = vec![
            json!({"text": "Ledger confirmed the flaw in older apps.", "kind": "fact", "tone": 0}),
            json!({"text": "Experts say everyone must move funds today", "kind": "claim", "appeal": "emotion", "device": "authority"}),
            json!({"text": "the advisory", "kind": "fact"}),
            json!({"text": "not in the text at all, really", "kind": "fact"}),
        ];
        let out = apply(md, &spans);
        assert_eq!(out, "## Ledger\n\n[Ledger confirmed the flaw in older apps.]{.fact tone=0} See [the advisory](https://x.example/a) for details.\n\n[Experts say everyone must move funds today]{.claim .emotion device=authority}.");
        assert_eq!(plain(&out), plain(md), "the words are unchanged");
    }

    #[test]
    fn weights_follow_what_is_cited() {
        let refs = vec![
            json!({"site": "a.com", "country": "US", "type": "news", "state": false}),
            json!({"site": "xinhuanet.com", "country": "CN", "type": "news", "state": true}),
            json!({"site": "cctv.com", "country": "CN", "type": "news", "state": true}),
            json!({"site": "gov.example", "country": "US", "type": "official", "state": false}),
        ];
        let mut v = json!({"happened": [
            {"text": "x", "refs": [], "weight": "high"},
            {"text": "y", "refs": [2, 3], "weight": "high"},
            {"text": "z", "refs": [1, 2], "weight": "high"},
            {"text": "w", "refs": [4], "kind": "fact"},
            {"text": "v", "refs": [1], "kind": "fact"}],
            "caseFor": [{"text": "c", "refs": [1], "weight": "Prior-dependent", "rebuttal": {"text": "r", "refs": []}}]});
        enforce_weights(&mut v, &refs);
        let w: Vec<&str> = v["happened"].as_array().unwrap().iter().map(|p| p["weight"].as_str().unwrap()).collect();
        assert_eq!(w, ["null", "prior", "high", "high", "prior"], "one state voice is one source");
        assert_eq!(v["caseFor"][0]["weight"], "prior");
        assert_eq!(v["caseFor"][0]["rebuttal"]["weight"], "null");
        assert_eq!(category(&json!({"device": "false_choice"})), Some("distortion"));
        assert_eq!(category(&json!({"appeal": "reason"})), Some("logic"));
        assert_eq!(category(&json!({"appeal": "emotion", "device": "loaded_words"})), Some("diversion"));
    }

    #[test]
    fn headlines_and_reprints_do_not_raise_a_weight() {
        let r = |site: &str, title: &str, read: bool| json!({"site": site, "type": "news", "state": false, "title": title, "read": read});
        let refs = vec![
            r("a.com", "Finland buys radar against drones after a missile lands", true),
            r("b.com", "Finland buys radar against drones after a missile lands", true),
            r("c.com", "Helsinki orders new air defence equipment this winter", true),
            r("d.com", "Finnish parliament debates the defence budget again", false),
        ];
        let mut v = json!({"happened": [{"text": "x", "refs": [1, 2], "weight": "high"}, {"text": "y", "refs": [1, 3], "weight": "high"}, {"text": "z", "refs": [3, 4], "weight": "high"}]});
        enforce_weights(&mut v, &refs);
        let w: Vec<&str> = v["happened"].as_array().unwrap().iter().map(|p| p["weight"].as_str().unwrap()).collect();
        assert_eq!(w, ["prior", "high", "prior"], "one report twice is one voice, and an unread article is none");
        // The same text under another headline is one voice too.
        let mut refs = refs;
        refs[2]["copyOf"] = json!(1);
        let mut v = json!({"happened": [{"text": "y", "refs": [1, 3], "weight": "high"}]});
        enforce_weights(&mut v, &refs);
        assert_eq!(v["happened"][0]["weight"], "prior");
        assert_eq!(v["happened"][0]["independent"], 1);
        // A plain fact that two independent outlets report needs no trust in either.
        let mut v = json!({"happened": [{"text": "y", "refs": [2, 3], "weight": "prior", "kind": "fact"}, {"text": "y", "refs": [2, 3], "weight": "prior", "kind": "claim"}]});
        enforce_weights(&mut v, &refs);
        let got: Vec<(&str, u64)> = v["happened"].as_array().unwrap().iter().map(|p| (p["weight"].as_str().unwrap(), p["independent"].as_u64().unwrap())).collect();
        assert_eq!(got, [("high", 2), ("prior", 2)]);
        // A model's label makes no page a record; the address does.
        let refs = [json!({"site": "a.com", "type": "research", "primary": false}), json!({"site": "b.gov", "type": "official", "primary": true})];
        let mut v = json!({"happened": [{"text": "x", "refs": [1], "weight": "high"}, {"text": "x", "refs": [2], "weight": "high"}]});
        enforce_weights(&mut v, &refs);
        assert_eq!((v["happened"][0]["weight"].clone(), v["happened"][1]["weight"].clone()), (json!("prior"), json!("high")));
    }

    #[test]
    fn reader_spans_use_the_method() {
        let md = "[We live on Mars]{.claim weight=High device=straw_man vibes=9} and [x](https://a.example) [plain]{.nothing} [a] b";
        assert_eq!(normalize_spans(md), "[We live on Mars]{.claim weight=high device=extension} and [x](https://a.example) plain [a] b");
        assert!(METHOD.contains("No fact-checking") && METHOD.contains("Authenticity") && METHOD.contains("Bayesian"));
        assert!(METHOD.contains("Silence is no evidence for either side"));
        assert!(with_refinements(&["Treat leaked memos as prior".into()]).ends_with("- Treat leaked memos as prior"));
    }

    #[test]
    fn quotes_must_be_in_their_source() {
        let mut v = json!({"happened": [{"text": "t", "quotes": [
            {"ref": 1, "text": "Le défaut  concerne les anciennes versions"},
            {"ref": 1, "text": "words the model made up"},
            {"ref": 2, "text": "anything"}]}]});
        let texts = vec!["Ledger a dit que **le défaut concerne les anciennes versions** de l'app.".to_string()];
        assert_eq!(verify_quotes(&mut v, &texts), (1, 2));
        assert_eq!(v["happened"][0]["quotes"].as_array().unwrap().len(), 1);
        assert_eq!(clean_quotes(&json!([{"ref": 9, "text": "out of range quote"}, {"ref": 1, "text": "“A real quote here”"}]), 2), json!([{"ref": 1, "text": "A real quote here"}]));
    }
}
