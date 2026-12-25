//! PostgreSQL storage (database `news`, role `news`, apps/postgresql).
//!
//! Times are unix seconds (BIGINT). Members are billing's per-service subjects:
//! no account numbers, keys, names or e-mail addresses are stored here.
//!
//! Retention (retention job, hourly): a story lives `RETENTION_DAYS` (365), is then
//! archived for `ARCHIVE_GRACE_DAYS` (30), during which any member can recover it
//! for another year, and is then deleted with its comments and translations.

use deadpool_postgres::{GenericClient, Manager, ManagerConfig, Pool, RecyclingMethod};
use serde_json::{Value, json};
use tokio_postgres::NoTls;
use tokio_postgres::Row;

pub type Result<T> = std::result::Result<T, String>;

fn e<E: std::fmt::Display + std::fmt::Debug>(x: E) -> String {
    // tokio-postgres' Display is just "db error"; Debug carries the server message.
    let d = x.to_string();
    if d == "db error" { format!("{x:?}") } else { d }
}

const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE stories (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('edition', 'discussed')),
    topic       TEXT NOT NULL DEFAULT '',
    trend       TEXT NOT NULL DEFAULT '',
    skey        TEXT NOT NULL DEFAULT '',
    title       TEXT NOT NULL,
    data        JSONB NOT NULL,
    sig         TEXT NOT NULL,
    by_subject  TEXT,
    created     BIGINT NOT NULL,
    kept_until  BIGINT NOT NULL,
    archived    BIGINT
);
CREATE INDEX stories_live ON stories (created DESC) WHERE archived IS NULL;
CREATE INDEX stories_topic ON stories (topic, created DESC) WHERE archived IS NULL;
CREATE INDEX stories_trend ON stories (trend, created DESC) WHERE archived IS NULL;
CREATE INDEX stories_skey ON stories (skey, created DESC);
CREATE INDEX stories_archived ON stories (archived) WHERE archived IS NOT NULL;

CREATE TABLE editions (
    id       BIGSERIAL PRIMARY KEY,
    created  BIGINT NOT NULL,
    label    TEXT NOT NULL,
    ids      JSONB NOT NULL
);

CREATE TABLE translations (
    story_id  TEXT NOT NULL REFERENCES stories (id) ON DELETE CASCADE,
    lang      TEXT NOT NULL,
    sig       TEXT NOT NULL,
    status    TEXT NOT NULL CHECK (status IN ('pending', 'done', 'failed')),
    data      JSONB,
    updated   BIGINT NOT NULL,
    PRIMARY KEY (story_id, lang)
);

CREATE TABLE kv (
    k        TEXT PRIMARY KEY,
    v        JSONB NOT NULL,
    updated  BIGINT NOT NULL
);

CREATE TABLE members (
    subject     TEXT PRIMARY KEY,
    plan        TEXT NOT NULL CHECK (plan IN ('month', 'year')),
    paid_until  BIGINT NOT NULL,
    auto_renew  BOOLEAN NOT NULL DEFAULT TRUE,
    created     BIGINT NOT NULL
);

CREATE TABLE usage (
    subject  TEXT NOT NULL,
    period   TEXT NOT NULL,
    kind     TEXT NOT NULL,
    n        INT NOT NULL CHECK (n >= 0),
    PRIMARY KEY (subject, period, kind)
);

CREATE TABLE comments (
    id        BIGSERIAL PRIMARY KEY,
    story_id  TEXT NOT NULL REFERENCES stories (id) ON DELETE CASCADE,
    subject   TEXT NOT NULL,
    body      TEXT NOT NULL CHECK (char_length(body) BETWEEN 1 AND 2000),
    lang      TEXT NOT NULL DEFAULT '',
    created   BIGINT NOT NULL,
    likes     INT NOT NULL DEFAULT 0,
    dislikes  INT NOT NULL DEFAULT 0
);
CREATE INDEX comments_story ON comments (story_id, created);

CREATE TABLE votes (
    comment_id  BIGINT NOT NULL REFERENCES comments (id) ON DELETE CASCADE,
    subject     TEXT NOT NULL,
    v           SMALLINT NOT NULL CHECK (v IN (-1, 1)),
    PRIMARY KEY (comment_id, subject)
);

CREATE TABLE jobs (
    id        TEXT PRIMARY KEY,
    kind      TEXT NOT NULL,
    subject   TEXT,
    status    TEXT NOT NULL CHECK (status IN ('running', 'done', 'failed')),
    step      TEXT NOT NULL DEFAULT '',
    story_id  TEXT,
    error     TEXT,
    created   BIGINT NOT NULL,
    updated   BIGINT NOT NULL
);
"#, r#"
-- Members agreeing or disagreeing with a truth-check verdict (claim index idx).
CREATE TABLE claim_votes (
    story_id  TEXT NOT NULL REFERENCES stories (id) ON DELETE CASCADE,
    idx       INT NOT NULL CHECK (idx >= 0 AND idx < 16),
    subject   TEXT NOT NULL,
    v         SMALLINT NOT NULL CHECK (v IN (-1, 1)),
    at        BIGINT NOT NULL,
    PRIMARY KEY (story_id, idx, subject)
);
"#, r#"
-- The local news index (src/index.rs): what each outlet's feed last gave, and
-- the headlines and publisher summaries read from it. No article text is kept.
CREATE TABLE outlet_feeds (
    home     TEXT PRIMARY KEY,
    feed     TEXT,
    ok_at    BIGINT,
    fails    INT NOT NULL DEFAULT 0,
    next_at  BIGINT NOT NULL DEFAULT 0,
    error    TEXT NOT NULL DEFAULT '',
    items    INT NOT NULL DEFAULT 0
);
CREATE TABLE news_items (
    url        TEXT PRIMARY KEY,
    source     TEXT NOT NULL,
    country    TEXT NOT NULL DEFAULT '',
    lang       TEXT NOT NULL DEFAULT '',
    title      TEXT NOT NULL,
    summary    TEXT NOT NULL DEFAULT '',
    published  BIGINT NOT NULL,
    seen       BIGINT NOT NULL,
    via        TEXT NOT NULL DEFAULT 'rss',
    tsv        TSVECTOR GENERATED ALWAYS AS (to_tsvector('simple', title || ' ' || summary)) STORED
);
CREATE INDEX news_items_tsv ON news_items USING GIN (tsv);
CREATE INDEX news_items_published ON news_items (published DESC);
CREATE INDEX news_items_country ON news_items (country, published DESC);
CREATE INDEX news_items_lang ON news_items (lang, published DESC);
"#, r#"
CREATE TABLE admins (
    subject   TEXT PRIMARY KEY,
    added     BIGINT NOT NULL,
    added_by  TEXT NOT NULL DEFAULT ''
);
-- One-time codes that make the signed-in member who enters them an admin.
-- Only a hash is stored.
CREATE TABLE admin_codes (
    hash     TEXT PRIMARY KEY,
    expires  BIGINT NOT NULL,
    made_by  TEXT NOT NULL DEFAULT ''
);
"#, r#"
-- Everything read from news sites, Google News, Google Trends and the trend
-- sources, kept so it is read from here instead of fetched again, and deleted
-- after the admin page's number of days (30 by default). Bodies are gzipped.
CREATE TABLE fetch_cache (
    url           TEXT PRIMARY KEY,
    final_url     TEXT NOT NULL,
    content_type  TEXT NOT NULL DEFAULT '',
    etag          TEXT,
    modified      TEXT,
    body          BYTEA NOT NULL,
    size          INT NOT NULL,
    fetched       BIGINT NOT NULL
);
CREATE INDEX fetch_cache_fetched ON fetch_cache (fetched);
"#, r#"
-- Readers' own analyses of a story, written with their own AI model (over MCP,
-- the page's assistant, or by hand) and published under their handle. The site
-- pays nothing for them. claim_votes stays for old stories but is no longer used.
CREATE TABLE analyses (
    id        BIGSERIAL PRIMARY KEY,
    story_id  TEXT NOT NULL REFERENCES stories (id) ON DELETE CASCADE,
    subject   TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('analysis', 'research', 'sentiment', 'factcheck')),
    title     TEXT NOT NULL CHECK (char_length(title) BETWEEN 1 AND 200),
    body      TEXT NOT NULL CHECK (char_length(body) BETWEEN 1 AND 12000),
    links     JSONB NOT NULL DEFAULT '[]',
    model     TEXT NOT NULL DEFAULT '',
    lang      TEXT NOT NULL DEFAULT '',
    created   BIGINT NOT NULL
);
CREATE INDEX analyses_story ON analyses (story_id, created);
"#, r#"
-- A reader's analysis may improve one section of a story's signals.
ALTER TABLE analyses DROP CONSTRAINT analyses_kind_check;
ALTER TABLE analyses ADD CONSTRAINT analyses_kind_check
    CHECK (kind IN ('analysis', 'research', 'sentiment', 'factcheck', 'correction'));
