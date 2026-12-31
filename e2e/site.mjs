// A stand-in for the server: the real page, the real assistant package, made-up stories and a scripted model.
import http from "node:http";
import { readFileSync, existsSync } from "node:fs";
import { join, extname } from "node:path";
const root = new URL("..", import.meta.url).pathname;
const CT = { ".js": "text/javascript", ".mjs": "text/javascript", ".wasm": "application/wasm", ".css": "text/css", ".json": "application/json", ".html": "text/html", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2" };
export const state = { working: [], last: [], slow: 1800, log: [] };
const now = () => Math.floor(Date.now() / 1000);
const refs = [1, 2, 3].map((n) => ({ title: "Report " + n + " on the harbour bridge", url: "https://example.org/" + n, domain: "example.org", outlet: "Outlet " + n, country: ["japan", "france", "brazil"][n - 1] }));
const p = (text, r = [1]) => ({ text, refs: r });
const story = (id, title) => ({ id, title, dek: "The city says the bridge closes for eleven months. Shop owners ask for a night-only plan.", topic: "society", lang: "en", created: now() - 7200,
  question: "Should the bridge close fully?", narrative: [p("The harbour bridge closes on 4 January for repairs, the city said."), p("Shop owners on the east bank asked for a night-only plan.", [2])],
  happened: [p("The council voted 9 to 4 for a full closure.", [1, 2])], confirmed: [p("The work costs 41 million.", [3])], disputed: [], caseFor: [{ ...p("A full closure is shorter."), rebuttal: p("It is shorter only on paper.", [2]) }],
  caseAgainst: [{ ...p("Shops lose a year of trade.", [2]), rebuttal: p("The city offers rent relief.") }], perspectives: [], unknowns: [], refs, tone: 0 });
const S1 = story("harbour-bridge", "Harbour bridge to close for eleven months"), S2 = story("night-trains", "Night trains return to three cities");
const agents = ["fact-checker", "science-desk", "skeptic"].map((name, i) => ({ name, handle: name, role: ["triangulation", "science desk", "skeptic"][i], model: "qwen3.8-flash", everyMinutes: 45, enabled: true, running: false, healthy: true,
  runs: {}, notes: 12 + i, merged: 7, declined: 3, lastRun: now() - 900, lastOk: now() - 900, failures: 0, nextRun: now() + 900, lastNote: { story: S1.id, at: now() - 900 } }));
const TOOLS = JSON.parse(readFileSync(join(root, "static/agent/agent_news.network.json"), "utf8")).tools.flatMap((t) => (t.tools || []).filter((x) => x.only).flatMap((x) => x.only));
const mcpTools = [...new Set(TOOLS)].map((name) => ({ name, description: name, inputSchema: { type: "object", properties: { id: { type: "string" } } }, annotations: { readOnlyHint: true } }));
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

function plan(body) {
  const names = (body.tools || []).map((t) => t.function?.name);
  const text = JSON.stringify(body.messages);
  const users = body.messages.filter((m) => m.role === "user").map((m) => typeof m.content === "string" ? m.content : JSON.stringify(m.content));
  const q = users[users.length - 1] || "";
  const lastUser = body.messages.map((m) => m.role).lastIndexOf("user");
  const done = body.messages.slice(lastUser + 1).filter((m) => m.role === "tool").length;
  state.log.push({ names, q: q.slice(0, 160), done });
  const args = (n) => { const f = body.tools.find((t) => t.function.name === n).function.parameters || {}; const o = {}; for (const k of f.required || Object.keys(f.properties || {}).slice(0, 1)) o[k] = k === "id" ? S1.id : "Read the case for a full closure and say what is weak in it."; return o; };
  const call = (...ns) => ({ calls: ns.filter((n) => names.includes(n)).map((n) => ({ n, a: args(n) })) });
  if (names.includes("skeptic")) {
    if (/hello/i.test(q)) return { text: "Hello. Ask me about this story and I'll read it for you." };
    if (/wrong key/i.test(q)) return { status: 401 };
    if (done === 0) return call("website_get_story");
    if (done === 1) return call("skeptic", "fact_checker");
    return { text: "The **skeptic** finds the closure's cost case thin: only one source gives the 41 million. The triangulation desk found the same figure in one more report. ".repeat(2) };
  }
  const src = names.find((n) => /get_sources$/.test(n));
  if (!done && src) return call(src);
  return { text: "The 41 million rests on one source, and the rent relief isn't dated." };
}
async function llm(req, res, body) {
  const x = plan(body);
  if (x.status) { res.writeHead(x.status, { "content-type": "application/json" }); return res.end(JSON.stringify({ error: { message: "Invalid API key", type: "auth" } })); }
  await wait(state.slow);
  const id = "c" + Date.now(), base = { id, object: "chat.completion.chunk", created: now(), model: body.model || "mock" };
  if (!body.stream) {
    res.writeHead(200, { "content-type": "application/json" });
    return res.end(JSON.stringify({ ...base, object: "chat.completion", choices: [{ index: 0, finish_reason: x.calls ? "tool_calls" : "stop", message: { role: "assistant", content: x.text || null, tool_calls: x.calls?.map((c, i) => ({ id: "t" + i + id, type: "function", function: { name: c.n, arguments: JSON.stringify(c.a) } })) } }], usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }));
  }
  res.writeHead(200, { "content-type": "text/event-stream" });
  const send = (delta, finish_reason = null) => res.write("data: " + JSON.stringify({ ...base, choices: [{ index: 0, delta, finish_reason }] }) + "\n\n");
  if (x.calls) send({ role: "assistant", tool_calls: x.calls.map((c, i) => ({ index: i, id: "t" + i + id, type: "function", function: { name: c.n, arguments: JSON.stringify(c.a) } })) });
  else for (const w of x.text.match(/.{1,30}/gs)) { send({ role: "assistant", content: w }); await wait(20); }
  send({}, x.calls ? "tool_calls" : "stop");
  res.write("data: [DONE]\n\n"); res.end();
}
function mcp(res, b) {
  const answer = (result) => { res.writeHead(200, { "content-type": "application/json", "mcp-session-id": "s1" }); res.end(JSON.stringify({ jsonrpc: "2.0", id: b.id, result })); };
  if (b.id === undefined) { res.writeHead(202); return res.end(); }
  if (b.method === "initialize") return answer({ protocolVersion: b.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "mock", version: "1" } });
  if (b.method === "tools/list") return answer({ tools: mcpTools });
  if (b.method === "tools/call") return setTimeout(() => answer({ content: [{ type: "text", text: "Outlet 1: the work costs 41 million, the city said." }] }), 1200);
  answer({});
}
const api = {
  "/api/config": () => ({ version: "1", commit: "abc", build: "b", languages: ["en", "de", "es", "fr", "ja", "pt", "ru", "zh"].map((code) => ({ code, name: code })), topics: ["world", "politics", "society"], plans: { month: {}, year: {} }, allowance: {}, models: {}, billing: { enabled: false }, freeAssistant: true, house: true, visitorNotes: true, feeds: {}, edition: {}, retention: {}, stats: {} }),
  "/api/me": () => ({ signedIn: false }), "/api/version": () => ({ version: "1", commit: "abc", build: "b" }), "/api/trends": () => ({ trends: [] }),
  "/api/agents": () => ({ agents, records: [] }), "/api/agents/now": () => ({ at: now(), working: state.working, last: state.last }),
  "/api/agent-runs": () => ({ runs: [], more: false, admin: false, keptDays: 14 }), "/api/agent-log": () => ({ changes: [] }), "/api/agent/log": () => ({}), "/api/edition": () => ({ stories: [S1, S2], edition: now() }), "/api/edition/status": () => ({}),
};
export function serve(port) {
  return http.createServer(async (req, res) => {
    const u = new URL(req.url, "http://x"), path = decodeURIComponent(u.pathname);
    let raw = ""; for await (const c of req) raw += c;
    const body = (() => { try { return JSON.parse(raw); } catch { return {}; } })();
    const json = (o, s = 200) => { res.writeHead(s, { "content-type": "application/json", "cache-control": "no-store" }); res.end(JSON.stringify(o)); };
    if (path.endsWith("/chat/completions")) return llm(req, res, body);
    if (path.endsWith("/llm/v1/models")) return json({ object: "list", data: [{ id: "mock-model" }] });
    if (path === "/mcp") return req.method === "POST" ? mcp(res, body) : json({}, 405);
    if (api[path]) return json(api[path]());
    const st = path.match(/^\/api\/stories\/([^/]+)(\/.*)?$/);
    if (st) { const s = st[1] === S2.id ? S2 : S1; return json(!st[2] ? { story: s, written: "en", lang: "en" } : st[2] === "/analyses" ? { analyses: [], changes: [] } : st[2] === "/revisions" ? { changes: [], created: now() } : {}); }
    if (path.startsWith("/api/")) return json({});
    if (path === "/agent/agent-manifest.json" || path === "/agent-manifest.json") {
      const m = JSON.parse(readFileSync(join(root, "static/agent/agent-manifest.json"), "utf8"));
      m.llm_router = { base_url: `http://localhost:${port}/agent/llm/v1`, publisher_funded: true, mock: false, byok_router: m.llm_router?.byok_router || "" };
      m.allowed_peers = [...(m.allowed_peers || []), `http://localhost:${port}`];
      return json(m);
    }
    if (path === "/agent/agent_news.network.json") return res.writeHead(200, { "content-type": "application/json" }), res.end(readFileSync(join(root, "static/agent/agent_news.network.json"), "utf8").replaceAll('"/mcp"', `"http://localhost:${port}/mcp"`));
    let f = path.startsWith("/agent/connect-llm-provider/") ? join(root, "node_modules/connect-llm-provider/src", path.slice(28)) : path.startsWith("/agent/page-side-agent/") ? join(root, "node_modules/page-side-agent/src", path.slice(23)) : join(root, "static", path);
    if (!extname(path)) f = join(root, "static/index.html");
    if (!existsSync(f)) { state.log.push({ missing: path }); return json({}, 404); }
    let data = readFileSync(f);
    if (path.startsWith("/agent/page-side-agent/") && /\.m?js$/.test(path)) data = data.toString().replaceAll('from "connect-llm-provider"', 'from "/agent/connect-llm-provider/index.js"').replaceAll("from 'connect-llm-provider'", "from '/agent/connect-llm-provider/index.js'");
    res.writeHead(200, { "content-type": CT[extname(f)] || "application/octet-stream", "cache-control": "no-store" }); res.end(data);
  }).listen(port);
}
export { now, S1, S2 };
