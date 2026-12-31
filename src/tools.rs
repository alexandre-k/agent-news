//! Operator commands: `index`, `ccnews`, `relations`, `compare` and `admin`.

use crate::http::App;
use crate::llm::Payer;
use crate::crawl::search::{Query, domain};
use serde_json::{Value, json};
use std::collections::HashSet;


pub async fn index(app: &App) -> Result<(), String> {
    let v = crate::crawl::index::run_pass(app).await?;
    println!("pass: {v}");
    println!("index: {}", app.db.index_stats(crate::now()).await?);
    let failing = app.db.failing_outlets(40).await?;
    if !failing.is_empty() {
        println!("\noutlets whose feed could not be read (tried again later, up to once a day):");
        for (home, fails, err) in failing {
            println!("  {fails:>2}× {home}  {err}");
        }
    }
    Ok(())
}

pub async fn ccnews(app: &App, files: usize) -> Result<(), String> {
    let v = crate::crawl::index::ccnews_pass(app, files.max(1)).await?;
    println!("{v}");
    Ok(())
}

/// `agent-news check-notes [STORY_ID...]`: list the notes on the live stories whose
/// links or text cite an address the site cannot open, or a site's home page
/// (citations.rs), and say which of them were worked into a story. It changes
/// nothing.
pub async fn check_notes(app: &App, args: &[String]) -> Result<(), String> {
    let ids = if args.is_empty() { app.db.live_story_ids().await? } else { args.to_vec() };
    let (mut notes, mut bad_notes, mut merged_bad) = (0, 0, 0);
    for chunk in ids.chunks(50) {
        for row in app.db.stories_by_ids(chunk).await? {
            for n in app.db.analyses(&row.id, None).await? {
                let body = n["body"].as_str().unwrap_or("");
                let merged = n["mergedText"].as_str().unwrap_or("");
                let mut urls = crate::editorial::citations::note_urls(&n["links"], body);
                for u in crate::editorial::citations::urls_in(merged) {
                    if !urls.contains(&u) {
                        urls.push(u);
                    }
                }
                if urls.is_empty() {
                    continue;
                }
                notes += 1;
                let verdict = crate::editorial::citations::check(&app.search, &row.data, &urls).await;
                let bad = crate::editorial::citations::failed(&verdict);
                if bad.is_empty() {
                    continue;
                }
                bad_notes += 1;
                // Which failing links the merged text cites, as [Lk] or by address.
                let links: Vec<&str> = n["links"].as_array().into_iter().flatten().filter_map(|l| l["url"].as_str()).collect();
                let cited: Vec<&str> = bad
                    .iter()
                    .filter(|(u, _)| merged.contains(u.as_str()) || links.iter().position(|l| l == u).is_some_and(|k| merged.contains(&format!("[L{}]", k + 1))))
                    .map(|(u, _)| u.as_str())
                    .collect();
                let state = if n["incorporated"].is_null() { "beside the article" } else if merged.is_empty() { "accepted" } else { "merged into the article" };
                if !cited.is_empty() {
                    merged_bad += 1;
                }
                println!("{}  note {} by @{} ({}, {state}): {}", row.id, n["id"], n["author"].as_str().unwrap_or(""), n["kind"].as_str().unwrap_or(""), n["title"].as_str().unwrap_or(""));
                for (u, why) in &bad {
                    println!("  {u}: {why}{}", if cited.contains(&u.as_str()) { "; cited in the article" } else { "" });
                }
            }
        }
    }
    println!("\n{bad_notes} of {notes} notes with links cite an address that fails; {merged_bad} of them in text merged into an article. Nothing was changed.");
    Ok(())
}

