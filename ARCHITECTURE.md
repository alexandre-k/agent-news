# Architecture

Agent News is a balanced news service. For each story it finds coverage from many countries, including
the press of countries rival to where the story comes from, and lays out what happened, what is confirmed,
what is disputed, who says what, and the strongest case for and against. Readers improve the analysis with
their own AI model, over MCP or the page's Research assistant.

One Rust binary (axum, tokio, PostgreSQL) serves the API, the MCP endpoint and the static page. The page is
plain JavaScript with no framework and no build step.

```
browser ── static/app.js (from static/js/*.js) ── /api/* ──┐
        └─ <page-side-agent> 0.5.0 + connect-llm-provider 0.5.1 + static/agent/
           └─ /agent/llm/v1/chat/completions (proxy) ──────────────────────────┤
AI agents ── /mcp, /mcp/member (src/mcp/, src/auth/oauth.rs) ───────────────┤
             optional: signatures (mcp/identity.rs), paying (http/payment/,  │
                       mcp/open_tip.rs, mcp/lightning.rs, mcp/x402.rs)       │
                                                                               ▼
                                         src/http/ (routes) ── src/storage/ (PostgreSQL)
                                             │
   ┌──────────────┬──────────────┬───────────┼──────────────┬──────────────┬──────────────┐
editorial/    editorial/     editorial/ editorial/     editorial/    editorial/     crawl/
pipeline/     edition.rs     synth.rs   translate.rs   signals.rs    review.rs      search.rs + backends.rs
(one story)   (front page)   (rewrites) (on request)   (+ news-      (note review)  (GDELT, SearXNG, Google News…)
   │                                                   forensics)        │              │
llm/ ── llm-gateway (LLM_URL, house or member key)                 newsroom.rs       polite.rs (rate limits,
http/page.rs (SSR /story/{id}) · claims.rs (/api/check)            (scheduled agents  robots, fetch cache)
mcp/partners.rs (6 external read-only MCP services) · inbound.rs   + /metrics)
```

## External & workspace crates

- **`outlet-origins` (`0.1.0`)**: outlet-to-country catalog and geopolitical tension pairs (`src/crawl/index/outlets.rs`, `src/crawl/rivals.rs`).
- **`gentle-crawl` (`0.2.1`)**: polite per-host rate limiting, `robots.txt`, SSRF-safe public DNS/URL resolution, HTML-to-Markdown/text extraction, and RSS/Atom feed parsing (`src/crawl/polite.rs`, `src/crawl/line.rs`, `src/crawl/search.rs`, `src/crawl/feeds.rs`).
- **`mcp-open-access` (`0.6.0`)**: Web Bot Auth (`mcp/identity.rs`), prompt/secret guard (`mcp/guard.rs`), OAuth (`auth/oauth.rs`), bot gate (`http/bots.rs`), and multi-protocol HTTP 402 + optional MCP tipping (`http/payment/`, `mcp/open_tip.rs`, `mcp/lightning.rs`, `mcp/x402.rs`).
- **`news-forensics` (`crates/news-forensics`, workspace crate)**: deterministic step-1 story signals (`measure`, `wording`, `quotes`, `verify_quote`, `wire_credits`, `registrable`, `lookalike`, `primary_kind`, `parse_time`, `dhash`, `exif_fields`, `reverse_links`, `Groups`) with zero network, database, or LLM dependencies.

## Building a story (editorial/pipeline/, builds.rs)

A build runs in stages. Each finished stage is saved in table `builds` (`stage`, `state`), so a build that
failed or was cut off resumes from the first stage not yet done (`POST /api/builds/{id}/resume`).

1. `articles`: the story's coverage is searched and read. No model call.
2. `rivals`: the press of rival countries is searched and read; the origin is guessed from where the
   sources come from (`likely_origin`), the rivals from `rivals.rs`. No model call.
3. `plan`: one call to the fast model: origin, parties, keywords in each language, and research `lens`:
   `geopolitical` (rival countries' press) or `case` (3 to 5 perspectives the model names for this case,
   each searched separately). Saved at once. If the plan call fails while gathering, the build falls back
   to country search and retries the plan rather than stopping.
4. `more`: what the plan showed is missing (rivals or case perspectives it adds, other languages, primary
   material) and every country whose search failed, searched and read. No model call.
