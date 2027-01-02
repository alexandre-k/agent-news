//! When a story page grows too complex, it is rewritten into one text, by the repair desk
//! (repair.rs) or an admin.
//!
//! A page gets more complex as readers' analyses are added to it: more pieces,
//! more words, longer sentences. `complexity` measures that, from the text alone,
//! with no model: a score from 0 to 100. Over `THRESHOLD`, with at least
//! `MIN_EDITS` additions since the last rewrite, admins are offered a rewrite.
//!
//! A rewrite is one synthesized article in Markdown, written by the site's model
//! (or by an admin by hand, or both: the model drafts, the admin edits). It
//! follows the site's one analysis method (rhetoric.rs `METHOD`), keeps label
//! spans and source numbers, credits the readers whose additions it merges, adds
//! no facts and checks none. It is written in the story's own language: nothing is
//! translated, and quotes stay in the language they were said in.
//!
//! The rewrite is kept beside the story (kv `rewrite:{id}`), never in its saved
//! data, so the story's translations stay valid. Translations of a rewrite or of a
//! reader's analysis, by the site's model or a reader's own, are kept too
//! (kv `tr:rw:{id}:{v}:{lang}`, `tr:an:{aid}:{lang}`), once per language.

use crate::http::App;
use crate::llm::Payer;
use crate::util;
use serde_json::{Value, json};

pub const THRESHOLD: i64 = 60;
/// The line after which a model's answer is the article (before it: its thinking).
pub const MARK: &str = "=== ARTICLE ===";
pub const MIN_EDITS: i64 = 2;
/// The rewritten article's length: a deep-research piece may run long, but never
/// past a 20-minute read at 200 words a minute (a careful reader of a dense text,
/// often in a second language), so 4,000 words at most; 1,500 to 3,000 aimed for.
pub const READ_WPM: f64 = 200.0;
pub const MAX_WORDS: f64 = 4_000.0;

/// Minutes to read a text at READ_WPM, at least 1.
pub fn read_minutes(s: &str) -> i64 {
    ((words(&crate::editorial::rhetoric::plain(s)) / READ_WPM).ceil() as i64).max(1)
}

