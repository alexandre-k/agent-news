import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

test("the desk sends translations of loose text to Lingo Bridge, not its own model", () => {
  const net = JSON.parse(readFileSync("static/agent/altera_news.network.json", "utf8"));
  const text = JSON.stringify(net);
  assert.match(text, /call lingo_bridge with the target language and that text exactly as it stands on the site/);
  assert.match(text, /Do not translate it yourself/);
  // A section the visitor names ("the policy push") is read from the story they are on.
  assert.match(text, /a part of a page named without its story \(\\"the policy push\\"/);
  assert.match(text, /lingo-bridge-271272218381\.us-central1\.run\.app\/lingo_bridge/);
});
