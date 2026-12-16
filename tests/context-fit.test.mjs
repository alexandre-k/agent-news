import { test, expect } from "bun:test";
import { contextLimitFrom, fitMessages, CHARS_PER_TOKEN } from "../static/agent/runtime/context-fit.js";

const big = (n) => "x".repeat(n);
const size = (ms) => ms.reduce((a, m) => a + String(m.content || "").length + (m.tool_calls ? JSON.stringify(m.tool_calls).length : 0) + 16, 0);

test("a LiteLLM context refusal gives a smaller budget", () => {
  const err = { status: 400, message: "refused", body: 'litellm.ContextWindowExceededError: OpenAIException - request (17460 tokens) exceeds the available context size (16384 tokens)' };
  expect(contextLimitFrom(err)).toBe(Math.floor(16384 * 0.7));
  expect(contextLimitFrom({ message: "request (17460 tokens) exceeds the available context" })).toBe(Math.floor(17460 * 0.6));
  expect(contextLimitFrom({ status: 401, message: "invalid key" })).toBe(null);
});

test("old tool results are cut first, then history, then the newest results", () => {
  const ms = [
    { role: "system", content: "sys" },
    { role: "user", content: big(3000) }, { role: "assistant", content: big(3000) },
    { role: "user", content: "now" },
    { role: "assistant", content: null, tool_calls: [{ id: "a", function: { name: "t", arguments: "{}" } }] },
    { role: "tool", tool_call_id: "a", content: big(20000) },
    { role: "assistant", content: null, tool_calls: [{ id: "b", function: { name: "t", arguments: "{}" } }] },
    { role: "tool", tool_call_id: "b", content: big(9000) },
  ];
  expect(fitMessages(ms, [], 4000, 3)).toBe(true);
  expect(size(ms)).toBeLessThanOrEqual(4000 * CHARS_PER_TOKEN);
  expect(ms[0].content).toBe("sys");
  expect(ms.some((m) => m.content === "now")).toBe(true);
  expect(ms.find((m) => m.tool_call_id === "a").content.length).toBeLessThan(800);
  // Within budget: nothing changes.
  const small = [{ role: "system", content: "s" }, { role: "user", content: "hi" }];
  expect(fitMessages(small, [], 4000, 1)).toBe(false);
});

test("llama.cpp's refusal without numbers lowers the budget a step", () => {
  expect(contextLimitFrom({ status: 500, message: "x", body: "Context size has been exceeded." }, 16000)).toBe(11200);
});

test("tool descriptions are shortened only when they take much of the budget", () => {
  const { fitTools } = require("../static/agent/runtime/context-fit.js");
  const tools = Array.from({ length: 30 }, (_, i) => ({ type: "function", function: { name: "t" + i,
    description: "Reads one story with its sources. " + "More words about it. ".repeat(30),
    parameters: { type: "object", properties: { id: { type: "string", description: "The id. ".repeat(20) } } } } }));
  expect(fitTools(tools, 100000)).toBe(tools);
  const lean = fitTools(tools, 8000);
  expect(lean[0].function.description).toBe("Reads one story with its sources.");
  expect(lean[0].function.parameters.properties.id.description).toBeUndefined();
  expect(lean[0].function.name).toBe("t0");
});

test("a learnt budget is kept, then forgotten after 12 hours", () => {
  const { budgetFor, learnBudget } = require("../static/agent/runtime/context-fit.js");
  const mem = new Map();
  globalThis.localStorage = { getItem: (k) => mem.get(k) ?? null, setItem: (k, v) => mem.set(k, v) };
  learnBudget("m", 9000);
  expect(budgetFor("m")).toBe(9000);
  mem.set("nsweb-ctx:m", "9000@" + (Date.now() - 13 * 3600 * 1000));
  expect(budgetFor("m")).toBe(16000);
  delete globalThis.localStorage;
});