/// The text cut at the last paragraph that keeps it within `max` words.
fn within_words(s: &str, max: f64) -> String {
    if words(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut n = 0.0;
    for para in s.split("\n\n") {
        let w = words(para);
        if n + w > max && !out.is_empty() {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(para);
        n += w;
    }
    out
}

/// Words in a text; CJK characters count as half a word each.
pub(crate) fn words(s: &str) -> f64 {
    let cjk = s.chars().filter(|c| matches!(*c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af)).count();
    s.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count() as f64 + cjk as f64 / 2.0
}

fn sentences(s: &str) -> usize {
    s.split(['.', '!', '?', '。', '！', '？', '\n']).filter(|x| words(x) >= 2.0).count()
}

/// Every text the story's analysis shows, as plain words.
fn texts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x) {
                    ("text" | "says" | "view" | "crossVerdict" | "omits" | "angle" | "dek", Value::String(t)) if !t.trim().is_empty() => out.push(crate::editorial::rhetoric::plain(t)),
                    ("refs" | "signals" | "framing" | "notes" | "models" | "seed" | "rewrite" | "additions", _) => {}
                    _ => texts(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
        _ => {}
    }
}

/// How complex a story page has become, and why; `suggest` when admins should be
/// offered a rewrite. `additions` are those made part of the story.
pub fn complexity(story: &Value, additions: &[Value], rewrite: Option<&Value>) -> Value {
    let since = rewrite.and_then(|r| r["at"].as_i64()).unwrap_or(0);
    let merged: Vec<i64> = rewrite.map(|r| r["merged"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect()).unwrap_or_default();
    let shown: Vec<&Value> = additions.iter().filter(|a| !merged.contains(&a["id"].as_i64().unwrap_or(-1))).collect();
    let edits = shown.iter().filter(|a| a["incorporated"].as_i64().unwrap_or(0) > since).count() as i64;
    let mut all = vec![];
    if let Some(r) = rewrite {
        all.push(crate::editorial::rhetoric::plain(r["body"].as_str().unwrap_or("")));
    } else {
        texts(story, &mut all);
    }
    let points = all.len();
    for a in &shown {
        all.push(crate::editorial::rhetoric::plain(a["body"].as_str().unwrap_or("")));
    }
    let w: f64 = all.iter().map(|t| words(t)).sum();
    let n: usize = all.iter().map(|t| sentences(t).max(1)).sum();
    let asl = if n == 0 { 0.0 } else { w / n as f64 };
    let pieces = points + shown.len();
    let length = (w / 120.0).min(25.0);
    let long = ((asl - 14.0) / 14.0).clamp(0.0, 1.0) * 25.0;
    let edited = (edits as f64 * 10.0).min(30.0);
    let scattered = ((pieces as f64 - 30.0).max(0.0) / 2.0).min(20.0);
    let score = (length + long + edited + scattered).round() as i64;
    let mut reasons = vec![];
    if edits > 0 {
        reasons.push(json!({"code": "edits", "n": edits}));
    }
    if long >= 8.0 {
        reasons.push(json!({"code": "sentences", "n": asl.round() as i64}));
    }
    if length >= 15.0 {
        reasons.push(json!({"code": "length", "n": w.round() as i64}));
    }
    if scattered >= 6.0 {
        reasons.push(json!({"code": "pieces", "n": pieces}));
    }
    json!({
        "score": score.min(100), "threshold": THRESHOLD, "edits": edits, "words": w.round() as i64,
        "sentenceWords": (asl * 10.0).round() / 10.0, "pieces": pieces, "reasons": reasons,
        "suggest": score >= THRESHOLD && edits >= MIN_EDITS,
    })
}

fn rewrite_sys(lang: &str, method: &str) -> String {
    let name = crate::editorial::translate::lang_name(lang).unwrap_or("English");
    format!(
        "You are the editor of a balanced news site. Rewrite a story page that grew complex into one clear, well-formatted article in Markdown: \
a short lead, then sections with ## headings, short sentences, lists only where they help. \
Length: as long as the story needs, usually 1,500 to 3,000 words, and never more than 4,000 (a 20-minute read); a small story is shorter. Synthesize: merge what repeats, keep every distinct point, \
the case for and against with the replies, what is disputed and what is unknown. Weave readers' additions directly into the sections where they belong — do not put them in a separate \"Reader Corrections\" section at the end — and credit each where you use it \
(\"as reader be11a5 noted\"). Add nothing that is not in the page, and cite sources as [n] with the page's numbers. \
Write in {name}, the story's language. Do not translate: any quote or passage in another language stays in its own language, word for word. \
Label passages that matter with spans as the method says: [exact words]{{.claim .emotion weight=prior tone=-1 device=authority}}. \
Think briefly if you must, then write the line {MARK} alone, then the article: first line `# ` and the title, second line `> ` and a one-sentence summary, \
then the body. Nothing after the article.\n\n{method}"
    )
}

/// The article in a model's answer, as (title, dek, body): what follows the
/// last marker line (or, with none, from the first `# ` heading on).
pub fn split_article(answer: &str) -> Option<(String, String, String)> {
    let after = match answer.rfind(MARK) {
        Some(i) => &answer[i + MARK.len()..],
        None => {
            let i = answer.find("\n# ").map(|i| i + 1).or_else(|| answer.starts_with("# ").then_some(0))?;
            &answer[i..]
        }
    };
    let mut lines = after.trim_start_matches(['\n', '\r', ' ']).lines().peekable();
    let mut title = String::new();
    let mut dek = String::new();
    if let Some(l) = lines.peek().filter(|l| l.starts_with("# ")) {
        title = l[2..].trim().to_string();
        lines.next();
    }
    while lines.peek().is_some_and(|l| l.trim().is_empty()) {
        lines.next();
    }
    if let Some(l) = lines.peek().filter(|l| l.starts_with('>')) {
        dek = l.trim_start_matches('>').trim().to_string();
        lines.next();
    }
    let body = lines.collect::<Vec<_>>().join("\n").trim().trim_end_matches("```").trim().to_string();
    (body.chars().count() >= 200).then_some((title, dek, body))
}

/// Where a draft is, for the admin watching it in the Research panel.
fn progress_of(text: &str, thinking: &str) -> Value {
    match text.rfind(MARK) {
        Some(i) => {
            let article = &text[i + MARK.len()..];
            json!({"phase": "writing", "chars": article.chars().count(), "text": tail(article, 6_000)})
        }
        None => {
            // Before the marker, the answer is the model's thinking out loud.
            let think = if text.trim().is_empty() { thinking } else { text };
            json!({"phase": if think.trim().is_empty() { "waiting" } else { "thinking" }, "chars": 0, "thinking": tail(think, 1_200)})
        }
    }
}

fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    if count <= n { s.to_string() } else { format!("…{}", s.chars().skip(count - n).collect::<String>()) }
}

/// A story's page as a rewrite is made from it.
pub struct Page {
    /// The page in Markdown, with the notes made part of it at the end.
    pub text: String,
    pub lang: String,
    /// How many sources its [n] can name.
    pub sources: usize,
    /// The additions it holds.
    pub merged: Vec<i64>,
}

/// How many characters of a page the model reads: what is past that is not in a rewrite.
pub const PAGE_ROOM: usize = 48_000;

/// The page as readers see it: with its accepted edits and merged notes in their blocks.
pub async fn page(app: &App, id: &str) -> Result<Page, String> {
    let mut data = app.db.story(id).await?.ok_or("no such story")?.data;
    data["id"] = json!(id);
    let additions = app.db.story_additions(id).await?;
    crate::http::notes::apply_accepted(&mut data, &additions);
    if let Some((p, _)) = app.db.kv_get(&format!("rewrite:{id}")).await? {
        data["rewrite"] = p;
    }
    let merged = additions.iter().filter_map(|a| a["id"].as_i64()).collect();
    data["additions"] = json!(additions);
    Ok(Page {
        text: crate::http::agent::story_md(&data, &app.cfg.public_url),
        lang: crate::http::stories::story_lang(&data),
        sources: data["refs"].as_array().map_or(0, Vec::len),
        merged,
    })
}

/// Draft a rewrite with the site's model, in the background; the draft waits in
/// kv `rewrite_draft:{id}` for the admin to edit and publish.
pub fn draft_later(app: &App, id: String, by: String) {
    let app = app.clone();
    tokio::spawn(async move {
        // What went wrong is logged, and in the draft's status.
        let _ = draft(&app, &id, &by, None).await;
    });
}

/// Draft a rewrite and keep it in kv `rewrite_draft:{id}`. `again` is why the last draft
/// could not be used, when there was one.
pub async fn draft(app: &App, id: &str, by: &str, again: Option<&str>) -> Result<Value, String> {
    let now = crate::now();
    let key = format!("rewrite_draft:{id}");
    let page = page(app, id).await?;
    let method = crate::editorial::rhetoric::with_refinements(&app.db.method_refinements().await.unwrap_or_default());
    let mut user = format!("The page, as Markdown (readers' additions at the end, each with its handle):\n\n{}", util::clip(&page.text, PAGE_ROOM));
    if let Some(why) = again {
        user.push_str(&format!("\n\nYour last article could not be used: {why} Write it again."));
    }
    let sys = rewrite_sys(&page.lang, &method);
    // What the model has written so far, saved for the admin watching it.
    let live = std::sync::Arc::new(std::sync::Mutex::new(json!({"phase": "waiting"})));
    let started = now;
    let watch = {
        let (app, key, live, by) = (app.clone(), key.clone(), live.clone(), by.to_string());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(1_200)).await;
                let mut d = live.lock().map(|g| g.clone()).unwrap_or(Value::Null);
                d["status"] = json!("pending");
                d["by"] = json!(by);
                d["started"] = json!(started);
                d["model"] = json!(app.llm.route(&app.cfg.model_analysis));
                let _ = app.db.kv_set(&key, &d, crate::now()).await;
            }
        })
    };
    let progress = {
        let live = live.clone();
        move |text: &str, thinking: &str| {
            if let Ok(mut g) = live.lock() {
                let attempt = g["attempt"].clone();
                *g = progress_of(text, thinking);
                g["attempt"] = attempt;
            }
        }
    };
    // Free reasoning models may think at length: with no article, try again
    // once with much more room.
    let mut got = None;
    let mut why = String::new();
    // Room for 4,000 words (about 5,500 tokens) and some thinking.
    for (attempt, max) in [(1, 12_000u32), (2, 20_000)] {
        if let Ok(mut g) = live.lock() {
            g["attempt"] = json!(attempt);
        }
        match app.llm.text_streamed(&Payer::House, &app.cfg.model_analysis, &sys, &user, max, &progress).await {
            Ok((text, finish)) => match split_article(&text) {
                Some(a) => {
                    got = Some((a, finish));
                    break;
                }
                None => {
                    why = format!("no article in the answer ({} characters, finish {})", text.chars().count(), if finish.is_empty() { "unknown" } else { &finish });
                    tracing::warn!("rewrite {id}: {why}");
                }
            },
            Err(e) => {
                why = e.to_string();
                break;
            }
        }
    }
    watch.abort();
    let Some(((title, dek, body), finish)) = got else {
        tracing::error!("rewrite {id}: the model failed: {why}");
        let _ = app.db.kv_set(&key, &json!({"status": "failed", "why": why, "by": by, "at": now}), crate::now()).await;
        return Err(why);
    };
    let body = within_words(&crate::editorial::rhetoric::normalize_spans(&body), MAX_WORDS);
    let draft = json!({
        "status": "done", "title": util::clip(title.trim(), 200),
        "dek": util::clip(dek.trim(), 400), "body": util::clip(&body, 60_000), "minutes": read_minutes(&body),
        "lang": page.lang, "model": app.llm.route(&app.cfg.model_analysis), "finish": finish, "by": by, "at": now,
        "merged": page.merged,
    });
    let _ = app.db.kv_set(&key, &draft, now).await;
    tracing::info!(story = %id, "rewrite draft of {id} ready ({} characters)", body.len());
    Ok(draft)
}

