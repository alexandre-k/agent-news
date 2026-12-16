# Architecture

Altera News is a balanced news service. For each story it finds coverage from many countries, including
the press of countries rival to where the story comes from, and lays out what happened, what is confirmed,
what is disputed, who says what, and the strongest case for and against. Readers improve the analysis with
their own AI model, over MCP or the page's Research assistant.

One Rust binary (axum, tokio, PostgreSQL) serves the API, the MCP endpoint and the static page. The page is
plain JavaScript with no framework and no build step.

```
browser ── static/app.js (page) ── /api/* ──┐
        └─ static/agent/ (Research assistant: runtime/ui.js, engine.js) ── /api/agent/llm (proxy) ──┤
AI agents ── /mcp (src/mcp.rs) ─────────────────────────────────────────────────────────────────────┤
                                                                                                     ▼
                                     src/app.rs (routes) ── src/db.rs (PostgreSQL)
                                         │
             ┌───────────────┬───────────┼──────────────┬──────────────┬───────────────┐
        pipeline.rs      edition.rs   synth.rs     translate.rs    signals.rs     search.rs + backends.rs
        (one story)      (front page) (rewrites)   (on request)    (measured)     (GDELT, SearXNG, Google News…)
             │                                                                        │
          llm.rs ── llm-gateway (LLM_URL, house key or member's key)       polite.rs (rate limits, robots, fetch cache)
```

## Building a story (pipeline.rs, builds.rs)

A build runs in stages. Each finished stage is saved in table `builds` (`stage`, `state`), so a build that
failed or was cut off resumes from the first stage not yet done (`POST /api/builds/{id}/resume`).

1. `articles`: the story's coverage is searched and read. No model call.
2. `rivals`: the press of rival countries is searched and read; the origin is guessed from where the
   sources come from (`likely_origin`), the rivals from `rivals.rs`. No model call.
3. `plan`: one call to the fast model: origin, parties, keywords in each language. Saved at once.
4. `more`: what the plan showed is missing (rivals it adds, other languages, primary material) and every
   country whose search failed, searched and read. No model call.
5. `weigh`: the analysis model writes what happened, confirmed, disputed, perspectives, unknowns.
6. `debate`: the case for and against, and the model's reading of the signals.
7. `signals`: measurements finished (`signals.rs`) and the story assembled.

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
  (`enforce_weights`);
- sentiment: `tone` -2..2, `appeal` reason/emotion/both with `emotion`, `kind` fact/claim/opinion;
- rhetoric: `device`, after Schopenhauer's stratagems and other classics, grouped in four categories.

No fact-checking; signs that a picture, quote or account is fake or AI-made are in scope. In Markdown the
labels are spans: `[words]{.claim weight=prior tone=-1 device=authority emotion=fear}`.

## Models (llm.rs)

All server calls go through `Llm::json_inner` or `Llm::text_streamed`, behind a semaphore of
`LLM_CONCURRENCY` slots with `LLM_TIMEOUT_SECS` per call; a timeout is not retried. Configured models:
`MODEL_ANALYSIS`, `MODEL_FAST` (plan, editor), `MODEL_TRANSLATE`. An admin can send every call to one model
(kv `site_model`, `PUT /api/admin/model`, from the Research settings); `Llm::route` applies it, and every
server reloads it each minute. Reasoning models that think aloud are handled: JSON is extracted or repaired,
and long writing (rewrites) streams plain Markdown after a marker line (`synth::MARK`).

`activity.rs` keeps, in memory per server, every model call in flight (waiting for a slot or running,
which attempt, under which job label from `polite::why`), the last ones finished and the last errors:
`GET /api/admin/activity`.

## Storage (db.rs)

Migrations are a list applied in order; the database records how many ran (`schema_version`). Never insert
one in the middle: append.

1 stories, editions, translations, kv, members, usage, comments, votes · 2 claim_votes · 3 outlet_feeds,
news_items (local index) · 4 admins, admin_codes · 5 fetch_cache · 6 analyses · 7–10 analyses columns and
kinds (sections, incorporation, length, `method`) · 11 builds · 12 passes (guest passes; owner and pass plans) ·
13 translations may be `partial` (`data.trDone` lists the texts done; the rest is sent later and merged).
The high-likelihood summary is kv `likely:{id}` (`POST`/`DELETE /api/stories/{id}/likely`): written in the
reader's browser by their own Research model from the points weighed "high"; the server keeps only lines
citing sources of such points (`rhetoric::clean_likely`). Any member makes the first; only an admin replaces it

kv holds settings and small records: `search_settings`, `site_model`, `trends`, `edition_status`,
`rewrite:{id}`, `rewrite_draft:{id}`, `rewrite_prev:{id}`, `story_prev:{id}`, `tr:an:{aid}:{lang}`,
`tr:rw:{id}:{v}:{lang}`.

## The Research assistant and the site's tools

The page's assistant (`static/agent/altera_news.hocon`, built into `altera_news.network.json`) has the
page's `website_*` actions and the site's own MCP server (`{"url": "/mcp", "exclude": [...]}`: the tools the
actions do not already cover, as `mcp_*`). Its instructions make it fetch what it needs itself: the sources'
text in their own language (`get_sources`, from the build's record), the texts of a translation still
missing (`translation_source`, then `add_translation` in parts). On the page `/mcp` takes the reader's
sign-in cookie, only when the browser marks the call `Sec-Fetch-Site: same-origin`; an MCP tool that is not
read-only goes through the same confirmation dialog as a website action (runtime/runner.js). The runner keeps
each conversation inside the model's window (runtime/context-fit.js): over budget, older tool answers are
cut first, then earlier turns, then the newest answers; tool descriptions are sent cut to their first
sentence when they would take over 40% of the budget. The budget starts at 16,000 tokens; a provider's
"context exceeded" refusal lowers it (to what the error names, else a step of 30%), it is kept in
localStorage `nsweb-ctx:<model>` for 12 hours, and the step is retried, up to three times. Tool answers are
small to begin with: a story at most 16,000 characters (signals dropped first), `get_sources` about 9,000.

## The page (static/)

- `app.js`: routing, story page (layout after `design/article_body/` and `design/multilanguage_analysis/`:
  and `design/overall_analysis/`: a three-column summary strip under the headline (evidence weight and
  tone, coverage by country, provenance and the models of each pass), one centred column, the
  high-likelihood summary first, then lead, central question, record and divergence tables, "How it was
  checked" folded; source dossiers sit in the page under the paragraph that cites them: the passage in its
  own language and direction, the words around it, the literal translation. A labelled passage or a [n]
  opens its dossier in place on click, tap or Enter; there is no hover card), Research panel glue, admin tools
  (complexity and rewrite, refresh sources, fetch a section), selection bar, translations.
- `agent/runtime/`: the Research assistant (shared with `tools/agentify/runtime`, a symlink). Streams replies,
  queues guidance while busy (cancellable), keeps the chat in localStorage across reloads.
- `i18n/*.json`: 8 languages (en, fr, es, pt, de, ru, ja, zh); every key used must exist in all of them with
  the same `{placeholders}`.
- The CSP is strict: `style-src 'self'`, no inline `<style>`; inline style attributes are allowed.

## Sign-in (access.rs, session.rs, billing.rs)

Members through the billing service (inside the cluster); locally, `OWNER_KEY` signs in as owner and admin,
and guest passes (`altera-news pass new DAYS LABEL`) sign in as members.
