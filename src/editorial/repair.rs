//! The repair desk: the agent that mends the site, with no person in the loop.
//!
//! Three repairs were an administrator's to start, and still can be: news for a section
//! with no story from the last day, a new search for a story that came out thin (few
//! sources, or none from rival countries), and one text for a page that readers' notes
//! made hard to follow. This agent looks for one of them, the three in turn, and does it.
//!
//! It costs the site's model, so it is held back: one repair an hour, REPAIRS_PER_DAY in
//! a day (UTC) on all servers together, none while a front page is being built or the
//! site's agents are stopped (switch.rs). A repair counts when it starts, so one that fails
//! or is cut off is not free. What it tried it leaves alone for a while (`tried`).
//!
//! What it does can be undone as an administrator's repair can, and is in the agent log.
//! Its state is in kv "repairs".

use crate::editorial::figures::{Printed, sentences};
use crate::editorial::pipeline::{Progress, TOPICS};
use crate::editorial::{builds, edition, rhetoric, runs, switch, synth};
use crate::http::App;
use crate::http::notes::strip_refs;
use crate::llm::Payer;
use crate::storage::{Db, LogEntry};
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

/// How it signs what it does.
pub const NAME: &str = "repair-desk";
const SUBJECT: &str = "agent:repair-desk";
const KEY: &str = "repairs";
const LOCK: i64 = 724_118_107;

const HOUR: i64 = 3_600;
const DAY: i64 = 24 * HOUR;
/// From one repair to the next, and how often it looks whether it may start one.
const EVERY: i64 = HOUR;
const LOOK: Duration = Duration::from_secs(10 * 60);

/// A thin story is searched again between these ages: coverage grows in the first hours,
/// and after two days a new story serves readers better.
const THIN_FROM: i64 = HOUR;
const THIN_TO: i64 = 2 * DAY;
/// Pages older than this are not rewritten.
const PAGE_TO: i64 = 7 * DAY;
/// A rewrite shorter than this lost most of a page that had grown complex.
const MIN_WORDS: f64 = 250.0;

/// The three repairs, in the order it takes turns.
const KINDS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
enum Work {
    /// A section with no story from the last day.
    Section(&'static str),
    /// A story with few sources, or none from rival countries.
    Story(String),
    /// A page that notes made complex.
    Page(String),
}

impl Work {
    fn key(&self) -> String {
        match self {
            Work::Section(t) => section_key(t),
            Work::Story(id) => story_key(id),
            Work::Page(id) => page_key(id),
        }
    }

    /// How long it is left alone once tried, whatever came of it.
    fn rest(&self) -> i64 {
        match self {
            Work::Section(_) => DAY,
            Work::Story(_) => 7 * DAY,
            Work::Page(_) => 3 * DAY,
        }
    }
}

fn section_key(topic: &str) -> String {
    format!("section:{topic}")
}
fn story_key(id: &str) -> String {
    format!("story:{id}")
}
fn page_key(id: &str) -> String {
    format!("page:{id}")
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// The day `used` is about.
    day: String,
    used: u32,
    /// The kind of repair whose turn is next.
    next: usize,
    running: bool,
    last_run: i64,
    /// When a repair last changed something, and on which story.
    last_ok: i64,
    last_story: String,
    /// Repairs that failed one after another.
    failures: u32,
    /// What was tried, and until when it is left alone.
    tried: BTreeMap<String, i64>,
}

impl State {
    async fn load(app: &App) -> Result<State, String> {
        Ok(app.db.kv_get(KEY).await?.and_then(|(v, _)| serde_json::from_value(v).ok()).unwrap_or_default())
    }

    async fn save(&self, app: &App) -> Result<(), String> {
        app.db.kv_set(KEY, &json!(self), crate::now()).await
    }

    fn used_today(&self, now: i64) -> u32 {
        if self.day == util::day(now) { self.used } else { 0 }
    }

    fn may_start(&self, per_day: u32, now: i64) -> bool {
        self.used_today(now) < per_day && now - self.last_run >= EVERY
    }

    fn rests(&self, key: &str, now: i64) -> bool {
        self.tried.get(key).is_some_and(|until| *until > now)
    }

