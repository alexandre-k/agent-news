// get_partners answers with every partner site the network may ask, from the network itself.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SiteActions } from "../static/agent/site-actions.js";

const AGENT = new URL("../static/agent/", import.meta.url);
const read = (f) => JSON.parse(readFileSync(new URL(f, AGENT), "utf8"));

test("every partner site is listed, with a link to its page", async (t) => {
  const asked = [];
  t.mock.method(globalThis, "fetch", async (url) => { asked.push(String(url)); return { ok: true, json: async () => read("agent_news.network.json") }; });
  const r = await SiteActions.definitions().find((a) => a.name === "get_partners").execute({});
  assert.ok(asked[0].endsWith("/agent/agent_news.network.json"));
  assert.deepEqual([...new Set(r.partners.map((p) => new URL(p.link).origin))].sort(), read("agent-manifest.json").allowed_peers.toSorted());
  assert.ok(r.partners.every((p) => p.name && p.tool && p.link.endsWith("/")));
});

test("a list that can't be read is said so", async (t) => {
  t.mock.method(globalThis, "fetch", async () => ({ ok: false }));
  assert.equal((await SiteActions.definitions().find((a) => a.name === "get_partners").execute({})).ok, false);
});
