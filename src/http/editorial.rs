//! Editorial actions: topic fetches, source refreshes, rewrites, high-likelihood summaries, ask, jobs, and resumable builds.

use super::admin::admin_of;
use super::discuss::end_build_job;
use super::notes::{TextTrB, keep_translation};
use super::stories::story_lang;
use super::{ApiError, App, From, R, St, build_err, busy_wait, dbe, err, lang_of, member, pay_for, session_of};
use crate::editorial::{pipeline::{self, BuildErr, TOPICS}, translate::{self, LANGS}};
use crate::llm::{LlmErr, Payer};
use crate::util;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

// ── fetching today's news for one section (admins) ────────────────────────────

/// Build up to three of today's stories for a section that is empty or stale.
/// Follow it with GET /api/jobs/{job}; its step is "search", "picking" or
/// "{i}/{n} {phase}".
pub(super) async fn fetch_topic(State(app): St, h: HeaderMap, Path(topic): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !TOPICS.contains(&topic.as_str()) {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such section"));
    }
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to build with"));
    }
    if !app.allow(&format!("topicfetch:{topic}"), 1, 300) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this section is already being fetched"));
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("topic{topic}{now}"))[..16]);
    app.db.job_start(&job, "topic", Some(&s.sub), now).await.map_err(dbe)?;
    tracing::info!("section {topic}: today's news fetched for admin {}", util::handle(&s.sub));
    let (a, jid) = (app.clone(), job.clone());
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let step = move |st: &str| {
            let (db, j, st) = (db.clone(), j2.clone(), st.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &st, crate::now()).await;
            });
        };
        let r = crate::llm::with_default_agent("lastminutus", crate::editorial::edition::fetch_topic(&a, &topic, 3, &step)).await;
        let _ = match r {
            Ok(ids) => a.db.job_end(&jid, ids.last().map(String::as_str), None, crate::now()).await,
            Err(e) => a.db.job_end(&jid, None, Some(&e), crate::now()).await,
        };
    });
    Ok(Json(json!({"job": job})))
}

// ── refreshing a story's sources (admins) ─────────────────────────────────────

/// Search again for a story that came out thin (one source, none from rival
/// countries), and rebuild its analysis from the same seed, on the site's key.
/// The new build replaces the old only if it has more sources or more from
/// rival countries; the old one is kept (kv `story_prev:{id}`) to go back to.
/// Follow it with GET /api/jobs/{job}.
pub(super) async fn refresh_sources(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to rebuild with"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let now = crate::now();
    if !app.allow(&format!("refresh:{id}"), 1, 300) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this story is already being refreshed"));
    }
    let job = format!("j-{}", &util::hash(&format!("refresh{}{}", id, now))[..16]);
    app.db.job_start(&job, "refresh", Some(&s.sub), now).await.map_err(dbe)?;
    let (a, jid, sub) = (app.clone(), job.clone(), s.sub.clone());
    tokio::spawn(async move {
        let d = &r.data;
        let count = |v: &Value| (v["refs"].as_array().map(Vec::len).unwrap_or(0), v["refs"].as_array().map(|x| x.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0));
        let (n0, rv0) = count(d);
        let seed = crate::editorial::builds::refresh_seed(&r);
        let title = seed.title.clone();
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        tracing::info!(story = %id, "refreshing the sources of {id} for admin {} ({n0} sources, {rv0} from rival countries)", util::handle(&sub));
        let row = crate::editorial::builds::new_row(&jid, "refresh", Some(&sub), &seed, json!({"story": id, "by": util::handle(&sub)}));
        let r = crate::crawl::polite::why(format!("job {jid} · refresh \"{}\"", util::clip(&title, 60)), crate::llm::with_default_agent("lastminutus", crate::editorial::builds::run(&a, &row, &Payer::House, &progress))).await;
        let _ = match r {
            Ok(crate::editorial::builds::Ended::Story(id)) => a.db.job_end(&jid, Some(&id), None, crate::now()).await,
            Ok(crate::editorial::builds::Ended::Kept(id, msg)) => a.db.job_end(&jid, Some(&id), Some(&msg), crate::now()).await,
            Err(e) => {
                tracing::error!(story = %id, "refresh of {id} failed: {e}");
                a.db.job_end(&jid, None, Some(&e.to_string()), crate::now()).await
            }
        };
    });
    Ok(Json(json!({"job": job})))
}

