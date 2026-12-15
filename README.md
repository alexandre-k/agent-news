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
| `AGENT_FREE_CALLS` | Assistant calls a day per visitor without an account, on the house key. `0` (the default) turns this off. |
| `FEEDS`, `FEED_MODE` | Feeds the front page starts from, and whether to mix in trends and topics. |
| `SEARCH_BACKENDS`, `SEARXNG_URL`, `BRAVE_API_KEY` | Where coverage is searched. |
| `RETENTION_DAYS`, `ARCHIVE_GRACE_DAYS` | Stories are kept a year, then archived and recoverable for 30 days. |

## Deployment

This repository builds the app. The homelab deployment lives in `homelab-gitops`, which builds the image from a pinned commit of this repository.

## License

Apache 2.0. The agent runtime in `static/agent/runtime` and the build scripts in `tools/agentify` come from [agentic-web](https://github.com/cognizant-ai-labs/agentic-web) under Apache 2.0.
