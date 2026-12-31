// Agents at work: the bar, and the card of what the agents did for a question
// (static/js/09-agent-pill.js). Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { AgentRun } from "../static/agent/agent-run.js";

const read = (p) => readFileSync(new URL("../" + p, import.meta.url), "utf8");
const words = JSON.parse(read("static/i18n/en.json"));

// A small DOM. As in a browser, append() and replaceChildren() write anything that is not a
// node as text, null included: that is how the bar once came to read "insomnius nullnull".
class Text { constructor(s) { this.textContent = String(s); } remove() { this.parentElement?.drop(this); } }
class Elem {
  constructor(tag) { this.tag = tag; this.kids = []; this.attrs = {}; this.on = {}; this.parentElement = null; this.hidden = false; }
  get dataset() {
    const key = (k) => "data-" + k.replace(/[A-Z]/g, (c) => "-" + c.toLowerCase());
    return new Proxy(this.attrs, { get: (a, k) => a[key(k)], set: (a, k, v) => { a[key(k)] = String(v); return true; } });
  }
  get classList() {
    const all = () => new Set(this.className.split(" ").filter(Boolean));
    const put = (c, on) => { const s = all(); if (on) s.add(c); else s.delete(c); this.className = [...s].join(" "); };
    return { contains: (c) => all().has(c), add: (c) => put(c, true), remove: (c) => put(c, false), toggle: put };
  }
  get className() { return this.attrs.class || ""; }
  set className(v) { this.attrs.class = v; }
  get id() { return this.attrs.id || ""; }
  setAttribute(k, v) { this.attrs[k] = String(v); if (k === "hidden") this.hidden = true; }
  getAttribute(k) { return this.attrs[k] ?? null; }
  addEventListener(k, f) { this.on[k] = f; }
  drop(x) { this.kids = this.kids.filter((k) => k !== x); x.parentElement = null; }
  put(at, xs) { for (const x of xs) { const n = x instanceof Elem || x instanceof Text ? x : new Text(x); n.remove(); n.parentElement = this; this.kids.splice(at++, 0, n); } }
  append(...xs) { for (const x of xs) this.put(this.kids.length, [x]); }
  after(...xs) { this.parentElement.put(this.parentElement.kids.indexOf(this) + 1, xs); }
  remove() { this.parentElement?.drop(this); }
  replaceChildren(...xs) { for (const k of [...this.kids]) this.drop(k); this.append(...xs); }
  get firstChild() { return this.kids[0] || null; }
  get nextElementSibling() { const s = this.parentElement.kids; return s[s.indexOf(this) + 1] || null; }
  get isConnected() { let n = this; while (n.parentElement) n = n.parentElement; return n.tag === "html"; }
  get all() { return this.kids.filter((k) => k instanceof Elem).flatMap((k) => [k, ...k.all]); }
  cloneNode() { const c = new Elem(this.tag); Object.assign(c.attrs, this.attrs); c.append(...this.kids.map((k) => k instanceof Elem ? k.cloneNode() : new Text(k.textContent))); return c; }
  is(one) {
    return (one.match(/^[a-z]+/i) || [this.tag])[0] === this.tag && [...one.matchAll(/([.#])([\w-]+)|\[([\w-]+)(?:="([^"]*)")?\]/g)]
      .every(([, k, name, attr, v]) => k === "." ? this.classList.contains(name) : k === "#" ? this.id === name : v === undefined ? attr in this.attrs : this.attrs[attr] === v);
  }
  /** Descendants only, and ">" as a space: enough for this file's selectors. */
  querySelectorAll(sel) {
    return this.all.filter((n) => sel.split(",").some((s) => {
      const parts = s.replace(/>/g, " ").trim().split(/\s+/);
      if (!n.is(parts.pop())) return false;
      for (let up = n.parentElement; parts.length; up = up.parentElement) { if (!up) return false; if (up.is(parts[parts.length - 1])) parts.pop(); }
      return true;
    }));
  }
  querySelector(sel) { return this.querySelectorAll(sel)[0] || null; }
  set textContent(s) { this.replaceChildren(new Text(s)); }
  get textContent() { return this.kids.map((c) => c.textContent).join(""); }
}
const store = (m = new Map()) => ({ m, getItem: (k) => m.has(k) ? m.get(k) : null, setItem: (k, v) => m.set(k, String(v)), removeItem: (k) => m.delete(k) });

/** The page with the bar on it. `local` and `session` are the browser's storage: the same ones again are a reload. */
async function page({ now = {}, chat = { id: "c1" }, local = store(), session = store() } = {}) {
  const html = new Elem("html"), body = new Elem("body"), win = {}, timers = [];
  html.append(body);
  const document = { visibilityState: "visible", body, documentElement: html, addEventListener: () => {}, createElement: (x) => new Elem(x), createTextNode: (s) => new Text(s),
    getElementById: (id) => html.querySelector("#" + id), querySelector: (s) => html.querySelector(s), querySelectorAll: (s) => html.querySelectorAll(s) };
  const window = { addEventListener: (k, f) => { win[k] = f; }, dispatchEvent: (e) => win[e.type]?.(e) };
  const presence = { at: Math.floor(Date.now() / 1000), working: [], last: [], ...now };
  const S = { lang: "en", current: { id: "s1", title: "The story" } }, scope = {};
  const el = /^function el\([^]*?^}/m.exec(read("static/js/01-core.js"))[0];
  const t = (k, v) => { assert.ok(k in words, k + " has no words"); return Object.entries(v || {}).reduce((s, [a, b]) => s.split(`{${a}}`).join(b), words[k]); };
  const has = { document, window, S, t, Node: Object, localStorage: local, sessionStorage: session, CSS: { escape: (x) => x }, globalThis: scope,
    $: document.getElementById, nav: (href, text) => { const a = new Elem("a"); a.setAttribute("href", href); a.append(text); return a; }, ico: () => new Elem("svg"), date: () => "today",
    storyIdHere: () => "s1", chatStore: () => ({}), shownChatId: () => chat.id, location: { pathname: "/story/s1" }, api: async (m, path) => path === "/api/agents/now" ? presence : { changes: [{ analysis: 7, kind: "merged", detail: "It adds a source." }] },
    setInterval: (f) => timers.push(f), setTimeout: (f) => { timers.push(f); return timers.length; }, clearTimeout: (i) => { if (i) timers[i - 1] = () => {}; } };
  new Function(...Object.keys(has), el + "\n" + read("static/js/09-agent-pill.js"))(...Object.values(has));
  const api = scope.ANAgentPill;
  api.mount();
  const settle = async () => { await new Promise((r) => setTimeout(r, 0)); api.draw(); };
  await settle();
  // The assistant's own chat, as page-side-agent draws it.
  const panel = new Elem("aside"), pane = new Elem("section"), head = new Elem("header"), msgs = new Elem("div");
  panel.className = "psa-panel"; pane.className = "psa-chat-pane"; head.className = "psa-head"; msgs.setAttribute("id", "ns-msgs");
  pane.append(head, msgs); panel.append(pane); body.append(panel);
  const say = (role, text) => { const b = new Elem("div"); b.className = "ns-msg " + role; b.append(text); msgs.append(b); return b; };
  let hear, n = 0;
  api.follow({ trace: { addEventListener: (_, f) => { hear = f; } } }, AgentRun);
  const send = (detail) => hear({ detail: { wall: Date.now(), ...detail } });
  const start = (kind, parent, f) => { const id = "e" + ++n; send({ phase: "start", kind, id, parent, ...f }); return id; };
  const end = (id, kind, f) => send({ phase: "end", kind, id, status: "ok", ...f });
  const q = (sel) => html.querySelector(sel);
  return { api, body, head, msgs, presence, window, local, session, timers, settle, say, start, end, q, text: (sel) => q(sel)?.textContent, bar: () => q(".agent-pill-btn").textContent,
    faces: () => html.querySelectorAll(".agent-pill-btn img").map((i) => /agent-(\w+)-/.exec(i.attrs.src)[1]) };
}
/** A question that the desk answers with the skeptic's help, up to the point where both work. */
function both(p, question = "Is it true?") {
  p.say("user", question);
  const run = p.start("run", null, { input: question }), desk = p.start("agent", run, { agent: "agent_desk" });
  const ask = p.start("tool", desk, { tool: "skeptic", toolKind: "agent" }), skeptic = p.start("agent", ask, { agent: "skeptic" });
  return { run, desk, ask, skeptic };
}

test("nobody at work: the bar says so, with nothing else beside it", async () => {
  const p = await page();
  assert.equal(p.bar(), "No agent at work");
});

test("a page just loaded shows who of the site's agents works, and on which story", async () => {
  const at = Math.floor(Date.now() / 1000);
  const p = await page({ now: { at, working: [{ agent: "newsroom:skeptic", story: "s1", title: "The story", since: at - 9 }, { agent: "reviewer", story: "s2", title: "Other", since: at }] } });
  assert.match(p.bar(), /^2 agents at work\d+s$/);
  assert.deepEqual(p.faces(), ["insomnius", "rejectus"]);
  p.q(".agent-pill-btn").on.click();
  assert.match(p.text(".agent-pill-pop"), /insomnius · skeptic.*The story.*rejectus.*Other/);
  assert.doesNotMatch(p.bar() + p.text(".agent-pill-pop"), /null|undefined/);
  p.presence.working = [];
  await p.api.look();
  assert.equal(p.bar(), "No agent at work", "and it follows them live");
});

test("every agent of a call shows while it works, each with its own face", async () => {
  const p = await page();
  const { skeptic, desk, run } = both(p);
  p.api.draw();
  assert.match(p.bar(), /^2 agents at work/);
  assert.deepEqual(p.faces(), ["delegatus", "contrarius"]);
  p.end(skeptic, "agent");
  p.api.draw();
  assert.deepEqual(p.faces(), ["delegatus"]);
  p.end(desk, "agent"); p.end(run, "run");
  p.api.draw();
  assert.equal(p.bar(), "No agent at work");
});

test("the bar moves into the open assistant, and back when it closes", async () => {
  const p = await page();
  p.body.classList.add("an-assistant-open");
  p.api.place();
  assert.equal(p.head.nextElementSibling.id, "agentPill");
  assert.equal(p.bar(), "No agent at work");
  const x = both(p);
  p.api.draw();
  assert.match(p.bar(), /^2 agents at work/);
  p.end(x.skeptic, "agent"); p.end(x.desk, "agent"); p.end(x.run, "run");
  p.api.draw();
  assert.equal(p.bar(), "2 agents worked on this", "who worked on the last question of this chat");
  p.body.classList.remove("an-assistant-open");
  p.api.place();
  assert.equal(p.q("#agentPill").parentElement, p.body);
  assert.equal(p.bar(), "No agent at work");
});

test("the card under a question tells who took part, what each did, and what failed", async () => {
  const p = await page();
  const { skeptic, desk, run } = both(p);
  const src = p.start("tool", skeptic, { tool: "mcp_get_sources", toolKind: "MCP" });
  p.api.draw();
  assert.equal(p.msgs.kids[1].className, "run-card", "right under the question");
  assert.match(p.text(".run-card"), /2 agents are taking part.*contrarius.*Now: read the sources' own text/);
  p.end(src, "tool", { tool: "mcp_get_sources", status: "error", error: "timed out" });
  p.end(skeptic, "agent"); p.end(desk, "agent"); p.end(run, "run");
  p.api.draw();
  assert.match(p.text(".run-card"), /2 agents worked on this.*Failed: 1.*asked by delegatus.*read the sources' own text · failed: 1 \(timed out\)/);
});

test("a call with one agent says that no other ran", async () => {
  const p = await page();
  p.say("user", "Hello");
  const run = p.start("run", null, {}), desk = p.start("agent", run, { agent: "agent_desk" });
  p.end(desk, "agent"); p.end(run, "run");
  p.api.draw();
  assert.match(p.text(".run-card"), /^delegatus worked on this.*Only delegatus worked on this\. It asked no other agent\./);
  assert.doesNotMatch(p.text(".run-card"), /contrarius|nuancius/);
});

test("after a reload the chat has its cards again, and a call the reload stopped says so", async () => {
  const a = await page();
  const one = both(a, "First?");
  for (const k of ["skeptic", "desk"]) a.end(one[k], "agent");
  a.end(one.run, "run");
  const two = both(a, "Second?");
  // The browser stops its requests as the page goes, which reads as a provider that can't be reached.
  a.window.dispatchEvent({ type: "beforeunload" });
  a.end(two.desk, "agent", { status: "error", error: "Failed to fetch" }); a.end(two.run, "run", { status: "error", error: "Failed to fetch" });
  const b = await page({ local: a.local, session: a.session });
  b.say("user", "First?"); b.say("bot", "Yes."); b.say("user", "Second?");
  b.api.draw();
  assert.equal(b.bar(), "No agent at work", "nobody is shown at work on a call that ended with the page");
  assert.match(b.msgs.kids[1].textContent, /2 agents worked on this/);
  assert.match(b.msgs.kids[4].textContent, /Stopped.*cut off/);
});

test("the same question in another story's chat gets no card from this one", async () => {
  const a = await page();
  const x = both(a, "Summarise it");
  a.end(x.skeptic, "agent"); a.end(x.desk, "agent"); a.end(x.run, "run");
  const b = await page({ local: a.local, chat: { id: "c2" } });
  b.say("user", "Summarise it");
  b.api.draw();
  assert.equal(b.msgs.kids.length, 1);
});

test("another tab's call shows as running here", async () => {
  const a = await page();
  both(a);
  for (const f of [...a.timers]) f();
  const b = await page({ local: a.local });
  assert.match(b.bar(), /^2 agents at work/);
});

test("a failed question asked again gets a card of its own", async () => {
  const p = await page();
  const x = p.say("user", "Why?");
  let run = p.start("run", null, {});
  p.end(p.start("agent", run, { agent: "agent_desk" }), "agent", { status: "error", error: "HTTP 401" });
  p.end(run, "run", { status: "error", error: "HTTP 401" });
  p.api.draw();
  assert.match(p.text(".run-card"), /Failed.*HTTP 401It stopped before the answer\.$/);
  x.remove();
  p.say("user", "Why?");
  p.api.draw();
  run = p.start("run", null, {});
  p.start("agent", run, { agent: "agent_desk" });
  p.api.draw();
  assert.equal(p.msgs.querySelectorAll(".run-card").length, 1);
  assert.match(p.text(".run-card"), /is working on this/);
});

test("a note published in a call: the card tells what the reviewing agent decided", async () => {
  const p = await page();
  both(p);
  p.window.dispatchEvent({ type: "agent-news:analysis", detail: { story: "s1", id: 7 } });
  p.api.draw();
  assert.match(p.text(".run-card"), /rejectus.*Is reading the note/);
  await p.api.look();
  await p.settle();
  assert.match(p.text(".run-card"), /Put your note into the story\. It adds a source\./);
});

test("clearing the assistant's chats clears the calls too", async () => {
  const p = await page();
  const { skeptic, desk, run } = both(p);
  p.end(skeptic, "agent"); p.end(desk, "agent"); p.end(run, "run");
  assert.equal(JSON.parse(p.local.getItem("nsweb-chat:agent_news:runs")).length, 1);
  p.local.removeItem("nsweb-chat:agent_news:runs");
  for (const f of [...p.timers]) f();
  assert.equal(p.local.getItem("nsweb-chat:agent_news:runs"), null);
  assert.equal(p.q(".run-card"), null);
});

test("every tool the agents can call has words, in every language", async () => {
  const { TOOL_KEY, HIDDEN } = (await page()).api;
  const net = JSON.parse(read("static/agent/agent_news.network.json"));
  const tools = net.tools.flatMap((a) => a.tools || []).filter((x) => x.only).flatMap((x) => x.only.map((n) => "mcp_" + n));
  assert.ok(tools.length > 10);
  tools.push(...[...read("static/agent/site-actions.js").matchAll(/^ {8}name: "(\w+)"/gm)].map((m) => "website_" + m[1]));
  for (const x of tools) assert.ok(TOOL_KEY[x] || HIDDEN.includes(x), x + " has no words");
  for (const lang of ["de", "es", "fr", "ja", "pt", "ru", "zh"]) {
    const d = JSON.parse(read(`static/i18n/${lang}.json`));
    for (const k of Object.keys(words).filter((x) => /^(run|pill)\./.test(x))) {
      assert.ok(d[k], lang + " has no " + k);
      assert.deepEqual(d[k].match(/\{\w+\}/g)?.sort(), words[k].match(/\{\w+\}/g)?.sort(), lang + " " + k);
    }
  }
});