/// How each country's search went in the story's last build, for admins.
pub(super) async fn story_countries(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    let Some(b) = app.db.story_build(&id).await.map_err(dbe)? else {
        return Ok(Json(json!({"build": null, "countries": [], "failed": []})));
    };
    let countries = crate::editorial::builds::countries(&b);
    let failed: Vec<&Value> = countries.iter().filter(|c| c["status"] == "failed").map(|c| &c["country"]).collect();
    Ok(Json(json!({"build": b.id, "at": b.updated, "countries": countries, "failed": failed})))
}

/// Search again only the countries whose search failed, from the story's last
/// build: nothing else is searched or read again, and the models are asked again
/// only if those countries gave new coverage (then saved like a refresh).
pub(super) async fn retry_countries(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let last = app.db.story_build(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "nobuild", "this story has no build record to go on from: refresh its sources instead"))?;
    let failed: Vec<Value> = crate::editorial::builds::countries(&last).into_iter().filter(|c| c["status"] == "failed").collect();
    if failed.is_empty() {
        return Err(err(StatusCode::CONFLICT, "nofailed", "no country's search failed for this story"));
    }
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to rebuild with"));
    }
    if !app.allow(&format!("refresh:{id}"), 1, 120) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this story is already being refreshed"));
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("retry{}{}", id, now))[..16]);
    app.db.job_start(&job, "refresh", Some(&s.sub), now).await.map_err(dbe)?;
    let row = crate::editorial::builds::retry_row(&job, &last, &id, &util::handle(&s.sub), &s.sub);
    let (a, jid) = (app.clone(), job.clone());
    let names: Vec<String> = failed.iter().filter_map(|c| c["country"].as_str().map(str::to_string)).collect();
    tracing::info!(story = %id, "retrying the countries {} of {id} for admin {}", names.join(", "), util::handle(&s.sub));
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let label = format!("job {jid} · retry {} for \"{}\"", names.join(", "), util::clip(&row.title, 60));
        let r = crate::crawl::polite::why(label, crate::llm::with_default_agent("lastminutus", crate::editorial::builds::run(&a, &row, &Payer::House, &progress))).await;
        let _ = match r {
            Ok(crate::editorial::builds::Ended::Story(id)) => a.db.job_end(&jid, Some(&id), None, crate::now()).await,
            Ok(crate::editorial::builds::Ended::Kept(id, msg)) => a.db.job_end(&jid, Some(&id), Some(&msg), crate::now()).await,
            Err(e) => a.db.job_end(&jid, None, Some(&e.to_string()), crate::now()).await,
        };
    });
    Ok(Json(json!({"job": job, "countries": failed})))
}

/// Go back to the story as it was before the last refresh.
pub(super) async fn refresh_undo(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let (prev, _) = app.db.kv_get(&format!("story_prev:{id}")).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no earlier version"))?;
    let t = prev["title"].as_str().unwrap_or("").to_string();
    let topic = prev["topic"].as_str().unwrap_or("world").to_string();
    app.db.replace_story_data(&id, &t, &topic, &prev).await.map_err(dbe)?;
    app.db.kv_del(&format!("story_prev:{id}")).await.map_err(dbe)?;
    tracing::info!(story = %id, "refresh of {id} undone by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"undone": true})))
}

// ── rewriting a page that grew complex (synth.rs) ─────────────────────────────

pub(super) async fn rewrite_draft(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    let d = app.db.kv_get(&format!("rewrite_draft:{id}")).await.map_err(dbe)?.map(|(v, _)| v).unwrap_or(json!({"status": "none"}));
    Ok(Json(d))
}

/// Ask the site's model for a draft rewrite; the admin edits it, then publishes.
pub(super) async fn rewrite_start(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model: write the rewrite yourself"));
    }
    app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let key = format!("rewrite_draft:{id}");
    if let Some((d, at)) = app.db.kv_get(&key).await.map_err(dbe)?
        && d["status"] == "pending"
        && crate::now() - at < 600
    {
        return Ok(Json(d));
    }
    let d = json!({"status": "pending", "by": s.sub, "at": crate::now()});
    app.db.kv_set(&key, &d, crate::now()).await.map_err(dbe)?;
    crate::editorial::synth::draft_later(&app, id.clone(), s.sub.clone());
    tracing::info!(story = %id, "rewrite of {id} asked by admin {}", util::handle(&s.sub));
    Ok(Json(d))
}

