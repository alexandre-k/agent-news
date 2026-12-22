// Scoring for the claim check evaluation: reads the labelled claims and compares
// them with the verdicts /api/check gave. No network here, so it can be tested.

export const VERDICTS = ["confirmed", "disputed", "unsupported"];

/** Rows of claims.tsv: {expected, claim, note, draft}. Lines starting with # are comments. */
export function parseClaims(text) {
  const rows = [];
  let header = true;
  for (const [i, line] of text.split(/\r?\n/).entries()) {
    if (!line.trim() || line.startsWith("#")) continue;
    if (header) {
      header = false;
      if (line.startsWith("expected\t")) continue;
    }
    const [expected, claim, note = ""] = line.split("\t");
    if (!VERDICTS.includes(expected) || !claim) throw new Error(`claims.tsv line ${i + 1}: expected one of ${VERDICTS.join(", ")}, a tab, then the claim`);
    rows.push({ expected, claim, note, draft: /\bDRAFT\b/.test(note) });
  }
  return rows;
}

/** Accuracy, per-verdict precision and recall, and the confusion matrix (expected -> got). */
export function score(results) {
  const matrix = Object.fromEntries(VERDICTS.map((e) => [e, Object.fromEntries(VERDICTS.map((g) => [g, 0]))]));
  let right = 0;
  for (const r of results) {
    if (matrix[r.expected] && r.got in matrix[r.expected]) matrix[r.expected][r.got] += 1;
    if (r.expected === r.got) right += 1;
  }
  const per = {};
  for (const v of VERDICTS) {
    const tp = matrix[v][v];
    const predicted = VERDICTS.reduce((n, e) => n + matrix[e][v], 0);
    const actual = VERDICTS.reduce((n, g) => n + matrix[v][g], 0);
    per[v] = { precision: predicted ? tp / predicted : null, recall: actual ? tp / actual : null, n: actual };
  }
  return { n: results.length, right, accuracy: results.length ? right / results.length : null, per, matrix, misses: results.filter((r) => r.expected !== r.got) };
}

const pct = (x) => (x === null ? "n/a" : `${Math.round(x * 100)}%`);

/** The report as Markdown, for a terminal or a CI job summary. */
export function report(s, { base = "", drafts = 0 } = {}) {
  const out = [];
  out.push(`## Claim check: ${s.right} of ${s.n} right (${pct(s.accuracy)})`, "");
  if (base) out.push(`Checked against ${base} (its MCP tool check_claim, the same check as /api/check).`, "");
  if (drafts) out.push(`${drafts} of ${s.n} labels are still drafts, so this number is provisional.`, "");
  out.push("| Verdict | Claims | Precision | Recall |", "|---|---|---|---|");
  for (const v of VERDICTS) out.push(`| ${v} | ${s.per[v].n} | ${pct(s.per[v].precision)} | ${pct(s.per[v].recall)} |`);
  out.push("", "Expected (rows) against what the check said (columns):", "", `| | ${VERDICTS.join(" | ")} |`, `|---|${VERDICTS.map(() => "---").join("|")}|`);
  for (const e of VERDICTS) out.push(`| ${e} | ${VERDICTS.map((g) => s.matrix[e][g]).join(" | ")} |`);
  if (s.misses.length) {
    out.push("", "Misses:", "");
    for (const m of s.misses) out.push(`- expected ${m.expected}, got ${m.got}${m.basis ? ` (${m.basis})` : ""}: ${m.claim}`);
  }
  return out.join("\n");
}
