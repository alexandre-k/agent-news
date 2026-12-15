<p align="center"><img src="docs/brand/altera-news-animated.gif" alt="Altera News" width="560"></p>

# Altera News

*Audi alteram partem: hear the other side.*

Most news tells you one country's version of a story. Altera News reads the same story the way its rivals report it. An American story is checked against Chinese and Iranian coverage, a French one against Russian, a Chinese one against Japanese. Then it shows you what survives.

For every story you get:

- **What happened and what is confirmed:** only facts that sources from opposing camps agree on.
- **What is disputed, and by whom:** each side's version, side by side.
- **The case for and against:** the strongest argument on each side, paired with the strongest reply to it.
- **A truth check:** each key claim rated supported, mixed, unsupported, false or unverifiable. Agreement across rival blocs counts most, and members can publicly agree or disagree with each verdict.
- **Links on everything:** every point cites the articles it rests on.

Start from any feed, even one you distrust, and see which of its claims hold up. Stories are translated into English, Japanese, French, Spanish, Portuguese, German, Russian and Chinese, and sources already in your language are left untouched.

**Free to read.** Members pay a small subscription to bring in stories, ask follow-up questions, comment and vote, and can add credit for more analysis.

**Built to be fast:** a Rust backend (axum, Postgres) using about 15 MB of memory, and a 25 KB page (compressed) with no framework. It also has an MCP endpoint, so AI assistants can read and query the coverage.

## Reading a story

Colors always come with a written label, so nothing depends on color alone:

- **Green:** facts. What happened, what sources from rival camps confirm, and claims the truth check supports.
- **Slate:** arguments that appeal to reason, with evidence, data or logic.
- **Magenta:** arguments that appeal to emotion, with the emotion named (fear, anger, pride and so on). A double magenta rule marks an argument that does both.
- **Orange to blue:** the tone of each outlet's coverage toward the story's main actor, from hostile to approving. Tone is not truth, so it never uses the fact or emotion colors.

Highlight any word or phrase to see its definition and background (from Wiktionary and Wikipedia) and where else it appears on the page. Members, commenters, people and outlets each get a picture drawn from their name.

## Use it with your agent

