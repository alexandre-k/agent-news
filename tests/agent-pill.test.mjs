// The agent pill in the corner of every page. Run with: node --test tests/*.test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (p) => readFileSync(new URL("../" + p, import.meta.url), "utf8");

// A small DOM. As in a browser, append() and replaceChildren() write anything that is not
// a node as text, null included: that is how the pill came to read "insomnius nullnull".
class Text { constructor(s) { this.textContent = String(s); } }
class Elem {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.on = {}; this.hidden = false; this.className = "";
    this.classList = { toggle: () => {}, add: () => {}, remove: () => {} }; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  addEventListener(k, f) { this.on[k] = f; }
  append(...xs) { for (const x of xs) this.children.push(x instanceof Elem || x instanceof Text ? x : new Text(x)); }
  appendChild(x) { this.append(x); return x; }
  replaceChildren(...xs) { this.children = []; this.append(...xs); }
  contains() { return false; }
  set textContent(s) { this.children = [new Text(s)]; }
  get textContent() { return this.children.map((c) => c.textContent).join(""); }
}

/** The pill, mounted on a page whose /api/agents answers `agents`. */
async function pill(agents = []) {
  const document = { readyState: "complete", visibilityState: "visible", body: new Elem("body"), documentElement: { getAttribute: () => "dark" },
    createElement: (tag) => new Elem(tag), createTextNode: (s) => new Text(s), addEventListener: () => {} };
  const el = /^function el\([^]*?^}/m.exec(read("static/js/01-core.js"))[0];
  const words = JSON.parse(read("static/i18n/en.json"));
  const page = {};
  new Function("document", "Node", "t", "fetch", "setInterval", "clearInterval", "globalThis", el + "\n" + read("static/js/09-agent-pill.js"))(
    document, Object, (k) => words[k] || k, async () => ({ ok: true, json: async () => ({ agents }) }), () => 1, () => {}, page);
  await new Promise((r) => setTimeout(r, 0));
  const [root] = document.body.children;
  return { api: page.ANAgentPill, button: root.children[1], pop: root.children[0] };
}

test("an agent's name has nothing beside it when nothing runs", async () => {
  const { button } = await pill();
  assert.equal(button.textContent, "insomnius");
});

test("no \"null\" while the site's own agent runs, nor in the open card", async () => {
  const { button, pop } = await pill([{ name: "skeptic", running: true, role: "skeptic" }]);
  button.on.click({ stopPropagation() {} });
  assert.doesNotMatch(button.textContent + pop.textContent, /null|undefined/);
});

test("no \"null\" while an agent runs for the reader, nor once it has ended", async () => {
  const { api, button, pop } = await pill();
  button.on.click({ stopPropagation() {} });
  api.start("skeptic");
  assert.match(button.textContent, /^contrarius\d+s$/);
  api.end("skeptic");
  assert.doesNotMatch(button.textContent + pop.textContent, /null|undefined/);
});
