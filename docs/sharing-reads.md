# What other agent sites can read from Agent News

Agent News is an agent site in the Open Agentic Web: other sites' assistants can call
its network, `agent_news`, the way a visitor's assistant does on this site. This page
says what they can and can't do, and gives `curl` commands to check it yourself.

## In short

- **Live for callers** means that the site shares *live reads* with *any caller*: an
  assistant on any other site can ask Agent News for its current stories and get
  them, without signing in and without anyone adding that site to a list first.
- Since #70, `friends.callers` in `static/agent/agent_news.hocon` is `["*"]`, so every
  site may call seven public reads through the bridge. Before #70 it named one site,
  Lingo Bridge, so every other site got nothing.
- Nothing on the bridge writes, costs money or sees a visitor's account. Each read
  calls the same public JSON API a browser uses for the public pages.
- The Rayo ranker scores this as **live** ("Shares live reads with any caller", 10%
  of the score). Its line for Agent News should read *shares get_front_page,
  search_stories, check_claim, get_story, get_analyses, get_trends, lookup_term with
  any site* once the live site runs a version with #70.

## Who could call what

| | Before #70 | After #70 |
| --- | --- | --- |
| Another agent site, through the bridge | Lingo Bridge only; every other site got an empty list | Any site: the seven reads below |
| Writes through the bridge | None | None |
| An agent over `/mcp` (no key) | The read tools; until Jan 19, 2027 also the write tools as the shared demo member | Unchanged |
| The assistant on this site's own pages | Its own list (below) | Unchanged |

## The seven shared reads

They are listed in `SHARED` in `static/agent/bridge/bridge-actions.js`. Each one calls
one public API path. The same data is also on `/mcp`, except `lookup_term`.

| Bridge read | Public API path | `/mcp` tool | What it returns |
| --- | --- | --- | --- |
| `get_front_page` | `GET /api/edition?lang=en` | `front_page` | The front page's stories, ids and summaries |
| `search_stories` | `GET /api/stories?q=...` | `list_stories` | Stories matching words or a topic |
| `check_claim` | `GET /api/check?claim=...` | `check_claim` | confirmed, disputed or unsupported, with the matching story |
| `get_story` | `GET /api/stories/{id}?lang=en` | `get_story` | One story's whole analysis |
| `get_analyses` | `GET /api/stories/{id}/analyses` | `list_analyses` | What readers added with their own models |
| `get_trends` | `GET /api/trends` | `trends` | What people are talking about now |
| `lookup_term` | `GET /api/lookup?q=...&lang=en` | none | Dictionary and encyclopedia background for a term |

## What stays off the bridge, and why

The page assistant has more actions than the bridge shares. These stay off it:

- `get_current_view` and `open_page`: they read or move the visitor's own page, which
  another site's assistant has no business doing.
- `discuss_story`, `ask_story`, `add_analysis` and `improve_story`: they write or
  spend the site's model allowance. They ask the visitor first on this site, and the
  bridge has no visitor to ask.
- `find_coverage`: members only.
- `check_job`: only useful after `discuss_story`, which is off.
- `read_feed`: it makes the site fetch any address a caller gives, which a stranger
  could use to load other sites through Agent News.
- `get_partners`: it lists who this assistant may contact, which is about this site's
  own assistant, not the news.
- `deep_check`: it reshapes the same data `get_story` already returns, so a caller
  loses nothing.

## How the bridge differs from `/mcp` and from the page assistant

- **The bridge** (`/agent/bridge/action-bridge.html`) runs in a browser. Another site's
  assistant loads that page in a hidden frame, the page loads
  `bridge/bridge-actions.js`, and the two talk with `postMessage`. Calls run on this
  site's origin, with no cookie: the session cookie is `SameSite=Lax`, so a request
  made inside another site's frame carries no sign-in. Seven reads, nothing else.
- **`/mcp`** is a server endpoint for agents outside a browser (Claude Code, Hermes,
  scripts). Reading needs no key. A key, a guest pass or a signed-in app unlocks the
  write tools. Until Jan 19, 2027 (`MCP_OPEN_UNTIL`), a call without a key can also use
  the write tools as one shared demo member, with 5 new stories and 50 questions a day
  per address.
- **The page assistant** on this site has the 18 actions in `actions.agentTools` of
  `/agent-manifest.json` (reads and, after the visitor confirms, writes), plus the
  `/mcp` tools listed under `"only"` for `agent_desk` in `agent_news.hocon`.

## Check it with `curl`

Set the site first:

```sh
export SITE="https://news.packetwraith.site"   # or http://localhost:8080
```

