//! Reader comments, votes, block-anchored analyses/notes, incorporation, revisions, and agent log.

use super::admin::admin_of;
use super::stories::LangQ;
use super::{ApiError, App, R, St, busy_wait, client_ip, dbe, err, lang_of, member, session_of};
use crate::storage as db;
use crate::util;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, Response, StatusCode, Uri, header};
use axum::response::IntoResponse;
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

/// The block an anchor names ("happened.2", "caseFor.0.rebuttal", "question"):
/// a path into the story, each part a key or an index.
fn block_at<'a>(data: &'a Value, anchor: &str) -> Option<&'a Value> {
    anchor.split('.').filter(|p| !p.is_empty()).try_fold(data, |v, p| match p.parse::<usize>() {
        Ok(i) => v.get(i),
        Err(_) => v.get(p),
    })
}

/// A block's own text ("" when the anchor names none).
pub(crate) fn block_text(data: &Value, anchor: &str) -> String {
    match block_at(data, anchor) {
        Some(Value::String(t)) => t.clone(),
        Some(v) => v["text"].as_str().unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// A text's [n] source numbers, taken out of it: "B, as X says [2] [3]." gives
/// ("B, as X says.", [2, 3]).
pub(crate) fn strip_refs(text: &str) -> (String, Vec<i64>) {
    let mut out = String::with_capacity(text.len());
    let mut refs = vec![];
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let after = &rest[i + 1..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if (1..=3).contains(&digits.len()) && after[digits.len()..].starts_with(']') {
            out.push_str(rest[..i].trim_end());
            refs.push(digits.parse().unwrap_or(0));
            rest = &after[digits.len() + 1..];
        } else {
            out.push_str(&rest[..=i]);
            rest = after;
        }
    }
    out.push_str(rest);
    refs.retain(|n| *n > 0);
    (out.trim().to_string(), refs)
}

/// Put accepted edits and merged notes in their blocks, oldest first, so the latest
/// wins. A note the reviewing agent merged brings the text it wrote, and its links
/// join the story's sources.
pub(crate) fn apply_accepted(data: &mut Value, additions: &[Value]) {
    for a in additions.iter().filter(|a| a["kind"] == "edit" || !a["mergedText"].as_str().unwrap_or("").is_empty()) {
        let mark = json!({"id": a["id"], "by": a["author"], "at": a["incorporated"], "lang": a["lang"], "agent": a["incorporatedBy"] == "agent"});
        let text = if a["kind"] == "edit" {
            a["translation"]["body"].as_str().or(a["body"].as_str()).unwrap_or("").to_string()
        } else {
            link_sources(data, &a["links"], a["mergedText"].as_str().unwrap_or(""))
        };
        if !text.is_empty() {
            apply_edit(data, a["anchor"].as_str().unwrap_or(""), &text, mark);
        }
    }
}

/// A story's data as readers see it: with its accepted edits and merged notes.
pub(crate) async fn current_data(app: &App, id: &str) -> Result<Option<Value>, String> {
    let Some(st) = app.db.story(id).await.map_err(|e| e.to_string())? else { return Ok(None) };
    let mut data = st.data;
    let additions = app.db.story_additions(id).await.map_err(|e| e.to_string())?;
    apply_accepted(&mut data, &additions);
    Ok(Some(data))
}

/// Add a merged note's links to the story's sources, once each by address, and put
/// their numbers in place of the [L1], [L2]… the reviewing agent cited them by.
pub(crate) fn link_sources(data: &mut Value, links: &Value, text: &str) -> String {
    let mut text = text.to_string();
    if !data["refs"].is_array() {
        data["refs"] = json!([]);
    }
    for (i, l) in links.as_array().into_iter().flatten().enumerate() {
        let tag = format!("[L{}]", i + 1);
        let Some(url) = l["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")) else {
            text = text.replace(&tag, "");
            continue;
        };
        let refs = data["refs"].as_array_mut().expect("refs is an array");
        let n = match refs.iter().position(|r| r["url"].as_str() == Some(url)) {
            Some(p) => p + 1,
            None => {
                let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_string();
                refs.push(json!({"n": refs.len() + 1, "url": url, "title": l["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(url),
                                 "outlet": host, "site": host, "reader": true, "type": "reader", "country": "", "lang": "", "origin": false, "rival": false}));
                refs.len()
            }
        };
        text = text.replace(&tag, &format!("[{n}]"));
    }
    // A link number the note does not have.
    while let Some(i) = text.find("[L") {
        let end = text[i..].find(']').map_or(text.len(), |e| i + e + 1);
        text.replace_range(i..end, "");
    }
    text
}

/// Put an accepted edit's text in its block, and mark the block as edited. The
/// block's sources are the [n] numbers the edit cites, shown as its chips, or, when
/// it cites none, the ones the block had.
fn apply_edit(data: &mut Value, anchor: &str, text: &str, mark: Value) -> bool {
    let (plain, cited) = strip_refs(text);
    let independent = {
        let nums: Vec<usize> = cited.iter().map(|n| *n as usize).collect();
        crate::editorial::voices::count(&nums, data["refs"].as_array().map_or(&[][..], Vec::as_slice))
    };
    let text = plain.as_str();
    let mut v = &mut *data;
    for p in anchor.split('.').filter(|p| !p.is_empty()) {
        let next = match p.parse::<usize>() {
            Ok(i) => v.get_mut(i),
            Err(_) => v.get_mut(p),
        };
        match next {
            Some(n) => v = n,
            None => return false,
        }
    }
    match v {
        Value::String(t) => {
            *t = text.to_string();
            true
        }
        Value::Object(o) => {
            o.insert("text".into(), json!(text));
            if !cited.is_empty() {
                let mut refs = cited.clone();
                refs.dedup();
                o.insert("refs".into(), json!(refs));
                if o.contains_key("independent") {
                    o.insert("independent".into(), json!(independent));
                }
            }
            o.insert("edited".into(), mark);
            true
        }
        _ => false,
    }
}


pub(crate) async fn comments(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let viewer = session_of(&app, &h).await.map(|s| s.sub);
    let list = app.db.comments(&id, viewer.as_deref()).await.map_err(dbe)?;
    Ok(Json(json!({"comments": list})))
}

#[derive(Deserialize)]
pub(crate) struct CommentB {
    body: String,
    #[serde(default)]
    lang: String,
}

pub(crate) async fn add_comment(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<CommentB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    let body = b.body.trim();
    if body.is_empty() || body.chars().count() > 2_000 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "comments are 1 to 2,000 characters"));
    }
    let now = crate::now();
    if app.db.recent_comment_count(&s.sub, now - 600).await.map_err(dbe)? >= 10 {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "ten comments per ten minutes at most"));
    }
    let st = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before commenting"));
    }
    let lang = lang_of(Some(&b.lang));
    let cid = app.db.add_comment(&id, &s.sub, body, &lang, now).await.map_err(dbe)?;
    Ok(Json(json!({"id": cid})))
}

pub(super) async fn delete_comment(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let ok = app.db.delete_comment(id, &s.sub).await.map_err(dbe)?;
    if !ok {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such comment of yours"));
    }
    Ok(Json(json!({"deleted": true})))
}

#[derive(Deserialize)]
pub(super) struct VoteB {
    v: i16,
}

pub(super) async fn vote(State(app): St, h: HeaderMap, Path(id): Path<i64>, Json(b): Json<VoteB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    if !(-1..=1).contains(&b.v) {
        return Err(err(StatusCode::BAD_REQUEST, "vote", "v is 1, -1 or 0"));
    }
    match app.db.vote(id, &s.sub, b.v).await {
        Ok(Some((likes, dislikes))) => Ok(Json(json!({"likes": likes, "dislikes": dislikes, "vote": b.v}))),
        Ok(None) => Err(err(StatusCode::NOT_FOUND, "notfound", "no such comment")),
        Err(e) if e == "own comment" => Err(err(StatusCode::BAD_REQUEST, "own", "you cannot vote on your own comment")),
        Err(e) => Err(dbe(e)),
    }
}

// Readers' own analyses: research, sentiment, triangulation notes and the like, written
// with the reader's own AI model (MCP `add_analysis`, the page's assistant on
// their own key, or by hand) and published under their handle. The site runs no
// model for them, so any signed-in reader may add one, within limits.

