// The story page: the article comes first, its measurements after it.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const story = readFileSync("static/js/04-story.js", "utf8");
const rail = readFileSync("static/js/07-dossier-rail.js", "utf8");

test("nothing measured stands between the summary and the article", () => {
  const body = story.slice(story.indexOf('el("article", { id: "story"'), story.indexOf("body.dataset.id = id"));
  const at = (s) => { const i = body.indexOf(s); assert.ok(i > 0, s); return i; };
  assert.ok(at("dosHead(") < at("readLine(") && at("readLine(") < at("artTabs("));
  for (const after of ["storyStrip(", "dosBar(", "complexityBox("]) assert.ok(at("artTabs(") < at(after), after);
  const research = rail.match(/\["research", "art\.tabResearch".*\]\],/)[0];
  assert.ok(research.indexOf("leadBlock(") < research.indexOf("likelyBlock("), "the article before its summary box");
});

test("reading time and the articles read", () => {
  const src = rail.slice(rail.indexOf("function readMinutes"), rail.indexOf("const ADDING"));
  const { readMinutes, readOf } = new Function("t", src + "; return { readMinutes, readOf };")((k, v) => k + (v ? ":" + v.r + "/" + v.n : ""));
  assert.equal(readMinutes("word ".repeat(1000)), 5);
  assert.equal(readMinutes("金".repeat(800)), 3);
  assert.equal(readMinutes("short"), 1);
  assert.equal(readOf({ refs: [{ read: true }, { read: false }, { read: true }] }), "art.readOf:2/3");
  assert.equal(readOf({ refs: [{ read: false }] }), "art.readNone");
  assert.equal(readOf({ refs: [{}, {}] }), "", "a story built before this was noted says nothing");
});
