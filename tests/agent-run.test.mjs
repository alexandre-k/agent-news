// What the agents did for one question, from the runtime's trace.
// Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { AgentRun, plainError } from "../static/agent/agent-run.js";

const site = "news.packetwraith.site";
const lingo = "lingo-bridge-271272218381.us-central1.run.app";

/** A trace like the runtime's: start() and end() send full spans, as runtime/trace.js does. */
function turn(about = {}) {
  let n = 0, clock = 1000;
  const spans = {};
  const root = { phase: "start", kind: "run", id: "s0", origin: site, input: "q", wall: clock };
  const run = new AgentRun(root, about);
  spans.s0 = { ...root, phase: undefined };
  const start = (kind, parent, f = {}) => { const id = "s" + ++n; spans[id] = { kind, parent, id, origin: site, ...f }; run.handle({ phase: "start", ...spans[id], wall: (clock += 1000) }); return id; };
  const end = (id, f = {}) => run.handle({ status: "ok", ...spans[id], phase: "end", ...f, wall: (clock += 1000) });
  const note = (kind, parent, f = {}) => run.handle({ phase: "note", kind, parent, origin: site, ...f, wall: clock });
  return { run, start, end, note, rec: run.record };
}
const model = { model: "alibaba/qwen3.8-flash", routerHost: site };

test("a question to the desk that asks the skeptic: two agents, who asked whom, what each did", () => {
  const { start, end, note, rec } = turn({ question: "Argue the other side", story: { id: "x", title: "X" } });
  const desk = start("agent", "s0", { agent: "agent_desk", invocation: "i1" });
  assert.equal(rec.agents[0].state, "working");
  end(start("model_call", desk, model));
  end(start("tool", desk, { tool: "website_get_story", toolKind: "website" }), { resultPreview: '{"status":"succeeded","result":{"ok":true' });
  const ask = start("tool", desk, { tool: "skeptic", toolKind: "agent" });
  const sk = start("agent", ask, { agent: "skeptic", invocation: "i2" });
  assert.deepEqual(rec.agents.map((a) => [a.a, a.state]), [["agent_desk", "working"], ["skeptic", "working"]], "both show while both run");
  const src = start("tool", sk, { tool: "mcp_get_sources", toolKind: "MCP" });
  assert.equal(rec.agents[1].now, "mcp_get_sources");
  end(src, { resultPreview: "text" });
  const m = start("model_call", sk, model);
  assert.equal(rec.agents[1].now, "model");
  end(m);
  end(sk);
  note("agent_result", ask, { invocation: "i2", text: "The claim rests on one source." });
  end(ask, { resultPreview: "{}" });
  end(desk);
  note("agent_result", "s0", { invocation: "i1", text: "The answer" });
  end("s0");
  assert.equal(rec.state, "done");
  assert.deepEqual(rec.agents.map((a) => [a.a, a.by, a.state]), [["agent_desk", -1, "done"], ["skeptic", 0, "done"]]);
  assert.deepEqual(rec.agents.map((a) => a.did.map((d) => d.t)), [["website_get_story"], ["mcp_get_sources"]], "asking an agent is no step of its own");
  assert.equal(rec.agents[1].said, "The claim rests on one source.");
  assert.equal(rec.agents[0].said, "", "the desk's reply is the answer in the chat");
  assert.deepEqual(rec.models, [{ m: model.model, h: site, n: 2 }]);
  assert.ok(rec.ms > 0 && rec.agents.every((a) => a.ms > 0));
  assert.deepEqual(JSON.parse(JSON.stringify(rec)), rec, "it can be kept as JSON");
});

