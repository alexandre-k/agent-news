// A reply that failed is an error in the chat, now and when the chat is opened again:
// never a review note, never what the model reads as its own words. It can be asked again.
// Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ChatHistoryStore } from "../node_modules/page-side-agent/src/history.js";
import { ProviderHttpError } from "../node_modules/page-side-agent/src/runtime/provider-http-error.js";
import { ProviderError } from "../node_modules/page-side-agent/src/runtime/provider-error.js";

const code = readFileSync(new URL("../static/js/10-failed-replies.js", import.meta.url), "utf8");
const site = new Function(`${code}
return { isErrorReply, plainError, keepFailures, repairSavedErrors, unfinished, forgetLastTurn, isAnswer, dropFailed, editChat };`)();

const memory = (data = {}) => {
  const m = { ...data };
  const hide = (value) => ({ value, enumerable: false });
  return Object.defineProperties(m, { getItem: hide((k) => m[k] ?? null), setItem: hide((k, v) => { m[k] = v; }) });
};
const BODY = '{\n  "error": {\n    "code": "invalid_api_key"\n  }\n}';
const http = (status, body) => ProviderHttpError.fromReply(status, body, "https://llm.example/v1").message;
const E401 = http(401, '{"error":{"message":"Invalid API key."}}') + "\nHTTP 401\n" + BODY;
const ANSWER = "## The signals\n\nThe provider said \"(HTTP 401)\" in its log.\n\nHTTP 401 means that a key was refused.";

test("the package's own errors are told from answers", () => {
  for (const s of [400, 401, 402, 403, 404, 408, 429, 500, 502, 503]) assert.ok(site.isErrorReply(http(s, "")), String(s));
  assert.ok(site.isErrorReply("⚠️ " + E401));
  const net = (url) => ProviderError.friendly(new TypeError("Failed to fetch"), url, "https://news.example/").message;
  assert.ok(site.isErrorReply(net("https://llm.example/v1")));
  assert.ok(site.isErrorReply(net("http://127.0.0.1:9931/v1")));
  assert.ok(site.isErrorReply("The agent turn ended without a result."));
  assert.ok(!site.isErrorReply(ANSWER));
  assert.ok(!site.isErrorReply("The AI provider named in the story, Google, has not said what was copied."));
});

test("an error reads in plain words, without the provider's raw reply", () => {
  assert.equal(site.plainError(E401), http(401, '{"error":{"message":"Invalid API key."}}'));
  assert.equal(site.plainError("network error"), "network error");
});

test("a failed turn is saved as failed, whatever the error; an answer is not", () => {
  const h = new ChatHistoryStore("nsweb", memory());
  site.keepFailures(h);
  site.keepFailures(h);
  h.recordTurn({ question: "q1", error: E401 });
  h.recordTurn({ question: "q2", error: "Something nobody foresaw" });
  h.recordTurn({ question: "q3", reply: ANSWER });
  const m = h.get(h.activeId()).messages;
  assert.deepEqual(m.map((x) => [x.role, !!x.failed]), [["user", true], ["assistant", true], ["user", true], ["assistant", true], ["user", false], ["assistant", false]]);
  assert.ok(!m[1].text.includes("invalid_api_key"));
  assert.equal(m[5].text, ANSWER);
});

test("errors saved before are marked once, in the list of chats and in the open chat", () => {
  const log = [{ role: "user", text: "q" }, { role: "bot", text: E401 }, { role: "user", text: "q" }, { role: "bot", text: ANSWER }];
  const store = memory({
    "nsweb:chats": JSON.stringify({ activeId: "c", chats: [{ id: "c", messages: log.map((m) => ({ ...m, role: m.role === "bot" ? "assistant" : m.role })) }] }),
    "nsweb-chat:agent_news": JSON.stringify({ v: 1, log, history: log.map((m) => ({ role: m.role === "bot" ? "assistant" : "user", content: m.text })) }),
    "nsweb-chat:agent_news:draft": "a draft",
    other: "{",
  });
  site.repairSavedErrors(store);
  const marks = (xs) => xs.map((m) => !!m.failed);
  assert.deepEqual(marks(JSON.parse(store["nsweb:chats"]).chats[0].messages), [true, true, false, false]);
  const open = JSON.parse(store["nsweb-chat:agent_news"]);
  assert.deepEqual(marks(open.log), [true, true, false, false]);
  assert.deepEqual(open.history.map((m) => m.content), ["q", ANSWER]);
  assert.equal(store["nsweb-chat:agent_news:draft"], "a draft");
  const once = store["nsweb:chats"];
  site.repairSavedErrors(store);
  assert.equal(store["nsweb:chats"], once);
  site.repairSavedErrors(memory({ "nsweb:chats": "not json" }));
});

