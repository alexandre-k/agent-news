// A finished Deep Check in the chat is sent to the story as the reader's review note:
// noteFromReply makes the note from the reply's Markdown (title, kind, gist, links), and
// the text fits the longest note the site keeps. Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const src = await readFile(new URL("../static/app.js", import.meta.url), "utf8");
const max = /^const NOTE_MAX = .*$/m.exec(src)[0];
const fn = /^function noteFromReply\([^]*?^}/m.exec(src)[0];
const noteFromReply = new Function("t", `${max}\n${fn}\nreturn noteFromReply;`)((k) => k);

const DEEP = `## Deep Check: "SpaceX Says It Restricted Starlink Services in Ukraine Over Drone Use"

| Claim | Verdict | Why |
| --- | --- | --- |
| SpaceX restricted Starlink in Ukraine | **likely** | Two readable sources ([Reuters](https://www.reuters.com/world/spacex-starlink-1), [m.cnbeta](https://m.cnbeta.com.tw/view/1.htm)) |
| Only Mini terminals on drones | **can't tell** | No source names the model. |

### Method note
- **Evidence weight**: prior.

**Bottom line:** The core claim is **likely** based on two readable sources; the drone detail **can't tell**.`;

test("a deep check becomes a fact-check note with its title, gist and links", () => {
  const n = noteFromReply(DEEP);
  assert.equal(n.kind, "factcheck");
  assert.equal(n.title, 'Deep Check: "SpaceX Says It Restricted Starlink Services in Ukraine Over Drone Use"');
  assert.match(n.distilled, /^The core claim is likely based on two readable sources/);
  assert.deepEqual(n.links.map((l) => l.url), ["https://www.reuters.com/world/spacex-starlink-1", "https://m.cnbeta.com.tw/view/1.htm"]);
  assert.equal(n.body, DEEP);
  assert.equal(n.cut, false);
});

test("a reply longer than a note is cut at the limit, and says so", () => {
  const n = noteFromReply(DEEP + "\n\n" + "More evidence. ".repeat(3000));
  assert.equal(n.body.length, 24000);
  assert.equal(n.cut, true);
});

test("an answer that is not a check is sent as an analysis", () => {
  const n = noteFromReply("## Who argues what\n\nThe US outlets frame it as a business decision; rival outlets as a military one. See https://example.com/a.");
  assert.equal(n.kind, "analysis");
  assert.equal(n.title, "Who argues what");
  assert.deepEqual(n.links, [{ url: "https://example.com/a" }]);
});

test("the button does not wait for the analysis form, which the story page no longer has", () => {
  assert.doesNotMatch(src, /if \(!\$\("anWrite"\)\) return;/);
  assert.match(src, /onclick: \(\) => sendAsNote\(/);
});
