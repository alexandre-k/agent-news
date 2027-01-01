//! What each of the site's agents did in each run, step by step, and why it ended as it did.
//!
//! A run is one piece of an agent's work: a newsroom turn, a review, a repair, a story's
//! build, a front page. `scope` opens it, and while its future runs, whatever it calls adds
//! steps to it (`step`), the model calls by themselves (src/llm/mod.rs). Outside a run, or in
//! a task spawned from one, a step goes nowhere.
//!
//! Each run is kept `KEEP_DAYS` in agent_runs and agent_steps, for the Agent Log page and
//! GET /api/agent-runs, and is written to the log, one line a step, with target `agent_run`:
//! the line is JSON, and its fields (`agent.run`, `agent.name`, `agent.event`…) find it in
//! Loki. docs/observability.md has the queries.
//!
//! Everyone may read what an agent did and why. What went to the model, what it answered as
//! it stood, and errors in the words of the service that gave them are for administrators
//! (`PRIVATE`): a prompt holds the outlets' full articles, and an answer nobody checked.

use crate::http::App;
use crate::storage::Db;
use crate::telemetry::{agent_identity, clip_captured, scrub_secrets};
use crate::util::clip;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::Instant;

/// Days a run is kept. What it published or decided stays in the story's log.
pub const KEEP_DAYS: i64 = 14;
/// How often a run says that it is still going, and how long after its last word it was cut
/// off, by a restart of the server.
const BEAT: std::time::Duration = std::time::Duration::from_secs(60);
const LOST_MS: i64 = 4 * 60 * 1_000;
/// A step's fields that only administrators get.
pub const PRIVATE: &[&str] = &["system", "prompt", "answer", "error", "askedBy"];
/// Characters kept of a model call's instructions, request and answer.
const SYSTEM_ROOM: usize = 6_000;
const PROMPT_ROOM: usize = 16_000;
const ANSWER_ROOM: usize = 16_000;
/// Steps kept of one run: more would be a loop.
const MAX_STEPS: i32 = 400;

tokio::task_local! {
    static RUN: Arc<Run>;
}

struct Run {
    id: String,
    db: Db,
    /// The module that works, as in presence.rs: `newsroom:<name>`, `reviewer`, `builds`, `edition`.
    agent: String,
    /// The trace its spans are in, when they are exported.
    trace: String,
    /// Its row was written, so its steps can be.
    kept: bool,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    story: String,
    title: String,
    /// Readers may see it: false for the build of a reader's own story until it is published.
    open: bool,
    steps: i32,
    result: &'static str,
    reason: &'static str,
    why: String,
    /// The last model answer was cut off at its length limit.
    cut: bool,
    /// What the last answer that couldn't be used had wrong.
    unusable: String,
    saving: Vec<tokio::task::JoinHandle<()>>,
}

/// A run as its row in agent_runs has it. Times are in milliseconds.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub id: String,
    pub parent: String,
    pub agent: String,
    pub story: String,
    pub title: String,
    pub open: bool,
    pub started: i64,
    pub updated: i64,
    pub ended: Option<i64>,
    /// "" while it runs; then note, nothing, merged, declined, story, done or failed.
    pub result: String,
    /// Why, as a word the page has text for (`run.e.*`), or "".
    pub reason: String,
    /// Why, in the agent's own words, such as the reviewer's reason, or what was wrong with
    /// an answer that couldn't be used.
    pub why: String,
    /// The error as it came. For administrators.
    pub error: String,
    pub trace: String,
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Says that a run goes on, until it is dropped.
struct Beat(tokio::task::JoinHandle<()>);

impl Beat {
    fn start(run: &Run) -> Beat {
        let (db, id) = (run.db.clone(), run.id.clone());
        Beat(tokio::spawn(async move {
            loop {
                tokio::time::sleep(BEAT).await;
                let _ = db.run_beat(&id, now_ms()).await;
            }
        }))
    }
}

