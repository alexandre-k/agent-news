// The <connect-llm-provider> element in happy-dom.
import { beforeEach, describe, expect, test } from "bun:test";
import { Window } from "happy-dom";

const win = new Window({ url: "https://news.example.org/story/1" });
for (const k of ["window", "document", "HTMLElement", "customElements", "CustomEvent", "Event", "CSSStyleSheet", "Node", "location", "history", "localStorage", "sessionStorage"]) {
  globalThis[k] = k === "window" ? win : win[k];
}
globalThis.isSecureContext = true;
globalThis.self = globalThis.top = globalThis;

const { defineConnectLlmProvider, otari, openrouter, packetwraithPay, createStore } = await import("../src/index.js");
defineConnectLlmProvider();

function mount(attrs = {}) {
  const el = document.createElement("connect-llm-provider");
  for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v);
  el.providers = [otari(), openrouter(), packetwraithPay({ app: "news" })];
  document.body.append(el);
  return el;
}
const $ = (el, s) => el.shadowRoot.querySelector(s);
const $$ = (el, s) => [...el.shadowRoot.querySelectorAll(s)];
const byId = (el, s) => el.shadowRoot.getElementById(`${el._id}-${s}`);
const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));

function connectOtari() {
  const store = createStore();
  const profile = store.upsert({ provider: "otari", key: "otk_v1_abcdef123456", router: "https://api.otari.ai/api/v1", model: "alibaba/qwen3.8-flash", name: "Otari" });
  store.applyToTab(profile);
  return profile;
}

beforeEach(() => {
  document.body.replaceChildren();
  localStorage.clear();
  sessionStorage.clear();
  globalThis.isSecureContext = true;
  globalThis.fetch = async () => new Response(JSON.stringify({ data: [{ id: "alibaba/qwen3.8-flash" }, { id: "meta/llama-4" }] }), { status: 200 });
});

