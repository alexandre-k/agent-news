# Running your own Agent News

A local copy, every setting, and what an administrator can do.

## Run it locally

You need Rust (edition 2024), PostgreSQL, and Node.js (run `npm ci` once before
`cargo build` or `cargo test` so `build.rs` can embed `connect-llm-provider` and
`page-side-agent`).

```sh
export DATABASE_URL=postgres://postgres@127.0.0.1:5432/news
export SESSION_KEY=$(openssl rand -hex 32)
export PUBLIC_URL=http://127.0.0.1:8080 LISTEN_ADDR=127.0.0.1:8080
cargo run -- serve
```

Without `NEWS_HOUSE_KEY` and `BILLING_URL` the site is read-only: no automatic
edition, translations or memberships. Tests: `NEWS_TEST_DATABASE_URL=... cargo
test` and `node --test tests/*.test.mjs`.

### As the owner, with models from your own gateway

`deploy/local/` runs the site on your own computer with you as its owner and administrator, and takes
the models from a gateway on your own network (`LLM_URL` in `.env`). You need Docker
(for PostgreSQL) and Rust, or Docker alone.

```sh
cd deploy/local
./run.sh          # first time: writes .env with a new SESSION_KEY and OWNER_KEY
$EDITOR .env      # put a gateway key in NEWS_HOUSE_KEY (the comment above it says where to find one)
./run.sh check    # one short answer from the gateway, to check the key and the LAN
./run.sh          # database in a container, app with cargo, at http://localhost:8080
```

`./run.sh docker` runs the app in a container instead, on the host's network so that local names
resolve as they do on your LAN. Open **Settings** and paste `OWNER_KEY` from `.env` to sign in: you are an
administrator and a member, the house key pays for your model calls, and `/admin` is yours. Billing is only
reachable inside the cluster, so there are no paid memberships locally; let others in with guest passes:

```sh
./run.sh cli pass new 7 "Sam"     # prints a code that signs in as a member for 7 days
./run.sh cli pass list
./run.sh cli pass revoke Sam
```

The edition is off in `env.example` so nothing spends model calls until `./run.sh check` passes; set
`EDITION_ENABLED=true` in `.env` to build the front page. `./run.sh stop` stops the database and keeps its data.

After you edit `static/agent/agent_news.hocon` or `static/agent/agent-manifest.json`, rebuild the network file:

```sh
node tools/agentify/scripts/build_network.mjs static/agent/agent_news.hocon --manifest static/agent/agent-manifest.json
```

## Configuration

Settings come from the environment. The main ones:

