// The Agent Log's list of every run (static/js/12-agent-runs.js).
// Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Elem, Text } from "./dom.mjs";

const read = (p) => readFileSync(new URL("../" + p, import.meta.url), "utf8");
const words = JSON.parse(read("static/i18n/en.json"));
const T0 = Date.UTC(2026, 11, 31, 14, 57, 0);

const failed = { id: "run-0a", agent: "newsroom:skeptic", name: "insomnius", story: "spain", title: "Spain holds general election", at: T0, ms: 301000, result: "failed", reason: "timeout", why: "" };
const steps = [{ kind: "story", ok: true, at: T0 + 10, story: "spain" }, { kind: "read", ok: true, at: T0 + 900, sources: 5, notes: 1 },
  { kind: "model", ok: false, at: T0 + 300900, ms: 300000, model: "alibaba/qwen3.8-flash", sent: 48000, reason: "timeout" }];
const declined = { id: "run-0b", agent: "reviewer", name: "rejectus", story: "ukraine", title: "Ukraine", at: T0 - 60000, ms: 9000, result: "declined", reason: "", why: "It repeats the story." };

/** The Agent Log's part, with the bar's script as on the page. `answers` maps an address, or its start, to an answer. */
async function log({ runs = [failed, declined], more = false, admin = {}, detail = {}, hash = "", search = "", calls = [] } = {}) {
  const html = new Elem("html"), body = new Elem("body"), asked = [], copied = [], win = {};
  html.append(body);
  const document = { visibilityState: "visible", body, documentElement: html, addEventListener: () => {}, createElement: (x) => new Elem(x), createTextNode: (s) => new Text(s),
    getElementById: (id) => html.querySelector("#" + id), querySelector: (s) => html.querySelector(s), querySelectorAll: (s) => html.querySelectorAll(s) };
  const scope = {}, el = /^function el\([^]*?^}/m.exec(read("static/js/01-core.js"))[0];
  const t = (k, v) => Object.entries(v || {}).reduce((s, [a, b]) => s.split(`{${a}}`).join(b), words[k] ?? k);
  const store = { getItem: (k) => k.endsWith(":runs") ? JSON.stringify(calls) : null, setItem: () => {}, removeItem: () => {} };
  const link = (href, text) => { const a = new Elem("a"); a.setAttribute("href", href); a.append(text); return a; };
  const api = async (_, path) => {
    asked.push(path);
    if (path === "/api/agents/now") return { at: Date.now() / 1000, working: [], last: [] };
    const u = new URL(path, "http://x"), id = u.pathname.split("/")[3];
    if (id) { const r = [...runs, ...(detail.also || [])].find((x) => x.id === id); if (!r) throw new Error("no such run"); return { ...r, steps, ...detail[id] }; }
    const q = u.searchParams, xs = runs.filter((r) => (!q.get("result") || r.result === q.get("result")) && (!q.get("agent") || r.agent === q.get("agent")) && (!q.get("story") || r.story === q.get("story")) && (!q.get("before") || r.at < +q.get("before")));
    return { runs: q.get("steps") ? xs.map((r) => ({ ...r, steps })) : xs, more, admin: false, keptDays: 14, ...admin };
  };
  const has = { document, window: { addEventListener: (k, f) => { win[k] = f; }, dispatchEvent: () => {} }, S: { lang: "en", current: null }, t, Node: Object, localStorage: store, sessionStorage: store, CSS: { escape: (x) => x }, globalThis: scope,
    $: document.getElementById, nav: link, ext: link, ico: () => new Elem("svg"), date: () => "today", why: (e) => e.message, copy: async (x, status, done) => { copied.push(x); status.textContent = done; },
    storyIdHere: () => "", chatStore: () => null, shownChatId: () => "", location: { pathname: "/agent-log", hash, search, origin: "https://news.example" }, api, setInterval: () => 0, setTimeout: (f, ms) => ms ? 0 : setTimeout(f, 0), clearTimeout: () => {} };
  new Function(...Object.keys(has), [el, read("static/js/09-agent-pill.js"), read("static/js/12-agent-runs.js")].join("\n"))(...Object.values(has));
  scope.ANAgentPill.mount();
  const box = scope.ANAgentRuns.section(["skeptic"]);
  body.append(box);
  const settle = async () => { for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0)); };
  await settle();
  const press = async (label) => { await box.querySelectorAll("button").find((b) => b.textContent === label).on.click(); await settle(); };
  const open = async (id) => { const n = document.getElementById(id); n.open = true; n.on.toggle(); await settle(); return n; };
  return { box, asked, copied, press, open, settle, scope, rows: () => box.querySelectorAll(".run-card") };
}

