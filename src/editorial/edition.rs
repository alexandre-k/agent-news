//! The automatic front page. Every EDITION_INTERVAL_MIN one pod (Postgres advisory
//! lock) reads the FEEDS it starts from, refreshes the trends, collects the day's
//! top coverage for each built-in topic (skipped with FEED_MODE=only), lets an
//! editor model pick EDITION_SIZE distinct stories, and builds each one with the
//! house key: weighed against independent and rival-country reporting, claim by
//! claim. Older editions stay readable until retention removes them.
//!
//! Nobody has to restart it: while no model answers, the build waits and goes on with
//! the story it was at; after a restart it goes on from its plan (kv "edition_plan").

use crate::http::App;
use crate::llm::Payer;
use crate::editorial::pipeline::{BuildErr, Seed, TOPICS};
use crate::crawl::search::Query;
use crate::util;
use serde_json::{Value, json};
use std::time::Duration;

const LOCK: i64 = 724_118_102;

/// One OR group per topic: any of the words, within the last day. A plain AND of
/// four or five words over one day often matches nothing in GDELT.
fn topic_query(t: &str) -> &'static str {
    match t {
        "world" => "(summit OR ceasefire OR diplomacy OR minister)",
        "politics" => "(election OR parliament OR government OR president)",
        "economy" => "(inflation OR tariffs OR economy OR \"central bank\")",
        "security" => "(military OR defense OR attack OR sanctions)",
        "tech" => "(technology OR semiconductor OR software OR \"artificial intelligence\")",
        "science" => "(scientists OR study OR research OR discovery)",
        "climate" => "(climate OR emissions OR heatwave OR wildfire)",
        "health" => "(health OR outbreak OR vaccine OR hospital)",
        "society" => "(protest OR court OR rights OR migration)",
        "crypto" => "(bitcoin OR crypto OR stablecoin OR blockchain)",
        _ => "news",
    }
}

/// The words of a topic's OR group: `"central bank"` stays one phrase.
fn topic_terms(t: &str) -> Vec<&'static str> {
    topic_query(t).trim_matches(|c| c == '(' || c == ')').split(" OR ").map(str::trim).filter(|w| !w.is_empty()).collect()
}

/// One OR group with the words of several topics.
fn combined_query(topics: &[&str]) -> String {
    if topics.len() == 1 {
        return topic_query(topics[0]).to_string();
    }
    let words: Vec<&str> = topics.iter().flat_map(|t| topic_terms(t)).collect();
    format!("({})", words.join(" OR "))
}

/// The first topic of `group` whose words the title holds, else none.
fn topic_of(title: &str, group: &[&str]) -> &'static str {
    let t = title.to_lowercase();
    for topic in group {
        for w in topic_terms(topic) {
            let w = w.trim_matches('"').to_lowercase();
            if t.split(|c: char| !c.is_alphanumeric()).any(|x| x == w) || (w.contains(' ') && t.contains(&w)) {
                return topic_query_name(topic);
            }
        }
    }
    if group.len() == 1 { topic_query_name(group[0]) } else { "" }
}

fn topic_query_name(t: &str) -> &'static str {
    TOPICS.iter().find(|x| **x == t).copied().unwrap_or("")
}

/// How long the editor model may take to pick stories, each time it is asked.
const EDITOR_WAIT: Duration = Duration::from_secs(90);

/// How often the editor model is asked before stories are picked without it.
const EDITOR_ASKS: u32 = 2;

/// While no model answers: how long to wait before asking again, and how long a build
/// waits in all before it ends with the stories it has.
const OUTAGE_WAIT: i64 = 10 * 60;
const OUTAGE_MAX: i64 = 3 * 3_600;

/// A story at which the build was cut off this often is passed over: it may be the cause.
const CUT_OFF_MAX: u32 = 2;

/// What `run_once` answers while another process builds the front page.
pub const BUSY: &str = "another edition is running";

/// A build's plan, kept in kv "edition_plan" from the moment its stories are picked until
/// it ends, so that a build cut off by a restart goes on where it was.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Plan {
    started: i64,
    /// The editor's picks, each with the candidate it is based on ("from").
    picks: Vec<Value>,
    /// The pick it is at, and how often it was cut off there.
    at: usize,
    cut_off: u32,
    /// The stories ready, and the edition they are shown in.
    ids: Vec<String>,
    edition: Option<i64>,
    /// The front page before this one: its stories fill the places not ready yet.
    previous: Vec<String>,
    /// Seconds spent waiting for a model to answer.
    waited: i64,
}

impl Plan {
    /// The plan of a build that was cut off, unless a new front page is due anyway.
    async fn open(app: &App) -> Option<Plan> {
        let (v, _) = app.db.kv_get("edition_plan").await.ok()??;
        let p: Plan = serde_json::from_value(v).ok()?;
        p.fresh(crate::now(), interval(app)).then_some(p)
    }

    fn fresh(&self, now: i64, every: i64) -> bool {
        !self.picks.is_empty() && now - self.started < every
    }

    async fn save(&self, app: &App) {
        if let Err(e) = app.db.kv_set("edition_plan", &json!(self), crate::now()).await {
            tracing::warn!("edition: could not save the plan: {e}");
        }
    }

    /// Go on from where it was cut off: past the story, if that happened there too often.
    fn resume(&mut self) {
        self.cut_off += 1;
        if self.cut_off > CUT_OFF_MAX {
            self.next();
        }
    }

    fn next(&mut self) {
        self.at += 1;
        self.cut_off = 0;
    }

    /// No model answers: how long to wait before asking again, None once it waited enough.
    fn wait(&mut self) -> Option<Duration> {
        if self.waited >= OUTAGE_MAX {
            return None;
        }
        self.waited += OUTAGE_WAIT;
        Some(Duration::from_secs(OUTAGE_WAIT as u64))
    }
}

/// Seconds between two front pages.
fn interval(app: &App) -> i64 {
    app.cfg.edition_interval_min.max(30) as i64 * 60
}

/// Stories picked for each one wanted: a pick whose articles can't be read is passed over.
const SPARE: usize = 2;

