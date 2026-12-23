import { test, expect } from "./expect.mjs";
import { existsSync, readFileSync } from "node:fs";

// The page loads /agent/page-side-agent/*: the npm package page-side-agent,
// installed by `npm ci` (package.json) and embedded by build.rs.
const DIR = "node_modules/page-side-agent/src/";

test("package.json pins one exact page-side-agent version, installed", () => {
  const want = JSON.parse(readFileSync("package.json", "utf8")).dependencies["page-side-agent"];
  expect(/^\d+\.\d+\.\d+$/.test(want)).toBe(true);
  expect(JSON.parse(readFileSync("node_modules/page-side-agent/package.json", "utf8")).version).toBe(want);
});

test("element.js exports definePageSideAgent and app.js imports exist", async () => {
  const mod = await import("../" + DIR + "element.js");
  expect(typeof mod.definePageSideAgent).toBe("function");

  const appJs = readFileSync("static/app.js", "utf8");
  // Verify every /agent/page-side-agent/<rel> dynamic import in app.js exists.
  const imports = [...appJs.matchAll(/import\(\s*["']\/agent\/page-side-agent\/([^"']+)["']\s*\)/g)];
  expect(imports.length > 0).toBe(true);
  for (const [, rel] of imports) {
    const filePath = DIR + rel;
    expect(existsSync(filePath)).toBe(true);
    const src = readFileSync(filePath, "utf8");
    // Check that destructured bindings from definePageSideAgent imports are actually exported.
    if (rel === "element.js") {
      expect(/export\s+(?:function|const|class)\s+definePageSideAgent\b/.test(src)).toBe(true);
    }
  }

  // Also ensure destructured Promise.all imports from /agent/page-side-agent/* resolve to real exports.
  const destructured = [
    ...appJs.matchAll(/\{\s*([^}]+)\s*\}\s*=\s*await\s+import\(\s*["']\/agent\/page-side-agent\/([^"']+)["']\s*\)/g),
  ];
  for (const [, names, rel] of destructured) {
    const m = await import("../" + DIR + rel);
    for (const raw of names.split(",")) {
      const name = raw.trim().split(/\s+as\s+/)[0].trim();
      if (name) expect(name in m).toBe(true);
    }
  }
  const promiseAll = [
    ...appJs.matchAll(/\[\s*\{([^}]+)\}\s*,\s*\{[^}]*\}\s*\]\s*=\s*await\s+Promise\.all\(\[\s*import\(\s*["']\/agent\/page-side-agent\/([^"']+)["']\s*\)/g),
  ];
  for (const [, names, rel] of promiseAll) {
    const m = await import("../" + DIR + rel);
    for (const raw of names.split(",")) {
      const name = raw.trim().split(/\s+as\s+/)[0].trim();
      if (name) expect(name in m).toBe(true);
    }
  }
});
