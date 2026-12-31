//! The local news index: headlines and publisher summaries from about 1,500
//! outlets in 175 countries (the outlet-origins crate), read from their RSS or Atom feeds
//! every INDEX_INTERVAL_MIN minutes and kept INDEX_KEEP_DAYS days in Postgres,
//! searched with Postgres text search. It answers when GDELT or the paid APIs do
//! not, and it is where most non-English coverage comes from.
//!
//! Only what a feed itself publishes is stored: the title, the link and the
//! publisher's own short summary. Article text is never kept here.
//!
//! With CCNEWS_FILES_PER_DAY above 0, Common Crawl's CC-NEWS archive (news pages
//! crawled worldwide, about 1 GB per file) adds the title and description of
//! every page it holds, for outlets that have no feed.

use crate::http::App;
use crate::crawl::feeds;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

const LOCK: i64 = 724_118_103;
/// Where feeds usually live when the home page names none.
const COMMON_FEEDS: &[&str] = &["/feed", "/rss", "/rss.xml", "/feed.xml", "/index.xml", "/atom.xml", "/feeds/all.rss", "/rss/index.xml"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewsItem {
    pub url: String,
    pub source: String,
    pub country: String,
    pub lang: String,
    pub title: String,
    pub summary: String,
    pub published: i64,
    pub seen: i64,
    pub via: String,
}


pub mod ccnews;
pub mod countries;
pub mod outlets;
pub mod query;

pub use ccnews::{ccnews_loop, ccnews_pass};
pub use countries::{
    country, country_of_edition, country_of_host, edition_for_lang, edition_lang,
    edition_params, next_edition_for_lang, next_origin_countries, title_case,
};
pub use outlets::{Outlet, name_of_code, outlets};
pub use query::{parse_date, parse_query, search, span_secs};

// ── reading the feeds ───────────────────────────────────────────────────────

fn to_items(o: &Outlet, f: &feeds::Feed, now: i64, keep: i64) -> Vec<NewsItem> {
    f.items
        .iter()
        .filter_map(|i| {
            let published = parse_date(&i.published).unwrap_or(now).min(now);
            (published >= now - keep).then(|| NewsItem {
                url: i.url.clone(),
                source: o.name.clone(),
                country: o.country.clone(),
                lang: o.lang.clone(),
                title: i.title.clone(),
                summary: i.summary.clone(),
                published,
                seen: now,
                via: "rss".into(),
            })
        })
        .collect()
}

async fn try_feed(app: &App, url: &str) -> Option<(String, feeds::Feed)> {
    let (fin, body) = app.search.get_capped(url, 3_000_000).await.ok()?;
    let f = feeds::parse(&body);
    (!f.items.is_empty()).then_some((fin, f))
}

/// The outlet's feed and its items: the known feed first, else what the home page
/// names, else the usual addresses.
async fn read_outlet(app: &App, o: &Outlet, cached: Option<&str>) -> Result<(String, feeds::Feed), String> {
    if let Some(u) = o.feed.as_deref().or(cached)
        && let Some(r) = try_feed(app, u).await
    {
        return Ok(r);
    }
    let (fin, body) = app.search.get_capped(&o.home, 2_000_000).await?;
    let f = feeds::parse(&body);
    if !f.items.is_empty() {
        return Ok((fin, f));
    }
    if let Some(found) = feeds::discover(&body, &fin)
        && let Some(r) = try_feed(app, &found).await
    {
        return Ok(r);
    }
    let base = reqwest::Url::parse(&fin).map_err(|e| e.to_string())?;
    let prefix = base.path().trim_end_matches('/').to_string();
    for p in COMMON_FEEDS {
        // A home page under a path (bbc.com/persian) keeps it: /persian/rss.xml.
        for cand in [format!("{prefix}{p}"), p.to_string()] {
            if let Ok(u) = base.join(&cand)
                && let Some(r) = try_feed(app, u.as_str()).await
            {
                return Ok(r);
            }
            if prefix.is_empty() {
                break;
            }
        }
    }
    Err("no feed found on the home page or at the usual addresses".into())
}

fn jitter(s: &str) -> i64 {
    s.bytes().fold(0i64, |a, b| (a * 31 + b as i64) % 600)
}

/// Read every outlet that is due. Returns counts; `left` are outlets that failed
/// while the internet line refused connections: still due, and not blamed.
pub async fn run_pass(app: &App) -> Result<Value, String> {
    let Some(lock) = app.db.try_lock(LOCK).await? else {
        return Err("another index pass is running".into());
    };
    let r = run_pass_locked(app, outlets()).await;
    crate::storage::Db::unlock(lock, LOCK).await;
    r
}

/// Remember one read and when the outlet is due again. Unsaved, it would be read
/// again on every pass, so a database error here is logged.
async fn save_result(app: &App, o: &Outlet, r: Result<(&str, usize), &str>, now: i64, wait: i64) {
    let (feed, n, error) = match r {
        Ok((f, n)) => (Some(f), n, String::new()),
        Err(e) => (None, 0, crate::util::clip(e, 200)),
    };
    if let Err(e) = app.db.outlet_result(&o.home, feed, &error, n as i32, now, now + wait + jitter(&o.home)).await {
        tracing::warn!("index: could not save when {} was read: {e}", o.home);
    }
}

/// An outlet that failed on its own waits twice as long each time in a row, up to a day.
async fn outlet_failed(app: &App, state: &HashMap<String, (Option<String>, i64, i32)>, o: &Outlet, error: &str, every: i64) {
    let fails = state.get(&o.home).map(|s| s.2).unwrap_or(0);
    save_result(app, o, Err(error), crate::now(), (every << (fails.clamp(0, 5) as u32)).min(86_400)).await;
}

async fn run_pass_locked(app: &App, outlets: Vec<Outlet>) -> Result<Value, String> {
    let now = crate::now();
    let keep = app.cfg.index_keep_days.max(1) * 86_400;
    let every = app.cfg.index_interval_min.max(5) as i64 * 60;
    let state = app.db.outlet_feeds().await?;
    let mut due: Vec<Outlet> = outlets
        .into_iter()
        .filter(|o| state.get(&o.home).is_none_or(|s| s.1 <= now))
        .collect();
    // The list goes country by country. Mixed, a country whose sites are all out of
    // reach from here does not look like a line that refuses everything.
    due.sort_by_key(|o| jitter(&o.home));
    let line = &app.search.polite.line;
    // Room for the reader's turns on the line, on top of the sites' own time.
    let limit = Duration::from_secs(150) + Duration::from_secs_f64(10.0 * app.cfg.index_concurrency as f64 / app.cfg.index_connects_per_sec);
    let total = due.len();
    let results = futures_util::stream::iter(due.into_iter().map(|o| {
        let cached = state.get(&o.home).filter(|s| s.2 < 2).and_then(|s| s.0.clone());
        async move {
            let label = format!("index: {} ({})", o.name, o.country);
            let r = crate::crawl::line::reader(async {
                line.ready().await;
                tokio::time::timeout(limit, crate::crawl::polite::why(label, read_outlet(app, &o, cached.as_deref()))).await
            })
            .await;
            (o, r.unwrap_or_else(|_| Err("timed out".into())))
        }
    }))
    .buffer_unordered(app.cfg.index_concurrency);
    let mut results = std::pin::pin!(results);
    let (mut ok, mut failed, mut left, mut new) = (0, 0, 0, 0u64);
    // Failures wait here until another site is reached (they were the outlets' own)
    // or the line turns out to refuse everyone (they were not).
    let mut unsure: Vec<(Outlet, String, u64)> = vec![];
    let mut outages = line.counts().1;
    while let Some((o, r)) = results.next().await {
        // A pass can take an hour: each outlet's next read counts from its own.
        let now = crate::now();
        match r {
            Ok((feed, f)) => {
                let items = to_items(&o, &f, now, keep);
                new += app.db.insert_items(&items).await.unwrap_or_else(|e| {
                    tracing::warn!("index: {}: {e}", o.home);
                    0
                });
                save_result(app, &o, Ok((&feed, items.len())), now, every).await;
                ok += 1;
            }
            Err(e) => unsure.push((o, e, line.counts().0)),
        }
        let (reached, n) = line.counts();
        if n != outages || line.refusing() {
            outages = n;
            left += unsure.len();
            unsure.clear();
        }
        for (o, e, _) in unsure.extract_if(.., |(_, _, at)| reached > *at) {
            outlet_failed(app, &state, &o, &e, every).await;
            failed += 1;
        }
    }
    for (o, e, _) in unsure {
        outlet_failed(app, &state, &o, &e, every).await;
        failed += 1;
    }
    let pruned = app.db.prune_items(now - keep).await.unwrap_or(0);
    Ok(json!({"due": total, "read": ok, "failed": failed, "left": left, "new": new, "pruned": pruned}))
}

/// A feed read this lately still says what its outlet publishes now.
const FRESH: i64 = 3_600;
/// How many feeds one step of a story may ask for, and for how long it waits for them.
const STORY_FEEDS: usize = 12;
const STORY_WAIT: Duration = Duration::from_secs(75);

/// The outlets whose feeds may hold these articles, each article given by its site and
/// its language: at most two of a site (one address can publish in forty languages), the
/// article's own language first. Only outlets with a known feed, not read lately, and not
/// resting after a failure.
fn outlets_for(
    outlets: &[Outlet],
    wanted: &[(String, String)],
    state: &HashMap<String, (Option<String>, i64, i32)>,
    fresh: &std::collections::HashSet<String>,
    now: i64,
) -> Vec<(Outlet, String)> {
    let mut out: Vec<(Outlet, String)> = vec![];
    for (site, lang) in wanted {
        let mut of_site: Vec<&Outlet> = outlets
            .iter()
            .filter(|o| news_forensics::registrable(&crate::crawl::search::domain(&o.home)) == news_forensics::registrable(site))
            .collect();
        of_site.sort_by_key(|o| (!o.lang.eq_ignore_ascii_case(lang), crate::crawl::search::domain(&o.home) != *site));
        for o in of_site.into_iter().take(2) {
            let known = state.get(&o.home);
            let rests = known.is_some_and(|s| s.2 > 0 && s.1 > now);
            if rests || fresh.contains(&o.home) || out.iter().any(|(x, _)| x.home == o.home) {
                continue;
            }
            if let Some(feed) = o.feed.clone().or_else(|| known.and_then(|s| s.0.clone())) {
                out.push((o.clone(), feed));
            }
        }
    }
    out.truncate(STORY_FEEDS);
    out
}

/// Read now the feeds of the outlets a story's articles come from, so that their own links
/// can be found when the reader is behind or turned off. These reads wait their turn on the
/// internet line like the reader's own, and stop after STORY_WAIT. Returns how many were read.
pub async fn read_for_story(app: &App, wanted: &[(String, String)]) -> usize {
    read_these(app, &outlets(), wanted).await
}

async fn read_these(app: &App, outlets: &[Outlet], wanted: &[(String, String)]) -> usize {
    let line = &app.search.polite.line;
    if wanted.is_empty() || line.refusing() {
        return 0;
    }
    let now = crate::now();
    let (state, fresh) = match (app.db.outlet_feeds().await, app.db.outlets_read_since(now - FRESH).await) {
        (Ok(s), Ok(f)) => (s, f),
        (Err(e), _) | (_, Err(e)) => {
            tracing::warn!("index: feeds for a story: {e}");
            return 0;
        }
    };
    let todo = outlets_for(outlets, wanted, &state, &fresh, now);
    let of = todo.len();
    if of == 0 {
        return 0;
    }
    let keep = app.cfg.index_keep_days.max(1) * 86_400;
    let every = app.cfg.index_interval_min.max(5) as i64 * 60;
    let reached = line.counts().0;
    let mut read = 0;
    let mut failed: Vec<Outlet> = vec![];
    let results = futures_util::stream::iter(todo.into_iter().map(|(o, feed)| async move {
        let label = format!("feed for a story: {}", o.name);
        let r = crate::crawl::line::reader(crate::crawl::polite::why(label, try_feed(app, &feed))).await;
        (o, r)
    }))
    .buffer_unordered(app.cfg.index_concurrency);
    let mut results = std::pin::pin!(results);
    let in_time = tokio::time::timeout(STORY_WAIT, async {
        while let Some((o, r)) = results.next().await {
            let Some((feed, f)) = r else {
                failed.push(o);
                continue;
            };
            let now = crate::now();
            let items = to_items(&o, &f, now, keep);
            if let Err(e) = app.db.insert_items(&items).await {
                tracing::warn!("index: {}: {e}", o.home);
            }
            save_result(app, &o, Ok((&feed, items.len())), now, every).await;
            read += 1;
        }
    })
    .await
    .is_ok();
    // As in a pass, an outlet is blamed only when another site was reached meanwhile.
    if line.counts().0 > reached && !line.refusing() {
        for o in &failed {
            outlet_failed(app, &state, o, "its feed did not answer", every).await;
        }
    }
    tracing::info!("index: {read} of {of} feeds read for a story{}", if in_time { "" } else { ", the others took too long" });
    read
}

/// The background reader, started by `serve`.
pub async fn run_loop(app: App) {
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        match run_pass(&app).await {
            Ok(v) if v["due"].as_u64().unwrap_or(0) > 0 => tracing::info!("index: {v}"),
            Ok(_) => {}
            Err(e) if e.contains("another index pass") => {}
            Err(e) => tracing::warn!("index: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use super::ccnews::{item_from_record, next_record};
    use super::countries::{editions_for_lang, origin_countries};
    use super::outlets::parse_outlets;
    use super::query::{sql_for, ts_term};
    use crate::util::civil_from_days;

    #[test]
    fn listed_sources_win_over_the_feed_list_and_the_ending() {
        assert_eq!(country_of_host("m.sohu.com"), "china");
        assert_eq!(country_of_host("news.tvb.com"), "hong kong");
        assert_eq!(country_of_host("svoboda.org"), "united states");
        assert_eq!(country_of_host("radiofarda.com"), "united states");
        assert_eq!(country_of_host("reuters.com"), "united kingdom");
        assert_eq!(country_of_host("8world.com"), "singapore");
        assert_eq!(country_of_host("t.co"), "");
        // An outlet listed under a region, and one listed as global.
        assert_eq!(country_of_host("techcabal.com"), "africa");
        assert_eq!(country_of_host("globalvoices.org"), "");
        for c in outlet_origins::outlets().iter().filter_map(|o| o.country.as_deref()) {
            assert!(!name_of_code(c).is_empty(), "{c} is not in countries.tsv");
        }
    }

    #[test]
    fn builtin_outlets_read_cleanly() {
        let (o, problems) = parse_outlets(outlet_origins::OUTLETS_TSV);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(o, outlets());
        assert!(o.len() >= 1_000, "{}", o.len());
        let langs: std::collections::HashSet<&str> = o.iter().map(|x| x.lang.as_str()).collect();
        for l in ["en", "fr", "ja", "zh", "pt", "ar", "hi", "es", "ta", "bn"] {
            assert!(langs.contains(l), "no outlet in {l}");
        }
        // Every outlet's country is one the country table knows, or a region.
        for x in &o {
            assert!(country(&x.country).is_some() || matches!(x.country.as_str(), "global" | "africa" | "latin america" | "pacific"), "{}", x.country);
        }
    }

    /// OUTLETS_FILE may still name countries in words, one outlet a line.
    #[test]
    fn own_list_with_country_names() {
        let (o, problems) = parse_outlets("# mine\nUSA\tEN\tMine\thttps://a.example/\thttps://a.example/feed\nchina\tzh\tNo home\n");
        assert_eq!(problems, ["line 3: needs country, language, name and home page"]);
        assert_eq!((o[0].country.as_str(), o[0].lang.as_str(), o[0].feed.as_deref()), ("united states", "en", Some("https://a.example/feed")));
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("Tue, 15 Dec 2026 08:01:57 +0000"), Some(1_797_321_717));
        assert_eq!(parse_date("15 Dec 2026 17:01:57 +0900"), Some(1_797_321_717));
        assert_eq!(parse_date("Tue, 15 Dec 2026 03:01:57 EST"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15T08:01:57Z"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15T17:01:57.123+09:00"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15"), Some(1_797_292_800));
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(civil_from_days(1_797_292_800 / 86_400), (2026, 12, 15));
    }

    #[test]
    fn queries() {
        assert_eq!(parse_query("Ledger wallet flaw"), vec![vec!["ledger"], vec!["wallet"], vec!["flaw"]]);
        assert_eq!(
            parse_query("(inflation OR tariffs OR \"central bank\")"),
            vec![vec!["inflation", "tariffs", "central bank"]]
        );
        assert_eq!(parse_query("taproot OR segwit, wallet"), vec![vec!["taproot", "segwit"], vec!["wallet"]]);
        assert_eq!(parse_query("日本銀行 利上げ"), vec![vec!["日本銀行"], vec!["利上げ"]]);
        assert_eq!(ts_term("central bank"), "central <-> bank");
        assert_eq!(ts_term("tariffs"), "tariffs:*");
        let (sql, p) = sql_for(&parse_query("(tariffs OR 関税) wto"), 2, "japan", "ja", 0, 100, 5);
        assert!(sql.contains("ILIKE $3"), "{sql}");
        assert!(sql.contains("country = $5") && sql.contains("lang = $6"), "{sql}");
        assert_eq!(p.len(), 9);
        assert_eq!(span_secs("2w"), 14 * 86_400);
        assert_eq!(span_secs("1d"), 86_400);
    }

    #[test]
    fn countries_and_editions() {
        assert_eq!(country("USA").unwrap().iso2, "US");
        assert_eq!(country("jp").unwrap().name, "japan");
        assert_eq!(country("India").unwrap().langs[0], "hi");
        assert_eq!(edition_for_lang("ja").as_deref(), Some("JP:ja"));
        assert_eq!(edition_params("BR:pt-419"), ("pt-BR".into(), "BR".into(), "BR:pt-419".into()));
        assert_eq!(edition_params("JP:ja").0, "ja-JP");
        let en_eds = editions_for_lang("en");
        assert!(en_eds.contains(&"US:en".to_string()) && en_eds.contains(&"GB:en".to_string()) && en_eds.contains(&"IN:en".to_string()));
        assert_eq!(country_of_edition("GB:en"), "united kingdom");
        let rr = origin_countries();
        assert!(rr.len() > 20 && rr[0] != "united states");
        assert_eq!(country_of_host("www.asahi.co.jp"), "japan");
        assert_eq!(country_of_host("bbc.co.uk"), "united kingdom");
        // Known outlets by their own entry in the outlet list, whatever their ending.
        assert_eq!(country_of_host("www.pbs.org"), "united states");
        assert_eq!(country_of_host("thehill.com"), "united states");
        assert_eq!(country_of_host("bbc.com"), "united kingdom");
        assert_eq!(country_of_host("www.theguardian.com"), "united kingdom");
        assert_eq!(country_of_host("aljazeera.com"), "qatar");
        assert_eq!(country_of_host("www.france24.com"), "france");
        // The outlet at a host's root names it over one under a path.
        assert_eq!(country_of_host("www.infobae.com"), "argentina");
        // A country's own ending still counts; a generic two-letter one does not.
        assert_eq!(country_of_host("informat.ro"), "romania");
        assert_eq!(country_of_host("example.io"), "");
        assert_eq!(country_of_host("example.tv"), "");
        assert_eq!(country_of_host("eltiempo.com.co"), "colombia");
        assert_eq!(country_of_host("someblog.com"), "");
        assert_eq!(title_case("democratic republic of the congo"), "Democratic Republic of the Congo");
        assert_eq!(title_case("timor-leste"), "Timor-Leste");
    }

    /// The whole reader against a line that refuses every connection (what filled a
    /// DS-Lite line in Dec 2026): it stops within a few sites instead of racing
    /// through the list, blames no outlet, and reads them all once the line is back.
    #[tokio::test]
    async fn a_pass_on_a_line_that_refuses_everything() {
        use std::sync::atomic::Ordering;
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        // The same values as the other test that reads the environment (bots.rs).
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        }
        let cfg = crate::config::Config::from_env().expect("config");
        assert_eq!((cfg.index_connects_per_sec, cfg.index_concurrency), (1.0, 8));
        let mut app = App::new(cfg, db.clone()).expect("app");
        let line = std::sync::Arc::new(crate::crawl::line::tests::quick(200.0));
        let net = crate::crawl::line::tests::FakeLine::default();
        app.search.http = net.client(&line);
        app.search.polite = std::sync::Arc::new(crate::crawl::polite::Polite::new(line.clone()));
        let mut s = crate::crawl::polite::FetchSettings::default();
        let l = s.lanes.get_mut("sites").unwrap();
        (l.min_delay, l.max_delay) = (0.0, 0.0);
        app.search.polite.set_settings(s.clean());
        let port = crate::crawl::line::tests::site().await;
        let list: Vec<Outlet> = (0..60)
            .map(|i| {
                let home = format!("http://outlet{i}.example.com:{port}/");
                Outlet { country: "japan".into(), lang: "en".into(), name: format!("Outlet {i}"), feed: Some(format!("{home}feed")), home }
            })
            .collect();

        net.down.store(true, Ordering::SeqCst);
        let pass = tokio::spawn({
            let (app, list) = (app.clone(), list.clone());
            async move { run_pass_locked(&app, list).await.unwrap() }
        });
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        let asked = net.asked.load(Ordering::SeqCst);
        assert!(!pass.is_finished(), "the pass waits for the line");
        assert!((8..=30).contains(&asked), "{asked} connections tried on a dead line");
        assert!(db.outlet_feeds().await.unwrap().is_empty(), "no outlet is blamed for the line");

        net.down.store(false, Ordering::SeqCst);
        let v = tokio::time::timeout(Duration::from_secs(20), pass).await.expect("goes on once the line is back").unwrap();
        assert_eq!(v["failed"], 0, "{v}");
        assert_eq!(v["read"].as_u64().unwrap() + v["left"].as_u64().unwrap(), 60, "{v}");
        // Those the outage cut off are still due, so the next pass reads them.
        let v = run_pass_locked(&app, list.clone()).await.unwrap();
        assert_eq!((v["failed"].as_u64(), v["left"].as_u64()), (Some(0), Some(0)), "{v}");
        let state = db.outlet_feeds().await.unwrap();
        assert!(state.len() == 60 && state.values().all(|s| s.2 == 0), "{state:?}");
        // What was read is remembered: nothing is due again right after.
        let asked = net.asked.load(Ordering::SeqCst);
        let v = run_pass_locked(&app, list).await.unwrap();
        assert_eq!((v["due"].as_u64(), net.asked.load(Ordering::SeqCst)), (Some(0), asked), "{v}");
    }

    fn outlet(home: &str, lang: &str, feed: Option<&str>) -> Outlet {
        Outlet { country: "japan".into(), lang: lang.into(), name: home.into(), home: home.into(), feed: feed.map(Into::into) }
    }

    #[test]
    fn feeds_a_story_asks_for() {
        let list = [
            outlet("https://www.bbc.com/persian", "fa", Some("https://bbc.example/fa")),
            outlet("https://www.bbc.com/arabic", "ar", Some("https://bbc.example/ar")),
            outlet("https://www.bbc.com/news", "en", Some("https://bbc.example/en")),
            outlet("https://asahi.com/", "ja", None),
            outlet("https://nofeed.example.com/", "en", None),
        ];
        let want = |site: &str, lang: &str| (site.to_string(), lang.to_string());
        let homes = |wanted: &[(String, String)], state: &HashMap<_, _>, fresh: &[&str]| -> Vec<String> {
            let fresh = fresh.iter().map(|h| h.to_string()).collect();
            outlets_for(&list, wanted, state, &fresh, 1_000).into_iter().map(|(o, _)| o.home).collect()
        };
        let mut state = HashMap::from([("https://asahi.com/".to_string(), (Some("https://asahi.com/rss".to_string()), 0, 0))]);
        let wanted = [want("bbc.com", "en"), want("asahi.com", "ja"), want("nofeed.example.com", "en"), want("unknown.example.org", "en")];
        let got = homes(&wanted, &state, &[]);
        assert_eq!((got.len(), got[0].as_str(), got[2].as_str()), (3, "https://www.bbc.com/news", "https://asahi.com/"), "{got:?}");
        // Read within the hour, or resting after a failure: not asked again.
        assert_eq!(homes(&[want("bbc.com", "en")], &state, &["https://www.bbc.com/news"]).len(), 1);
        state.insert("https://asahi.com/".into(), (Some("https://asahi.com/rss".into()), 2_000, 1));
        assert!(homes(&[want("asahi.com", "ja")], &state, &[]).is_empty());
        state.insert("https://asahi.com/".into(), (Some("https://asahi.com/rss".into()), 900, 1));
        assert_eq!(homes(&[want("asahi.com", "ja"), want("asahi.com", "ja")], &state, &[]).len(), 1, "its rest is over, and it is asked once");
    }

    /// With the reader off, a story still finds an article through its outlet's feed.
    #[tokio::test]
    async fn a_story_reads_the_feed_it_needs() {
        use std::sync::atomic::Ordering;
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        }
        let mut app = App::new(crate::config::Config::from_env().expect("config"), db.clone()).expect("app");
        let line = std::sync::Arc::new(crate::crawl::line::tests::quick(200.0));
        let net = crate::crawl::line::tests::FakeLine::default();
        app.search.http = net.client(&line);
        app.search.polite = std::sync::Arc::new(crate::crawl::polite::Polite::new(line.clone()));
        let port = crate::crawl::line::tests::site().await;
        let home = format!("http://site.example.com:{port}/");
        let list = [outlet(&home, "en", Some(&format!("{home}feed")))];
        let wanted = [("site.example.com".to_string(), "en".to_string())];
        assert_eq!(read_these(&app, &list, &wanted).await, 1);
        let found = search(&db, "rates held", "", "", "2w", 5).await.unwrap();
        assert_eq!(found.first().map(|i| i.url.as_str()), Some("https://site.example.com/a"), "{found:?}");
        // The next story does not ask the same feed again.
        let asked = net.asked.load(Ordering::SeqCst);
        assert_eq!((read_these(&app, &list, &wanted).await, net.asked.load(Ordering::SeqCst)), (0, asked));
    }

    /// Dead outlets on a working line are still counted as failed and wait longer.
    #[tokio::test]
    async fn dead_outlets_still_back_off() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        }
        let app = App::new(crate::config::Config::from_env().expect("config"), db.clone()).expect("app");
        // An internal name is refused before any request: a failure of its own.
        let dead = Outlet { country: "japan".into(), lang: "en".into(), name: "Dead".into(), home: "http://dead.internal/".into(), feed: None };
        let v = run_pass_locked(&app, vec![dead.clone()]).await.unwrap();
        assert_eq!((v["failed"].as_u64(), v["left"].as_u64()), (Some(1), Some(0)), "{v}");
        assert_eq!(db.outlet_feeds().await.unwrap()[&dead.home].2, 1);
    }

    #[test]
    fn warc_records() {
        let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html lang=\"fr\"><head><title>La banque centrale relève ses taux</title><meta name=\"description\" content=\"Une hausse attendue.\"></head><body>x</body></html>";
        let warc = format!(
            "WARC/1.0\r\nWARC-Type: request\r\nContent-Length: 3\r\n\r\nabc\r\n\r\nWARC/1.0\r\nWARC-Type: response\r\nWARC-Target-URI: https://www.lemonde.fr/economie/article/2026/12/15/taux.html\r\nWARC-Date: 2026-12-15T08:01:57Z\r\nContent-Length: {}\r\n\r\n{html}\r\n\r\n",
            html.len()
        );
        let mut r = std::io::BufReader::new(warc.as_bytes());
        let rec = next_record(&mut r).unwrap().unwrap();
        assert!(next_record(&mut r).unwrap().is_none());
        let it = item_from_record(&rec, &HashMap::new(), 1_797_400_000).unwrap();
        assert_eq!(it.title, "La banque centrale relève ses taux");
        assert_eq!(it.summary, "Une hausse attendue.");
        assert_eq!((it.country.as_str(), it.lang.as_str()), ("france", "fr"));
        assert_eq!(it.published, 1_797_321_717);
    }
}
