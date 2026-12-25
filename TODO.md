# Remaining Review Tracks — TODO

Track 1 (extracting reusable code into `gentle-crawl` `0.2.0` and `mcp-open-access` `0.3.0`) and Track 2 (reorganizing `src/` into a domain tree and splitting `db.rs` / `app.rs`) are done. This checklist tracks the remaining items from the architectural, security, and performance review.

## Track 3 — Security Hardening

### High

- [ ] **Harden `client_ip` against header spoofing** (`src/http/mod.rs`, `src/config.rs`, `src/mcp/lightning.rs`, `src/auth/access.rs`): Add a `TRUSTED_PROXIES` CIDR/IP setting; only trust `CLIENT_IP_HEADER` / `X-Real-IP` when the TCP peer (`ConnectInfo<SocketAddr>`) is a trusted proxy, otherwise always use the socket peer IP. Fixes bypasses of rate limits, brute-force caps, daily house-key budgets (`open_daily_cap`), IP-matched Lightning charges, and `visitor_session`/`visitor_note_session`.
- [ ] **Scope OAuth tokens out of admin endpoints** (`src/auth/oauth.rs`, `src/auth/session.rs`, `src/http/mod.rs`, `src/http/admin.rs`): Record auth provenance on `Session` (Cookie / BillingKey / OAuth) and disallow `ana_*` OAuth access tokens from `admin_of()` (and admin MCP tools such as `rewrite_story`) unless an explicit `admin` scope is requested and displayed on the OAuth consent screen.

### Medium

- [ ] **Fix rate limiter memory growth & early 24-hour cap reset** (`src/http/mod.rs`): Store `(expires_at, count)` instead of `(window_start, count)` so 24-hour caps (`open:discuss`, `open:ask`, `agentfree`) are not evicted after 1 hour when the map crosses 50k entries, and bound total map size (evicting oldest/expired entries) to prevent OOM.
- [ ] **Restrict production CSP `connect-src` and support Postgres TLS** (`src/http/agent.rs`, `src/storage/mod.rs`): Gate `http:` in `connect-src` on `!public_url.starts_with("https://")` or an explicit dev flag; add optional TLS (`tokio-postgres-rustls`) alongside `NoTls` for PostgreSQL connections.
- [ ] **Mitigate unauthenticated DoS surfaces (DB scan + unbounded `kv` growth)** (`src/storage/stories.rs`, `src/crawl/feeds.rs`, `src/editorial/signals.rs`, `src/storage/builds.rs`): Replace full-JSONB `data::text ILIKE ANY(...)` scans in `Db::mentioning()` (`GET /api/check`) with indexed full-text search (see Track 4), and add TTL pruning in `Db::retention()` for `feed:*`, `sig:*`, and orphaned `rewrite:*`/`likely:*`/`tr:*` `kv` rows (or move ephemeral caches to a dedicated table with an indexed `expires` column).

### Low / Defense-in-depth

- [ ] **Redact secrets in `Config::Debug`** (`src/config.rs`): Replace `#[derive(Debug)]` on `Config` with a custom `Debug` impl that masks `session_key`, `owner_key`, `house_key`, `billing_token`, and API keys.
- [ ] **Share single-use replay caches across pods** (`src/auth/oauth.rs`, `src/mcp/x402.rs`, `crates/mcp-open-access`): Move OAuth auth-code replay protection and x402 payment reservations from process-local `HashMap`s to shared PostgreSQL storage for multi-pod deployments.
- [ ] **Prevent API key leakage in `reqwest::Error` logs** (`src/mcp/partners.rs`): Use `e.without_url()` or `crate::crawl::search::error_chain` when logging errors on `?key=...` requests (Google Fact Check / Safe Browsing).
- [ ] **Tighten path segment validation in Semantic Scholar lookup** (`src/mcp/partners.rs`): Reject `..` and leading/trailing `/` in `paper` to prevent path traversal with the server's `x-api-key`.
- [ ] **Harden `POST /api/agent/log` against log flooding/injection** (`src/http/agent.rs`): Bound/sanitize multi-line user text written to `INFO`/`ERROR` logs and avoid trusting `Origin` matching `Host` as a browser-only proof.

