//! PostgreSQL storage (database `news`, role `news`, apps/postgresql).
//!
//! Times are unix seconds (BIGINT). Members are billing's per-service subjects:
//! no account numbers, keys, names or e-mail addresses are stored here.
//!
//! Retention (retention job, hourly): a story lives `RETENTION_DAYS` (365), is then
//! archived for `ARCHIVE_GRACE_DAYS` (30), during which any member can recover it
//! for another year, and is then deleted with its comments and translations.

use deadpool_postgres::{GenericClient, Manager, ManagerConfig, Pool, RecyclingMethod};
use serde_json::Value;
use tokio_postgres::NoTls;
use tokio_postgres::Row;


mod auth;
mod builds;
mod index;
mod migrations;
mod notes;
mod records;
mod runs;
mod stories;

pub use runs::RunQuery;

use migrations::MIGRATIONS;

pub type Result<T> = std::result::Result<T, String>;


pub(super) fn e<E: std::fmt::Display + std::fmt::Debug>(x: E) -> String {
    // tokio-postgres' Display is just "db error"; Debug carries the server message.
    let d = x.to_string();
    if d == "db error" { format!("{x:?}") } else { d }
}

/// One kept answer in fetch_cache; `body` is gzipped.
pub use gentle_crawl::StoredFetch as CachedFetch;

/// One amount an agent was asked to pay (agent_charges, src/lightning.rs). Its `item`
/// is the row's kind.
pub use mcp_open_access::payment::Charge;


/// One change to a story, for `story_log` (see Db::log_change).
#[derive(Debug, Default)]
pub struct LogEntry<'a> {
    pub story: &'a str,
    pub at: i64,
    pub subject: &'a str,
    pub kind: &'a str,
    pub title: &'a str,
    pub detail: &'a str,
    pub anchor: &'a str,
    pub removed: &'a str,
    pub added: &'a str,
    pub analysis: Option<i64>,
    pub model: &'a str,
    /// The agent that made it, when it proved who it is (src/auth/agent.rs).
    pub agent: &'a str,
}


#[derive(Clone)]
pub struct Db {
    pub(super) pool: Pool,
}

#[derive(Debug, Clone)]
pub struct StoryRow {
    pub id: String,
    pub kind: String,
    pub topic: String,
    pub trend: String,
    pub data: Value,
    pub sig: String,
    pub created: i64,
    pub kept_until: i64,
    pub archived: Option<i64>,
}


pub(super) fn story_row(r: &Row) -> StoryRow {
    StoryRow {
        id: r.get("id"),
        kind: r.get("kind"),
        topic: r.get("topic"),
        trend: r.get("trend"),
        data: r.get("data"),
        sig: r.get("sig"),
        created: r.get("created"),
        kept_until: r.get("kept_until"),
        archived: r.get("archived"),
    }
}

#[derive(Debug, Clone)]
pub struct Member {
    pub plan: String,
    pub paid_until: i64,
    pub auto_renew: bool,
}

pub struct NewStory<'a> {
    pub id: &'a str,
    pub kind: &'a str,
    pub topic: &'a str,
    pub trend: &'a str,
    pub skey: &'a str,
    pub title: &'a str,
    pub data: &'a Value,
    pub by: Option<&'a str>,
}

/// One story build (table builds).
#[derive(Debug, Clone, Default)]
pub struct BuildRow {
    pub id: String,
    pub kind: String,
    pub subject: Option<String>,
    pub title: String,
    pub seed: Value,
    pub finish: Value,
    pub stage: String,
    pub state: Value,
    pub status: String,
    pub doing: Value,
    pub error: Option<String>,
    pub story_id: Option<String>,
    pub created: i64,
    pub updated: i64,
}


