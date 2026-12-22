// "How this answer was made": one turn's trace events as a reader's list.
// Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { TurnProvenance } from "../static/agent/provenance.js";

const site = "news.packetwraith.site";
const lingo = "lingo-bridge-271272218381.us-central1.run.app";
const turn = [
  { phase: "start", kind: "run", origin: site },
  { phase: "start", kind: "agent", agent: "altera_desk", origin: site },
  { phase: "end", kind: "model_call", model: "smart", routerHost: site, mock: false },
  { phase: "end", kind: "tool", tool: "website_get_story", toolKind: "toolbox", origin: site, args: { id: "x" } },
  { phase: "end", kind: "tool", tool: "mcp_get_sources", toolKind: "MCP", origin: site },
  { phase: "end", kind: "tool", tool: "website_get_story", toolKind: "toolbox", origin: site },
  { phase: "start", kind: "agent", agent: "skeptic", origin: site },
  { phase: "start", kind: "agent", agent: "lingo_bridge", origin: lingo },
  { phase: "end", kind: "remote_call", peerOrigin: lingo, brand: "🌐 Lingo Bridge", network: "lingo_bridge", requestPayload: { user_message: { text: "Translate this quote into Japanese" } } },
  { phase: "end", kind: "tool", tool: "lingo_bridge", toolKind: "linked network", origin: site, resultPreview: "{\"cruse\":1}" },
  { phase: "end", kind: "tool", tool: "render_cruse", toolKind: "coded (sandbox)", origin: site },
  { phase: "end", kind: "model_call", model: "smart", routerHost: site, mock: false },
  { phase: "end", kind: "tool", tool: "website_post_comment", toolKind: "toolbox", origin: site },
  { phase: "end", kind: "run", origin: site },
];
const guardLog = [{ target: { host: lingo }, verdict: { title: "Cleared" }, guard: { decision: "admitted" } }];

test("a turn lists the agents, what they read, the partner and the model", () => {
  const s = TurnProvenance.summarize(turn, { siteHost: site, guardLog });
  assert.deepEqual(s.agents, ["Desk", "Skeptic"]);
  assert.deepEqual(s.reads, ["a story's analysis", "the sources' own text"]);
  assert.deepEqual(s.acts, ["posted a comment"]);
  assert.equal(s.partners.length, 1);
  assert.equal(s.partners[0].name, "Lingo Bridge");
  assert.equal(s.partners[0].customs, "Cleared, admitted");
  assert.ok(s.partners[0].answered);
  assert.deepEqual(s.models, [{ model: "smart", router: site, calls: 2 }]);
  assert.equal(s.failed, 0);
});

test("a partner Agent Customs refused is listed with the refusal", () => {
  const refused = [
    { phase: "start", kind: "agent", agent: "altera_desk", origin: site },
    { phase: "end", kind: "tool", tool: "lingo_bridge", toolKind: "linked network", origin: site, status: "error",
      resultPreview: `Agent Customs refused entry to "lingo_bridge" from ${lingo}: denied (Asks for card numbers). Nothing ran.` },
  ];
  const s = TurnProvenance.summarize(refused, { siteHost: site, guardLog: [{ target: { host: lingo }, verdict: { title: "Denied" }, guard: { decision: "refused" } }] });
  assert.equal(s.partners[0].host, lingo);
  assert.equal(s.partners[0].answered, false);
  assert.match(s.partners[0].error, /^Agent Customs refused/);
  assert.equal(s.partners[0].customs, "Denied, refused");
  assert.equal(s.failed, 1);
});

test("a turn that did nothing shows no list", () => {
  assert.equal(TurnProvenance.render(null, TurnProvenance.summarize([], { siteHost: site })), null);
});

test("the list reads as plain sentences", () => {
  const node = (tag) => ({ tag, children: [], className: "", textContent: "", append(...c) { this.children.push(...c); } });
  const doc = { createElement: node, createTextNode: (t) => ({ tag: "#text", textContent: t }) };
  const text = (n) => (n.tag === "#text" ? n.textContent : n.textContent + (n.children || []).map(text).join(""));
  const box = TurnProvenance.render(doc, TurnProvenance.summarize(turn, { siteHost: site, guardLog }));
  const lines = box.children[1].children.map(text);
  assert.equal(box.children[0].textContent, "How this answer was made");
  assert.equal(lines[0], "Altera News: Desk, then Skeptic, reading a story's analysis, the sources' own text.");
  assert.equal(lines[1], "On this site: posted a comment, after you confirmed.");
  assert.equal(lines[2], `Lingo Bridge (${lingo}): asked “Translate this quote into Japanese”, answered. Agent Customs: Cleared, admitted.`);
  assert.equal(lines[3], `Model: smart via ${site}, 2 calls.`);
});
