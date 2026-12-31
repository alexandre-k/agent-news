//! Discuss: readers bring a story link or keywords; it is built once and shown to everyone.

use super::stories::summary;
use super::{ApiError, App, From, R, St, bill_err, client_ip, dbe, discuss_member, err, pay_for};
use crate::auth::billing::BillErr;
use crate::editorial::pipeline::{BuildErr, Seed};
use crate::editorial::translate;
use crate::llm::LlmErr;
use crate::util;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

// ── Discuss: readers bring a story; it is built once and shown to everyone ─────

#[derive(Deserialize)]
pub(crate) struct FindB {
    input: String,
}

/// The search as a GET: it only reads, so callers and checks see it as a read.
pub(crate) async fn discuss_find_get(state: St, h: HeaderMap, Query(b): Query<FindB>) -> R<Json<Value>> {
    discuss_find(state, h, Json(b)).await
}

pub(crate) async fn discuss_find(State(app): St, h: HeaderMap, Json(b): Json<FindB>) -> R<Json<Value>> {
    let s = discuss_member(&app, &h).await?;
    // Searches cost no model, but every one asks the news and web backends: 100 in
    // ten minutes is far more than a person (and their assistant's agents) needs.
    // Past it, `retry` says when the window starts again, so the page can try then.
    // The shared members count per address, so one visitor can't use up everyone's.
    let key = if crate::auth::access::shared(&s) {
        format!("find:{}:{}", s.sub, client_ip(&app, &h))
    } else {
        format!("find:{}", s.sub)
    };
    if !app.allow(&key, 100, 600) {
        let wait = app.wait_for(&key, 600);
        return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, json!({"error": "busy", "message": format!("too many searches in ten minutes: try again in {wait} s"), "retry": wait})));
    }
    let input = b.input.trim();
    if input.len() < 3 || input.chars().count() > 500 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a link, or a few words"));
    }
    let since = crate::now() - 3 * 86_400;
    if input.starts_with("http://") || input.starts_with("https://") {
        let skey = util::story_key(Some(input), "");
        if let Some(r) = app.db.story_by_skey(&skey, since).await.map_err(dbe)? {
            return Ok(Json(json!({"existing": summary(&r, None), "candidates": []})));
        }
        let p = crate::crawl::polite::why("discuss: open the link given", app.search.page(input, 600)).await.map_err(|e| err(StatusCode::BAD_REQUEST, "fetch", &format!("could not open that link: {e}")))?;
        return Ok(Json(json!({"candidates": [{"title": p.title, "url": p.url, "site": p.site, "about": p.description}]})));
    }
    let (mut hits, mut errors) = crate::crawl::polite::why(format!("discuss: find \"{}\"", util::clip(input, 60)), app.search.news(&crate::crawl::search::Query { q: input.into(), country: None, span: "2w".into(), ..Default::default() }, 8)).await;
    let (web, web_errors) = app.search.web(input, 4).await;
    hits.extend(web);
    errors.extend(web_errors);
    let mut seen = std::collections::HashSet::new();
    let cands: Vec<Value> = hits
        .into_iter()
        .filter(|h| seen.insert(h.url.clone()))
        .take(8)
        .map(|h| json!({"title": h.title, "url": h.url, "site": h.domain(), "about": h.snippet, "country": h.country, "seen": h.seen_at()}))
        .collect();
    // With nothing found, say why (a source that failed, or one that had no match),
    // so an empty list isn't mistaken for a site that doesn't search at all.
    if cands.is_empty() && !errors.is_empty() {
        tracing::info!("discuss find: nothing for {input:?}: {}", errors.join("; "));
        return Ok(Json(json!({"candidates": cands, "query": input, "errors": errors})));
    }
    Ok(Json(json!({"candidates": cands, "query": input})))
}

#[derive(Deserialize)]
pub(crate) struct DiscussB {
    title: String,
    url: Option<String>,
    #[serde(default)]
    query: String,
    #[serde(default)]
    trend: String,
    /// The language to write the story in: the reader's site language.
    #[serde(default)]
    lang: String,
}