5. `weigh`: the analysis model writes what happened, confirmed, disputed, perspectives, unknowns.
6. `debate`: the case for and against, and the model's reading of the signals. Then the story itself,
   written from the articles and the analysis: an essay of 900 to 1,400 words when at least three
   articles were read (`ESSAY_SYS`), else a brief of a paragraph or two (`BRIEF_SYS`).
7. `signals`: measurements finished (`signals.rs`) and the story assembled.

When `get_sources` (`story_sources`) serves a source with no kept text because an outlet turned the site's
own reader away, it falls back to Jina Reader (`partners.rs`).

Within a stage, the sources picked are saved before reading and every three pages (`state.partial`, each
source marked `tried`), so a cut-off build goes on from the next page without searching again; pages come
from the fetch cache, so nothing is downloaded twice. Each country's search is noted in `state.countries`
(`ok` with its hits, `none`, or `failed`); a failure never stops the build, which goes on with what it has.
A finished build keeps its state two weeks: an admin can search only the failed countries again
(`POST /api/stories/{id}/countries`), and the models run again only if those found new coverage (saved
like a refresh, with undo).

`builds.rs` records who started a build and how its story is saved (`kind`: `discuss` for a reader,
`edition` for the front page, `topic` for an admin's section fetch, `refresh` for an admin's source refresh),
so a resumed build ends the same way. `doing` in the record says what it is doing right now. A heartbeat
every 20 s tells a live build from one whose server went away (`builds::STALE_SECS`, 90 s).

## The one analysis method (rhetoric.rs)

Every analysis, the site's and readers', uses the same method; it is enforced, and readers refine it with
analyses of kind `method` that admins adopt:

- evidence weight, the Bayesian way: `high` / `prior` / `null`, enforced against what a point cites
  (`enforce_weights`). Only sources whose article was read can raise a weight, and outlets that
  reprint one report are one voice;
- sentiment: `tone` -2..2, `appeal` reason/emotion/both with `emotion`, `kind` fact/claim/opinion;
- rhetoric: `device`, after Schopenhauer's stratagems and other classics, grouped in four categories.

The site's own text prints only figures found in what was read (`figures.rs`), as its quotes are only
words found there (`verify_quotes`). That is faithful quoting: whether a source is right is weighed, never ruled on.

No fact-checking; signs that a picture, quote or account is fake or AI-made are in scope. In Markdown the
labels are spans: `[words]{.claim weight=prior tone=-1 device=authority emotion=fear}`.

## Models (llm.rs, synth.rs)

All server calls go through `Llm::json_inner` or `Llm::text_streamed`, behind a semaphore of
`LLM_CONCURRENCY` slots with `LLM_TIMEOUT_SECS` per call; a timeout is not retried. Configured models:
`MODEL_ANALYSIS`, `MODEL_FAST` (plan, editor), `MODEL_TRANSLATE`. An admin can send every call to one model
(kv `site_model`, `PUT /api/admin/model`, from the Research settings); `Llm::route` applies it, and every
server reloads it each minute. If that `site_model` fails, a circuit breaker skips it and sends calls to
the configured model group (30 minutes when unusable or no healthy deployment, 5 minutes when busy), and
then to `MODEL_LAST` if configured. Reasoning models that think aloud are handled: JSON is extracted or
repaired, and long writing (rewrites) streams plain Markdown after a marker line (`synth::MARK`).

`repair.rs` is the repair desk: an agent that does, by itself, what an admin can also start: a story for a
section with none from the last day (`edition::fetch_topic`), a new search for a thin story (a `refresh`
build), and a rewrite of a page whose complexity is over the threshold (`synth::draft`, checked by `fits`,
then `synth::publish`). One repair an hour and `REPAIRS_PER_DAY` a day over all servers, counted when it
starts (kv `repairs`); none while a front page is being built or the agents are stopped (`switch.rs`).

Rewrites (`synth.rs`) aim for 1,500–3,000 words and cap at `MAX_WORDS` (4,000 words, a 20-minute read at
`READ_WPM` = 200 wpm), keeping the draft and previous version alongside the story.

`activity.rs` keeps, in memory per server, every model call in flight (waiting for a slot or running,
which attempt, under which job label from `polite::why`), the last ones finished and the last errors:
`GET /api/admin/activity`.

