// page-side-agent 0.5 shows a running turn's status and steps in the site's language:
// app.js passes TURN_WORD_KEYS as the panel's labels, from turn.<key> in each language file.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const ROOT = new URL("..", import.meta.url).pathname;
const js = readFileSync(ROOT + "static/app.js", "utf8");
const keys = JSON.parse(js.match(/const TURN_WORD_KEYS = (\[[^\]]*\]);/)[1]);
const marks = (s) => [...s.matchAll(/\{\w+\}/g)].map((m) => m[0]).sort().join();

test("every language has every word of the running turn, with the same {marks}", () => {
  const en = JSON.parse(readFileSync(ROOT + "static/i18n/en.json", "utf8"));
  assert.ok(keys.length > 40);
  for (const lang of ["de", "es", "fr", "ja", "pt", "ru", "zh"]) {
    const d = JSON.parse(readFileSync(ROOT + `static/i18n/${lang}.json`, "utf8"));
    for (const k of keys) {
      assert.ok(en["turn." + k], `en has turn.${k}`);
      assert.ok(d["turn." + k], `${lang} has turn.${k}`);
      assert.equal(marks(d["turn." + k]), marks(en["turn." + k]), `${lang} turn.${k} keeps its marks`);
    }
  }
});

test("the panel's labels carry them", () => {
  assert.match(js, /TURN_WORD_KEYS\.map\(\(k\) => \[k, t\("turn\." \+ k\)\]\)/);
});
