// "Markdown" on an article downloads the whole story as one Markdown file: what
// happened, the question and both cases, disputes, readers' notes, numbered sources.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const src = readFileSync(new URL("../static/app.js", import.meta.url), "utf8");
const fn = src.match(/function storyMarkdown\(st\) \{[\s\S]*?\n\}/)[0];
const en = JSON.parse(readFileSync(new URL("../static/i18n/en.json", import.meta.url), "utf8"));
const t = (k, v = {}) => (en[k] || k).replace(/\{(\w+)\}/g, (_, n) => v[n] ?? "");
const storyMarkdown = new Function("t", "date", "country", "S", "location", "AN_KINDS", fn + "\nreturn storyMarkdown;")(
  t, () => "Dec 22, 2026", (c) => c[0].toUpperCase() + c.slice(1), { notes: [{ id: 9, kind: "evidence", title: "A court filing", body: "| a | b |\n| --- | --- |\n| 1 | **2** |" }, { id: 10, kind: "edit", body: "x" }] },
  { origin: "https://news.example" }, ["factcheck", "research", "sentiment", "analysis", "correction", "method"]);

test("the whole article comes out as Markdown", () => {
  const md = storyMarkdown({
    id: "s1", title: "A title", dek: "The dek.", built: 1,
    happened: [{ text: "It happened.", refs: [1, 2], quotes: [{ text: "Wir gehen.", gloss: "We go.", ref: 2 }] }],
    question: "Did it?",
    caseFor: [{ text: "Yes.", by: "camp A", refs: [1], rebuttal: { text: "No.", by: "camp B", refs: [] } }],
    caseAgainst: [{ text: "Unlikely.", refs: [2] }],
    disputed: [{ text: "A claim.", claims: [{ refs: [2] }] }],
    blindSpots: [{ side: "camp A", omits: "the data" }],
    additions: [{ id: 3, kind: "analysis", title: "An analysis", author: "ab", body: "**Bold** text", links: [{ url: "https://x.example/a", title: "A link" }] }],
    refs: [{ title: "First [source]", url: "https://a.example/1", outlet: "a.example", country: "germany", lang: "de" }, { title: "Second", url: "https://b.example/2", outlet: "b.example" }],
  });
  assert.match(md, /^# A title\n\n\*The dek\.\*\n\nFrom Altera News, Dec 22, 2026: https:\/\/news\.example\/story\/s1\n/);
  assert.match(md, /## What happened\n\n- It happened\. \[1\]\[2\]\n  > Wir gehen\. \(We go\.\) \[2\]/);
  assert.match(md, /## Did it\?\n\n## The case for\n\n- Yes\. \[1\] \(camp A\)\n  - Reply: No\. \(camp B\)/);
  assert.match(md, /## The case against\n\n- Unlikely\. \[2\]/);
  assert.match(md, /## Disputed\n\n- A claim\. \[2\]/);
  assert.match(md, /## Blind spots\n\n- \*\*camp A\*\*: the data/);
  assert.match(md, /### An analysis\n\n\*Analysis · @ab\*\n\n\*\*Bold\*\* text\n\n- \[A link\]\(https:\/\/x\.example\/a\)/);
  assert.match(md, /### A court filing\n\n\*Evidence\*\n\n\| a \| b \|\n\| --- \| --- \|\n\| 1 \| \*\*2\*\* \|/);
  assert.doesNotMatch(md, /\n x\n/);
  assert.match(md, /## Sources\n\n1\. \[First source\]\(https:\/\/a\.example\/1\) \(a\.example, Germany, DE\)\n2\. \[Second\]\(https:\/\/b\.example\/2\) \(b\.example\)\n$/);
});
