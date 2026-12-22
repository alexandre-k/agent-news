import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { parseClaims, score, report } from "../tools/claims-eval/score.mjs";

test("the labelled claims file parses, with about fifty claims of every verdict", async () => {
  const rows = parseClaims(await readFile(new URL("../tools/claims-eval/claims.tsv", import.meta.url), "utf8"));
  assert.ok(rows.length >= 45, `${rows.length} claims`);
  for (const v of ["confirmed", "disputed", "unsupported"]) assert.ok(rows.some((r) => r.expected === v), v);
  assert.equal(new Set(rows.map((r) => r.claim)).size, rows.length, "no claim twice");
});

test("a bad label is refused with its line", () => {
  assert.throws(() => parseClaims("expected\tclaim\tnote\ntrue\tThe sky is blue\t"), /line 2/);
});

test("accuracy, precision, recall and the confusion matrix", () => {
  const s = score([
    { expected: "confirmed", got: "confirmed", claim: "a" },
    { expected: "confirmed", got: "unsupported", claim: "b", basis: "matched" },
    { expected: "disputed", got: "disputed", claim: "c" },
    { expected: "unsupported", got: "confirmed", claim: "d" },
  ]);
  assert.equal(s.right, 2);
  assert.equal(s.accuracy, 0.5);
  assert.equal(s.matrix.confirmed.unsupported, 1);
  assert.equal(s.per.confirmed.precision, 0.5);
  assert.equal(s.per.confirmed.recall, 0.5);
  assert.equal(s.per.disputed.recall, 1);
  const md = report(s, { base: "https://x", drafts: 4 });
  assert.match(md, /2 of 4 right \(50%\)/);
  assert.match(md, /provisional/);
  assert.match(md, /expected confirmed, got unsupported \(matched\): b/);
});