## Reviewing agent, Autonomous Newsroom & Revision History (review.rs, newsroom.rs, inbound.rs)

- **Block-anchored notes**: readers and agents publish notes tied to a story block (`anchor`, `distilled`,
  kinds including `challenge`, `evidence`, `edit`, up to `NOTE_MAX` = 24,000 characters).
- **`review.rs`**: reviews each published note asynchronously against the current merged story
  (`current_data`), reading up to 12,000 characters of the note. For `edit` notes, `edit_fits` checks that
  the block exists, length stays proportional, and `[n]` / `[L#]` citations are valid. Accepted notes are
  written into `merged_text` (applied dynamically on read, with `[L#]` links promoted to sources); declined
  notes remain beside the article. Every decision and text diff is logged to `story_log` (shown at
  `/story/{id}/history` and `/agent-log`).
- **`reopen_debate`** (`POST /api/stories/{id}/reopen`, MCP `reopen_debate`): lets signed-in callers post a
  challenge against a logged change with new evidence, after screening by `inbound.rs` (`C-CONCEAL`,
  `C-ENCODED`, `C-OVERRIDE`, `C-EXEC`, `C-SECRETS`).
- **`newsroom.rs`**: runs scheduled autonomous agents (`insomnius`) configured in `NEWSROOM_AGENTS` or
  `NEWSROOM_AGENTS_FILE` (optionally filtered with `NEWSROOM_ONLY` / `--only <name>` for one container per
  persona), using either a model on the site's gateway or an external OpenAI-compatible endpoint (`url`,
  `key_env`). Status is persisted in PostgreSQL (`kv "newsroom_status:<name>"`) so `GET /api/agents` stays
  accurate across worker pods. Each turn publishes a note reviewed by `review.rs` (`rejectus`).
- **`repair.rs`**: runs the maintenance agent (`fixitus`, module `repair-desk`) for empty sections, thin
  stories, and complex pages.
- **Per-agent containers & models**: `agent-news agent <edition|reviewer|newsroom|repair>` runs each
  server-side agent standalone using the same distroless image (`deploy/k3s/`), with model precedence
  `kv "agent_models"` (`/admin` **Agent models** card) > container `AGENT_MODEL` > `kv "site_model"` >
  configured default. Prometheus metrics (`newsroom_*`, `assistant_*`, `llm_*`, `edition_*`,
  `story_build_*`, `mcp_*`) plus `/healthz` and `/readyz` are served on `METRICS_ADDR` (a separate
  non-public port). See `docs/observability.md` for OTel tracing, agent nickname identities
  (`knowitallus`, `contrarius`, `nuancius`, `pedantus`, `lastminutus`, `rejectus`, `fixitus`, `insomnius`),
  Grafana dashboards, and the 100 GiB per-namespace telemetry rotation script.

## Claim check & Free partner tools (claims.rs, partners.rs)

- **`claims.rs`** (`GET /api/check?claim=...`, MCP `check_claim`): checks a claim against published stories
  with no model call, using word-overlap matching across `confirmed`, `happened`, `disputed`, `caseFor` and
  `caseAgainst` (evaluated by `tools/claims-eval/`).
- **`partners.rs`**: wraps six free, read-only external services exposed as MCP tools (rate-limited to
  30 calls per caller and service per 10 minutes; public HTTP(S) URLs only to prevent SSRF): Jina Reader
  (`read_page`), Google Fact Check Tools (`fact_checks`), OpenAlex (`find_papers`), Wayback Machine
  (`archived_copy`), Google Safe Browsing (`check_links`), and Semantic Scholar (`scholar_papers`).

## The feed reader and the internet line (crawl/index/, gentle-crawl)

