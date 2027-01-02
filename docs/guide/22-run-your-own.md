# 22. Run your own site

Agent News is open source under the Apache licence 2.0. You can run it on a laptop for yourself, or as a site of your own with other feeds, other countries and other rules.

![The programs around the server. Only the database is required. Without a model gateway the site can be read but writes nothing.](figures/running.svg)

## The quick way

You need Docker, for the database, and Rust and Node.js. `deploy/local/` runs the site on your computer with you as its owner.

```sh
cd deploy/local
./run.sh          # the first time: writes .env with fresh secrets
$EDITOR .env      # put a key for your model server in NEWS_HOUSE_KEY, and its address in LLM_URL
./run.sh check    # asks the model for one short answer
./run.sh          # starts the database and the site at http://localhost:8080
```

`./run.sh docker` runs the site in a container as well, so that you need neither Rust nor Node.js. `./run.sh stop` stops the database and keeps its data.

Open **Settings** and paste `OWNER_KEY` from `.env`. You are now an administrator and a member. The front page isn't built until you set `EDITION_ENABLED=true`, so nothing spends model time before you want it to. Let others in with guest passes:

```sh
./run.sh cli pass new 7 "Sam"      # a code that works for 7 days
```

## By hand

```sh
npm ci                             # the page's two components, which the build embeds
export DATABASE_URL=postgres://postgres@127.0.0.1:5432/news
export SESSION_KEY=$(openssl rand -hex 32)
export PUBLIC_URL=http://127.0.0.1:8080 LISTEN_ADDR=127.0.0.1:8080
cargo run -- serve
```

Without `NEWS_HOUSE_KEY` and `BILLING_URL` the site only shows what it has: no front page, no translations, no memberships.

## The commands

The one program is both the server and its tools:

| Command | What it does |
| --- | --- |
| `agent-news serve` | The site, with its loops for the front page, the feeds and clean-up |
| `agent-news migrate` | Brings the database up to date, then stops. `serve` does it too |
| `agent-news edition` | Builds a front page now and shows each step |
| `agent-news agent <edition\|reviewer\|newsroom\|repair>` | Runs one server-side agent as its own container (`lastminutus`, `rejectus`, `insomnius`, `fixitus`). Pass `--only <name>` to run a single newsroom persona. Reference k3s manifests are in [`deploy/k3s/`](../../deploy/k3s/README.md) |
| `agent-news trends`, `agent-news index` | Reads the trends, or the feeds that are due |
| `agent-news compare "words" [--country NAME]` | Runs one search through every source and language: hits, outlets, speed, errors |
| `agent-news refresh STORY_ID…` | Searches again and rebuilds these stories |
| `agent-news relations` | Lists country pairs that nobody has reviewed for a year |
| `agent-news relabel [--apply]` | Finds sources whose country or side is marked wrong by today's rules |
| `agent-news ccnews [n]` | Imports the newest files of Common Crawl's news archive, about 1 GB each |
| `agent-news admin code`, `list`, `remove HANDLE` | Administrators (Chapter 23) |
| `agent-news pass new DAYS [LABEL]`, `list`, `revoke LABEL` | Guest passes (Chapter 23) |
| `agent-news version` | The version and the commit it was built from |

## Make it a different newspaper

**Other feeds.** `FEEDS` lists RSS or Atom addresses. With `FEED_MODE=only` the front page is made from those alone: security advisories, energy policy, your town.

