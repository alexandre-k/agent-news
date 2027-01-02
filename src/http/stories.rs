//! Public reads, story views, editions, translations, feeds, trends, archive, and claim check.

use super::admin::models_shown;
use super::editorial::likely_in;
use super::notes::apply_accepted;
use super::static_files::BUILD;
use super::{App, ApiError, R, St, busy_wait, client_ip, dbe, err, lang_of, member, session_of};
use crate::editorial::{pipeline::TOPICS, translate::{self, LANGS}};
use crate::util;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn summary(r: &crate::storage::StoryRow, tr: Option<&(String, String)>) -> Value {
    let d = &r.data;
    let refs = d["refs"].as_array().map(|a| a.len()).unwrap_or(0);
    let rivals = d["refs"].as_array().into_iter().flatten().filter(|x| x["rival"] == true).count();
    let (title, dek) = match tr {
        Some((t, k)) if !t.is_empty() => (json!(t), json!(k)),
        _ => (d["title"].clone(), d["dek"].clone()),
    };
    json!({
        "id": r.id, "kind": r.kind, "title": title, "dek": dek, "topic": r.topic, "trend": r.trend,
        "minutes": minutes(d),
        "origin": d["origin"], "refs": refs, "rivalRefs": rivals,
        // The debate's question only when there is a case against to weigh, and not
        // the stock one that only repeats the headline.
        "question": if d["caseAgainst"].as_array().is_some_and(|a| !a.is_empty()) && !stock_question(d) { d["question"].clone() } else { Value::Null },
        "built": d["built"], "created": r.created, "keptUntil": r.kept_until, "archived": r.archived,
        "translated": tr.is_some(),
        "post": rests_on_post(d),
        "status": story_status(d),
        "tone": d["signals"]["sentiment"]["overall"],
    })
}

/// Minutes to read the story's text; null when it has none (an older story).
fn minutes(d: &Value) -> Value {
    let text: Vec<&str> = d["narrative"].as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).filter(|t| !t.is_empty()).collect();
    if text.is_empty() { Value::Null } else { json!(crate::editorial::synth::read_minutes(&text.join(" "))) }
}

/// What the evidence comes to, for a story's badge: "disputed" (sides contradict
/// each other), "verified" (a point with high-likelihood evidence, shown as strong
/// evidence: how far it should move a reader, not a verdict), "prior" (it rests on
/// what one side reports), or "open".
fn story_status(d: &Value) -> &'static str {
    let any = |k: &str| d[k].as_array().is_some_and(|a| !a.is_empty());
    let weighs = |k: &str, w: &str| d[k].as_array().into_iter().flatten().any(|x| x["weight"] == w);
    if any("disputed") {
        "disputed"
    } else if weighs("confirmed", "high") || weighs("happened", "high") {
        "verified"
    } else if weighs("happened", "prior") || weighs("confirmed", "prior") {
        "prior"
    } else {
        "open"
    }
}

/// A story that starts from one social post and has nothing confirmed: the front
/// page doesn't lead with it while it has a reported story to lead with.
fn rests_on_post(d: &Value) -> bool {
    if d["confirmed"].as_array().is_some_and(|a| !a.is_empty()) {
        return false;
    }
    let Some(url) = d["seed"]["url"].as_str().filter(|u| !u.is_empty()) else { return false };
    let typed = d["refs"].as_array().into_iter().flatten().find(|r| r["url"].as_str() == Some(url)).map(|r| r["type"].as_str().unwrap_or(""));
    if matches!(typed, Some("social" | "forum")) {
        return true;
    }
    social_url(url)
}

/// A post on a social network or forum, by its address.
pub(crate) fn social_url(url: &str) -> bool {
    const SITES: &[&str] = &[
        "bsky.app", "x.com", "twitter.com", "threads.net", "threads.com", "reddit.com", "facebook.com",
        "instagram.com", "tiktok.com", "t.me", "news.ycombinator.com", "truthsocial.com", "vk.com", "weibo.com",
    ];
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    SITES.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
        // Mastodon and other fediverse servers: https://server/@name/123
        || path.starts_with('@')
}

/// The question the pipeline falls back on when the model gives none.
fn stock_question(d: &Value) -> bool {
    let q = d["question"].as_str().unwrap_or("");
    q.starts_with("Is the main account of \"") && q.ends_with("\" right?")
}

