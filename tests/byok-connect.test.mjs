import { test, expect } from "./expect.mjs";
import { readFileSync, readdirSync } from "node:fs";

// The page loads static/agent/byok-connect, a copy of the package's source. Edit the
// package (packages/byok-connect/src), then run tools/sync-byok-connect.sh.
test("static/agent/byok-connect matches packages/byok-connect/src", () => {
  const src = "packages/byok-connect/src/";
  const out = "static/agent/byok-connect/";
  const files = readdirSync(src).filter((f) => f.endsWith(".js")).sort();
  expect(readdirSync(out).filter((f) => f.endsWith(".js")).sort()).toEqual(files);
  for (const f of files) expect(readFileSync(out + f, "utf8") === readFileSync(src + f, "utf8")).toBe(true);
});

// The settings panel reads no key from the URL and writes none to it.
test("the panel never puts a key in an address", () => {
  const code = readdirSync("packages/byok-connect/src/").map((f) => readFileSync("packages/byok-connect/src/" + f, "utf8")).join("\n");
  expect(/searchParams\.set\(["'](key|api_key|access_token)["']/.test(code)).toBe(false);
  expect(code.includes(".innerHTML")).toBe(false);
});

// Altera translates the panel: every text in strings.js has a "byok." key in each language.
test("every panel text has a byok.* key in all 8 languages", async () => {
  const { STRINGS } = await import("../packages/byok-connect/src/strings.js");
  for (const lang of ["en", "de", "es", "fr", "ja", "pt", "ru", "zh"]) {
    const d = JSON.parse(readFileSync(`static/i18n/${lang}.json`, "utf8"));
    expect(Object.keys(STRINGS).filter((k) => !(("byok." + k) in d))).toEqual([]);
  }
});