/// `agent-news relabel [--apply] [STORY_ID...]`: say which sources of the live stories
/// carry a wrong country or rival mark, by today's rules (pipeline::relabel_refs), and
/// with --apply save the new labels. Without --apply nothing changes. Only the labels
/// change: a story whose rival sources changed was weighed on the old ones, so its
/// debate and cross-check need a rebuild, which this lists but does not start.
pub async fn relabel(app: &App, args: &[String]) -> Result<(), String> {
    let apply = args.iter().any(|a| a == "--apply");
    let named: Vec<String> = args.iter().filter(|a| !a.starts_with("--")).cloned().collect();
    let ids = if named.is_empty() { app.db.live_story_ids().await? } else { named };
    let (mut stories, mut sources, mut rebuild) = (0, 0, vec![]);
    for chunk in ids.chunks(50) {
        for mut row in app.db.stories_by_ids(chunk).await? {
            let before = row.data["refs"].as_array().map(|a| a.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0);
            let changes = crate::editorial::pipeline::relabel_refs(&mut row.data);
            if changes.is_empty() {
                continue;
            }
            let after = row.data["refs"].as_array().map(|a| a.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0);
            stories += 1;
            sources += changes.len();
            println!("{}  rival sources {before} → {after}", row.id);
            for (n, site, old, new, r0, r1) in &changes {
                let name = |c: &str| if c.is_empty() { "unknown".to_string() } else { c.to_string() };
                let mark = |r: bool| if r { " (rival)" } else { "" };
                println!("  [{n}] {site}: {}{} → {}{}", name(old), mark(*r0), name(new), mark(*r1));
            }
            if before != after {
                rebuild.push(row.id.clone());
            }
            if apply {
                let title = row.data["title"].as_str().unwrap_or("").to_string();
                app.db.replace_story_data(&row.id, &title, &row.topic, &row.data).await?;
            }
        }
    }
    println!("\n{sources} sources in {stories} stories {}", if apply { "relabelled" } else { "would change (nothing saved; add --apply)" });
    if !rebuild.is_empty() {
        println!("weighed on the old rival marks, so their debate and cross-check need a rebuild: {}", rebuild.join(" "));
    }
    Ok(())
}

/// `agent-news refresh STORY_ID...`: what an admin's refresh does (POST
/// /api/stories/{id}/refresh), for several stories, one after another so the search
/// stays gentle on the line: search again from the story's seed and rebuild it on the
/// house key. A new build replaces a story only when it has more sources or more from
/// rival countries; otherwise the story stays as it was. About four model calls a story
/// (plan, weigh, debate, signals), more when a model fails and the next one is tried.
pub async fn refresh(app: &App, ids: &[String]) -> Result<(), String> {
    if ids.is_empty() {
        return Err("name the stories: agent-news refresh STORY_ID...".into());
    }
    if !app.llm.house_configured() {
        return Err("NEWS_HOUSE_KEY is not set: the site has no model to rebuild with".into());
    }
    let count = |v: &Value| (v["refs"].as_array().map(Vec::len).unwrap_or(0), v["refs"].as_array().map(|x| x.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0));
    for id in ids {
        let Some(r) = app.db.story(id).await? else {
            println!("{id}: no such story");
            continue;
        };
        let (n0, rv0) = count(&r.data);
        let d = &r.data;
        let seed = crate::editorial::pipeline::Seed {
            title: d["seed"]["title"].as_str().filter(|t| !t.is_empty()).or(d["title"].as_str()).unwrap_or("").to_string(),
            url: d["seed"]["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string),
            query: String::new(),
            topic: r.topic.clone(),
            trend: r.trend.clone(),
            context: d["dek"].as_str().unwrap_or("").to_string(),
            link_title: d["seed"]["linkTitle"].as_str().unwrap_or("").to_string(),
            lang: crate::http::stories::story_lang(d),
            ..Default::default()
        };
        let job = format!("j-{}", &crate::util::hash(&format!("refresh{id}{}", crate::now()))[..16]);
        let row = crate::editorial::builds::new_row(&job, "refresh", None, &seed, json!({"story": id, "by": "command line"}));
        let progress = |_: &str| {};
        println!("{id}: {n0} sources, {rv0} from rival countries; searching again…");
        match crate::editorial::builds::run(app, &row, &Payer::House, &progress).await {
            Ok(crate::editorial::builds::Ended::Story(new)) => {
                let after = app.db.story(&new).await?.map(|r| count(&r.data)).unwrap_or((0, 0));
                println!("{id}: rebuilt, {} sources, {} from rival countries", after.0, after.1);
            }
            Ok(crate::editorial::builds::Ended::Kept(_, msg)) => println!("{id}: kept as it was: {msg}"),
            Err(e) => println!("{id}: failed: {e}"),
        }
    }
    Ok(())
}

pub fn relations() -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(&crate::crawl::rivals::summary()).unwrap_or_default());
    let (rel, _) = crate::crawl::rivals::current();
    let (y, m, d) = crate::util::civil_from_days(crate::now().div_euclid(86_400) - 365);
    let old = rel.stale(&format!("{y:04}-{m:02}-{d:02}"));
    if !old.is_empty() {
        println!("\npairs reviewed over a year ago:");
        for p in old {
            println!("  {} – {} ({})", p.a, p.b, p.reviewed);
        }
    }
    Ok(())
}