#[derive(Deserialize)]
pub(crate) struct RewriteB {
    #[serde(default)]
    title: String,
    #[serde(default)]
    dek: String,
    body: String,
    #[serde(default)]
    model: String,
}

/// Publish a rewrite (the model's draft as edited, or the admin's own text).
/// It merges every addition made part of the story so far.
pub(crate) async fn rewrite_publish(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<RewriteB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let body = crate::editorial::rhetoric::normalize_spans(b.body.trim());
    if body.chars().count() < 40 || body.chars().count() > 60_000 || crate::editorial::synth::read_minutes(&body) > 20 || b.title.chars().count() > 200 || b.dek.chars().count() > 400 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a text of 40 characters to a 20-minute read (about 4,000 words)"));
    }
    let merged: Vec<i64> = app.db.story_additions(&id).await.map_err(dbe)?.iter().filter_map(|a| a["id"].as_i64()).collect();
    let lang = story_lang(&r.data);
    let text = crate::editorial::synth::Text { title: &b.title, dek: &b.dek, body: &body, lang: &lang, model: &b.model };
    let rw = crate::editorial::synth::publish(&app, &id, &text, &s.sub, &merged).await.map_err(dbe)?;
    Ok(Json(rw))
}

#[derive(Deserialize)]
pub(crate) struct RepairB {
    kind: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    section: String,
    #[serde(default)]
    reasoning: Option<bool>,
}

/// Queue a targeted `fixitus` repair (thin story rebuild, page rewrite or empty section fill).
pub(crate) async fn repair_story(State(app): St, h: HeaderMap, Json(b): Json<RepairB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model configured for fixitus"));
    }
    let kind = b.kind.trim();
    let target = match kind {
        "thin" | "page" => {
            let id = b.id.trim();
            if id.is_empty() {
                return Err(err(StatusCode::BAD_REQUEST, "badrequest", "id is required for thin or page repairs"));
            }
            app.db.story(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
            id
        }
        "section" => {
            let section = b.section.trim();
            if section.is_empty() {
                return Err(err(StatusCode::BAD_REQUEST, "badrequest", "section is required for section repairs"));
            }
            section
        }
        _ => return Err(err(StatusCode::BAD_REQUEST, "badrequest", "kind must be thin, page or section")),
    };
    let job = crate::editorial::repair::start_manual(&app, kind, target, b.reasoning).await.map_err(|e| err(StatusCode::BAD_REQUEST, "badrequest", &e))?;
    let reasoning = b.reasoning.unwrap_or(true);
    tracing::info!(target = %target, reasoning, "fixitus {kind} repair queued by admin {} (job {job})", util::handle(&s.sub));
    Ok(Json(json!({"job": job, "agent": "fixitus", "kind": kind, "target": target, "reasoning": reasoning, "status": "pending"})))
}

#[derive(Deserialize)]
pub(crate) struct LikelyB {
    items: Value,
    #[serde(default)]
    model: String,
    /// The language it is written in: the one the reader chose at the top.
    #[serde(default)]
    lang: String,
}

