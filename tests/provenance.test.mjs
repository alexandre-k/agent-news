// "How this answer was made": one turn's trace events as a reader's list.
// Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { PROVENANCE, TurnProvenance } from "../static/agent/provenance.js";

const site = "news.packetwraith.site";
const lingo = "lingo-bridge-271272218381.us-central1.run.app";
const turn = [
  { phase: "start", kind: "run", origin: site },
  { phase: "start", kind: "agent", agent: "agent_desk", origin: site },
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

test("a turn lists the agents, what they read, the partner and the model", () => {
  const s = TurnProvenance.summarize(turn, { siteHost: site });
  assert.deepEqual(s.agents, ["Desk", "Skeptic"]);
  assert.deepEqual(s.reads, ["a story's analysis", "the sources' own text"]);
  assert.deepEqual(s.acts, ["posted a comment"]);
  assert.equal(s.partners.length, 1);
  assert.equal(s.partners[0].name, "Lingo Bridge");
  assert.ok(s.partners[0].answered);
  assert.deepEqual(s.models, [{ model: "smart", router: site, calls: 2 }]);
  assert.equal(s.failed, 0);
});

test("a partner the visitor declined is listed as not answering", () => {
  const declined = [
    { phase: "start", kind: "agent", agent: "agent_desk", origin: site },
    { phase: "end", kind: "tool", tool: "lingo_bridge", toolKind: "linked network", origin: site, status: "error",
      resultPreview: `The user declined the call to "lingo_bridge" from ${lingo}.` },
  ];
  const s = TurnProvenance.summarize(declined, { siteHost: site });
  assert.equal(s.partners[0].host, lingo);
  assert.equal(s.partners[0].answered, false);
  assert.match(s.partners[0].error, /^The user declined/);
  assert.equal(s.failed, 1);
});

test("a turn that did nothing shows no list", () => {
  assert.equal(TurnProvenance.render(null, TurnProvenance.summarize([], { siteHost: site })), null);
});

test("the list reads as plain sentences", () => {
  const node = (tag) => ({ tag, children: [], className: "", textContent: "", append(...c) { this.children.push(...c); } });
  const doc = { createElement: node, createTextNode: (t) => ({ tag: "#text", textContent: t }) };
  const text = (n) => (n.tag === "#text" ? n.textContent : n.textContent + (n.children || []).map(text).join(""));
  const box = TurnProvenance.render(doc, TurnProvenance.summarize(turn, { siteHost: site }));
  const lines = box.children[1].children.map(text);
  assert.equal(box.children[0].textContent, "How this answer was made");
  assert.equal(lines[0], "Agent News: Desk, then Skeptic, reading a story's analysis, the sources' own text.");
  assert.equal(lines[1], "On this site: posted a comment, after you confirmed.");
  assert.equal(lines[2], `Lingo Bridge (${lingo}): asked “Translate this quote into Japanese”, answered.`);
  assert.equal(lines[3], `Model: smart via ${site}, 2 calls.`);
});

test("PROVENANCE exports labels for all active agents and key tools", () => {
  assert.equal(PROVENANCE.siteName, "Agent News");
  assert.equal(PROVENANCE.agents.fact_checker, "Triangulation desk");
  assert.equal(PROVENANCE.agents.science_desk, "Science desk");
  const specialistTurn = [
    { phase: "start", kind: "agent", agent: "fact_checker", origin: site },
    { phase: "start", kind: "agent", agent: "science_desk", origin: site },
    { phase: "end", kind: "tool", tool: "website_deep_check", toolKind: "toolbox", origin: site },
    { phase: "end", kind: "tool", tool: "mcp_fact_checks", toolKind: "MCP", origin: site },
  ];
  const s = TurnProvenance.summarize(specialistTurn, { siteHost: site });
  assert.deepEqual(s.agents, ["Triangulation desk", "Science desk"]);
  assert.deepEqual(s.reads, ["a story's evidence check", "claim reviews for triangulation"]);
});
