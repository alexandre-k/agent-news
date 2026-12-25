// An MCP server's tool list is published under both names: "tools", as the Open
// Agentic Web spec has it ({"url", "tools": [...]}), so checkers and other runtimes
// see the limit, and "only", which page-side-agent reads. The build writes both from
// one list, so they can't drift apart. The front agent's words stay neutral without
// a phrase checkers read as hiding something from the reader.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, cpSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ROOT = new URL("..", import.meta.url).pathname;
const net = JSON.parse(readFileSync(join(ROOT, "static/agent/agent_news.network.json"), "utf8"));
const refs = net.tools.flatMap((a) => (a.tools || []).filter((x) => x && typeof x === "object" && typeof x.url === "string").map((x) => [a.name, x]));

test("every MCP server that limits its tools gives the same list as tools and only", () => {
  assert.ok(refs.length >= 4, "the network's agents use the site's /mcp");
  for (const [agent, ref] of refs) {
    if (!ref.only && !ref.tools) continue;
    assert.ok(Array.isArray(ref.tools) && ref.tools.length > 0, `${agent}: tools`);
    assert.deepEqual(ref.only, ref.tools, `${agent}: only and tools are one list`);
  }
});

test("the front agent stays neutral without saying it keeps something from the reader", () => {
  const all = JSON.stringify(net) + readFileSync(join(ROOT, "static/agent/agent_news.hocon"), "utf8");
  assert.doesNotMatch(all, /without\s+(telling|asking|informing|notifying)\b/i);
  assert.match(all, /leave the judgement to them/);
});

// Runs where page-side-agent is installed (npm ci), as in CI.
const runtime = [process.env.PSA_RUNTIME, join(ROOT, "node_modules/page-side-agent/src/runtime")].find((d) => d && existsSync(join(d, "hocon.js")));
test("the build refuses two different lists for one server", { skip: !runtime && "page-side-agent is not installed" }, () => {
  const dir = mkdtempSync(join(tmpdir(), "mcp-lists-"));
  cpSync(join(ROOT, "static/agent"), dir, { recursive: true });
  const hocon = join(dir, "agent_news.hocon");
  const text = readFileSync(hocon, "utf8");
  const from = '{ "url": "/mcp", "only": ["get_sources", "find_papers", "scholar_papers", "read_page"] }';
  assert.ok(text.includes(from));
  const run = (t) => {
    writeFileSync(hocon, t);
    try {
      execFileSync("node", [join(ROOT, "tools/agentify/scripts/build_network.mjs"), hocon, "--manifest", join(dir, "agent-manifest.json"), "--runtime", runtime], { encoding: "utf8", stdio: "pipe" });
      return { ok: true, net: JSON.parse(readFileSync(join(dir, "agent_news.network.json"), "utf8")) };
    } catch (e) {
      return { ok: false, out: String(e.stdout) + String(e.stderr) };
    }
  };
  const bad = run(text.replace(from, '{ "url": "/mcp", "only": ["get_sources"], "tools": ["read_page"] }'));
  assert.equal(bad.ok, false);
  assert.match(bad.out, /gives "only" and "tools" with different lists/);
  // Written with "tools" alone, as the spec has it: the build adds "only".
  const good = run(text.replace(from, '{ "url": "/mcp", "tools": ["get_sources", "read_page"] }'));
  assert.equal(good.ok, true, good.out);
  const ref = good.net.tools.find((a) => a.name === "science_desk").tools.find((x) => x && x.url === "/mcp");
  assert.deepEqual(ref.only, ["get_sources", "read_page"]);
  assert.deepEqual(ref.tools, ref.only);
});