test("one agent that a wrong key stopped: one row, failed, and no key in the reason", () => {
  const { run, start, end, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  const why = 'The AI provider did not accept the key (HTTP 401).\nHTTP 401\n{"error":{"message":"Invalid API key"}}';
  end(start("model_call", desk, model), { status: "error", error: why });
  end(desk, { status: "error", error: why });
  end("s0", { status: "error", error: why });
  assert.equal(rec.agents.length, 1);
  assert.equal(rec.agents[0].state, "failed");
  assert.equal(rec.error, "The AI provider did not accept the key (HTTP 401).");
  assert.deepEqual(rec.models, [], "a model that did not answer is not named as one that did");
  assert.ok(run.done && !run.handle({ phase: "start", kind: "agent", id: "z", parent: "s0", agent: "skeptic" }), "nothing is added after the end");
  assert.doesNotMatch(plainError("refused Bearer abc.def and sk-1234567890"), /abc|1234/);
});

test("a partner is one row; one the reader declined is never shown as having taken part", () => {
  const { start, end, note, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  const call = start("tool", desk, { tool: "lingo_bridge", toolKind: "remote network" });
  note("consent", call, { peerOrigin: lingo, peerLabel: "Lingo Bridge", decision: "waiting" });
  assert.equal(rec.agents[1].state, "asking");
  note("consent", call, { peerOrigin: lingo, peerLabel: "Lingo Bridge", decision: "allowed" });
  const rc = start("remote_call", call, { peerOrigin: lingo, brand: "🌐 Lingo Bridge", requestPayload: { user_message: { text: "Translate this" } } });
  end(start("agent", rc, { agent: "translator", origin: lingo }));
  end(rc, { responsePreview: "訳" });
  end(call, { resultPreview: "{}" });
  const no = start("tool", desk, { tool: "rayo", toolKind: "remote network" });
  note("consent", no, { peerOrigin: "akshit9162.github.io", peerLabel: "Rayo", decision: "waiting" });
  note("consent", no, { peerOrigin: "akshit9162.github.io", decision: "declined" });
  end(no, { resultPreview: "The user declined to contact akshit9162.github.io. Proceed without it" });
  end(desk); end("s0");
  assert.deepEqual(rec.agents.slice(1).map((a) => [a.kind, a.name, a.host, a.state, a.asked || ""]),
    [["partner", "Lingo Bridge", lingo, "done", "Translate this"], ["partner", "Rayo", "akshit9162.github.io", "declined", ""]]);
});

test("a step that failed or that the reader declined is told apart from one that worked", () => {
  const { start, end, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  end(start("tool", desk, { tool: "website_add_analysis", toolKind: "website" }), { resultPreview: '{"action":"x","status":"cancelled","message":"Customer declined"}' });
  end(start("tool", desk, { tool: "mcp_read_page", toolKind: "MCP" }), { status: "error", error: "HTTP 503" });
  end(start("tool", desk, { tool: "website_ask_story", toolKind: "website" }), { resultPreview: '{"status":"succeeded","result":{"ok":false,"reason":"Members only."}}' });
  end(desk); end("s0");
  assert.deepEqual(rec.agents[0].did.map((d) => [d.t, d.failed, d.declined, d.why]),
    [["website_add_analysis", 0, 1, ""], ["mcp_read_page", 1, 0, "HTTP 503"], ["website_ask_story", 1, 0, "Members only."]]);
});

test("agents still at work when the turn breaks off are stopped, not done", () => {
  const { start, end, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  start("agent", start("tool", desk, { tool: "skeptic", toolKind: "agent" }), { agent: "skeptic" });
  end("s0", { status: "error", error: "timed out" });
  assert.deepEqual(rec.agents.map((a) => a.state), ["stopped", "stopped"]);
});

test("the steps are in the order they happened, with what a tool was given and gave back, and no key", () => {
  const { start, end, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  end(start("model_call", desk, model));
  const slow = start("tool", desk, { tool: "website_get_story", toolKind: "website", args: { id: "x" } });
  end(start("tool", desk, { tool: "mcp_read_page", toolKind: "MCP", args: { url: "https://a.example/?token=abc123", headers: { authorization: "Bearer zzz.yyy" } } }), { status: "error", error: "HTTP 503", resultPreview: "Error" });
  end(slow, { resultPreview: '{"status":"succeeded","result":{"ok":true' });
  end(desk); end("s0");
  assert.deepEqual(rec.steps.map((s) => [s.k, s.t || s.m || s.state || "", s.ok]),
    [["start", "", undefined], ["model", model.model, true], ["tool", "website_get_story", true], ["tool", "mcp_read_page", false], ["end", "done", undefined]]);
  assert.ok(rec.steps.every((s, i) => !i || s.at >= rec.steps[i - 1].at), "in the order of time");
  assert.deepEqual([rec.steps[2].in, rec.steps[2].ms, rec.steps[3].why], ['{"id":"x"}', 3000, "HTTP 503"]);
  assert.doesNotMatch(JSON.stringify(rec), /abc123|zzz/);
  assert.deepEqual(JSON.parse(JSON.stringify(rec)), rec);
});

test("a turn that never stops calling tools keeps a list of a fixed length", () => {
  const { start, end, rec } = turn();
  const desk = start("agent", "s0", { agent: "agent_desk" });
  for (let i = 0; i < 200; i++) end(start("tool", desk, { tool: "website_get_story", toolKind: "website" }));
  assert.equal(rec.steps.length, 80);
  assert.equal(rec.agents[0].did[0].n, 200);
});

test("another turn's events, such as a translation asked beside it, are not its own", () => {
  const { run, rec } = turn();
  assert.equal(run.handle({ phase: "start", kind: "agent", id: "z1", parent: "other", agent: "skeptic", origin: site }), false);
  assert.equal(rec.agents.length, 0);
});