**Other rivalries.** Copy `country_tensions.tsv` and `outlets.tsv` from [outlet-origins](https://github.com/alexandre-k/outlet-origins), edit them, and point `RELATIONS_FILE` and `OUTLETS_FILE` at your copies. A running server notices a change within a minute.

**Another language.** `SITE_LANG` sets the language in which stories are written: `en`, `ja`, `fr`, `es`, `pt`, `de`, `ru` or `zh`.

**Other search sources.** `SEARCH_BACKENDS` gives them in order. These need no key:

| Source | What it is |
| --- | --- |
| `local` | The site's own index of about 1,500 outlets' feeds, read every 30 minutes |
| `googlenews` | Google News, by country and language |
| `gdelt` | GDELT's index of world news |
| `bluesky`, `mastodon` | Public posts. A post counts for a country only if its author's address belongs to that country |

And these need a key or an address: `gdeltcloud`, `currents`, `eventregistry`, `newscatcher`, `perigon`, `searxng`, `brave`. A source without its key is skipped. `SEARCH_MODE=first` stops at the first source that finds something, `merge` asks all and mixes the results, and `agree` asks all and puts first what several of them found.

Keep `local` on. The more outlets it covers, the more articles can really be read.

## Put it on the internet

The `Dockerfile` builds one small image with a single program in it and no shell. Behind a proxy, set `CLIENT_IP_HEADER` to the header in which *your* proxy writes the visitor's address, and make sure that nobody can reach the server around the proxy. Limits by address depend on it.

The live site is described in [homelab-gitops](https://github.com/alexandre-k/homelab-gitops), which builds the image from a pinned commit. A push to `master` that passes the tests moves that pin by itself, unless it changed only `docs/`, `design/`, `.github/` or the Markdown files at the top. The job needs the secret `GITOPS_REPO_TOKEN`, which may only read and write that one repository.

## Watch it

- **Logs.** `LOG_FORMAT=json` for a log collector. `LOG_LEVEL=debug` shows every request. `LOG_QUERIES=full` adds what was sent to other services, including prompts, with keys masked.
- **Metrics.** `METRICS_ADDR=0.0.0.0:9090` serves Prometheus counters (plus `/healthz` and `/readyz`) on a separate non-public port: browser assistant turns/tools (`knowitallus`, `contrarius`, `nuancius`, `pedantus`, `polyglottus`), front-page & story builds (`lastminutus`), review decisions (`rejectus`), repairs (`fixitus`), newsroom turns (`insomnius`), LLM calls, MCP tools, and payments. A Grafana dashboard for all agents, per-container workers, and storage quotas is in [`deploy/monitoring/agent-news-agents.json`](../../deploy/monitoring/agent-news-agents.json), and one for tips is in [`monitoring/`](../../monitoring).
- **Traces & prompt capture.** `OTEL_EXPORTER_OTLP_ENDPOINT` sends traces and logs over OTLP/HTTP (joining browser `traceparent` calls from `/api/*` and `/api/agent/log` through to the server and LiteLLM). `OTEL_CAPTURE_PROMPTS` controls captured text (`off`, `summary` default, or `full`) with secrets always scrubbed.
- **Storage limit & rotation.** Keep combined Loki, Tempo, and Prometheus data strictly **≤ 100 GiB** (recommended split: 50/35/15 GiB) using [`deploy/monitoring/rotate-telemetry.sh`](../../deploy/monitoring/rotate-telemetry.sh) with per-namespace quotas. See [`docs/observability.md`](../../docs/observability.md).
- **`/admin`** shows what is running this minute.

## List it for agents

[`server.json`](../../server.json) describes the site for the public registry of MCP servers, where agents' owners look for tools:

```sh
mcp-publisher login github
mcp-publisher validate
mcp-publisher publish
```

A published version can't be changed. Raise the number in `Cargo.toml` and `server.json` for the next one. To publish under your own domain instead of a GitHub name, set `MCP_REGISTRY_AUTH_RECORD`.

## Working on the code

[ARCHITECTURE.md](../../ARCHITECTURE.md) explains how the source is laid out, and [AGENTS.md](../../AGENTS.md) holds the rules for people and agents who change it. The tests need a PostgreSQL that they may write to:

```sh
NEWS_TEST_DATABASE_URL=postgres://postgres@127.0.0.1:5432/news_test cargo test --workspace
node --test tests/*.test.mjs
node tools/claims-eval/run.mjs --base http://localhost:8080   # how well claims are matched to stories
```
