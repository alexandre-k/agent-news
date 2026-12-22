import { test, expect } from "./expect.mjs";
import { readFileSync, readdirSync } from "node:fs";

// The page loads static/agent/connect-llm-provider, a copy of the package's source. Edit the
// package (packages/connect-llm-provider/src), then run tools/sync-connect-llm-provider.sh.
test("static/agent/connect-llm-provider matches packages/connect-llm-provider/src", () => {
  const src = "packages/connect-llm-provider/src/";
  const out = "static/agent/connect-llm-provider/";
  const files = readdirSync(src).filter((f) => f.endsWith(".js")).sort();
  expect(readdirSync(out).filter((f) => f.endsWith(".js")).sort()).toEqual(files);
  for (const f of files) expect(readFileSync(out + f, "utf8") === readFileSync(src + f, "utf8")).toBe(true);
});

// The settings panel reads no key from the URL and writes none to it.
test("the panel never puts a key in an address", () => {
  const code = readdirSync("packages/connect-llm-provider/src/").map((f) => readFileSync("packages/connect-llm-provider/src/" + f, "utf8")).join("\n");
  expect(/searchParams\.set\(["'](key|api_key|access_token)["']/.test(code)).toBe(false);
  expect(code.includes(".innerHTML")).toBe(false);
});

// Altera translates the panel: every text in strings.js has a "byok." key in each language.
test("every panel text has a byok.* key in all 8 languages", async () => {
  const { STRINGS } = await import("../packages/connect-llm-provider/src/strings.js");
  for (const lang of ["en", "de", "es", "fr", "ja", "pt", "ru", "zh"]) {
    const d = JSON.parse(readFileSync(`static/i18n/${lang}.json`, "utf8"));
    expect(Object.keys(STRINGS).filter((k) => !(("byok." + k) in d))).toEqual([]);
  }
});
