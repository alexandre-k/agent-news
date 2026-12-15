//! The automatic front page. Every EDITION_INTERVAL_MIN one pod (Postgres advisory
//! lock) reads the FEEDS it starts from, refreshes the trends, collects the day's
//! top coverage for each built-in topic (skipped with FEED_MODE=only), lets an
//! editor model pick EDITION_SIZE distinct stories, and builds each one with the
//! house key: weighed against independent and rival-country reporting, claim by
//! claim. Older editions stay readable until retention removes them.

use crate::app::App;
use crate::llm::Payer;
use crate::pipeline::{self, Seed, TOPICS};
use crate::search::Query;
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

const EDITOR_SYS: &str = "You are the editor of a balanced international front page. From the candidate items, pick the most \
newsworthy distinct stories of the day: spread across topics and world regions, no duplicates, no gossip, sport results or adverts, \
favouring stories where countries or camps disagree. Return JSON only: {\"picks\": [{\"title\": \"neutral English headline\", \
\"query\": \"3 to 6 English keywords\", \"topic\": \"world|politics|economy|security|tech|science|climate|health|society|crypto\", \
\"trend\": \"the trend slug it belongs to, or empty\", \"item\": candidate number it is based on}]}";

pub async fn run_once(app: &App) -> Result<Value, String> {
    let Some(lock) = app.db.try_lock(LOCK).await? else {
        return Err("another edition is running".into());
    };
    let r = run_locked(app).await;
    crate::db::Db::unlock(lock, LOCK).await;
    r
}

async fn status(app: &App, step: &str, extra: Value) {
    let _ = app
        .db
        .kv_set("edition_status", &json!({"step": step, "at": crate::now(), "detail": extra}), crate::now())
        .await;
}

