import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

// Page readers such as Firefox's Smart Window name a page by its title and
// description: a story page has to carry the story's, not the front page's.
const src = readFileSync("static/app.js", "utf8");

function body(name) {
  const at = src.indexOf("function " + name + "(");
  assert.ok(at >= 0, name);
  return src.slice(at, src.indexOf("\n}\n", at));
}

test("a story sets the tab's title and description to its own", () => {
  assert.match(body("renderStory"), /pageMeta\(st\.title, st\.dek\)/);
});

test("every other page goes back to the site's title first", () => {
  assert.match(body("route"), /pageMeta\("", ""\)/);
});

test("the story the server sent stays until the app draws it", () => {
  assert.match(body("storyPage"), /ssr\.dataset\.id === id/);
});

test("the title follows the language without losing the story", () => {
  assert.match(body("staticText"), /pageMeta\(S\.pageTitle, S\.pageDesc\)/);
  assert.doesNotMatch(body("staticText"), /document\.title = t\("site\.title"\)/);
});
