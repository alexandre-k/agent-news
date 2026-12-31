// How many independent sources a point rests on, as the page says it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const src = readFileSync(new URL("../static/app.js", import.meta.url), "utf8");
const fn = (name) => src.match(new RegExp(`^function ${name}\\([^]*?^}`, "m"))[0];
const one = (name) => src.match(new RegExp(`^function ${name}\\(.*}$`, "m"))[0];
const en = JSON.parse(readFileSync(new URL("../static/i18n/en.json", import.meta.url), "utf8"));
const t = (k, v = {}) => { assert.ok(en[k], k); return en[k].replace(/\{(\w+)\}/g, (_, n) => v[n] ?? ""); };
const { voicesText, weightName } = new Function("t", "WEIGHTS", "kindOf",
  [fn("weightOf"), one("voicesOf"), fn("voicesText"), fn("weightName"), "return { voicesText, weightName };"].join("\n"))(t, ["high", "prior", "null"], (x) => x.kind);

test("a point says how many independent sources it rests on, not how many it cites", () => {
  assert.equal(voicesText({ refs: [1, 2, 3], independent: 2 }), "2 independent sources");
  assert.equal(voicesText({ refs: [6, 8], independent: 1 }), "1 independent source");
  assert.equal(voicesText({ refs: [10], independent: 0 }), "Only headlines, no article read");
});

test("nothing is said where nothing was counted", () => {
  assert.equal(voicesText({ refs: [1, 2] }), "", "a story built before the count");
  assert.equal(voicesText({ refs: [], independent: 0 }), "", "a point without sources is already called unsupported");
  assert.equal(voicesText(null), "");
});

test("what several outlets report is not called single-source", () => {
  assert.equal(weightName({ weight: "prior", refs: [1, 5], independent: 2 }), en["w.indirect"]);
  assert.equal(weightName({ weight: "prior", refs: [5], independent: 1 }), en["w.prior"]);
  assert.equal(weightName({ weight: "prior", refs: [5] }), en["w.prior"]);
  assert.equal(weightName({ weight: "high", refs: [2, 5], independent: 2 }), en["w.high"]);
  assert.equal(weightName({}), "");
});