pub(crate) async fn discuss(State(app): St, h: HeaderMap, Json(b): Json<DiscussB>) -> R<Json<Value>> {
    let s = discuss_member(&app, &h).await?;
    let title = util::clip(&b.title, 220);
    if title.trim().len() < 3 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "which story?"));
    }
    let url = b.url.filter(|u| crate::crawl::search::public_url(u).is_ok());
    let now = crate::now();
    let skey = util::story_key(url.as_deref(), &title);
    if let Some(r) = app.db.story_by_skey(&skey, now - 3 * 86_400).await.map_err(dbe)? {
        return Ok(Json(json!({"story": r.id})));
    }
    if app.db.running_jobs(&s.sub, now - 900).await.map_err(dbe)? >= 2 {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "two of your stories are still being weighed"));
    }
    let (pay, from) = pay_for(&app, &s, &h, "discuss", app.cfg.allowance_discuss).await?;
    if !from.house()
        && let Some(b) = &app.billing
    {
        // Paying from credit: refuse early when the wallet is empty.
        let v = b.verify(&s.cred).await.map_err(|e| bill_err(&app, e))?;
        if v.balance_micros <= 0 {
            return Err(bill_err(&app, BillErr::Funds { balance_micros: v.balance_micros }));
        }
    }
    let job = format!("j-{}", &util::hash(&format!("{}{}{}", s.sub, now, title))[..16]);
    app.db.job_start(&job, "discuss", Some(&s.sub), now).await.map_err(dbe)?;
    let a = app.clone();
    let jid = job.clone();
    let sub = s.sub.clone();
    let paid_by = from.label();
    tokio::spawn(async move {
        let context = match &url {
            Some(u) => crate::crawl::polite::why("discuss: the link given", a.search.page(u, 2_500)).await.map(|p| format!("{} {}", p.description, p.text)).unwrap_or_default(),
            None => String::new(),
        };
        let lang = if translate::lang_name(&b.lang).is_some() { b.lang.clone() } else { a.cfg.site_lang.clone() };
        let seed = Seed { title: title.clone(), url: url.clone(), query: b.query, topic: String::new(), trend: b.trend, link_title: title.clone(), link_text: context.clone(), context, lang, ..Default::default() };
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let db = db.clone();
            let j = j2.clone();
            let step = step.to_string();
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let id = format!("d-{}-{}", util::day(now), &util::hash(&skey)[..8]);
        let row = crate::editorial::builds::new_row(&jid, "discuss", Some(&sub), &seed, json!({"id": id, "skey": skey}));
        let r = crate::crawl::polite::why(format!("job {jid} · discuss \"{}\"", util::clip(&title, 60)), crate::editorial::builds::run(&a, &row, &pay, &progress)).await;
        end_build_job(&a, &jid, &sub, &from, now, r).await;
    });
    Ok(Json(json!({"job": job, "paidBy": paid_by})))
}

/// End a reader's build job: the story, or a code the page explains (and the
/// allowance back when the build failed).
pub(super) async fn end_build_job(a: &App, jid: &str, sub: &str, from: &From, started: i64, r: Result<crate::editorial::builds::Ended, BuildErr>) {
    let _ = match r {
        Ok(crate::editorial::builds::Ended::Story(id)) | Ok(crate::editorial::builds::Ended::Kept(id, _)) => a.db.job_end(jid, Some(&id), None, crate::now()).await,
        Err(e) => {
            from.give_back(a, sub, "discuss", started).await;
            let code = match &e {
                BuildErr::Llm(LlmErr::Funds) if from.house() => "house",
                BuildErr::Llm(LlmErr::Funds) => "funds",
                // The site's own key was refused, not the member's: say so.
                BuildErr::Llm(LlmErr::Denied) if from.house() => "housekey",
                BuildErr::Llm(LlmErr::Denied) => "scope",
                BuildErr::NoSources => "nosources",
                _ => "failed",
            };
            tracing::error!("discuss {jid}: {e}");
            a.db.job_end(jid, None, Some(code), crate::now()).await
        }
    };
}