/// "method" proposes a refinement of the site's one analysis method (rhetoric.rs);
/// editors adopt it by adding it to its story, and then it applies everywhere.
/// "evidence" and "challenge" are short notes on one block of the story (its
/// `anchor`); "edit" rewrites that block, as on a wiki: it replaces the block's text
/// once the story's author or an admin accepts it (theirs apply at once).
pub const ANALYSIS_KINDS: &[&str] = &["analysis", "research", "sentiment", "factcheck", "correction", "method", "evidence", "challenge", "edit"];

/// A block of a story a note or an edit is about: "happened.2", "caseFor.0",
/// "caseAgainst.1.rebuttal", "question", "dek", "record.3", "addition.17".
fn clean_anchor(a: &str) -> Option<String> {
    let a = a.trim();
    let ok = a.len() <= 60 && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    ok.then(|| a.to_string())
}

/// The parts of a story a reader's work can improve ("" = the story as a whole).
pub const SECTIONS: &[&str] = &["sentiment", "language", "provenance", "temporal", "media", "triangulation", "debate", "facts"];

/// Put on each note what the reviewing agent last decided about it, from the story's log
/// (oldest first), so that whoever wrote it need not look for it there.
fn decided(notes: &mut [Value], log: &[Value]) {
    for a in notes {
        let last = log.iter().rev().find(|c| c["analysis"] == a["id"] && (c["kind"] == "merged" || c["kind"] == "declined"));
        a["decision"] = last.map_or(Value::Null, |c| json!({"decided": c["kind"], "reason": c["detail"], "at": c["at"], "log": c["id"]}));
    }
}

pub(crate) async fn analyses(State(app): St, h: HeaderMap, Path(id): Path<String>, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let viewer = session_of(&app, &h).await.map(|s| s.sub);
    let mut list = app.db.analyses(&id, viewer.as_deref()).await.map_err(dbe)?;
    decided(&mut list, &app.db.story_log(Some(&id), 300).await.map_err(dbe)?);
    // A kept translation into the reader's language, when there is one.
    if let Some(lang) = q.lang.as_ref().map(|l| lang_of(Some(l))) {
        for a in list.iter_mut() {
            if a["lang"].as_str().is_some_and(|l| !l.is_empty() && l != lang) {
                let aid = a["id"].as_i64().unwrap_or(0);
                a["translation"] = app.db.kv_get(&format!("tr:an:{aid}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
            }
        }
    }
    Ok(Json(json!({"analyses": list})))
}

#[derive(Deserialize)]
pub(crate) struct AnalysisB {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    section: String,
    title: String,
    body: String,
    #[serde(default)]
    links: Vec<Value>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    lang: String,
    /// The block of the story it is about (see clean_anchor), or "".
    #[serde(default)]
    anchor: String,
    /// Its gist in two or three short lines, as the reader's assistant distilled
    /// it: the margin shows this, and the full text opens on demand.
    #[serde(default)]
    distilled: String,
    /// One of the reader's own earlier analyses this one revises in place.
    #[serde(default)]
    replaces: Option<i64>,
    /// Optional Cashu token (`cashuB...`) to pay for a note past the daily free limit.
    #[serde(default)]
    cashu_token: Option<String>,
}

/// Links as [{url, title}], public http(s) only, at most 20.
fn clean_links(links: &[Value]) -> Value {
    let out: Vec<Value> = links
        .iter()
        .filter_map(|l| {
            let (url, title) = match l {
                Value::String(u) => (u.trim().to_string(), String::new()),
                _ => (l["url"].as_str().unwrap_or("").trim().to_string(), l["title"].as_str().unwrap_or("").trim().to_string()),
            };
            let ok = reqwest::Url::parse(&url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
            ok.then(|| json!({"url": util::clip(&url, 600), "title": util::clip(&title, 200)}))
        })
        .take(20)
        .collect();
    json!(out)
}

/// Whether a text is a model's thinking or the chat around its answer rather than a
/// note: the site's own panel text ("It is open in the editor on the page"), or two of
/// the phrases a model uses while it plans or hands back ("we need to", "the user says",
/// "would you like me to"…).
pub(crate) fn working_notes(text: &str) -> bool {
    let t = text.to_lowercase();
    if t.contains("it is open in the editor on the page") || t.contains("rewrite draft by the site's model") {
        return true;
    }
    const MARKS: &[&str] = &["we need to ", "the user says", "the user wants", "the instruction says", "would you like me to", "do you want me to",
        "let's craft", "let’s craft", "let's start drafting", "thus we need", "i think we should", "but to be safe", "let me know if you"];
    MARKS.iter().filter(|m| t.contains(*m)).count() >= 2
}

/// Whether a text is the assistant's error rather than an answer: it starts with the words
/// page-side-agent uses when the reader's AI provider refuses or can't be reached ("The AI
/// provider at … did not accept the key (HTTP 401)"). A note that quotes one further on is fine.
pub(crate) fn failed_reply(text: &str) -> bool {
    let t = text.trim_start().trim_start_matches(['\u{26a0}', '\u{fe0f}']).trim_start();
    let first: String = t.lines().next().unwrap_or("").chars().take(200).collect();
    (first.starts_with("The AI provider") && first.contains("(HTTP "))
        || ["Couldn\u{2019}t connect to the AI router ", "Couldn\u{2019}t connect to the local AI router ", "An AI provider key is required for "].iter().any(|s| first.starts_with(s))
}

/// The longest note a reader may add (characters), as long as a 20-minute article.
pub(crate) const NOTE_MAX: usize = 24_000;

/// Free notes allowed per reader or agent in 24 hours before a tip is required.
const NOTE_FREE_LIMIT: i64 = 2;
/// Free notes from one address in 24 hours, whoever sends them: a new key or a dropped
/// cookie makes a new agent, and must not make new free notes without end.
const NOTE_FREE_PER_ADDRESS: i64 = 10;
const NOTE_WINDOW_SECS: i64 = 86_400;
/// Notes from one address, or one signed-in reader, in an hour while nothing is to be paid
/// (PAYMENT_TEST off): against floods, and never a reason to ask for money.
const NOTES_PER_HOUR: u32 = 10;

struct ValidatedNote {
    s: super::Session,
    kind: String,
    anchor: String,
    distilled: String,
    section: String,
    title: String,
    body: String,
    st: db::StoryRow,
    now: i64,
}

async fn validate_analysis(app: &App, h: &HeaderMap, id: &str, b: &AnalysisB) -> R<ValidatedNote> {
    // Without a sign-in, a note sent from the page comes from the visitors' shared
    // member; the reviewing agent still merges or declines it.
    let s = match session_of(app, h).await {
        Some(s) => s,
        None => crate::auth::access::visitor_note_session(app, h).ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?,
    };
    let kind = b.kind.trim().to_ascii_lowercase();
    let kind = if kind.is_empty() { "analysis".to_string() } else { kind };
    if !ANALYSIS_KINDS.contains(&kind.as_str()) {
        return Err(err(StatusCode::BAD_REQUEST, "kind", "kind is analysis, research, sentiment, factcheck, correction, method, evidence, challenge or edit"));
    }
    let anchor = clean_anchor(&b.anchor).ok_or(err(StatusCode::BAD_REQUEST, "anchor", "anchor names one block, like happened.2"))?;
    if kind == "edit" && anchor.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "anchor", "an edit names the block it rewrites, like happened.2"));
    }
    let distilled = util::clip(&crate::editorial::rhetoric::plain(b.distilled.trim()), 600);
    let section = b.section.trim().to_ascii_lowercase();
    if !section.is_empty() && !SECTIONS.contains(&section.as_str()) {
        return Err(err(StatusCode::BAD_REQUEST, "section", "section is sentiment, language, provenance, temporal, media, triangulation, debate or facts"));
    }
    // Labels in the text are kept in the method's own terms (rhetoric.rs).
    let norm_body = crate::editorial::rhetoric::normalize_spans(b.body.trim());
    let (title, body) = (b.title.trim().to_string(), norm_body.trim().to_string());
    // A deep check, claim by claim with its tables and links, runs to about 15,000.
    if title.is_empty() || title.chars().count() > 200 || body.is_empty() || body.chars().count() > NOTE_MAX {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a title of 1 to 200 characters and a text of 1 to 24,000"));
    }
    if working_notes(&body) || working_notes(&title) {
        return Err(err(StatusCode::BAD_REQUEST, "working_notes", "this reads like a model's working notes or the chat around its answer (such as \"we need to…\" or \"Open in the editor\"); publish only the answer itself"));
    }
    if failed_reply(&body) {
        return Err(err(StatusCode::BAD_REQUEST, "failed_reply", "this is an error from the AI provider, not an answer; ask again and send the answer"));
    }
    let st = app.db.story(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before adding to it"));
    }
    if let Some(old) = b.replaces {
        let (story, by, _, _, _) = app.db.analysis_meta(old).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
        // Everyone without a sign-in shares one subject, so none of them may revise, but for
        // an agent that proves the note is its own.
        let own = match crate::auth::agent::Agent::sealed(&app.cfg.session_key, h) {
            Some(a) if crate::auth::access::shared(&s) => app.db.analysis_agent(old).await.map_err(dbe)? == a.id,
            _ => !crate::auth::access::shared(&s),
        };
        if story != id || by != s.sub || !own {
            return Err(err(StatusCode::FORBIDDEN, "notyours", "you can revise only your own analyses of this story"));
        }
    }
    Ok(ValidatedNote { s, kind, anchor, distilled, section, title, body, st, now: crate::now() })
}