ALTER TABLE analyses ADD COLUMN section TEXT NOT NULL DEFAULT '';
"#, r#"
-- A reader's analysis can become part of the story itself: at once when the
-- story's own author wrote it, or when an admin adds it. It stays in this table
-- (the story's saved data is not changed, so rebuilds and translations keep it).
ALTER TABLE analyses ADD COLUMN incorporated BIGINT;
ALTER TABLE analyses ADD COLUMN incorporated_by TEXT NOT NULL DEFAULT '';
"#, r#"
-- Labels written into an analysis (rhetoric.rs) make it a little longer than its
-- author's 12,000 characters.
ALTER TABLE analyses DROP CONSTRAINT IF EXISTS analyses_body_check;
ALTER TABLE analyses ADD CONSTRAINT analyses_body_check CHECK (char_length(body) BETWEEN 1 AND 16000);
"#, r#"
-- Readers may propose refinements to the site's one analysis method (rhetoric.rs);
-- the ones editors adopt apply to every analysis after it.
ALTER TABLE analyses DROP CONSTRAINT analyses_kind_check;
ALTER TABLE analyses ADD CONSTRAINT analyses_kind_check
    CHECK (kind IN ('analysis', 'research', 'sentiment', 'factcheck', 'correction', 'method'));
"#, r#"
-- A story's build, stage by stage (pipeline.rs): the articles found and read,
-- then those from rival countries, then each model pass, saved as it ends, so a
-- build that failed or was cut off resumes from the first stage not yet done.
-- `doing` says what it is doing right now; `finish` how the story is saved.
CREATE TABLE builds (
    id        TEXT PRIMARY KEY,
    kind      TEXT NOT NULL,
    subject   TEXT,
    title     TEXT NOT NULL DEFAULT '',
    seed      JSONB NOT NULL,
    finish    JSONB NOT NULL DEFAULT '{}',
    stage     TEXT NOT NULL DEFAULT '',
    state     JSONB NOT NULL DEFAULT '{}',
    status    TEXT NOT NULL CHECK (status IN ('running', 'failed', 'done')),
    doing     JSONB NOT NULL DEFAULT '{}',
    error     TEXT,
    story_id  TEXT,
    created   BIGINT NOT NULL,
    updated   BIGINT NOT NULL
);
CREATE INDEX builds_open ON builds (status, updated);
"#, r#"
-- Guest passes: sign-ins that need no billing account, for judges, testers and
-- a site run on its own. Each pass is a member until it expires; its holder's
-- model calls come from the house key within the members' allowance. Only a
-- hash of the code is stored.
CREATE TABLE IF NOT EXISTS passes (
    hash      TEXT PRIMARY KEY,
    subject   TEXT NOT NULL UNIQUE,
    label     TEXT NOT NULL DEFAULT '',
    expires   BIGINT NOT NULL,
    made_by   TEXT NOT NULL DEFAULT '',
    created   BIGINT NOT NULL
);
-- The owner and guest passes are members with no paid plan behind them.
ALTER TABLE members DROP CONSTRAINT IF EXISTS members_plan_check;
ALTER TABLE members ADD CONSTRAINT members_plan_check CHECK (plan IN ('month', 'year', 'owner', 'pass'));
"#, r#"
-- A story translation may be partial: the texts translated so far are kept
-- (data.trDone lists their paths), and the rest is sent later and merged.
ALTER TABLE translations DROP CONSTRAINT IF EXISTS translations_status_check;
ALTER TABLE translations ADD CONSTRAINT translations_status_check CHECK (status IN ('pending', 'done', 'failed', 'partial'));
"#, r#"
CREATE TABLE oauth_clients (
    id            TEXT PRIMARY KEY,
    name          TEXT NOT NULL,
    redirect_uris JSONB NOT NULL,
    secret_hash   TEXT,
    created       BIGINT NOT NULL
);
CREATE TABLE oauth_grants (
    id        TEXT PRIMARY KEY,
    client_id TEXT NOT NULL REFERENCES oauth_clients (id) ON DELETE CASCADE,
    subject   TEXT NOT NULL,
    gen       INT NOT NULL DEFAULT 0,
    created   BIGINT NOT NULL,
    used      BIGINT NOT NULL,
    expires   BIGINT NOT NULL
);
CREATE INDEX oauth_grants_subject ON oauth_grants (subject);
"#, r#"
-- A reader's note is anchored to one block of the story (a point, an argument,
-- a paragraph: "happened.2", "caseFor.0.rebuttal") and carries the short version
-- the reader's assistant distilled from it. An "edit" replaces its block's text in
-- the article, as a wiki edit, and can be reverted.
ALTER TABLE analyses ADD COLUMN IF NOT EXISTS anchor TEXT NOT NULL DEFAULT '';
ALTER TABLE analyses ADD COLUMN IF NOT EXISTS distilled TEXT NOT NULL DEFAULT '';
ALTER TABLE analyses DROP CONSTRAINT IF EXISTS analyses_kind_check;
ALTER TABLE analyses ADD CONSTRAINT analyses_kind_check
    CHECK (kind IN ('analysis', 'research', 'sentiment', 'factcheck', 'correction', 'method', 'challenge', 'evidence', 'edit'));
-- Every change to a story, newest last: who made it, what it removed and added.
-- The revision history and the agent log read it.
CREATE TABLE IF NOT EXISTS story_log (
    id        BIGSERIAL PRIMARY KEY,
    story_id  TEXT NOT NULL REFERENCES stories (id) ON DELETE CASCADE,
    at        BIGINT NOT NULL,
    subject   TEXT NOT NULL DEFAULT '',
    kind      TEXT NOT NULL,
    title     TEXT NOT NULL DEFAULT '',
    detail    TEXT NOT NULL DEFAULT '',
    anchor    TEXT NOT NULL DEFAULT '',
    removed   TEXT NOT NULL DEFAULT '',
    added     TEXT NOT NULL DEFAULT '',
    analysis  BIGINT,
    model     TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS story_log_story ON story_log (story_id, at);
CREATE INDEX IF NOT EXISTS story_log_at ON story_log (at);
"#, r#"
-- When the reviewing agent merges a note, it works the note into its block: the
-- block's new text, citing the story's sources as [n] and the note's links as [L1].
ALTER TABLE analyses ADD COLUMN IF NOT EXISTS merged_text TEXT NOT NULL DEFAULT '';
"#, r#"
-- A deep check sent from the chat, claim by claim with its links, runs past 16,000.
ALTER TABLE analyses DROP CONSTRAINT IF EXISTS analyses_body_check;
ALTER TABLE analyses ADD CONSTRAINT analyses_body_check CHECK (char_length(body) BETWEEN 1 AND 24000);
"#, r#"
-- What an agent is asked to pay to go past the free daily limits, over Lightning
-- (src/lightning.rs), and what it still has of it. `caller` is a keyed hash of its
-- address. The payment proof itself is never kept.
CREATE TABLE IF NOT EXISTS agent_charges (
    hash      TEXT PRIMARY KEY,
    caller    TEXT NOT NULL,
    kind      TEXT NOT NULL CHECK (kind IN ('discuss', 'ask')),
    invoice   TEXT NOT NULL,
    challenge JSONB NOT NULL,
    created   BIGINT NOT NULL,
    ends      BIGINT NOT NULL,
    paid_at   BIGINT,
    until     BIGINT NOT NULL DEFAULT 0,
    uses      INT NOT NULL CHECK (uses >= 0)
);
CREATE INDEX IF NOT EXISTS agent_charges_caller ON agent_charges (caller, kind);
"#];

/// One kept answer in fetch_cache; `body` is gzipped.
pub use gentle_crawl::StoredFetch as CachedFetch;

/// One amount an agent was asked to pay (agent_charges, src/lightning.rs).
#[derive(Clone, Debug)]
pub struct Charge {
    /// The Lightning payment hash, in hex.
    pub hash: String,
    /// BTCPay's id of the invoice.
    pub invoice: String,
    pub challenge: Value,
    /// When the invoice can't be paid any more.
    pub ends: i64,
    pub paid: bool,
}

impl Charge {
    fn of(r: &tokio_postgres::Row) -> Self {
        Charge { hash: r.get(0), invoice: r.get(1), challenge: r.get(2), ends: r.get(3), paid: r.get(4) }
    }
}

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
}