impl Db {
    pub async fn connect(url: &str, pool_size: usize) -> Result<Self> {
        let pg: tokio_postgres::Config = url.parse().map_err(|e| format!("DATABASE_URL: {e}"))?;
        let mgr = Manager::from_config(
            pg,
            NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(mgr)
            .max_size(pool_size)
            .runtime(deadpool_postgres::Runtime::Tokio1)
            .build()
            .map_err(e)?;
        Ok(Db { pool })
    }

    /// For /readyz, which the kubelet gives one second. When every pooled connection is
    /// busy (the feed reader at work), the database is plainly reachable, so a short
    /// wait that runs out still counts as ready; only a failed connect or query doesn't.
    pub async fn ping(&self) -> Result<()> {
        let wait = deadpool_postgres::Timeouts {
            wait: Some(std::time::Duration::from_millis(300)),
            create: Some(std::time::Duration::from_millis(600)),
            recycle: Some(std::time::Duration::from_millis(300)),
        };
        let c = match self.pool.timeout_get(&wait).await {
            Ok(c) => c,
            Err(deadpool_postgres::PoolError::Timeout(deadpool_postgres::TimeoutType::Wait)) => return Ok(()),
            Err(err) => return Err(e(err)),
        };
        tokio::time::timeout(std::time::Duration::from_millis(600), c.query_one("SELECT 1", &[]))
            .await
            .map_err(|_| "database did not answer in time".to_string())?
            .map_err(e)?;
        Ok(())
    }

    pub async fn migrate(&self) -> Result<()> {
        let mut c = self.pool.get().await.map_err(e)?;
        let tx = c.transaction().await.map_err(e)?;
        tx.execute("SELECT pg_advisory_xact_lock(724_118_101)", &[])
            .await
            .map_err(e)?;
        tx.batch_execute("CREATE TABLE IF NOT EXISTS schema_version (version INT PRIMARY KEY)")
            .await
            .map_err(e)?;
        let v: i32 = tx
            .query_one("SELECT COALESCE(MAX(version), 0) FROM schema_version", &[])
            .await
            .map_err(e)?
            .get(0);
        for (i, m) in MIGRATIONS.iter().enumerate().skip(v as usize) {
            tx.batch_execute(m).await.map_err(e)?;
            tx.execute(
                "INSERT INTO schema_version (version) VALUES ($1)",
                &[&(i as i32 + 1)],
            )
            .await
            .map_err(e)?;
        }
        tx.commit().await.map_err(e)
    }

    /// Session-level advisory lock held by one connection while the edition runs.
    /// Returns None when another pod already runs it.
    pub async fn try_lock(&self, key: i64) -> Result<Option<deadpool_postgres::Object>> {
        let c = self.pool.get().await.map_err(e)?;
        let got: bool = c
            .query_one("SELECT pg_try_advisory_lock($1)", &[&key])
            .await
            .map_err(e)?
            .get(0);
        Ok(got.then_some(c))
    }

    pub async fn unlock(c: deadpool_postgres::Object, key: i64) {
        let _ = c.execute("SELECT pg_advisory_unlock($1)", &[&key]).await;
    }
}

#[cfg(test)]
pub(crate) mod pg_tests {
    //! Run against a throwaway database: NEWS_TEST_DATABASE_URL=postgres://… cargo test
    use super::*;
    use serde_json::json;

    // The tests share one database: run them one at a time.
    pub(crate) static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub(crate) async fn db() -> Option<Db> {
        let url = std::env::var("NEWS_TEST_DATABASE_URL").ok()?;
        let db = Db::connect(&url, 4).await.expect("connect");
        let c = db.pool.get().await.unwrap();
        c.batch_execute(
            "DROP TABLE IF EXISTS agent_steps, agent_runs, agent_record, note_limits, payment_replays, x402_tips, agent_charges, story_log, oauth_grants, oauth_clients, passes, builds, analyses, fetch_cache, admin_codes, admins, news_items, outlet_feeds, claim_votes, votes, comments, usage, members, kv, translations, editions, jobs, stories, schema_version CASCADE",
        )
        .await
        .unwrap();
        drop(c);
        db.migrate().await.expect("migrate");
        db.migrate().await.expect("migrate twice");
        Some(db)
    }

    fn story(id: &str) -> Value {
        json!({"id": id, "title": "T", "refs": []})
    }

