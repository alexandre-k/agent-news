// The evidence scale: where the arguments of a story leave a reader (scale.rs has the steps).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const src = readFileSync(new URL("../static/app.js", import.meta.url), "utf8");
const fn = (name) => src.match(new RegExp(`^function ${name}\\([^]*?^}`, "m"))[0];
const one = (name) => src.match(new RegExp(`^function ${name}\\(.*}$`, "m"))[0];
const en = JSON.parse(readFileSync(new URL("../static/i18n/en.json", import.meta.url), "utf8"));
const t = (k, v = {}) => { assert.ok(en[k], k); return en[k].replace(/\{(\w+)\}/g, (_, n) => v[n] ?? ""); };

// Enough of a page to draw on.
const flat = (xs) => xs.flat(Infinity).filter((x) => x !== null && x !== undefined);
function el(tag, attrs = {}, ...kids) {
  const on = {};
  return { tag, attrs, kids: flat(kids), style: {}, textContent: attrs.text || "", value: attrs.value, on,
    setAttribute(k, v) { attrs[k] = v; }, addEventListener(k, f) { on[k] = f; } };
}
const all = (n, want) => (want(n) ? [n] : []).concat((n.kids || []).flatMap((k) => all(k, want)));
const cls = (n, c) => all(n, (x) => x.attrs && x.attrs.class === c);
const S = {};
const { scaleMove, scaleBlock } = new Function("t", "el", "S",
  [fn("scaleMove"), one("scaleSize"), fn("scaleBlock"), "return { scaleMove, scaleBlock };"].join("\n"))(t, el, S);

test("a step doubles the odds, whatever a reader believed before", () => {
  assert.equal(scaleMove(50, 0), 50);
  assert.equal(scaleMove(50, 1), 65, "even odds become two to one");
  assert.equal(scaleMove(50, -1), 35);
  assert.equal(scaleMove(20, 2), 50, "one to four becomes even");
  assert.equal(scaleMove(80, -2), 50);
});

test("no pile of arguments makes it certain", () => {
  assert.equal(scaleMove(95, 9), 95);
  assert.equal(scaleMove(5, -9), 5);
});

const story = {
  caseFor: [{ text: "Insiders leaked it." }], caseAgainst: [{ text: "The records say otherwise." }, { text: "Many say so." }],
  scale: { both: -1.5, caseFor: -1, caseAgainst: -2, steps: [
    { anchor: "caseFor.0", toward: "yes", both: 0.5, why: ["trust", "answered"] },
    { anchor: "caseAgainst.0", toward: "no", both: 2, why: ["backed"] },
    { anchor: "caseAgainst.1", toward: "no", both: 0, why: ["same"] }] },
};

test("the page shows all three readers, and moves them with the slider", () => {
  const box = scaleBlock(story);
  const shown = () => cls(box, "sc-n").map((n) => n.textContent);
  assert.deepEqual(shown(), ["about 25%", "about 35%", "about 20%"]);
  const input = all(box, (n) => n.tag === "input")[0];
  input.value = "80";
  input.on.input();
  assert.deepEqual(shown(), ["about 60%", "about 65%", "about 50%"]);
  assert.equal(input.attrs["aria-valuetext"], "80%");
  assert.equal(S.scBefore, 80, "kept for the next story");
});

test("each argument says how much it counts, and why", () => {
  const items = all(scaleBlock(story), (n) => n.tag === "li").map((li) => li.kids.map((k) => k.textContent));
  assert.deepEqual(items[0], ["Half a step toward yes", "Insiders leaked it.", en["sc.why.trust"] + " " + en["sc.why.answered"]]);
  assert.deepEqual(items[1], ["Two steps toward no", "The records say otherwise.", en["sc.why.backed"]]);
  assert.deepEqual(items[2].slice(0, 1), ["No step"]);
});

test("a story without a scale shows none", () => {
  assert.equal(scaleBlock({}), null);
  assert.equal(scaleBlock({ scale: { steps: [] } }), null);
});

test("every reason the program gives has its words", () => {
  const rs = readFileSync(new URL("../src/editorial/scale.rs", import.meta.url), "utf8").split("#[cfg(test)]")[0];
  const codes = [...rs.matchAll(/vec!\[(?:if backed \{ )?"(\w+)"(?: \} else \{ "(\w+)" \})?\]|why\.push\("(\w+)"\)/g)].flatMap((m) => m.slice(1).filter(Boolean));
  assert.deepEqual(codes.sort(), ["answered", "backed", "bare", "headline", "same", "trust"]);
  for (const c of codes) assert.ok(en["sc.why." + c], c);
});
