//! Translating a story into a reader's language, on demand, cached per
//! (story, language, content signature). The house key pays: at most seven
//! translations per story, so the cost is bounded by the number of stories.
//!
//! What is translated: every text the analysis wrote. What is not: outlet names
//! and links. Source titles already in the reader's language are kept exactly as
//! published (a Chinese reader sees Chinese headlines untouched); the others get a
//! translated title in `titleTr` next to the original.

use crate::app::App;
use crate::llm::Payer;
use serde_json::{Value, json};

pub const LANGS: &[(&str, &str)] = &[
    ("en", "English"),
    ("ja", "Japanese"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("de", "German"),
    ("ru", "Russian"),
    ("zh", "Simplified Chinese"),
];

pub fn lang_name(code: &str) -> Option<&'static str> {
    LANGS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

/// Text fields the analysis writes, relative to each list item.
const ITEM_FIELDS: &[&str] = &["text", "by", "says", "who", "view", "side", "omits", "angle", "claim", "why"];
const TOP_FIELDS: &[&str] = &["title", "dek", "question", "crossVerdict"];
const LISTS: &[&str] = &[
    "happened", "confirmed", "disputed", "perspectives", "unknowns", "caseFor", "caseAgainst",
    "crossCheck", "blindSpots", "framing",
];

/// (JSON pointer, text) of everything to translate into `lang`.
pub fn collect(story: &Value, lang: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut push = |p: String, v: &Value| {
        if let Some(t) = v.as_str().filter(|t| !t.trim().is_empty()) {
            out.push((p, t.to_string()));
        }
    };
    for f in TOP_FIELDS {
        push(format!("/{f}"), &story[*f]);
    }
    push("/why/text".into(), &story["why"]["text"]);
    for l in LISTS {
        for (i, item) in story[*l].as_array().into_iter().flatten().enumerate() {
            for f in ITEM_FIELDS {
                push(format!("/{l}/{i}/{f}"), &item[*f]);
            }
            for (j, c) in item["claims"].as_array().into_iter().flatten().enumerate() {
                push(format!("/{l}/{i}/claims/{j}/by"), &c["by"]);
                push(format!("/{l}/{i}/claims/{j}/says"), &c["says"]);
            }
            for f in ["text", "by"] {
                push(format!("/{l}/{i}/rebuttal/{f}"), &item["rebuttal"][f]);
            }
        }
    }
    // Signals: the model's notes and the claims it found; measurements stay as they are.
    let sg = &story["signals"];
    push("/signals/centralClaim".into(), &sg["centralClaim"]);
    for k in ["sentiment", "language", "provenance", "temporal", "media", "triangulation"] {
        push(format!("/signals/{k}/note"), &sg[k]["note"]);
    }
    push("/signals/language/style".into(), &sg["language"]["style"]);
    for (i, c) in sg["claims"].as_array().into_iter().flatten().enumerate() {
        push(format!("/signals/claims/{i}/text"), &c["text"]);
        push(format!("/signals/claims/{i}/by"), &c["by"]);
    }
    for (i, c) in sg["language"]["sources"].as_array().into_iter().flatten().enumerate() {
        push(format!("/signals/language/sources/{i}/stanceNote"), &c["stanceNote"]);
    }
    for (i, p) in story["parties"].as_array().into_iter().flatten().enumerate() {
        push(format!("/parties/{i}"), p);
    }
    for (i, r) in story["refs"].as_array().into_iter().flatten().enumerate() {
        if r["lang"].as_str() == Some(lang) {
            continue; // already in the reader's language: keep as published
        }
        let src = if lang != "en" && r["titleEn"].as_str().is_some_and(|t| !t.is_empty()) {
            &r["titleEn"]
        } else {
            &r["title"]
        };
        if lang == "en" && r["titleEn"].as_str().is_some_and(|t| !t.is_empty()) {
            continue; // the English title is already there
        }
        push(format!("/refs/{i}/titleTr"), src);
    }
    out
}

/// Write translations back; `/refs/i/titleTr` is created, other paths replaced.
pub fn apply(story: &Value, pairs: &[(String, String)]) -> Value {
    let mut v = story.clone();
    for (p, t) in pairs {
        if let Some(slot) = v.pointer_mut(p) {
            *slot = Value::String(t.clone());
        } else if let Some((parent, key)) = p.rsplit_once('/')
            && let Some(Value::Object(o)) = v.pointer_mut(parent)
        {
            o.insert(key.to_string(), Value::String(t.clone()));
        }
    }
    v
}

const SYS: &str = "You are a professional news translator. Translate each string faithfully and neutrally, \
keeping names of people, places and outlets recognisable (use their usual form in the target language), numbers unchanged. \
Return JSON only: {\"t\": [one translated string per input string, same order, same count]}.";

/// Translate a list of strings, in chunks that fit the gateway's reply cap.
pub async fn strings(app: &App, texts: &[String], lang_name: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::with_capacity(texts.len());
    let mut chunk: Vec<&String> = vec![];
    let mut chars = 0;
    let mut chunks: Vec<Vec<&String>> = vec![];
    for t in texts {
        if !chunk.is_empty() && (chunk.len() >= 40 || chars + t.len() > 4_500) {
            chunks.push(std::mem::take(&mut chunk));
            chars = 0;
        }
        chars += t.len();
        chunk.push(t);
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }
    for c in chunks {
        let input = json!(c).to_string();
        let mut done = None;
        for _ in 0..2 {
            let v = app
                .llm
                .json(
                    &Payer::House,
                    &app.cfg.model_translate,
                    SYS,
                    &format!("Target language: {lang_name}\nStrings ({}): {input}", c.len()),
                    3_800,
                )
                .await
                .map_err(|e| e.to_string())?;
            let got: Vec<String> = v["t"]
                .as_array()
                .or(v.as_array())
                .into_iter()
                .flatten()
                .map(|x| x.as_str().unwrap_or("").to_string())
                .collect();
            if got.len() == c.len() {
                done = Some(got);
                break;
            }
        }
        let got = done.ok_or("translation came back with the wrong number of strings")?;
        // An empty answer keeps the English text for that string.
        out.extend(got.into_iter().zip(c).map(|(t, orig)| if t.trim().is_empty() { orig.clone() } else { t }));
    }
    Ok(out)
}

/// Translate one story into `lang` and store it (runs in the background).
pub async fn story(app: App, id: String, lang: String, sig: String, data: Value) {
    let Some(name) = lang_name(&lang) else { return };
    let pairs = collect(&data, &lang);
    let texts: Vec<String> = pairs.iter().map(|(_, t)| t.clone()).collect();
    let result = match strings(&app, &texts, name).await {
        Ok(tr) => {
            let pairs: Vec<(String, String)> = pairs.into_iter().map(|(p, _)| p).zip(tr).collect();
            let mut v = apply(&data, &pairs);
            v["lang"] = json!(lang);
            v["translatedBy"] = json!({"kind": "site", "model": app.cfg.model_translate});
            Some(v)
        }
        Err(e) => {
            tracing::warn!("translate {id} → {lang}: {e}");
            None
        }
    };
    let _ = app.db.finish_translation(&id, &lang, &sig, result.as_ref(), crate::now()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story() -> Value {
        json!({
            "title": "Fed holds rates", "dek": "d", "question": "q", "crossVerdict": "",
            "why": {"text": "w", "refs": []},
            "caseFor": [{"text": "a", "by": "b", "refs": [1], "rebuttal": {"text": "r", "by": "x", "refs": []}}],
            "disputed": [{"text": "t", "claims": [{"by": "IRNA", "says": "s", "refs": [2]}]}],
            "refs": [
                {"lang": "zh", "title": "美联储", "titleEn": "Fed"},
                {"lang": "en", "title": "Fed holds", "titleEn": ""},
                {"lang": "fa", "title": "فدرال", "titleEn": "Fed rates"}
            ]
        })
    }

    #[test]
    fn chinese_reader_keeps_chinese_titles() {
        let p = collect(&story(), "zh");
        let paths: Vec<&str> = p.iter().map(|(p, _)| p.as_str()).collect();
        assert!(!paths.contains(&"/refs/0/titleTr"), "Chinese source stays as published");
        assert!(paths.contains(&"/refs/1/titleTr"));
        assert!(paths.contains(&"/refs/2/titleTr"));
        assert!(paths.contains(&"/caseFor/0/rebuttal/text"));
        assert!(paths.contains(&"/disputed/0/claims/0/says"));
        assert!(!paths.contains(&"/crossVerdict"), "empty strings are skipped");
        // Persian title is translated from its English rendering.
        assert_eq!(p.iter().find(|(k, _)| k == "/refs/2/titleTr").unwrap().1, "Fed rates");
    }

    #[test]
    fn labels_and_old_truth_check_stay_untranslated() {
        // Older stories still carry a truth check, no longer shown: not worth translating.
        let st = json!({"truthCheck": [{"claim": "c", "verdict": "false"}], "reliability": {"verdict": "v"}, "insight": "i",
                        "happened": [{"text": "t", "tone": -1, "kind": "fact"}]});
        let p: Vec<String> = collect(&st, "fr").into_iter().map(|(p, _)| p).collect();
        assert_eq!(p, vec!["/happened/0/text".to_string()]);
    }

    #[test]
    fn signal_notes_are_translated_and_quotes_are_not() {
        let st = json!({"signals": {"centralClaim": "c", "provenance": {"note": "n"}, "claims": [{"text": "t", "by": "b", "certainty": "hedged"}],
                        "language": {"quotes": [{"text": "q"}], "sources": [{"ref": 1, "stanceNote": "s"}]}}});
        let p: Vec<String> = collect(&st, "fr").into_iter().map(|(p, _)| p).collect();
        for k in ["/signals/centralClaim", "/signals/provenance/note", "/signals/claims/0/text", "/signals/claims/0/by", "/signals/language/sources/0/stanceNote"] {
            assert!(p.iter().any(|x| x == k), "{k}");
        }
        assert!(!p.iter().any(|x| x.contains("quotes") || x.contains("certainty")), "quotes stay as printed");
    }

    #[test]
    fn english_reader_and_apply() {
        let p = collect(&story(), "en");
        assert!(!p.iter().any(|(k, _)| k == "/refs/0/titleTr"), "English title already given");
        let v = apply(&story(), &[("/title".into(), "連邦".into()), ("/refs/1/titleTr".into(), "X".into())]);
        assert_eq!(v["title"], "連邦");
        assert_eq!(v["refs"][1]["titleTr"], "X");
        assert_eq!(v["refs"][0]["title"], "美联储");
    }
}