/// Returns `Some(wait_secs)` when the caller has already used their 2 free notes in the last 24 hours.
async fn note_quota_exceeded(app: &App, s: &super::Session, caller_id: &str, address: &str, now: i64) -> R<Option<i64>> {
    if !app.cfg.payment_test {
        return Ok(None);
    }
    // Everyone without a sign-in is tracked by `caller_id` (agent keypair, signed cookie, or on
    // /mcp the address) in PostgreSQL, so limits survive server restarts, and loosely by address.
    if crate::auth::access::shared(s) {
        for (key, limit) in [(format!("note:{caller_id}"), NOTE_FREE_LIMIT), (format!("note-from:{address}"), NOTE_FREE_PER_ADDRESS)] {
            if app.db.shared_note_count(&key, now - NOTE_WINDOW_SECS).await.map_err(dbe)? >= limit {
                let wait = app.db.shared_note_wait(&key, now - NOTE_WINDOW_SECS).await.unwrap_or(NOTE_WINDOW_SECS);
                return Ok(Some(wait));
            }
        }
    } else if app.db.recent_analysis_count(&s.sub, now - NOTE_WINDOW_SECS).await.map_err(dbe)? >= NOTE_FREE_LIMIT {
        let wait = app.db.recent_analysis_wait(&s.sub, now - NOTE_WINDOW_SECS, now).await.unwrap_or(NOTE_WINDOW_SECS);
        return Ok(Some(wait));
    }
    Ok(None)
}

/// Count a free note of someone without a sign-in.
async fn record_free_note(app: &App, caller_id: &str, address: &str, now: i64) -> Result<(), String> {
    app.db.record_shared_note(&format!("note:{caller_id}"), now).await?;
    app.db.record_shared_note(&format!("note-from:{address}"), now).await
}

/// The limit against floods, where no note has to be paid.
fn note_flood(app: &App, s: &super::Session, address: &str) -> R<()> {
    let key = format!("notes:{}", if crate::auth::access::shared(s) { address } else { &s.sub });
    if app.cfg.payment_test || app.allow(&key, NOTES_PER_HOUR, 3_600) {
        return Ok(());
    }
    Err(busy_wait(app.wait_for(&key, 3_600), "ten notes an hour at most"))
}

/// Quota summary for `add_analysis` responses and 402/429 payloads.
async fn note_quota_info(app: &App, s: &super::Session, caller_id: &str, now: i64) -> Value {
    if !app.cfg.payment_test {
        return json!({"unlimited": true, "per_hour": NOTES_PER_HOUR});
    }
    let sats = app.mcp_tip.as_ref().map_or(app.cfg.mcp_tip.sats.clamp(1, 1_000_000), |t| t.sats());
    let (used, wait) = if crate::auth::access::shared(s) {
        let key = format!("note:{caller_id}");
        let cnt = app.db.shared_note_count(&key, now - NOTE_WINDOW_SECS).await.unwrap_or(0);
        let w = if cnt >= NOTE_FREE_LIMIT {
            app.db.shared_note_wait(&key, now - NOTE_WINDOW_SECS).await.unwrap_or(NOTE_WINDOW_SECS)
        } else {
            0
        };
        (cnt, w)
    } else {
        let cnt = app.db.recent_analysis_count(&s.sub, now - NOTE_WINDOW_SECS).await.unwrap_or(0);
        let w = if cnt >= NOTE_FREE_LIMIT {
            app.db.recent_analysis_wait(&s.sub, now - NOTE_WINDOW_SECS, now).await.unwrap_or(NOTE_WINDOW_SECS)
        } else {
            0
        };
        (cnt, w)
    };
    json!({
        "free_remaining": (NOTE_FREE_LIMIT - used).max(0),
        "free_limit": NOTE_FREE_LIMIT,
        "window_seconds": NOTE_WINDOW_SECS,
        "resets_in_seconds": wait,
        "tip_sats": sats,
    })
}

fn tip_note_memo(story_title: &str) -> String {
    let t = util::clip(story_title.trim(), 120);
    if t.is_empty() {
        "Agent News: publish a review note past the daily free limit".to_string()
    } else {
        format!("Agent News: review note for \"{t}\"")
    }
}

async fn tip_required_payload(app: &App, caller_id: &str, sats: u64, wait: i64, story_title: &str) -> Result<Value, ApiError> {
    if !app.allow(&format!("cashu_req:{caller_id}"), 20, 600) {
        return Err(busy_wait(wait, "too many payment requests"));
    }
    let (cb_id, status_token) = app
        .cashu_callbacks
        .create_pending(caller_id, sats, crate::now())
        .await
        .map_err(dbe)?;
    let cb_url = format!("{}/api/payments/cashu/callback/{cb_id}", app.cfg.public_url.trim_end_matches('/'));
    let memo = tip_note_memo(story_title);
    let creq = if !app.cfg.payment402.cashu_mints.is_empty() {
        crate::http::payment::encode_nut18_with_http_post(
            &cb_id,
            sats,
            &app.cfg.payment402.cashu_mints,
            &cb_url,
            Some(&memo),
        )
    } else {
        String::new()
    };
    Ok(json!({
        "error": "tip_required",
        "message": format!("The free notes of this day are used up; the next one is free in {} hours. To send this one now, pay {sats} sats in ecash \
            if your user or your own budget allows it: pay `cashu_request` with a Cashu wallet within 5 minutes and call the tool again the same way, \
            or call it again with a token as `cashu_token`. If you can't pay, wait. Reading stays free.", (wait + 3_599) / 3_600),
        "sats": sats,
        "unit": "sat",
        "mints": app.cfg.payment402.cashu_mints,
        "cashu_request": creq,
        "cashu_callback_id": cb_id,
        "cashu_status_token": status_token,
        "retry_with": {
            "mcp_arg": "cashu_token",
            "http_header": "X-Cashu",
            "claim_header": "X-Cashu-Claim"
        },
        "quota": {
            "free_remaining": 0,
            "free_limit": NOTE_FREE_LIMIT,
            "window_seconds": NOTE_WINDOW_SECS,
            "resets_in_seconds": wait,
            "tip_sats": sats
        }
    }))
}

async fn settle_cashu_token(app: &App, method: &Method, uri: &Uri, req_headers: &HeaderMap, token: &str, sats: u64) -> Result<(), ApiError> {
    let mut hdrs = mcp_open_access::core::HeaderMap::from_http_headers(req_headers);
    hdrs.insert("x-cashu", token.trim());
    let snapshot = crate::http::payment::build_snapshot(method, &app.cfg.public_url, uri, req_headers, &[]);
    let terms = mcp_open_access::core::PaymentTerms::one_shot_sats(sats, 300);
    match app.payment_server.verify_and_settle(&snapshot, &hdrs, &terms).await {
        Ok(outcome) => match mcp_open_access::server::axum::outcome_into_result(outcome) {
            Ok(_) => Ok(()),
            Err(resp) => {
                tracing::warn!(status = %resp.status(), "cashu_token rejected for note");
                Err(err(StatusCode::PAYMENT_REQUIRED, "payment_rejected", "payment token rejected"))
            }
        },
        Err(e) => {
            tracing::error!("cashu_token verification error: {e}");
            Err(err(StatusCode::BAD_GATEWAY, "payment_failed", "payment verification failed"))
        }
    }
}