## Track 4 — Performance & Reliability Optimizations

### HTTP payload limits

- [ ] **Override global 32 KB `DefaultBodyLimit` on large write routes** (`src/http/mod.rs`): Set explicit limits (e.g., 128–256 KB) on `POST /api/stories/{id}/analyses` (`NOTE_MAX = 24,000` chars can exceed 32 KB in UTF-8), `PUT /api/stories/{id}/rewrite`, `POST /api/stories/{id}/translations`, and `POST /mcp` / `POST /mcp/member`.

### Database indexing & N+1 queries

- [ ] **Add PostgreSQL full-text search index on `stories`** (`src/storage/migrations.rs`, `src/storage/stories.rs`): Append a new migration adding a `TSVECTOR GENERATED ALWAYS AS (...) STORED` column + GIN index on `stories` (matching `news_items`) and update `Db::search()` and `Db::mentioning()` to use it instead of unindexed `ILIKE`.
- [ ] **Batch N+1 queries**:
  - [ ] `src/http/notes.rs` (`analyses()`): Fetch `tr:an:{aid}:{lang}` keys in a single `WHERE k = ANY($1)` query instead of looping `kv_get`.
  - [ ] `src/crawl/feeds.rs` (`mark()`): Batch `story_by_skey` lookups with `WHERE skey = ANY($1)` instead of up to 30 sequential queries.
- [ ] **Prune ephemeral `kv` entries in `Db::retention()`** (`src/storage/builds.rs`): Clean up expired `feed:*`, `sig:*`, and orphaned `rewrite:*`/`likely:*`/`tr:*` rows.

### Runtime threading, shared clients & per-call overhead

- [ ] **Make Tokio worker thread count configurable** (`src/main.rs`): Replace hardcoded `.worker_threads(2)` with configurable workers (default `available_parallelism().clamp(2, 8)`) and offload large HTML/gzip CPU work (e.g., `src/crawl/index.rs` CC-NEWS decompression) to `spawn_blocking`.
- [ ] **Share a single `Arc<Line>` across `App` and `Search`** (`src/http/mod.rs`, `src/crawl/search.rs`): Pass the same `Arc<Line>` so `agent_keys` fetches are counted on the main `Search` line limiter.
- [ ] **Reuse `reqwest::Client` in external newsroom calls** (`src/editorial/newsroom.rs`): Avoid calling `reqwest::Client::new()` on every external agent turn in `newsroom::ask`.
- [x] *(Done in Track 1)* Cache `has_ipv6()` in `OnceLock<bool>` inside `crates/gentle-crawl/src/public.rs`.

### Reliability & maintainability polish

- [ ] **Avoid poisoned-mutex panics** (`src/http/mod.rs`, `src/http/lookup.rs`): Replace `.lock().unwrap()` on `app.limiter`, `app.keys`, and `lookups` cache with `.unwrap_or_else(|e| e.into_inner())`.
- [ ] **Guard concurrent last-admin deletion** (`src/storage/auth.rs`): Wrap `Db::remove_admin()` in a transaction with `pg_advisory_xact_lock` so concurrent removals of the last two admins cannot leave zero admins.
- [ ] **Gradually introduce typed story structs** (`src/main.rs`, `src/editorial/`, `src/http/`): Replace hot-path untyped `serde_json::Value` cloning/indexing with lightweight structs using `#[serde(flatten)] extra: Map<String, Value>` for forward compatibility.

## Optional / Future Follow-ups

- [ ] **Extract `article-forensics` crate (optional)** (`src/editorial/signals.rs`): Decouple steps 1–2 (wording stats, shingling, RDAP, Wikidata, EXIF/C2PA/dHash) from `App` and `kv` if external reuse is desired.
- [ ] **Update `STATUS.md` migration count & doc paths**: Update `STATUS.md` where it references 17 migrations or pre-Track-2 flat `src/*.rs` filenames.