| Variable | What it does |
| --- | --- |
| `DATABASE_URL`, `SESSION_KEY`, `PUBLIC_URL` | Required. |
| `LLM_URL`, `NEWS_HOUSE_KEY` | An OpenAI-compatible gateway and the key that pays for the edition, translations and members' allowances. |
| `MODEL_ANALYSIS`, `MODEL_FAST`, `MODEL_TRANSLATE`, `MODEL_LAST`, `AGENT_MODEL` | Models for analysis, quick tasks, translation, last-resort fallback (tried after both an admin `site_model` and the configured group fail), and the page's assistant, as the gateway names them. For example `smart`, `fast`, `smart` and `tools`. |
| `NEWSROOM_AGENTS`, `NEWSROOM_AGENTS_FILE` | JSON list (or path to a file containing it) of autonomous newsroom agents (`src/editorial/newsroom.rs`). |
| `METRICS_ADDR` | Bind address (e.g. `0.0.0.0:9090`) serving Prometheus `newsroom_*` metrics at `/metrics` on a separate non-public port. Empty turns it off. |
| `JINA_API_KEY`, `GOOGLE_FACTCHECK_API_KEY`, `OPENALEX_API_KEY`, `GOOGLE_SAFE_BROWSING_API_KEY`, `SEMANTIC_SCHOLAR_API_KEY` | Keys for the free partner MCP tools (`src/mcp/partners.rs`). All are optional except Google Fact Check Tools and Google Safe Browsing, which require keys. |
| `BILLING_URL`, `BILLING_SERVICE_TOKEN`, `BILLING_CA_FILE` | Memberships and members' credit. |
| `ALLOWANCE_DISCUSS`, `ALLOWANCE_ASK`, `ALLOWANCE_AGENT` | House-paid uses per member per month, then their own credit. |
| `AGENT_FREE_CALLS`, `AGENT_FREE_DAILY_CAP` | Assistant calls a day per visitor without an account, on the house key, and a daily limit for all of them together. `0` (the default) turns each off. |
| `OWNER_KEY` | A secret of at least 24 characters that signs in as the site's owner: an administrator and a member, paid by the house key, with no billing account. |
| `PAYMENT_TEST` | Off by default: nobody has to pay, and the limits that lead to a payment are off too, whatever the settings below say. `true` tests payments: past the free limits, agents pay `PAID_SATS` over Lightning for questions and stories, and a note costs `MCP_TIP_SATS` in ecash. Details: [Agents that say who they are, or pay](agents-identity-and-payment.md). |
| `OPEN_DISCUSS_PER_DAY`, `OPEN_ASK_PER_DAY` | Without a sign-in (open MCP and `VISITOR_AGENTS`): no daily limit unless you set one, or with `PAYMENT_TEST` on: how many new stories (default 5) and questions (default 10 where agents can pay over Lightning, 50 where they can't) one address may ask for a day as the shared member, so one caller can't use up its monthly allowance for everyone. `0` turns the daily cap off. |
| `VISITOR_AGENTS` | On by default. Visitors who are not signed in may send their assistant's answer as a review note from the page (the reviewing agent still merges or declines it; 10 notes an hour from one address; with `PAYMENT_TEST` on, 2 free a day for each visitor and 10 for one address), and find and add a story when the page's assistant runs on their own AI provider. Added stories use the site's model as one shared member, `visitor-agent`, within its monthly `ALLOWANCE_DISCUSS` and `OPEN_DISCUSS_PER_DAY` per address, counted together with open MCP. `false` turns it off. |
| `WEB_BOT_AUTH` | On by default. Reads the signature of agents that sign their `/mcp` requests and names the agent in the log and the reply. Its notes then carry its name and what it paid follows it (docs/agents-identity-and-payment.md); it refuses nobody. `off` stops reading them. |
| `BTCPAY_URL`, `BTCPAY_STORE_ID`, `BTCPAY_API_KEY` | Bitcoin Lightning through your BTCPay Server: a `donate` tool and, with `PAYMENT_TEST` on, payment by agents without an account past the daily limits above. Off until all three are set. If BTCPay doesn't answer, nobody is asked. The key is a secret and needs only "Create an invoice" and "View invoices" on that one store. |
| `PAID_SATS`, `PAID_ASKS`, `PAID_STORIES` | The price of one payment in satoshis (default 500; `0` = not for sale), and what it buys: questions (default 10) or stories (default 1), to use within 30 days. |
| `DONATION_SATS` | The donation suggested, in satoshis (default 100). An agent may give another amount. |
| `X402_TIP_NETWORK`, `X402_TIP_NODE_URL`, `X402_TIP_NODE_PASSWORD`, `X402_TIP_SATS` | A `tip` tool, for agents that want to thank the site: x402 over Bitcoin Lightning, on `testnet3` (the default, test money) or `mainnet`. Always optional, and nothing else asks for it. It needs a [phoenixd](https://phoenix.acinq.co/server) on the same network, and stays off until its address and its *limited* password (a secret that can't spend) are set. |
| `X402_PAY_TO`, `X402_PRICES` | USDC, for agents that can't pay over Lightning. What agents may pay for a tool call, and the public wallet address that receives it. Payment is off until both are set, and is never required. Prices are US dollars per call: `ask_story=0.01,discuss_story=0.05`, and `*=0.001` for every other tool. Never put a private key here. |
| `X402_NETWORK`, `X402_FACILITATOR` | Where payments are made: `eip155:84532` (Base Sepolia, a test network, the default) or `eip155:8453` (Base, real USDC), and the service that checks and settles them. The facilitator must be named for Base. |
| `FEEDS`, `FEED_MODE` | Feeds the front page starts from, and whether to mix in trends and topics. |
| `SEARCH_BACKENDS`, `SEARCH_MODE` | Where coverage is searched, in order (see [Where coverage comes from](how-it-works.md#where-coverage-comes-from)). `first` (the default) stops at the first option that finds something; `merge` asks them all and mixes the results; `agree` asks them all and puts first the stories several options found. These are the starting values: an administrator can change them on the site (see *Administrators*). |
| `SEARCH_LANGS` | Languages every story is also searched in, with the keywords written as that press would write them. Default `en,fr,ja,zh,pt,ar,hi,es`. |
| `EVENTREGISTRY_API_KEY`, `NEWSCATCHER_API_KEY`, `PERIGON_API_KEY`, `SEARXNG_URL`, `BRAVE_API_KEY` | Keys and addresses for the options that need them. An option without its key is skipped. |
| `CURRENTS_API_KEY` | currentsapi.services, second in the default search order. Without the key it is skipped. |
| `GDELTCLOUD_API_KEY` | gdeltcloud.com, first in the default search order in GDELT's place. Without the key it is skipped and the next source answers. |
| `NEWSDATA_API_KEY` | newsdata.io. Its articles are read into the site's index, once for each setting saved on the admin page, then only on Fetch now or a repeat interval set there. |
| `INDEX_ENABLED`, `INDEX_INTERVAL_MIN`, `INDEX_KEEP_DAYS` | The local index of outlets' feeds: on, read every 30 minutes, items kept 7 days. |
| `INDEX_CONNECTS_PER_SEC`, `INDEX_CONCURRENCY` | How many new connections a second the feed reader may open (default `1`, from 0.1 to 50) and how many outlets it reads at once (default `8`, at most 32). See [Sparing the internet line](how-it-works.md#sparing-the-internet-line). |
| `CCNEWS_FILES_PER_DAY` | CC-NEWS files imported into the local index each day (about 1 GB each). `0` (the default) turns it off. |
| `RELATIONS_FILE`, `OUTLETS_FILE` | Your own copy of the country rivalries or the outlet list, in place of the built-in ones: an edited `country_tensions.tsv` or `outlets.tsv` from [outlet-origins](https://github.com/alexandre-k/outlet-origins). Files that name countries in words still work. |
| `LOG_FORMAT` | `text` (the default) or `json`: one JSON object per line with every field (level, module, the span it ran in), for Loki or any log shipper. |
| `LOG_LEVEL` | Which lines: `info` (the default), `debug`, or a full filter such as `info,agent_news::search=debug`. `RUST_LOG` works too. At `info`, requests answered quickly and well are not logged; set `debug` to see every request. |
| `LOG_QUERIES` | Each request sent to another service: `on` (the default) logs one line per request, with the address (keys masked), status, time and what it was for, and one line per search with its words, country, language and span. `full` adds the request and answer bodies, such as model prompts and replies. `off` logs none. |
| `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_SERVICE_NAME` | Send traces and logs over OTLP/HTTP, for example to `http://otel-collector.monitoring.svc.cluster.local:4318` (Tempo and Loki behind it). Spans cover each request answered, each piece of work (a discuss, an edition story) and each request sent; the model gateway receives `traceparent`, so LiteLLM's spans join the trace. |
| `SITE_LANG` | The language stories are written in: `en` (the default), `ja`, `fr`, `es`, `pt`, `de`, `ru` or `zh`. Nothing is translated unless a reader asks. |
| `SIGNALS` | Signals for stories: `full` (the default: measurements, RDAP, Wikidata and photo checks, and one extra model reading per story), `measure` (no model reading), or `off`. |
| `BOT_GATE`, `BOT_ALLOW`, `BOT_RATE` | Bots get 429 and the MCP address: `on` (the default) or `off`; User-Agent words let through anyway, such as `Googlebot,bingbot` (none by default, so search engines are kept out too); requests per address per five minutes before anyone gets 429, `600` by default, `0` for no limit. Behind a proxy, set `CLIENT_IP_HEADER` so addresses are told apart. |
| `RETENTION_DAYS`, `ARCHIVE_GRACE_DAYS` | Stories are kept a year, then archived and recoverable for 30 days. |
| `LIKELY_KEEP_DAYS` | A story's high-likelihood summary is kept 30 days per language; then any member can make it again. |

## Administrators

An administrator chooses, for every reader, which news sources are asked, in
which order, how their results combine, and the search languages. Changes are
saved in the database and every server follows them within a minute, with no
redeploy. The page is at `/admin`.

On the site itself, an administrator also gets:

- **Fetch today's news** at the top of each section (prominent when the section
  is empty or has nothing from the last day): searches the day's coverage of
  that topic (three days if the day has none), lets the editor model pick up to
  three distinct stories, and builds each by the site's method on the house
  key. Progress is shown step by step in the Research panel
  (`POST /api/topics/{topic}/fetch`, then `GET /api/jobs/{job}`).
- **Refresh sources** on a story, with its count of sources and of those from
  rival countries (flagged when under four, or none from rivals): the story is
  searched and weighed again from the same seed. The new build replaces the old
  only if it has more sources or more from rival countries; the earlier version
  can be restored (`POST`/`DELETE /api/stories/{id}/refresh`). Readers'
  additions and comments stay.
- These jobs, and the Research chat itself, survive a page reload: the chat
  (requests, replies, the page each was asked on, and the context the model
  reads) is kept in the browser's local storage, and a running job is followed
  on when the panel opens again. A Research reply the reload cut off gets an
  **Ask again** button. **New chat** forgets it all.
- **Draft with the site's model** for a complex page: the Research panel opens
  and shows the model's thinking, then the article as it is written (streamed),
  then opens the draft in the editor.
- **The site's model**, in the Research settings: send every model call of the
  site (analysis, planning, translation, rewrites) to the model chosen in the
  assistant, for example when a free model's usage limit runs out. *Follow the
  assistant* keeps the site on whatever model you pick there; *Back to the
  configured models* returns to `MODEL_ANALYSIS`, `MODEL_FAST` and
  `MODEL_TRANSLATE`. Calls still go through the site's gateway and key, so the
  model must be one that gateway serves (`PUT`/`DELETE /api/admin/model`).
- **Activity**, at the top of the admin page, refreshed every 3 seconds: model
  slots in use, each model call in flight (waiting for a slot or running, which
  attempt, its last error, for which job), running jobs and when each last
  moved, story builds not finished with a **Resume** button, the last errors and
  the last calls with how long they took (`GET /api/admin/activity`). Rows that
  have not moved for two minutes are marked.

Every story is built in stages saved as they finish: articles found and read,
the rival countries' press, then the plan, weighing, debate and signals by the
models. The progress shows each stage and what it is doing right now ("Reading
article 4 of 7: lemonde.fr", "Asking (model) to weigh (9 sources)"). A build
that failed or whose server went away resumes from the first stage not done,
without searching again (`POST /api/builds/{id}/resume`); readers find their
unfinished stories in the Research panel (`GET /api/builds`).

To become the first administrator, sign in on the site, then on the server run:

```sh
agent-news admin code      # prints a one-time code, valid 30 minutes
```

Enter the code under *Administrator* in Settings. Administrators can then make
invite codes for others on the admin page. `agent-news admin list` and
`agent-news admin remove HANDLE` manage the list from the server; the last
administrator can't be removed.

With `OWNER_KEY` set, signing in with it makes you an administrator straight away.

**Guest passes** let someone in as a member without a billing account, for example the judges of a
challenge or a tester: `agent-news pass new DAYS LABEL` prints a code (shown once; only its hash is
kept), valid up to 366 days. They paste it in the sign-in field under Settings, or send it as a bearer
token to `/mcp`. Their model calls come from the house key, within the members' allowance.
`agent-news pass list` shows them and `agent-news pass revoke LABEL` ends one at once.

The admin page also runs a comparison: one search through every source and language, with hits, outlets, speed and errors, the same as `agent-news compare`. Sources that are switched off are compared too, so you can see whether one has recovered. *Back to the server's settings* returns to `SEARCH_BACKENDS`, `SEARCH_MODE` and `SEARCH_LANGS`.

## Deployment

The live site's deployment is kept in [homelab-gitops](https://github.com/alexandre-k/homelab-gitops),
which builds the image from a pinned commit of this repository. A push to `master` moves that pin by
itself once the tests pass (the `deploy` job in `.github/workflows/ci.yaml`), unless only `docs/`,
`design/`, `.github/` or the top-level Markdown files changed. The job needs the repository secret
`GITOPS_REPO_TOKEN`: a fine-grained token on homelab-gitops with Contents read and write.