    /// Count a repair before it starts.
    fn start(&mut self, kind: usize, work: &Work, now: i64) {
        self.used = self.used_today(now) + 1;
        self.day = util::day(now);
        self.next = (kind + 1) % KINDS;
        self.running = true;
        self.last_run = now;
        self.tried.retain(|_, until| *until > now);
        self.tried.insert(work.key(), now + work.rest());
    }

    fn end(&mut self, work: &Work, r: &Result<Option<String>, String>, now: i64) {
        self.running = false;
        match r {
            Ok(changed) => {
                self.failures = 0;
                if let Some(story) = changed {
                    self.last_ok = now;
                    self.last_story = story.clone();
                }
            }
            Err(why) => {
                self.failures += 1;
                // No model answered: that says nothing about this repair.
                if crate::llm::away(why) {
                    self.tried.insert(work.key(), now + 2 * HOUR);
                }
            }
        }
    }
}

/// The repair desk's card for GET /api/agents, or None when it is off.
pub async fn status(app: &App) -> Option<Value> {
    if app.cfg.repairs_per_day == 0 || !app.llm.house_configured() {
        return None;
    }
    let s = State::load(app).await.unwrap_or_default();
    let now = crate::now();
    let last = (!s.last_story.is_empty()).then(|| json!({"story": s.last_story, "at": s.last_ok, "link": format!("{}/story/{}", app.cfg.public_url, s.last_story)}));
    Some(json!({
        "name": NAME, "handle": NAME, "role": "repairs: fills empty sections, rebuilds thin stories, rewrites long pages",
        "model": app.cfg.model_analysis, "endpoint": "gateway", "everyMinutes": EVERY / 60, "enabled": true,
        // One cut off by a restart never said that it ended.
        "running": s.running && now - s.last_run < EVERY,
        "healthy": s.last_run > 0 && s.failures == 0, "failures": s.failures,
        "lastRun": s.last_run, "lastOk": s.last_ok, "nextRun": (s.last_run + EVERY).max(now), "lastNote": last,
        "repairs": {"today": s.used_today(now), "perDay": app.cfg.repairs_per_day},
    }))
}

/// Background loop: one repair at a time, on one server.
pub async fn run_loop(app: App) {
    let per_day = app.cfg.repairs_per_day;
    if per_day == 0 || !app.llm.house_configured() {
        return;
    }
    tracing::info!("{NAME}: at most one repair an hour and {per_day} a day");
    loop {
        tokio::time::sleep(LOOK).await;
        switch::wait(&app, NAME).await;
        let Ok(Some(lock)) = app.db.try_lock(LOCK).await else { continue };
        if let Err(e) = round(&app, per_day).await {
            tracing::error!("{NAME}: {e}");
        }
        Db::unlock(lock, LOCK).await;
    }
}

/// Find one thing to repair, if one may start now, and do it.
async fn round(app: &App, per_day: u32) -> Result<(), String> {
    let now = crate::now();
    let mut state = State::load(app).await?;
    if !state.may_start(per_day, now) || edition::building(app).await {
        return Ok(());
    }
    let mut found = None;
    for i in 0..KINDS {
        let kind = (state.next + i) % KINDS;
        let work = match kind {
            0 => empty_section(app, &state, now).await?,
            1 => thin_story(app, &state, now).await?,
            _ => complex_page(app, &state, now).await?,
        };
        if let Some(w) = work {
            found = Some((kind, w));
            break;
        }
    }
    let Some((kind, work)) = found else { return Ok(()) };
    state.start(kind, &work, now);
    state.save(app).await?;
    let what = work.key();
    let job = format!("j-{}", &util::hash(&format!("repair{what}{now}"))[..16]);
    app.db.job_start(&job, "repair", None, now).await?;
    tracing::info!("{NAME}: repairing {what} ({} of {per_day} today)", state.used);
    let r = crate::llm::with_agent("fixitus", execute(app, &work, &job)).await;
    match &r {
        Ok(Some(id)) => tracing::info!(story = %id, "{NAME}: {what} is repaired"),
        Ok(None) => tracing::info!("{NAME}: nothing better was found for {what}"),
        // job_end reported it.
        Err(_) => {}
    }
    state.end(&work, &r, crate::now());
    state.save(app).await
}

/// Start a targeted `fixitus` repair in the background (for admin / MCP calls).
/// Bypasses the hourly / daily cap and cooldowns, and returns the job id.
pub async fn start_manual(app: &App, kind: &str, target: &str, reasoning: Option<bool>) -> Result<String, String> {
    let target = target.trim();
    let work = match kind {
        "section" => {
            let topic = TOPICS.iter().copied().find(|t| t.eq_ignore_ascii_case(target)).ok_or_else(|| format!("unknown section: {target}"))?;
            Work::Section(topic)
        }
        "thin" => {
            if target.is_empty() {
                return Err("story id is required".into());
            }
            Work::Story(target.to_string())
        }
        "page" => {
            if target.is_empty() {
                return Err("story id is required".into());
            }
            Work::Page(target.to_string())
        }
        other => return Err(format!("unknown repair kind: {other} (expected thin, page or section)")),
    };
    let now = crate::now();
    let what = work.key();
    let job = format!("j-{}", &util::hash(&format!("repair-manual{what}{now}"))[..16]);
    app.db.job_start(&job, "repair", None, now).await?;
    let (app, jid) = (app.clone(), job.clone());
    let use_reasoning = reasoning.unwrap_or(true);
    tracing::info!("{NAME}: manual repair queued for {what} (job {jid}, reasoning={use_reasoning})");
    tokio::spawn(async move {
        let fut = execute(&app, &work, &jid);
        let res = crate::llm::with_agent("fixitus", async {
            if use_reasoning { fut.await } else { crate::llm::with_reasoning(false, fut).await }
        })
        .await;
        match res {
            Ok(Some(id)) => tracing::info!(story = %id, "{NAME}: manual repair of {what} done (job {jid})"),
            Ok(None) => tracing::info!("{NAME}: manual repair found nothing better for {what} (job {jid})"),
            Err(e) => tracing::warn!("{NAME}: manual repair of {what} failed (job {jid}): {e}"),
        }
    });
    Ok(job)
}

/// Execute one repair work item with job tracking, presence and agent run scope.
async fn execute(app: &App, work: &Work, job: &str) -> Result<Option<String>, String> {
    let what = work.key();
    let (db, jid) = (app.db.clone(), job.to_string());
    let step = move |s: &str| {
        let (db, j, s) = (db.clone(), jid.clone(), s.to_string());
        tokio::spawn(async move {
            let _ = db.job_step(&j, &s, crate::now()).await;
        });
    };
    // Readers see it at work from here (GET /api/agents/now).
    let story = match work {
        Work::Section(_) => "",
        Work::Story(id) | Work::Page(id) => id.as_str(),
    };
    let title = app.db.story(story).await.ok().flatten().map(|r| r.data["title"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    let agent = format!("newsroom:{NAME}");
    let r = runs::scope(app, &agent, async {
        let mut working = crate::editorial::presence::begin(&agent, story, &title);
        runs::open();
        runs::step("repair", true, json!({"what": what}));
        let r = crate::crawl::polite::why(format!("{NAME}: {what}"), repair(app, work, job, &step)).await;
        match &r {
            Ok(Some(id)) => working.publishes(id),
            Ok(None) => {
                working.result = "nothing";
                runs::because("same", "");
            }
            Err(_) => {}
        }
        r
    })
    .await;
    let ended = match &r {
        Ok(Some(id)) => app.db.job_end(job, Some(id), None, crate::now()).await,
        Ok(None) => app.db.job_end(job, None, None, crate::now()).await,
        Err(e) => app.db.job_end(job, None, Some(e), crate::now()).await,
    };
    if let Err(e) = ended {
        tracing::warn!("{NAME}: job {job}: {e}");
    }
    r
}

/// Do it: the story it changed, or None when what is there stays.
async fn repair(app: &App, work: &Work, job: &str, step: Progress<'_>) -> Result<Option<String>, String> {
    match work {
        Work::Section(topic) => fill(app, topic, step).await,
        Work::Story(id) => rebuild(app, id, job, step).await,
        Work::Page(id) => rewrite(app, id, step).await,
    }
}

async fn log(app: &App, story: &str, kind: &str, detail: &str) {
    let title = app.db.story(story).await.ok().flatten().map(|r| r.data["title"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    app.db
        .log_change(&LogEntry { story, at: crate::now(), subject: SUBJECT, kind, title: &title, detail, model: &app.llm.route(&app.cfg.model_analysis), ..Default::default() })
        .await;
}

// ── a section with no news ─────────────────────────────────────────────────────

/// The section that has gone longest without a story, if that is over a day.
async fn empty_section(app: &App, state: &State, now: i64) -> Result<Option<Work>, String> {
    let mut oldest: Option<(i64, &'static str)> = None;
    for topic in TOPICS.iter().copied() {
        if state.rests(&section_key(topic), now) {
            continue;
        }
        let rows = app.db.list("", topic, "", 10, i64::MAX).await?;
        let newest = rows.iter().filter(|r| crate::http::stories::readable(r)).map(|r| r.created).max().unwrap_or(0);
        if now - newest > DAY && oldest.is_none_or(|(at, _)| newest < at) {
            oldest = Some((newest, topic));
        }
    }
    Ok(oldest.map(|(_, topic)| Work::Section(topic)))
}

async fn fill(app: &App, topic: &str, step: Progress<'_>) -> Result<Option<String>, String> {
    let from = crate::now();
    for id in edition::fetch_topic(app, topic, 1, step).await? {
        // It may answer with a story that was told already.
        if app.db.story(&id).await?.is_some_and(|r| r.created >= from) {
            log(app, &id, "filled", "").await;
            return Ok(Some(id));
        }
    }
    Ok(None)
}

// ── a thin story ───────────────────────────────────────────────────────────────

/// (sources, those from rival countries)
fn sources(story: &Value) -> (usize, usize) {
    story["refs"].as_array().map_or((0, 0), |a| (a.len(), a.iter().filter(|r| r["rival"] == true).count()))
}

/// Few sources, or none from rival countries: what the page calls thin. A story researched
/// case by case has no rival countries.
fn thin(story: &Value) -> bool {
    let (n, rivals) = sources(story);
    n < 4 || (rivals == 0 && story["lens"] != "case")
}

/// A thin story of the last two days, the front page's first. One that notes or a rewrite
/// went into is left alone: they are about the text it has now.
async fn thin_story(app: &App, state: &State, now: i64) -> Result<Option<Work>, String> {
    let mut rows = match app.db.latest_edition().await? {
        Some((_, _, ids)) => app.db.stories_by_ids(&ids).await?,
        None => vec![],
    };
    rows.extend(app.db.list("edition", "", "", 60, i64::MAX).await?);
    for r in rows {
        if r.archived.is_some() || r.kind != "edition" || !(THIN_FROM..THIN_TO).contains(&(now - r.created)) || !thin(&r.data) || state.rests(&story_key(&r.id), now) {
            continue;
        }
        if app.db.kv_get(&format!("rewrite:{}", r.id)).await?.is_none() && app.db.story_additions(&r.id).await?.is_empty() {
            return Ok(Some(Work::Story(r.id)));
        }
    }
    Ok(None)
}

/// Search again and rebuild it, as an administrator's refresh does: kept only when it is
/// better sourced.
async fn rebuild(app: &App, id: &str, job: &str, step: Progress<'_>) -> Result<Option<String>, String> {
    let Some(r) = app.db.story(id).await? else { return Ok(None) };
    let seed = builds::refresh_seed(&r);
    let row = builds::new_row(job, "refresh", None, &seed, json!({"story": id, "by": NAME}));
    match builds::run(app, &row, &Payer::House, step).await.map_err(|e| e.to_string())? {
        builds::Ended::Kept(..) => Ok(None),
        builds::Ended::Story(id) => {
            // Notes about one paragraph of the old text now stand beside the whole story.
            app.db.loosen_notes(&id).await?;
            let after = app.db.story(&id).await?.map_or((0, 0), |r| sources(&r.data));
            log(app, &id, "rebuilt", &format!("{} → {}", sources(&r.data).0, after.0)).await;
            Ok(Some(id))
        }
    }
}

// ── a page that grew complex ───────────────────────────────────────────────────

/// The most complex page of the week for which a rewrite is suggested. A person's own
/// rewrite, or a draft they have open, is theirs.
async fn complex_page(app: &App, state: &State, now: i64) -> Result<Option<Work>, String> {
    let rows = app.db.list("", "", "", 100, i64::MAX).await?;
    let ids: Vec<String> = rows.iter().filter(|r| now - r.created < PAGE_TO && !state.rests(&page_key(&r.id), now)).map(|r| r.id.clone()).collect();
    let notes = app.db.note_counts(&ids).await?;
    let mut most: Option<(i64, String)> = None;
    for r in rows {
        if notes.get(&r.id).is_none_or(|n| n.0 < synth::MIN_EDITS) {
            continue;
        }
        let rewrite = app.db.kv_get(&format!("rewrite:{}", r.id)).await?.map(|(v, _)| v);
        if rewrite.as_ref().is_some_and(|v| v["by"] != NAME) {
            continue;
        }
        let draft = app.db.kv_get(&format!("rewrite_draft:{}", r.id)).await?.map(|(v, _)| v);
        if draft.is_some_and(|d| d["by"] != SUBJECT && d["status"] != "failed") {
            continue;
        }
        let c = synth::complexity(&r.data, &app.db.story_additions(&r.id).await?, rewrite.as_ref());
        let score = c["score"].as_i64().unwrap_or(0);
        if c["suggest"] == true && most.as_ref().is_none_or(|(s, _)| score > *s) {
            most = Some((score, r.id));
        }
    }
    Ok(most.map(|(_, id)| Work::Page(id)))
}

/// Draft a rewrite, check it, and publish it. A draft that can't be used goes back to the
/// model once, with the reason.
async fn rewrite(app: &App, id: &str, step: Progress<'_>) -> Result<Option<String>, String> {
    let version = || async { Ok::<_, String>(app.db.kv_get(&format!("rewrite:{id}")).await?.map(|(v, _)| v["v"].clone())) };
    let before = version().await?;
    let page = synth::page(app, id).await?;
    if page.text.chars().count() > synth::PAGE_ROOM {
        return Err("the page is too long for one rewrite".into());
    }
    let year = util::ymd(crate::now()).0;
    let mut why: Option<String> = None;
    for _ in 0..2 {
        step("writing");
        let d = synth::draft(app, id, SUBJECT, why.as_deref()).await?;
        if let Err(e) = fits(&page.text, page.sources, &d, year) {
            tracing::info!(story = %id, "{NAME}: the rewrite of {id} can't be used: {e}");
            why = Some(e);
            continue;
        }
        if version().await? != before {
            // Somebody published one of their own meanwhile.
            return Ok(None);
        }
        let s = |k: &str| d[k].as_str().unwrap_or("");
        let merged: Vec<i64> = d["merged"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let text = synth::Text { title: s("title"), dek: s("dek"), body: s("body"), lang: s("lang"), model: s("model") };
        synth::publish(app, id, &text, SUBJECT, &merged).await?;
        return Ok(Some(id.to_string()));
    }
    let _ = app.db.kv_del(&format!("rewrite_draft:{id}")).await;
    Err(format!("the rewrite can't be used: {}", why.unwrap_or_default()))
}

/// Plain checks in place of the person who used to read a draft: it is whole, it still
/// rests on the page's sources, and every figure in it is one the page prints.
fn fits(page: &str, n_sources: usize, draft: &Value, year: i64) -> Result<(), String> {
    let body = draft["body"].as_str().unwrap_or("");
    if draft["finish"] == "length" {
        return Err("The article was cut off before its end. Write a shorter one.".into());
    }
    if draft["title"].as_str().is_none_or(|t| t.trim().is_empty()) {
        return Err("The article has no title.".into());
    }
    let (text, cited) = strip_refs(body);
    let text = rhetoric::plain(&text);
    if synth::words(&text) < MIN_WORDS {
        return Err("The article is too short to hold what the page says.".into());
    }
    if let Some(n) = cited.iter().find(|n| **n > n_sources as i64) {
        return Err(format!("It cites source [{n}], and the page has {n_sources} sources."));
    }
    let used: std::collections::HashSet<i64> = cited.into_iter().collect();
    let least = n_sources.min(3).max(n_sources / 3);
    if used.len() < least {
        return Err(format!("It cites {} of the page's {n_sources} sources as [n]. Cite the source of each point, at least {least} of them.", used.len()));
    }
    let printed = Printed::new([page], year);
    let made_up: Vec<&str> = text.lines().flat_map(sentences).map(str::trim).filter(|s| !printed.covers(s)).take(3).collect();
    if !made_up.is_empty() {
        return Err(format!("These sentences hold a figure that is not in the page: {}", util::clip(&made_up.join(" / "), 500)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_700_000;

    #[test]
    fn the_day_has_a_limit_and_repairs_an_hour_between_them() {
        let mut s = State::default();
        let work = Work::Story("a".into());
        let mut now = NOW - NOW % DAY;
        for n in 1..=3 {
            assert!(s.may_start(3, now), "repair {n}");
            s.start(1, &work, now);
            assert!(!s.may_start(9, now + EVERY - 1), "an hour apart");
            now += EVERY;
        }
        assert!(!s.may_start(3, now) && s.may_start(4, now));
        // It is read back as it was saved, so a restart gives nothing back.
        let s: State = serde_json::from_value(json!(s)).unwrap();
        assert_eq!((s.used_today(now), s.next), (3, 2));
        assert!(s.may_start(3, now + DAY), "a new day");
        assert!(!State::default().may_start(0, NOW), "0 is off");
    }

    #[test]
    fn what_was_tried_is_left_alone() {
        let mut s = State::default();
        let (work, key) = (Work::Section("crypto"), section_key("crypto"));
        s.start(0, &work, NOW);
        s.end(&work, &Err("no coverage found".into()), NOW + 60);
        assert!(s.rests(&key, NOW + DAY - 1) && !s.rests(&key, NOW + DAY) && !s.rests(&section_key("health"), NOW));
        assert_eq!((s.failures, s.running), (1, false));
        // While no model answers it is soon tried again.
        s.start(0, &work, NOW);
        s.end(&work, &Err("llm 503: overloaded".into()), NOW);
        assert!(s.rests(&key, NOW + HOUR) && !s.rests(&key, NOW + 2 * HOUR));
        s.end(&work, &Ok(Some("x".into())), NOW + 90);
        assert_eq!((s.failures, s.last_ok, s.last_story.as_str()), (0, NOW + 90, "x"));
        // Old entries go when the next one is written.
        s.start(1, &Work::Story("a".into()), NOW + 9 * DAY);
        assert_eq!(s.tried.len(), 1);
    }

    #[test]
    fn a_thin_story_is_what_the_page_calls_thin() {
        let story = |n: usize, rivals: usize, lens: &str| json!({"lens": lens, "refs": (0..n).map(|i| json!({"rival": i < rivals})).collect::<Vec<_>>()});
        assert!(thin(&story(3, 2, "geopolitical")) && thin(&story(9, 0, "geopolitical")) && thin(&json!({})));
        assert!(!thin(&story(4, 1, "geopolitical")) && !thin(&story(5, 0, "case")));
    }

    #[test]
    fn a_rewrite_is_checked_before_it_is_published() {
        let page = "# Rates\n\nThe bank raised its rate to 4.5 percent and 1,200 firms closed.";
        let text = "The bank raised its rate to 4.5 percent [1]. Some 1,200 firms closed [2]. Critics say it came too late [3]. ".repeat(20);
        let d = |body: &str| json!({"title": "Rates", "dek": "", "body": body, "finish": "stop"});
        assert_eq!(fits(page, 6, &d(&text), 2026), Ok(()));
        let no = |v: Value| fits(page, 6, &v, 2026).unwrap_err();
        assert!(no(d(&format!("{text}\n\nAnother 77 percent agreed [1]."))).contains("77 percent"), "a figure the page does not print");
        assert!(no(d(&format!("{text} It is so [9]."))).contains("[9]"));
        assert!(no(d(&text.replace("[2]", "[1]").replace("[3]", "[1]"))).contains("1 of the page's 6"));
        assert!(no(d("Too short [1] [2] [3].")).contains("too short"));
        assert!(no(json!({"title": "", "body": text})).contains("no title"));
        assert!(no(json!({"title": "T", "body": text, "finish": "length"})).contains("cut off"));
    }
}
