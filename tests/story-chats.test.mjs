// Each story has its own chat: a story never discussed opens a new one, whatever chat was open.
// Run with: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ChatHistoryStore } from "../node_modules/page-side-agent/src/history.js";

const file = (n) => readFileSync(new URL("../static/js/" + n, import.meta.url), "utf8");
const boot = file("08-assistant-boot.js");
const cut = (a, b) => boot.slice(boot.indexOf(a), boot.indexOf(b));
const code = cut("const CHAT_PAGES", "const SENT_NOTES") + file("10-failed-replies.js") + file("11-story-chats.js");

/** The page and the panel, as small as the code needs: `drawn` is the chat in the panel. */
function site({ path = "/story/s1", chats = null, pages = {}, log = [] } = {}) {
  const data = { "nsweb:chatPages": JSON.stringify(pages), "nsweb-chat:agent_news": JSON.stringify({ log }) };
  if (chats) data["nsweb:chats"] = JSON.stringify(chats);
  const hide = (value) => ({ value, enumerable: false });
  const localStorage = Object.defineProperties(data, { getItem: hide((k) => data[k] ?? null), setItem: hide((k, v) => { data[k] = v; }) });
  const env = { location: { pathname: path }, turn: false, open: true, drawn: null, story: path.startsWith("/story/") ? path.slice(7) : "", on: {} };
  const history = new ChatHistoryStore("nsweb", localStorage);
  const app = { dataset: {}, addEventListener: (k, f) => { env.on[k] = f; }, dispatchEvent: (e) => { env.drawn = e.detail.chat; env.on[e.type]?.(e); } };
  const pa = { engine: {}, dataset: {}, addEventListener() {}, panel: { history, root: { dataset: {} }, q: () => app } };
  const nodes = [];
  const msgs = { append: (n) => { nodes.push(n); n.isConnected = true; }, querySelectorAll: () => [] };
  const $ = (id) => ({ pageAgent: pa, "ns-msgs": msgs, story: env.story ? { dataset: { id: env.story } } : null })[id] || null;
  const document = { title: "", querySelector: (q) => (/turn-active/.test(q) ? env.turn : null) };
  const run = new Function("localStorage", "location", "document", "$", "S", "env", "CustomEvent", `
    const t = (k) => k, clipText = (s, n) => String(s).slice(0, n), storyIdHere = () => env.story, askBtnBusy = () => {}, assistantOpen = () => env.open,
      assistantPanel = () => null, drawPageStarters = () => {}, refreshPubRows = () => {};
    ${code}
    return { followPage, ensureStoryChat, watchStoryChats, storyInPath, drawnAs, addJobCard, carry: () => { carryChat = true; }, pages: chatPages };`)(
    localStorage, env.location, document, $, { lang: "en", current: { title: "A story" } }, env, class { constructor(type, o) { this.type = type; this.detail = o.detail; } });
  const go = (p) => { env.location.pathname = p; env.story = p.startsWith("/story/") ? p.slice(7) : ""; run.followPage(); };
  return { ...run, env, pa, history, nodes, go, start: () => { run.watchStoryChats(pa); run.ensureStoryChat(pa); } };
}
const turn = (q) => [{ role: "user", text: q, at: 1 }, { role: "assistant", text: "Answer", at: 1 }];
const logged = (q, page) => [{ role: "user", text: q, at: 1, page, state: "done" }, { role: "bot", text: "Answer", at: 1 }];
const OTHER = { chats: { activeId: "c2", chats: [{ id: "c2", title: "Two", updatedAt: 5, messages: turn("about two") }] },
  pages: { c2: { story: "s2", title: "Two", at: 5 } }, log: logged("about two", "/story/s2") };

test("a story never discussed opens a new chat, not the one that was open", () => {
  const x = site(OTHER);
  x.start();
  assert.deepEqual(x.env.drawn.messages, []);
  assert.equal(x.pages()[x.env.drawn.id].story, "s1");
  assert.equal(x.history.activeId(), x.env.drawn.id);
  assert.equal(x.history.get("c2").messages.length, 2);
});

