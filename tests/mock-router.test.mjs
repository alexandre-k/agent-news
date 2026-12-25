import { test } from "node:test";
import assert from "node:assert/strict";
import { isPublishedMockRouter, mayBePublishedMockRouter } from "../node_modules/page-side-agent/src/runtime/engine.js";

test("model providers and local model servers are never asked for an agent manifest", async () => {
  let asked = 0;
  const fetchImpl = async () => { asked += 1; return { ok: false }; };
  for (const r of ["https://openrouter.ai/api/v1", "https://api.openai.com/v1", "https://eu.api.openai.com/v1",
    "http://localhost:11434/v1", "http://127.0.0.1:1234/v1", "http://[::1]:8080/v1"]) {
    assert.equal(mayBePublishedMockRouter(r), false, r);
    assert.equal(await isPublishedMockRouter(r, fetchImpl), false, r);
  }
  assert.equal(asked, 0);
});

test("another site's router is still checked for a published mock", async () => {
  const seen = [];
  const fetchImpl = async (u) => { seen.push(u); return { ok: true, json: async () => ({ llm_router: { mock: true, base_url: "https://demo.example/mock/v1" } }) }; };
  assert.equal(await isPublishedMockRouter("https://demo.example/mock/v1", fetchImpl), true);
  assert.deepEqual(seen, ["https://demo.example/agent-manifest.json"]);
  assert.equal(mayBePublishedMockRouter("https://notopenrouter.ai.example/v1"), true);
});