/// How far back a story still counts as already told, in seconds.
const TOLD: i64 = 36 * 3_600;

/// The front page's and sections' stories of late, not readers' own: (id, headline, created), newest first.
async fn told(app: &App, now: i64) -> Vec<(String, String, i64)> {
    let ids: Vec<String> = app.db.live_story_ids().await.unwrap_or_default().into_iter().take(60).collect();
    let rows = app.db.stories_by_ids(&ids).await.unwrap_or_default();
    rows.into_iter()
        .filter(|r| r.kind == "edition" && r.created >= now - TOLD)
        .map(|r| (r.id, r.data["title"].as_str().unwrap_or("").to_string(), r.created))
        .filter(|(_, t, _)| !t.is_empty())
        .collect()
}

/// What the editor is told about them, "" when there are none.
fn told_note(told: &[(String, String, i64)]) -> String {
    if told.is_empty() {
        return String::new();
    }
    let list: String = told.iter().take(30).map(|(_, t, _)| format!("- {}\n", util::clip(t, 160))).collect();
    format!(
        "Stories already on the site, whatever the words of a new headline. Pick the same event again only when something new has \
         happened since, and say what is new in the title:\n{list}\nCandidates:\n"
    )
}

/// A story of the last 18 hours under nearly the same headline: it is shown again, not written twice.
fn told_already<'a>(told: &'a [(String, String, i64)], title: &str, now: i64) -> Option<&'a str> {
    told.iter().find(|(_, t, at)| *at >= now - 18 * 3_600 && crate::crawl::direct::same_headline(t, title)).map(|(id, _, _)| id.as_str())
}

/// Where a candidate came from: the outlet's own headline and site, and, for a trend, the
/// other articles behind it. Posts on social networks are left out: they are no report.
fn started_from(item: &Value) -> Seed {
    let text = |v: &Value| v.as_str().unwrap_or("").trim().to_string();
    let Some(signals) = item["signals"].as_array() else {
        return Seed {
            url: Some(text(&item["url"])).filter(|u| u.starts_with("http") && !u.contains("trends.google.")),
            link_title: text(&item["title"]),
            link_site: text(&item["site"]),
            ..Default::default()
        };
    };
    let mut pages = signals.iter().filter_map(|s| {
        let url = text(&s["url"]);
        // Google Trends gives the words searched for, not a headline: the page has its own.
        let title = if text(&s["source"]).starts_with("Google Trends") { String::new() } else { text(&s["title"]) };
        (url.starts_with("http") && !url.contains("trends.google.") && !crate::http::stories::social_url(&url)).then_some(crate::editorial::pipeline::Link { title, url })
    });
    match pages.next() {
        Some(first) => Seed { url: Some(first.url), link_title: first.title, also: pages.collect(), ..Default::default() },
        None => Seed { url: signals.first().map(|s| text(&s["url"])).filter(|u| u.starts_with("http") && !u.contains("trends.google.")), ..Default::default() },
    }
}

const EDITOR_SYS: &str = "You are the editor of a balanced international front page. From the candidate items, pick the most \
newsworthy distinct stories of the day: spread across topics and world regions, rotate countries of origin so no single country \
(such as the US) dominates the front page, no duplicates, no gossip, sport results or adverts, the strongest first, \
favouring stories with something to explain: a cause to trace, a choice to weigh, or countries or camps that disagree. Return JSON only: {\"picks\": [{\"title\": \"neutral English headline\", \
\"query\": \"3 to 6 English keywords\", \"topic\": \"world|politics|economy|security|tech|science|climate|health|society|crypto\", \
\"country\": \"origin country in English, or empty\", \"trend\": \"the trend slug it belongs to, or empty\", \"item\": candidate number it is based on}]}";

pub async fn run_once(app: &App) -> Result<Value, String> {
    use tracing::Instrument as _;
    let Some(lock) = app.db.try_lock(LOCK).await? else {
        return Err(BUSY.into());
    };
    let started = std::time::Instant::now();
    let span = tracing::info_span!(
        "edition.run",
        agent.side = "server",
        agent.name = "lastminutus",
        agent.module = "edition",
        agent.role = "edition_builder",
    );
    let r = crate::editorial::runs::scope(app, "edition", async {
        crate::editorial::runs::open();
        let plan = Plan::open(app).await;
        let run = match &plan {
            Some(_) => Run::again(app.db.kv_get("edition_status").await?.map(|(v, _)| v)),
            None => Run::new(),
        };
        run.set(app, "start", json!({})).await;
        let r = run_locked(app, &run, plan).await;
        if let Err(e) = &r {
            run.set(app, "failed", json!({"error": util::clip(e, 300)})).await;
        }
        r
    })
    .instrument(span)
    .await;
    crate::telemetry::record_edition_run(if r.is_ok() { "ok" } else { "error" }, started.elapsed().as_secs_f64());
    crate::storage::Db::unlock(lock, LOCK).await;
    r
}

/// The build's progress, kept in kv "edition_status" for the site and printed
/// to the log (so `agent-news edition` and `kubectl logs` show each step).
#[derive(Clone)]
struct Run(std::sync::Arc<std::sync::Mutex<Value>>);

impl Run {
    fn new() -> Self {
        let now = crate::now();
        Run(std::sync::Arc::new(std::sync::Mutex::new(json!({
            "step": "start", "started": now, "at": now, "detail": {}, "built": 0, "reused": 0, "failed": [], "problems": [],
        }))))
    }

    /// The progress of a build that goes on after it was cut off: its counts so far.
    fn again(saved: Option<Value>) -> Self {
        let run = Run::new();
        if let Some(old) = saved {
            run.update(|v| {
                for k in ["started", "built", "reused", "failed", "problems"] {
                    if !old[k].is_null() {
                        v[k] = old[k].clone();
                    }
                }
            });
        }
        run
    }