/// The text of a rewrite, to publish.
pub struct Text<'a> {
    pub title: &'a str,
    pub dek: &'a str,
    pub body: &'a str,
    pub lang: &'a str,
    pub model: &'a str,
}

/// Publish a rewrite by `subject` that merges the additions `merged`. The one before it is
/// kept to go back to, and the story's log says who made it.
pub async fn publish(app: &App, id: &str, t: &Text<'_>, subject: &str, merged: &[i64]) -> Result<Value, String> {
    let now = crate::now();
    let key = format!("rewrite:{id}");
    let prev = app.db.kv_get(&key).await?.map(|(v, _)| v);
    let v = prev.as_ref().and_then(|p| p["v"].as_i64()).unwrap_or(0) + 1;
    let (title, model) = (t.title.trim(), util::clip(t.model.trim(), 80));
    let rw = json!({
        "v": v, "title": title, "dek": t.dek.trim(), "body": t.body, "lang": t.lang,
        "model": model, "by": util::handle(subject), "at": now, "merged": merged,
    });
    let prev_text = prev.as_ref().and_then(|p| p["body"].as_str()).unwrap_or("").to_string();
    if let Some(p) = prev {
        app.db.kv_set(&format!("rewrite_prev:{id}"), &p, now).await?;
    }
    app.db.kv_set(&key, &rw, now).await?;
    let _ = app.db.kv_del(&format!("rewrite_draft:{id}")).await;
    app.db.log_change(&crate::storage::LogEntry { story: id, at: now, subject, kind: "rewritten", title, detail: &format!("version {v}, merges {} additions", merged.len()),
        removed: &util::clip(&prev_text, 4_000), added: &util::clip(t.body, 4_000), model: &model, ..Default::default() }).await;
    tracing::info!(story = %id, "story {id} rewritten by {} (version {v}, merges {} additions)", util::handle(subject), merged.len());
    Ok(rw)
}

