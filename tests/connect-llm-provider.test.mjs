import { test, expect } from "./expect.mjs";
import { readFileSync, readdirSync } from "node:fs";

// The page loads /agent/connect-llm-provider/*.js: the npm package connect-llm-provider,
// installed by `npm ci` (package.json) and embedded by build.rs.
const DIR = "node_modules/connect-llm-provider/src/";

test("package.json pins one exact connect-llm-provider version, installed", () => {
  const want = JSON.parse(readFileSync("package.json", "utf8")).dependencies["connect-llm-provider"];
  expect(/^\d+\.\d+\.\d+$/.test(want)).toBe(true);
  expect(JSON.parse(readFileSync("node_modules/connect-llm-provider/package.json", "utf8")).version).toBe(want);
});

// The settings panel reads no key from the URL and writes none to it.
test("the panel never puts a key in an address", () => {
  const code = readdirSync(DIR).filter((f) => f.endsWith(".js")).map((f) => readFileSync(DIR + f, "utf8")).join("\n");
  expect(/searchParams\.set\(["'](key|api_key|access_token)["']/.test(code)).toBe(false);
  expect(code.includes(".innerHTML")).toBe(false);
});

// Altera translates the panel: every text in strings.js has a "byok." key in each language.
test("every panel text has a byok.* key in all 8 languages", async () => {
  const { STRINGS } = await import("../" + DIR + "strings.js");
  for (const lang of ["en", "de", "es", "fr", "ja", "pt", "ru", "zh"]) {
    const d = JSON.parse(readFileSync(`static/i18n/${lang}.json`, "utf8"));
    expect(Object.keys(STRINGS).filter((k) => !(("byok." + k) in d))).toEqual([]);
  }
});