test("nothing changes before the runtime can draw the chat", () => {
  const x = site(OTHER);
  x.pa.engine = null;
  x.followPage();
  assert.equal(x.history.activeId(), "c2");
  assert.equal(x.history.list().length, 1);
});

test("a story discussed before opens its own chat, the one used last", () => {
  const x = site({ ...OTHER, path: "/story/s3", pages: { ...OTHER.pages, c3: { story: "s3", at: 9 }, c4: { story: "s3", at: 1 } },
    chats: { activeId: "c2", chats: [...OTHER.chats.chats, { id: "c3", updatedAt: 3, messages: turn("a") }, { id: "c4", updatedAt: 4, messages: turn("b") }] } });
  x.start();
  assert.equal(x.env.drawn.id, "c4");
});

test("the story's chat already open stays as it is, unless another chat was drawn for it", () => {
  const same = site({ ...OTHER, path: "/story/s2" });
  same.start();
  assert.equal(same.env.drawn, null);
  const mixed = site({ ...OTHER, path: "/story/s2", log: logged("about nine", "/story/s9") });
  mixed.start();
  assert.equal(mixed.env.drawn.id, "c2");
});

test("moving between stories: each has its chat, and stories only passed by leave one empty chat", () => {
  const x = site({ ...OTHER, path: "/story/s2" });
  x.start();
  for (const s of ["s3", "s4", "s5"]) x.go("/story/" + s);
  assert.equal(x.history.list().length, 2);
  assert.equal(x.pages()[x.env.drawn.id].story, "s5");
  x.go("/story/s2");
  assert.equal(x.env.drawn.id, "c2");
});

test("another chat opened by hand stays until the page changes", () => {
  const x = site(OTHER);
  x.start();
  const own = x.env.drawn.id;
  x.pa.panel.q().dispatchEvent({ type: "psa-load-chat", detail: { chat: x.history.get("c2") } });
  x.followPage();
  assert.equal(x.env.drawn.id, "c2");
  x.go("/");
  x.go("/story/s1");
  assert.equal(x.env.drawn.id, own);
});

test("a running turn ends in its own chat, and a page the assistant opens keeps the chat", () => {
  const x = site({ ...OTHER, path: "/story/s2" });
  x.start();
  x.env.turn = true;
  x.go("/story/s3");
  assert.equal(x.env.drawn, null);
  x.env.turn = false;
  x.followPage();
  assert.equal(x.pages()[x.env.drawn.id].story, "s3");
  const before = x.env.drawn.id;
  x.carry();
  x.go("/story/s4");
  assert.equal(x.env.drawn.id, before);
});

test("a turn is saved to the chat of this tab, not to one another tab opened", () => {
  const x = site(OTHER);
  x.start();
  const own = x.env.drawn.id;
  x.history.setActive("c2");
  x.history.recordTurn({ question: "mine", reply: "Yes" });
  assert.equal(x.history.get(own).messages[0].text, "mine");
  assert.equal(x.history.get("c2").messages.length, 2);
});

test("what only the runtime held is kept in the list", () => {
  const old = site({ log: logged("from before the list", "/story/s8") });
  old.start();
  assert.deepEqual(old.history.list().map((c) => c.messages.length).sort(), [0, 2]);
  assert.deepEqual(old.env.drawn.messages, []);
  const x = site({ ...OTHER, log: [...OTHER.log, { role: "user", text: "no model yet", at: 2, page: "/story/s2", state: "waiting" }] });
  x.start();
  assert.deepEqual(x.history.get("c2").messages.slice(2), [
    { role: "user", text: "no model yet", at: 2, failed: true }, { role: "assistant", text: "ask.needModel", at: 2, failed: true }]);
});

test("a job card shows with its story, and the unfinished stories never in a story's chat", () => {
  const card = () => ({ dataset: {}, isConnected: false, remove() { this.isConnected = false; }, matches: () => false });
  const x = site();
  const list = card(), mine = card();
  x.addJobCard(list, "");
  x.addJobCard(mine, "s1");
  assert.deepEqual([list.isConnected, mine.isConnected], [false, true]);
  x.go("/story/s2");
  assert.deepEqual([list.isConnected, mine.isConnected], [false, false]);
  x.go("/");
  assert.deepEqual([list.isConnected, mine.isConnected], [true, true]);
});
