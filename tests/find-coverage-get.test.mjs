// Finding coverage only reads, so it is a GET: Cognizant's page check counts a POST from an
// action not marked irreversible as an unmarked write (P4).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");

test("find coverage asks the site with a GET", () => {
  const api = read("static/agent/agent-news-api.js");
  assert.match(api, /AgentNewsApi\.call\("GET", "\/api\/discuss\/find\?input=" \+ encodeURIComponent/);
  assert.doesNotMatch(api, /call\("POST", "\/api\/discuss\/find"/);
  const app = read("static/app.js");
  assert.match(app, /api\("GET", "\/api\/discuss\/find\?input="/);
});

test("the server answers the GET and still takes the old POST", () => {
  const rs = read("src/http/mod.rs");
  assert.match(rs, /\.route\("\/api\/discuss\/find", get\(discuss::discuss_find_get\)\.post\(discuss::discuss_find\)\)/);
});

test("conformance.sh marks its cache as ES modules, so Node prints no MODULE_TYPELESS warning", () => {
  const sh = read("conformance.sh");
  assert.match(sh, /"type": "module"/);
});
