import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

test("the desk sends translations of loose text to Lingo Bridge, not its own model", () => {
  const net = JSON.parse(readFileSync("static/agent/altera_news.network.json", "utf8"));
  const text = JSON.stringify(net);
  assert.match(text, /call lingo_bridge with the text and the target language\. Do not translate it yourself/);
  assert.match(text, /lingo-bridge-271272218381\.us-central1\.run\.app\/lingo_bridge/);
});
