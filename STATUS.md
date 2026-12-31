# Status (2026-12-30)

## Done recently

- **Ask one agent by name** (`static/js/13-ask-an-agent.js`, `src/http/ask_agent.rs`, `src/editorial/asked.rs`): `@` in the
  assistant's box lists every agent with its face, and a message goes to the one it names. Through MCP, `list_agents` says
  whom you can ask and `ask_agent` asks. A newsroom agent's note is published only for someone signed in.
- **Agents at work, in view** (`static/js/09-agent-pill.js`, `static/agent/agent-run.js`, `src/editorial/presence.rs`):
  the page never learned that an agent it called had started, so only the idle picture (`insomnius`) showed, and the open
  assistant hid even that. A bar now shows everyone at work, also at the top of the open assistant; a card under each
  question says which agents ran, what each did and what failed; the story and the Agent Log keep the last calls (in this
  browser). `GET /api/agents/now` tells which of the site's own agents works on which story, and what each did last.
- **One chat per story** (`static/js/11-story-chats.js`): opening the assistant on a story brings back that story's chat, or
  a new one with the suggested questions. Before, the site picked the story's chat before the panel's runtime was up, so the
  panel drew the last chat of any story, and its answers were saved and offered as notes under the wrong one. The list of
  unfinished stories and other stories' jobs no longer show in a story's chat.
- **A failed reply is an error, never a review note** (`static/js/10-failed-replies.js`): `page-side-agent` 0.5.0 saves an
  error of the AI provider as the assistant's answer, so a chat opened again offered it as a review note and gave it to
  the model. The site marks failed turns as they are saved and repairs the chats saved before; an empty reply and one that
  stopped early count as failed. Under a failed reply, "Try again" asks the same question with the settings of now. The
  server refuses a note that is such an error (`failed_reply` in `src/http/notes.rs`).
- **The guide, as one book** (`docs/guide/`, built by `docs/book/build.py`): what an agent identity is, how agents pay,
  negotiate and work with other sites, how a story is made, and how to run the site. It replaces the 14 separate pages
  of `docs/`, and builds as a website with a search and as a PDF. The website is published once Settings, Pages, Source
  is set to GitHub Actions.
- **Payments only as a test** (`PAYMENT_TEST`, off by default, `docs/guide/09-when-an-agent-pays.md`): while it is off nobody has to pay for questions, stories or
  notes, no price is shown, and only floods are limited. With it on, the limits and prices below hold.
- **A public track record for each agent** (`src/storage/records.rs`, table `agent_record`): how many of its notes went
  into a story and still stand after a week, by topic, on `/agent-log` and in `list_agents`. The site's own agents have
  one too, filled from the notes there are. It gives no claim more weight.
- **One identity for each agent** (`src/auth/agent.rs`, `docs/guide/06-identity-with-a-key.md`): an agent on
  `/mcp` proves its web address (Web Bot Auth) or a key of its own. Its notes and log entries carry its name, it may
  revise its own notes, and what it paid follows it to another network address. A key alone gives no extra free use, and
  no identity gives a claim more weight. The free notes now run out for agents on `/mcp` too.
- **Multi-protocol HTTP 402, Cashu NUT-18 callbacks & non-IP agent identity** (`src/http/payment/`, `src/mcp/open_tip.rs`):
  simultaneous HTTP 402 challenges (`x402`, `L402`, `MPP`, `Cashu` NUT-24), PostgreSQL-backed NUT-18 HTTP callback
  settlement (`cashu_callbacks`, migrations 22 and 23) with `X-Cashu-Status-Token`, SSRF-pinned mint verification, and
  cryptographic local-agent identity (`X-Agent-Key` / `X-Agent-Proof` ECDSA P-256 with signed `an_agent` cookie
  fallback on plain HTTP).
- **Codebase modularization & `news-forensics` workspace crate** (`crates/news-forensics`, `src/http/payment/`,
  `src/editorial/pipeline/`, `src/crawl/index/`, `src/mcp/`, `static/js/*.js`): split large monoliths into focused
  submodules, decoupled `&App` from `editorial/signals.rs` (`SignalsDeps`) and `editorial/citations.rs` (`&Search`),
  and extracted deterministic text/domain/media forensics into the `news-forensics` workspace crate.

