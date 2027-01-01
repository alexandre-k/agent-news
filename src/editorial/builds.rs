//! A story's build as a record (table builds): who started it and how the
//! finished story is saved, so that a build that failed or was cut off (a model
//! that would not answer, a restart) resumes from the first stage it had not
//! finished (pipeline::build_staged), by the same rules, and ends the same way.

use crate::http::App;
use crate::storage::{BuildRow, NewStory, StoryRow};
use crate::llm::Payer;
use crate::editorial::pipeline::{self, BuildErr, Seed};
use crate::util;
use serde_json::{Value, json};

/// A build that has not been touched for this long is not running any more
/// (its server stopped): it can be resumed. Running builds beat every 20 s.
pub const STALE_SECS: i64 = 90;

/// How a build ended.
pub enum Ended {
    /// The story was saved under this id.
    Story(String),
    /// A refresh that found nothing better: the story stays as it was.
    Kept(String, String),
}

pub fn new_row(id: &str, kind: &str, subject: Option<&str>, seed: &Seed, finish: Value) -> BuildRow {
    BuildRow {
        id: id.to_string(),
        kind: kind.to_string(),
        subject: subject.map(str::to_string),
        title: util::clip(&seed.title, 220),
        seed: serde_json::to_value(seed).unwrap_or_default(),
        finish,
        status: "running".into(),
        created: crate::now(),
        updated: crate::now(),
        ..Default::default()
    }
}