test("only a finished answer can become a review note", () => {
  const bubble = (cls, data = {}) => ({ classList: { contains: (c) => cls.split(" ").includes(c) }, dataset: data });
  assert.ok(site.isAnswer(bubble("ns-msg bot ns-rich", { debug: "{}" })));
  assert.ok(site.isAnswer(bubble("ns-msg bot ns-rich", { restored: "true" })));
  for (const cls of ["ns-error", "ns-steps-msg", "ns-streaming", "ns-private-note", "site-job"]) {
    assert.ok(!site.isAnswer(bubble("ns-msg bot " + cls, { debug: "{}", restored: "true" })), cls);
  }
  assert.ok(!site.isAnswer(bubble("ns-msg bot")), "the half of an answer whose turn failed, or a warning about the settings");
  assert.ok(!site.isAnswer(bubble("ns-msg user", { restored: "true" })));
  assert.ok(!site.isAnswer(bubble("ns-msg bot", { restored: "true", greeting: "true" })));
});

test("an empty reply and one that stopped early count as failed", () => {
  const run = (finishReason, more = {}) => [
    { phase: "end", kind: "model_call", parent: "helper", finishReason: null },
    { phase: "end", kind: "model_call", parent: "a", finishReason, ...more },
    { phase: "end", kind: "agent", id: "a", isTopFrontMan: true },
  ];
  assert.equal(site.unfinished({ text: ANSWER }, run("stop")), "");
  assert.equal(site.unfinished({ text: ANSWER }, run("length")), "");
  assert.equal(site.unfinished({ text: ANSWER }, []), "", "a partner site answered: its model's calls aren't ours to judge");
  assert.equal(site.unfinished({ text: ANSWER }, run(null)), "ask.cutReply");
  assert.equal(site.unfinished({ text: ANSWER }, run("error")), "ask.cutReply");
  assert.equal(site.unfinished({ text: " \n" }, run("stop")), "ask.emptyReply");
  assert.equal(site.unfinished({ text: " \n" }, run("tool_calls", { toolCalls: ["website_find_coverage"] })), "ask.stepLimit");
  const capped = [
    { phase: "end", kind: "model_call", parent: "a", finishReason: "tool_calls" },
    { phase: "end", kind: "model_call", parent: "a", finishReason: "stop" },
    { phase: "end", kind: "agent", id: "a", isTopFrontMan: true },
  ];
  assert.equal(site.unfinished({ text: "" }, capped, 2), "ask.stepLimit");
  assert.equal(site.unfinished({ text: "" }, capped, 18), "ask.emptyReply");
  assert.equal(site.unfinished({ text: "", presentation: { components: [] } }, run("stop")), "");
  const engine = { history: [{ role: "user", content: "old" }, { role: "assistant", content: "old" }] };
  const before = [...engine.history];
  engine.history.push({ role: "user", content: "q" }, { role: "user", content: "and this" }, { role: "assistant", content: "" });
  site.forgetLastTurn(engine, before);
  assert.deepEqual(engine.history, before);
});

test("asking again leaves no second copy of the question in the saved chat", () => {
  const h = new ChatHistoryStore("nsweb", memory());
  site.keepFailures(h);
  h.recordTurn({ question: "q", reply: ANSWER });
  h.recordTurn({ question: "q", error: E401 });
  h.recordTurn({ question: "next", reply: ANSWER });
  const chat = site.editChat(h, h.activeId(), (c) => site.dropFailed(c.messages, "q"));
  assert.deepEqual(chat.messages.map((m) => m.text), ["q", ANSWER, "next", ANSWER]);
  assert.deepEqual(h.get(h.activeId()).messages.length, 4);
  assert.equal(site.dropFailed(chat.messages, "q"), false, "a question that was answered stays");
});
