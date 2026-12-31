# 3. A first conversation

This chapter talks to the site by hand. You need `curl`, which sends a web request, and `jq`, which prints JSON. No account, no key.

![A whole first conversation. Every message is one web request to the same address, and every answer comes back at once.](figures/first_conversation.svg)

## Introductions

The client speaks first. It says which version of MCP it would like, what it can do and what it is called.

```sh
curl -s "$SITE/mcp" -H 'content-type: application/json' -d '{
  "jsonrpc": "2.0", "id": 1, "method": "initialize",
  "params": {
    "protocolVersion": "2025-06-18",
    "capabilities": {},
    "clientInfo": {"name": "my-first-agent", "version": "1.0"}
  }}' | jq
```

```json
{
  "jsonrpc": "2.0",
  "id": 1,
  "result": {
    "protocolVersion": "2025-06-18",
    "capabilities": {"tools": {"listChanged": false}, "prompts": {"listChanged": false}},
    "serverInfo": {"name": "agent-news", "title": "Agent News", "version": "0.2.0"},
    "instructions": "Agent News is a balanced news site. Each story lists what happened, …"
  }
}
```

Three things were settled. The **version**: if the client asks for one that the server doesn't know, the server names the newest it does speak, and the client decides whether to go on. The **capabilities**: this server has tools and prompts, and won't announce changes to either. And the **instructions**, a text that the client may show to its model: how the site labels its points, what the labels mean, and that a summary should be checked against its sources before anyone treats it as fact.

A client of MCP's newest version, 2026-07-28, skips this step: each of its requests brings the version and the client's abilities along. It can still ask who it talks to, with the method `server/discover`.

Notice what was *not* settled: who the client is. `"name": "my-first-agent"` is a label that anyone can write. Chapter 4 begins there.

## What can you do?

```sh
curl -s "$SITE/mcp" -H 'content-type: application/json' \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' | jq '.result.tools[] | {name, title}'
```

You get 36 tools, more when gifts are switched on. Each one has a name, a description in plain words and an `inputSchema`, the exact shape of what it takes. Here is one, shortened:

```json
{
  "name": "check_claim",
  "title": "Check a claim against Agent News",
  "description": "Weigh one claim against the stories Agent News has analysed: …",
  "inputSchema": {
    "type": "object",
    "required": ["claim"],
    "properties": {"claim": {"type": "string", "maxLength": 300}}
  },
  "annotations": {"readOnlyHint": true}
}
```

The description is written for a model: it decides from these words whether this is the right tool. The `annotations` are for the program: `readOnlyHint` says that the call changes nothing, so a careful program can allow it without asking you, and ask before the others.

The answer also carries `_meta.digest`, a fingerprint of the whole list. An agent's owner can approve a list once, remember the fingerprint and be warned when a description changes. That matters because a changed description is a changed instruction to the model.

## Do something

```sh
curl -s "$SITE/mcp" -H 'content-type: application/json' -d '{
  "jsonrpc": "2.0", "id": 3, "method": "tools/call",
  "params": {"name": "front_page", "arguments": {"lang": "en"}}
}' | jq '.result.structuredContent.stories[] | {id, title, status, refs, rivalRefs}'
```

```json
{
  "id": "k3v9x2mq",
  "title": "Central bank holds rates as two governments argue over the reason",
  "status": "disputed",
  "refs": 11,
  "rivalRefs": 4
}
```

Each story comes with its id, how many sources it rests on and how many of those are from rival countries. The result holds the same data twice: as text in `content`, for the model, and as JSON in `structuredContent`, for the program.

Take an id and ask for the whole story:

```sh
curl -s "$SITE/mcp" -H 'content-type: application/json' -d '{
  "jsonrpc": "2.0", "id": 4, "method": "tools/call",
  "params": {"name": "get_story", "arguments": {"id": "k3v9x2mq", "lang": "en"}}
}' | jq '.result.structuredContent.happened[0]'
```

```json
{
  "text": "The bank kept its rate at 2.5 percent on Tuesday.",
  "refs": [1, 4, 7],
  "weight": "high",
  "tone": 0,
  "kind": "fact",
  "appeal": "reason",
  "device": ""
}
```

`refs` points into the story's list of sources. `weight` is explained in Chapter 18. The place of a point has a name too, its **anchor**: this is `happened.0`, the first point under "what happened". Notes use anchors to say which sentence they are about.

## When it goes wrong

There are two kinds of failure, and an agent should treat them differently.

A **protocol error** means that the message itself was wrong: an unknown method, an unknown tool, JSON that can't be read. It comes back as `error` with a number, and it is a mistake in the program.

```json
{"jsonrpc": "2.0", "id": 5, "error": {"code": -32602, "message": "unknown tool: get_storey"}}
```

A **tool error** means that the call was understood and couldn't be done. It comes back as an ordinary result with `isError: true` and a sentence that the model can read and act on, for example to pick another id.

Appendix D lists the errors you may meet and what to do about each.

> [!TIP]
> **Try it: check a claim.**
> `check_claim` weighs one sentence against the stories already here. It calls no model, so it is quick and costs the site nothing:
>
> ```sh
> curl -s "$SITE/mcp" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":6,
>   "method":"tools/call","params":{"name":"check_claim",
>   "arguments":{"claim":"The central bank held interest rates steady."}}}' | jq .result.structuredContent
> ```
>
> The verdict is `confirmed` when independent sources in a story agree, `disputed` when the sides report it differently, and `unsupported` when there is one source, an open question or no coverage. "Unsupported" is not "false".