impl Drop for Beat {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Run {
    async fn start(db: &Db, agent: &str, parent: &str) -> Run {
        let mut b = [0u8; 8];
        let id = match getrandom::getrandom(&mut b) {
            Ok(()) => format!("run-{}", hex::encode(b)),
            Err(_) => format!("run-{}", &crate::util::hash(&format!("{agent}{}", now_ms()))[..16]),
        };
        let trace = crate::telemetry::current_trace_id();
        let at = now_ms();
        let row = Row { id: id.clone(), parent: parent.to_string(), agent: agent.to_string(), started: at, updated: at, trace: trace.clone(), ..Default::default() };
        let kept = match db.run_start(&row).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("run {id} of {agent} isn't kept: {e}");
                false
            }
        };
        let run = Run { id, db: db.clone(), agent: agent.to_string(), trace, kept, inner: Mutex::default() };
        run.log("start", true, "", "", &json!({"parent": parent}));
        run
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One JSON line in the log, found by its fields.
    fn log(&self, event: &'static str, ok: bool, result: &str, reason: &str, data: &Value) {
        let (story, title) = {
            let g = self.inner();
            (g.story.clone(), g.title.clone())
        };
        let name = agent_identity(&self.agent);
        let mut line = json!({"run": self.id, "agent": name, "module": self.agent, "event": event, "story": story, "title": title});
        if let (Some(o), Some(d)) = (line.as_object_mut(), data.as_object()) {
            for (k, v) in d {
                // OTEL_CAPTURE_PROMPTS says how much of a prompt or an answer leaves the database.
                let v = match v.as_str() {
                    Some(s) if PRIVATE.contains(&k.as_str()) && k != "error" => json!(clip_captured(s, false)),
                    Some(s) => json!(scrub_secrets(s)),
                    None => v.clone(),
                };
                o.insert(k.clone(), v);
            }
        }
        let kind = data["kind"].as_str().unwrap_or("");
        macro_rules! told {
            ($lvl:ident) => {
                tracing::$lvl!(target: "agent_run", trace_id = %self.trace, agent.run = %self.id, agent.name = name, agent.module = %self.agent, agent.event = event, agent.step = kind,
                    agent.result = result, agent.reason = reason, agent.story = %story, "{line}")
            };
        }
        if ok { told!(info) } else { told!(error) }
    }

    fn step(&self, kind: &str, ok: bool, mut data: Value) {
        let Some(o) = data.as_object_mut() else { return };
        o.insert("kind".into(), json!(kind));
        o.insert("ok".into(), json!(ok));
        o.entry("at").or_insert_with(|| json!(now_ms()));
        if kind == "check" && !ok {
            let mut g = self.inner();
            g.unusable = o.get("why").and_then(Value::as_str).unwrap_or("").to_string();
            // What a cut-off answer lacks is what it had no room left for.
            if g.cut && !o.contains_key("reason") {
                o.insert("reason".into(), json!("length"));
            }
        }
        for (k, v) in o.iter_mut() {
            if let Some(s) = v.as_str() {
                let room = match k.as_str() {
                    "system" => SYSTEM_ROOM,
                    "prompt" => PROMPT_ROOM,
                    "answer" => ANSWER_ROOM,
                    _ => 2_000,
                };
                *v = json!(scrub_secrets(&clip(s, room)));
            }
        }
        let n = {
            let mut g = self.inner();
            if g.steps >= MAX_STEPS {
                return;
            }
            g.steps += 1;
            g.steps
        };
        self.log("step", ok, "", data["reason"].as_str().unwrap_or(""), &data);
        if self.kept {
            let (db, id) = (self.db.clone(), self.id.clone());
            let h = tokio::spawn(async move {
                if let Err(e) = db.run_step(&id, n, &data, now_ms()).await {
                    tracing::warn!("step {n} of {id} isn't kept: {e}");
                }
            });
            self.inner().saving.push(h);
        }
    }

    /// Keep what is known so far of what the run is about.
    fn tell(&self) {
        if !self.kept {
            return;
        }
        let mut g = self.inner();
        let row = Row { id: self.id.clone(), story: g.story.clone(), title: g.title.clone(), open: g.open, updated: now_ms(), ..Default::default() };
        let db = self.db.clone();
        g.saving.push(tokio::spawn(async move {
            let _ = db.run_about(&row).await;
        }));
    }

