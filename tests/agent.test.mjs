// Checks for the Altera News agent network: the published files agree with each other,
// every action follows the runtime's rules, and the actions call the site's API the
// way the page does. Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const AGENT = new URL("../static/agent/", import.meta.url);
const json = async (p) => JSON.parse(await readFile(new URL(p, AGENT), "utf8"));

// A fake site: records each call and answers from ROUTES.
const calls = [];
let ROUTES = {};
globalThis.fetch = async (url, init = {}) => {
  const u = new URL(url);
  calls.push({ method: init.method || "GET", path: u.pathname + u.search, headers: init.headers || {}, body: init.body ? JSON.parse(init.body) : null });
  const key = `${init.method || "GET"} ${u.pathname}`;
  const [status, body] = ROUTES[key] || [404, { error: "notfound", message: "no such route" }];
  return { ok: status < 400, status, statusText: String(status), json: async () => body };
};

const { SiteActions } = await import(new URL("site-actions.js", AGENT));
const { AlteraApi } = await import(new URL("altera-api.js", AGENT));
const { AssistantMount } = await import(new URL("site.js", AGENT));

const defs = SiteActions.definitions();
const byName = Object.fromEntries(defs.map((d) => [d.name, d]));

const ALLOWED = new Set(["type", "properties", "required", "additionalProperties", "items", "enum", "minimum", "maximum",
  "minLength", "maxLength", "minItems", "maxItems", "format", "title", "description", "default"]);
function checkSchema(schema, where) {
  for (const [k, v] of Object.entries(schema)) {
    if (k.startsWith("x-")) continue;
    assert.ok(ALLOWED.has(k), `${where}: keyword ${k} is not allowed by the runtime`);
    if (k === "additionalProperties") assert.equal(v, false, `${where}: additionalProperties must be false`);
    if (k === "format") assert.ok(["date", "email"].includes(v), `${where}: format ${v}`);
    if (k === "properties") for (const [p, s] of Object.entries(v)) checkSchema(s, `${where}.${p}`);
    if (k === "items") checkSchema(v, `${where}[]`);
  }
}

test("manifest, network file and actions agree", async () => {
  const manifest = await json("agent-manifest.json");
  const network = await json("altera_news.network.json");
  assert.deepEqual([...manifest.actions.agentTools].sort(), defs.map((d) => d.name).sort());
  const names = new Set(network.tools.map((t) => t.name));
  assert.ok(names.has(manifest.networks[0].front_man));
  for (const t of network.tools) for (const used of t.tools || []) {
    // An MCP server is an object; on this site it is only the site's own (/mcp).
    if (typeof used === "object") { assert.equal(used.url, "/mcp", `${t.name} uses an MCP server`); continue; }
    if (used.startsWith("website_")) assert.ok(manifest.actions.agentTools.includes(used.slice(8)), `${t.name} uses ${used}`);
  }
  assert.equal(manifest.peer_policy.mode, "closed");
  const links = await json("links.json");
  assert.ok(links.networks.altera_news);
});

test("every action has a description, an effect and an allowed schema", () => {
  for (const d of defs) {
    assert.ok(d.description.length > 40, d.name);
    assert.ok(["read", "write", "irreversible"].includes(d.effect), d.name);
    assert.equal(d.inputSchema.type, "object");
    checkSchema(d.inputSchema, d.name);
  }
  assert.equal(byName.open_page.effect, "write");
  for (const n of ["discuss_story", "ask_story", "post_comment", "add_analysis", "improve_story"]) assert.equal(byName[n].effect, "irreversible", n);
  assert.equal(byName.vote_claim, undefined, "verdict votes are gone with the truth check");
});

test("each irreversible action has its own dialog words", () => {
  for (const d of defs.filter((x) => x.effect === "irreversible")) {
    const w = AssistantMount.DIALOGS[d.name];
    assert.ok(w, d.name);
    for (const k of ["title", "sentence", "confirm", "decline"]) assert.ok(w[k] && w[k].length > 3, `${d.name}.${k}`);
    assert.notEqual(w.confirm, w.decline);
  }
});

test("the bridge shares only public reads, with the sites in friends.callers", async () => {
  const { registerActions } = await import(new URL("bridge/bridge-actions.js", AGENT));
  const shared = [];
  registerActions({ register: (d) => shared.push(d) });
  assert.ok(shared.length >= 6);
  for (const d of shared) {
    assert.equal(d.effect, "read", d.name);
    assert.equal(d.availability, "bridge");
    assert.deepEqual(d.callerOrigins, ["https://lingo-bridge-271272218381.us-central1.run.app"]);
  }
  assert.ok(!shared.some((d) => ["get_current_view", "find_coverage", "read_feed"].includes(d.name)));
});