test("every run shows who, when, how it ended and why, the newest first", async () => {
  const p = await log();
  assert.deepEqual(p.rows().map((r) => r.id), ["run-0a", "run-0b"]);
  assert.match(p.rows()[0].textContent, /insomnius · skepticThe model took too long to answer\.Spain holds general electionFailed.*57:00.*5m 1s/);
  assert.match(p.rows()[1].textContent, /rejectusKept a note beside the story/);
  assert.doesNotMatch(p.box.textContent, /null|undefined|\{/);
});

test("a run opens into its steps, each with its time to the second", async () => {
  const p = await log();
  const n = await p.open("run-0a");
  assert.equal(p.asked.pop(), "/api/agent-runs/run-0a");
  assert.match(n.querySelector(".run-steps").textContent, /57:00.*Took up the story.*57:00.*Read the story\. Sources: 5, open notes: 1.*02:00.*Asked the model alibaba\/qwen3\.8-flash 5m 0sThe model took too long to answer\./);
  assert.equal(n.querySelectorAll("li.bad").length, 1);
  assert.equal(n.querySelector("pre"), null, "what went to the model is not a reader's to see");
  await p.press("Copy as JSON");
  assert.deepEqual(JSON.parse(p.copied[0]).steps, steps);
  await p.press("Copy the link");
  assert.equal(p.copied[1], "https://news.example/agent-log#run-0a");
});

test("an answer that couldn't be used says why at once, in the list and in its step", async () => {
  const cut = { ...failed, reason: "length", why: "the note has no title or no text" }, bad = { ...failed, id: "run-0e", at: T0 - 1000, reason: "check", why: "the story has no block dek.9" };
  const p = await log({ runs: [cut, bad], detail: {
    "run-0a": { steps: [{ kind: "check", ok: false, at: T0, reason: "length", why: "the note has no title or no text", again: true }] },
    "run-0e": { steps: [{ kind: "check", ok: false, at: T0, why: "the story has no block dek.9" }, { kind: "check", ok: false, at: T0, reason: "empty" }] } } });
  assert.match(p.rows()[0].textContent, /skepticThe model's answer was cut off at its length limit, so it couldn't be used\.Spain/);
  assert.match(p.rows()[1].textContent, /skepticThe answer couldn't be used: the story has no block dek\.9Spain/);
  assert.match((await p.open("run-0a")).querySelector(".run-steps").textContent, /The model's answer was cut off at its length limit, so it couldn't be used\.the note has no title or no textIt asked again\./);
  assert.match((await p.open("run-0e")).querySelector(".run-steps").textContent, /The answer couldn't be used: the story has no block dek\.9.*The model sent back an empty answer\./);
});

test("an administrator gets the prompt, the answer, the raw error, and the way to Grafana", async () => {
  const p = await log({ admin: { admin: true, grafana: "http://grafana.home/d/agent-news-agents/agent-news" },
    detail: { "run-0a": { error: "llm 524: gateway", steps: [{ kind: "model", ok: false, at: T0, ms: 1000, model: "m", reason: "timeout", system: "Be brief.", prompt: "The story", answer: "", error: "llm 524" }] } } });
  const n = await p.open("run-0a");
  assert.match(n.textContent, /llm 524: gateway.*The model's instructionsBe brief\..*What the model was sentThe story/);
  const g = n.querySelectorAll("a").find((a) => a.textContent === "Open in Grafana").attrs.href;
  assert.equal(g, `http://grafana.home/d/agent-news-agents/agent-news?var-run=run-0a&from=${T0 - 60000}&to=${T0 + 361000}`);
});

test("an address names a run: it is opened, also when it is older than the list", async () => {
  const old = { ...failed, id: "run-0c", at: T0 - 86400000, title: "Old one" };
  const p = await log({ hash: "#run-0c", detail: { also: [old] } });
  await p.settle();
  const [first] = p.rows();
  assert.deepEqual([first.id, first.seen, first.open], ["run-0c", true, true]);
  const gone = await log({ hash: "#run-0d" });
  assert.match(gone.box.textContent, /That run is no longer here\. Runs are kept for 14 days\./);
});

test("only what failed, only one story, and the reader's own calls between the site's runs", async () => {
  const call = { v: 1, id: "rabc-1", q: "Summarise it", story: null, at: T0 - 30000, ms: 17000, state: "done", error: "", agents: [{ a: "agent_desk", kind: "site", by: -1, state: "done", at: T0, ms: 1, now: "", did: [] }], models: [], notes: [], steps: [] };
  const p = await log({ calls: [call] });
  assert.match(p.rows()[1].textContent, /knowitallus worked on this.*Summarise it/);
  assert.equal(p.rows().length, 3);
  await p.press("Failed");
  assert.deepEqual(p.rows().map((r) => r.id), ["run-0a"]);
  await p.press("Asked by you");
  assert.equal(p.rows().length, 1);
  await p.press("All");
  await p.press("Copy the runs shown as JSON");
  assert.deepEqual(JSON.parse(p.copied.pop()).map((r) => r.id), ["run-0a", "rabc-1", "run-0b"]);
  const s = await log({ search: "?story=ukraine" });
  assert.deepEqual(s.rows().map((r) => r.id), ["run-0b"]);
  assert.ok(s.asked.some((x) => x.includes("story=ukraine")));
});

test("every reason, step and result the server can send has words", () => {
  const rs = read("src/editorial/runs.rs");
  const codes = [.../^pub fn reason\([^]*?^}/m.exec(rs)[0].matchAll(/^ +"(\w+)"$/gm)].map((m) => m[1]);
  const all = ["newsroom", "review", "repair", "builds", "edition"].map((f) => read(`src/editorial/${f}.rs`)).join("\n");
  codes.push(...[...all.matchAll(/because\("(\w+)"/g)].map((m) => m[1]));
  assert.ok(codes.length >= 12, codes.join());
  for (const c of codes) assert.ok(words["run.e." + c], c + " has no words");
  const page = read("static/js/12-agent-runs.js");
  for (const [, k] of (all + rs + read("src/llm/mod.rs")).matchAll(/(?:runs::|run\.|o\.)step\("(\w+)"/g)) assert.ok(page.includes(`case "${k}"`), k + " is not told on the page");
  for (const r of ["note", "nothing", "merged", "declined", "story", "done"]) assert.ok(words["run.r." + r]);
});