    async fn finish(&self, error: Option<String>, secs: f64) {
        let (saving, row) = {
            let mut g = self.inner();
            let failed = error.is_some();
            let error = error.map(|e| scrub_secrets(&clip(&e, 2_000))).unwrap_or_default();
            let mut reason = if failed { reason(&error) } else { g.reason };
            if failed && g.cut && reason == "check" {
                reason = "length";
            }
            let why = match reason {
                "check" | "length" if failed => scrub_secrets(&clip(&g.unusable, 1_000)),
                _ if failed => String::new(),
                _ => g.why.clone(),
            };
            let result = if failed { "failed" } else if g.result.is_empty() { "done" } else { g.result };
            let at = now_ms();
            (
                std::mem::take(&mut g.saving),
                Row { id: self.id.clone(), story: g.story.clone(), title: g.title.clone(), open: g.open, updated: at, ended: Some(at), result: result.into(),
                    reason: reason.into(), why, error, ..Default::default() },
            )
        };
        self.log("end", row.result != "failed", &row.result, &row.reason,
            &json!({"result": row.result, "reason": row.reason, "why": row.why, "error": row.error, "seconds": (secs * 10.0).round() / 10.0}));
        *COUNTS.lock().unwrap_or_else(|e| e.into_inner()).entry((self.agent.clone(), row.result.clone(), row.reason.clone())).or_default() += 1;
        crate::editorial::presence::explain(&self.id, &row.reason);
        for h in saving {
            let _ = h.await;
        }
        if self.kept
            && let Err(e) = self.db.run_end(&row).await
        {
            tracing::warn!("the end of {} isn't kept: {e}", self.id);
        }
    }
}

/// Do `work` as a run of `agent`: what it does is recorded, and how it ended. A run inside
/// another, such as a build in a repair, is one of its own that the outer one names.
pub async fn scope<T, E: std::fmt::Display>(app: &App, agent: &str, work: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    let outer = RUN.try_with(Arc::clone).ok();
    let run = Arc::new(Run::start(&app.db, agent, outer.as_ref().map_or("", |o| o.id.as_str())).await);
    if let Some(o) = &outer {
        o.step("agent", true, json!({"child": run.id, "childAgent": agent}));
    }
    let started = Instant::now();
    let beat = Beat::start(&run);
    let r = RUN.scope(run.clone(), work).await;
    drop(beat);
    run.finish(r.as_ref().err().map(E::to_string), started.elapsed().as_secs_f64()).await;
    r
}

fn with(f: impl FnOnce(&Run)) {
    let _ = RUN.try_with(|r| f(r));
}

/// Whether this is part of a run (telemetry.rs exports those alone, with OTEL_SCOPE=agents).
pub fn inside() -> bool {
    RUN.try_with(|_| ()).is_ok()
}

/// The id of the run this is part of, or "".
pub fn id() -> String {
    RUN.try_with(|r| r.id.clone()).unwrap_or_default()
}

/// Add a step: what kind (`run.k.*` on the page), whether it went well, and its details.
pub fn step(kind: &str, ok: bool, data: Value) {
    with(|r| r.step(kind, ok, data));
}

/// The story the run is about. With neither an id nor a title, readers don't see the run yet.
pub fn about(story: &str, title: &str) {
    with(|r| {
        {
            let mut g = r.inner();
            if !story.is_empty() {
                g.story = story.to_string();
            }
            if !title.is_empty() {
                g.title = clip(title, 160);
            }
            g.open |= !story.is_empty() || !title.is_empty();
        }
        r.tell();
    });
}

/// The run is the site's own work, though it is about no story: readers may see it.
pub fn open() {
    with(|r| {
        r.inner().open = true;
        r.tell();
    });
}

/// How the run ended, when it didn't fail.
pub fn result(result: &'static str) {
    with(|r| r.inner().result = result);
}

