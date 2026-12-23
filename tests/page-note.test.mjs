// The assistant's every turn reads the page: withPageNote adds the page note to the
// front agent's instructions and runs a message with no @mention through the site's
// network (page-side-agent would otherwise answer it with the bare model).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const src = readFileSync(new URL("../static/app.js", import.meta.url), "utf8");
const fn = src.match(/function withPageNote\(engine\) \{[\s\S]*?\n\}/)[0];
const withPageNote = new Function("pageNote", fn + "\nreturn withPageNote;")(() => "- Story id: s1");

test("a message without an @mention reaches the site's front agent, with the page note", async () => {
  const seen = [];
  const engine = {
    visitorNote: () => "partners",
    async runTurn(text, opts) { seen.push(opts); return { text }; },
    streamTurn(text, opts) { return this.runTurn(text, opts); },
  };
  withPageNote(engine);
  withPageNote(engine);
  await engine.streamTurn("Summarize this story simply", { agents: [] });
  await engine.streamTurn("@skeptic check it", { agents: [{ handle: "skeptic" }] });
  await engine.streamTurn("form", { interaction: { x: 1 } });
  assert.equal(seen[0].agents, undefined);
  assert.deepEqual(seen[1].agents, [{ handle: "skeptic" }]);
  assert.deepEqual(seen[2], { interaction: { x: 1 } });
  assert.equal(engine.visitorNote(), "partners\n\n- Story id: s1");
});
