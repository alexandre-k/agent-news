//! Ordered PostgreSQL schema migrations. Append only; never insert in the middle.

pub(super) const MIGRATIONS: &[&str] = &[r#"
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
"#, r#"
-- Tips of thanks paid with x402 over Lightning (src/mcp/tips.rs). A payment proof counts
-- once: its hash stays here for good. It says nothing of who gave it.
CREATE TABLE IF NOT EXISTS x402_tips (
    network  TEXT NOT NULL,
    hash     TEXT NOT NULL,
    sats     BIGINT NOT NULL CHECK (sats > 0),
    paid_at  BIGINT NOT NULL,
    PRIMARY KEY (network, hash)
);
"#, r#"
-- Cross-protocol HTTP 402 replay protection (x402, L402, MPP, Cashu).
CREATE TABLE IF NOT EXISTS payment_replays (
    proof_key  TEXT PRIMARY KEY,
    receipt    JSONB NOT NULL,
    expires_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS payment_replays_expires ON payment_replays (expires_at);
"#, r#"
-- Daily free note quota for shared/anonymous callers so limits survive restarts.
CREATE TABLE IF NOT EXISTS note_limits (
    bucket_key TEXT NOT NULL,
    created    BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS note_limits_key_created ON note_limits (bucket_key, created);
"#, r#"
-- Durable, caller-bound NUT-18 Cashu HTTP callback payment requests.
CREATE TABLE IF NOT EXISTS cashu_callbacks (
    id                TEXT PRIMARY KEY,
    caller_id         TEXT NOT NULL,
    status_token_hash TEXT NOT NULL,
    sats              BIGINT NOT NULL CHECK (sats > 0),
    status            TEXT NOT NULL CHECK (status IN ('pending', 'settling', 'paid', 'claimed')),
    expires_at        BIGINT NOT NULL,
    created_at        BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS cashu_callbacks_caller ON cashu_callbacks (caller_id, expires_at);
CREATE INDEX IF NOT EXISTS cashu_callbacks_expires ON cashu_callbacks (expires_at);
"#, r#"
-- Extend cashu_callbacks for NUT-04 Lightning mint quotes and LUD-21 LNURL-verify invoices.
ALTER TABLE cashu_callbacks ADD COLUMN IF NOT EXISTS kind TEXT NOT NULL DEFAULT 'nut18';
ALTER TABLE cashu_callbacks ADD COLUMN IF NOT EXISTS mint TEXT;
ALTER TABLE cashu_callbacks ADD COLUMN IF NOT EXISTS quote_id TEXT;
ALTER TABLE cashu_callbacks ADD COLUMN IF NOT EXISTS verify_url TEXT;
"#, r#"
-- Which agent wrote a note, when it proved who it is (src/auth/agent.rs): its address, or
-- "key:" and its key's thumbprint. "" for everyone else. The log keeps it too, since a note
-- can be deleted.
ALTER TABLE analyses ADD COLUMN IF NOT EXISTS agent TEXT NOT NULL DEFAULT '';
ALTER TABLE story_log ADD COLUMN IF NOT EXISTS agent TEXT NOT NULL DEFAULT '';
CREATE INDEX IF NOT EXISTS analyses_agent ON analyses (agent, created) WHERE agent <> '';
"#, r#"
-- What became of each agent's notes, the site's own agents' too (src/storage/records.rs).
-- It names the story and doesn't refer to it, since it outlives both story and note.
CREATE TABLE IF NOT EXISTS agent_record (
    note     BIGINT PRIMARY KEY,
    agent    TEXT NOT NULL,
    story_id TEXT NOT NULL,
    topic    TEXT NOT NULL DEFAULT '',
    kind     TEXT NOT NULL,
    anchor   TEXT NOT NULL DEFAULT '',
    created  BIGINT NOT NULL,
    merged   BIGINT,
    declined BIGINT,
    undone   BIGINT
);
CREATE INDEX IF NOT EXISTS agent_record_agent ON agent_record (agent);
CREATE INDEX IF NOT EXISTS agent_record_block ON agent_record (story_id, anchor);
-- The notes there are already, as far as the log still tells.
INSERT INTO agent_record (note, agent, story_id, topic, kind, anchor, created, merged, declined, undone)
SELECT a.id, CASE WHEN a.agent <> '' THEN a.agent ELSE a.subject END, a.story_id, s.topic, a.kind, a.anchor, a.created,
       COALESCE(a.incorporated, u.first), CASE WHEN a.incorporated IS NULL AND u.last IS NULL THEN d.at END,
       CASE WHEN a.incorporated IS NULL THEN u.last END
FROM analyses a JOIN stories s ON s.id = a.story_id
LEFT JOIN LATERAL (SELECT MIN(at) AS first, MAX(at) AS last FROM story_log WHERE analysis = a.id AND kind IN ('reverted', 'unincorporated')) u ON TRUE
LEFT JOIN LATERAL (SELECT MAX(at) AS at FROM story_log WHERE analysis = a.id AND kind = 'declined') d ON TRUE
WHERE a.agent <> '' OR a.subject LIKE 'agent:%'
ON CONFLICT (note) DO NOTHING;
"#, r#"
-- What the site's agents did in each run, step by step (src/editorial/runs.rs): kept two
-- weeks. Times are in milliseconds. `open` says that readers may see it.
CREATE TABLE IF NOT EXISTS agent_runs (
    id       TEXT PRIMARY KEY,
    parent   TEXT NOT NULL DEFAULT '',
    agent    TEXT NOT NULL,
    story_id TEXT NOT NULL DEFAULT '',
    title    TEXT NOT NULL DEFAULT '',
    open     BOOLEAN NOT NULL DEFAULT FALSE,
    started  BIGINT NOT NULL,
    updated  BIGINT NOT NULL,
    ended    BIGINT,
    result   TEXT NOT NULL DEFAULT '',
    reason   TEXT NOT NULL DEFAULT '',
    why      TEXT NOT NULL DEFAULT '',
    error    TEXT NOT NULL DEFAULT '',
    trace    TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS agent_runs_started ON agent_runs (started);
CREATE INDEX IF NOT EXISTS agent_runs_story ON agent_runs (story_id, started) WHERE story_id <> '';
CREATE TABLE IF NOT EXISTS agent_steps (
    run  TEXT NOT NULL REFERENCES agent_runs (id) ON DELETE CASCADE,
    n    INT NOT NULL,
    data JSONB NOT NULL,
    PRIMARY KEY (run, n)
);
"#, r#"
-- Optional verified domain handle claimed by a member or admin (e.g. alice.example),
-- proven by serving their handle token at https://<domain>/.well-known/agent-news-handle.
CREATE TABLE IF NOT EXISTS member_handles (
    subject      TEXT PRIMARY KEY,
    handle       TEXT NOT NULL UNIQUE,
    verified_at  BIGINT NOT NULL,
    last_checked BIGINT NOT NULL
);
"#];