/// A story's high-likelihood summary in one language, while it is kept
/// (LIKELY_KEEP_DAYS). Summaries made before there was one per language sit
/// under `likely:{id}` and count for the language they were written in.
pub(crate) async fn translate_rewrite(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<TextTrB>) -> R<Json<Value>> {
    let rw = app.db.kv_get(&format!("rewrite:{id}")).await.map_err(dbe)?.map(|(v, _)| v).ok_or(err(StatusCode::NOT_FOUND, "notfound", "this story has no rewrite"))?;
    let key = format!("tr:rw:{id}:{}:{}", rw["v"].as_i64().unwrap_or(1), lang_of(Some(&b.lang)));
    let s = |k: &str| rw[k].as_str().unwrap_or("").to_string();
    keep_translation(&app, &h, &key, (&s("title"), &s("dek"), &s("body")), &s("lang"), &b).await
}

pub(super) async fn likely_in(app: &App, id: &str, lang: &str) -> R<Option<Value>> {
    let fresh = |at: i64| crate::now() - at < app.cfg.likely_keep_days.max(1) * 86_400;
    if let Some((v, at)) = app.db.kv_get(&format!("likely:{id}:{lang}")).await.map_err(dbe)? {
        return Ok(fresh(at).then_some(v));
    }
    Ok(app.db.kv_get(&format!("likely:{id}")).await.map_err(dbe)?
        .filter(|(v, at)| fresh(*at) && v["lang"].as_str().unwrap_or("en") == lang)
        .map(|(v, _)| v))
}

/// Keep a high-likelihood summary a reader made with their own model, one per
/// language: the first one by any member, a new one (refresh) by an admin only;
/// once it is past LIKELY_KEEP_DAYS any member may make it again.
pub(super) async fn likely_save(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<LikelyB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let lang = if b.lang.is_empty() { story_lang(&r.data) } else { lang_of(Some(&b.lang)) };
    let key = format!("likely:{id}:{lang}");
    if likely_in(&app, &id, &lang).await?.is_some() && !app.db.is_admin(&s.sub).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "hlexists", "this story already has a summary; an admin can refresh it"));
    }
    let n_refs = r.data["refs"].as_array().map_or(0, Vec::len);
    // Stories built before weights were kept get them from the same rules.
    let mut weighed = r.data.clone();
    crate::editorial::rhetoric::enforce_weights(&mut weighed, r.data["refs"].as_array().map_or(&[][..], Vec::as_slice));
    let high = crate::editorial::rhetoric::high_refs(&weighed);
    if high.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "nohigh", "no point of this story has high-likelihood evidence"));
    }
    let mut v = crate::editorial::rhetoric::clean_likely(&b.items, &high, n_refs)
        .ok_or(err(StatusCode::BAD_REQUEST, "nohigh", "no line cited a source of a high-likelihood point"))?;
    let now = crate::now();
    v["lang"] = json!(lang);
    v["by"] = json!(util::handle(&s.sub));
    v["model"] = json!(util::clip(b.model.trim(), 80));
    v["at"] = json!(now);
    app.db.kv_set(&key, &v, now).await.map_err(dbe)?;
    // The summary from before there was one per language is replaced by this one.
    if app.db.kv_get(&format!("likely:{id}")).await.map_err(dbe)?.is_some_and(|(o, _)| o["lang"].as_str().unwrap_or("en") == lang) {
        app.db.kv_del(&format!("likely:{id}")).await.map_err(dbe)?;
    }
    tracing::info!(story = %id, "high-likelihood summary of {id} in {lang} kept from {} ({})", util::handle(&s.sub), util::clip(b.model.trim(), 80));
    Ok(Json(v))
}

/// Remove a story's high-likelihood summaries, in every language (admin).
pub(super) async fn likely_drop(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    app.db.kv_del(&format!("likely:{id}")).await.map_err(dbe)?;
    for (l, _) in LANGS {
        app.db.kv_del(&format!("likely:{id}:{l}")).await.map_err(dbe)?;
    }
    Ok(Json(json!({"removed": true})))
}

