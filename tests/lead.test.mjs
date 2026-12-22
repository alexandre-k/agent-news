// The front page's lead story. Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../static/app.js", import.meta.url), "utf8");
const m = /^function leadOf\([^]*?^}/m.exec(src);
assert.ok(m, "leadOf not found in app.js");
const leadOf = new Function(`${m[0]}\nreturn leadOf;`)();

test("a story resting on one social post doesn't lead when a reported one can", () => {
  const post = { id: "p", refs: 16, rivalRefs: 7, dek: "d", post: true };
  const news = { id: "n", refs: 16, rivalRefs: 0, dek: "d" };
  assert.equal(leadOf([post, news]).id, "n");
});

test("the best-sourced story leads otherwise", () => {
  const a = { id: "a", refs: 3, rivalRefs: 0 };
  const b = { id: "b", refs: 10, rivalRefs: 2, dek: "d" };
  assert.equal(leadOf([a, b]).id, "b");
  const p = { id: "p", refs: 2, post: true };
  const q = { id: "q", refs: 9, post: true };
  assert.equal(leadOf([p, q]).id, "q");
});