### Which version is running

```sh
curl -sS "$SITE/api/version"
```

```json
{"build":"…","commit":"f2f775c…","version":"0.1.0"}
```

`f2f775c` and every version since #70 (`50f7438`) share the reads. On an older one,
such as `37c3d4b`, the next command shows only Lingo Bridge.

### Who may call the bridge

```sh
curl -sS "$SITE/agent/bridge/callers.js"
```

```js
// Written by build_network.mjs from friends.callers in the network's HOCON: do not edit.
// The sites whose agents may call this network's shared reads through its bridge.
export const CALLERS = ["*"];
```

`["*"]` means any site. Before #70 the list held one Lingo Bridge address.

### Which reads the bridge shares

```sh
curl -sS "$SITE/agent/bridge/agent-manifest.json"
curl -sS "$SITE/agent/bridge/bridge-actions.js" | grep 'const SHARED'
```

The manifest names the module, and the module lists the seven reads:

```json
{ "networks": [{ "name": "agent_news" }], "actions": { "version": 1, "module": "./bridge-actions.js" } }
```

```js
const SHARED = ["get_front_page", "search_stories", "check_claim", "get_story", "get_analyses", "get_trends", "lookup_term"];
```

### That other sites may frame the bridge and read the network

```sh
curl -sSI "$SITE/agent/bridge/action-bridge.html" | grep -iE '^(HTTP|x-frame-options|content-security-policy)'
curl -sSI -H 'Origin: https://example.org' "$SITE/agent-manifest.json" | grep -i '^access-control-allow-origin'
curl -sSI -H 'Origin: https://example.org' "$SITE/agent/agent_news.network.json" | grep -i '^access-control-allow-origin'
```

The bridge page answers `200` with a `content-security-policy` that has no
`frame-ancestors` and no `x-frame-options` line, so any site may load it in a frame.
Both JSON files answer `access-control-allow-origin: *`.

### The public API behind a read

The JSON API is for browsers. `curl` gets `429 Too Many Requests`, with a pointer to
`/mcp`, on purpose (`BOT_GATE`, see [Using curl and MCP](curl-and-mcp.md)):

```sh
curl -sS -o /dev/null -w '%{http_code}\n' "$SITE/api/check?claim=The+central+bank+held+interest+rates+steady."
```

```
429
```

So open it in a browser instead, where it answers JSON:

```
https://news.packetwraith.site/api/check?claim=The+central+bank+held+interest+rates+steady.
```

```json
{"basis":"no_coverage","claim":"The central bank held interest rates steady.","method":"Matched against the analyses Agent News has published, …","note":"No story Agent News has analysed reports this…", …}
```

On a local run started with `BOT_GATE=off`, `curl` reads every path in the table above.

### The same read over `/mcp`

```sh
curl -sS "$SITE/mcp" \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"check_claim","arguments":{"claim":"The central bank held interest rates steady."}}}' \
  | jq -r '.result.content[0].text' | jq '{basis, claim}'
```

```json
{ "basis": "no_coverage", "claim": "The central bank held interest rates steady." }
```

The answer is the same JSON as the API path's. On the live site, a claim the site has
covered gives `confirmed`, `disputed` or `unsupported` with the story. The front page
works the same way:

```sh
curl -sS "$SITE/mcp" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"front_page","arguments":{"lang":"en"}}}' \
  | jq '.result.structuredContent.stories | length'
```

It prints how many stories are on the front page.

## Try the bridge itself in a browser

`curl` can show who may call the bridge and what it shares, but not run a call: the
bridge answers only `postMessage` from a page that framed it. To run it:

1. Open [Rayo](https://akshit9162.github.io/rayo/#check), paste
   `https://news.packetwraith.site` under *Check your site* and press *Check*. Your
   browser loads the bridge the way other agent sites do. The `live_for_callers` line
   should say that it shares the seven reads with any site. Rayo's daily crawl updates
   its public board the next day.
2. Or, from any agent site's network, add `https://news.packetwraith.site/agent_news`
   to a front agent's `tools` and `https://news.packetwraith.site` to its manifest's
   `allowed_peers`, then ask that site's assistant "What is on Agent News's front page?"

## Change who may call

List the origins in `friends.callers` in `static/agent/agent_news.hocon` (`[]` lets no
site in), then rebuild the network files:

```sh
node tools/agentify/scripts/build_network.mjs static/agent/agent_news.hocon --manifest static/agent/agent-manifest.json
```

Only add a read to `SHARED` when it returns what the public pages already show and
changes nothing.
