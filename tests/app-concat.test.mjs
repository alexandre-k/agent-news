import { test, expect } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";

test("static/app.js matches concatenation of static/js/*.js", () => {
  const parts = readdirSync("static/js")
    .filter((f) => /^\d{2}-.*\.js$/.test(f))
    .sort();
  expect(parts.length).toBeGreaterThan(0);
  const combined = parts.map((f) => readFileSync(`static/js/${f}`, "utf8")).join("");
  const bundle = readFileSync("static/app.js", "utf8");
  expect(bundle).toBe(combined);
});