#[derive(Clone)]
pub struct Db {
    pool: Pool,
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

fn story_row(r: &Row) -> StoryRow {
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

const BUILD_COLS: &str = "id, kind, subject, title, seed, finish, stage, state, status, doing, error, story_id, created, updated";

fn build_row(r: &Row) -> BuildRow {
    BuildRow {
        id: r.get(0),
        kind: r.get(1),
        subject: r.get(2),
        title: r.get(3),
        seed: r.get(4),
        finish: r.get(5),
        stage: r.get(6),
        state: r.get(7),
        status: r.get(8),
        doing: r.get(9),
        error: r.get(10),
        story_id: r.get(11),
        created: r.get(12),
        updated: r.get(13),
    }
}

const STORY_COLS: &str = "id, kind, topic, trend, data, sig, created, kept_until, archived";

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

    // ── stories ────────────────────────────────────────────────────────────────

    pub async fn insert_story(&self, s: NewStory<'_>, now: i64, keep_secs: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let data = crate::util::no_nul(s.data);
        let sig = crate::util::sig(&data);
        c.execute(
            "INSERT INTO stories (id, kind, topic, trend, skey, title, data, sig, by_subject, created, kept_until)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
             ON CONFLICT (id) DO UPDATE SET data = EXCLUDED.data, sig = EXCLUDED.sig,
               title = EXCLUDED.title, topic = EXCLUDED.topic, trend = EXCLUDED.trend,
               archived = NULL, kept_until = GREATEST(stories.kept_until, EXCLUDED.kept_until)",
            &[
                &s.id, &s.kind, &s.topic, &s.trend, &s.skey, &s.title, &*data, &sig, &s.by,
                &now, &(now + keep_secs),
            ],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Replace a story's analysis with a fresh build (an admin refreshed its
    /// sources). Its id, kind, readers' additions and comments stay.
    pub async fn replace_story_data(&self, id: &str, title: &str, topic: &str, data: &Value) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let data = crate::util::no_nul(data);
        let sig = crate::util::sig(&data);
        c.execute("UPDATE stories SET data = $2, sig = $3, title = $4, topic = $5 WHERE id = $1", &[&id, &*data, &sig, &title, &topic]).await.map_err(e)?;
        Ok(())
    }

    pub async fn story(&self, id: &str) -> Result<Option<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(&format!("SELECT {STORY_COLS} FROM stories WHERE id = $1"), &[&id])
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(story_row))
    }