`src/crawl/index/` (`mod.rs`, `outlets.rs`, `countries.rs`, `query.rs`, `ccnews.rs`) reads the outlets that are due (`outlet_feeds.next_at`) in a mixed order, `INDEX_CONCURRENCY` at a
time, under a Postgres advisory lock. Polite fetching, home-line protection, SSRF-safe public URL/DNS resolution,
HTML-to-text/Markdown extraction, and RSS/Atom feed parsing live in the external crate `gentle-crawl`
(`0.2.1`, re-exported through `src/crawl/polite.rs`, `src/crawl/line.rs`, `src/crawl/search.rs`, and `src/crawl/feeds.rs`), backed by its
pluggable `Store` trait (`MemoryStore`, `FileStore`, and `src/crawl/polite.rs`'s PostgreSQL `DbStore`). Requests go through
`polite.rs` (pace per site), and `line.rs` guards the line as a whole: a connector layer on the shared HTTP
client (`search::client`) counts every new connection, redirects included; work run inside `line::reader` waits
for its turn (`INDEX_CONNECTS_PER_SEC`) and pauses while the line refuses everyone. A failed outlet is only
recorded once another site was reached, so an outage of the line does not push outlets back. Everything else is
counted but never held.

A story does not wait for that reader: `index::read_for_story` reads at once the feeds of the outlets its articles come
from (12 a step at most, 75 s at most, not one read within the hour), in the same turns on the line, and keeps what they
hold in the index. So an article found through Google News can be opened with the reader hours behind or turned off.

## Storage (src/storage/)

Migrations are a list applied in order; the database records how many ran (`schema_version`). Never insert
one in the middle: append. There are currently **25 migrations**:

1 stories, editions, translations, kv, members, usage, comments, votes · 2 claim_votes · 3 outlet_feeds,
news_items (local index) · 4 admins, admin_codes · 5 fetch_cache · 6 analyses · 7–10 analyses columns and
kinds (sections, incorporation, length, `method`) · 11 builds · 12 passes (guest passes; owner and pass plans) ·
13 translations may be `partial` (`data.trDone` lists the texts done; the rest is sent later and merged) ·
14 `oauth_clients`, `oauth_grants` (`/mcp/member` OAuth) · 15 `analyses.anchor`, `analyses.distilled`, kinds
`challenge`/`evidence`/`edit`, and `story_log` · 16 `analyses.merged_text` · 17 `analyses.body` limit raised
to 24,000 characters · 18 `agent_charges` (Lightning payments past the free daily limits) ·
19 `x402_tips` (tips of thanks, by payment hash) ·
20 `payment_replays` (payment proofs already used) · 21 `note_limits` (free notes a day) ·
22 `cashu_callbacks` (caller-bound NUT-18 Cashu HTTP callback payment requests) · 23 more columns of it ·
24 the agent's name on `analyses` and `story_log` · 25 `agent_record` (what became of an agent's notes).

The high-likelihood summary is kv `likely:{id}:{lang}` (falling back to legacy `likely:{id}` for older
stories): written in the reader's browser by their own Research model from the points weighed "high"; the
server keeps only lines citing sources of such points (`rhetoric::clean_likely`). Any member makes the first;
only an admin replaces it.

kv holds settings and small records: `search_settings`, `site_model`, `trends`, `edition_status`,
`rewrite:{id}`, `rewrite_draft:{id}`, `rewrite_prev:{id}`, `story_prev:{id}`, `tr:an:{aid}:{lang}`,
`tr:rw:{id}:{v}:{lang}`.

## The Research assistant and the site's tools (agent.rs, static/agent/)

The page's assistant (`static/agent/agent_news.hocon`, built into `agent_news.network.json`; front agent
`agent_desk`, debate partner `skeptic`; legacy `/agent/altera_news` aliases still answer) has the page's
`website_*` actions and an explicit allowlist of the site's own MCP tools (`{"url": "/mcp", "only": [...]}`).
When serving `agent_news.network.json`, `agent.rs::network_doc` rewrites `/mcp` to `PUBLIC_URL + /mcp`, and
adds the site's own origin to `allowed_peers`. One admin-maintained `friends` list in `agent_news.hocon`
governs both `friends.agents` (subagents and partner sites such as `Lingo Bridge`) and `friends.callers`
(sites allowed to call the public bridge); `no-visitor-partners` prevents visitors from adding partners.

`build.rs` embeds `static/agent/**` plus the npm packages `connect-llm-provider` (`0.5.1`) and
`page-side-agent` (`0.5.0`), rewriting `connect-llm-provider` imports so they load under strict CSP with no
bundler or inline import map. Discovery files are also served at `/agent-manifest.json`, `/links.json`,
`/.well-known/nsdeploy.json`, and `/.well-known/nsdeploy-agent.json`; `/agent/` serves the page so
conformance checks (`./conformance.sh`) can run the network directly.