describe("<connect-llm-provider>", () => {
  test("provider tiles: name, tagline, Connect each, Otari region switch", async () => {
    const el = mount();
    expect($(el, "h2").textContent).toBe("Choose your AI");
    expect($(el, ".status").textContent).toContain("Not connected yet");
    const tiles = $$(el, ".tile");
    expect(tiles.map((t) => t.querySelector(".n").textContent)).toEqual(["Otari", "OpenRouter", "Packetwraith Pay"]);
    expect(tiles[0].querySelector(".by").textContent).toBe("by Mozilla.ai");
    expect(tiles[0].querySelector(".mark").textContent).toBe("O");
    expect(tiles[1].querySelector(".mark").textContent).toBe("OR");
    expect(byId(el, "go-otari").textContent).toBe("Connect");
    expect(byId(el, "go-otari").getAttribute("aria-label")).toBe("Connect to Otari");
    expect(tiles[2].querySelector(".note").textContent).toContain("Opens in a small window.");
    expect($$(el, ".regions button").map((b) => b.textContent)).toEqual(["US account", "EU account"]);
    byId(el, "r-otari-eu").click();
    expect(byId(el, "r-otari-eu").getAttribute("aria-pressed")).toBe("true");
    expect($(el, ".flow > .note").textContent).toContain("then come back here");
    const src = await Bun.file(new URL("../src/element.js", import.meta.url)).text();
    expect(src.includes(".innerHTML")).toBe(false);
  });

  test("no own-model or built-in choices: OAuth sign-in only", () => {
    const el = mount();
    expect(el.shadowRoot.textContent.includes("Use my own model")).toBe(false);
    expect(el.shadowRoot.textContent.includes("Built-in")).toBe(false);
    expect($(el, 'slot[name="before-account"]')).toBeTruthy();
    expect($(el, 'slot[name="after-account"]')).toBeTruthy();
  });

  test("on an insecure page the redirect tiles are off with a reason; the popup wallet stays on", () => {
    globalThis.isSecureContext = false;
    const el = mount();
    expect(byId(el, "go-otari").disabled).toBe(true);
    expect(byId(el, "go-packetwraith-pay").disabled).toBe(false);
    expect($(el, '[data-provider="otari"] .why').textContent).toContain("https");
  });

  test("Connect shows Connecting… on that tile; cancel goes back", async () => {
    globalThis.open = () => ({ location: { href: "" }, close() {} });
    const el = mount();
    byId(el, "go-otari").click();
    expect($(el, ".status").textContent).toContain("Connecting to Otari…");
    expect(byId(el, "go-otari").textContent).toContain("Connecting…");
    expect(byId(el, "go-openrouter").disabled).toBe(true);
    expect($(el, ".wait p").textContent).toContain("otari.ai tab");
    byId(el, "cancel").click();
    await tick();
    expect(byId(el, "go-otari").textContent).toBe("Connect");
    expect(byId(el, "go-openrouter").disabled).toBe(false);
  });

  test("a cancelled sign-in shows a calm notice with Try again", () => {
    const el = mount();
    el.showResult({ status: "cancelled", providerId: "otari", code: "cancelled" });
    expect($(el, ".notice").dataset.tone).toBe("info");
    expect($(el, ".notice").textContent).toContain("The Otari sign-in was cancelled. Nothing changed.");
    expect(byId(el, "retry").textContent).toBe("Try again");
  });

  test("a denied sign-in shows an alert with the reason", () => {
    const el = mount();
    el.showResult({ status: "cancelled", providerId: "otari", code: "denied" });
    expect($(el, '[role="alert"] b').textContent).toBe("Access wasn't approved on Otari");
    expect($(el, '[role="alert"]').textContent).toContain("You denied access or closed otari.ai");
    globalThis.open = () => ({ location: { href: "" }, close() {} });
    byId(el, "retry").click();
    expect($(el, ".notice")).toBe(null);
    expect(byId(el, "go-otari").textContent).toContain("Connecting…");
  });

  test("connected: notice, status, tile details, model list from the test, change model, disconnect", async () => {
    const profile = connectOtari();
    const el = mount();
    let applied = null;
    el.addEventListener("llm-apply", (e) => { applied = e.detail; });
    el.showResult({ status: "connected", providerId: "otari", profile });
    expect(applied.setup.router).toBe("https://api.otari.ai/api/v1");
    expect(JSON.stringify(applied)).not.toContain("otk_v1_abcdef123456");
    expect($(el, ".notice").textContent).toContain("Connected to Otari. Your key is saved in this browser.");
    await tick(10);
    const status = $(el, ".status").textContent;
    expect(status).toContain("In use: Otari");
    expect(status).toContain("key …3456");
    expect(status).toContain("goes to api.otari.ai");
    expect($(el, '.status a[href="https://otari.ai/dashboard#/keys"]').textContent).toContain("Manage this key on Otari");
    expect($(el, ".tile.on .badge").textContent).toBe("Connected");
    expect(byId(el, "go-otari").textContent).toBe("Connect again");
    expect(byId(el, "result").textContent).toContain("Connection is working.");
    const options = [...byId(el, "model").options].map((o) => o.value);
    expect(options).toEqual(["alibaba/qwen3.8-flash", "meta/llama-4"]);
    byId(el, "model").value = "meta/llama-4";
    byId(el, "model").dispatchEvent(new Event("change"));
    expect(createStore().active().model).toBe("meta/llama-4");
    byId(el, "disconnect").click();
    expect(createStore().load().profiles.length).toBe(0);
    expect($(el, ".tile.on")).toBe(null);
  });

  test("a refused key says so", async () => {
    connectOtari();
    globalThis.fetch = async () => new Response("", { status: 401 });
    const el = mount();
    await el._runTest();
    expect(byId(el, "result").textContent).toContain("Otari refused the key (error 401)");
  });

  test("saved list: details, use, remove, forget all with an in-panel confirm", () => {
    const store = createStore();
    store.upsert({ provider: "openrouter", name: "OpenRouter", key: "sk-or-v1-1234567890", router: "https://openrouter.ai/api/v1", model: "x" }, { select: false });
    connectOtari();
    const el = mount();
    expect($$(el, ".item").length).toBe(2);
    expect($(el, ".item.on .n").textContent).toContain("Otari");
    expect($(el, ".item.on .s").textContent).toBe("alibaba/qwen3.8-flash · otari.ai · key …3456");
    $$(el, ".item:not(.on) button")[0].click();
    expect(createStore().active().router).toBe("https://openrouter.ai/api/v1");
    expect(byId(el, "clear").textContent).toBe("Forget all saved setups");
    byId(el, "clear").click();
    expect(createStore().load().profiles.length).toBe(2);
    byId(el, "clear-yes").click();
    expect(createStore().load().profiles.length).toBe(0);
    expect($(el, ".empty").textContent).toBe("No saved setups yet.");
  });

  test("hide-header, hide-saved and hide-footer", () => {
    const el = mount({ "hide-header": "", "hide-saved": "", "hide-footer": "" });
    expect($(el, "h2")).toBe(null);
    expect($(el, ".saved")).toBe(null);
    expect($(el, ".foot")).toBe(null);
    expect($(el, ".card")).toBeTruthy();
  });

  test("strings can be translated", () => {
    const el = mount();
    el.strings = { title: "Choisissez votre IA", connect: "Connecter", "otari.by": "par Mozilla.ai", "region.eu": "Compte UE" };
    expect($(el, "h2").textContent).toBe("Choisissez votre IA");
    expect($(el, '[data-provider="otari"] .by').textContent).toBe("par Mozilla.ai");
    expect(byId(el, "r-otari-eu").textContent).toBe("Compte UE");
    expect(byId(el, "go-otari").textContent).toBe("Connecter");
  });
});