    #[tokio::test]
    async fn retention_comments_votes_allowance() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        let d = story("a");
        let s = NewStory { id: "a", kind: "discussed", topic: "world", trend: "", skey: "k", title: "T", data: &d, by: Some("sub1") };
        db.insert_story(s, 1_000, 100).await.unwrap();
        assert_eq!(db.story_by_skey("k", 0).await.unwrap().unwrap().id, "a");
        let ledger = story("l");
        let l = NewStory { id: "l", kind: "edition", topic: "crypto", trend: "", skey: "l", title: "Ledger wallet flaw 100%", data: &ledger, by: None };
        db.insert_story(l, 1_000, 1_000_000).await.unwrap();
        assert_eq!(db.search("ledger FLAW", 10).await.unwrap()[0].id, "l");
        assert_eq!(db.search("100%", 10).await.unwrap().len(), 1);
        assert!(db.search("ledger rates", 10).await.unwrap().is_empty());
        assert!(db.search("_", 10).await.unwrap().is_empty());

        // Comments and one vote per member, never on one's own comment.
        let cid = db.add_comment("a", "sub1", "hello", "en", 1_001).await.unwrap();
        assert!(db.vote(cid, "sub1", 1).await.is_err());
        assert_eq!(db.vote(cid, "sub2", 1).await.unwrap(), Some((1, 0)));
        assert_eq!(db.vote(cid, "sub2", -1).await.unwrap(), Some((0, 1)));
        assert_eq!(db.vote(cid, "sub3", -1).await.unwrap(), Some((0, 2)));
        assert_eq!(db.vote(cid, "sub3", 0).await.unwrap(), Some((0, 1)));
        let list = db.comments("a", Some("sub2")).await.unwrap();
        assert_eq!(list[0]["vote"], -1);
        assert_eq!(list[0]["yours"], false);
        assert!(!db.delete_comment(cid, "sub2").await.unwrap());

        // A reader's own analysis, listed with its author, deletable by them only.
        let aid = db.add_analysis("a", "sub1", "research", "", "Who funds it", "Body", &json!([{"url": "https://x.example", "title": "X"}]), "my-model", "en", 1_002).await.unwrap();
        let an = db.analyses("a", Some("sub1")).await.unwrap();
        assert_eq!((an[0]["kind"].as_str(), an[0]["yours"].as_bool(), an[0]["model"].as_str()), (Some("research"), Some(true), Some("my-model")));
        assert!(db.add_analysis("a", "sub1", "rumour", "", "t", "b", &json!([]), "", "en", 1_002).await.is_err(), "unknown kind");
        let fix = db.add_analysis("a", "sub2", "correction", "provenance", "Ref 3 is a rewrite", "B", &json!([]), "m", "en", 1_003).await.unwrap();
        assert_eq!(db.analyses("a", None).await.unwrap()[1]["section"], "provenance");
        assert!(db.delete_analysis(fix, "sub2").await.unwrap());
        assert_eq!(db.recent_analysis_count("sub1", 1_000).await.unwrap(), 1);
        assert!(!db.delete_analysis(aid, "sub2").await.unwrap());
        assert!(db.delete_analysis(aid, "sub1").await.unwrap());