    fn update(&self, f: impl FnOnce(&mut Value)) -> Value {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g);
        g["at"] = json!(crate::now());
        g.clone()
    }

    async fn save(app: &App, v: &Value) {
        let _ = app.db.kv_set("edition_status", v, crate::now()).await;
    }

    async fn set(&self, app: &App, step: &str, detail: Value) {
        let v = self.update(|v| {
            v["step"] = json!(step);
            v["detail"] = detail.clone();
            v["phase"] = Value::Null;
        });
        let d = match &detail {
            Value::Object(m) if !m.is_empty() => format!(" {detail}"),
            _ => String::new(),
        };
        tracing::info!("edition: {step}{d}");
        if step != "failed" {
            crate::editorial::runs::step("stage", true, json!({"stage": step, "detail": detail}));
        }
        Self::save(app, &v).await;
    }

    /// Something that went wrong but didn't stop the build, such as a source
    /// that failed. Kept to the last 12.
    fn problem(&self, what: String) {
        tracing::info!("edition: {what}");
        crate::editorial::runs::step("problem", false, json!({"error": what}));
        self.update(|v| {
            if let Some(a) = v["problems"].as_array_mut() {
                a.push(json!(util::clip(&what, 240)));
                let n = a.len();
                if n > 12 {
                    a.drain(..n - 12);
                }
            }
        });
    }
}

async fn run_locked(app: &App, run: &Run, open: Option<Plan>) -> Result<Value, String> {
    if !app.llm.house_configured() {
        return Err("NEWS_HOUSE_KEY is not set: the automatic edition needs a funded house key".into());
    }
    let plan = match open {
        Some(mut p) => {
            p.resume();
            tracing::info!("edition: going on with the build that was cut off, at pick {} of {}", p.at + 1, p.picks.len());
            p
        }
        None => choose(app, run).await?,
    };
    let r = build(app, run, plan).await;
    // A build that ended, well or not, is not gone on with.
    if let Err(e) = app.db.kv_del("edition_plan").await {
        tracing::warn!("edition: could not clear the plan: {e}");
    }
    r
}

/// Collect the day's candidates and have the editor model pick the stories.
async fn choose(app: &App, run: &Run) -> Result<Plan, String> {
    // Candidates: the chosen feeds first, then (unless FEED_MODE=only) trends
    // and the day's coverage per built-in topic.
    let mut cands: Vec<Value> = vec![];
    if !app.cfg.feeds.is_empty() {
        run.set(app, "feeds", json!({"feeds": app.cfg.feeds.len()})).await;
        cands.extend(feed_candidates(app).await);
    }
    let only = app.cfg.feed_mode == "only" && !app.cfg.feeds.is_empty();
    run.set(app, "trends", json!({})).await;
    let trends = if app.cfg.trends_enabled {
        match crate::crawl::polite::why("edition", crate::crawl::trends::refresh(app)).await {
            Ok(v) => v,
            Err(e) => {
                run.problem(format!("trends: {e}"));
                app.db.kv_get("trends").await?.map(|(v, _)| v).unwrap_or(json!({"trends": []}))
            }
        }
    } else {
        json!({"trends": []})
    };
    let from_feeds = cands.len();
    if !only {
        run.set(app, "candidates", json!({})).await;
        for t in trends["trends"].as_array().into_iter().flatten() {
            cands.push(json!({"title": t["name"], "about": t["summary"], "query": t["query"], "topic": t["topic"], "trend": t["slug"],
                              "url": t["signals"][0]["url"], "signals": t["signals"]}));
        }
        // Topics are searched a few at a time (the admin page's "topics per
        // search"), their words joined with OR, so Google News is asked twice
        // instead of ten times. Each result goes to the topic whose words its
        // title holds.
        let per = app.search.polite.settings().topics_per_search.max(1) as usize;
        let chunks: Vec<&[&str]> = TOPICS.chunks(per).collect();
        let rr_countries = crate::crawl::index::next_origin_countries(&app.db, chunks.len()).await;
        for (group, rr_country) in chunks.into_iter().zip(rr_countries) {
            let q = combined_query(group);
            let label = format!("edition: topics {} ({rr_country})", group.join(", "));
            let (mut hits, errors) = crate::crawl::polite::why(
                label.clone(),
                app.search.news(&Query { q: q.clone(), country: Some(rr_country.clone()), span: "1d".into(), ..Default::default() }, 6 * group.len()),
            )
            .await;
            let mut used_country = rr_country.clone();
            if hits.is_empty() {
                let (fallback_hits, fallback_errors) = crate::crawl::polite::why(
                    format!("edition: topics {} (global fallback)", group.join(", ")),
                    app.search.news(&Query { q, country: None, span: "1d".into(), ..Default::default() }, 6 * group.len()),
                )
                .await;
                hits = fallback_hits;
                used_country.clear();
                if hits.is_empty() {
                    let all_err = if fallback_errors.is_empty() { errors } else { fallback_errors };
                    run.problem(format!("no coverage for {}: {}", group.join(", "), if all_err.is_empty() { "nothing found".into() } else { all_err.join("; ") }));
                }
            }
            for h in hits {
                let topic = topic_of(&h.title, group);
                let country = if h.country.is_empty() { used_country.clone() } else { h.country.clone() };
                cands.push(json!({"title": h.title, "about": format!("{} ({})", h.domain(), country), "country": country, "query": "", "topic": topic, "trend": "", "url": h.url, "site": h.domain()}));
            }
        }
        // What the press in each search language leads with today, rotating countries
        // for languages with multiple editions (en, es, fr, de, pt, zh, ar).
        run.set(app, "languages", json!({"found": cands.len()})).await;
        let langs: Vec<String> = app.search.langs();
        let mut lang_editions = Vec::with_capacity(langs.len());
        for l in &langs {
            let ed = crate::crawl::index::next_edition_for_lang(&app.db, l).await.unwrap_or_else(|| "US:en".into());
            lang_editions.push((l.clone(), ed));
        }
        let tops = lang_editions.into_iter().map(|(l, ed)| async move {
            let ed_country = crate::crawl::index::country_of_edition(&ed);
            (l, ed_country, crate::crawl::polite::why(format!("edition: top stories in {ed}"), app.search.googlenews_top(&ed, 4)).await)
        });
        for (l, ed_country, r) in futures_util::future::join_all(tops).await {
            match r {
                Ok(hits) => {
                    for h in hits {
                        let country = if h.country.is_empty() { ed_country.clone() } else { h.country.clone() };
                        cands.push(json!({"title": h.title, "about": format!("{} ({}, top story in {l})", h.domain(), country), "country": country, "query": "", "topic": "", "trend": "", "url": h.url, "site": h.domain()}));
                    }
                }
                Err(e) => run.problem(format!("Google News {l}: {e}")),
            }
        }
        if let Ok(sw) = crate::crawl::polite::why("edition: Kagi Small Web", crate::crawl::feeds::fetch(app, crate::crawl::trends::KAGI_SMALLWEB_FEED)).await {
            for it in sw["items"].as_array().into_iter().flatten().take(6) {
                let title = it["title"].as_str().unwrap_or("").trim();
                let url = it["url"].as_str().unwrap_or("").trim();
                if !title.is_empty() && url.starts_with("http") {
                    let dom = crate::crawl::search::domain(url);
                    let country = crate::crawl::index::country_of_host(&dom);
                    cands.push(json!({"title": title, "about": format!("{dom} (Kagi Small Web)"), "country": country, "query": "", "topic": "", "trend": "", "url": url}));
                }
            }
        }
    }
    if cands.is_empty() {
        return Err("no candidates: search and trend sources all failed".into());
    }
    run.set(app, "picking", json!({"candidates": cands.len()})).await;
    let listing: String = cands
        .iter()
        .enumerate()
        .map(|(i, c)| format!("[{}] ({}) {}{} — {} {}\n", i + 1, c["topic"].as_str().unwrap_or(""),
                              if c["feed"].is_string() { "[feed] " } else { "" }, c["title"].as_str().unwrap_or(""),
                              c["about"].as_str().unwrap_or(""), c["trend"].as_str().filter(|t| !t.is_empty()).map(|t| format!("[trend {t}]")).unwrap_or_default()))
        .collect();
    let told = told(app, crate::now()).await;
    let ask = format!(
        "Pick {} stories.{}\n{}{listing}",
        app.cfg.edition_size * SPARE,
        if from_feeds == 0 || only {
            String::new()
        } else {
            format!(" Items marked [feed] come from the feeds this edition starts from: base about {} picks on them.", (app.cfg.edition_size * SPARE).div_ceil(2))
        },
        told_note(&told)
    );
    let mut plan = Plan { started: crate::now(), previous: app.db.latest_edition().await?.map(|(_, _, ids)| ids).unwrap_or_default(), ..Default::default() };
    // If the editor model fails each time, pick by hand: feed items first, then one
    // candidate per topic in turns, so the front page still gets built.
    let mut asked = 0;
    let picks = loop {
        let why = match tokio::time::timeout(EDITOR_WAIT, app.llm.json(&Payer::House, &app.cfg.model_fast, EDITOR_SYS, &ask, 4_000)).await {
            Ok(Ok(v)) if v["picks"].as_array().is_some_and(|a| !a.is_empty()) => break v["picks"].as_array().cloned().unwrap_or_default(),
            Ok(Ok(_)) => "no picks".to_string(),
            Ok(Err(e)) => e.to_string(),
            Err(_) => format!("no answer in {} s", EDITOR_WAIT.as_secs()),
        };
        if crate::llm::away(&why)
            && let Some(pause) = plan.wait()
        {
            wait(run, app, &why, pause).await;
            continue;
        }
        asked += 1;
        if asked < EDITOR_ASKS {
            run.problem(format!("editor model failed ({why}); asking it again"));
            continue;
        }
        run.problem(format!("editor model failed ({why}); picking stories without it"));
        break fallback_picks(&cands, app.cfg.edition_size * SPARE);
    };
    plan.picks = with_candidates(picks, &cands, app.cfg.edition_size * SPARE);
    plan.save(app).await;
    Ok(plan)
}