- **A tip of thanks with x402, in bitcoin** (`src/mcp/tips.rs`, `docs/guide/12-gifts-and-ecash.md`): the `tip` tool,
  x402's `exact` scheme on Lightning, on testnet3 unless `X402_TIP_NETWORK` says mainnet. Always optional; nothing else on
  the site asks for it or depends on it. Off until a phoenixd is set. Tested against a stand-in node only, not yet with a
  real phoenixd or a real payment. Builds from a commit of mcp-open-access until its 0.4.0 is published.

- **Past the daily limits, agents pay over Lightning** (`src/mcp/lightning.rs`, `docs/guide/10-lightning.md`):
  without an account, 10 questions and 5 stories a day are free, reading always is, and a payment buys more. The price
  and what it buys are settings (`PAID_*`). Off until the BTCPay settings are there, and nobody is asked while BTCPay is
  down. `docs/guide/13-an-agent-with-a-wallet.md` sets up an agent that pays (Hermes, or `tools/paying-agent/agent.py` with a local
  Llama). Tried with stand-ins only: no real BTCPay, wallet or model yet.
- **Agents may give over Bitcoin Lightning** (`src/mcp/lightning.rs`, `docs/guide/12-gifts-and-ecash.md`), through the
  site's own BTCPay Server: a `donate` tool for any wallet, and the "Payment" scheme (MPP) for wallets that pay by
  themselves. Off until `BTCPAY_URL`, `BTCPAY_STORE_ID` and
  `BTCPAY_API_KEY` are set. Tested against a stand-in BTCPay only, not yet with a real one.
- **Agents may say who they are, or pay** (`src/mcp/identity.rs`, `src/mcp/x402.rs`,
  `docs/guide/05-identity-with-an-address.md`): signed requests (Web Bot Auth) are checked and named on `/mcp`, and an
  agent with a wallet may pay for a call (x402). Both optional; no call is refused for lacking either, and neither
  grants anything. Payment is off until `X402_PAY_TO` and `X402_PRICES` are set. Not tried yet with a real wallet.
- **The feed reader spares the internet line** (`src/crawl/line.rs`): at most `INDEX_CONNECTS_PER_SEC` (1) new
  connections a second, and a pause when 8 sites in a row cannot be reached. Also fixed: the result of each
  outlet's read was never saved (a type error in `outlet_result`, ignored), so every pass read all outlets
  again, searched for every feed again, and never let a failing one wait.