/// Why it ended so: a word the page has text for, or "", and the agent's own words.
pub fn because(reason: &'static str, why: &str) {
    with(|r| {
        let mut g = r.inner();
        g.reason = reason;
        g.why = scrub_secrets(&clip(why, 1_000));
    });
}

/// What a model call came to.
pub struct Reply<'a> {
    pub text: &'a str,
    /// Why it stopped: "stop", or "length" when it was cut off at its limit.
    pub finish: &'a str,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

/// A model was asked: what, and what it answered or why it didn't.
pub fn model_call(model: &str, system: &str, prompt: &str, max_tokens: u32, started: Instant, r: Result<Reply<'_>, String>) {
    with(|run| {
        // Its place in the run is where it was asked, not where it answered.
        let mut d = json!({"at": now_ms() - started.elapsed().as_millis() as i64, "model": model, "ms": started.elapsed().as_millis() as u64, "maxTokens": max_tokens, "system": system, "prompt": prompt, "sent": system.chars().count() + prompt.chars().count()});
        let ok = r.is_ok();
        run.inner().cut = r.as_ref().is_ok_and(|a| a.finish == "length");
        match r {
            Ok(a) => {
                d["answer"] = json!(a.text);
                d["got"] = json!(a.text.chars().count());
                d["finish"] = json!(a.finish);
                d["tokensIn"] = json!(a.tokens_in);
                d["tokensOut"] = json!(a.tokens_out);
            }
            Err(e) => {
                d["reason"] = json!(reason(&e));
                d["error"] = json!(e);
            }
        }
        run.step("model", ok, d);
    });
}

/// An error as one of the words the page can explain (`run.e.*`).
pub fn reason(e: &str) -> &'static str {
    let l = e.to_ascii_lowercase();
    let has = |xs: &[&str]| xs.iter().any(|x| l.contains(x));
    // An answer that came but can't be used. What follows the colon is the model's own text,
    // which may say anything, so only what is before it counts.
    let unusable = ["model returned no json (", "model answered with nothing usable ("].iter().find_map(|m| l.split_once(m));
    if let Some(said) = unusable.and_then(|(_, x)| x.split([':', ')']).next()) {
        return if said.ends_with("finish length") {
            "length"
        } else if said.starts_with("0 characters") {
            "empty"
        } else {
            "nojson"
        };
    }
    if l.contains(crate::llm::TIMED_OUT) || has(&["operation timed out", "llm 504", "llm 524"]) {
        "timeout"
    } else if has(&["not enough credit", "may not use inference", "is not set"]) {
        "key"
    } else if crate::llm::no_deployment(&l) || crate::llm::unusable(&l) || l.contains("llm 404") {
        "model"
    } else if has(&["llm 429", "llm 5", "unreachable", "llm stream", "http 429", "http 5", "error sending request"]) {
        "busy"
    } else if has(&["no json", "nothing usable", "was not json"]) {
        "nojson"
    } else if has(&["no coverage found", "articles could be read"]) {
        "sources"
    } else if has(&["no usable note", "repeats its instructions", "had nothing left"]) {
        "check"
    } else {
        "other"
    }
}

// ── reading them ───────────────────────────────────────────────────────────────

/// A run for the page: with its steps when they were read, and for an administrator
/// (`all`) also what went to the model and the errors as they came.
pub fn view(r: &Row, steps: Option<Vec<Value>>, all: bool, now: i64) -> Value {
    let state = if !r.result.is_empty() { r.result.as_str() } else if now - r.updated > LOST_MS { "cut" } else { "working" };
    let mut v = json!({"id": r.id, "agent": r.agent, "name": agent_identity(&r.agent), "story": r.story, "title": r.title, "at": r.started, "result": state,
        "ms": r.ended.map(|e| (e - r.started).max(0)), "reason": r.reason, "why": r.why});
    if !r.parent.is_empty() {
        v["parent"] = json!(r.parent);
    }
    if all {
        v["error"] = json!(r.error);
        v["trace"] = json!(r.trace);
        v["public"] = json!(r.open);
    }
    if let Some(mut steps) = steps {
        steps.sort_by_key(|s| s["at"].as_i64());
        if !all {
            for s in steps.iter_mut().filter_map(Value::as_object_mut) {
                s.retain(|k, _| !PRIVATE.contains(&k.as_str()));
            }
        }
        v["steps"] = json!(steps);
    }
    v
}