    /// A recent live story built from the same link or headline, to avoid rebuilding it.
    pub async fn story_by_skey(&self, skey: &str, since: i64) -> Result<Option<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE skey = $1 AND skey <> '' AND created >= $2
                     AND archived IS NULL ORDER BY created DESC LIMIT 1"
                ),
                &[&skey, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(story_row))
    }

    /// Every story not archived, newest first: its id only.
    pub async fn live_story_ids(&self) -> Result<Vec<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT id FROM stories WHERE archived IS NULL ORDER BY created DESC", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    pub async fn stories_by_ids(&self, ids: &[String]) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!("SELECT {STORY_COLS} FROM stories WHERE id = ANY($1) AND archived IS NULL"),
                &[&ids],
            )
            .await
            .map_err(e)?;
        let mut v: Vec<StoryRow> = rows.iter().map(story_row).collect();
        v.sort_by_key(|s| ids.iter().position(|i| *i == s.id).unwrap_or(usize::MAX));
        Ok(v)
    }

    /// Live stories, newest first, filtered by kind / topic / trend ("" = any).
    pub async fn list(
        &self,
        kind: &str,
        topic: &str,
        trend: &str,
        limit: i64,
        before: i64,
    ) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NULL
                     AND ($1 = '' OR kind = $1) AND ($2 = '' OR topic = $2) AND ($3 = '' OR trend = $3)
                     AND created < $4 ORDER BY created DESC LIMIT $5"
                ),
                &[&kind, &topic, &trend, &before, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// Live stories whose headline contains every word of `q`, newest first.
    pub async fn search(&self, q: &str, limit: i64) -> Result<Vec<StoryRow>> {
        let words: Vec<String> = q
            .split_whitespace()
            .take(6)
            .map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NULL
                     AND (title || ' ' || COALESCE(data->>'dek', '')) ILIKE ALL($1::TEXT[]) ORDER BY created DESC LIMIT $2"
                ),
                &[&words, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// Live stories whose analysis mentions any of `words`, those with the most of
    /// them first, then the newest: the candidates for a claim check (claims.rs).
    pub async fn mentioning(&self, words: &[String], limit: i64) -> Result<Vec<StoryRow>> {
        let pats: Vec<String> = words
            .iter()
            .map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        if pats.is_empty() {
            return Ok(vec![]);
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!("SELECT {STORY_COLS} FROM stories WHERE archived IS NULL AND data::text ILIKE ANY($1::TEXT[]) ORDER BY (SELECT count(*) FROM unnest($1::TEXT[]) AS p(w) WHERE data::text ILIKE p.w) DESC, created DESC LIMIT $2"),
                &[&pats, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    pub async fn archived(&self, limit: i64) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NOT NULL ORDER BY archived DESC LIMIT $1"
                ),
                &[&limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// A member keeps an archived (or ageing) story for another retention period.
    pub async fn recover(&self, id: &str, until: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "UPDATE stories SET archived = NULL, kept_until = GREATEST(kept_until, $2) WHERE id = $1",
                &[&id, &until],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    // ── editions, trends, misc state ───────────────────────────────────────────

    pub async fn add_edition(&self, label: &str, ids: &[String], now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO editions (created, label, ids) VALUES ($1, $2, $3) RETURNING id",
                &[&now, &label, &json!(ids)],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    /// The stories of an edition that is still being built.
    pub async fn set_edition_ids(&self, id: i64, ids: &[String]) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE editions SET ids = $2 WHERE id = $1", &[&id, &json!(ids)]).await.map_err(e)?;
        Ok(())
    }

    pub async fn latest_edition(&self) -> Result<Option<(i64, String, Vec<String>)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT created, label, ids FROM editions ORDER BY id DESC LIMIT 1", &[])
            .await
            .map_err(e)?;
        Ok(r.map(|r| {
            let ids: Value = r.get(2);
            (
                r.get(0),
                r.get(1),
                ids.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect(),
            )
        }))
    }

    // ── admins ─────────────────────────────────────────────────────────────────

    pub async fn is_admin(&self, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT 1 FROM admins WHERE subject = $1", &[&subject]).await.map_err(e)?.is_some())
    }

    /// (subject, added, added_by), oldest first.
    pub async fn admins(&self) -> Result<Vec<(String, i64, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT subject, added, added_by FROM admins ORDER BY added, subject", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    pub async fn add_admin(&self, subject: &str, by: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("INSERT INTO admins (subject, added, added_by) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING", &[&subject, &now, &by])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Remove an admin, never the last one, so the site always keeps one.
    pub async fn remove_admin(&self, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM admins WHERE subject = $1 AND (SELECT COUNT(*) FROM admins) > 1", &[&subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn add_admin_code(&self, hash: &str, expires: i64, by: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM admin_codes WHERE expires <= $1", &[&now]).await.map_err(e)?;
        c.execute("INSERT INTO admin_codes (hash, expires, made_by) VALUES ($1, $2, $3)", &[&hash, &expires, &by])
            .await
            .map_err(e)?;
        Ok(())
    }

    /// Use up a code: true once, for a code that exists and has not expired.
    /// Returns who made it.
    pub async fn claim_admin_code(&self, hash: &str, now: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("DELETE FROM admin_codes WHERE hash = $1 AND expires > $2 RETURNING made_by", &[&hash, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| r.get(0)))
    }

    // ── guest passes and the site owner (src/access.rs) ───────────────────────────

    pub async fn add_pass(&self, hash: &str, subject: &str, label: &str, expires: i64, by: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO passes (hash, subject, label, expires, made_by, created) VALUES ($1,$2,$3,$4,$5,$6)",
            &[&hash, &subject, &label, &expires, &by, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// The subject and end of a pass that has not expired.
    pub async fn pass_by_hash(&self, hash: &str, now: i64) -> Result<Option<(String, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT subject, expires FROM passes WHERE hash = $1 AND expires > $2", &[&hash, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    /// Whether the pass behind `subject` is still live (not expired or revoked).
    pub async fn pass_live(&self, subject: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT 1 FROM passes WHERE subject = $1 AND expires > $2", &[&subject, &now])
            .await
            .map_err(e)?;
        Ok(r.is_some())
    }

    /// Every pass, newest first: (subject, label, expires, made_by, created).
    pub async fn passes(&self) -> Result<Vec<(String, String, i64, String, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT subject, label, expires, made_by, created FROM passes ORDER BY created DESC", &[])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4))).collect())
    }

    pub async fn active_passes(&self, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_one("SELECT COUNT(*) FROM passes WHERE expires > $1", &[&now]).await.map_err(e)?.get(0))
    }

    /// End a pass now, and the membership that came with it.
    pub async fn revoke_pass(&self, subject: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("UPDATE passes SET expires = LEAST(expires, $2) WHERE subject = $1", &[&subject, &now])
            .await
            .map_err(e)?;
        c.execute("UPDATE members SET paid_until = LEAST(paid_until, $2), auto_renew = FALSE WHERE subject = $1", &[&subject, &now])
            .await
            .map_err(e)?;
        Ok(n > 0)
    }

    /// A membership that needs no charge (the owner, a guest pass): it lasts at
    /// least until `until`, and never renews itself.
    pub async fn grant_member(&self, subject: &str, plan: &str, until: i64, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO members (subject, plan, paid_until, auto_renew, created) VALUES ($1,$2,$3,FALSE,$4)
             ON CONFLICT (subject) DO UPDATE SET plan = EXCLUDED.plan, auto_renew = FALSE,
               paid_until = GREATEST(members.paid_until, EXCLUDED.paid_until)",
            &[&subject, &plan, &until, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    pub async fn kv_get(&self, k: &str) -> Result<Option<(Value, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT v, updated FROM kv WHERE k = $1", &[&k])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    pub async fn kv_set(&self, k: &str, v: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO kv (k, v, updated) VALUES ($1, $2, $3)
             ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v, updated = EXCLUDED.updated",
            &[&k, v, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Keep `v` under `k` only if nothing is there yet (a published translation is
    /// kept, never replaced). Whether it was added.
    pub async fn kv_add(&self, k: &str, v: &Value, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c.execute("INSERT INTO kv (k, v, updated) VALUES ($1, $2, $3) ON CONFLICT (k) DO NOTHING", &[&k, v, &now]).await.map_err(e)?;
        Ok(n == 1)
    }

    pub async fn kv_del(&self, k: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM kv WHERE k = $1", &[&k]).await.map_err(e)?;
        Ok(())
    }

    // ── OAuth (src/oauth.rs) ─────────────────────────────────────────────────────

    pub async fn oauth_client_add(&self, id: &str, name: &str, redirect_uris: &Value, secret_hash: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO oauth_clients (id, name, redirect_uris, secret_hash, created) VALUES ($1, $2, $3, $4, $5)",
            &[&id, &name, redirect_uris, &secret_hash, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// (name, redirect_uris, secret_hash)
    pub async fn oauth_client(&self, id: &str) -> Result<Option<(String, Vec<String>, Option<String>)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt("SELECT name, redirect_uris, secret_hash FROM oauth_clients WHERE id = $1", &[&id]).await.map_err(e)?;
        Ok(r.map(|r| {
            let uris: Value = r.get(1);
            let uris = uris.as_array().into_iter().flatten().filter_map(|u| u.as_str().map(String::from)).collect();
            (r.get(0), uris, r.get(2))
        }))
    }

    /// Clients registered more than a day ago that never got a grant.
    pub async fn oauth_prune(&self, now: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM oauth_grants WHERE expires < $1", &[&now]).await.map_err(e)?;
        c.execute(
            "DELETE FROM oauth_clients cl WHERE created < $1 AND NOT EXISTS (SELECT 1 FROM oauth_grants g WHERE g.client_id = cl.id)",
            &[&(now - 86_400)],
        )
        .await
        .map_err(e)
    }

    pub async fn oauth_grant_add(&self, id: &str, client_id: &str, subject: &str, now: i64, expires: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO oauth_grants (id, client_id, subject, gen, created, used, expires) VALUES ($1, $2, $3, 0, $4, $4, $5)",
            &[&id, &client_id, &subject, &now, &expires],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// (client_id, subject, gen) of a grant that has not expired.
    pub async fn oauth_grant(&self, id: &str, now: i64) -> Result<Option<(String, String, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT client_id, subject, gen FROM oauth_grants WHERE id = $1 AND expires > $2", &[&id, &now])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1), r.get(2))))
    }

    /// Moves a grant to its next refresh token, only from generation `gen`: false when
    /// another refresh got there first (the old token was used twice).
    pub async fn oauth_grant_turn(&self, id: &str, generation: i32, now: i64, expires: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "UPDATE oauth_grants SET gen = gen + 1, used = $3, expires = $4 WHERE id = $1 AND gen = $2",
                &[&id, &generation, &now, &expires],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn oauth_grant_delete(&self, id: &str, subject: Option<&str>) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = match subject {
            Some(s) => c.execute("DELETE FROM oauth_grants WHERE id = $1 AND subject = $2", &[&id, &s]).await,
            None => c.execute("DELETE FROM oauth_grants WHERE id = $1", &[&id]).await,
        }
        .map_err(e)?;
        Ok(n > 0)
    }

    /// A member's connected apps: (grant id, client name, created, last used).
    pub async fn oauth_grants_of(&self, subject: &str, now: i64) -> Result<Vec<(String, String, i64, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT g.id, cl.name, g.created, g.used FROM oauth_grants g JOIN oauth_clients cl ON cl.id = g.client_id
                 WHERE g.subject = $1 AND g.expires > $2 ORDER BY g.used DESC LIMIT 50",
                &[&subject, &now],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))).collect())
    }

    // ── fetch cache ──────────────────────────────────────────────────────────────

    pub async fn fetch_cache_get(&self, url: &str) -> Result<Option<CachedFetch>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT final_url, content_type, etag, modified, body, fetched FROM fetch_cache WHERE url = $1", &[&url])
            .await
            .map_err(e)?;
        Ok(r.map(|r| CachedFetch { final_url: r.get(0), content_type: r.get(1), etag: r.get(2), modified: r.get(3), body: r.get(4), fetched: r.get(5) }))
    }

    /// `size` is the unzipped size, for the admin page.
    pub async fn fetch_cache_put(&self, url: &str, f: &CachedFetch, size: i32) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO fetch_cache (url, final_url, content_type, etag, modified, body, size, fetched)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (url) DO UPDATE SET final_url = EXCLUDED.final_url, content_type = EXCLUDED.content_type,
               etag = EXCLUDED.etag, modified = EXCLUDED.modified, body = EXCLUDED.body, size = EXCLUDED.size, fetched = EXCLUDED.fetched",
            &[&url, &f.final_url, &f.content_type, &f.etag, &f.modified, &f.body, &size, &f.fetched],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Delete what was fetched before `before`; returns how many.
    pub async fn fetch_cache_prune(&self, before: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM fetch_cache WHERE fetched < $1", &[&before]).await.map_err(e)
    }

    /// (answers kept, their size unzipped, their size stored, oldest fetch).
    pub async fn fetch_cache_stats(&self) -> Result<(i64, i64, i64, Option<i64>)> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one("SELECT COUNT(*), COALESCE(SUM(size), 0)::BIGINT, COALESCE(SUM(octet_length(body)), 0)::BIGINT, MIN(fetched) FROM fetch_cache", &[])
            .await
            .map_err(e)?;
        Ok((r.get(0), r.get(1), r.get(2), r.get(3)))
    }

    // ── translations ───────────────────────────────────────────────────────────

    pub async fn translation(&self, id: &str, lang: &str) -> Result<Option<(String, String, Option<Value>, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "SELECT sig, status, data, updated FROM translations WHERE story_id = $1 AND lang = $2",
                &[&id, &lang],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))))
    }

    /// Translated headline and summary of several stories in one language.
    pub async fn translated_heads(&self, ids: &[String], lang: &str) -> Result<std::collections::HashMap<String, (String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT t.story_id, COALESCE(t.data->>'title', ''), COALESCE(t.data->>'dek', '')
                 FROM translations t JOIN stories s ON s.id = t.story_id
                 WHERE t.story_id = ANY($1) AND t.lang = $2 AND t.status = 'done' AND t.sig = s.sig",
                &[&ids, &lang],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2)))).collect())
    }

    /// A reader's translation ("done", or "partial" with data.trDone), kept unless
    /// one is already done for this version.
    pub async fn put_translation(&self, id: &str, lang: &str, sig: &str, data: &Value, status: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "INSERT INTO translations (story_id, lang, sig, status, data, updated) VALUES ($1,$2,$3,$6,$4,$5)
                 ON CONFLICT (story_id, lang) DO UPDATE SET sig = EXCLUDED.sig, status = EXCLUDED.status, data = EXCLUDED.data,
                   updated = EXCLUDED.updated
                 WHERE translations.sig <> EXCLUDED.sig OR translations.status <> 'done'",
                &[&id, &lang, &sig, data, &now, &status],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn claim_translation(&self, id: &str, lang: &str, sig: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        // A pending claim older than 15 minutes is considered lost (pod restart).
        let n = c
            .execute(
                "INSERT INTO translations (story_id, lang, sig, status, updated) VALUES ($1,$2,$3,'pending',$4)
                 ON CONFLICT (story_id, lang) DO UPDATE SET sig = EXCLUDED.sig, status = 'pending',
                   updated = EXCLUDED.updated, data = NULL
                 WHERE translations.sig <> EXCLUDED.sig
                    OR translations.status = 'failed' AND translations.updated < $4::BIGINT - 300
                    OR translations.status = 'pending' AND translations.updated < $4::BIGINT - 900",
                &[&id, &lang, &sig, &now],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn finish_translation(&self, id: &str, lang: &str, sig: &str, data: Option<&Value>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = match data {
            Some(d) if d.get("trDone").is_some() => "partial",
            Some(_) => "done",
            None => "failed",
        };
        c.execute(
            "UPDATE translations SET status = $4, data = $5, updated = $6
             WHERE story_id = $1 AND lang = $2 AND sig = $3",
            &[&id, &lang, &sig, &status, &data, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    // ── members ────────────────────────────────────────────────────────────────

    pub async fn member(&self, subject: &str) -> Result<Option<Member>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT plan, paid_until, auto_renew FROM members WHERE subject = $1", &[&subject])
            .await
            .map_err(e)?;
        Ok(r.map(|r| Member {
            plan: r.get(0),
            paid_until: r.get(1),
            auto_renew: r.get(2),
        }))
    }

    /// Extend a membership after a successful charge: from now if it lapsed,
    /// from its end otherwise.
    pub async fn extend_member(&self, subject: &str, plan: &str, secs: i64, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO members (subject, plan, paid_until, auto_renew, created) VALUES ($1,$2,$3::BIGINT + $4::BIGINT,TRUE,$3)
                 ON CONFLICT (subject) DO UPDATE SET plan = EXCLUDED.plan, auto_renew = TRUE,
                   paid_until = GREATEST(members.paid_until, $3::BIGINT) + $4::BIGINT
                 RETURNING paid_until",
                &[&subject, &plan, &now, &secs],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn set_auto_renew(&self, subject: &str, on: bool) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("UPDATE members SET auto_renew = $2 WHERE subject = $1", &[&subject, &on])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// Lock a lapsed, auto-renewing membership for renewal; the renewal happens in
    /// `f` (a billing charge) while the row is locked, so two requests cannot both
    /// charge. Returns the new paid_until, or None when nothing was due.
    pub async fn renew_if_due<F, Fut>(&self, subject: &str, now: i64, period: impl Fn(&str) -> (i64, i64), f: F) -> Result<Option<i64>>
    where
        F: FnOnce(i64) -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let mut c = self.pool.get().await.map_err(e)?;
        let tx = c.transaction().await.map_err(e)?;
        let Some(r) = tx
            .query_opt(
                "SELECT plan, paid_until, auto_renew FROM members WHERE subject = $1 FOR UPDATE",
                &[&subject],
            )
            .await
            .map_err(e)?
        else {
            return Ok(None);
        };
        let (plan, paid_until, auto): (String, i64, bool) = (r.get(0), r.get(1), r.get(2));
        // Renew only memberships that lapsed less than 30 days ago.
        if !auto || paid_until > now || paid_until < now - 30 * 86_400 {
            return Ok(None);
        }
        let (price, secs) = period(&plan);
        if !f(price).await {
            tx.execute("UPDATE members SET auto_renew = FALSE WHERE subject = $1", &[&subject])
                .await
                .map_err(e)?;
            tx.commit().await.map_err(e)?;
            return Ok(None);
        }
        let until = now + secs;
        tx.execute("UPDATE members SET paid_until = $2 WHERE subject = $1", &[&subject, &until])
            .await
            .map_err(e)?;
        tx.commit().await.map_err(e)?;
        Ok(Some(until))
    }

    /// Count one use against this month's allowance. False when it is used up.
    pub async fn use_allowance(&self, subject: &str, period: &str, kind: &str, limit: i32) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "INSERT INTO usage (subject, period, kind, n) VALUES ($1,$2,$3,1)
                 ON CONFLICT (subject, period, kind) DO UPDATE SET n = usage.n + 1 WHERE usage.n < $4
                 RETURNING n",
                &[&subject, &period, &kind, &limit],
            )
            .await
            .map_err(e)?;
        Ok(r.is_some_and(|r| r.get::<_, i32>(0) <= limit))
    }

    pub async fn refund_allowance(&self, subject: &str, period: &str, kind: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE usage SET n = n - 1 WHERE subject = $1 AND period = $2 AND kind = $3 AND n > 0",
            &[&subject, &period, &kind],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Keep what an agent was asked to pay, and forget what is long over.
    pub async fn charge_add(&self, ch: &Charge, caller: &str, kind: &str, uses: i32, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM agent_charges WHERE (paid_at IS NULL AND created < $1::bigint - 7 * 86400) OR (paid_at IS NOT NULL AND until < $1::bigint - 90 * 86400)", &[&now])
            .await
            .map_err(e)?;
        c.execute(
            "INSERT INTO agent_charges (hash, caller, kind, invoice, challenge, created, ends, uses) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
            &[&ch.hash, &caller, &kind, &ch.invoice, &ch.challenge, &now, &ch.ends, &uses],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    pub async fn charge(&self, hash: &str) -> Result<Option<Charge>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt("SELECT hash, invoice, challenge, ends, paid_at IS NOT NULL FROM agent_charges WHERE hash = $1", &[&hash]).await.map_err(e)?;
        Ok(r.map(|r| Charge::of(&r)))
    }

    /// A caller's unpaid charges of the last seven days, newest first.
    pub async fn charges_open(&self, caller: &str, kind: &str) -> Result<Vec<Charge>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT hash, invoice, challenge, ends, false FROM agent_charges WHERE caller = $1 AND kind = $2 AND paid_at IS NULL ORDER BY created DESC LIMIT 3", &[&caller, &kind])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(Charge::of).collect())
    }

    /// Mark a charge paid; false when it already was, so one payment counts once.
    pub async fn charge_paid(&self, hash: &str, now: i64, until: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c.execute("UPDATE agent_charges SET paid_at = $2, until = $3 WHERE hash = $1 AND paid_at IS NULL", &[&hash, &now, &until]).await.map_err(e)?;
        Ok(n == 1)
    }

    /// Use up one call of what a caller paid for, or of the payment it names: the
    /// payment's hash and how many calls are left on it.
    pub async fn charge_use(&self, caller: &str, kind: &str, named: Option<&str>, now: i64) -> Result<Option<(String, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "UPDATE agent_charges SET uses = uses - 1 WHERE uses > 0 AND hash =
                   (SELECT hash FROM agent_charges WHERE kind = $2 AND paid_at IS NOT NULL AND until > $4 AND uses > 0 AND (caller = $1 OR hash = $3)
                    ORDER BY (hash = $3) DESC NULLS LAST, until LIMIT 1 FOR UPDATE)
                 RETURNING hash, uses",
                &[&caller, &kind, &named, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    /// Give back a call that failed.
    pub async fn charge_give_back(&self, hash: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_charges SET uses = uses + 1 WHERE hash = $1", &[&hash]).await.map_err(e)?;
        Ok(())
    }

    pub async fn usage(&self, subject: &str, period: &str) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT kind, n FROM usage WHERE subject = $1 AND period = $2", &[&subject, &period])
            .await
            .map_err(e)?;
        let mut m = serde_json::Map::new();
        for r in rows {
            m.insert(r.get::<_, String>(0), json!(r.get::<_, i32>(1)));
        }
        Ok(Value::Object(m))
    }

    // ── comments ───────────────────────────────────────────────────────────────

    pub async fn comments(&self, story_id: &str, viewer: Option<&str>) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT c.id, c.subject, c.body, c.lang, c.created, c.likes, c.dislikes,
                        COALESCE(v.v, 0)::INT AS mine
                 FROM comments c LEFT JOIN votes v ON v.comment_id = c.id AND v.subject = $2
                 WHERE c.story_id = $1 ORDER BY (c.likes - c.dislikes) DESC, c.created ASC LIMIT 500",
                &[&story_id, &viewer.unwrap_or("")],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(1);
                json!({
                    "id": r.get::<_, i64>(0),
                    "author": crate::util::handle(&sub),
                    "yours": viewer == Some(sub.as_str()),
                    "body": r.get::<_, String>(2),
                    "lang": r.get::<_, String>(3),
                    "created": r.get::<_, i64>(4),
                    "likes": r.get::<_, i32>(5),
                    "dislikes": r.get::<_, i32>(6),
                    "vote": r.get::<_, i32>(7),
                })
            })
            .collect())
    }

    pub async fn add_comment(&self, story_id: &str, subject: &str, body: &str, lang: &str, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO comments (story_id, subject, body, lang, created) VALUES ($1,$2,$3,$4,$5) RETURNING id",
                &[&story_id, &subject, &body, &lang, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn recent_comment_count(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT COUNT(*) FROM comments WHERE subject = $1 AND created >= $2",
                &[&subject, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn delete_comment(&self, id: i64, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM comments WHERE id = $1 AND subject = $2", &[&id, &subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// v = 1 like, -1 dislike, 0 withdraw. One vote per member; counts are
    /// recomputed in the same transaction. Members cannot vote on their own comment.
    pub async fn vote(&self, id: i64, subject: &str, v: i16) -> Result<Option<(i32, i32)>> {
        let mut c = self.pool.get().await.map_err(e)?;
        let tx = c.transaction().await.map_err(e)?;
        let Some(owner) = tx
            .query_opt("SELECT subject FROM comments WHERE id = $1 FOR UPDATE", &[&id])
            .await
            .map_err(e)?
        else {
            return Ok(None);
        };
        if owner.get::<_, String>(0) == subject {
            return Err("own comment".into());
        }
        if v == 0 {
            tx.execute("DELETE FROM votes WHERE comment_id = $1 AND subject = $2", &[&id, &subject])
                .await
                .map_err(e)?;
        } else {
            tx.execute(
                "INSERT INTO votes (comment_id, subject, v) VALUES ($1,$2,$3)
                 ON CONFLICT (comment_id, subject) DO UPDATE SET v = EXCLUDED.v",
                &[&id, &subject, &v],
            )
            .await
            .map_err(e)?;
        }
        let r = tx
            .query_one(
                "UPDATE comments SET
                   likes = (SELECT COUNT(*) FROM votes WHERE comment_id = $1 AND v = 1),
                   dislikes = (SELECT COUNT(*) FROM votes WHERE comment_id = $1 AND v = -1)
                 WHERE id = $1 RETURNING likes, dislikes",
                &[&id],
            )
            .await
            .map_err(e)?;
        tx.commit().await.map_err(e)?;
        Ok(Some((r.get(0), r.get(1))))
    }

    // ── readers' analyses ─────────────────────────────────────────────────────

    pub async fn analyses(&self, story_id: &str, viewer: Option<&str>) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT id, subject, kind, title, body, links, model, lang, created, section, incorporated, incorporated_by, anchor, distilled, merged_text
                 FROM analyses WHERE story_id = $1 ORDER BY created ASC LIMIT 200",
                &[&story_id],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(1);
                json!({
                    "id": r.get::<_, i64>(0),
                    "author": crate::util::handle(&sub),
                    "yours": viewer == Some(sub.as_str()),
                    "kind": r.get::<_, String>(2),
                    "title": r.get::<_, String>(3),
                    "body": r.get::<_, String>(4),
                    "links": r.get::<_, Value>(5),
                    "model": r.get::<_, String>(6),
                    "lang": r.get::<_, String>(7),
                    "created": r.get::<_, i64>(8),
                    "section": r.get::<_, String>(9),
                    "incorporated": r.get::<_, Option<i64>>(10),
                    // "author" (the story's own author wrote it), "agent" (the reviewing
                    // agent merged it) or "admin".
                    "incorporatedBy": r.get::<_, Option<i64>>(10).map(|_| match r.get::<_, String>(11).as_str() { "author" => "author", "agent" => "agent", _ => "admin" }),
                    "anchor": r.get::<_, String>(12),
                    "distilled": r.get::<_, String>(13),
                    "mergedText": r.get::<_, String>(14),
                })
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn add_analysis(&self, story_id: &str, subject: &str, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, now: i64) -> Result<i64> {
        self.add_note(story_id, subject, kind, section, title, body, links, model, lang, now, "", "").await
    }

    /// A reader's analysis or note, anchored to a block of the story (or not) and
    /// with the short version their assistant distilled (or none).
    #[allow(clippy::too_many_arguments)]
    pub async fn add_note(&self, story_id: &str, subject: &str, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, now: i64, anchor: &str, distilled: &str) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO analyses (story_id, subject, kind, section, title, body, links, model, lang, created, anchor, distilled)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) RETURNING id",
                &[&story_id, &subject, &kind, &section, &title, &body, links, &model, &lang, &now, &anchor, &distilled],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    /// Readers' notes on each story: how many, how many their assistant distilled
    /// to the margin, how many challenge a block.
    pub async fn note_counts(&self, ids: &[String]) -> Result<std::collections::HashMap<String, (i64, i64, i64)>> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT story_id, COUNT(*), COUNT(*) FILTER (WHERE distilled <> ''), COUNT(*) FILTER (WHERE kind = 'challenge')
                 FROM analyses WHERE story_id = ANY($1) GROUP BY story_id",
                &[&ids],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect())
    }

    // ── a story's revision log ─────────────────────────────────────────────────

    /// Note one change to a story. A failure is logged and never stops the change.
    pub async fn log_change(&self, entry: &LogEntry<'_>) {
        let r = async {
            let c = self.pool.get().await.map_err(e)?;
            c.execute(
                "INSERT INTO story_log (story_id, at, subject, kind, title, detail, anchor, removed, added, analysis, model)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
                &[&entry.story, &entry.at, &entry.subject, &entry.kind, &entry.title, &entry.detail, &entry.anchor, &entry.removed, &entry.added, &entry.analysis, &entry.model],
            )
            .await
            .map_err(e)
        }
        .await;
        if let Err(err) = r {
            tracing::warn!(story = %entry.story, "story_log: {err:#}");
        }
    }

    /// A story's changes, oldest first (at most 300); or, with no story, the
    /// latest changes on the whole site, newest first (at most `limit`).
    pub async fn story_log(&self, story_id: Option<&str>, limit: i64) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = match story_id {
            Some(id) => c.query(
                "SELECT l.id, l.story_id, l.at, l.subject, l.kind, l.title, l.detail, l.anchor, l.removed, l.added, l.analysis, l.model, s.data->>'title'
                 FROM story_log l JOIN stories s ON s.id = l.story_id WHERE l.story_id = $1 ORDER BY l.at ASC, l.id ASC LIMIT 300",
                &[&id],
            ).await,
            None => c.query(
                "SELECT l.id, l.story_id, l.at, l.subject, l.kind, l.title, l.detail, l.anchor, l.removed, l.added, l.analysis, l.model, s.data->>'title'
                 FROM story_log l JOIN stories s ON s.id = l.story_id ORDER BY l.at DESC, l.id DESC LIMIT $1",
                &[&limit.clamp(1, 200)],
            ).await,
        }
        .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(3);
                json!({
                    "id": r.get::<_, i64>(0),
                    "story": r.get::<_, String>(1),
                    "at": r.get::<_, i64>(2),
                    "by": if sub.is_empty() { String::new() } else { crate::util::handle(&sub) },
                    "kind": r.get::<_, String>(4),
                    "title": r.get::<_, String>(5),
                    "detail": r.get::<_, String>(6),
                    "anchor": r.get::<_, String>(7),
                    "removed": r.get::<_, String>(8),
                    "added": r.get::<_, String>(9),
                    "analysis": r.get::<_, Option<i64>>(10),
                    "model": r.get::<_, String>(11),
                    "storyTitle": r.get::<_, Option<String>>(12).unwrap_or_default(),
                })
            })
            .collect())
    }

    /// An analysis's story, author, kind and anchor, to log its removal.
    pub async fn analysis_meta(&self, id: i64) -> Result<Option<(String, String, String, String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT story_id, subject, kind, anchor, body FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4))))
    }

    /// The stories among `ids` a newsroom agent wrote on, or skipped, since `since`.
    pub async fn noted_by(&self, subject: &str, ids: &[String], since: i64) -> Result<std::collections::HashSet<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT story_id FROM analyses WHERE subject = $1 AND story_id = ANY($2) AND created >= $3
                 UNION SELECT story_id FROM story_log WHERE subject = $1 AND story_id = ANY($2) AND at >= $3",
                &[&subject, &ids, &since],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| r.get::<_, String>(0)).collect())
    }

    /// Tie a note to another block (the one the reviewing agent worked it into).
    pub async fn set_analysis_anchor(&self, id: i64, anchor: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET anchor = $2 WHERE id = $1", &[&id, &anchor]).await.map_err(e)?;
        Ok(())
    }

    /// The block text the reviewing agent wrote when it merged a note.
    pub async fn set_merged_text(&self, id: i64, text: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET merged_text = $2 WHERE id = $1", &[&id, &text]).await.map_err(e)?;
        Ok(())
    }

    /// Revise one analysis in place (its author's new version).
    #[allow(clippy::too_many_arguments)]
    pub async fn revise_analysis(&self, id: i64, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, anchor: &str, distilled: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE analyses SET kind = $2, section = $3, title = $4, body = $5, links = $6, model = $7, lang = $8, anchor = $9, distilled = $10 WHERE id = $1",
            &[&id, &kind, &section, &title, &body, links, &model, &lang, &anchor, &distilled],
        )
        .await
        .map_err(e)?;
        Ok(())
    }


    /// Readers' analyses that are part of the story itself, oldest first.
    pub async fn story_additions(&self, story_id: &str) -> Result<Vec<Value>> {
        Ok(self.analyses(story_id, None).await?.into_iter().filter(|a| a["incorporated"].is_i64()).collect())
    }

    /// Refinements of the analysis method that editors adopted (incorporated
    /// analyses of kind "method"), newest first, at most eight.
    pub async fn method_refinements(&self) -> Result<Vec<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT title, body FROM analyses WHERE kind = 'method' AND incorporated IS NOT NULL ORDER BY incorporated DESC LIMIT 8", &[])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| format!("{}: {}", r.get::<_, String>(0), crate::rhetoric::plain(&r.get::<_, String>(1)))).collect())
    }

    /// An analysis's story, title, text and language.
    pub async fn analysis_text(&self, id: i64) -> Result<Option<(String, String, String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT story_id, title, body, lang FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))))
    }

    pub async fn analysis_body(&self, id: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT body FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| r.get(0)))
    }

    /// The same text with label spans added (rhetoric.rs); never other changes.
    pub async fn set_analysis_body(&self, id: i64, body: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET body = $2 WHERE id = $1 AND char_length($2) <= 16000", &[&id, &body]).await.map_err(e)?;
        Ok(())
    }

    /// Who started a story (a reader's discussed story), if anyone.
    pub async fn story_author(&self, story_id: &str) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT by_subject FROM stories WHERE id = $1", &[&story_id]).await.map_err(e)?.and_then(|r| r.get(0)))
    }

    /// Make an analysis part of its story (`by` is "author" or the admin's
    /// subject), or take it out again. The story it belongs to, if it exists.
    pub async fn incorporate(&self, id: i64, by: Option<&str>, now: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = match by {
            Some(by) => c.query_opt("UPDATE analyses SET incorporated = $2, incorporated_by = $3 WHERE id = $1 RETURNING story_id", &[&id, &now, &by]).await,
            None => c.query_opt("UPDATE analyses SET incorporated = NULL, incorporated_by = '' WHERE id = $1 RETURNING story_id", &[&id]).await,
        }
        .map_err(e)?;
        Ok(r.map(|r| r.get(0)))
    }

    pub async fn recent_analysis_count(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one("SELECT COUNT(*) FROM analyses WHERE subject = $1 AND created >= $2", &[&subject, &since])
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn delete_analysis(&self, id: i64, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM analyses WHERE id = $1 AND subject = $2", &[&id, &subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    // ── builds (a story's stages, resumable) ───────────────────────────────────

    /// A new build (a retry starts with the stages it reuses), or one resumed.
    pub async fn build_start(&self, b: &BuildRow) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let state = if b.state.is_object() { b.state.clone() } else { serde_json::json!({}) };
        c.execute(
            "INSERT INTO builds (id, kind, subject, title, seed, finish, stage, state, status, created, updated) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'running',$9,$9)
             ON CONFLICT (id) DO UPDATE SET status = 'running', error = NULL, updated = EXCLUDED.updated",
            &[&b.id, &b.kind, &b.subject, &b.title, &b.seed, &b.finish, &b.stage, &state, &b.created],
        )
        .await
        .map_err(e)?;
        tracing::info!(build = %b.id, "build {} ({}) running from stage '{}': {}", b.id, b.kind, b.stage, crate::util::clip(&b.title, 80));
        Ok(())
    }

    /// A stage ended: keep what it produced.
    pub async fn build_stage(&self, id: &str, stage: &str, state: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let state = crate::util::no_nul(state);
        c.execute("UPDATE builds SET stage = $2, state = $3, updated = $4 WHERE id = $1", &[&id, &stage, &*state, &now]).await.map_err(e)?;
        tracing::debug!(build = %id, stage, "build {id}: saved (last stage done: '{stage}')");
        Ok(())
    }

    /// What it is doing now; also the heartbeat that tells a live build from one cut off.
    pub async fn build_doing(&self, id: &str, doing: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE builds SET doing = $2, updated = $3 WHERE id = $1 AND status = 'running'", &[&id, doing, &now]).await.map_err(e)?;
        tracing::debug!(build = %id, "build {id}: {doing}");
        Ok(())
    }

    pub async fn build_beat(&self, id: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE builds SET updated = $2 WHERE id = $1 AND status = 'running'", &[&id, &now]).await.map_err(e)?;
        Ok(())
    }

    pub async fn build_end(&self, id: &str, story: Option<&str>, err: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = if err.is_some() { "failed" } else { "done" };
        c.execute(
            // The state is kept when done: a later retry of the countries that failed starts from it.
            "UPDATE builds SET status = $2, story_id = $3, error = $4, updated = $5, state = state - 'partial' WHERE id = $1",
            &[&id, &status, &story, &err, &now],
        )
        .await
        .map_err(e)?;
        // A failure is logged where it happened (builds.rs, as an ERROR).
        if err.is_none() {
            tracing::info!(build = %id, "build {id} done: story {}", story.unwrap_or("-"));
        }
        Ok(())
    }

    /// The last finished build of a story (its own, or a later refresh of it).
    pub async fn story_build(&self, story: &str) -> Result<Option<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(&format!("SELECT {BUILD_COLS} FROM builds WHERE story_id = $1 AND status = 'done' ORDER BY updated DESC LIMIT 1"), &[&story])
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(build_row))
    }

    pub async fn build(&self, id: &str) -> Result<Option<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt(&format!("SELECT {BUILD_COLS} FROM builds WHERE id = $1"), &[&id]).await.map_err(e)?;
        Ok(r.as_ref().map(build_row))
    }

    /// Builds not done: the caller's own, or everyone's for an admin (subject None).
    pub async fn open_builds(&self, subject: Option<&str>, limit: i64) -> Result<Vec<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = match subject {
            Some(s) => c.query(&format!("SELECT {BUILD_COLS} FROM builds WHERE status <> 'done' AND subject = $1 ORDER BY updated DESC LIMIT $2"), &[&s, &limit]).await,
            None => c.query(&format!("SELECT {BUILD_COLS} FROM builds WHERE status <> 'done' ORDER BY updated DESC LIMIT $1"), &[&limit]).await,
        }
        .map_err(e)?;
        Ok(rows.iter().map(build_row).collect())
    }

    /// A job back to running, for a resumed build.
    pub async fn job_restart(&self, id: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO jobs (id, kind, subject, status, created, updated) VALUES ($1,'resume',NULL,'running',$2,$2)
             ON CONFLICT (id) DO UPDATE SET status = 'running', error = NULL, story_id = NULL, updated = EXCLUDED.updated",
            &[&id, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    // ── jobs (reader-started story builds) ─────────────────────────────────────

    pub async fn job_start(&self, id: &str, kind: &str, subject: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO jobs (id, kind, subject, status, created, updated) VALUES ($1,$2,$3,'running',$4,$4)",
            &[&id, &kind, &subject, &now],
        )
        .await
        .map_err(e)?;
        tracing::info!(job = %id, kind, "job {id} started ({kind})");
        Ok(())
    }

    pub async fn job_step(&self, id: &str, step: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE jobs SET step = $2, updated = $3 WHERE id = $1", &[&id, &step, &now])
            .await
            .map_err(e)?;
        tracing::debug!(job = %id, step, "job {id}: {step}");
        Ok(())
    }

    pub async fn job_end(&self, id: &str, story: Option<&str>, err: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = if err.is_some() { "failed" } else { "done" };
        if let Some(m) = err {
            crate::activity::error(&format!("job {id}"), m);
        }
        c.execute(
            "UPDATE jobs SET status = $2, story_id = $3, error = $4, updated = $5 WHERE id = $1",
            &[&id, &status, &story, &err, &now],
        )
        .await
        .map_err(e)?;
        // A failure is an ERROR through activity::error above.
        if err.is_none() {
            tracing::info!(job = %id, "job {id} done: story {}", story.unwrap_or("-"));
        }
        Ok(())
    }

    /// Every job still running (for the admin's activity view), oldest first.
    pub async fn running_jobs_list(&self) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT id, kind, step, created, updated FROM jobs WHERE status = 'running' ORDER BY created LIMIT 40", &[])
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| json!({"id": r.get::<_, String>(0), "kind": r.get::<_, String>(1), "step": r.get::<_, String>(2), "created": r.get::<_, i64>(3), "updated": r.get::<_, i64>(4)}))
            .collect())
    }

    pub async fn job(&self, id: &str) -> Result<Option<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT status, step, story_id, error, updated FROM jobs WHERE id = $1", &[&id])
            .await
            .map_err(e)?;
        Ok(r.map(|r| {
            json!({
                "status": r.get::<_, String>(0),
                "step": r.get::<_, String>(1),
                "story": r.get::<_, Option<String>>(2),
                "error": r.get::<_, Option<String>>(3),
                "updated": r.get::<_, i64>(4),
            })
        }))
    }

    pub async fn running_jobs(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT COUNT(*) FROM jobs WHERE subject = $1 AND status = 'running' AND updated >= $2",
                &[&subject, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    // ── retention ──────────────────────────────────────────────────────────────

    /// Archive stories past their keep date; delete those archived longer than the
    /// grace period (comments, votes and translations go with them); drop expired
    /// bookkeeping. Returns (archived, deleted).
    pub async fn retention(&self, now: i64, grace_secs: i64, keep_secs: i64) -> Result<(u64, u64)> {
        let c = self.pool.get().await.map_err(e)?;
        let archived = c
            .execute(
                "UPDATE stories SET archived = $1 WHERE archived IS NULL AND kept_until < $1",
                &[&now],
            )
            .await
            .map_err(e)?;
        let deleted = c
            .execute("DELETE FROM stories WHERE archived IS NOT NULL AND archived < $1", &[&(now - grace_secs)])
            .await
            .map_err(e)?;
        let year_ago = now - keep_secs;
        c.execute("DELETE FROM comments WHERE created < $1", &[&year_ago]).await.map_err(e)?;
        c.execute("DELETE FROM editions WHERE created < $1", &[&year_ago]).await.map_err(e)?;
        c.execute("DELETE FROM jobs WHERE updated < $1", &[&(now - 2 * 86_400)]).await.map_err(e)?;
        // Builds keep their record two weeks: an unfinished one to resume, a finished
        // one to retry the countries whose search failed without searching the rest again.
        c.execute("DELETE FROM builds WHERE updated < $1", &[&(now - 14 * 86_400)]).await.map_err(e)?;
        // Usage counters of months older than ~13 months, lapsed members after a year.
        let old = crate::util::period(now - 400 * 86_400);
        c.execute("DELETE FROM usage WHERE period < $1", &[&old]).await.map_err(e)?;
        c.execute("DELETE FROM members WHERE paid_until < $1", &[&year_ago]).await.map_err(e)?;
        Ok((archived, deleted))
    }

    // ── local news index ───────────────────────────────────────────────────────

    /// Feed state per outlet home page: (feed, next_at, fails).
    pub async fn outlet_feeds(&self) -> Result<std::collections::HashMap<String, (Option<String>, i64, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT home, feed, next_at, fails FROM outlet_feeds", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect())
    }

    /// Record one read of an outlet. A failure keeps the last known feed.
    pub async fn outlet_result(&self, home: &str, feed: Option<&str>, error: &str, items: i32, now: i64, next_at: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let ok = error.is_empty();
        c.execute(
            "INSERT INTO outlet_feeds (home, feed, ok_at, fails, next_at, error, items)
             VALUES ($1, $2, CASE WHEN $3 THEN $4::bigint END, CASE WHEN $3 THEN 0 ELSE 1 END, $5, $6, $7)
             ON CONFLICT (home) DO UPDATE SET
                feed = COALESCE(EXCLUDED.feed, outlet_feeds.feed),
                ok_at = COALESCE(EXCLUDED.ok_at, outlet_feeds.ok_at),
                fails = CASE WHEN $3 THEN 0 ELSE outlet_feeds.fails + 1 END,
                next_at = EXCLUDED.next_at, error = EXCLUDED.error,
                items = CASE WHEN $3 THEN EXCLUDED.items ELSE outlet_feeds.items END",
            &[&home, &feed, &ok, &now, &next_at, &error, &items],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Store headlines; ones already known are left as they are. Returns how many were new.
    pub async fn insert_items(&self, items: &[crate::index::NewsItem]) -> Result<u64> {
        if items.is_empty() {
            return Ok(0);
        }
        let col = |f: fn(&crate::index::NewsItem) -> String| items.iter().map(f).collect::<Vec<String>>();
        let (url, source, country, lang, title, summary, via) = (
            col(|i| i.url.clone()),
            col(|i| i.source.clone()),
            col(|i| i.country.clone()),
            col(|i| i.lang.clone()),
            col(|i| i.title.clone()),
            col(|i| i.summary.clone()),
            col(|i| i.via.clone()),
        );
        let published: Vec<i64> = items.iter().map(|i| i.published).collect();
        let seen: Vec<i64> = items.iter().map(|i| i.seen).collect();
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO news_items (url, source, country, lang, title, summary, published, seen, via)
             SELECT * FROM UNNEST($1::TEXT[], $2::TEXT[], $3::TEXT[], $4::TEXT[], $5::TEXT[], $6::TEXT[], $7::BIGINT[], $8::BIGINT[], $9::TEXT[])
             ON CONFLICT (url) DO NOTHING",
            &[&url, &source, &country, &lang, &title, &summary, &published, &seen, &via],
        )
        .await
        .map_err(e)
    }

    /// Headlines matching a parsed query (see index::sql_for), best first.
    pub async fn search_items(&self, sql: &str, params: &[Box<dyn tokio_postgres::types::ToSql + Sync + Send>]) -> Result<Vec<crate::index::NewsItem>> {
        let c = self.pool.get().await.map_err(e)?;
        let p: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = params.iter().map(|b| b.as_ref() as &(dyn tokio_postgres::types::ToSql + Sync)).collect();
        let rows = c.query(sql, &p).await.map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| crate::index::NewsItem {
                url: r.get("url"),
                source: r.get("source"),
                country: r.get("country"),
                lang: r.get("lang"),
                title: r.get("title"),
                summary: r.get("summary"),
                published: r.get("published"),
                seen: r.get("seen"),
                via: r.get("via"),
            })
            .collect())
    }

    /// Newest headlines, optionally in one language: edition candidates.
    pub async fn prune_items(&self, before: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM news_items WHERE published < $1", &[&before]).await.map_err(e)
    }

    pub async fn index_stats(&self, now: i64) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT (SELECT COUNT(*) FROM news_items),
                        (SELECT COUNT(*) FROM news_items WHERE published >= $1),
                        (SELECT COALESCE(MAX(published), 0) FROM news_items),
                        (SELECT COUNT(*) FROM outlet_feeds WHERE fails = 0 AND ok_at IS NOT NULL),
                        (SELECT COUNT(*) FROM outlet_feeds WHERE fails > 0)",
                &[&(now - 86_400)],
            )
            .await
            .map_err(e)?;
        let langs = c
            .query("SELECT lang, COUNT(*) FROM news_items WHERE published >= $1 GROUP BY lang ORDER BY 2 DESC LIMIT 40", &[&(now - 86_400)])
            .await
            .map_err(e)?;
        let by_lang: serde_json::Map<String, Value> = langs.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect();
        Ok(json!({
            "items": r.get::<_, i64>(0),
            "lastDay": r.get::<_, i64>(1),
            "newest": r.get::<_, i64>(2),
            "outletsOk": r.get::<_, i64>(3),
            "outletsFailing": r.get::<_, i64>(4),
            "lastDayByLanguage": by_lang,
        }))
    }

    /// Outlets whose feed fails, most failures first: what to fix in the outlet-origins list.
    pub async fn failing_outlets(&self, limit: i64) -> Result<Vec<(String, i32, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT home, fails, error FROM outlet_feeds WHERE fails > 0 ORDER BY fails DESC, home LIMIT $1", &[&limit])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    pub async fn counts(&self) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT (SELECT COUNT(*) FROM stories WHERE archived IS NULL),
                        (SELECT COUNT(*) FROM stories WHERE archived IS NOT NULL),
                        (SELECT COUNT(*) FROM comments),
                        (SELECT COUNT(*) FROM members WHERE paid_until > $1)",
                &[&crate::now()],
            )
            .await
            .map_err(e)?;
        Ok(json!({
            "stories": r.get::<_, i64>(0),
            "archived": r.get::<_, i64>(1),
            "comments": r.get::<_, i64>(2),
            "members": r.get::<_, i64>(3),
        }))
    }
}