/// What a finished story is built from again, to search anew for its sources.
pub fn refresh_seed(r: &StoryRow) -> Seed {
    let d = &r.data;
    Seed {
        title: d["seed"]["title"].as_str().filter(|t| !t.is_empty()).or(d["title"].as_str()).unwrap_or("").to_string(),
        url: d["seed"]["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string),
        topic: r.topic.clone(),
        trend: r.trend.clone(),
        context: d["dek"].as_str().unwrap_or("").to_string(),
        link_title: d["seed"]["linkTitle"].as_str().unwrap_or("").to_string(),
        lang: crate::http::stories::story_lang(d),
        ..Default::default()
    }
}

/// A new build for a finished story's countries that failed: it starts from the
/// story's last build (its sources, plan and countries), searches only those
/// countries again, and asks the models again only if they gave new coverage.
/// Saved like a refresh: kept only with more sources, and it can be undone.
pub fn retry_row(id: &str, last: &BuildRow, story: &str, by: &str, subject: &str) -> BuildRow {
    let mut state = last.state.clone();
    state["retry"] = json!(true);
    if let Some(o) = state.as_object_mut() {
        for k in ["partial", "a", "measured", "b", "read"] {
            o.remove(k);
        }
    }
    BuildRow {
        id: id.to_string(),
        kind: "refresh".into(),
        subject: Some(subject.to_string()),
        title: last.title.clone(),
        seed: last.seed.clone(),
        finish: json!({"story": story, "by": by, "retry": true}),
        stage: "plan".into(),
        state,
        status: "running".into(),
        created: crate::now(),
        updated: crate::now(),
        ..Default::default()
    }
}

/// How the countries of a build's last search went: (country, status, hits, error).
pub fn countries(b: &BuildRow) -> Vec<Value> {
    let mut v: Vec<Value> = b.state["countries"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(c, o)| json!({"country": c, "status": o["status"], "hits": o["hits"], "error": o["error"]}))
        .collect();
    v.sort_by(|a, b| a["country"].as_str().cmp(&b["country"].as_str()));
    v
}

/// Record the build, run it (or resume it), and save the story by its kind.
pub async fn run(app: &App, row: &BuildRow, payer: &Payer, progress: pipeline::Progress<'_>) -> Result<Ended, BuildErr> {
    use tracing::Instrument as _;
    let started = std::time::Instant::now();
    let span = tracing::info_span!(
        "story.build",
        agent.side = "server",
        agent.name = "lastminutus",
        agent.module = "builds",
        agent.role = "edition_builder",
        build.id = %row.id,
        build.kind = %row.kind,
        agent.story_id = %row.finish["story"].as_str().unwrap_or(""),
    );
    let r = async {
        // Between two stories of the front page is where its build can stop.
        if row.kind == "edition" && !matches!(crate::editorial::switch::stopped(&app.db).await, Ok(None)) {
            progress("stopped");
            crate::editorial::switch::wait(app, "front page").await;
        }
        crate::editorial::runs::scope(app, "builds", build(app, row, payer, progress)).await
    }
    .instrument(span)
    .await;
    crate::telemetry::record_story_build(&row.kind, if r.is_ok() { "ok" } else { "error" }, started.elapsed().as_secs_f64());
    r
}

/// The build itself, as a run of the agent (runs.rs): each stage is a step.
async fn build(app: &App, row: &BuildRow, payer: &Payer, progress: pipeline::Progress<'_>) -> Result<Ended, BuildErr> {
    // Readers see the agent at work from here (GET /api/agents/now), and what it builds
    // when the site chose the story: a reader's own stays theirs until it is published.
    let mut work = crate::editorial::presence::begin("builds", row.finish["story"].as_str().unwrap_or(""), if row.subject.is_none() { row.title.as_str() } else { "" });
    app.db.build_start(row).await.map_err(BuildErr::Save)?;
    let told = |stage: &str| {
        crate::editorial::runs::step("stage", true, json!({"stage": stage}));
        progress(stage);
    };
    let seed: Seed = serde_json::from_value(row.seed.clone()).unwrap_or_default();
    let r = match pipeline::build_staged(app, &seed, payer, &told, Some(&row.id)).await {
        Ok(story) => save(app, row, story).await,
        // A retry of the failed countries that found nothing: the story stays.
        Err(BuildErr::NothingNew(msg)) if row.finish["story"].is_string() => Ok(Ended::Kept(row.finish["story"].as_str().unwrap_or("").to_string(), msg)),
        Err(e) => Err(e),
    };
    let now = crate::now();
    let _ = match &r {
        Ok(Ended::Story(id)) | Ok(Ended::Kept(id, _)) => app.db.build_end(&row.id, Some(id), None, now).await,
        Err(e @ BuildErr::TooFewRead(..)) => {
            crate::llm::activity::error(&format!("build {} \"{}\"", row.id, util::clip(&row.title, 60)), &e.to_string());
            app.db.build_delete(&row.id).await
        }
        Err(e) => {
            crate::llm::activity::error(&format!("build {} \"{}\"", row.id, util::clip(&row.title, 60)), &e.to_string());
            app.db.build_end(&row.id, None, Some(&e.to_string()), now).await
        }
    };
    match &r {
        Ok(Ended::Story(id)) => work.publishes(id),
        // The story there is stays as it was.
        Ok(Ended::Kept(id, why)) => {
            work.publishes(id);
            work.result = "nothing";
            crate::editorial::runs::because("same", why);
        }
        Err(_) => {}
    }
    r
}

async fn save(app: &App, row: &BuildRow, mut story: Value) -> Result<Ended, BuildErr> {
    let f = &row.finish;
    let now = crate::now();
    let keep = app.cfg.retention_days * 86_400;
    let title = story["title"].as_str().unwrap_or(&row.title).to_string();
    let s = |k: &str| f[k].as_str().unwrap_or("").to_string();
    match row.kind.as_str() {
        "discuss" => {
            let id = s("id");
            story["id"] = json!(id);
            story["kind"] = json!("discussed");
            let topic = story["topic"].as_str().unwrap_or("world").to_string();
            let trend = story["trend"].as_str().unwrap_or("").to_string();
            let skey = s("skey");
            app.db
                .insert_story(NewStory { id: &id, kind: "discussed", topic: &topic, trend: &trend, skey: &skey, title: &title, data: &story, by: row.subject.as_deref() }, now, keep)
                .await
                .map_err(BuildErr::Save)?;
            Ok(Ended::Story(id))
        }
        "edition" | "topic" => {
            let id = format!("{}-{}", util::day(now), util::slug(&title));
            story["id"] = json!(id);
            story["kind"] = json!("edition");
            // A section fetch files it in the section asked for.
            if row.kind == "topic" {
                story["topic"] = json!(s("topic"));
            }
            let topic = story["topic"].as_str().unwrap_or("world").to_string();
            let trend = s("trend");
            let skey = s("skey");
            app.db
                .insert_story(NewStory { id: &id, kind: "edition", topic: &topic, trend: &trend, skey: &skey, title: &title, data: &story, by: None }, now, keep)
                .await
                .map_err(BuildErr::Save)?;
            Ok(Ended::Story(id))
        }
        "refresh" => {
            let id = s("story");
            let old = app.db.story(&id).await.map_err(BuildErr::Save)?.ok_or_else(|| BuildErr::Save(format!("story {id} is gone")))?;
            let d = &old.data;
            let count = |v: &Value| (v["refs"].as_array().map(Vec::len).unwrap_or(0), v["refs"].as_array().map(|x| x.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0));
            let (n0, rv0) = count(d);
            let (n1, rv1) = count(&story);
            let (read0, read1) = (articles_read(d), articles_read(&story));
            if !better((read0, n0, rv0), (read1, n1, rv1)) {
                let msg = format!("nothing new: {read1} articles read, {n1} sources, {rv1} from rival countries (it had {read0}, {n0} and {rv0})");
                tracing::info!(story = %id, "refresh of {id}: {msg}; kept as it was");
                return Ok(Ended::Kept(id, msg));
            }
            story["id"] = json!(id);
            story["kind"] = d["kind"].clone();
            story["refreshed"] = json!({"at": now, "by": s("by"), "before": {"sources": n0, "rivals": rv0}});
            let topic = story["topic"].as_str().unwrap_or(&old.topic).to_string();
            app.db.kv_set(&format!("story_prev:{id}"), d, now).await.map_err(BuildErr::Save)?;
            app.db.replace_story_data(&id, &title, &topic, &story).await.map_err(BuildErr::Save)?;
            tracing::info!(story = %id, "refresh of {id}: {n1} sources ({rv1} from rival countries), was {n0} ({rv0})");
            Ok(Ended::Story(id))
        }
        k => Err(BuildErr::Save(format!("unknown build kind {k}"))),
    }
}

/// How many of a story's sources had their article read; 0 for stories older than that count.
fn articles_read(story: &Value) -> usize {
    story["refs"].as_array().map_or(0, |a| a.iter().filter(|r| r["read"] == true).count())
}

/// Whether a refresh is worth keeping, each side as (articles read, sources, from rival
/// countries). Articles read count first: ten headlines tell less than three articles.
fn better(old: (usize, usize, usize), new: (usize, usize, usize)) -> bool {
    new.0 > old.0 || (new.0 == old.0 && (new.1 > old.1 || new.2 > old.2))
}

/// A build as the page shows it: its stages (done, current, to do), what it is
/// doing now, whether it can be resumed.
pub fn view(b: &BuildRow) -> Value {
    let now = crate::now();
    let stale = b.status == "running" && now - b.updated > STALE_SECS;
    let status = if stale { "stopped" } else { b.status.as_str() };
    let done = pipeline::STAGES.iter().position(|s| *s == b.stage).map(|i| i + 1).unwrap_or(0);
    let srcs = b.state["srcs"].as_array();
    let stages: Vec<Value> = pipeline::STAGES
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let st = if b.status == "done" || i < done {
                "done"
            } else if i == done && status == "running" {
                "now"
            } else if i == done {
                "next"
            } else {
                "todo"
            };
            json!({"key": s, "state": st})
        })
        .collect();
    json!({
        "id": b.id,
        "kind": b.kind,
        "title": b.title,
        "status": status,
        "stage": b.stage,
        "stages": stages,
        "doing": b.doing,
        "error": b.error,
        "story": b.story_id,
        "sources": srcs.map(|a| a.len()).unwrap_or(0),
        "rivalSources": srcs.map(|a| a.iter().filter(|s| s["rival"] == true).count()).unwrap_or(0),
        "created": b.created,
        "updated": b.updated,
        "resumable": status == "failed" || status == "stopped",
        "countries": countries(b),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refresh_that_read_more_is_better() {
        assert!(better((0, 16, 3), (4, 7, 1)), "fewer sources, but their articles were read");
        assert!(!better((4, 7, 1), (0, 16, 3)));
        assert!(better((2, 7, 1), (2, 8, 1)) && better((2, 7, 1), (2, 7, 2)));
        assert!(!better((2, 7, 1), (2, 7, 1)));
        assert_eq!(articles_read(&json!({"refs": [{"read": true}, {"read": false}, {}]})), 1);
    }
}