/// Go back to the previous rewrite, or to the page as built.
pub(super) async fn rewrite_undo(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let now = crate::now();
    match app.db.kv_get(&format!("rewrite_prev:{id}")).await.map_err(dbe)? {
        Some((p, _)) => {
            app.db.kv_set(&format!("rewrite:{id}"), &p, now).await.map_err(dbe)?;
            app.db.kv_del(&format!("rewrite_prev:{id}")).await.map_err(dbe)?;
        }
        None => app.db.kv_del(&format!("rewrite:{id}")).await.map_err(dbe)?,
    }
    tracing::info!(story = %id, "rewrite of {id} undone by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"undone": true})))
}


#[derive(Deserialize)]
pub(crate) struct AskB {
    question: String,
    #[serde(default)]
    lang: String,
    /// Answer in the background: the reply is `{"job"}`, followed with GET
    /// /api/jobs/{job}, whose `ask` holds the answer or the error once it is done.
    /// The site's page asks this way, since an answer can take longer than the
    /// proxy in front of the site waits for one reply (Cloudflare: 100 seconds).
    #[serde(default)]
    background: bool,
}

pub(crate) async fn ask(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AskB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    if b.question.trim().len() < 3 || b.question.chars().count() > 600 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "ask in 3 to 600 characters"));
    }
    // The agents without a sign-in share one count, for their free questions (pay_for).
    let ask_key = format!("ask:{}", s.sub);
    if s.sub != crate::auth::access::OPEN && !app.allow(&ask_key, 20, 600) {
        return Err(busy_wait(app.wait_for(&ask_key, 600), "too many questions, wait a few minutes"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let lang = lang_of(Some(&b.lang));
    let lang_name = translate::lang_name(&lang).unwrap_or("English").to_string();
    let (pay, from) = pay_for(&app, &s, &h, "ask", app.cfg.allowance_ask).await?;
    if !b.background {
        let res = pipeline::ask(&app, &r.data, &b.question, &lang_name, &pay, &|_| {}).await;
        return match res {
            Ok(v) => Ok(Json(json!({"answer": v, "paidBy": from.label()}))),
            Err(e) => Err(ask_failed(&app, &s.sub, &from, e).await),
        };
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("ask{}{}{}{}", s.sub, id, b.question, now))[..16]);
    app.db.job_start(&job, "ask", Some(&s.sub), now).await.map_err(dbe)?;
    let (a, jid, sub, question) = (app.clone(), job.clone(), s.sub.clone(), b.question.clone());
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let step = move |st: &str| {
            let (db, j, st) = (db.clone(), j2.clone(), st.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &st, crate::now()).await;
            });
        };
        let res = pipeline::ask(&a, &r.data, &question, &lang_name, &pay, &step).await;
        let key = format!("ask:{jid}");
        match res {
            Ok(v) => {
                let _ = a.db.kv_set(&key, &json!({"answer": v, "paidBy": from.label()}), crate::now()).await;
                let _ = a.db.job_end(&jid, None, None, crate::now()).await;
            }
            Err(e) => {
                let ApiError(st, body) = ask_failed(&a, &sub, &from, e).await;
                let msg = body["message"].as_str().unwrap_or("failed").to_string();
                let _ = a.db.kv_set(&key, &json!({"status": st.as_u16(), "error": body}), crate::now()).await;
                let _ = a.db.job_end(&jid, None, Some(&msg), crate::now()).await;
            }
        }
    });
    Ok(Json(json!({"job": job})))
}

/// A question that could not be answered: the allowance it used is given back,
/// and the error says why in a way the page can show.
pub(super) async fn ask_failed(app: &App, sub: &str, from: &From, e: BuildErr) -> ApiError {
    from.give_back(app, sub, "ask", crate::now()).await;
    if from.house() {
        if matches!(e, BuildErr::Llm(LlmErr::Funds)) {
            return err(StatusCode::SERVICE_UNAVAILABLE, "house", "the included allowance is paused right now; try again later");
        }
        if matches!(e, BuildErr::Llm(LlmErr::Denied)) {
            return err(StatusCode::SERVICE_UNAVAILABLE, "housekey", "the site's model key was refused; the server log says why");
        }
    }
    build_err(app, e)
}


