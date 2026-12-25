// Choosing a setup in the settings panel switches the engine without a page reload.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Engine } from "../node_modules/page-side-agent/src/runtime/engine.js";

function engineWithTop() {
  const e = new Engine({ originUrl: "https://news.example" });
  e.top = {
    manifest: { llm_router: { base_url: "browser://mock", mock: true, byok_router: "https://api.otari.ai/api/v1" }, networks: [{ name: "n" }] },
    llm: null,
  };
  return e;
}

test("applySetup moves the engine to the new key, router and model", () => {
  const e = engineWithTop();
  e.registry.cache.set("peer::x", {});
  e.applySetup({ key: "sk-or-v1-abcdef123456", router: "https://openrouter.ai/api/v1", model: "google/gemma-4-31b-it:free" });
  assert.equal(e.byokKey, "sk-or-v1-abcdef123456");
  assert.equal(e.modelOverride, "google/gemma-4-31b-it:free");
  assert.equal(e.top.llm.baseUrl, "https://openrouter.ai/api/v1");
  assert.equal(e.top.llm.apiKey, "sk-or-v1-abcdef123456");
  assert.equal(e.mockLLM, false);
  assert.equal(e.registry.cache.size, 0);
});

test("applySetup with no setup falls back to the site's router and sends no key", () => {
  const e = engineWithTop();
  e.applySetup({ key: "sk-or-v1-abcdef123456", router: "https://openrouter.ai/api/v1", model: "m" });
  e.applySetup({});
  assert.equal(e.byokKey, "");
  assert.equal(e.top.llm.baseUrl, "browser://mock");
  assert.equal(e.mockLLM, true);
});

test("the panel no longer reloads the page", async () => {
  const { readFile } = await import("node:fs/promises");
  const ui = await readFile(new URL("../node_modules/page-side-agent/src/runtime/ui.js", import.meta.url), "utf8");
  assert.equal(/<connect-llm-provider[^>]*\breload\b/.test(ui), false);
  assert.equal(/llm-remove[^\n]*location\.reload/.test(ui), false);
});