// ── counting them ──────────────────────────────────────────────────────────────

/// (agent, result, reason) → runs, since this server started.
type Counts = BTreeMap<(String, String, String), u64>;
static COUNTS: LazyLock<Mutex<Counts>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Prometheus text: how runs end, and why they fail.
pub fn metrics() -> String {
    let mut o = String::from("# HELP agent_runs_total Runs of the site's agents, by how they ended and why.\n# TYPE agent_runs_total counter\n");
    for ((module, result, reason), n) in COUNTS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = writeln!(o, "agent_runs_total{{agent=\"{}\",module=\"{}\",result=\"{result}\",reason=\"{reason}\"}} {n}", agent_identity(module), module.replace(['"', '\\', '\n'], " "));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_get_a_word_the_page_can_explain() {
        for (e, word) in [
            ("no usable note on 2026-12-30-spain: the model did not answer in time (LLM_TIMEOUT_SECS): error sending request", "timeout"),
            ("llm 524: ", "timeout"),
            ("llm 429: rate limited", "busy"),
            ("llm-gateway unreachable: error sending request", "busy"),
            ("llm 500: No healthy deployments for this model", "model"),
            ("llm 404: model not found", "model"),
            ("model returned no JSON (5318 characters, finish length: The user wants)", "length"),
            ("model returned no JSON (0 characters, finish stop)", "empty"),
            ("model returned no JSON (40 characters, finish stop: The key is not set (llm 500))", "nojson"),
            ("model answered with nothing usable (900 characters, finish length)", "length"),
            ("no usable note on x: the note has no title or no text", "check"),
            ("no coverage found for this story", "sources"),
            ("NEWS_HOUSE_KEY is not set", "key"),
            ("the database went away", "other"),
        ] {
            assert_eq!(reason(e), word, "{e}");
        }
    }

    #[test]
    fn only_administrators_read_prompts_answers_and_raw_errors() {
        let r = Row { id: "run-1".into(), agent: "newsroom:skeptic".into(), started: 1_000, updated: 2_000, ended: Some(2_000), result: "failed".into(), reason: "busy".into(), error: "llm 502 at http://inner".into(), ..Default::default() };
        let steps = vec![json!({"kind": "model", "model": "m", "ok": false, "reason": "busy", "system": "S", "prompt": "P", "answer": "A", "error": "http://inner"})];
        let open = view(&r, Some(steps.clone()), false, 3_000);
        assert_eq!(open["steps"][0], json!({"kind": "model", "model": "m", "ok": false, "reason": "busy"}));
        assert!(!open.to_string().contains("inner"), "{open}");
        assert_eq!((open["name"].as_str(), open["ms"].as_i64(), open["result"].as_str()), (Some("insomnius"), Some(1_000), Some("failed")));
        let all = view(&r, Some(steps), true, 3_000);
        assert_eq!((all["steps"][0]["prompt"].as_str(), all["error"].as_str()), (Some("P"), Some("llm 502 at http://inner")));
    }

    #[test]
    fn a_run_cut_off_by_a_restart_does_not_work_for_ever() {
        let r = Row { started: 1_000, updated: 1_000, ..Default::default() };
        assert_eq!(view(&r, None, false, 2_000)["result"], "working");
        assert_eq!(view(&r, None, false, 1_001 + LOST_MS)["result"], "cut");
    }

    #[test]
    fn a_step_outside_a_run_goes_nowhere() {
        step("model", true, json!({}));
        about("s", "t");
        assert_eq!(id(), "");
    }

    #[tokio::test]
    async fn a_run_keeps_its_steps_in_order_and_says_why_it_failed() {
        use crate::storage::pg_tests;
        let _serial = pg_tests::SERIAL.lock().await;
        let Some(db) = pg_tests::db().await else { return };
        let run = Arc::new(Run::start(&db, "newsroom:skeptic", "").await);
        let r: Result<(), String> = RUN
            .scope(run.clone(), async {
                about("s1", "A story");
                step("read", true, json!({"sources": 3}));
                model_call("m", "be brief", "key sk-1234567890abcdef", 100, Instant::now(), Err("llm 502: bad gateway".into()));
                Err("no usable note on s1: llm 502: bad gateway".into())
            })
            .await;
        run.finish(r.err(), 1.0).await;
        let hidden = Arc::new(Run::start(&db, "builds", &run.id).await);
        RUN.scope(hidden.clone(), async { step("stage", true, json!({"stage": "search"})) }).await;
        hidden.finish(None, 0.1).await;

        let q = |all: bool| crate::storage::RunQuery { all, limit: 10, ..Default::default() };
        // The story isn't in the database: readers get no run about a story that is gone.
        assert!(db.runs(&q(false)).await.unwrap().is_empty());
        db.insert_story(crate::storage::NewStory { id: "s1", kind: "edition", topic: "world", trend: "", skey: "s1", title: "A story", data: &json!({"id": "s1"}), by: None }, 1, 1_000_000).await.unwrap();
        let open = db.runs(&q(false)).await.unwrap();
        assert_eq!(open.len(), 1, "a reader's own build isn't shown: {open:?}");
        assert_eq!((open[0].result.as_str(), open[0].reason.as_str(), open[0].story.as_str()), ("failed", "busy", "s1"));
        assert_eq!(db.runs(&q(true)).await.unwrap().len(), 2);
        let failed = crate::storage::RunQuery { all: true, limit: 10, result: "failed".into(), agent: "newsroom:skeptic".into(), story: "s1".into(), ..Default::default() };
        assert_eq!(db.runs(&failed).await.unwrap().len(), 1);
        let steps = db.run_steps(std::slice::from_ref(&run.id)).await.unwrap().remove(&run.id).unwrap();
        assert_eq!(steps.iter().map(|s| s["kind"].as_str().unwrap()).collect::<Vec<_>>(), ["read", "model"]);
        assert!(!steps[1].to_string().contains("sk-1234567890"), "keys are masked: {}", steps[1]);
        assert!(metrics().contains("module=\"newsroom:skeptic\",result=\"failed\",reason=\"busy\"}"), "{}", metrics());

        // A failed run names what was wrong with its answer, and that it was cut off.
        for (finish, reason) in [("length", "length"), ("stop", "check")] {
            let run = Arc::new(Run::start(&db, "newsroom:fact-checker", "").await);
            RUN.scope(run.clone(), async {
                about("s1", "A story");
                model_call("m", "s", "p", 100, Instant::now(), Ok(Reply { text: "{}", finish, tokens_in: 1, tokens_out: 100 }));
                step("check", false, json!({"why": "the note has no title or no text"}));
            })
            .await;
            run.finish(Some("no usable note on s1: the note has no title or no text".into()), 1.0).await;
            let r = db.runs(&crate::storage::RunQuery { limit: 1, agent: "newsroom:fact-checker".into(), id: run.id.clone(), ..Default::default() }).await.unwrap().remove(0);
            assert_eq!((r.reason.as_str(), r.why.as_str()), (reason, "the note has no title or no text"));
            let steps = db.run_steps(std::slice::from_ref(&run.id)).await.unwrap().remove(&run.id).unwrap();
            assert_eq!(steps[1]["reason"].as_str(), (finish == "length").then_some("length"));
        }
        // Kept two weeks.
        db.retention(crate::now() + (KEEP_DAYS + 1) * 86_400, 1, 1_000_000_000).await.unwrap();
        assert!(db.runs(&q(true)).await.unwrap().is_empty());
        assert!(db.run_steps(std::slice::from_ref(&run.id)).await.unwrap().is_empty());
    }
}
