# Agent network architecture and spec conformity

How the browser-side assistant on Agent News is structured, why browser actions and `/mcp` tools are separated, and how the network conforms to the Worldwide Agentic Web (WWAW) MVP specification.

## 1. Network architecture

The assistant network is defined in [`static/agent/agent_news.hocon`](../static/agent/agent_news.hocon) and compiled into [`static/agent/agent_news.network.json`](../static/agent/agent_news.network.json) by [`tools/agentify/scripts/build_network.mjs`](../tools/agentify/scripts/build_network.mjs).

### LLM agents

Four LLM agents share the network's `llm_config`:

- **`agent_desk`** (front agent): Handles visitor requests, page state, partner sites, translations, and user-approved writes.
- **`skeptic`**, **`fact_checker`**, **`science_desk`** (specialist sub-agents): Called by `agent_desk` with a story id or claim. None of them has write actions or partner-site access.

### Why `website_*` and `/mcp` are separate

Agent News uses two distinct tool surfaces, kept intentionally disjoint:

1. **Browser actions (`website_*` in [`static/agent/site-actions.js`](../static/agent/site-actions.js)):**
   Executed locally in the visitor's browser by `page-side-agent`'s browser runtime (`runtime/runner.js`). These handle capabilities that require the browser context or the visitor's session:
   - Reading what is on screen and highlighted text (`get_current_view`).
   - Navigating the single-page app (`open_page`).
   - Member/reader writes that require a browser confirmation dialog and CSRF token (`discuss_story`, `ask_story`, `add_analysis`, `improve_story`).
   - Public API reads shared with other agent sites via [`static/agent/bridge/bridge-actions.js`](../static/agent/bridge/bridge-actions.js).

2. **Backend MCP server (`mcp_*` from `/mcp` in [`src/mcp/mod.rs`](../src/mcp/mod.rs)):**
   Discovered dynamically from `/mcp` and restricted in `agent_news.hocon` via an explicit `"only"` allowlist:
   - Server-side data and external research services (`get_sources`, `read_page`, `fact_checks`, `find_papers`, `archived_copy`, `check_links`, `scholar_papers`, `get_story_log`, `get_agent_log`, `list_agents`, `get_comments`, `analysis_method`, `rewrite_story`, and translation tools).
   - `reopen_debate` and `post_comment` stay excluded from the browser assistant's `"only"` list so the page assistant cannot invoke them on a signed-in visitor's behalf.

### Why the `website_` and `mcp_` prefixes exist

Neither prefix is part of the WWAW spec; both are runtime namespacing conventions in `nsdeploy` / `runner.js`:

- `runner.js` prepends `mcp_` to tools discovered from MCP servers.
- `build_network.mjs` and `runner.js` use `website_<name>` to identify browser actions registered from `site-actions.js`.

This keeps browser actions, MCP tools, internal sub-agents, partner networks, and `render_cruse` in one flat tool table for the LLM without name collisions.

## 2. Read/write separation and security

- **Three-tier effect model (`site-actions.js`):**
  - **13 `read` actions** execute without mutating state.
  - **1 `write` action** (`open_page`, reversible SPA navigation).
  - **4 `irreversible` actions** (`discuss_story`, `ask_story`, `add_analysis`, `improve_story`), each gated by an explicit confirmation dialog (`AssistantMount.DIALOGS` in [`static/agent/site.js`](../static/agent/site.js)) showing the exact payload before sending, plus the site's CSRF header.
- **Cross-origin bridge isolation (`bridge/bridge-actions.js`):**
  External agent sites only receive 7 public read-only actions (`get_front_page`, `search_stories`, `check_claim`, `get_story`, `get_analyses`, `get_trends`, `lookup_term`). They cannot access `get_current_view` (private page/selection state) or any write action.
- **Sub-agent least privilege (`agent_news.hocon`):**
  `friends.agents` grants partner sites only to `agent_desk`; `skeptic`, `fact_checker`, and `science_desk` receive only read-only `/mcp` tools and instructions restricting them to read-only tools.
- **MCP confirmation gating (`runner.js`):**
  Any MCP tool without `readOnlyHint: true` requires visitor confirmation before running.
- **Input and prompt-injection defenses:**
  `checked()` and `plainLinks()` in `site-actions.js` validate IDs, URLs, and job IDs and strip opaque encoded links; [`src/mcp/inbound.rs`](../src/mcp/inbound.rs) and [`src/editorial/review.rs`](../src/editorial/review.rs) screen reader submissions and treat user notes as untrusted data.

## 3. Conformity to the WWAW spec and Agent Atlas

The generated network conforms to the [Worldwide Agentic Web MVP Specification (Profile 0.3)](https://github.com/cognizant-ai-labs/agentic-web/blob/main/docs/worldwide_agentic_web_mvp_spec.md) and Agent Atlas checks:

- **Portable data profile (`SHOULD`):**
  [`agent_news.network.json`](../static/agent/agent_news.network.json) uses only the portable data profile: it contains solely the 4 declarative LLM agents (`agent_desk`, `skeptic`, `fact_checker`, `science_desk`), with zero `toolbox` or `coded` entries. Browser actions are registered at runtime from `actions.agentTools` in [`agent-manifest.json`](../static/agent/agent-manifest.json) and [`site-actions.js`](../static/agent/site-actions.js) (which `runner.js` automatically exposes as `website_<name>` when no toolbox entries are present, or the 7 public reads via `bridge/bridge-actions.js` for cross-site callers).
- **JSON Schema inputs (`SHOULD`) and `tools` list (`SHOULD`):**
  Every agent in `agent_news.network.json` declares a `tools` array and a `function.parameters` JSON Schema object, and every action in `actions.agentTools` declares an `inputSchema` with `type: "object"` (verified by [`tests/oaw-papers.test.mjs`](../tests/oaw-papers.test.mjs)).
- **Instruction budget:**
  Prompts in `agent_news.hocon` (`frame_of_reference`, `grounding_rules`, `cruse_rules`, and per-agent instructions) are kept under the 5,000-character budget while preserving `partner_rules` and data-vs-instructions checks:
  - `agent_desk`: 4,925 chars (+1,612 CRUSE context)
  - `skeptic`: 2,624 chars (+1,678 CRUSE context)
  - `fact_checker`: 2,126 chars (+1,678 CRUSE context)
  - `science_desk`: 2,170 chars (+1,678 CRUSE context)

## 4. Verification

```sh
node tools/agentify/scripts/build_network.mjs static/agent/agent_news.hocon \
  --manifest static/agent/agent-manifest.json --check
~/.bun/bin/bun test tests/agent.test.mjs tests/oaw-papers.test.mjs tests/lingo-route.test.mjs
```