pub(super) async fn summaries(app: &App, rows: &[crate::storage::StoryRow], lang: &str) -> R<Vec<Value>> {
    let tr = if lang == "en" {
        HashMap::new()
    } else {
        let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        app.db.translated_heads(&ids, lang).await.map_err(dbe)?
    };
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let notes = app.db.note_counts(&ids).await.map_err(dbe)?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut v = summary(r, tr.get(&r.id));
            let (n, distilled, challenges) = notes.get(&r.id).copied().unwrap_or((0, 0, 0));
            v["notes"] = json!({"count": n, "distilled": distilled, "challenges": challenges});
            v
        })
        .collect())
}


pub(super) async fn readyz(State(app): St) -> StatusCode {
    match app.db.ping().await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) async fn config(State(app): St) -> Json<Value> {
    let c = &app.cfg;
    let edition = app.db.kv_get("edition_status").await.ok().flatten().map(|(v, _)| v);
    Json(json!({
        "version": util::VERSION,
        "commit": util::COMMIT,
        "build": BUILD.as_str(),
        "languages": LANGS.iter().map(|(c, n)| json!({"code": c, "name": n})).collect::<Vec<_>>(),
        "topics": TOPICS,
        "plans": {
            "month": {"micros": c.price_month_micros},
            "year": {"micros": c.price_year_micros},
        },
        "allowance": {"discuss": c.allowance_discuss, "ask": c.allowance_ask},
        "models": models_shown(&app),
        "search": app.search.configured(),
        "searchMode": app.search.settings().mode,
        "searchLanguages": app.search.langs(),
        "searchStats": app.search.stats(),
        "index": app.db.index_stats(crate::now()).await.ok(),
        "relations": crate::crawl::rivals::summary(),
        "trendSources": ["Google Trends", "Hacker News", "Reddit", "Wikipedia", "Mastodon", "Bluesky"],
        "billing": {
            "enabled": app.billing.is_some(),
            "topup": c.billing_public_url,
            "connect": format!("{}/?connect=news&origin={}&services=news,llm", c.billing_public_url, c.public_url),
            "origin": c.billing_public_url,
        },
        // Whether anyone may be asked to pay (PAYMENT_TEST).
        "paymentTest": c.payment_test,
        "house": app.llm.house_configured(),
        // Sign-in works without billing when the owner key is set or a guest pass is live.
        "signIn": app.billing.is_some()
            || c.owner_key.is_some()
            || app.db.active_passes(crate::now()).await.unwrap_or(0) > 0,
        "freeAssistant": c.agent_free_calls > 0 && app.llm.house_configured(),
        // Visitors may add a story with their own assistant connected, without a sign-in.
        "visitorDiscuss": c.visitor_agents && app.llm.house_configured(),
        // Visitors may send a review note from the page without a sign-in.
        "visitorNotes": c.visitor_agents,
        "feeds": {"default": c.feeds, "mode": c.feed_mode},
        "mcp": format!("{}/mcp", c.public_url.trim_end_matches('/')),
        "edition": {"enabled": c.edition_enabled, "everyMinutes": c.edition_interval_min, "status": edition},
        "retention": {"days": c.retention_days, "graceDays": c.archive_grace_days},
        "stats": app.db.counts().await.ok(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct LangQ {
    pub(crate) lang: Option<String>,
    /// "1": apply a ready translation into `lang`. Without it a story comes as
    /// written, with what translations exist; readers ask for one.
    #[serde(default)]
    pub(crate) tr: Option<String>,
}

pub(crate) async fn edition(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let Some((created, label, ids)) = app.db.latest_edition().await.map_err(dbe)? else {
        return Ok(Json(json!({"label": null, "stories": []})));
    };
    let mut rows = app.db.stories_by_ids(&ids).await.map_err(dbe)?;
    rows.retain(readable);
    drop_repeats(&mut rows);
    Ok(Json(json!({"label": label, "created": created, "stories": summaries(&app, &rows, &lang).await?})))
}

/// Two stories of one edition are the same event when they share at least this many
/// source addresses.
const SAME_EVENT_SOURCES: usize = 3;

/// Leave out of the front page a story about the same event as one above it (two
/// picks of one story, built from different headlines): it shares
/// SAME_EVENT_SOURCES or more sources with it. The story stays readable at its own
/// address.
pub(crate) fn drop_repeats(rows: &mut Vec<crate::storage::StoryRow>) {
    let urls = |r: &crate::storage::StoryRow| -> std::collections::HashSet<String> {
        let mut u: std::collections::HashSet<String> = r.data["refs"].as_array().into_iter().flatten().filter_map(|x| x["url"].as_str()).map(str::to_string).collect();
        if let Some(seed) = r.data["seed"]["url"].as_str() {
            u.insert(seed.to_string());
        }
        u
    };
    let mut kept: Vec<std::collections::HashSet<String>> = vec![];
    rows.retain(|r| {
        let mine = urls(r);
        if kept.iter().any(|k| k.intersection(&mine).count() >= SAME_EVENT_SOURCES) {
            return false;
        }
        kept.push(mine);
        true
    });
}

/// How the front page's build is going, for the site to show while it runs.
/// Admins also see which sources failed and which stories couldn't be built.
pub(super) async fn edition_status(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let now = crate::now();
    let v = app.db.kv_get("edition_status").await.map_err(dbe)?.map(|(v, _)| v).unwrap_or(json!({}));
    let step = v["step"].as_str().unwrap_or("");
    let at = v["at"].as_i64().unwrap_or(0);
    // A build updates its status at least every few minutes; one that stopped
    // without saying so (the pod restarted) reads as stopped.
    let running = !step.is_empty() && step != "done" && step != "failed";
    let stopped = crate::editorial::switch::stopped(&app.db).await.map_err(dbe)?.is_some();
    let stalled = running && !stopped && now - at > 20 * 60;
    let last = app.db.latest_edition().await.map_err(dbe)?.map(|(t, _, _)| t);
    let every = app.cfg.edition_interval_min.max(30) as i64 * 60;
    let next = if !app.cfg.edition_enabled || stopped || (running && !stalled) {
        None
    } else if step == "failed" {
        v["retry"].as_i64().or(Some(at + 1_800))
    } else {
        Some(last.map(|t| t + every).unwrap_or(now).max(now))
    };
    let admin = match session_of(&app, &h).await {
        Some(s) => app.db.is_admin(&s.sub).await.unwrap_or(false),
        None => false,
    };
    let mut out = json!({
        "step": step, "phase": v["phase"], "detail": v["detail"], "started": v["started"], "at": at,
        "running": running && !stalled && !stopped, "stalled": stalled, "stopped": stopped,
        "built": v["built"], "reused": v["reused"], "failedCount": v["failed"].as_array().map(Vec::len).unwrap_or(0),
        "last": last, "next": next, "enabled": app.cfg.edition_enabled,
    });
    // Visitors aren't told about a failed build: the edition's date already says
    // how old it is, and only an admin can do anything about it.
    if !admin && step == "failed" {
        out["detail"] = json!({});
        out["step"] = json!("");
        out["next"] = Value::Null;
    }
    if admin {
        out["failed"] = v["failed"].clone();
        out["problems"] = v["problems"].clone();
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
pub(crate) struct ListQ {
    kind: Option<String>,
    topic: Option<String>,
    trend: Option<String>,
    before: Option<i64>,
    lang: Option<String>,
    /// words that must all appear in the headline or summary
    q: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct CheckQ {
    claim: Option<String>,
}

/// "Check this claim": how the stories Agent News has analysed treat a claim
/// (claims.rs). Public, for any site: it reads only what the story pages show.
pub(crate) async fn check_claim(State(app): St, Query(q): Query<CheckQ>) -> R<Json<Value>> {
    let claim = util::clip(q.claim.as_deref().unwrap_or("").trim(), 300);
    if claim.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "claim", "give the claim to check as ?claim=..."));
    }
    let words = crate::editorial::claims::search_words(&claim);
    let rows = app.db.mentioning(&words, 40).await.map_err(dbe)?;
    let stories: Vec<(String, String, Value)> =
        rows.into_iter().filter(readable).map(|r| (r.id.clone(), r.data["title"].as_str().unwrap_or("").to_string(), r.data)).collect();
    Ok(Json(crate::editorial::claims::check(&claim, &stories, &app.cfg.public_url)))
}

pub(crate) async fn stories(State(app): St, Query(q): Query<ListQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let kind = q.kind.unwrap_or_default();
    let kind = if kind == "edition" || kind == "discussed" { kind } else { String::new() };
    let topic = q.topic.unwrap_or_default();
    let words = q.q.as_deref().map(str::trim).unwrap_or("");
    let rows = if words.is_empty() {
        app.db.list(&kind, &topic, q.trend.as_deref().unwrap_or(""), 30, q.before.unwrap_or(i64::MAX)).await
    } else {
        app.db.search(&util::clip(words, 200), 30).await
    }
    .map_err(dbe)?;
    let mut rows = rows;
    rows.retain(readable);
    Ok(Json(json!({"stories": summaries(&app, &rows, &lang).await?})))
}

/// A story with something on it. Builds the model left empty (a "..." title and no
/// points) are kept in the database but left off the front page and the lists.
pub(crate) fn readable(r: &crate::storage::StoryRow) -> bool {
    use crate::editorial::pipeline::{real_text, says_something};
    let text = |k: &str| r.data[k].as_str().is_some_and(real_text);
    says_something(&r.data, &r.data) || (text("title") && text("dek"))
}


pub(crate) fn story_lang(data: &Value) -> String {
    data["lang"].as_str().filter(|l| translate::lang_name(l).is_some()).unwrap_or("en").to_string()
}

pub(crate) async fn story(State(app): St, Path(id): Path<String>, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let apply = matches!(q.tr.as_deref(), Some("1" | "true"));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let mut data = r.data.clone();
    let written = story_lang(&data);
    let mut tr_status = if lang == written { "none" } else { "missing" };
    let mut by = Value::Null;
    let mut part = Value::Null;
    let mut shown = written.clone();
    if lang != written
        && let Some((sig, status, tdata, _)) = app.db.translation(&id, &lang).await.map_err(dbe)?
        && sig == r.sig
    {
        tr_status = match status.as_str() {
            "done" => "done",
            "pending" => "pending",
            "partial" => "partial",
            _ => "failed",
        };
        if let Some(t) = tdata.filter(|_| status == "done" || status == "partial") {
            by = t["translatedBy"].clone();
            if status == "partial" {
                let of = translate::collect(&r.data, &lang).len();
                part = json!({"done": t["trDone"].as_array().map(Vec::len).unwrap_or(0), "of": of});
            }
            if apply {
                data = t;
                if let Some(o) = data.as_object_mut() {
                    o.remove("trDone");
                }
                shown = lang.clone();
            }
        }
    }
    data["id"] = json!(r.id);
    data["lang"] = json!(shown);
    // Readers' analyses made part of the story (by its author or an admin), as
    // written, in Markdown.
    let additions = app.db.story_additions(&id).await.map_err(dbe)?;
    // The admin's rewrite of the whole page, if there is one, with its kept
    // translation into the reader's language; additions it merged are marked.
    let mut rewrite = app.db.kv_get(&format!("rewrite:{id}")).await.map_err(dbe)?.map(|(v, _)| v);
    data["complexity"] = crate::editorial::synth::complexity(&r.data, &additions, rewrite.as_ref());
    if let Some(rw) = rewrite.as_mut() {
        let v = rw["v"].as_i64().unwrap_or(1);
        if lang != rw["lang"].as_str().unwrap_or("") {
            rw["translation"] = app.db.kv_get(&format!("tr:rw:{id}:{v}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
        }
    }
    let merged: Vec<i64> = rewrite.as_ref().map(|r| r["merged"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect()).unwrap_or_default();
    if let Some(rw) = rewrite {
        data["rewrite"] = rw;
    }
    if let Some(l) = likely_in(&app, &id, &lang).await? {
        data["likely"] = l;
    }
    if !additions.is_empty() {
        let mut out = vec![];
        for a in &additions {
            let mut a = a.clone();
            if let Some(o) = a.as_object_mut() { o.remove("yours"); }
            let aid = a["id"].as_i64().unwrap_or(0);
            a["merged"] = json!(merged.contains(&aid));
            if lang != a["lang"].as_str().unwrap_or("") {
                a["translation"] = app.db.kv_get(&format!("tr:an:{aid}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
            }
            out.push(a);
        }
        apply_accepted(&mut data, &out);
        data["additions"] = json!(out);
    }
    // After the accepted edits, which can change an argument and its sources.
    if let Some(scale) = crate::editorial::scale::of(&data) {
        data["scale"] = scale;
    }
    Ok(Json(json!({
        "story": data,
        "written": written,
        "shown": shown,
        "translation": tr_status,
        "translatedBy": by,
        "translationPart": part,
        "kind": r.kind,
        "created": r.created,
        "keptUntil": r.kept_until,
        "archived": r.archived,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LangB {
    lang: String,
}

pub(crate) async fn translate_story(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<LangB>) -> R<Json<Value>> {
    let lang = lang_of(Some(&b.lang));
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "translation is switched off"));
    }
    if !app.allow(&format!("tr:{}", client_ip(&app, &h)), 30, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many translation requests, try later"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if lang == story_lang(&r.data) {
        return Ok(Json(json!({"status": "none"})));
    }
    if app.db.claim_translation(&id, &lang, &r.sig, crate::now()).await.map_err(dbe)? {
        let a = app.clone();
        tokio::spawn(async move {
            let _p = a.translating.clone().acquire_owned().await;
            translate::story(a, r.id, lang, r.sig, r.data).await;
        });
        return Ok(Json(json!({"status": "pending"})));
    }
    let st = app.db.translation(&id, &lang).await.map_err(dbe)?.map(|t| t.1).unwrap_or_else(|| "pending".into());
    Ok(Json(json!({"status": st})))
}

// Translations by readers' own AI (MCP prompt `translate_story`): the texts to
// translate, then the translation, kept and credited to the reader and model.

#[derive(Deserialize)]
pub(crate) struct TrSourceQ {
    lang: String,
}

pub(crate) async fn translation_source(State(app): St, Path(id): Path<String>, Query(q): Query<TrSourceQ>) -> R<Json<Value>> {
    let lang = lang_of(Some(&q.lang));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let written = story_lang(&r.data);
    if lang == written {
        return Err(err(StatusCode::BAD_REQUEST, "samelang", "the story is already written in that language"));
    }
    let all = translate::collect(&r.data, &lang);
    let row = app.db.translation(&id, &lang).await.map_err(dbe)?.filter(|t| t.0 == r.sig);
    let state = row.as_ref().map(|t| t.1.clone());
    // A partial translation: only the texts still missing are listed.
    let done: HashSet<String> = row
        .as_ref()
        .filter(|t| t.1 == "partial")
        .and_then(|t| t.2.as_ref())
        .map(|d| d["trDone"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let items: Vec<Value> = all.iter().filter(|(p, _)| !done.contains(p)).map(|(p, t)| json!({"path": p, "text": t})).collect();
    Ok(Json(json!({
        "id": id, "from": written, "to": lang, "toName": translate::lang_name(&lang), "sig": r.sig,
        "existing": state, "count": items.len(), "of": all.len(), "translated": done.len(), "items": items,
        "rules": "Translate each text faithfully and neutrally into the target language; keep names recognisable, numbers unchanged, source numbers as they are. Return each path with its translated text. Only texts not translated yet are listed; you may send them in parts, each part is kept and merged.",
    })))
}

#[derive(Deserialize)]
pub(crate) struct TrItem {
    path: String,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct AddTrB {
    lang: String,
    sig: String,
    items: Vec<TrItem>,
    #[serde(default)]
    model: String,
}

/// A story's sources as they were read for its analysis, in their own language:
/// the numbered refs asked for (all, eight at a time, when none are), each with
/// the text the build kept, or read again (fetch cache first) when it kept none.
/// For a reader's own model, so it fetches only the sources it needs.
pub(crate) async fn story_sources(app: &App, id: &str, want: &[usize], from: usize, max_chars: usize) -> Result<Value, ApiError> {
    let r = app.db.story(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let refs: Vec<Value> = r.data["refs"].as_array().cloned().unwrap_or_default();
    let kept: Vec<Value> = app.db.story_build(id).await.map_err(dbe)?.and_then(|b| b.state["srcs"].as_array().cloned()).unwrap_or_default();
    let by_url: HashMap<&str, &Value> = kept.iter().filter_map(|s| Some((s["hit"]["url"].as_str()?, s))).collect();
    let ns: Vec<usize> = if want.is_empty() { (from.max(1)..=refs.len()).take(4).collect() } else { want.iter().copied().filter(|n| *n >= 1 && *n <= refs.len()).take(8).collect() };
    // One answer stays small enough for a small model's context: about 9,000
    // characters in all, shared among the sources asked for.
    let max_chars = max_chars.clamp(400, 8_000).min((9_000 / ns.len().max(1)).max(400));
    let mut out = vec![];
    let mut fetched = 0;
    for n in &ns {
        let rf = &refs[n - 1];
        let url = rf["url"].as_str().unwrap_or("");
        let mut text = by_url
            .get(url)
            .map(|s| {
                let full = s["page"]["full"].as_str().unwrap_or("");
                if full.chars().count() > s["excerpt"].as_str().unwrap_or("").chars().count() { full.to_string() } else { s["excerpt"].as_str().unwrap_or("").to_string() }
            })
            .unwrap_or_default();
        let mut how = if text.is_empty() { "none" } else { "kept" };
        // Read again only what was asked for by number, a few at a time.
        if text.is_empty() && !want.is_empty() && fetched < 4 && !url.is_empty() {
            fetched += 1;
            if let Ok(p) = crate::crawl::polite::why(format!("sources of {id}"), app.search.page(url, max_chars)).await {
                text = p.text;
                how = "read";
            }
            // Outlets that turn the site's reader away (paywalls, bot walls) often still
            // open through Jina Reader, the free reader the assistant has as read_page.
            if text.trim().is_empty()
                && let Ok(v) = crate::mcp::partners::read_page(app, url, max_chars).await
            {
                text = v["text"].as_str().unwrap_or("").to_string();
                if !text.is_empty() {
                    how = "reader";
                }
            }
        }
        out.push(json!({"n": n, "outlet": rf["outlet"], "site": rf["site"], "country": rf["country"], "rival": rf["rival"],
            "lang": rf["lang"], "title": rf["title"], "url": url, "text": util::clip(&text, max_chars), "chars": text.chars().count(), "from": how}));
    }
    let last = ns.last().copied().unwrap_or(0);
    Ok(json!({"id": id, "count": refs.len(), "sources": out,
        "next": if want.is_empty() && last < refs.len() { json!({"from": last + 1}) } else { Value::Null },
        "note": "Texts in their own language, as read for the analysis (from: kept), read again now (read), or read through Jina Reader when the outlet turned the site away (reader); none means no text could be read, so say so rather than guess. Ask only for the numbers you need (refs), a few at a time: one answer holds about 9,000 characters in all. A text that was cut can be asked for again alone, with a larger max_chars."}))
}

/// A JSON value read into a type, or its default.
fn from_json<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

pub(crate) async fn add_translation(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AddTrB>) -> R<Json<Value>> {
    let s = match session_of(&app, &h).await {
        Some(s) => s,
        None => crate::auth::access::visitor_note_session(&app, &h).ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?,
    };
    let rate_key = if crate::auth::access::shared(&s) {
        format!("addtr:{}", client_ip(&app, &h))
    } else {
        format!("addtr:{}", s.sub)
    };
    if !app.allow(&rate_key, 40, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "forty translation parts an hour at most"));
    }
    let lang = lang_of(Some(&b.lang));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if lang == story_lang(&r.data) {
        return Err(err(StatusCode::BAD_REQUEST, "samelang", "the story is already written in that language"));
    }
    if b.sig != r.sig {
        return Err(err(StatusCode::CONFLICT, "stale", "the story changed: get the texts again"));
    }
    let wanted: HashMap<String, String> = translate::collect(&r.data, &lang).into_iter().collect();
    let mut pairs = vec![];
    for it in b.items {
        let Some(orig) = wanted.get(&it.path) else { continue };
        let t = it.text.trim();
        // A translation is about as long as its text; anything far longer is not one.
        if t.is_empty() || t.chars().count() > orig.chars().count() * 4 + 200 {
            continue;
        }
        pairs.push((it.path, t.to_string()));
    }
    if wanted.is_empty() || pairs.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "partial", &format!("none of the {} texts came back translated", wanted.len())));
    }
    // A part is merged into the translation kept so far, if there is one.
    let existing = app.db.translation(&id, &lang).await.map_err(dbe)?.filter(|t| t.0 == r.sig);
    if existing.as_ref().is_some_and(|t| t.1 == "done") {
        return Err(err(StatusCode::CONFLICT, "exists", "a translation into that language is already there"));
    }
    let base = existing.as_ref().filter(|t| t.1 == "partial").and_then(|t| t.2.clone());
    let mut done: Vec<String> = base.as_ref().map(|d| from_json(&d["trDone"])).unwrap_or_default();
    for (p, _) in &pairs {
        if !done.contains(p) {
            done.push(p.clone());
        }
    }
    let mut v = translate::apply(base.as_ref().unwrap_or(&r.data), &pairs);
    v["lang"] = json!(lang);
    let by_handle = app.db.display_handle(&s.sub).await;
    v["translatedBy"] = json!({"kind": "reader", "handle": by_handle, "model": util::clip(b.model.trim(), 80)});
    let complete = wanted.keys().all(|p| done.contains(p));
    let status = if complete { "done" } else { "partial" };
    if complete {
        if let Some(o) = v.as_object_mut() {
            o.remove("trDone");
        }
    } else {
        v["trDone"] = json!(done);
    }
    if !app.db.put_translation(&id, &lang, &r.sig, &v, status, crate::now()).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "exists", "a translation into that language is already there"));
    }
    let missing = wanted.len() - wanted.keys().filter(|p| done.contains(*p)).count();
    tracing::info!(story = %id, lang = %lang, "translation of {id} into {lang}: {} texts added by {}, {missing} still missing", pairs.len(), by_handle);
    Ok(Json(json!({"id": id, "lang": lang, "texts": pairs.len(), "status": status, "missing": missing, "of": wanted.len(),
        "next": if complete { Value::Null } else { json!("call translation_source again: it lists only the texts still missing") },
        "link": format!("{}/story/{}", app.cfg.public_url, id)})))
}


/// The analysis method every analysis on the site follows, with the refinements
/// editors adopted: for readers' own models and tools.
pub(crate) async fn method(State(app): St) -> R<Json<Value>> {
    let refinements = app.db.method_refinements().await.map_err(dbe)?;
    Ok(Json(crate::editorial::rhetoric::method_json(&refinements)))
}


pub(super) async fn recover(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let _ = member(&app, &h).await?;
    let until = crate::now() + app.cfg.retention_days * 86_400;
    if !app.db.recover(&id, until).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such story (it may be deleted already)"));
    }
    Ok(Json(json!({"keptUntil": until})))
}

pub(crate) async fn feeds(State(app): St) -> R<Json<Value>> {
    let mut out = vec![];
    for f in app.cfg.feeds.iter().take(12) {
        match crate::crawl::feeds::fetch(&app, f).await {
            Ok(mut v) => {
                crate::crawl::feeds::mark(&app, &mut v).await;
                out.push(v);
            }
            Err(e) => out.push(json!({"url": f, "error": e})),
        }
    }
    Ok(Json(json!({"mode": app.cfg.feed_mode, "feeds": out})))
}

#[derive(Deserialize)]
pub(crate) struct FeedQ {
    url: String,
}

pub(crate) async fn feed(State(app): St, h: HeaderMap, Query(q): Query<FeedQ>) -> R<Json<Value>> {
    if crate::crawl::feeds::normalise(&q.url).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "feedurl", "give the address of a public RSS or Atom feed, or of a news site"));
    }
    let key = format!("feed:{}", client_ip(&app, &h));
    if !app.allow(&key, 60, 600) {
        return Err(busy_wait(app.wait_for(&key, 600), "too many feeds read, wait a few minutes"));
    }
    let mut v = crate::crawl::feeds::fetch(&app, &q.url)
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, "feed", &format!("could not read that feed: {e}")))?;
    crate::crawl::feeds::mark(&app, &mut v).await;
    Ok(Json(v))
}

pub(crate) async fn trends(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let Some((v, updated)) = app.db.kv_get("trends").await.map_err(dbe)? else {
        return Ok(Json(json!({"trends": [], "updated": null})));
    };
    let mut out = v.clone();
    out["updated"] = json!(updated);
    if lang != "en" && app.llm.house_configured() {
        let key = format!("trends:{lang}");
        let sig = util::sig(&v);
        match app.db.kv_get(&key).await.map_err(dbe)? {
            Some((t, _)) if t["sig"] == sig.as_str() && t["status"] == "done" => {
                out["trends"] = t["trends"].clone();
            }
            Some((t, at)) if t["sig"] == sig.as_str() && crate::now() - at < 900 => {}
            _ => {
                let _ = app.db.kv_set(&key, &json!({"sig": sig, "status": "pending"}), crate::now()).await;
                let a = app.clone();
                tokio::spawn(async move {
                    let Some(name) = translate::lang_name(&lang) else { return };
                    let list = v["trends"].as_array().cloned().unwrap_or_default();
                    let texts: Vec<String> = list
                        .iter()
                        .flat_map(|t| [t["name"].as_str().unwrap_or("").to_string(), t["summary"].as_str().unwrap_or(" ").to_string()])
                        .collect();
                    if let Ok(tr) = translate::strings(&a, &texts, name).await {
                        let trs: Vec<Value> = list
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                let mut t = t.clone();
                                t["name"] = json!(tr[2 * i]);
                                t["summary"] = json!(tr[2 * i + 1]);
                                t
                            })
                            .collect();
                        let _ = a.db.kv_set(&key, &json!({"sig": sig, "status": "done", "trends": trs}), crate::now()).await;
                    }
                });
            }
        }
    }
    Ok(Json(out))
}