pub(crate) async fn job(State(app): St, Path(id): Path<String>) -> R<Json<Value>> {
    let mut j = app.db.job(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such job"))?;
    // A question asked in the background, of a story or of an agent: its answer, or why it has none.
    if j["status"] != "running"
        && let Some((v, _)) = app.db.kv_get(&format!("ask:{id}")).await.map_err(dbe)?
    {
        j["ask"] = v;
    }
    // A story build: its stages, what it is doing, and whether it was cut off.
    if let Some(b) = app.db.build(&id).await.map_err(dbe)? {
        let v = crate::editorial::builds::view(&b);
        if v["status"] == "stopped" && j["status"] == "running" {
            j["status"] = json!("stopped");
            j["error"] = json!("stopped: the server running it went away; resume it");
        }
        j["build"] = v;
    }
    Ok(Json(j))
}

/// Builds not finished: the reader's own, or every one for an admin.
pub(super) async fn open_builds(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let list = match admin_of(&app, &h).await {
        Ok(_) => app.db.open_builds(None, 30).await.map_err(dbe)?,
        Err(_) => {
            let (s, _) = member(&app, &h).await?;
            app.db.open_builds(Some(&s.sub), 10).await.map_err(dbe)?
        }
    };
    let views: Vec<Value> = list.iter().map(crate::editorial::builds::view).filter(|v| v["status"] != "running").collect();
    let running: Vec<Value> = list.iter().map(crate::editorial::builds::view).filter(|v| v["status"] == "running").collect();
    Ok(Json(json!({"open": views, "running": running})))
}

/// Resume a build that failed or was cut off, from its first unfinished stage.
/// A reader resumes their own (paid as when they started it); an admin any.
pub(super) async fn resume_build(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let admin = admin_of(&app, &h).await.ok();
    let s = match &admin {
        Some(s) => s.clone(),
        None => member(&app, &h).await?.0,
    };
    let b = app.db.build(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such build"))?;
    let mine = b.subject.as_deref() == Some(s.sub.as_str());
    if !mine && admin.is_none() {
        return Err(err(StatusCode::FORBIDDEN, "forbidden", "not your build"));
    }
    let v = crate::editorial::builds::view(&b);
    if v["resumable"] != true {
        return Err(err(StatusCode::CONFLICT, "busy", "this build is still running, or it is done"));
    }
    if !app.allow(&format!("resume:{id}"), 1, 30) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "it was just resumed"));
    }
    // A reader's own story is paid as before; the site's builds by the house key.
    let (pay, from) = if b.kind == "discuss" && mine && admin.is_none() {
        pay_for(&app, &s, &h, "discuss", app.cfg.allowance_discuss).await?
    } else {
        if !app.llm.house_configured() {
            return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to build with"));
        }
        (Payer::House, From::Credit)
    };
    let now = crate::now();
    app.db.job_restart(&id, now).await.map_err(dbe)?;
    tracing::info!("build {id} ({}) resumed by {} after stage '{}'", b.kind, util::handle(&s.sub), b.stage);
    let a = app.clone();
    let sub = s.sub.clone();
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = b.id.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let label = format!("job {} · resume {} \"{}\"", b.id, b.kind, util::clip(&b.title, 60));
        let r = crate::crawl::polite::why(label, crate::editorial::builds::run(&a, &b, &pay, &progress)).await;
        if b.kind == "discuss" {
            end_build_job(&a, &b.id, &sub, &from, now, r).await;
        } else {
            let _ = match r {
                Ok(crate::editorial::builds::Ended::Story(id)) => a.db.job_end(&b.id, Some(&id), None, crate::now()).await,
                Ok(crate::editorial::builds::Ended::Kept(id, msg)) => a.db.job_end(&b.id, Some(&id), Some(&msg), crate::now()).await,
                Err(e) => a.db.job_end(&b.id, None, Some(&e.to_string()), crate::now()).await,
            };
        }
    });
    Ok(Json(json!({"job": id})))
}