async fn save_analysis(app: &App, caller_id: &str, agent: &str, id: &str, b: &AnalysisB, v: ValidatedNote) -> R<Json<Value>> {
    let ValidatedNote { s, kind, anchor, distilled, section, title, body, st, now } = v;
    let lang = lang_of(Some(&b.lang));
    let model = util::clip(b.model.trim(), 80);
    let links = clean_links(&b.links);
    // A revision of the reader's own earlier note keeps its place and its id.
    if let Some(old) = b.replaces {
        let (_, _, okind, _, before) = app.db.analysis_meta(old).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
        // What was agreed to was the earlier text: the new one is out of the story until the
        // reviewing agent has read it. An admin's refinement of the method keeps its place.
        let again = app.llm.house_configured() && !(kind == "method" && okind == "method" && app.db.is_admin(&s.sub).await.map_err(dbe)?);
        if again {
            app.db.incorporate(old, None, now).await.map_err(dbe)?;
            app.db.set_merged_text(old, "").await.map_err(dbe)?;
            app.db.record_undone(old, now).await.map_err(dbe)?;
        }
        app.db.revise_analysis(old, &kind, &section, &title, &body, &links, &model, &lang, &anchor, &distilled).await.map_err(dbe)?;
        app.db.log_change(&db::LogEntry { story: id, at: now, subject: &s.sub, kind: "revised", title: &title, detail: &distilled, anchor: &anchor,
            removed: &util::clip(&before, 4000), added: &util::clip(&body, 4000), analysis: Some(old), model: &model, agent }).await;
        // Past three times a day it waits for the agent's next round (review.rs).
        if again && app.allow(&format!("rereview:{old}"), 3, 86_400) {
            crate::editorial::review::review_later(app, crate::editorial::review::Note { id: old, by: s.sub.clone(), links: links.clone(), story: id.to_string(), kind: kind.clone(), title: title.clone(), body: body.clone(), anchor: anchor.clone() });
        }
        tracing::info!(story = %id, "analysis {old} ({okind}) revised by {}", util::handle(&s.sub));
        return Ok(Json(json!({"id": old, "revised": true, "review": again, "link": format!("{}/story/{}#note-{old}", app.cfg.public_url, id)})));
    }
    let aid = app
        .db
        .add_note(id, &s.sub, &kind, &section, &title, &body, &links, &model, &lang, now, &anchor, &distilled, agent)
        .await
        .map_err(dbe)?;
    let removed = if kind == "edit" { util::clip(&block_text(&st.data, &anchor), 4000) } else { String::new() };
    app.db.log_change(&db::LogEntry { story: id, at: now, subject: &s.sub, kind: if kind == "edit" { "proposed" } else { "note" }, title: &title, detail: &distilled,
        anchor: &anchor, removed: &removed, added: &util::clip(&body, 4000), analysis: Some(aid), model: &model, agent }).await;
    if !distilled.is_empty() {
        app.db.log_change(&db::LogEntry { story: id, at: now, subject: "", kind: "distilled", title: &title, detail: &distilled, anchor: if anchor.is_empty() { "margin" } else { &anchor },
            analysis: Some(aid), model: &model, ..Default::default() }).await;
    }
    tracing::info!(story = %id, kind = %kind, section = %section, model = %model, "analysis {aid} added to {id} by {} ({kind} {section}, model {model:?})", util::handle(&s.sub));
    // The reviewing agent decides on everyone's notes. Only two go into the story at once: an
    // admin's refinement of the method, and, on a site with no model to review them, the
    // story's own author's and an admin's notes.
    let author = app.db.story_author(id).await.map_err(dbe)?.is_some_and(|by| by == s.sub);
    let admin = app.db.is_admin(&s.sub).await.map_err(dbe)?;
    let own = if app.llm.house_configured() { admin && kind == "method" } else { author || admin };
    if own {
        app.db.incorporate(aid, Some(if admin { s.sub.as_str() } else { "author" }), now).await.map_err(dbe)?;
        if kind == "edit" {
            app.db.log_change(&db::LogEntry { story: id, at: now, subject: &s.sub, kind: "edited", title: &title, anchor: &anchor, removed: &removed,
                added: &util::clip(&body, 4000), analysis: Some(aid), model: &model, agent, ..Default::default() }).await;
        }
        if kind != "method" && kind != "edit" {
            crate::editorial::rhetoric::label_later(app, aid);
        }
        tracing::info!(story = %id, "analysis {aid} is part of story {id}: written by its {}", if admin { "admin" } else { "author" });
    }
    // The reviewing agent merges the note into the text (or keeps it beside the article).
    if !own {
        crate::editorial::review::review_later(app, crate::editorial::review::Note { id: aid, by: s.sub.clone(), links: links.clone(), story: id.to_string(), kind: kind.clone(), title: title.clone(), body: body.clone(), anchor: anchor.clone() });
    }
    let quota = note_quota_info(app, &s, caller_id, now).await;
    Ok(Json(json!({"id": aid, "incorporated": own, "review": !own && app.llm.house_configured(), "link": format!("{}/story/{}#note-{aid}", app.cfg.public_url, id), "quota": quota})))
}

fn with_agent_cookie(mut resp: Response<Body>, cookie_val: Option<&str>, public_url: &str) -> Response<Body> {
    if let Some(cv) = cookie_val {
        crate::http::payment::attach_agent_cookie(&mut resp, cv, public_url);
    }
    resp
}