async fn run_locked(app: &App) -> Result<Value, String> {
    if !app.llm.house_configured() {
        return Err("NEWS_HOUSE_KEY is not set: the automatic edition needs a funded house key".into());
    }
    // Candidates: the chosen feeds first, then (unless FEED_MODE=only) trends
    // and the day's coverage per built-in topic.
    let mut cands: Vec<Value> = vec![];
    if !app.cfg.feeds.is_empty() {
        status(app, "feeds", json!({})).await;
        cands.extend(feed_candidates(app).await);
    }
    let only = app.cfg.feed_mode == "only" && !app.cfg.feeds.is_empty();
    status(app, "trends", json!({})).await;
    let trends = if app.cfg.trends_enabled {
        match crate::trends::refresh(app).await {
            Ok(v) => v,
            Err(e) => {
                eprintln!("trends: {e}");
                app.db.kv_get("trends").await?.map(|(v, _)| v).unwrap_or(json!({"trends": []}))
            }
        }
    } else {
        json!({"trends": []})
    };
    let from_feeds = cands.len();
    if !only {
        status(app, "candidates", json!({})).await;
        for t in trends["trends"].as_array().into_iter().flatten() {
            cands.push(json!({"title": t["name"], "about": t["summary"], "query": t["query"], "topic": t["topic"], "trend": t["slug"],
                              "url": t["signals"][0]["url"]}));
        }
        for topic in TOPICS {
            let (hits, errors) = app
                .search
                .news(&Query { q: topic_query(topic).into(), country: None, span: "1d".into(), ..Default::default() }, 6)
                .await;
            if hits.is_empty() {
                eprintln!("edition: no coverage for {topic}: {}", errors.join("; "));
            }
            for h in hits {
                cands.push(json!({"title": h.title, "about": format!("{} ({})", h.domain(), h.country), "query": "", "topic": topic, "trend": "", "url": h.url}));
            }
        }
        // What the press in each search language leads with today, and the events
        // the most outlets cover: so the front page is not only English news.
        status(app, "languages", json!({})).await;
        let langs: Vec<String> = app.cfg.search_langs.clone();
        let tops = langs.iter().map(|l| async move {
            let ed = crate::index::edition_for_lang(l).unwrap_or_else(|| "US:en".into());
            (l, app.search.googlenews_top(&ed, 4).await)
        });
        for (l, r) in futures_util::future::join_all(tops).await {
            match r {
                Ok(hits) => {
                    for h in hits {
                        cands.push(json!({"title": h.title, "about": format!("{} ({}, top story in {l})", h.domain(), h.country), "query": "", "topic": "", "trend": "", "url": h.url}));
                    }
                }
                Err(e) => eprintln!("edition: Google News {l}: {e}"),
            }
        }
        match app.search.newsmcp_top(10).await {
            Ok(hits) => {
                for h in hits {
                    cands.push(json!({"title": h.title, "about": format!("{} ({}), widely covered: {}", h.domain(), h.country, crate::util::clip(&h.snippet, 160)), "query": "", "topic": "", "trend": "", "url": h.url}));
                }
            }
            Err(e) => eprintln!("edition: NewsMCP: {e}"),
        }
    }
    if cands.is_empty() {
        return Err("no candidates: search and trend sources all failed".into());
    }
    let listing: String = cands
        .iter()
        .enumerate()
        .map(|(i, c)| format!("[{}] ({}) {}{} — {} {}\n", i + 1, c["topic"].as_str().unwrap_or(""),
                              if c["feed"].is_string() { "[feed] " } else { "" }, c["title"].as_str().unwrap_or(""),
                              c["about"].as_str().unwrap_or(""), c["trend"].as_str().filter(|t| !t.is_empty()).map(|t| format!("[trend {t}]")).unwrap_or_default()))
        .collect();
    let picks = app
        .llm
        .json(
            &Payer::House,
            &app.cfg.model_fast,
            EDITOR_SYS,
            &format!(
                "Pick {} stories.{}\n{listing}",
                app.cfg.edition_size,
                if from_feeds == 0 || only {
                    String::new()
                } else {
                    format!(" Items marked [feed] come from the feeds this edition starts from: base about {} picks on them.", app.cfg.edition_size.div_ceil(2))
                }
            ),
            1_500,
        )
        .await
        .map_err(|e| e.to_string())?;

    let now = crate::now();
    let keep = app.cfg.retention_days * 86_400;
    let mut ids = vec![];
    let picks: Vec<Value> = picks["picks"].as_array().cloned().unwrap_or_default().into_iter().take(app.cfg.edition_size).collect();
    for (i, p) in picks.iter().enumerate() {
        let item = p["item"].as_u64().and_then(|n| cands.get((n as usize).checked_sub(1)?)).cloned().unwrap_or(Value::Null);
        let title = p["title"].as_str().or(item["title"].as_str()).unwrap_or("").to_string();
        if title.is_empty() {
            continue;
        }
        let seed = Seed {
            title: title.clone(),
            url: item["url"].as_str().filter(|u| u.starts_with("http") && !u.contains("trends.google.")).map(String::from),
            query: p["query"].as_str().or(item["query"].as_str()).unwrap_or("").to_string(),
            topic: p["topic"].as_str().unwrap_or("world").to_string(),
            trend: p["trend"].as_str().or(item["trend"].as_str()).unwrap_or("").to_string(),
            context: item["about"].as_str().unwrap_or("").to_string(),
        };
        // A feed article is keyed by its address, like a reader's link, so the
        // feed page can show that it has been weighed.
        let skey = match item["feed"].is_string() {
            true => util::story_key(item["url"].as_str(), ""),
            false => util::story_key(None, &title),
        };
        // Same story built in the last 18 hours: reuse it rather than pay again.
        if let Some(old) = app.db.story_by_skey(&skey, now - 18 * 3_600).await? {
            ids.push(old.id);
            continue;
        }
        status(app, "building", json!({"n": i + 1, "of": picks.len(), "title": title})).await;
        let progress = |_: &str| {};
        match pipeline::build(app, &seed, &Payer::House, &progress).await {
            Ok(story) => {
                let id = format!("{}-{}", util::day(now), util::slug(story["title"].as_str().unwrap_or(&title)));
                let topic = story["topic"].as_str().unwrap_or("world").to_string();
                let t = story["title"].as_str().unwrap_or(&title).to_string();
                let mut story = story;
                story["id"] = json!(id);
                story["kind"] = json!("edition");
                app.db
                    .insert_story(
                        crate::db::NewStory { id: &id, kind: "edition", topic: &topic, trend: &seed.trend, skey: &skey, title: &t, data: &story, by: None },
                        now,
                        keep,
                    )
                    .await?;
                ids.push(id);
            }
            Err(e) => eprintln!("edition: '{title}' failed: {e}"),
        }
    }
    if ids.is_empty() {
        status(app, "failed", json!({})).await;
        return Err("no story could be built".into());
    }
    let label = util::day(now);
    app.db.add_edition(&label, &ids, now).await?;
    status(app, "done", json!({"stories": ids.len()})).await;
    Ok(json!({"label": label, "stories": ids}))
}

/// Newest items of every FEEDS entry not weighed in the last 30 days.
async fn feed_candidates(app: &App) -> Vec<Value> {
    let per = (40 / app.cfg.feeds.len().max(1)).clamp(3, 12);
    let since = crate::now() - 30 * 86_400;
    let mut out = vec![];
    for f in app.cfg.feeds.iter().take(12) {
        let v = match crate::feeds::fetch(app, f).await {
            Ok(v) => v,
            Err(e) => {
                eprintln!("feed {f}: {e}");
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

/// Background loop: wait until the last edition is EDITION_INTERVAL_MIN old.
pub async fn run_loop(app: App) {
    let every = app.cfg.edition_interval_min.max(30) as i64 * 60;
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        let last = app.db.latest_edition().await.ok().flatten().map(|(t, _, _)| t).unwrap_or(0);
        let due = last + every - crate::now();
        if due > 0 {
            tokio::time::sleep(Duration::from_secs(due.min(600) as u64)).await;
            continue;
        }
        match run_once(&app).await {
            Ok(v) => eprintln!("edition: {v}"),
            Err(e) => {
                eprintln!("edition: {e}");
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
            Ok((a, d)) if a + d > 0 => eprintln!("retention: archived {a}, deleted {d}"),
            Ok(_) => {}
            Err(e) => eprintln!("retention: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(3_600)).await;
    }
}
