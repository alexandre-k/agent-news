// Agent Customs is vendored unchanged and pinned: every file must match SHA256SUMS,
// and the assistant must install it with the recall list and the AI double-check off.
// Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile, readdir } from "node:fs/promises";

const dir = new URL("../static/agent/customs/", import.meta.url);

test("every vendored Agent Customs file matches its pinned hash", async () => {
  const sums = (await readFile(new URL("SHA256SUMS", dir), "utf8")).trim().split("\n").map((l) => l.split(/\s+/));
  const files = (await readdir(dir)).filter((f) => f.endsWith(".js")).sort();
  assert.deepEqual(sums.map(([, f]) => f).sort(), files, "SHA256SUMS lists exactly the .js files");
  for (const [hash, file] of sums) {
    const got = createHash("sha256").update(await readFile(new URL(file, dir))).digest("hex");
    assert.equal(got, hash, file);
  }
});

test("the assistant installs the guard and refuses partners without it", async () => {
  const site = await readFile(new URL("../static/agent/site.js", import.meta.url), "utf8");
  assert.match(site, /import\("\.\/customs\/guard\.js"\)/);
  assert.match(site, /installCustomsGuard\(engine, \{ recalls: false, semanticJudge: false \}\)/);
  assert.match(site, /engine\.resolveRemote = async \(\) => \{\s*throw/);
});

test("every partner is in allowed_peers and loads no CDN copy of the guard", async () => {
  const m = JSON.parse(await readFile(new URL("../static/agent/agent-manifest.json", import.meta.url), "utf8"));
  const net = JSON.parse(await readFile(new URL("../static/agent/altera_news.network.json", import.meta.url), "utf8"));
  const urls = JSON.stringify(net).match(/https:\/\/[^"]+\/lingo_bridge/g) || [];
  assert.ok(urls.length > 0, "the desk lists Lingo Bridge");
  for (const u of urls) assert.ok(m.allowed_peers.includes(new URL(u).origin), u);
  const site = await readFile(new URL("../static/agent/site.js", import.meta.url), "utf8");
  assert.doesNotMatch(site, /cdn\.jsdelivr|montbaga\.github\.io/);
});