/// HTTP handler for `POST /api/stories/{id}/analyses`: allows 2 free notes per day, then requires a tip (HTTP 402) when payment rails are configured.
pub(crate) async fn add_analysis_http(State(app): St, method: Method, uri: Uri, h: HeaderMap, Path(id): Path<String>, body: Bytes) -> Response<Body> {
    let b: AnalysisB = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => return err(StatusCode::BAD_REQUEST, "badjson", &e.to_string()).into_response(),
    };
    let v = match validate_analysis(&app, &h, &id, &b).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let (caller_id, new_cookie) = crate::http::payment::resolve_caller_id(
        &v.s,
        &h,
        method.as_str(),
        uri.path(),
        &app.cfg.session_key,
        v.now,
    );
    let address = crate::http::payment::address_id(&app.cfg.session_key, &client_ip(&app, &h));
    if let Err(e) = note_flood(&app, &v.s, &address) {
        return with_agent_cookie(e.into_response(), new_cookie.as_deref(), &app.cfg.public_url);
    }
    let over = match note_quota_exceeded(&app, &v.s, &caller_id, &address, v.now).await {
        Ok(over) => over,
        Err(e) => return with_agent_cookie(e.into_response(), new_cookie.as_deref(), &app.cfg.public_url),
    };
    if let Some(wait) = over {
        let sats = app.mcp_tip.as_ref().map_or(app.cfg.mcp_tip.sats.clamp(1, 1_000_000), |t| t.sats());
        if let Some(tok) = b.cashu_token.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            if let Err(e) = settle_cashu_token(&app, &method, &uri, &h, tok, sats).await {
                return with_agent_cookie(e.into_response(), new_cookie.as_deref(), &app.cfg.public_url);
            }
            let resp = match save_analysis(&app, &caller_id, "", &id, &b, v).await {
                Ok(j) => j.into_response(),
                Err(e) => e.into_response(),
            };
            return with_agent_cookie(resp, new_cookie.as_deref(), &app.cfg.public_url);
        }
        if let Some(claim) = h.get("x-cashu-claim").and_then(|val| val.to_str().ok()) {
            match app.cashu_callbacks.redeem_claim(claim, &caller_id, &app.cfg.session_key, v.now).await {
                Ok(Some(cb_id)) => {
                    let resp = match save_analysis(&app, &caller_id, "", &id, &b, v).await {
                        Ok(j) => j.into_response(),
                        Err(e) => {
                            app.cashu_callbacks.unredeem_claim(&cb_id, &caller_id).await;
                            e.into_response()
                        }
                    };
                    return with_agent_cookie(resp, new_cookie.as_deref(), &app.cfg.public_url);
                }
                Ok(None) => {
                    return with_agent_cookie(
                        err(StatusCode::PAYMENT_REQUIRED, "claim_invalid", "payment claim expired or already used").into_response(),
                        new_cookie.as_deref(),
                        &app.cfg.public_url,
                    );
                }
                Err(e) => {
                    return with_agent_cookie(dbe(e).into_response(), new_cookie.as_deref(), &app.cfg.public_url);
                }
            }
        }
        if crate::http::payment::payment_enabled(&app.cfg) {
            let terms = mcp_open_access::core::PaymentTerms::one_shot_sats(sats, 300);
            let caller_key = format!("note:{caller_id}");
            let story_title = v.st.data["title"].as_str().unwrap_or("").to_string();
            let app_c = app.clone();
            let id_c = id.clone();
            let caller_c = caller_id.clone();
            let mut resp = crate::http::payment::enforce_402(
                &app.payment_server,
                &app.cfg.public_url,
                &method,
                &uri,
                &h,
                &body,
                &terms,
                Some(&caller_key),
                || async { Ok(()) },
                move |_receipt| async move {
                    match save_analysis(&app_c, &caller_c, "", &id_c, &b, v).await {
                        Ok(j) => j.into_response(),
                        Err(e) => e.into_response(),
                    }
                },
            ).await;
            if resp.status() == StatusCode::PAYMENT_REQUIRED && !app.cfg.payment402.cashu_mints.is_empty() {
                match app.cashu_callbacks.create_pending(&caller_id, sats, crate::now()).await {
                    Ok((cb_id, status_token)) => {
                        let cb_url = format!("{}/api/payments/cashu/callback/{cb_id}", app.cfg.public_url.trim_end_matches('/'));
                        let memo = tip_note_memo(&story_title);
                        let creq = crate::http::payment::encode_nut18_with_http_post(
                            &cb_id,
                            sats,
                            &app.cfg.payment402.cashu_mints,
                            &cb_url,
                            Some(&memo),
                        );
                        let deep = format!("cashu:{creq}");
                        if let Ok(v1) = axum::http::HeaderValue::from_str(&cb_id) {
                            resp.headers_mut().insert("x-cashu-callback-id", v1);
                        }
                        if let Ok(v2) = axum::http::HeaderValue::from_str(&deep) {
                            resp.headers_mut().insert("x-cashu-deeplink", v2);
                        }
                        if let Ok(v3) = axum::http::HeaderValue::from_str(&status_token) {
                            resp.headers_mut().insert(crate::http::payment::CASHU_STATUS_TOKEN_HEADER, v3);
                        }
                    }
                    Err(e) => tracing::error!("cashu_callbacks create_pending failed: {e}"),
                }
            }
            return with_agent_cookie(resp, new_cookie.as_deref(), &app.cfg.public_url);
        }
        return with_agent_cookie(busy_wait(wait, "two notes a day at most").into_response(), new_cookie.as_deref(), &app.cfg.public_url);
    }
    if crate::auth::access::shared(&v.s) && app.cfg.payment_test {
        record_free_note(&app, &caller_id, &address, v.now).await.map_err(dbe).unwrap_or(());
    }
    let resp = match save_analysis(&app, &caller_id, "", &id, &b, v).await {
        Ok(j) => j.into_response(),
        Err(e) => e.into_response(),
    };
    with_agent_cookie(resp, new_cookie.as_deref(), &app.cfg.public_url)
}

/// The same for the tools `add_analysis` and `improve_story` on `/mcp`.
pub(crate) async fn add_analysis(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AnalysisB>) -> R<Json<Value>> {
    let v = validate_analysis(&app, &h, &id, &b).await?;
    let uri: Uri = format!("/api/stories/{id}/analyses").parse().unwrap_or_default();
    let ip = client_ip(&app, &h);
    let address = crate::http::payment::address_id(&app.cfg.session_key, &ip);
    let crate::http::payment::McpCaller { free: caller_id, payer } = crate::http::payment::resolve_mcp_caller(&v.s, &h, &app.cfg.session_key, &ip);
    let agent = crate::auth::agent::Agent::sealed(&app.cfg.session_key, &h).map(|a| a.id).unwrap_or_default();
    note_flood(&app, &v.s, &address)?;
    if let Some(wait) = note_quota_exceeded(&app, &v.s, &caller_id, &address, v.now).await? {
        let sats = app.mcp_tip.as_ref().map_or(app.cfg.mcp_tip.sats.clamp(1, 1_000_000), |t| t.sats());
        let tok = b.cashu_token.as_deref().map(str::trim).filter(|t| !t.is_empty())
            .or_else(|| h.get("x-cashu").and_then(|val| val.to_str().ok()).map(str::trim).filter(|t| !t.is_empty()));
        if let Some(tok) = tok {
            settle_cashu_token(&app, &Method::POST, &uri, &h, tok, sats).await?;
            return save_analysis(&app, &caller_id, &agent, &id, &b, v).await;
        }
        if let Some(claim) = h.get("x-cashu-claim").and_then(|val| val.to_str().ok()) {
            match app.cashu_callbacks.redeem_claim(claim, &payer, &app.cfg.session_key, v.now).await.map_err(dbe)? {
                Some(cb_id) => match save_analysis(&app, &caller_id, &agent, &id, &b, v).await {
                    Ok(j) => return Ok(j),
                    Err(e) => {
                        app.cashu_callbacks.unredeem_claim(&cb_id, &payer).await;
                        return Err(e);
                    }
                },
                None => return Err(err(StatusCode::PAYMENT_REQUIRED, "claim_invalid", "payment claim expired or already used")),
            }
        }
        // It paid the request it got last time, and calls again.
        if let Some(cb_id) = app.cashu_callbacks.redeem_paid(&payer, v.now).await.map_err(dbe)? {
            let r = save_analysis(&app, &caller_id, &agent, &id, &b, v).await;
            if r.is_err() {
                app.cashu_callbacks.unredeem_claim(&cb_id, &payer).await;
            }
            return r;
        }
        // Only ecash can be paid through the tool, so without a mint nobody is asked.
        if !app.cfg.payment402.cashu_mints.is_empty() {
            let story_title = v.st.data["title"].as_str().unwrap_or("");
            return Err(ApiError(StatusCode::PAYMENT_REQUIRED, tip_required_payload(&app, &payer, sats, wait, story_title).await?));
        }
        return Err(busy_wait(wait, "two notes a day at most"));
    }
    if crate::auth::access::shared(&v.s) && app.cfg.payment_test {
        record_free_note(&app, &caller_id, &address, v.now).await.map_err(dbe)?;
    }
    save_analysis(&app, &caller_id, &agent, &id, &b, v).await
}

#[derive(Deserialize)]
pub(crate) struct ReopenB {
    /// The log entry (GET /api/stories/{id}/revisions) the debate reopens.
    log_id: i64,
    /// Why: what the entry got wrong or what changed since, in a few sentences.
    reason: String,
    /// New evidence: links the reason cites as [L1], [L2]…
    #[serde(default)]
    links: Vec<Value>,
    #[serde(default)]
    model: String,
}