pub(super) async fn archive(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let rows = app.db.archived(60).await.map_err(dbe)?;
    let lang = lang_of(q.lang.as_ref());
    let mut list = summaries(&app, &rows, &lang).await?;
    for (s, r) in list.iter_mut().zip(&rows) {
        s["deletesAt"] = json!(r.archived.unwrap_or(0) + app.cfg.archive_grace_days * 86_400);
    }
    Ok(Json(json!({"stories": list})))
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn story_status_follows_the_evidence() {
        assert_eq!(story_status(&json!({"disputed": [{"text": "x"}], "confirmed": [{"weight": "high"}]})), "disputed");
        assert_eq!(story_status(&json!({"confirmed": [{"weight": "high"}]})), "verified");
        assert_eq!(story_status(&json!({"happened": [{"weight": "prior"}]})), "prior");
        assert_eq!(story_status(&json!({})), "open");
        assert_eq!(minutes(&json!({"narrative": [{"text": "word ".repeat(500)}, {"text": "word ".repeat(300)}]})), json!(4));
        assert!(minutes(&json!({"happened": [{"text": "x"}]})).is_null());
    }


    #[test]
    fn a_front_page_shows_one_story_per_event() {
        let row = |id: &str, urls: &[&str]| crate::storage::StoryRow {
            id: id.into(),
            kind: "edition".into(),
            topic: String::new(),
            trend: String::new(),
            data: json!({"refs": urls.iter().map(|u| json!({"url": u})).collect::<Vec<_>>()}),
            sig: String::new(),
            created: 0,
            kept_until: 0,
            archived: None,
        };
        let mut rows = vec![
            row("cuba-a", &["https://a/1", "https://a/2", "https://a/3", "https://a/4"]),
            row("ukraine", &["https://a/1", "https://u/2", "https://u/3"]),
            row("cuba-b", &["https://a/2", "https://a/3", "https://a/4", "https://b/9"]),
        ];
        drop_repeats(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["cuba-a", "ukraine"], "one shared source is not the same event; three are");
    }


    #[test]
    fn lone_posts() {
        let bsky = "https://bsky.app/profile/a.bsky.social/post/3n56";
        let post = json!({"seed": {"url": bsky}, "confirmed": [], "refs": [{"url": bsky, "type": "social"}]});
        assert!(rests_on_post(&post));
        // Something confirmed, or a reported starting point: not a lone post.
        assert!(!rests_on_post(&json!({"seed": {"url": bsky}, "confirmed": [{"text": "x"}], "refs": []})));
        assert!(!rests_on_post(&json!({"seed": {"url": "https://www.bbc.co.uk/news/1"}, "confirmed": [], "refs": [{"url": "https://www.bbc.co.uk/news/1", "type": "news"}]})));
        assert!(!rests_on_post(&json!({"seed": {"url": null}, "confirmed": []})));
        // Known by its address when the source has no type.
        assert!(rests_on_post(&json!({"seed": {"url": "https://mastodon.social/@rtl/117823"}, "confirmed": []})));
        assert!(rests_on_post(&json!({"seed": {"url": "https://old.reddit.com/r/x/comments/1"}})));
        assert!(!rests_on_post(&json!({"seed": {"url": "https://example.com/xcom"}})));
    }

}