/// The same keywords in each search language, by the fast model on the house key.
async fn translate(app: &App, q: &str, langs: &[String]) -> Result<Value, String> {
    let other: Vec<&str> = langs.iter().map(String::as_str).filter(|l| *l != "en").collect();
    if other.is_empty() {
        return Ok(json!({}));
    }
    let sys = "Translate news-search keywords. Return JSON only: an object with one entry per language code given, \
               each the same keywords as that language's press would write them (names in local spelling and script; \
               zh in simplified Chinese; hi in Devanagari). Keep OR and parentheses if present.";
    app.llm
        .json(&Payer::House, &app.cfg.model_fast, sys, &format!("Languages: {}\nKeywords: {q}", other.join(", ")), 600)
        .await
        .map_err(|e| e.to_string())
}

/// One query in every search language through every backend: how many hits,
/// from how many outlets, how fast. `--country X` asks from one country instead.
pub async fn compare(app: &App, args: &[String]) -> Result<(), String> {
    let mut country = None;
    let mut words = vec![];
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--country" {
            country = it.next().cloned();
        } else {
            words.push(a.clone());
        }
    }
    let q = words.join(" ");
    if q.trim().is_empty() {
        return Err("usage: agent-news compare \"keywords\" [--country NAME]".into());
    }
    let v = compare_run(app, &q, country.as_deref()).await?;
    if let Some(e) = v["translationError"].as_str() {
        tracing::warn!("translation failed ({e}): every language uses the English keywords");
    }
    if let Some(t) = v["translations"].as_object() {
        for (l, n) in t {
            println!("{l}: {}", n.as_str().unwrap_or(""));
        }
    }
    let cols: Vec<String> = v["columns"].as_array().into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)).collect();
    println!("\nhits (of 10) per language for \"{q}\"{}", country.as_deref().map(|c| format!(" from {c}")).unwrap_or_default());
    print!("{:<14}", "");
    for l in &cols {
        print!("{l:>7}");
    }
    println!("{:>9}{:>9}{:>9}", "outlets", "avg ms", "errors");
    let mut errors = vec![];
    for row in v["rows"].as_array().into_iter().flatten() {
        let b = row["backend"].as_str().unwrap_or("");
        print!("{b:<14}");
        for (l, c) in cols.iter().zip(row["cells"].as_array().into_iter().flatten()) {
            if c["notConfigured"].as_bool() == Some(true) {
                print!("{:>7}", "–");
            } else if let Some(e) = c["error"].as_str() {
                errors.push(format!("{b} {l}: {e}"));
                print!("{:>7}", "err");
            } else {
                print!("{:>7}", c["hits"].as_u64().unwrap_or(0));
            }
        }
        println!("{:>9}{:>9}{:>9}", row["outlets"], row["avgMs"], row["errors"]);
    }
    println!("\n– not configured (no key or no address); err: see below");
    for e in errors {
        println!("  {e}");
    }
    Ok(())
}

