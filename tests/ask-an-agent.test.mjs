// Asking one agent by name with "@" in the assistant's chat
// (static/js/13-ask-an-agent.js). Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { Elem, Text } from "./dom.mjs";

const read = (p) => readFileSync(new URL("../" + p, import.meta.url), "utf8");
const words = JSON.parse(read("static/i18n/en.json"));
const NEWSROOM = [{ name: "skeptic", module: "newsroom:skeptic" }, { name: "fact-checker", module: "newsroom:fact-checker" }];

/** The chat's box, with page-side-agent's own menu beside it, and the site behind `api`. */
function page({ story = "s1", ask = NEWSROOM, answer, refuse } = {}) {
  const html = new Elem("html"), input = new Elem("textarea"), menu = new Elem("div"), msgs = new Elem("div"), on = {}, calls = [];
  input.setAttribute("id", "ns-input"); menu.setAttribute("id", "ns-mention-menu"); msgs.setAttribute("id", "ns-msgs"); menu.hidden = true;
  Object.assign(input, { value: "", focus() {}, setSelectionRange(a) { this.selectionStart = a; }, dispatchEvent: (e) => on[e.type]?.forEach((f) => f({ target: input })), removeAttribute(k) { delete this.attrs[k]; } });
  if (story) { const s = new Elem("main"); s.setAttribute("id", "story"); html.append(s); }
  html.append(input, menu, msgs);
  const document = { activeElement: input, createElement: (x) => new Elem(x), createTextNode: (s) => new Text(s), getElementById: (id) => html.querySelector("#" + id),
    querySelectorAll: (s) => html.querySelectorAll(s), addEventListener: (k, f) => { (on[k] ||= []).push(f); } };
  const scope = {}, t = (k, v) => { assert.ok(k in words, k + " has no words"); return Object.entries(v || {}).reduce((s, [a, b]) => s.split(`{${a}}`).join(b), words[k]); };
  const api = async (method, path, body) => {
    calls.push([method, path, body]);
    if (path === "/api/agents") return { ask };
    if (method === "POST") { if (refuse) throw refuse; return { job: "j-1" }; }
    return { status: "done", ask: answer };
  };
  const has = { document, t, api, globalThis: scope, Node: Object, S: { lang: "en", current: story ? { id: story } : null }, $: document.getElementById, turnActive: () => false, isAnswer: () => true, why: (e) => e.message,
    ANAgentPill: { face: (f) => { const i = new Elem("img"); i.setAttribute("data-face", f); return i; } }, location: { host: "news.test", origin: "https://news.test" }, followJob: (x) => calls.push(["card", x]), stepName: String,
    nav: (href, text) => { const a = new Elem("a"); a.setAttribute("href", href); a.append(text); return a; }, Event: class { constructor(type) { this.type = type; } }, setTimeout: (f) => setTimeout(f, 0) };
  const el = /^function el\([^]*?^}/m.exec(read("static/js/01-core.js"))[0];
  new Function(...Object.keys(has), el + "\n" + read("static/js/13-ask-an-agent.js"))(...Object.values(has));
  const settle = () => new Promise((r) => setTimeout(r, 0));
  const type = async (s) => { input.value = s; input.selectionStart = s.length; input.dispatchEvent({ type: "input" }); await settle(); };
  const key = (k) => { const e = { key: k, target: input, stopped: false, preventDefault() {}, stopImmediatePropagation() { this.stopped = true; } }; on.keydown.forEach((f) => f(e)); return e; };
  const shown = () => menu.hidden ? [] : menu.children.map((o) => o.dataset.handle);
  return { at: scope.ANAskAgent, input, menu, msgs, calls, type, key, shown, settle };
}
/** page-side-agent's engine, as far as a turn needs it. */
function engine() {
  const network = new (class { findFrontMan() { return "agent_desk"; } })(), steps = [];
  let n = 0;
  return { network, steps, top: { network }, history: [], trace: { start: (kind, f) => { steps.push([kind, f.agent || f.tool || ""]); return "e" + ++n; }, end() {}, fail(id, e) { steps.push(["failed", e.message]); } } };
}

test("a message names agents anywhere in it, and an address names nobody", () => {
  const { at } = page();
  assert.deepEqual([at.named("@contrarius argue against it")].map((q) => [q.who.map((a) => a.module), q.text]), [[["skeptic"], "argue against it"]]);
  assert.deepEqual(at.named("Ask @Pedantus, please").who.map((a) => a.name), ["pedantus"]);
  assert.equal(at.named("write to me@contrarius.example or @lingo-bridge"), null);
  assert.equal(at.named("@contrariusly"), null);
});

test("the newsroom's agents answer to their own names, once the site has said who works there", async () => {
  const p = page();
  await p.type("@");
  assert.deepEqual(p.shown(), ["knowitallus", "contrarius", "nuancius", "pedantus", "polyglottus", "insomnius", "rejectus", "lastminutus", "skeptic", "fact-checker"]);
  assert.equal(p.at.named("@fact-checker who said so?").who[0].module, "newsroom:fact-checker");
  const none = page({ ask: [] });
  await none.type("@");
  assert.ok(!none.shown().includes("insomnius"), "nobody works there: insomnius can't be asked");
});