const TR_MD_SYS: &str = "You are a professional news translator. Translate the Markdown text faithfully and neutrally into the target language. \
Keep the Markdown exactly: headings, lists, links (translate the words, never the address), [n] source numbers, and every label span \
[words]{.claim tone=-1 ...}: translate the words inside the brackets, never the braces. Quotes in quotation marks stay as written. \
Return JSON only: {\"title\": \"\", \"dek\": \"\", \"body\": \"\"}.";

/// Translate a title, summary and Markdown text with the site's model.
pub async fn translate_md(app: &App, title: &str, dek: &str, body: &str, lang: &str) -> Result<Value, String> {
    let name = crate::editorial::translate::lang_name(lang).ok_or("no such language")?;
    let user = format!("Target language: {name}\n\n{}", json!({"title": title, "dek": dek, "body": util::clip(body, 60_000)}));
    // Room for a whole 4,000-word article (MAX_WORDS) in another language.
    let v = app.llm.json(&Payer::House, &app.cfg.model_translate, TR_MD_SYS, &user, 12_000).await.map_err(|e| e.to_string())?;
    let out_body = crate::editorial::rhetoric::normalize_spans(v["body"].as_str().unwrap_or("").trim());
    // A translation is about as long as its text.
    let (a, b) = (body.chars().count() as f64, out_body.chars().count() as f64);
    if b < a * 0.3 || b > a * 3.0 + 200.0 {
        return Err("the translation does not match the text's length".into());
    }
    Ok(json!({"title": util::clip(v["title"].as_str().unwrap_or("").trim(), 200), "dek": util::clip(v["dek"].as_str().unwrap_or("").trim(), 400), "body": out_body}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complexity_grows_with_edits_and_long_text() {
        let story = json!({"happened": [{"text": "Short and clear.", "refs": [1]}], "dek": "One line."});
        let c = complexity(&story, &[], None);
        assert!(c["score"].as_i64().unwrap() < 10 && c["suggest"] == false);
        let long = "This sentence keeps going with many clauses, which pile up and up, and then some more words follow, and still more come along after them ".repeat(30);
        let adds: Vec<Value> = (1..=4).map(|i| json!({"id": i, "incorporated": 100 + i, "body": long})).collect();
        let c = complexity(&story, &adds, None);
        assert!(c["score"].as_i64().unwrap() >= THRESHOLD, "{c}");
        assert_eq!(c["suggest"], true);
        assert_eq!(c["edits"], 4);
        // After a rewrite that merged them, nothing is left to suggest.
        let rw = json!({"at": 200, "merged": [1, 2, 3, 4], "body": "A clean synthesis. It reads well."});
        let c = complexity(&story, &adds, Some(&rw));
        assert_eq!(c["edits"], 0);
        assert_eq!(c["suggest"], false);
        assert!(words("日本語の文章") >= 3.0);
        let long = vec!["word ".repeat(900); 6].join("\n\n");
        let cut = within_words(&long, MAX_WORDS);
        assert!(words(&cut) <= MAX_WORDS && words(&cut) >= 3_000.0);
        assert_eq!(read_minutes(&cut), 18);
    }

    #[test]
    fn the_article_follows_the_marker() {
        let body = "## What was agreed\n\n".to_string() + &"The administration agreed to settle. ".repeat(8);
        let answer = format!("The user wants me to rewrite... I mention {MARK} later.\nLet me write.\n{MARK}\n# Workers get a hiring edge\n> A court must still approve it.\n\n{body}");
        let (t, d, b) = split_article(&answer).unwrap();
        assert_eq!((t.as_str(), d.as_str()), ("Workers get a hiring edge", "A court must still approve it."));
        assert!(b.starts_with("## What was agreed"));
        // No marker: from the first title on; thinking alone is no article.
        assert!(split_article(&format!("thinking\n# T\n\n{body}")).is_some());
        assert!(split_article(&"I think and think. ".repeat(60)).is_none());
        let p = progress_of("Let me think about the sources", "");
        assert_eq!(p["phase"], "thinking");
        assert_eq!(progress_of(&format!("x\n{MARK}\n# T\nabc"), "")["phase"], "writing");
    }

    #[test]
    fn rewrite_keeps_the_language() {
        let s = rewrite_sys("ja", "METHOD");
        assert!(s.contains("Write in Japanese") && s.contains("Do not translate") && s.ends_with("METHOD"));
    }
}