/// The first `n` picks, each with the candidate it is based on.
fn with_candidates(picks: Vec<Value>, cands: &[Value], n: usize) -> Vec<Value> {
    let mut picks: Vec<Value> = picks.into_iter().filter(Value::is_object).take(n).collect();
    for p in &mut picks {
        let from = p["item"].as_u64().and_then(|n| cands.get((n as usize).checked_sub(1)?)).cloned();
        p["from"] = from.unwrap_or(Value::Null);
    }
    picks
}

/// No model answers just now: say so in the build's status, and wait.
async fn wait(run: &Run, app: &App, why: &str, pause: Duration) {
    run.problem(format!("no model answers ({}); asking again in {} minutes", util::clip(why, 120), pause.as_secs() / 60));
    let v = run.update(|v| v["phase"] = json!("wait"));
    Run::save(app, &v).await;
    tokio::time::sleep(pause).await;
}

/// Build the plan's stories one after the other, from the one it is at.
async fn build(app: &App, run: &Run, mut plan: Plan) -> Result<Value, String> {
    let now = plan.started;
    let told = told(app, now).await;
    // Each story goes on the front page as soon as it is ready, ahead of the
    // previous edition's, which fill the rest until this build ends.
    let label = util::day(now);
    let previous = plan.previous.clone();
    let size = app.cfg.edition_size;
    let publish = |ids: Vec<String>, edition_id: Option<i64>| {
        let previous = &previous;
        let label = &label;
        async move {
            let mut shown = ids.clone();
            for p in previous {
                if shown.len() >= size.max(ids.len()) {
                    break;
                }
                if !shown.contains(p) {
                    shown.push(p.clone());
                }
            }
            match edition_id {
                Some(id) => app.db.set_edition_ids(id, &shown).await.map(|_| id),
                None => app.db.add_edition(label, &shown, crate::now()).await,
            }
        }
    };
    let total = size.min(plan.picks.len());
    for i in plan.at..plan.picks.len() {
        // Spare picks are only for those that could not be written.
        if plan.ids.len() >= size {
            break;
        }
        if i > plan.at {
            plan.next();
        }
        plan.save(app).await;
        let p = plan.picks[i].clone();
        let item = p["from"].clone();
        let title = p["title"].as_str().or(item["title"].as_str()).unwrap_or("").to_string();
        if title.is_empty() {
            continue;
        }
        let seed = Seed {
            title: title.clone(),
            query: p["query"].as_str().or(item["query"].as_str()).unwrap_or("").to_string(),
            topic: p["topic"].as_str().unwrap_or("world").to_string(),
            trend: p["trend"].as_str().or(item["trend"].as_str()).unwrap_or("").to_string(),
            context: item["about"].as_str().unwrap_or("").to_string(),
            lang: app.cfg.site_lang.clone(),
            origin_country: p["country"].as_str().or(item["country"].as_str()).unwrap_or("").to_string(),
            min_read: app.cfg.min_read,
            ..started_from(&item)
        };
        // A feed article is keyed by its address, like a reader's link, so the
        // feed page can show that it has been weighed.
        let skey = match item["feed"].is_string() {
            true => util::story_key(item["url"].as_str(), ""),
            false => util::story_key(None, &title),
        };
        // Same story built in the last 18 hours: reuse it rather than pay again.
        if let Some(old) = app.db.story_by_skey(&skey, now - 18 * 3_600).await? {
            if !plan.ids.contains(&old.id) {
                plan.ids.push(old.id);
                plan.edition = Some(publish(plan.ids.clone(), plan.edition).await?);
            }
            run.update(|v| v["reused"] = json!(v["reused"].as_u64().unwrap_or(0) + 1));
            continue;
        }
        if let Some(id) = told_already(&told, &title, now) {
            if !plan.ids.iter().any(|i| i == id) {
                plan.ids.push(id.to_string());
                plan.edition = Some(publish(plan.ids.clone(), plan.edition).await?);
            }
            run.update(|v| v["reused"] = json!(v["reused"].as_u64().unwrap_or(0) + 1));
            continue;
        }
        run.set(app, "building", json!({"n": plan.ids.len() + 1, "of": total, "title": title})).await;
        let progress = |phase: &str| {
            tracing::info!("edition:   {phase}");
            let v = run.update(|v| v["phase"] = json!(phase));
            let app = app.clone();
            tokio::spawn(async move { Run::save(&app, &v).await });
        };
        let bid = format!("b-{}", &util::hash(&format!("edition{skey}{now}"))[..16]);
        let row = crate::editorial::builds::new_row(&bid, "edition", None, &seed, json!({"skey": skey, "trend": seed.trend}));
        let label = format!("edition: story {} of {total} \"{}\"", plan.ids.len() + 1, util::clip(&title, 60));
        // While no model answers, the same build is tried again: it goes on from its last
        // finished stage, so nothing is searched or paid for twice.
        let ended = loop {
            match crate::crawl::polite::why(label.clone(), crate::editorial::builds::run(app, &row, &Payer::House, &progress)).await {
                Err(BuildErr::Llm(e)) if crate::llm::away(&e.to_string()) => match plan.wait() {
                    Some(pause) => {
                        plan.save(app).await;
                        wait(run, app, &e.to_string(), pause).await;
                    }
                    None => break Err(BuildErr::Llm(e)),
                },
                r => break r,
            }
        };
        match ended {
            Ok(crate::editorial::builds::Ended::Story(id)) | Ok(crate::editorial::builds::Ended::Kept(id, _)) => {
                plan.ids.push(id);
                plan.edition = Some(publish(plan.ids.clone(), plan.edition).await?);
                let v = run.update(|v| v["built"] = json!(v["built"].as_u64().unwrap_or(0) + 1));
                Run::save(app, &v).await;
            }
            Err(e) => {
                tracing::error!("edition: '{title}' failed: {e}");
                run.update(|v| {
                    if let Some(a) = v["failed"].as_array_mut() {
                        a.push(json!({"title": title, "error": util::clip(&e.to_string(), 240)}));
                    }
                });
                // Waited long enough: the other picks would fail the same way.
                if matches!(&e, BuildErr::Llm(e) if crate::llm::away(&e.to_string())) {
                    break;
                }
            }
        }
    }
    if plan.ids.is_empty() {
        return Err("no story could be built".into());
    }
    // Done: only this build's stories.
    match plan.edition {
        Some(id) => app.db.set_edition_ids(id, &plan.ids).await?,
        None => {
            app.db.add_edition(&label, &plan.ids, now).await?;
        }
    }
    run.set(app, "done", json!({"stories": plan.ids.len()})).await;
    Ok(json!({"label": label, "stories": plan.ids}))
}