test("the menu follows the words, is worked with the keys, and writes the name", async () => {
  const p = page();
  await p.type("what does @");
  assert.equal(p.key("ArrowDown").stopped, true);
  assert.equal(p.menu.children[1].getAttribute("aria-selected"), "true");
  assert.equal(p.key("Enter").stopped, true, "Enter picks, and doesn't send");
  assert.equal(p.input.value, "what does @contrarius ");
  assert.deepEqual(p.shown(), []);
  assert.equal(p.key("Enter").stopped, false, "with the menu shut Enter sends");
  await p.type("mail me@con");
  assert.deepEqual(p.shown(), []);
});

test("partner sites stay in the menu, this site's own entry doesn't", async () => {
  const p = page();
  const site = (h, label) => { const o = new Elem("button"), l = new Elem("span"); o.className = "ns-mention-item"; o.setAttribute("data-handle", h); l.className = "ns-mention-label"; l.append(label); o.append(l); return o; };
  p.menu.replaceChildren(site("agent-news-assistant", "Agent News"), site("lingo-bridge", "Lingo Bridge"));
  p.menu.hidden = false;
  await p.type("@");
  assert.equal(p.shown().pop(), "lingo-bridge");
  assert.ok(!p.shown().includes("agent-news-assistant"));
  const manifest = JSON.parse(read("static/agent/agent-manifest.json"));
  const brand = manifest.brand?.name || manifest.brand || manifest.name;
  assert.equal(String(brand).toLowerCase().replace(/[^a-z0-9]+/g, "-"), "agent-news-assistant", "the name that the menu leaves out is this site's");
});

test("one agent of the chat takes the turn itself, and the front desk is back after it", async () => {
  const p = page(), e = engine();
  let front, note, text;
  const run = async (x) => { front = e.network.findFrontMan(); note = p.at.note(); text = x; return { text: "ok" }; };
  await p.at.ask(e, run, p.at.named("@contrarius argue against it"), {});
  assert.deepEqual([front, text], ["skeptic", "argue against it"]);
  assert.match(note, /@contrarius, and talks to you directly/);
  assert.equal(e.network.findFrontMan(), "agent_desk");
  assert.equal(p.at.note(), "");
  await assert.rejects(p.at.ask(e, async () => { throw new Error("lost"); }, p.at.named("@nuancius check it"), {}));
  assert.equal(e.network.findFrontMan(), "agent_desk", "after a failure too");
});

test("several agents of the chat go through the desk, which asks each", async () => {
  const p = page(), e = engine();
  let front, note;
  await p.at.ask(e, async () => { front = e.network.findFrontMan(); note = p.at.note(); return { text: "ok" }; }, p.at.named("@contrarius @nuancius is it solid?"), {});
  assert.equal(front, "agent_desk");
  assert.match(note, /@contrarius \(your tool skeptic\), @nuancius \(your tool fact_checker\)/);
});

test("an agent of the site gets the request and the story, and its answer comes back with its links", async () => {
  const p = page({ answer: { answer: "One outlet has it [1, 9].", links: [{ mark: "1", title: "Outlet [A]", url: "https://example.org/1" }], note: { title: "Cost", published: false }, run: "run-1" } }), e = engine();
  const r = await p.at.ask(e, () => assert.fail("no turn on the reader's model"), p.at.named("@insomnius look into the cost"), {});
  assert.deepEqual(p.calls.find((c) => c[0] === "POST"), ["POST", "/api/agents/insomnius/ask", { request: "look into the cost", story: "s1", lang: "en" }]);
  assert.equal(r.text, "**Cost**\n\nOne outlet has it ([Outlet A](https://example.org/1)).");
  assert.deepEqual(e.history.map((m) => m.role), ["user", "assistant"]);
  const m = new Elem("div"); m.className = "ns-msg bot"; p.msgs.append(m);
  p.at.turned(); await p.settle();
  assert.equal(p.msgs.children[1].textContent, words["at.draft"] + " " + words["run.steps"]);
  assert.equal(p.msgs.querySelector("a").attrs.href, "/agent-log#run-1");
});

test("a link that isn't one of the web is never made", () => {
  const { at } = page();
  assert.equal(at.told({ answer: "See [1].", links: [{ mark: "1", title: "x", url: "javascript:alert(1)" }] }, "rejectus"), "See.");
});

test("what is missing is said in the reader's words", async () => {
  const ask = (p, text) => p.at.ask(engine(), () => assert.fail("no turn"), p.at.named(text), {});
  assert.equal((await ask(page(), "@pedantus")).text, words["at.what"].replace("{name}", "pedantus"));
  assert.equal((await ask(page(), "@insomnius @contrarius look")).text, words["at.alone"].replace("{name}", "insomnius"));
  await assert.rejects(ask(page({ story: "" }), "@insomnius look into it"), { message: words["at.needStory"].replace("{name}", "insomnius") });
  await assert.rejects(ask(page({ refuse: { code: "nolink" } }), "@lastminutus weigh this"), { message: words["at.needLink"].replace("{name}", "lastminutus") });
});

test("every language has the words, with the same blanks", () => {
  const blanks = (s) => (s.match(/\{\w+\}/g) || []).sort().join();
  const mine = Object.keys(words).filter((k) => k.startsWith("at."));
  assert.ok(mine.length > 10);
  for (const f of readdirSync(new URL("../static/i18n", import.meta.url))) {
    const w = JSON.parse(read("static/i18n/" + f));
    for (const k of mine) assert.equal(blanks(w[k] ?? "missing {x}"), blanks(words[k]), `${f} ${k}`);
  }
});
