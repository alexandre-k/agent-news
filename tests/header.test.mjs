// The top bar keeps the language selector (flags) and Ask the Agent on the right.
// #45, a redesign, hid the selector by mistake; these checks keep it in sight.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ROOT = new URL("..", import.meta.url).pathname;
const html = readFileSync(ROOT + "static/index.html", "utf8");
const css = readFileSync(ROOT + "static/style.css", "utf8");
const js = readFileSync(ROOT + "static/app.js", "utf8");
const header = html.slice(html.indexOf("<header"), html.indexOf("</header>"));

test("the language selector is in the top bar and not hidden", () => {
  const tag = header.match(/<div id="langTop"[^>]*>/);
  assert.ok(tag, "the top bar has #langTop");
  assert.doesNotMatch(tag[0], /\shidden\b/, "#langTop is not hidden");
  assert.match(js, /\$\("langTop"\)\.replaceChildren\(langSelect\(true\)\)/, "boot puts the flag selector in it");
  for (const rule of css.matchAll(/([^{}]*\.langtop[^{}]*)\{([^}]*)\}/g)) {
    assert.doesNotMatch(rule[2], /display\s*:\s*none|visibility\s*:\s*hidden/, `no rule hides .langtop: ${rule[1].trim()}`);
  }
});

test("Ask the Agent comes last in the top bar, after the language selector", () => {
  const order = ["langTop", "acct", "askBtn"].map((id) => header.indexOf(`id="${id}"`));
  assert.ok(order.every((i) => i > 0) && order[0] < order[1] && order[1] < order[2], String(order));
  assert.match(css, /\.langtop\{[^}]*margin-left:auto/, "the right-hand group starts at the selector");
});

test("the flag in the top bar follows the language chosen, not only the first one", () => {
  const setLang = js.slice(js.indexOf("async function setLang("), js.indexOf("function initialLang("));
  assert.match(setLang, /querySelectorAll\(".lang-flag"\)/, "setLang redraws the top bar's flag");
  assert.match(setLang, /flagPic\(lang\)/, "with the new language's flag");
});