/// Picks without the editor model: feed items first, then the candidates taken
/// round-robin across origin countries and topics, skipping repeated headlines.
fn fallback_picks(cands: &[Value], n: usize) -> Vec<Value> {
    let mut order: Vec<usize> = (0..cands.len()).filter(|i| cands[*i]["feed"].is_string()).collect();
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (i, c) in cands.iter().enumerate() {
        if c["feed"].is_string() {
            continue;
        }
        let country = c["country"].as_str().unwrap_or("").trim().to_lowercase();
        let topic = c["topic"].as_str().filter(|t| !t.is_empty()).unwrap_or("world");
        let bucket = if country.is_empty() { format!("topic:{topic}") } else { format!("country:{country}") };
        match groups.iter_mut().find(|(b, _)| *b == bucket) {
            Some((_, g)) => g.push(i),
            None => groups.push((bucket, vec![i])),
        }
    }
    let longest = groups.iter().map(|(_, g)| g.len()).max().unwrap_or(0);
    for k in 0..longest {
        for (_, g) in &groups {
            if let Some(i) = g.get(k) {
                order.push(*i);
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for i in order {
        let c = &cands[i];
        let title = c["title"].as_str().unwrap_or("").trim().to_string();
        // Google News adds " - Outlet" to each headline.
        let head = title.rsplit_once(" - ").map(|(h, _)| h).unwrap_or(&title);
        let key: String = head.to_lowercase().split_whitespace().take(6).collect::<Vec<_>>().join(" ");
        if title.is_empty() || !seen.insert(key) {
            continue;
        }
        let topic = c["topic"].as_str().filter(|t| TOPICS.contains(t)).unwrap_or("world");
        let country = c["country"].as_str().unwrap_or("");
        out.push(json!({"title": title, "query": c["query"], "topic": topic, "country": country, "trend": c["trend"], "item": i + 1}));
        if out.len() >= n {
            break;
        }
    }
    out
}

/// Newest items of every FEEDS entry not weighed in the last 30 days.
async fn feed_candidates(app: &App) -> Vec<Value> {
    let per = (40 / app.cfg.feeds.len().max(1)).clamp(3, 12);
    let since = crate::now() - 30 * 86_400;
    let mut out = vec![];
    for f in app.cfg.feeds.iter().take(12) {
        let v = match crate::crawl::polite::why(format!("edition: feed {f}"), crate::crawl::feeds::fetch(app, f)).await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("feed {f}: {e}");
                continue;
            }
        };
        let site = v["title"].as_str().unwrap_or("").to_string();
        for it in v["items"].as_array().into_iter().flatten().take(per) {
            let url = it["url"].as_str().unwrap_or("");
            if let Ok(Some(_)) = app.db.story_by_skey(&util::story_key(Some(url), ""), since).await {
                continue;
            }
            out.push(json!({
                "title": it["title"], "url": url, "query": "", "topic": "", "trend": "", "feed": site,
                "about": format!("{site} {}: {}", it["published"].as_str().unwrap_or(""), util::clip(it["summary"].as_str().unwrap_or(""), 240)),
            }));
        }
    }
    out
}

/// One line for a person following the build: the step, the story and its phase.
/// Fetch today's news for one section (an admin or the repair desk asked, the section
/// being empty or stale): search the last day's coverage of `topic` (the last three days if
/// the day has none), let the editor model pick up to `n` distinct stories, and
/// build each with the house key by the site's method. A story built from the
/// same headline in the last 18 hours is reused, not paid for again. `step`
/// reports progress as "search", "picking", or "{i}/{n} {phase}".
pub async fn fetch_topic(app: &App, topic: &str, n: usize, step: &(dyn Fn(&str) + Send + Sync)) -> Result<Vec<String>, String> {
    let Some(topic) = TOPICS.iter().find(|t| **t == topic).copied() else {
        return Err(format!("no section {topic}"));
    };
    if !app.llm.house_configured() {
        return Err("NEWS_HOUSE_KEY is not set: fetching needs the site's model".into());
    }
    step("search");
    let mut hits = vec![];
    let rr_countries = crate::crawl::index::next_origin_countries(&app.db, 3).await;
    for span in ["1d", "3d"] {
        let mut per_country: Vec<Vec<crate::crawl::search::Hit>> = vec![];
        for c in &rr_countries {
            let (h, errors) = crate::crawl::polite::why(
                format!("section {topic} ({c}): news of the last {span}"),
                app.search.news(&Query { q: topic_query(topic).into(), country: Some(c.clone()), span: span.into(), ..Default::default() }, 10),
            )
            .await;
            if !errors.is_empty() {
                tracing::info!("section {topic} ({c}): {}", errors.join("; "));
            }
            if !h.is_empty() {
                per_country.push(h);
            }
        }
        let max_len = per_country.iter().map(Vec::len).max().unwrap_or(0);
        for k in 0..max_len {
            for g in &per_country {
                if let Some(h) = g.get(k) {
                    hits.push(h.clone());
                }
            }
        }
        if hits.is_empty() {
            let (h, errors) = crate::crawl::polite::why(format!("section {topic}: news of the last {span}"), app.search.news(&Query { q: topic_query(topic).into(), country: None, span: span.into(), ..Default::default() }, 30)).await;
            if !errors.is_empty() {
                tracing::info!("section {topic}: {}", errors.join("; "));
            }
            hits = h;
        }
        if !hits.is_empty() {
            break;
        }
    }
    if hits.is_empty() {
        return Err("no coverage found for this section in the last three days".into());
    }
    let cands: Vec<Value> = hits.iter().take(30).map(|h| json!({"title": h.title, "about": format!("{} ({})", h.domain(), h.country), "country": h.country, "query": "", "topic": topic, "trend": "", "url": h.url, "site": h.domain()})).collect();
    step("picking");
    let listing: String = cands.iter().enumerate().map(|(i, c)| format!("[{}] {} — {}\n", i + 1, c["title"].as_str().unwrap_or(""), c["about"].as_str().unwrap_or(""))).collect();
    let told = told(app, crate::now()).await;
    // The editor model gets 90 seconds; after that, stories are picked without it.
    let asked = tokio::time::timeout(EDITOR_WAIT, app.llm.json(&Payer::House, &app.cfg.model_fast, EDITOR_SYS, &format!("Pick {} stories, all in the {topic} section.\n{}{listing}", n * SPARE, told_note(&told)), 3_000)).await;
    let picks = match asked {
        Ok(Ok(v)) if v["picks"].as_array().is_some_and(|a| !a.is_empty()) => v["picks"].as_array().cloned().unwrap_or_default(),
        other => {
            let why = match other {
                Err(_) => format!("no answer in {} s", EDITOR_WAIT.as_secs()),
                Ok(Err(e)) => e.to_string(),
                Ok(Ok(_)) => "no picks".into(),
            };
            crate::llm::activity::error(&format!("section {topic}: editor model"), &format!("{why}; picked without it"));
            tracing::warn!("section {topic}: editor model failed ({why}); picking without it");
            step("picked");
            fallback_picks(&cands, n * SPARE)
        }
    };
    let now = crate::now();
    let picks: Vec<Value> = picks.into_iter().take(n * SPARE).collect();
    let total = picks.len().min(n);
    let mut ids = vec![];
    let mut failed = vec![];
    for p in &picks {
        if ids.len() >= n {
            break;
        }
        let item = p["item"].as_u64().and_then(|k| cands.get((k as usize).checked_sub(1)?)).cloned().unwrap_or(Value::Null);
        let title = p["title"].as_str().or(item["title"].as_str()).unwrap_or("").to_string();
        if title.is_empty() {
            continue;
        }
        let skey = util::story_key(None, &title);
        if let Some(old) = app.db.story_by_skey(&skey, now - 18 * 3_600).await? {
            ids.push(old.id);
            continue;
        }
        if let Some(id) = told_already(&told, &title, now) {
            if !ids.iter().any(|i| i == id) {
                ids.push(id.to_string());
            }
            continue;
        }
        let seed = Seed {
            title: title.clone(),
            query: p["query"].as_str().unwrap_or("").to_string(),
            topic: topic.to_string(),
            trend: String::new(),
            context: item["about"].as_str().unwrap_or("").to_string(),
            lang: app.cfg.site_lang.clone(),
            origin_country: p["country"].as_str().or(item["country"].as_str()).unwrap_or("").to_string(),
            min_read: app.cfg.min_read,
            ..started_from(&item)
        };
        let progress = |phase: &str| step(&format!("{}/{total} {phase}", ids.len() + 1));
        progress("start");
        let bid = format!("b-{}", &util::hash(&format!("topic{skey}{now}"))[..16]);
        let row = crate::editorial::builds::new_row(&bid, "topic", None, &seed, json!({"skey": skey, "topic": topic}));
        match crate::crawl::polite::why(format!("section {topic}: story {} of {total} \"{}\"", ids.len() + 1, util::clip(&title, 60)), crate::editorial::builds::run(app, &row, &Payer::House, &progress)).await {
            Ok(crate::editorial::builds::Ended::Story(id)) | Ok(crate::editorial::builds::Ended::Kept(id, _)) => ids.push(id),
            Err(e) => {
                tracing::error!("section {topic}: '{title}' failed: {e}");
                failed.push(util::clip(&e.to_string(), 120));
            }
        }
    }
    if ids.is_empty() {
        return Err(format!("no story could be built: {}", failed.join("; ")));
    }
    Ok(ids)
}

pub fn describe(v: &Value) -> String {
    let d = &v["detail"];
    let mut line = match v["step"].as_str().unwrap_or("") {
        "start" => "starting".to_string(),
        "feeds" => "reading the chosen feeds".into(),
        "trends" => "refreshing the trends".into(),
        "candidates" => "searching the day's coverage for each topic".into(),
        "languages" => format!("collecting top stories in each language ({} candidates so far)", d["found"]),
        "picking" => format!("the editor is picking stories from {} candidates", d["candidates"]),
        "building" => format!("story {} of {}: {}", d["n"], d["of"], d["title"].as_str().unwrap_or("")),
        "done" => format!("done: {} stories", d["stories"]),
        "failed" => format!("failed: {}", d["error"].as_str().unwrap_or("")),
        other => other.to_string(),
    };
    if let Some(p) = v["phase"].as_str() {
        line.push_str(&format!(" ({p})"));
    }
    line
}

/// Whether a front page is being built now. A build says where it is every few minutes, also
/// while it waits for a model; one that stopped saying so was cut off.
pub async fn building(app: &App) -> bool {
    app.db.kv_get("edition_status").await.ok().flatten().is_some_and(|(v, _)| {
        !matches!(v["step"].as_str().unwrap_or(""), "" | "done" | "failed") && crate::now() - v["at"].as_i64().unwrap_or(0) < 20 * 60
    })
}

/// `agent-news edition` while another pod or the loop is building one:
/// print its progress until it ends.
pub async fn follow(app: &App) -> Result<Value, String> {
    tracing::info!("an edition is already being built; following it (Ctrl-C stops watching, not the build)");
    let mut last = String::new();
    let mut quiet = 0;
    loop {
        let v = app.db.kv_get("edition_status").await?.map(|(v, _)| v).unwrap_or(json!({}));
        let line = describe(&v);
        if line != last {
            tracing::info!("edition: {line}");
            last = line;
            quiet = 0;
        } else {
            quiet += 1;
        }
        match v["step"].as_str() {
            Some("done") => return Ok(v),
            Some("failed") => return Err(v["detail"]["error"].as_str().unwrap_or("failed").to_string()),
            _ if quiet > 300 => return Err("no progress for 15 minutes".into()),
            _ => tokio::time::sleep(Duration::from_secs(3)).await,
        }
    }
}

/// Background loop: wait until the last edition is EDITION_INTERVAL_MIN old, unless a
/// build was cut off: that one goes on at once.
pub async fn run_loop(app: App) {
    let every = interval(&app);
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        crate::editorial::switch::wait(&app, "front page").await;
        let last = app.db.latest_edition().await.ok().flatten().map(|(t, _, _)| t).unwrap_or(0);
        let due = last + every - crate::now();
        if due > 0 && Plan::open(&app).await.is_none() {
            tokio::time::sleep(Duration::from_secs(due.min(600) as u64)).await;
            continue;
        }
        match run_once(&app).await {
            Ok(v) => tracing::info!("edition: {v}"),
            // Another server is building it, or the one before this has yet to stop.
            Err(e) if e == BUSY => tokio::time::sleep(Duration::from_secs(120)).await,
            Err(e) => {
                tracing::error!("edition: {e}");
                if let Ok(Some((mut v, _))) = app.db.kv_get("edition_status").await
                    && v["step"] == "failed"
                {
                    v["retry"] = json!(crate::now() + 1_800);
                    let _ = app.db.kv_set("edition_status", &v, crate::now()).await;
                }
                tokio::time::sleep(Duration::from_secs(1_800)).await;
            }
        }
    }
}