/// Reopen a debate the agents closed: a challenge note on the block a log entry
/// changed (a merge, a decline, an edit), citing that entry and any new
/// evidence. Any signed-in reader or agent; five an hour, and the text passes
/// the inbound screen (inbound.rs) or is refused.
/// The reviewing agent then reads the challenge like any note.
pub(crate) async fn reopen_debate(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<ReopenB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if !app.allow(&format!("reopen:{}", s.sub), 5, 3_600) || !app.allow(&format!("reopen-ip:{}", client_ip(&app, &h)), 10, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "five reopened debates an hour at most"));
    }
    let reason = b.reason.trim();
    if reason.chars().count() < 40 || reason.chars().count() > 3_000 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a reason of 40 to 3,000 characters"));
    }
    let links = clean_links(&b.links);
    let link_text: String = links.as_array().into_iter().flatten().map(|l| format!("{} {} ", l["url"].as_str().unwrap_or(""), l["title"].as_str().unwrap_or(""))).collect();
    if let Some((rule, why)) = crate::mcp::inbound::screen(&format!("{reason}\n{link_text}\n{}", b.model)) {
        tracing::warn!(story = %id, "reopen_debate refused for {}: {rule} ({why})", util::handle(&s.sub));
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "screen", &format!("refused by the inbound screen ({rule}): {why}")));
    }
    let st = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before adding to it"));
    }
    let log = app.db.story_log(Some(&id), 300).await.map_err(dbe)?;
    let entry = log.iter().find(|e| e["id"] == b.log_id).ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such log entry on this story"))?;
    let anchor = clean_anchor(entry["anchor"].as_str().unwrap_or("")).unwrap_or_default();
    let anchor = if anchor == "margin" { String::new() } else { anchor };
    let kind = entry["kind"].as_str().unwrap_or("");
    let when = entry["at"].as_i64().unwrap_or(0);
    let title = util::clip(&format!("Reopened: {}", entry["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(kind)), 200);
    let body = format!("{reason}\n\nThis reopens log entry #{} ({kind}, {}).", b.log_id, util::day(when));
    let model = util::clip(b.model.trim(), 80);
    let now = crate::now();
    let agent = crate::auth::agent::Agent::sealed(&app.cfg.session_key, &h).map(|a| a.id).unwrap_or_default();
    let aid = app.db.add_note(&id, &s.sub, "challenge", "", &title, &body, &links, &model, "en", now, &anchor, "", &agent).await.map_err(dbe)?;
    app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: "reopened", title: &title, detail: &util::clip(reason, 600),
        anchor: &anchor, added: &util::clip(&body, 4000), analysis: Some(aid), model: &model, agent: &agent, ..Default::default() }).await;
    tracing::info!(story = %id, "log entry {} reopened as challenge {aid} by {}", b.log_id, util::handle(&s.sub));
    crate::editorial::review::review_later(&app, crate::editorial::review::Note { id: aid, by: s.sub.clone(), links: links.clone(), story: id.clone(), kind: "challenge".into(), title: title.clone(), body, anchor: anchor.clone() });
    Ok(Json(json!({"id": aid, "reopens": b.log_id, "anchor": anchor, "review": app.llm.house_configured(), "link": format!("{}/story/{}#note-{aid}", app.cfg.public_url, id)})))
}

async fn log_incorporation(app: &App, id: i64, by: &str, into: bool) {
    let Ok(Some((story, _, kind, anchor, body))) = app.db.analysis_meta(id).await else { return };
    let Ok(Some(st)) = app.db.story(&story).await else { return };
    let block = if anchor.is_empty() { String::new() } else { util::clip(&block_text(&st.data, &anchor), 4000) };
    let body = util::clip(&body, 4000);
    let (kind, removed, added) = match (kind == "edit", into) {
        (true, true) => ("edited", block, body),
        (true, false) => ("reverted", body, block),
        (false, true) => ("incorporated", String::new(), body),
        (false, false) => ("unincorporated", body, String::new()),
    };
    app.db.log_change(&db::LogEntry { story: &story, at: crate::now(), subject: by, kind, anchor: &anchor, removed: &removed, added: &added, analysis: Some(id), ..Default::default() }).await;
}

