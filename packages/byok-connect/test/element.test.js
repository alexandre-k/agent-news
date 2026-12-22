// The <byok-connect> element in happy-dom.
import { beforeEach, describe, expect, test } from "bun:test";

import { Window } from "happy-dom";
const win = new Window({ url: "https://news.example.org/story/1" });
for (const k of ["window", "document", "HTMLElement", "customElements", "CustomEvent", "Event", "CSSStyleSheet", "Node", "location", "history", "localStorage", "sessionStorage", "confirm"]) {
  globalThis[k] = k === "window" ? win : win[k];
}
globalThis.isSecureContext = true;
globalThis.self = globalThis.top = globalThis;
globalThis.confirm = () => true;

const { defineByokConnect, otari, openrouter, packetwraithPay, createStore } = await import("../src/index.js");
defineByokConnect();

function mount(attrs = {}) {
  const el = document.createElement("byok-connect");
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  el.providers = [otari(), openrouter(), packetwraithPay({ app: "news" })];
  document.body.append(el);
  return el;
}
const $ = (el, s) => el.shadowRoot.querySelector(s);
const $$ = (el, s) => [...el.shadowRoot.querySelectorAll(s)];

beforeEach(() => {
  document.body.replaceChildren();
  localStorage.clear();
  sessionStorage.clear();
});

describe("<byok-connect>", () => {
  test("shows three choices and the privacy line, with no innerHTML anywhere in the source", async () => {
    const el = mount({ "site-name": "Altera News", builtin: "", "builtin-active": "" });
    const cards = $$(el, ".card");
    expect(cards.length).toBe(3);
    expect(cards[0].textContent).toContain("Built-in Altera News helper");
    expect($(el, ".privacy").textContent).toContain("never see them");
    expect($(el, ".status").textContent).toContain("Built-in helper");
    const src = await Bun.file(new URL("../src/element.js", import.meta.url)).text();
    expect(src.includes(".innerHTML")).toBe(false);
  });

  test("lists Otari with a US/EU choice and one Connect button per provider", () => {
    const el = mount();
    const tiles = $$(el, ".tile");
    expect(tiles.length).toBe(3);
    expect(tiles[0].textContent).toContain("Otari");
    expect($$(el, ".tile .regions input").length).toBe(2);
    expect($$(el, ".tile button").map((b) => b.textContent)).toEqual(["Connect", "Connect", "Connect"]);
  });

  test("redirect connect is disabled with a reason on an insecure page", () => {
    globalThis.isSecureContext = false;
    const el = mount();
    const first = $$(el, ".tile")[0];
    expect(first.querySelector("button").disabled).toBe(true);
    expect(first.querySelector(".why").textContent).toContain("https");
    globalThis.isSecureContext = true;
  });

  test("own model: a key in the address is refused before any request", async () => {
    const el = mount();
    $(el, 'input[value="own"]').click();
    const id = el._id;
    el.shadowRoot.getElementById(`${id}-addr`).value = "https://x.example/v1?api_key=abc";
    let called = false;
    globalThis.fetch = async () => { called = true; return new Response("{}"); };
    await el._runTest();
    expect(called).toBe(false);
    expect(el.shadowRoot.getElementById(`${id}-result`).textContent).toContain("Keep the key out");
  });

  test("own model: test, then use, saves the setup and fires byok-apply without the key", async () => {
    const el = mount({ "site-model": "" });
    $(el, 'input[value="own"]').click();
    const id = el._id;
    el.shadowRoot.getElementById(`${id}-addr`).value = "https://llm.example.com/v1";
    el.shadowRoot.getElementById(`${id}-key`).value = "sk-test-1234567890";
    globalThis.fetch = async () => new Response(JSON.stringify({ data: [{ id: "qwen" }] }), { status: 200 });
    await el._runTest();
    expect(el.shadowRoot.getElementById(`${id}-result`).textContent).toContain("1 models found");
    expect(el.shadowRoot.getElementById(`${id}-model`).value).toBe("qwen");
    let detail = null;
    el.addEventListener("byok-apply", (e) => { detail = e.detail; });
    el.shadowRoot.getElementById(`${id}-use`).click();
    expect(detail.mode).toBe("own");
    expect(JSON.stringify(detail)).not.toContain("sk-test-1234567890");
    expect(detail.setup.keyHint).toBe("…7890");
    const store = createStore();
    expect(store.active().router).toBe("https://llm.example.com/v1");
    expect($(el, ".status").textContent).toContain("llm.example.com");
    expect($$(el, ".row").length).toBe(1);
  });

  test("remove deletes a saved setup", () => {
    createStore().upsert({ name: "Home", key: "k1234567890", router: "https://a.example/v1", model: "m" });
    const el = mount();
    expect($$(el, ".row").length).toBe(1);
    $$(el, ".row button.danger")[0].click();
    expect($$(el, ".row").length).toBe(0);
    expect(createStore().load().profiles.length).toBe(0);
  });

  test("choosing the built-in helper pins an empty setup to the tab", () => {
    createStore().upsert({ key: "k1234567890", router: "https://a.example/v1" });
    const el = mount({ builtin: "" });
    $(el, 'input[value="builtin"]').click();
    let mode = "";
    el.addEventListener("byok-apply", (e) => { mode = e.detail.mode; });
    el.shadowRoot.getElementById(`${el._id}-builtin-use`).click();
    expect(mode).toBe("builtin");
    expect(sessionStorage.getItem("nsweb-byok-router")).toBe("");
    expect(el.hasAttribute("builtin-active")).toBe(true);
  });

  test("a sign-in result shows a message and applies", () => {
    const el = mount();
    const store = createStore();
    const profile = store.upsert({ provider: "otari", key: "otk_v1_abcdef123", router: "https://api.otari.ai/api/v1", model: "alibaba/qwen3.8-flash", name: "Otari" });
    store.applyToTab(profile);
    let applied = false;
    el.addEventListener("byok-apply", () => { applied = true; });
    el.showResult({ status: "connected", providerId: "otari", profile });
    expect($(el, ".msg").textContent).toContain("Connected to Otari");
    expect(applied).toBe(true);
    expect($(el, ".status").textContent).toContain("Manage this key on Otari");
    expect($$(el, ".tile")[0].textContent).toContain("Connected");
  });

  test("strings can be translated", () => {
    const el = mount();
    el.strings = { title: "Choisissez votre IA" };
    expect($(el, "h2").textContent).toBe("Choisissez votre IA");
  });
});

test("forget all asks inside the panel, then clears", () => {
  document.body.replaceChildren(); localStorage.clear(); sessionStorage.clear();
  createStore().upsert({ name: "A", key: "k1234567890", router: "https://a.example/v1" });
  const el = mount();
  el.shadowRoot.getElementById(`${el._id}-forget`).click();
  expect(createStore().load().profiles.length).toBe(1);
  el.shadowRoot.getElementById(`${el._id}-forget-yes`).click();
  expect(createStore().load().profiles.length).toBe(0);
});
