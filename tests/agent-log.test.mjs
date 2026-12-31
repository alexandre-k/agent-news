// The Agent Log's figures. Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../static/app.js", import.meta.url), "utf8");
const m = /^function editCounts\([^]*?^}/m.exec(src);
assert.ok(m, "editCounts not found in app.js");
const editCounts = new Function(`${m[0]}\nreturn editCounts;`)();

test("an edit counts as decided once the reviewing agent has logged its decision", () => {
  const log = [
    { kind: "merged", analysis: 1 }, { kind: "proposed", analysis: 1 },
    { kind: "declined", analysis: 2 }, { kind: "proposed", analysis: 2 },
    { kind: "edited", analysis: 3 }, { kind: "proposed", analysis: 3 },
    { kind: "proposed", analysis: 4 },
    { kind: "merged", analysis: 5 }, { kind: "note", analysis: 5 },
  ];
  assert.deepEqual(editCounts(log), { applied: 2, waiting: 1 });
  assert.deepEqual(editCounts([]), { applied: 0, waiting: 0 });
});