test("get_story passes on facts, labels, appeal, tone and links", async () => {
  ROUTES = {
    "GET /api/stories/s1": [200, { translation: "done", story: {
      id: "s1", title: "T", happened: [{ text: "x", refs: [1], tone: -1, kind: "fact" }],
      caseFor: [{ text: "a", appeal: "emotion", emotion: "fear", refs: [1] }],
      framing: [{ ref: 1, angle: "alarmed", tone: -2, appeal: "emotion", emotion: "fear" }],
      refs: [{ n: 1, outlet: "Outlet", country: "China", bloc: "china", rival: true, url: "https://o.example/a", tone: -2 }],
      signals: { centralClaim: "C", claims: [{ text: "K", independent: 2 }], language: { quotes: [{ text: "q", status: "notFound" }], sources: [{ ref: 1, stance: "opposes" }] },
        provenance: { outlets: [{ ref: 1, registrable: "o.example", ageYears: 0.2, lookalike: "reuters.com" }] }, limits: ["rdapPartial"] },
    } }],
  };
  const r = await byName.get_story.execute({ id: "s1", lang: "fr" });
  assert.equal(r.ok, true);
  assert.equal(r.language, "fr");
  assert.equal(r.caseFor[0].appeal, "emotion");
  assert.equal(r.framing[0].tone, -2);
  assert.equal(r.happened[0].kind, "fact");
  assert.equal(r.happened[0].tone, -1);
  assert.equal(r.truthCheck, undefined);
  assert.equal(r.signals.claims[0].independent, 2);
  assert.equal(r.signals.quotes[0].status, "notFound");
  assert.equal(r.signals.stance[0].stance, "opposes");
  assert.equal(r.signals.outlets[0].lookalike, "reuters.com");
  assert.match(r.signals.note, /improve_story/);
  assert.equal(r.sources[0].url, "https://o.example/a");
  assert.match(r.link, /\/story\/s1$/);
  assert.match(r.readingGuide, /emotion/);
  assert.ok(JSON.stringify(r).length < 64000);
});

test("member writes send the site's CSRF header and read its answers", async () => {
  ROUTES = {
    "POST /api/stories/s1/comments": [200, { id: 42 }],
    "POST /api/stories/s1/analyses": [200, { id: 7 }],
  };
  calls.length = 0;
  const c = await byName.post_comment.execute({ id: "s1", body: "Hello", lang: "en" });
  assert.deepEqual(c.comment, { id: 42 });
  assert.equal(calls[0].headers["X-News"], "1");
  assert.deepEqual(calls[0].body, { body: "Hello", lang: "en" });
  const a = await byName.add_analysis.execute({ id: "s1", kind: "factcheck", title: "Checked", body: "Holds up.", links: [{ url: "https://x.example" }], model: "m1" });
  assert.deepEqual(a.analysis, { id: 7 });
  assert.equal(calls[1].headers["X-News"], "1");
  assert.deepEqual(calls[1].body, { kind: "factcheck", title: "Checked", body: "Holds up.", links: [{ url: "https://x.example" }], model: "m1", lang: "en", anchor: "", distilled: "" });
  // A note on one block, distilled, revising the reader's own earlier one in place.
  ROUTES["POST /api/stories/s1/analyses"] = [200, { id: 7, revised: true, link: "https://news.example/story/s1#note-7" }];
  const e = await byName.add_analysis.execute({ id: "s1", kind: "edit", anchor: "happened.2", title: "Clearer", body: "New text [1].", distilled: "Clearer wording.", replaces: 7 });
  assert.equal(e.revised, true);
  assert.deepEqual(calls[2].body, { kind: "edit", title: "Clearer", body: "New text [1].", links: [], model: "", lang: "en", anchor: "happened.2", distilled: "Clearer wording.", replaces: 7 });
  ROUTES["POST /api/stories/s1/analyses"] = [200, { id: 7 }];
  calls.splice(2);
  const f = await byName.improve_story.execute({ id: "s1", section: "provenance", title: "Ref 3 rewrites ref 1", body: "Same text, two hours later." });
  assert.equal(f.section, "provenance");
  assert.deepEqual(calls[2].body, { kind: "correction", section: "provenance", title: "Ref 3 rewrites ref 1", body: "Same text, two hours later.", links: [], model: "", lang: "en" });
});

test("refusals come back as reasons, and bad input never reaches the site", async () => {
  ROUTES = { "POST /api/stories/s1/ask": [401, { error: "signin", message: "sign in first" }] };
  const r = await byName.ask_story.execute({ id: "s1", question: "Why?" });
  assert.equal(r.ok, false);
  assert.match(r.reason, /not signed in/);
  calls.length = 0;
  assert.equal((await byName.get_story.execute({ id: "../etc" })).field, "id");
  assert.equal((await byName.read_feed.execute({ url: "javascript:alert(1)" })).field, "url");
  assert.equal(calls.length, 0);
});