- **OAuth sign-in on `/mcp/member`** (#15): dynamic client registration (`/oauth/register`), authorize page,
  1 h access / 30 d refresh tokens, connected apps listed with Disconnect in Settings (migration 14).
- **Embedded npm web components** (#21, #24, #27, #30–#31, #33, #44, #51–#52, #56): `connect-llm-provider`
  (`0.5.1`, translated into all 8 languages) and `page-side-agent` (`0.5.0`, handed `connect-llm-provider` as
  its AI provider), installed via `npm ci` and embedded by `build.rs`; connecting an AI account no longer
  reloads the page.
- **Stitch dossier redesign & Agent News rebrand** (#45, #53): story tabs (**Deep Research**,
  **Central Question**, **The Record**, **Deep Check**), category bar restored, members' comments removed
  from the UI, block-anchored notes and wiki-style edits (up to 24,000 chars), and Deep Check chat replies
  publishable directly to the story as review notes.
- **Desk reviewing agent & revision history** (#45, #49, #53): `src/editorial/review.rs` reviews each note beside the
  current story (up to 12,000 chars), merges accepted notes into `merged_text` or keeps them beside the
  article, and records every change in `story_log` (`/story/{id}/history`, `/agent-log`; migrations 15–17).
- **Autonomous newsroom** (#45): `src/editorial/newsroom.rs` runs scheduled agents from `NEWSROOM_AGENTS` /
  `NEWSROOM_AGENTS_FILE`, exposing state at `GET /api/agents` and Prometheus `newsroom_*` metrics on
  `METRICS_ADDR`.
- **Public claim check & benchmark** (#25, #29, #40): `GET /api/check` and MCP `check_claim` (`src/editorial/claims.rs`)
  match claims against published stories (including `caseFor`/`caseAgainst`) without a model call, evaluated
  by `tools/claims-eval/` and `.github/workflows/claims-eval.yaml`.
- **Free partner MCP tools & newsroom/reopen tools** (#49, #53): `src/mcp/partners.rs` adds `read_page` (Jina
  Reader, also used as fallback in `get_sources`), `fact_checks` (Google Fact Check Tools), `find_papers`
  (OpenAlex), `archived_copy` (Wayback Machine), `check_links` (Google Safe Browsing), and `scholar_papers`
  (Semantic Scholar). Also added `get_story_log`, `get_agent_log`, `list_agents`, and `reopen_debate`
  (screened by `src/mcp/inbound.rs`).
- **Open Agentic Web & conformance** (#26, #28, #37–#39, #41, #54–#55): single admin `friends` list in
  `agent_news.hocon` (with `Lingo Bridge` for loose-text translation and `no-visitor-partners`), turn
  provenance (now the card of `static/agent/agent-run.js`), root `/agent-manifest.json` and
  `/links.json`, SSR story pages (`src/http/page.rs`), Agent Customs removed, `./conformance.sh` and
  `conformance.Dockerfile` added, network and front agent renamed to `agent_news` / `agent_desk` (legacy
  `/agent/altera_news` aliases kept), `/agent/` serving the page, and full `PUBLIC_URL + /mcp` injection.
- **Share & Export menus** (#50): client-side Share (device share sheet, X, Facebook, copy for Matrix,
  Signal, Instagram) and Export (Markdown, HTML, Markdown with Notion import instructions).
- **Reliability & limits** (#22–#23, #35–#36, #46–#48): front page skips single-social-post stories; "Ask
  about this story" runs in the background with progress; translation timeouts stop cleanly; failing
  `site_model` falls back to configured model groups (30 min unusable/no deployment, 5 min busy) plus
  `MODEL_LAST`; plan failure at stage 2 no longer stops builds; search rate limit raised to 100/10 min with
  auto-retry; rewritten articles up to 4,000 words (20-minute read shown in byline).
- **Core platform** (earlier): one enforced Bayesian analysis method (`rhetoric.rs`), staged resumable story
  builds with `geopolitical`/`case` research lens, optional kept translations (including partial),
  high-likelihood summary (`likely:{id}:{lang}`), owner key & guest passes (`deploy/local/`), admin console,
  and level-based telemetry logging.

## Open

- Human verification of the remaining `DRAFT` rows in `tools/claims-eval/claims.tsv`.
- Ideas not yet started: show the live model call (from the activity view) inside a reader's own progress
  card; let an admin cancel a running job.

## To know

- **Migrations** (25 total): 11 `builds`, 12 `passes`, 13 `translations` partial status, 14
  `oauth_clients`/`oauth_grants`, 15 `analyses.anchor`/`distilled` + `story_log`, 16 `analyses.merged_text`,
  17 `analyses.body` limit raised to 24,000 characters, 18 `agent_charges`, 19 `x402_tips`, 20 `payment_replays`,
  21 `note_limits`, 22 and 23 `cashu_callbacks`, 24 the agent's name on notes and log entries, 25 `agent_record`. A database made only from upstream's code before the
  #13 merge recorded `passes` as migration 6, where this code has `analyses`: such a database would skip
  creating `analyses`. Build a fresh one, or create `analyses` by hand from migrations 6–10 before
  migrating.
- **Build prerequisite**: run `npm ci` before `cargo build` or `cargo test` so `connect-llm-provider`
  (`0.5.1`) and `page-side-agent` (`0.5.0`) are installed for `build.rs`.
- The server must be restarted for Rust changes; static files only need a reload.
- `LLM_TIMEOUT_SECS` (300) per call and `LLM_CONCURRENCY` (3) slots; the editor model gets 90 s before
  stories are picked without it.