Altera News is an [Open Agentic Web](https://github.com/cognizant-ai-labs/agentic-web) site:

- **Agent network:** `/agent/altera_news`, described by `/agent/agent-manifest.json` and found through `/.well-known/nsdeploy.json`. It runs in the browser with the bundled runtime, so any agentic site or tool can load it.
- **Assistant on the page:** the *Ask the assistant* button opens a chat that can read the page, look up stories and, after you confirm, discuss a link, ask the analyst, comment or vote. Members use the site's model. Anyone can choose their own model provider and key in its settings instead.
- **Bridge:** other sites may call the public reads (front page, search, stories, comments, verdict votes, trends, word lookup) through `/agent/bridge/action-bridge.html`.
- **MCP:** `/mcp` (streamable HTTP). Reading needs no account. Members can pass their key as a bearer token.
- **Plain text:** `/md/{id}?lang=en` gives a story as Markdown, and `/llms.txt` describes the site.

Each story also has a *Use with your own agent or tool* box: share it, copy a ready-made prompt, open the plain text or copy the MCP address.

## Run it locally

You need Rust (edition 2024) and PostgreSQL.

```sh
export DATABASE_URL=postgres://postgres@127.0.0.1:5432/news
export SESSION_KEY=$(openssl rand -hex 32)
export PUBLIC_URL=http://127.0.0.1:8080 LISTEN_ADDR=127.0.0.1:8080
cargo run -- serve
```

Without `NEWS_HOUSE_KEY` and `BILLING_URL` the site is read-only: no automatic edition, translations or memberships. Tests: `NEWS_TEST_DATABASE_URL=... cargo test` and `node --test tests/*.test.mjs`.

### As the owner, with the k3s server's models

`deploy/local/` runs the site on your own computer with you as its owner and administrator, and takes
the models from llm-gateway on the k3s server over the LAN (`http://llm.home.arpa`). You need Docker
(for PostgreSQL) and Rust, or Docker alone.

```sh
cd deploy/local
./run.sh          # first time: writes .env with a new SESSION_KEY and OWNER_KEY
$EDITOR .env      # put a gateway key in NEWS_HOUSE_KEY (the comment above it says where to find one)
./run.sh check    # one short answer from the gateway, to check the key and the LAN
./run.sh          # database in a container, app with cargo, at http://localhost:8080
```

`./run.sh docker` runs the app in a container instead, on the host's network so that `*.home.arpa`
resolves as it does on your LAN. Open **Settings** and paste `OWNER_KEY` from `.env` to sign in: you are an
administrator and a member, the house key pays for your model calls, and `/admin` is yours. Billing is only
reachable inside the cluster, so there are no paid memberships locally; let others in with guest passes:

```sh
./run.sh cli pass new 7 "Sam"     # prints a code that signs in as a member for 7 days
./run.sh cli pass list
./run.sh cli pass revoke Sam
```

The edition is off in `env.example` so nothing spends model calls until `./run.sh check` passes; set
`EDITION_ENABLED=true` in `.env` to build the front page. `./run.sh stop` stops the database and keeps its data.

After you edit `static/agent/altera_news.hocon` or `static/agent/agent-manifest.json`, rebuild the network file:

```sh
node tools/agentify/scripts/build_network.mjs static/agent/altera_news.hocon --manifest static/agent/agent-manifest.json
```

## Configuration

Settings come from the environment. The main ones:

| Variable | What it does |
| --- | --- |
| `DATABASE_URL`, `SESSION_KEY`, `PUBLIC_URL` | Required. |
| `LLM_URL`, `NEWS_HOUSE_KEY` | An OpenAI-compatible gateway and the key that pays for the edition, translations and members' allowances. |
| `MODEL_ANALYSIS`, `MODEL_FAST`, `MODEL_TRANSLATE`, `AGENT_MODEL` | Models for analysis, quick tasks, translation and the page's assistant. |
| `BILLING_URL`, `BILLING_SERVICE_TOKEN`, `BILLING_CA_FILE` | Memberships and members' credit. |
| `ALLOWANCE_DISCUSS`, `ALLOWANCE_ASK`, `ALLOWANCE_AGENT` | House-paid uses per member per month, then their own credit. |
| `AGENT_FREE_CALLS`, `AGENT_FREE_DAILY_CAP` | Assistant calls a day per visitor without an account, on the house key, and a daily limit for all of them together. `0` (the default) turns each off. |
| `OWNER_KEY` | A secret of at least 24 characters that signs in as the site's owner: an administrator and a member, paid by the house key, with no billing account. |
| `FEEDS`, `FEED_MODE` | Feeds the front page starts from, and whether to mix in trends and topics. |
| `SEARCH_BACKENDS`, `SEARCH_MODE` | Where coverage is searched, in order (see below). `first` (the default) stops at the first option that finds something; `merge` asks them all and mixes the results; `agree` asks them all and puts first the stories several options found. These are the starting values: an administrator can change them on the site (see *Administrators*). |
| `SEARCH_LANGS` | Languages every story is also searched in, with the keywords written as that press would write them. Default `en,fr,ja,zh,pt,ar,hi,es`. |
| `EVENTREGISTRY_API_KEY`, `NEWSCATCHER_API_KEY`, `PERIGON_API_KEY`, `SEARXNG_URL`, `BRAVE_API_KEY` | Keys and addresses for the options that need them. An option without its key is skipped. |
| `INDEX_ENABLED`, `INDEX_INTERVAL_MIN`, `INDEX_KEEP_DAYS` | The local index of outlets' feeds: on, read every 30 minutes, items kept 7 days. |
| `CCNEWS_FILES_PER_DAY` | CC-NEWS files imported into the local index each day (about 1 GB each). `0` (the default) turns it off. |
| `RELATIONS_FILE`, `OUTLETS_FILE` | Your own copy of the country rivalries or the outlet list, in place of the built-in ones. |
| `RETENTION_DAYS`, `ARCHIVE_GRACE_DAYS` | Stories are kept a year, then archived and recoverable for 30 days. |

## Where coverage comes from

| Option | Key | Notes |
| --- | --- | --- |
| `gdelt` | none | GDELT's index of world news, all languages. |
| `local` | none | Altera News's own index: the feeds of about 1,500 outlets in 175 countries and 50 languages (`data/outlets.tsv`), read every 30 minutes and searched in Postgres. Headlines and the outlets' own summaries only. |
| `googlenews` | none | Google News RSS, in the country's or language's edition. |
| `newsmcp` | none | NewsMCP's free event clusters. It has no keyword search, so recent events are fetched and matched here. |
| `eventregistry` | yes | Event Registry (NewsAPI.ai). |
| `newscatcher` | yes | NewsCatcher. |
| `perigon` | yes | Perigon. |
| `searxng`, `brave` | address, key | Web search, for official statements and primary material. |

CC-NEWS, Common Crawl's monthly archive of news pages, can fill the local index too (`CCNEWS_FILES_PER_DAY`): only each page's title and description are kept.

To see which works best for you, run one query in every language through every option:

```sh
altera-news compare "ledger wallet flaw"
altera-news compare "election" --country brazil
```

It prints the hits per language, how many outlets they came from, the time taken and any errors. `altera-news index` reads the feeds that are due and lists those that fail.

## Country rivalries

`data/relations.tsv` scores each pair of countries from 0 to 3 for geopolitics, economy, society and culture, with the date it was last reviewed and why. The story's topic decides which dimension counts most, so a French politics story is checked against Russian media and a Chinese economy story against American media. Relations change, so edit the file (or the copy in `RELATIONS_FILE`) and update the date; a running server picks it up within a minute. `altera-news relations` lists pairs not reviewed for a year.

## The front page

Every `EDITION_INTERVAL_MIN` minutes the server builds a front page of `EDITION_SIZE` stories. Each story is published the moment it's built, so readers see the page fill in one story at a time, and the front page and the admin page show which story is being built and how far it got (`/api/edition/status`). To build one now:

```sh
altera-news edition         # prints each step; if a build is already running, follows it
```

If the editor model's answer can't be read, the stories are picked from the feeds and the candidates' topics instead, and the problem is listed on the admin page. A source that keeps failing there (for example `NewsMCP: HTTP 410`) can be switched off for everyone on `/admin`.

## Version and caching

The footer and `/admin` show the release and the commit the server was built from (`altera-news --version` prints the same, and `/api/version` returns it). The page's script, style and texts are loaded from addresses that change with every build, so a browser never runs an older version after a deploy; a page left open across a deploy offers a reload.

## Polite reading and the fetch cache

Every request to Google News, Google Trends, a newspaper or a trend source (Hacker News, Reddit, Wikipedia, Mastodon, Bluesky) goes through one layer, `src/polite.rs`, with settings per lane on `/admin`:

- **Pace:** a random pause between two requests to the same site (Google's lanes: 3 to 8 seconds, one at a time; newspapers: 2 to 5 seconds per site, 8 sites at once).
- **Too many requests:** a 429 or 503 pauses that site for as long as its `Retry-After` asks, or else 30 seconds, then 60, 120 and so on with jitter, up to 10 minutes. When a stored copy exists it answers instead of waiting.
- **Changed since?** Feeds are asked with `If-None-Match` and `If-Modified-Since`, so an unchanged feed costs a short 304.
- **robots.txt:** followed for newspapers and trend sources, including `Crawl-delay`. It is off by default for Google News and Google Trends, whose RSS feeds are published for readers; an admin can switch it on.
- **Honest name:** requests say `AlteraNews/<version>` with a link to this repository. Nothing poses as a browser to get past a site's limits.
- **The edition's topics** are searched five at a time, their words joined with OR, so Google News is asked twice instead of ten times.

Everything read is kept in Postgres (`fetch_cache`, gzipped) and read from there instead of being fetched again: an article page for 30 days, a feed until its lane's "reuse for" time passes (then a 304 usually confirms it). Copies older than 30 days are deleted every hour. Both numbers are on `/admin`.

Each request logs one line saying what it is for and how often that lane is being asked:

```
fetch google-news: GET news.google.com/rss/search?q=… for edition: topics world, politics, economy, security, tech → 200, 34 KB (0.8 s; next request to news.google.com in 5.3 s; 3 in the last 10 min)
fetch sites: read the copy fetched 2 h ago for edition: story 3 of 8 "Central bank holds rates" · read a source: www.lemonde.fr/…
```

The admin page can switch this to a summary every 10 minutes, or to failures only.

## Free models

Free reasoning models sometimes think aloud in their answer and run out of room before the JSON. Requests ask for the JSON alone, and after such a cut they say so and allow much more room. A model that answers without reasoning in `MODEL_FAST` avoids the wait.

## Administrators

An administrator chooses, for every reader, which news sources are asked, in which order, how their results combine, and the search languages. Changes are saved in the database and every server follows them within a minute, with no redeploy. The page is at `/admin`.

To become the first administrator, sign in on the site, then on the server run:

```sh
altera-news admin code      # prints a one-time code, valid 30 minutes
```

Enter the code under *Administrator* in Settings. Administrators can then make invite codes for others on the admin page. `altera-news admin list` and `altera-news admin remove HANDLE` manage the list from the server; the last administrator can't be removed.

With `OWNER_KEY` set, signing in with it makes you an administrator straight away.

**Guest passes** let someone in as a member without a billing account, for example the judges of a
challenge or a tester: `altera-news pass new DAYS LABEL` prints a code (shown once; only its hash is
kept), valid up to 366 days. They paste it in the sign-in field under Settings, or send it as a bearer
token to `/mcp`. Their model calls come from the house key, within the members' allowance.
`altera-news pass list` shows them and `altera-news pass revoke LABEL` ends one at once.

The admin page also runs a comparison: one search through every source and language, with hits, outlets, speed and errors, the same as `altera-news compare`. Sources that are switched off are compared too, so you can see whether one has recovered. *Back to the server's settings* returns to `SEARCH_BACKENDS`, `SEARCH_MODE` and `SEARCH_LANGS`.

## Deployment

This repository builds the app. The homelab deployment lives in `homelab-gitops`, which builds the image from a pinned commit of this repository.

## License

Apache 2.0. The agent runtime in `static/agent/runtime` and the build scripts in `tools/agentify` come from [agentic-web](https://github.com/cognizant-ai-labs/agentic-web) under Apache 2.0.
