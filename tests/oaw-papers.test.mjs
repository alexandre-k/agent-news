import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SiteActions } from "../static/agent/site-actions.js";

test("the published network uses only the portable data profile and every action is documented (spec 2.1, 2.2)", () => {
  const net = JSON.parse(readFileSync("static/agent/agent_news.network.json", "utf8"));
  const manifest = JSON.parse(readFileSync("static/agent/agent-manifest.json", "utf8"));

  assert.deepEqual(
    net.tools.map((t) => t.name),
    ["agent_desk", "skeptic", "fact_checker", "science_desk", "translator"],
  );
  for (const t of net.tools) {
    assert.equal(t.toolbox, undefined, `${t.name} must not be a toolbox entry`);
    assert.equal(t.class, undefined, `${t.name} must not be a coded entry`);
    assert.equal(typeof t.instructions, "string", `${t.name} instructions`);
    assert.ok(Array.isArray(t.tools), `${t.name} tools array`);
    assert.ok(String(t.function?.description || "").trim().length > 10, `${t.name} description`);
    assert.equal(t.function?.parameters?.type, "object", `${t.name} parameters schema`);
  }

  const byName = new Map(SiteActions.definitions().map((d) => [d.name, d]));
  const agentTools = manifest.actions.agentTools;
  assert.ok(agentTools.length >= 17, `${agentTools.length} website tools`);
  for (const name of agentTools) {
    const def = byName.get(name);
    assert.ok(def, `${name} missing from SiteActions`);
    assert.ok(String(def.description || "").trim().length > 10, `${name} description`);
    assert.equal(def.inputSchema?.type, "object", `${name} inputSchema`);
  }
});
