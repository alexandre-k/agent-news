//! Operator commands: `index`, `ccnews`, `relations` and `compare`.

use crate::app::App;
use crate::llm::Payer;
use crate::search::{Query, domain};
use serde_json::{Value, json};
use std::collections::HashSet;

/// Every backend this build knows, in the order `compare` prints them.
const ALL: &[&str] = &["gdelt", "local", "googlenews", "newsmcp", "eventregistry", "newscatcher", "perigon", "searxng", "brave"];

pub async fn index(app: &App) -> Result<(), String> {
    let v = crate::index::run_pass(app).await?;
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
    let v = crate::index::ccnews_pass(app, files.max(1)).await?;
    println!("{v}");
    Ok(())
}

pub fn relations() -> Result<(), String> {
    println!("{}", serde_json::to_string_pretty(&crate::rivals::summary()).unwrap_or_default());
    let (rel, _) = crate::rivals::current();
    let (y, m, d) = crate::index::civil_from_days(crate::now().div_euclid(86_400) - 365);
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
        return Err("usage: altera-news compare \"keywords\" [--country NAME]".into());
    }
    let langs = app.cfg.search_langs.clone();
    let native = match translate(app, &q, &langs).await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("translation failed ({e}): every language uses the English keywords");
            json!({})
        }
    };
    let mut cols: Vec<(String, Query)> = vec![("all".into(), Query { q: q.clone(), country: country.clone(), span: "1w".into(), ..Default::default() })];
    for l in &langs {
        let n = native[l].as_str().map(str::to_string).filter(|s| !s.trim().is_empty() && l != "en");
        if let Some(n) = &n {
            println!("{l}: {n}");
        }
        cols.push((l.clone(), Query { q: q.clone(), country: country.clone(), span: "1w".into(), lang: Some(l.clone()), native: n }));
    }
    let runs = ALL.iter().map(|b| {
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

    println!("\nhits (of 10) per language for \"{q}\"{}", country.as_deref().map(|c| format!(" from {c}")).unwrap_or_default());
    print!("{:<14}", "");
    for (l, _) in &cols {
        print!("{l:>7}");
    }
    println!("{:>9}{:>9}{:>9}", "outlets", "avg ms", "errors");
    let mut errors = vec![];
    for (b, cells) in &rows {
        print!("{b:<14}");
        let mut sites = HashSet::new();
        let (mut ms, mut errs) = (0, 0);
        for ((l, _), (r, t)) in cols.iter().zip(cells) {
            ms += t;
            match r {
                Ok(h) => {
                    sites.extend(h.iter().map(|x| if x.site.is_empty() { domain(&x.url) } else { x.site.clone() }));
                    print!("{:>7}", h.len());
                }
                Err(e) if e == "not configured" => print!("{:>7}", "–"),
                Err(e) => {
                    errs += 1;
                    errors.push(format!("{b} {l}: {}", crate::util::clip(e, 140)));
                    print!("{:>7}", "err");
                }
            }
        }
        println!("{:>9}{:>9}{:>9}", sites.len(), ms / cols.len() as u64, errs);
    }
    println!("\n– not configured (no key or no address); err: see below");
    for e in errors {
        println!("  {e}");
    }
    Ok(())
}
