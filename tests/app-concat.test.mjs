import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

test("static/app.js matches concatenation of static/js/*.js", () => {
  const parts = readdirSync("static/js")
    .filter((f) => /^\d{2}-.*\.js$/.test(f))
    .sort();
  assert.ok(parts.length > 0);
  const combined = parts.map((f) => readFileSync(`static/js/${f}`, "utf8")).join("");
  const bundle = readFileSync("static/app.js", "utf8");
  assert.equal(bundle, combined);
});

test("all test files use node-compatible imports (no bun:test)", () => {
  const files = readdirSync("tests").filter((f) => f.endsWith(".test.mjs"));
  const bad = files.filter((f) => /["']bun:test["']/.test(readFileSync(`tests/${f}`, "utf8")));
  assert.deepEqual(bad, []);
});