#[cfg(test)]
pub(crate) mod pg_tests {
    //! Run against a throwaway database: NEWS_TEST_DATABASE_URL=postgres://… cargo test
    use super::*;

    // The tests share one database: run them one at a time.
    pub(crate) static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    pub(crate) async fn db() -> Option<Db> {
        let url = std::env::var("NEWS_TEST_DATABASE_URL").ok()?;
        let db = Db::connect(&url, 4).await.expect("connect");
        let c = db.pool.get().await.unwrap();
        c.batch_execute(
            "DROP TABLE IF EXISTS agent_charges, story_log, oauth_grants, oauth_clients, passes, builds, analyses, fetch_cache, admin_codes, admins, news_items, outlet_feeds, claim_votes, votes, comments, usage, members, kv, translations, editions, jobs, stories, schema_version CASCADE",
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
        let nid = db.add_note("a", "sub1", "challenge", "", "Needs a primary source", "Long text", &json!([]), "m", "en", 1_004, "happened.1", "Two lines.").await.unwrap();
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
        assert!(db.add_note("a", "sub1", "edit", "", "t", "b", &json!([]), "", "en", 1_005, "happened.0", "").await.is_ok());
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
        let item = |url: &str, country: &str, lang: &str, title: &str, age: i64| crate::index::NewsItem {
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

        let s = |q: &'static str, c: &'static str, l: &'static str| crate::index::search(&db, q, c, l, "1w", 10);
        let urls = |v: Vec<crate::index::NewsItem>| v.into_iter().map(|i| i.url).collect::<Vec<_>>();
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
        assert!(db.grant_member(crate::access::OPEN, "open-mcp", 1_000, 10).await.is_err());
        db.grant_member(crate::access::OPEN, "pass", 1_000, 10).await.unwrap();
        assert_eq!(db.member(crate::access::OPEN).await.unwrap().unwrap().plan, "pass");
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