/// The comparison itself, for the command and the admin page. Each backend
/// runs its languages one after another; backends run side by side.
pub async fn compare_run(app: &App, q: &str, country: Option<&str>) -> Result<Value, String> {
    let q = q.trim().to_string();
    if q.is_empty() {
        return Err("type a few keywords".into());
    }
    let country = country.map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
    let langs = app.search.langs();
    let (native, terr) = match translate(app, &q, &langs).await {
        Ok(v) => (v, None),
        Err(e) => (json!({}), Some(e)),
    };
    let mut translations = serde_json::Map::new();
    let mut cols: Vec<(String, Query)> = vec![("all".into(), Query { q: q.clone(), country: country.clone(), span: "1w".into(), ..Default::default() })];
    for l in &langs {
        let n = native[l].as_str().map(str::to_string).filter(|s| !s.trim().is_empty() && l != "en");
        if let Some(n) = &n {
            translations.insert(l.clone(), json!(n));
        }
        cols.push((l.clone(), Query { q: q.clone(), country: country.clone(), span: "1w".into(), lang: Some(l.clone()), native: n }));
    }
    let runs = crate::crawl::search::KNOWN.iter().map(|b| {
        let cols = &cols;
        async move {
            let mut cells = vec![];
            for (_, query) in cols {
                cells.push(app.search.probe(b, query, 10).await);
            }
            (*b, cells)
        }
    });
    let rows = futures_util::future::join_all(runs).await;
    let rows: Vec<Value> = rows
        .into_iter()
        .map(|(b, cells)| {
            let mut sites = HashSet::new();
            let (mut ms, mut errs) = (0u64, 0u64);
            let mut sample = vec![];
            let cells: Vec<Value> = cells
                .into_iter()
                .map(|(r, t)| {
                    ms += t;
                    match r {
                        Ok(h) => {
                            sites.extend(h.iter().map(|x| if x.site.is_empty() { domain(&x.url) } else { x.site.clone() }));
                            if sample.is_empty() {
                                sample = h.iter().take(3).map(|x| json!({"title": x.title, "url": x.url})).collect();
                            }
                            json!({"hits": h.len(), "ms": t})
                        }
                        Err(e) if e == "not configured" => json!({"notConfigured": true}),
                        Err(e) => {
                            errs += 1;
                            json!({"error": crate::util::clip(&e, 160), "ms": t})
                        }
                    }
                })
                .collect();
            json!({"backend": b, "cells": cells, "outlets": sites.len(), "avgMs": ms / cols.len().max(1) as u64, "errors": errs, "sample": sample})
        })
        .collect();
    Ok(json!({
        "query": q,
        "country": country,
        "columns": cols.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>(),
        "translations": translations,
        "translationError": terr,
        "rows": rows,
    }))
}

/// `admin code`: a one-time code to become an admin, typed on the site while
/// signed in. `admin list`, `admin remove HANDLE`.
pub async fn admin(app: &App, args: &[String]) -> Result<(), String> {
    let now = crate::now();
    match args.first().map(String::as_str) {
        Some("code") => {
            let code = crate::util::new_code();
            app.db.add_admin_code(&crate::util::hash(&crate::util::code_norm(&code)), now + 1800, "cli", now).await?;
            println!("{code}");
            eprintln!("Sign in on the site, open Settings and enter this code under Administrator within 30 minutes. It works once.");
            Ok(())
        }
        Some("list") => {
            let list = app.db.admins().await?;
            if list.is_empty() {
                println!("no admins yet: run `agent-news admin code`");
            }
            for (sub, added, by) in list {
                println!("{}  since {}  by {}", crate::util::handle(&sub), crate::util::day(added), if by == "cli" { "command".to_string() } else { crate::util::handle(&by) });
            }
            Ok(())
        }
        Some("remove") => {
            let h = args.get(1).ok_or("usage: agent-news admin remove HANDLE")?;
            let list = app.db.admins().await?;
            let Some((sub, _, _)) = list.iter().find(|(s, _, _)| crate::util::handle(s).eq_ignore_ascii_case(h.trim())) else {
                return Err(format!("{h} is not an admin"));
            };
            if app.db.remove_admin(sub).await? {
                println!("removed {h}");
                Ok(())
            } else {
                Err("the last admin can't be removed".into())
            }
        }
        _ => Err("usage: agent-news admin code | list | remove HANDLE".into()),
    }
}
