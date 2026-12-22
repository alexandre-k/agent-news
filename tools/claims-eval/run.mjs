#!/usr/bin/env node
// Measures "Check this claim" against hand-labelled claims.
//
//   node tools/claims-eval/run.mjs [--base https://news.packetwraith.site] [--claims file.tsv] [--json out.json]
//
// It asks /api/check once per claim, one at a time, and prints accuracy, precision
// and recall per verdict, the confusion matrix and every miss. The check reads
// only published analyses and calls no model, so a run costs nothing.

import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { parseClaims, score, report } from "./score.mjs";

const args = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i >= 0 && args[i + 1] ? args[i + 1] : fallback;
};
const base = opt("base", process.env.ALTERA_URL || "https://news.packetwraith.site").replace(/\/+$/, "");
const file = opt("claims", fileURLToPath(new URL("./claims.tsv", import.meta.url)));
const jsonOut = opt("json", "");
const pause = Number(opt("pause-ms", "250"));

const rows = parseClaims(await readFile(file, "utf8"));
const results = [];
for (const row of rows) {
  let got = "error";
  let basis = "";
  let point = "";
  try {
    const res = await fetch(`${base}/api/check?claim=${encodeURIComponent(row.claim)}`, { headers: { accept: "application/json", "user-agent": "altera-claims-eval" } });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const body = await res.json();
    got = body.verdict;
    basis = body.basis || "";
    point = body.point || "";
  } catch (e) {
    basis = String(e.message || e);
  }
  results.push({ ...row, got, basis, point });
  if (pause) await new Promise((r) => setTimeout(r, pause));
}

const s = score(results);
const text = report(s, { base, drafts: rows.filter((r) => r.draft).length });
console.log(text);
if (process.env.GITHUB_STEP_SUMMARY) await writeFile(process.env.GITHUB_STEP_SUMMARY, `${text}\n`, { flag: "a" });
if (jsonOut) await writeFile(jsonOut, JSON.stringify({ base, ...s, results }, null, 2));
if (results.some((r) => r.got === "error")) process.exitCode = 1;