        // A note tied to one block, with its gist; revised in place; counted; logged.
        let nid = db.add_note("a", "sub1", "challenge", "", "Needs a primary source", "Long text", &json!([]), "m", "en", 1_004, "happened.1", "Two lines.", "https://agent.example").await.unwrap();
        let an = db.analyses("a", None).await.unwrap();
        assert_eq!((an[0]["anchor"].as_str(), an[0]["distilled"].as_str()), (Some("happened.1"), Some("Two lines.")));
        db.revise_analysis(nid, "challenge", "", "Needs a primary source", "Shorter", &json!([]), "m", "en", "happened.1", "One line.").await.unwrap();
        assert_eq!(db.analyses("a", None).await.unwrap()[0]["distilled"], "One line.");
        assert_eq!(db.note_counts(&["a".into(), "none".into()]).await.unwrap().get("a"), Some(&(1, 1, 1)));
        assert_eq!(db.analysis_meta(nid).await.unwrap().map(|m| m.2), Some("challenge".into()));
        db.log_change(&LogEntry { story: "a", at: 1_004, subject: "sub1", kind: "note", title: "Needs a primary source", anchor: "happened.1", analysis: Some(nid), ..Default::default() }).await;
        db.log_change(&LogEntry { story: "a", at: 1_004, kind: "distilled", detail: "Two lines.", analysis: Some(nid), ..Default::default() }).await;
        let log: Vec<Value> = db.story_log(Some("a"), 300).await.unwrap().into_iter().filter(|c| c["analysis"] == nid).collect();
        assert_eq!((log.len(), log[0]["kind"].as_str(), log[1]["by"].as_str()), (2, Some("note"), Some("")));
        assert_eq!(db.story_log(None, 10).await.unwrap()[0]["kind"], "distilled", "the site's log is newest first");
        assert!(db.add_note("a", "sub1", "edit", "", "t", "b", &json!([]), "", "en", 1_005, "happened.0", "", "").await.is_ok());
        // A note nobody decided on is found again, once more after it was revised.
        let q = db.add_note("a", "sub1", "evidence", "", "A filing", "It says so.", &json!([]), "m", "en", 1_100, "happened.0", "", "").await.unwrap();
        let said = |kind: &'static str, at: i64| LogEntry { story: "a", at, kind, analysis: Some(q), ..Default::default() };
        let waiting = async |to: i64| db.unreviewed_notes(1_100, to).await.unwrap().iter().map(|n| n.id).collect::<Vec<_>>();
        assert_eq!(waiting(1_100).await, [q]);
        db.log_change(&said("declined", 1_101)).await;
        assert!(waiting(1_200).await.is_empty(), "decided");
        db.log_change(&said("revised", 1_110)).await;
        assert_eq!(waiting(1_110).await, [q], "revised since");
        assert!(waiting(1_105).await.is_empty(), "too fresh");
        db.incorporate(q, Some("agent"), 1_120).await.unwrap();
        assert!(waiting(1_200).await.is_empty(), "in the story");
        // The story is rebuilt: its blocks are others now, so the note stands beside all of it.
        assert!(db.story_additions("a").await.unwrap().iter().any(|n| n["id"] == q));
        db.loosen_notes("a").await.unwrap();
        assert!(!db.story_additions("a").await.unwrap().iter().any(|n| n["id"] == q));
        assert!(db.analyses("a", None).await.unwrap().iter().any(|n| n["id"] == q && n["anchor"] == ""));
        assert!(db.delete_analysis(q, "sub1").await.unwrap());
        // Only an editor adopts a refinement of the method, never the agent that reviews notes.
        let m = db.add_note("a", "sub1", "method", "", "A test", "Ask who gains.", &json!([]), "m", "en", 1_130, "", "", "").await.unwrap();
        db.incorporate(m, Some("agent"), 1_131).await.unwrap();
        assert!(!db.method_refinements().await.unwrap().iter().any(|r| r.contains("who gains")));
        db.incorporate(m, Some("sub9"), 1_132).await.unwrap();
        assert!(db.method_refinements().await.unwrap().iter().any(|r| r.contains("who gains")));
        assert!(db.delete_analysis(m, "sub1").await.unwrap());
        assert!(db.delete_analysis(nid, "sub1").await.unwrap());

        // Allowance stops at the limit and refunds.
        for _ in 0..2 {
            assert!(db.use_allowance("sub1", "2026-12", "discuss", 2).await.unwrap());
        }
        assert!(!db.use_allowance("sub1", "2026-12", "discuss", 2).await.unwrap());
        db.refund_allowance("sub1", "2026-12", "discuss").await.unwrap();
        assert!(db.use_allowance("sub1", "2026-12", "discuss", 2).await.unwrap());

        // Past its keep date the story is archived, then recoverable, then deleted.
        assert_eq!(db.retention(1_200, 50, 10_000).await.unwrap(), (1, 0));
        assert!(db.story("a").await.unwrap().unwrap().archived.is_some());
        assert!(db.recover("a", 2_000).await.unwrap());
        assert_eq!(db.retention(1_300, 50, 10_000).await.unwrap(), (0, 0));
        assert_eq!(db.retention(2_100, 50, 10_000).await.unwrap(), (1, 0));
        assert_eq!(db.retention(2_200, 50, 10_000).await.unwrap(), (0, 1));
        assert!(db.story("a").await.unwrap().is_none());
        assert!(db.comments("a", None).await.unwrap().is_empty(), "comments go with the story");
        assert!(db.analyses("a", None).await.unwrap().is_empty(), "so do readers' analyses");
    }

