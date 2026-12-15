// The page's date helpers: a bad or odd date from any source shows nothing
// instead of stopping the page. Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../static/app.js", import.meta.url), "utf8");
const grab = (name) => {
  const m = new RegExp(`^function ${name}\\([^]*?^}`, "m").exec(src);
  assert.ok(m, `${name} not found in app.js`);
  return m[0];
};
const S = { lang: "en" };
const { toSecs, date } = new Function("S", `${grab("toSecs")}\n${grab("date")}\nreturn { toSecs, date };`)(S);

test("dates in every form a source gives", () => {
  const want = 1797321717; // 2026-12-15T08:01:57Z
  for (const v of [want, String(want), "20261215T080157Z", "2026-12-15T08:01:57Z", "Tue, 15 Dec 2026 08:01:57 GMT"]) {
    assert.equal(toSecs(v), want, String(v));
    assert.match(date(v), /2026/, String(v));
  }
});

test("a missing or unreadable date shows nothing", () => {
  for (const v of [undefined, null, "", 0, NaN, Infinity, "yesterday", "2026-13-40", {}, []]) {
    assert.equal(date(v), "", String(v));
    assert.equal(date(v, true), "", String(v));
  }
});