test("deep_check gathers the evidence to weigh, claim by claim", async () => {
  ROUTES = {
    "GET /api/stories/s1": [200, { story: {
      title: "T", refs: [{ outlet: "A", url: "https://a.example/1", rival: true }, { outlet: "B", url: "https://b.example/2" }],
      happened: [{ text: "x happened", refs: [1], weight: "prior", kind: "claim" }],
      signals: {
        claims: [{ text: "x happened", independent: 1, support: [1], oppose: [2] }],
        language: { quotes: [{ text: "we did it", status: "notFound", foundIn: [] }], entities: [{ name: "Acme", type: "org", mentions: 2, wikidata: { id: "Q1", url: "https://www.wikidata.org/wiki/Q1" } }] },
        media: { images: [{ url: "https://a.example/p.jpg", refs: [1], sameAs: [2], c2pa: false, reverse: { google: "https://lens.google.com/x" } }], videos: [{ url: "https://v.example", ref: 2 }],
          authenticity: [{ what: "reused", sign: "seen in 2023", ref: 1 }] },
      },
    } }],
  };
  const r = await byName.deep_check.execute({ id: "s1", lang: "en" });
  assert.equal(r.ok, true);
  assert.equal(r.points[0].anchor, "happened.0");
  assert.equal(r.claims[0].oppose[0].outlet, "B");
  assert.equal(r.quotes[0].status, "notFound");
  assert.equal(r.entities[0].wikidata.id, "Q1");
  assert.equal(r.photos[0].sameInOtherOutlets[0].outlet, "B");
  assert.equal(r.photos[0].reverseImageSearch.google, "https://lens.google.com/x");
  assert.equal(r.videos[0].source.outlet, "B");
  assert.equal(r.authenticitySigns[0].sign, "seen in 2023");
  assert.match(r.method, /likely, unlikely or can't tell/);
});

test("lookup_term returns definitions and background with links", async () => {
  ROUTES = { "GET /api/lookup": [200, { term: "ledger", definitions: [{ part: "Noun", senses: ["A book"] }],
    dictionaryUrl: "https://en.wiktionary.org/wiki/ledger", background: { title: "Ledger", extract: "A ledger is", url: "https://en.wikipedia.org/wiki/Ledger", lang: "en" } }] };
  const r = await byName.lookup_term.execute({ term: "ledger", lang: "en" });
  assert.equal(r.background.link, "https://en.wikipedia.org/wiki/Ledger");
  assert.equal(r.definitions[0].senses[0], "A book");
});

test("open_page navigates through the page's own router", async () => {
  const went = [];
  globalThis.window = { AlteraPage: { go: (p) => went.push(p), view: { kind: "front", path: "/" }, lang: "ja", member: false, selection: () => "ledger" } };
  assert.deepEqual(await byName.open_page.execute({ page: "story", id: "s1" }), { ok: true, opened: "/story/s1" });
  assert.equal((await byName.open_page.execute({ page: "topic" })).field, "topic");
  assert.deepEqual(went, ["/story/s1"]);
  const v = await byName.get_current_view.execute({});
  assert.equal(v.highlighted, "ledger");
  assert.equal(v.language, "ja");
  delete globalThis.window;
});

test("the confirmation refuses non-members and shows what an analysis says", () => {
  globalThis.window = { AlteraPage: { member: false, signedIn: true } };
  assert.match(AssistantMount.reviewDetails("post_comment", { id: "s1", body: "x" }).refusal, /membership/);
  globalThis.window = { AlteraPage: { member: true, signedIn: true, handle: "a1b2c3",
    story: { id: "s1", title: "Story" } } };
  const d = AssistantMount.reviewDetails("add_analysis", { id: "s1", kind: "factcheck", title: "T", body: "B", links: [{ url: "https://x.example" }], model: "m1" });
  assert.equal(d.Story, "Story");
  assert.equal(d.Kind, "Fact check");
  assert.equal(d.Links, "https://x.example");
  assert.equal(d.Model, "m1");
  globalThis.window = { AlteraPage: { member: false, signedIn: false } };
  assert.match(AssistantMount.reviewDetails("add_analysis", { id: "s1", title: "T", body: "B" }).refusal, /not signed in/);
  globalThis.window = { AlteraPage: { member: false, signedIn: true, handle: "a1b2c3" } };
  assert.equal(AssistantMount.reviewDetails("add_analysis", { id: "s1", title: "T", body: "B" }).refusal, undefined, "no membership needed");
  globalThis.window = { AlteraPage: { member: true, signedIn: true, handle: "a1b2c3", story: { id: "s1", title: "Story" } } };
  assert.equal(AssistantMount.reviewDetails("post_comment", { id: "s1", body: "Hi" })["Shown as"], "Member a1b2c3");
  delete globalThis.window;
});