On the page `/mcp` takes the reader's sign-in cookie, only when the browser marks the call
`Sec-Fetch-Site: same-origin`; an MCP tool that is not read-only goes through the same confirmation dialog
as a website action (runtime/runner.js). `agent-run.js` follows each question through the
runtime's trace bus, and `static/js/09-agent-pill.js` shows it: the bar of agents at work (in the corner, and at the
top of the open assistant), and under the question a card with every agent that ran, what it did and what failed. The
last 30 are kept in this browser (localStorage `nsweb-chat:agent_news:runs`), for the story and the Agent Log. The
site's own agents come from `GET /api/agents/now` (`src/editorial/presence.rs`), asked every 10 seconds.

`static/js/13-ask-an-agent.js` sends a message that names an agent with "@" to that agent. The four of the network run
in the browser: one of them stands in front for that turn (`network.findFrontMan`), several go through `knowitallus`.
`insomnius` (and each newsroom agent), `rejectus` and `lastminutus` run on the server: `POST /api/agents/{name}/ask`
(`src/http/ask_agent.rs`) starts a job, and `GET /api/jobs/{id}` has the answer under `ask`. The MCP tool `ask_agent` uses
the same job for all seven (`src/editorial/asked.rs`, `AGENTS`). A request is screened like a note and quoted to the model
as data; it counts as a question of `ask_story`. A newsroom agent's note is published only for a caller with a sign-in of
their own, five an hour, and goes to the reviewing agent; otherwise it comes back as a draft. The run log has a step
`asked`, whose words only administrators read.

The runner keeps each conversation inside the model's window
(runtime/context-fit.js): over budget, older tool answers are cut first, then earlier turns, then the newest
answers; tool descriptions are sent cut to their first sentence when they would take over 40% of the budget.
The budget starts at 16,000 tokens; a provider's "context exceeded" refusal lowers it (to what the error names,
else a step of 30%), it is kept in localStorage `nsweb-ctx:<model>` for 12 hours, and the step is retried, up
to three times. Tool answers are small to begin with: a story at most 16,000 characters (signals dropped
first), `get_sources` about 9,000.

## The page (static/, http/page.rs)

- `static/js/*.js` (`01-core.js`..`08-assistant-boot.js`, concatenated into `static/app.js` via `tools/concat-js.sh` and verified by `tests/app-concat.test.mjs`): routing, Stitch dossier story page (three-column summary strip, tabs for **Deep Research**,
  **Central Question**, **The Record** and **Deep Check**, Debate & Notes rail, in-page source dossiers that
  open on click, tap or Enter with no hover card, high-likelihood summary, Share and Export menus, Deep
  Check chat-to-note publishing), **Revision History** (`/story/{id}/history`) and **Agent Log**
  (`/agent-log`), Research panel glue, admin tools (complexity and rewrite, refresh sources, fetch a
  section), selection bar, translations.
- `src/http/page.rs`: server-renders `/story/{id}` with title, Open Graph tags, `schema.org` `NewsArticle` JSON-LD,
  and plain HTML in `<main>` for link previews and browser page readers before `app.js` takes over.
- `page-side-agent` (`0.5.0`, embedded from npm by `build.rs`): the Research assistant runtime. Streams
  replies, queues guidance while busy (cancellable), keeps the chat in localStorage across reloads.
- `i18n/*.json`: 8 languages (en, fr, es, pt, de, ru, ja, zh); every key used must exist in all of them with
  the same `{placeholders}`.
- The CSP is strict: `style-src 'self'`, no inline `<style>`; inline style attributes are allowed.

## Sign-in (access.rs, session.rs, billing.rs, oauth.rs)

Members through the billing service (inside the cluster); locally, `OWNER_KEY` signs in as owner and admin,
and guest passes (`agent-news pass new DAYS LABEL`) sign in as members. AI assistants use OAuth 2.1 with
dynamic client registration on `/mcp/member` (`/oauth/register`, `/oauth/authorize`, `/oauth/token`,
`/oauth/revoke`, `/api/oauth/apps`), backed by `mcp-open-access` (`0.6.0`: `identity`, `guard`, `btcpay`,
`x402`, `phoenixd`, `oauth`, `bots`, `server`, `l402`, `mpp`, `cashu`, `axum`, `mcp`, `metrics`).
