# Altera News: draft description for Devpost

> A draft to edit in your own words. Check every claim against the live site before you submit.

## Inspiration

Most news gives one country's version of events. A reader who wants to know how the story looks from the
other side has to find, read and translate the press of a rival country themselves.

## What it does

Altera News builds each story from several countries' media, chosen by how much the countries disagree,
and checks every claim against the others, with a link on every point. Readers can weigh a link of their
own, ask questions, comment and vote on the verdicts. The site runs in eight languages and translates
stories on request.

The site is also an open agentic website. It publishes an agent network (`altera_news`, with a front desk
agent and a skeptic that argues the other side from the story's own sources) that runs in the visitor's
browser with the open runtime. The *Research* button at the top of every page opens it. It reads the page,
looks up stories, and, after the visitor confirms, acts on the site: weigh a link, ask the analyst,
comment or vote. Each action that changes something has its own confirmation.

Visitors choose the model: hosted Otari by default, or any OpenAI-compatible provider with their own key,
kept in their browser. Members can use the site's model instead.

## How it is built

- A Rust server (axum, PostgreSQL) and a small page with no framework, under a strict content security policy.
- The agent manifest, the network file built from HOCON, and the vendored browser runtime, served with
  CORS for other origins and discoverable at `/.well-known/nsdeploy.json`.
- Sixteen site actions with effect labels; the irreversible ones ask first, and tests cover that.
- For other agents: a bridge page that other sites' agents can call, an MCP endpoint at `/mcp`,
  `/llms.txt`, and each story as Markdown at `/md/{id}`.

## Challenges

<!-- Your own words: what was hard (free models thinking aloud before the JSON, sources that block
     crawlers, keeping costs bounded), and what you learned. -->

## What's next

<!-- For example: a partner network on another origin, more outlets and languages. -->

## Try it

See the testing instructions: a guest pass signs a judge in as a member for free until judging ends.
