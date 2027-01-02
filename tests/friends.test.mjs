// The one list of who may talk to whom: friends in the network's HOCON. The build puts
// each agent's friends in its tools, writes the bridge's callers from it, and refuses a
// partner the list does not name. Visitors cannot add partners of their own.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, cpSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname;
const build = (hocon, manifest, check = true) => {
  try {
    return { ok: true, out: execFileSync("node", [join(ROOT, "tools/agentify/scripts/build_network.mjs"), hocon, "--manifest", manifest, ...(check ? ["--check"] : [])], { encoding: "utf8", stdio: "pipe" }) };
  } catch (e) {
    return { ok: false, out: String(e.stdout) + String(e.stderr) };
  }
};

test("each agent calls only its friends, and the bridge lets in every site for its public reads", () => {
  const net = JSON.parse(readFileSync(join(ROOT, "static/agent/agent_news.network.json"), "utf8"));
  const tools = (name) => net.tools.find((t) => t.name === name).tools.filter((x) => typeof x === "string" && !x.startsWith("website_"));
  assert.deepEqual(tools("agent_desk"), ["skeptic", "fact_checker", "science_desk", "translator", "https://lingo-bridge-271272218381.us-central1.run.app/lingo_bridge", "https://akshit9162.github.io/rayo/rayo", "https://agenticsystemcore.com/desk/brief_desk", "https://citeguard-desk.netlify.app/citeguard_desk", "https://venueledger-desk.netlify.app/venueledger_desk", "https://trial-readout.pages.dev/drug_catalyst_explainer", "https://endpoint-primer.pages.dev/endpoint_primer", "https://foxapis.com/agentic/counterparty_check", "https://factgate.vercel.app/factgate", "https://ihnpop.github.io/rxguard-commons/rxguard_commons"]);
  assert.deepEqual(tools("skeptic"), []);
  assert.deepEqual(tools("translator"), ["https://lingo-bridge-271272218381.us-central1.run.app/lingo_bridge"]);
  assert.equal(net.friends, undefined);
  assert.match(readFileSync(join(ROOT, "static/agent/bridge/callers.js"), "utf8"), /CALLERS = \["\*"\]/);
  assert.match(readFileSync(join(ROOT, "static/index.html"), "utf8"), /<page-side-agent [^>]*no-visitor-partners/);
});

test("the build refuses a partner that is not in the friends list", () => {
  const dir = mkdtempSync(join(tmpdir(), "friends-"));
  cpSync(join(ROOT, "static/agent"), dir, { recursive: true });
  const hocon = join(dir, "agent_news.hocon");
  const text = readFileSync(hocon, "utf8");
  writeFileSync(hocon, text.replace('{ "url": "/mcp", "only": ["get_sources", "analysis_method", "read_page"', '"https://stranger.example/net",\n                { "url": "/mcp", "only": ["get_sources", "analysis_method", "read_page"'));
  const r = build(hocon, join(dir, "agent-manifest.json"), false);
  assert.equal(r.ok, false);
  assert.match(r.out, /skeptic's tools name https:\/\/stranger\.example\/net\. Agents and partners go in friends\.agents\.skeptic/);
  writeFileSync(hocon, text.replace('"skeptic": []', '"skeptic": ["https://stranger.example/net"]'));
  const r2 = build(hocon, join(dir, "agent-manifest.json"), false);
  assert.equal(r2.ok, false);
  assert.match(r2.out, /allowed_peers must be exactly the partner sites in friends\.agents.*Missing: https:\/\/stranger\.example/);
});