    #[tokio::test]
    async fn memberships_and_renewal() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        let until = db.extend_member("s", "month", 100, 1_000).await.unwrap();
        assert_eq!(until, 1_100);
        assert_eq!(db.extend_member("s", "month", 100, 1_050).await.unwrap(), 1_200, "stacks from the end");
        // Not due yet.
        let r = db.renew_if_due("s", 1_150, |_| (5, 100), |_| async { true }).await.unwrap();
        assert_eq!(r, None);
        // Due, charge fails: auto-renew switches off.
        let r = db.renew_if_due("s", 1_300, |_| (5, 100), |_| async { false }).await.unwrap();
        assert_eq!(r, None);
        assert!(!db.member("s").await.unwrap().unwrap().auto_renew);
        db.set_auto_renew("s", true).await.unwrap();
        let r = db.renew_if_due("s", 1_300, |_| (5, 100), |_| async { true }).await.unwrap();
        assert_eq!(r, Some(1_400));
    }

    #[tokio::test]
    async fn admins_and_codes() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        assert!(!db.is_admin("a").await.unwrap());
        db.add_admin_code("h1", 100, "cli", 10).await.unwrap();
        assert_eq!(db.claim_admin_code("h1", 101).await.unwrap(), None, "expired");
        db.add_admin_code("h2", 100, "cli", 10).await.unwrap();
        assert_eq!(db.claim_admin_code("h2", 50).await.unwrap().as_deref(), Some("cli"));
        assert_eq!(db.claim_admin_code("h2", 51).await.unwrap(), None, "used once");
        assert!(db.add_admin("a", "cli", 50).await.unwrap());
        assert!(!db.add_admin("a", "cli", 51).await.unwrap(), "already");
        assert!(db.is_admin("a").await.unwrap());
        assert!(!db.remove_admin("a").await.unwrap(), "never the last admin");
        db.add_admin("b", "a", 60).await.unwrap();
        assert!(db.remove_admin("a").await.unwrap());
        assert_eq!(db.admins().await.unwrap().iter().map(|a| a.0.clone()).collect::<Vec<_>>(), vec!["b"]);
    }

    #[tokio::test]
    async fn local_index_search() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        let now = crate::now();
        let item = |url: &str, country: &str, lang: &str, title: &str, age: i64| crate::crawl::index::NewsItem {
            url: url.into(),
            source: "Test".into(),
            country: country.into(),
            lang: lang.into(),
            title: title.into(),
            summary: String::new(),
            published: now - age,
            seen: now,
            via: "rss".into(),
        };
        let items = vec![
            item("https://a.example/1", "france", "fr", "Ledger corrige une faille de portefeuille", 3_600),
            item("https://b.example/2", "japan", "ja", "レジャーのウォレットに脆弱性", 7_200),
            item("https://c.example/3", "united states", "en", "Ledger patches wallet flaw found by researchers", 600),
            item("https://d.example/4", "united states", "en", "Wallet makers face new rules", 600),
            item("https://e.example/5", "united states", "en", "Ledger wallet news from last month", 40 * 86_400),
        ];
        assert_eq!(db.insert_items(&items).await.unwrap(), 5);
        assert_eq!(db.insert_items(&items).await.unwrap(), 0, "same urls are not stored twice");

        let s = |q: &'static str, c: &'static str, l: &'static str| crate::crawl::index::search(&db, q, c, l, "1w", 10);
        let urls = |v: Vec<crate::crawl::index::NewsItem>| v.into_iter().map(|i| i.url).collect::<Vec<_>>();
        assert_eq!(urls(s("ledger wallet flaw", "", "").await.unwrap()), vec!["https://c.example/3"]);
        // Every word together finds nothing: the first two groups do.
        assert_eq!(urls(s("ledger wallet taproot", "", "en").await.unwrap()), vec!["https://c.example/3"]);
        assert_eq!(urls(s("(ledger OR faille) portefeuille", "france", "").await.unwrap()), vec!["https://a.example/1"]);
        assert_eq!(urls(s("脆弱性", "", "ja").await.unwrap()), vec!["https://b.example/2"]);
        assert!(s("ledger", "japan", "").await.unwrap().is_empty(), "country filter");
        assert_eq!(db.prune_items(now - 7 * 86_400).await.unwrap(), 1);
        let st = db.index_stats(now).await.unwrap();
        assert_eq!(st["items"], 4);
    }

    #[tokio::test]
    async fn fetch_cache_keeps_and_prunes() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        let row = |at: i64| CachedFetch { final_url: "https://a.example/f".into(), content_type: "application/rss+xml".into(), etag: Some("\"x\"".into()), modified: None, body: vec![1, 2, 3], fetched: at };
        db.fetch_cache_put("https://a.example/f", &row(100), 3).await.unwrap();
        db.fetch_cache_put("https://b.example/g", &row(5_000), 3).await.unwrap();
        let got = db.fetch_cache_get("https://a.example/f").await.unwrap().unwrap();
        assert_eq!((got.fetched, got.etag.as_deref(), got.body), (100, Some("\"x\""), vec![1, 2, 3]));
        db.fetch_cache_put("https://a.example/f", &row(200), 3).await.unwrap();
        assert_eq!(db.fetch_cache_get("https://a.example/f").await.unwrap().unwrap().fetched, 200);
        assert_eq!(db.fetch_cache_stats().await.unwrap().0, 2);
        assert_eq!(db.fetch_cache_prune(1_000).await.unwrap(), 1);
        assert!(db.fetch_cache_get("https://a.example/f").await.unwrap().is_none());
        assert_eq!(db.fetch_cache_stats().await.unwrap(), (1, 3, 3, Some(5_000)));
    }

    #[tokio::test]
    async fn translation_claims() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        let d = story("t");
        db.insert_story(NewStory { id: "t", kind: "edition", topic: "", trend: "", skey: "", title: "T", data: &d, by: None }, 10, 100)
            .await
            .unwrap();
        assert!(db.claim_translation("t", "ja", "s1", 10).await.unwrap());
        assert!(!db.claim_translation("t", "ja", "s1", 11).await.unwrap(), "already pending");
        db.finish_translation("t", "ja", "s1", Some(&json!({"title": "x"})), 12).await.unwrap();
        assert!(!db.claim_translation("t", "ja", "s1", 13).await.unwrap(), "done");
        assert!(db.claim_translation("t", "ja", "s2", 14).await.unwrap(), "story changed");
    }
    #[tokio::test]
    async fn the_open_mcp_member_fits_the_plan_check() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        // ensure_open runs at start-up: a plan the table refuses stops the server.
        assert!(db.grant_member(crate::auth::access::OPEN, "open-mcp", 1_000, 10).await.is_err());
        db.grant_member(crate::auth::access::OPEN, "pass", 1_000, 10).await.unwrap();
        assert_eq!(db.member(crate::auth::access::OPEN).await.unwrap().unwrap().plan, "pass");
    }
    #[tokio::test]
    async fn passes_and_granted_members() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        db.add_pass("h", "pass:a", "judges", 1_000, "cli", 10).await.unwrap();
        db.grant_member("pass:a", "pass", 1_000, 10).await.unwrap();
        assert_eq!(db.pass_by_hash("h", 500).await.unwrap(), Some(("pass:a".into(), 1_000)));
        assert_eq!(db.pass_by_hash("h", 1_000).await.unwrap(), None, "expired");
        assert_eq!(db.active_passes(500).await.unwrap(), 1);
        let m = db.member("pass:a").await.unwrap().unwrap();
        assert_eq!((m.plan.as_str(), m.paid_until, m.auto_renew), ("pass", 1_000, false));
        db.grant_member("pass:a", "pass", 900, 20).await.unwrap();
        assert_eq!(db.member("pass:a").await.unwrap().unwrap().paid_until, 1_000, "never shortened by a grant");
        assert!(db.pass_live("pass:a", 500).await.unwrap());
        assert!(db.revoke_pass("pass:a", 600).await.unwrap());
        assert!(!db.pass_live("pass:a", 650).await.unwrap(), "revoked");
        assert_eq!(db.pass_by_hash("h", 650).await.unwrap(), None, "revoked");
        assert_eq!(db.member("pass:a").await.unwrap().unwrap().paid_until, 600);
        assert!(!db.revoke_pass("pass:none", 600).await.unwrap());
    }
}