/// Hourly retention job (see db.rs).
pub async fn retention_loop(app: App) {
    loop {
        let now = crate::now();
        match app
            .db
            .retention(now, app.cfg.archive_grace_days * 86_400, app.cfg.retention_days * 86_400)
            .await
        {
            Ok((a, d)) if a + d > 0 => tracing::info!("retention: archived {a}, deleted {d}"),
            Ok(_) => {}
            Err(e) => tracing::error!("retention: {e}"),
        }
        app.search.polite.prune().await;
        tokio::time::sleep(Duration::from_secs(3_600)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{CUT_OFF_MAX, OUTAGE_MAX, OUTAGE_WAIT, Plan, describe, fallback_picks, told_already, told_note, with_candidates};
    use serde_json::{Value, json};

    #[test]
    fn a_build_cut_off_goes_on_from_its_plan() {
        let cands = [json!({"title": "A", "url": "https://a.example"}), json!({"title": "B"})];
        let picks = with_candidates(vec![json!({"title": "b", "item": 2}), json!("noise"), json!({"title": "own", "item": 9}), json!({"title": "a", "item": 1})], &cands, 2);
        assert_eq!((picks.len(), &picks[0]["from"]["title"], &picks[1]["from"]), (2, &json!("B"), &Value::Null));
        let mut p = Plan { started: 1_000, picks, ids: vec!["s1".into()], edition: Some(7), ..Default::default() };
        // It is read back as it was saved, and is good until the next front page is due.
        p = serde_json::from_value(json!(p)).unwrap();
        assert_eq!((p.ids.len(), p.edition), (1, Some(7)));
        assert!(p.fresh(1_000 + 3_599, 3_600) && !p.fresh(1_000 + 3_600, 3_600) && !Plan::default().fresh(0, 3_600));
        // The same story again, but not for ever: it may be what stops the server.
        for _ in 0..CUT_OFF_MAX {
            p.resume();
            assert_eq!(p.at, 0);
        }
        p.resume();
        assert_eq!((p.at, p.cut_off), (1, 0));
    }

    #[test]
    fn a_build_waits_for_a_model_only_so_long() {
        let mut p = Plan::default();
        let mut waits = 0;
        while p.wait().is_some() {
            waits += 1;
        }
        assert_eq!(waits, OUTAGE_MAX / OUTAGE_WAIT);
        assert!(p.wait().is_none());
    }

    #[test]
    fn topics_combined_with_or() {
        use super::{combined_query, topic_of};
        assert_eq!(combined_query(&["economy"]), "(inflation OR tariffs OR economy OR \"central bank\")");
        let q = combined_query(&["world", "economy"]);
        assert!(q.starts_with("(summit OR ceasefire") && q.contains("OR \"central bank\")"));
        assert_eq!(topic_of("The Central Bank holds rates", &["world", "economy"]), "economy");
        assert_eq!(topic_of("Ceasefire talks resume", &["world", "economy"]), "world");
        assert_eq!(topic_of("Something else", &["world", "economy"]), "");
        assert_eq!(topic_of("Something else", &["crypto"]), "crypto");
    }

    #[test]
    fn picks_without_the_editor() {
        let c = |t: &str, topic: &str| json!({"title": t, "topic": topic, "query": "", "trend": ""});
        let cands = vec![
            c("Election called in Spain", "politics"),
            c("Election called in Spain - El País", "politics"),
            c("Parliament votes on budget", "politics"),
            c("Central bank holds rates", "economy"),
            json!({"title": "From my feed", "topic": "", "feed": "Site", "query": "", "trend": ""}),
        ];
        let p = fallback_picks(&cands, 3);
        let titles: Vec<&str> = p.iter().map(|x| x["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["From my feed", "Election called in Spain", "Central bank holds rates"]);
        assert_eq!(p[0]["topic"], "world");
        assert_eq!(p[2]["item"], 4);
        assert_eq!(fallback_picks(&cands, 9).len(), 4, "the same headline from another outlet is skipped");
    }

    #[test]
    fn a_trend_starts_from_the_articles_behind_it() {
        let s = super::started_from(&json!({"title": "US Strikes Cuba", "about": "A summary.", "signals": [
            {"source": "Bluesky", "title": "a post", "url": "https://bsky.app/profile/x/post/1"},
            {"source": "Mastodon (USA TODAY)", "title": "When talks failed", "url": "https://eu.usatoday.com/story/1"},
            {"source": "Google Trends ES", "title": "casablanca — Miedo (EL PAÍS) https://elpais.com/a…", "url": "https://elpais.com/a.html"}]}));
        assert_eq!((s.url.as_deref(), s.link_title.as_str()), (Some("https://eu.usatoday.com/story/1"), "When talks failed"));
        assert_eq!((s.also.len(), s.also[0].url.as_str(), s.also[0].title.as_str()), (1, "https://elpais.com/a.html", ""));
        // Only posts: the first is still where it starts.
        let s = super::started_from(&json!({"signals": [{"source": "Bluesky", "title": "a post", "url": "https://bsky.app/profile/x/post/1"}]}));
        assert!(s.url.is_some() && s.also.is_empty() && s.link_title.is_empty());
        // A search result: the outlet's headline and site, whatever the editor called the story.
        let s = super::started_from(&json!({"title": "Seguro promulga aumento", "url": "https://news.google.com/rss/articles/x", "site": "observador.pt"}));
        assert_eq!((s.link_title.as_str(), s.link_site.as_str()), ("Seguro promulga aumento", "observador.pt"));
    }

    #[test]
    fn a_story_is_told_once() {
        let now = 1_000_000;
        let told = vec![
            ("a".to_string(), "Russia strikes Kyiv hours before the New Year truce".to_string(), now - 3_600),
            ("b".to_string(), "Gold falls as the dollar climbs again".to_string(), now - 20 * 3_600),
        ];
        assert_eq!(told_already(&told, "Russia strikes Kyiv hours before New Year truce", now), Some("a"));
        assert_eq!(told_already(&told, "Finland buys radar against drones", now), None);
        assert_eq!(told_already(&told, "Gold falls as the dollar climbs again", now), None, "after 18 hours it may be written anew");
        assert!(told_note(&told).contains("- Gold falls as the dollar climbs again\n"));
        assert_eq!(told_note(&[]), "");
    }

    #[test]
    fn picks_interleave_countries() {
        let c = |t: &str, country: &str| json!({"title": t, "topic": "world", "country": country, "query": "", "trend": ""});
        let cands = vec![
            c("US story one", "united states"),
            c("US story two", "united states"),
            c("Japan story one", "japan"),
            c("Brazil story one", "brazil"),
        ];
        let p = fallback_picks(&cands, 3);
        let countries: Vec<&str> = p.iter().map(|x| x["country"].as_str().unwrap()).collect();
        assert_eq!(countries, ["united states", "japan", "brazil"]);
    }

    #[test]
    fn progress_line() {
        let v = json!({"step": "building", "phase": "weigh", "detail": {"n": 2, "of": 8, "title": "Rates"}});
        assert_eq!(describe(&v), "story 2 of 8: Rates (weigh)");
    }
}
