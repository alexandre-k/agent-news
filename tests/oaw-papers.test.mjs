import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

test("every website tool in the published network says when to use it (spec 2.1)", () => {
  const net = JSON.parse(readFileSync("static/agent/agent_news.network.json", "utf8"));
  const tools = net.tools.filter((t) => typeof t.toolbox === "string" && t.toolbox.startsWith("website_"));
  assert.ok(tools.length >= 17, `${tools.length} website tools`);
  for (const t of tools) {
    assert.ok(String(t.function?.description || "").trim().length > 10, t.name);
    assert.ok(Array.isArray(t.tools), `${t.name} tools array`);
    assert.equal(t.function?.parameters?.type, "object", `${t.name} parameters schema`);
  }
});