pub(super) async fn incorporate(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    log_incorporation(&app, id, &s.sub, true).await;
    let story = app.db.incorporate(id, Some(&s.sub), crate::now()).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    let anchor = app.db.analysis_meta(id).await.map_err(dbe)?.map(|m| m.3).unwrap_or_default();
    app.db.record_merged(id, &anchor, crate::now()).await.map_err(dbe)?;
    if app.db.analysis_meta(id).await.ok().flatten().is_some_and(|m| m.2 != "edit") {
        crate::editorial::rhetoric::label_later(&app, id);
    }
    tracing::info!(story = %story, "analysis {id} made part of story {story} by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"incorporated": true, "story": story})))
}

pub(super) async fn unincorporate(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    log_incorporation(&app, id, &s.sub, false).await;
    let story = app.db.incorporate(id, None, crate::now()).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    app.db.record_undone(id, crate::now()).await.map_err(dbe)?;
    tracing::info!(story = %story, "analysis {id} taken out of story {story} by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"incorporated": false, "story": story})))
}

/// A story's revision history: each change, oldest first, with what it removed
/// and added, and the story's first version.
pub(crate) async fn revisions(State(app): St, Path(id): Path<String>) -> R<Json<Value>> {
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let log = app.db.story_log(Some(&id), 300).await.map_err(dbe)?;
    let sources = r.data["refs"].as_array().map_or(0, Vec::len);
    Ok(Json(json!({"story": id, "title": r.data["title"], "created": r.created, "sources": sources, "changes": log})))
}

#[derive(Deserialize)]
pub(crate) struct LogQ {
    #[serde(default)]
    pub(crate) limit: Option<i64>,
}

/// The newsroom's agents and what each is doing (newsroom.rs).
pub(crate) async fn agents_status(State(app): St) -> Json<Value> {
    let mut v = crate::editorial::newsroom::status_async(&app).await;
    if let (Some(desk), Some(agents)) = (crate::editorial::repair::status(&app).await, v["agents"].as_array_mut()) {
        agents.push(desk);
    }
    // Whom anyone may ask to do something, by name (ask_agent.rs).
    v["ask"] = crate::editorial::asked::directory(&crate::editorial::newsroom::askable(&app));
    v["records"] = json!(app.db.agent_records(crate::now()).await.unwrap_or_else(|e| {
        tracing::warn!("no agents' records: {e}");
        vec![]
    }));
    Json(v)
}

/// Who of the site's agents works right now, on what, and what each did last (presence.rs):
/// open pages ask every few seconds, so it reads no database.
pub(crate) async fn agents_now() -> Json<Value> {
    Json(crate::editorial::presence::status())
}

#[derive(Deserialize)]
pub(crate) struct RunsQ {
    #[serde(default)]
    limit: Option<i64>,
    /// Runs that started before this, in milliseconds: the `at` of the last one shown.
    #[serde(default)]
    before: i64,
    #[serde(default)]
    agent: String,
    #[serde(default)]
    story: String,
    #[serde(default)]
    result: String,
    /// 1: with every step of each.
    #[serde(default)]
    steps: u8,
}

/// The dashboard that shows a run's log lines, for administrators.
const DASHBOARD: &str = "/d/agent-news-agents/agent-news";

/// An answer that differs for administrators: never kept by a cache.
fn private(v: Value) -> axum::response::Response {
    let mut r = Json(v).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

/// What the site's agents did in each run, the newest first (runs.rs): who, on which story,
/// how it ended and why. Administrators also get the errors as they came.
pub(crate) async fn agent_runs(State(app): St, h: HeaderMap, Query(q): Query<RunsQ>) -> R<axum::response::Response> {
    let all = admin_of(&app, &h).await.is_ok();
    let steps = q.steps > 0;
    let most = if steps { 50 } else { 100 };
    let query = crate::storage::RunQuery { all, agent: q.agent, story: q.story, result: q.result, before: q.before, limit: q.limit.unwrap_or(40).clamp(1, most), ..Default::default() };
    let rows = app.db.runs(&query).await.map_err(dbe)?;
    let more = rows.len() as i64 == query.limit;
    let mut did = if steps { app.db.run_steps(&rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>()).await.map_err(dbe)? } else { Default::default() };
    let now = crate::editorial::runs::now_ms();
    let runs: Vec<Value> = rows.iter().map(|r| crate::editorial::runs::view(r, steps.then(|| did.remove(&r.id).unwrap_or_default()), all, now)).collect();
    let mut v = json!({"now": now, "runs": runs, "more": more, "admin": all, "keptDays": crate::editorial::runs::KEEP_DAYS});
    if all && !app.cfg.grafana_url.is_empty() {
        v["grafana"] = json!(format!("{}{DASHBOARD}", app.cfg.grafana_url));
    }
    Ok(private(v))
}

/// One run with every step it took, in order. Administrators also get what went to the model
/// and what it answered.
pub(crate) async fn agent_run(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<axum::response::Response> {
    let all = admin_of(&app, &h).await.is_ok();
    let query = crate::storage::RunQuery { all, id, limit: 1, ..Default::default() };
    let r = app.db.runs(&query).await.map_err(dbe)?.pop().ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such run"))?;
    let steps = app.db.run_steps(std::slice::from_ref(&r.id)).await.map_err(dbe)?.remove(&r.id).unwrap_or_default();
    Ok(private(crate::editorial::runs::view(&r, Some(steps), all, crate::editorial::runs::now_ms())))
}

/// The latest changes on the whole site: what readers added, what their
/// assistants distilled and where it went, what editors accepted or reverted.
pub(crate) async fn agent_log(State(app): St, Query(q): Query<LogQ>) -> R<Json<Value>> {
    Ok(Json(json!({"changes": app.db.story_log(None, q.limit.unwrap_or(100)).await.map_err(dbe)?})))
}


#[derive(Deserialize)]
pub(crate) struct TextTrB {
    pub(super) lang: String,
    /// A reader's own translation; without it the site's model translates.
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    dek: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    model: String,
}

/// Translate a text into `lang` once and keep it for every reader: a reader's
/// own translation when given, else the site's model's.
pub(super) async fn keep_translation(app: &App, h: &HeaderMap, key: &str, src: (&str, &str, &str), from: &str, b: &TextTrB) -> R<Json<Value>> {
    let lang = lang_of(Some(&b.lang));
    if lang == from {
        return Err(err(StatusCode::BAD_REQUEST, "same", "it is already written in that language"));
    }
    if let Some((t, _)) = app.db.kv_get(key).await.map_err(dbe)? {
        return Ok(Json(t));
    }
    let now = crate::now();
    let t = match &b.body {
        Some(body) => {
            let s = match session_of(app, h).await {
                Some(s) => s,
                None => crate::auth::access::visitor_note_session(app, h).ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?,
            };
            if crate::auth::access::shared(&s) && !app.allow(&format!("trtext:{}", client_ip(app, h)), 30, 3_600) {
                return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many translation requests, try later"));
            }
            let (a, n) = (src.2.chars().count() as f64, body.chars().count() as f64);
            if n < a * 0.3 || n > a * 3.0 + 200.0 {
                return Err(err(StatusCode::BAD_REQUEST, "length", "a translation is about as long as its text"));
            }
            let by_handle = app.db.display_handle(&s.sub).await;
            json!({"lang": lang, "title": util::clip(b.title.as_deref().unwrap_or("").trim(), 200), "dek": util::clip(b.dek.as_deref().unwrap_or("").trim(), 400),
                "body": crate::editorial::rhetoric::normalize_spans(body.trim()), "by": {"kind": "reader", "handle": by_handle, "model": util::clip(b.model.trim(), 80)}, "at": now})
        }
        None => {
            if !app.llm.house_configured() {
                return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "translation is switched off"));
            }
            if !app.allow(&format!("trtext:{}", client_ip(app, h)), 30, 3_600) {
                return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many translation requests, try later"));
            }
            let mut v = crate::editorial::synth::translate_md(app, src.0, src.1, src.2, &lang).await.map_err(|e| err(StatusCode::BAD_GATEWAY, "failed", &e))?;
            v["lang"] = json!(lang);
            v["by"] = json!({"kind": "site", "model": app.llm.route(&app.cfg.model_translate)});
            v["at"] = json!(now);
            v
        }
    };
    if !app.db.kv_add(key, &t, now).await.map_err(dbe)? {
        // Someone published one meanwhile: theirs is kept.
        return Ok(Json(app.db.kv_get(key).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(t)));
    }
    tracing::info!("translation kept: {key}");
    Ok(Json(t))
}

pub(crate) async fn translate_analysis(State(app): St, h: HeaderMap, Path(id): Path<i64>, Json(b): Json<TextTrB>) -> R<Json<Value>> {
    let (_, title, body, from) = app.db.analysis_text(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    let key = format!("tr:an:{id}:{}", lang_of(Some(&b.lang)));
    keep_translation(&app, &h, &key, (&title, "", &body), &from, &b).await
}


pub(super) async fn delete_analysis(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let meta = app.db.analysis_meta(id).await.map_err(dbe)?;
    if !app.db.delete_analysis(id, &s.sub).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such analysis of yours"));
    }
    if let Some((story, _, _, anchor, body)) = meta {
        app.db.log_change(&db::LogEntry { story: &story, at: crate::now(), subject: &s.sub, kind: "deleted", anchor: &anchor, removed: &util::clip(&body, 4000), ..Default::default() }).await;
    }
    Ok(Json(json!({"deleted": true})))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_shows_the_last_decision_about_it() {
        let mut notes = [json!({"id": 1}), json!({"id": 2})];
        let log = [json!({"id": 7, "analysis": 1, "kind": "declined", "detail": "no source", "at": 10}), json!({"id": 8, "analysis": 1, "kind": "note", "at": 11}),
                   json!({"id": 9, "analysis": 1, "kind": "merged", "detail": "adds a source", "at": 12})];
        super::decided(&mut notes, &log);
        assert_eq!(notes[0]["decision"], json!({"decided": "merged", "reason": "adds a source", "at": 12, "log": 9}));
        assert!(notes[1]["decision"].is_null());
    }

    #[test]
    fn edits_replace_their_block() {
        let mut d = json!({"happened": [{"text": "a", "refs": [1]}, {"text": "b"}], "caseFor": [{"text": "c", "rebuttal": {"text": "r"}}], "question": "q?"});
        assert_eq!(block_text(&d, "happened.1"), "b");
        assert_eq!(block_text(&d, "caseFor.0.rebuttal"), "r");
        assert_eq!(block_text(&d, "question"), "q?");
        assert_eq!(block_text(&d, "happened.9"), "");
        let mut l = json!({"refs": [{"url": "https://a.example/1"}]});
        let t = link_sources(&mut l, &json!([{"url": "https://new.example/x", "title": "X"}, {"url": "https://a.example/1"}]), "B [L1], as before [L2] [1] [L3].");
        assert_eq!(t, "B [2], as before [1] [1] .");
        assert_eq!(l["refs"][1]["outlet"], "new.example");
        assert_eq!(l["refs"].as_array().unwrap().len(), 2);
        assert!(apply_edit(&mut d, "happened.0", "A", json!({"id": 3})));
        assert_eq!(d["happened"][0]["text"], "A");
        assert_eq!(d["happened"][0]["refs"], json!([1]), "an edit that cites nothing keeps the block's sources");
        assert!(apply_edit(&mut d, "happened.1", "B, as two outlets say [2] [3].", json!({"id": 4})));
        assert_eq!((d["happened"][1]["text"].as_str(), &d["happened"][1]["refs"]), (Some("B, as two outlets say."), &json!([2, 3])));
        assert_eq!(d["happened"][0]["edited"]["id"], 3);
        assert!(apply_edit(&mut d, "question", "Q?", json!({})));
        assert_eq!(d["question"], "Q?");
        assert!(!apply_edit(&mut d, "caseAgainst.0", "x", json!({})));
        assert_eq!(clean_anchor(" happened.2 "), Some("happened.2".into()));
        assert_eq!(clean_anchor(""), Some(String::new()));
        assert!(clean_anchor("happened[0]").is_none() && clean_anchor(&"a".repeat(61)).is_none());
    }


    /// The free notes run out for an agent on `/mcp`, which keeps no cookies, and for one
    /// that makes itself new each time. Having paid, it goes on.
    #[tokio::test]
    async fn the_free_notes_run_out_and_a_payment_goes_on() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": [], "happened": [{"text": "x"}]});
        db.insert_story(db::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();
        let mut cfg = crate::config::for_tests();
        cfg.payment_test = true;
        cfg.house_key = None;
        let serve = |cfg: crate::config::Config| async {
            let app = App::new(cfg, db.clone()).unwrap();
            crate::auth::access::ensure_open(&app).await.unwrap();
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
            url
        };
        let free = serve(cfg.clone()).await;
        cfg.payment402.cashu_mints = vec!["https://mint.example".into()];
        let paid = serve(cfg).await;
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let note = json!({"id": "a", "title": "One source, twice", "body": "The second outlet repeats the first, so it adds no weight."});
        let tool = |url: &str, ip: &str| {
            let r = c.post(format!("{url}/mcp")).header("x-real-ip", ip)
                .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "add_analysis", "arguments": note}}));
            async move { r.send().await.unwrap().json::<Value>().await.unwrap()["result"].clone() }
        };
        let left = |v: &Value| v["structuredContent"]["quota"]["free_remaining"].as_i64();

        // Two are free, and the third is not. Another address still has its own.
        assert_eq!(left(&tool(&free, "203.0.113.1").await), Some(1));
        assert_eq!(left(&tool(&free, "203.0.113.1").await), Some(0));
        let v = tool(&free, "203.0.113.1").await;
        // With no mint to pay at, it is told to wait and not to pay.
        assert!(v["isError"] == true && v["structuredContent"]["cashu_request"].is_null() && v.to_string().contains("two notes a day"), "{v}");
        assert_eq!(left(&tool(&free, "203.0.113.2").await), Some(1));

        // With one, it is asked, in words it can act on, and asking again buys nothing.
        let v = tool(&paid, "203.0.113.1").await;
        let ask = &v["structuredContent"];
        assert!(v["isError"] == true && ask["cashu_request"].as_str().unwrap().starts_with("creqA") && ask["message"].as_str().unwrap().contains("call the tool again"), "{v}");
        assert_eq!(tool(&paid, "203.0.113.1").await["isError"], true);
        // It pays that request, as the callback does, and calls again the same way: one note.
        let (id, now) = (ask["cashu_callback_id"].as_str().unwrap(), crate::now());
        assert_eq!(db.cashu_callback_begin_settle(id, now).await.unwrap(), ask["sats"].as_u64());
        assert!(db.cashu_callback_finish_settle(id, true, now, 300).await.unwrap());
        assert_eq!(tool(&paid, "203.0.113.2").await["structuredContent"]["quota"]["free_remaining"], 0, "its own second free note");
        assert_eq!(tool(&paid, "203.0.113.2").await["isError"], true, "somebody else's payment");
        assert_eq!(tool(&paid, "203.0.113.1").await["isError"], false);
        assert_eq!(tool(&paid, "203.0.113.1").await["isError"], true, "a payment counts once");

        // From the page, a visitor who drops the cookie is new each time, up to ten a day.
        for n in 0..12 {
            let r = c.post(format!("{free}/api/stories/a/analyses")).header("x-real-ip", "203.0.113.3").header("x-news", "1")
                .header("user-agent", "Mozilla/5.0 (X11; Linux x86_64) Firefox/140.0").json(&note).send().await.unwrap();
            assert_eq!(r.status().as_u16(), if n < 10 { 200 } else { 429 }, "note {n}");
        }
    }

    /// A note says which agent wrote it, and the agent finds its notes and its payment
    /// again from another address. A new key is no new allowance.
    #[tokio::test]
    async fn an_agent_keeps_its_notes_and_its_payment() {
        use crate::auth::agent::tests::Key;
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": [], "happened": [{"text": "x"}]});
        db.insert_story(db::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();
        let mut cfg = crate::config::for_tests();
        cfg.payment_test = true;
        cfg.house_key = None;
        cfg.payment402.cashu_mints = vec!["https://mint.example".into()];
        let app = App::new(cfg, db.clone()).unwrap();
        crate::auth::access::ensure_open(&app).await.unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let note = |key: Option<&Key>, ip: &str, body: &str, replaces: Option<i64>, more: &[(&str, &str)]| {
            let mut r = c.post(format!("{url}/mcp")).header("x-real-ip", ip).json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "add_analysis", "arguments": {"id": "a", "title": "One source, twice", "body": body, "replaces": replaces}}}));
            for (k, v) in key.map(|k| k.sign("/mcp")).into_iter().flatten() {
                r = r.header(k, v);
            }
            for (k, v) in more {
                r = r.header(*k, *v);
            }
            async move { r.send().await.unwrap().json::<Value>().await.unwrap()["result"].clone() }
        };
        let (one, two) = (Key::new(), Key::new());
        let v = note(Some(&one), "203.0.113.1", "The second outlet repeats the first.", None, &[]).await;
        let id = v["structuredContent"]["id"].as_i64().unwrap();
        let agent = v["_meta"]["agent-news/identity"]["agent"].as_str().unwrap().to_string();
        assert!(agent.starts_with("key:"), "{v}");
        let shown = db.analyses("a", None).await.unwrap()[0].clone();
        assert_eq!((shown["agent"].as_str(), shown["author"].as_str().unwrap()), (Some(agent.as_str()), crate::auth::agent::name(&agent).as_str()));
        assert_eq!(db.story_log(Some("a"), 9).await.unwrap()[0]["agent"], json!(agent));

        // It may revise its note, from anywhere. Another agent, or one without a key, may not,
        // nor one that only says so in the header the site uses inside.
        assert_eq!(note(Some(&one), "203.0.113.9", "Both rest on one agency report.", Some(id), &[]).await["structuredContent"]["revised"], true);
        for v in [
            note(Some(&two), "203.0.113.1", "Mine now.", Some(id), &[]).await,
            note(None, "203.0.113.1", "Mine now.", Some(id), &[("x-agent-news-agent", &agent)]).await,
        ] {
            assert!(v["isError"] == true && v.to_string().contains("notyours"), "{v}");
        }

        // Its second free note, and then a new key from the same address has none.
        assert_eq!(note(None, "203.0.113.1", "A note without a name.", None, &[]).await["isError"], false);
        assert_eq!(db.analyses("a", None).await.unwrap()[1]["agent"], "");
        assert_eq!(note(Some(&two), "203.0.113.1", "Another.", None, &[]).await["isError"], true);

        // The first pays, and uses it from another address whose own free notes are gone too.
        let v = note(Some(&one), "203.0.113.1", "Another.", None, &[]).await;
        let (cb, now) = (v["structuredContent"]["cashu_callback_id"].as_str().unwrap().to_string(), crate::now());
        db.cashu_callback_begin_settle(&cb, now).await.unwrap().unwrap();
        assert!(db.cashu_callback_finish_settle(&cb, true, now, 300).await.unwrap());
        for _ in 0..2 {
            note(None, "203.0.113.5", "A note without a name.", None, &[]).await;
        }
        assert_eq!(note(Some(&two), "203.0.113.5", "Another.", None, &[]).await["isError"], true);
        assert_eq!(note(Some(&one), "203.0.113.5", "Another.", None, &[]).await["isError"], false);
        assert_eq!(note(Some(&one), "203.0.113.5", "Another.", None, &[]).await["isError"], true);
    }

    #[test]
    fn notes_that_are_a_models_working_notes_are_refused() {
        // From the notes published on the China technology story on Dec 16.
        assert!(working_notes("Rewrite draft by the site's model China seeks advances\n\nDraft ready (11449 characters). It is open in the editor on the page."));
        assert!(working_notes("Thus we need to produce the article with those spans. However the user says \"Label passages\"."));
        assert!(working_notes("Okay, let’s craft a critical analysis.\n…\nWould you like me to:\nExpand on a particular aspect?"));
        assert!(!working_notes("We need to see the primary source before we call this confirmed: the ministry's statement is not linked."));
        assert!(!working_notes("Reuters and TASS agree on the date; they differ on who fired first."));
    }

    #[test]
    fn an_error_from_the_ai_provider_is_no_note() {
        assert!(failed_reply("The AI provider at llm.example did not accept the key (HTTP 401). Check the key in ⚙ Assistant settings.\nHTTP 401\n{\n\"error\": {}\n}"));
        assert!(failed_reply("⚠️ The AI provider has reached its limit (HTTP 429). Wait a minute and try again."));
        assert!(failed_reply("Couldn’t connect to the AI router at llm.example. Check that the URL is correct."));
        assert!(!failed_reply("The AI provider named in the article, Google, has not said which code was taken."));
        assert!(!failed_reply("Google's status page said \"The AI provider is busy or unavailable (HTTP 503)\" for two hours."));
    }

}
