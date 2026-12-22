# Altera News: draft description for Devpost

> A draft to edit in your own words. Every claim here was true of the live site on 2026-12-22;
> check it again before you submit.

## Inspiration

Most news gives one country's version of events. A reader who wants to know how the story looks from the
other side has to find, read and translate the press of a rival country themselves.

## What it does

Altera News builds each story from the press of countries that see it differently. Each story says what
is confirmed, what is disputed, and the strongest case on each side together with the other side's reply,
with a link to the outlet behind every point. The site runs in eight languages and translates stories on
request.

The site is also an open agentic website. Its agent network, `altera_news`, runs in the visitor's browser
with the open runtime: a front desk agent, and a skeptic that tests a claim against the story's own
sources. **Explore & discuss** on every page opens it, with 22 tools. It can:

- **Check a claim** against the analysed stories and answer confirmed, disputed or unsupported, with the
  outlets on each side. On a hand-labelled set of 52 claims it agrees with the label 71% of the time
  (labels still in draft; `tools/claims-eval`).
- **Act on the site** after the visitor confirms: weigh a link, ask the analyst, comment or vote. Each
  action that changes something asks first.
- **Ask a partner site's agent.** Translations of a comment, a quote or pasted text go to Lingo Bridge, a
  partner agent on another origin. Before any call, Agent Customs (vendored, pinned by checksum) reads the
  partner's public files and blocks card numbers, keys and passwords from leaving in the request.
- **Show how each answer was made:** under every reply, *How this answer was made* lists which agent
  worked, which tools it called and which partner it asked.

Visitors choose the model: hosted Otari by default, or any OpenAI-compatible provider with their own key,
kept in their browser. Members can use the site's model, and during judging every visitor gets 20 free
calls on it.

## Open to other agents

- A bridge page that other sites' agents can call, sharing eight read actions: the front page, search,
  claim check, a story, its comments, its analyses, trends and the dictionary.
- A public MCP server at `/mcp` (Hermes, Claude and other MCP clients connect to it with one line of
  config), `/llms.txt`, and each story as Markdown at `/md/{id}`.
- Story pages are rendered on the server with their own title, description and NewsArticle data, so
  browser assistants such as Firefox's Smart Window read the story the visitor is on.

## How it is built

- A Rust server (axum, PostgreSQL) and a small page with no framework, under a strict content security
  policy.
- The agent manifest, the network file built from HOCON, and the vendored browser runtime, served with
  CORS for other origins and discoverable at `/.well-known/nsdeploy.json`.
- Effect labels on every site action; the irreversible ones ask first, and tests cover that.
- Deployed on a home k3s cluster with GitOps (Flux).

## Challenges

<!-- Your own words: what was hard (free models thinking aloud before the JSON, sources that block
     crawlers, keeping costs bounded, matching a claim to a story's own arguments), and what you learned. -->

## What's next

<!-- For example: more partner agents, more outlets and languages, finished claim labels. -->

## Try it

See the testing instructions: no account is needed for the assistant, and a guest pass signs a judge in
as a member for free until judging ends.
