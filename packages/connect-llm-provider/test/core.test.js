// Tests for the headless parts: store, providers, sign-in finish, address checks.
// Run with `bun test` (or `node --test` after swapping the import).
import { beforeEach, describe, expect, test } from "bun:test";

class MemoryStorage {
  constructor() { this.m = new Map(); }
  getItem(k) { return this.m.has(k) ? this.m.get(k) : null; }
  setItem(k, v) { this.m.set(k, String(v)); }
  removeItem(k) { this.m.delete(k); }
  clear() { this.m.clear(); }
}

function setPage(href) {
  const u = new URL(href);
  globalThis.location = {
    href: u.href, origin: u.origin, protocol: u.protocol, host: u.host, hostname: u.hostname,
    pathname: u.pathname, search: u.search, hash: u.hash,
    assign(next) { globalThis.__assigned = next; },
  };
  globalThis.history = {
    state: null,
    replaceState(_s, _t, addr) {
      const n = new URL(addr, globalThis.location.origin);
      Object.assign(globalThis.location, { pathname: n.pathname, search: n.search, hash: n.hash, href: n.href });
    },
  };
}

beforeEach(() => {
  globalThis.localStorage = new MemoryStorage();
  globalThis.sessionStorage = new MemoryStorage();
  globalThis.isSecureContext = true;
  globalThis.top = globalThis.self = globalThis;
  setPage("https://news.example.org/story/1?x=1#top");
});

const { createStore, keyHint } = await import("../src/store.js");
const { otari, openrouter, packetwraithPay, providerForKey } = await import("../src/providers.js");
const { startRedirect, startSignIn, finishSignIn, checkAddress, testConnection, startPopup } = await import("../src/connect.js");
const { specChecks } = await import("../src/spec.js");
const { messageFor } = await import("../src/strings.js");

describe("store", () => {
  test("keeps the nsDeploy runtime's storage shape", () => {
    const store = createStore();
    const p = store.upsert({ name: "Home", key: "sk-1234567890", router: "https://llm.example.com/v1/", model: "m" });
    const raw = JSON.parse(localStorage.getItem("nsweb-byok-profiles-v1"));
    expect(raw.version).toBe(1);
    expect(raw.selectedId).toBe(p.id);
    expect(raw.profiles[0].router).toBe("https://llm.example.com/v1");
  });
  test("connecting the same provider twice updates one row", () => {
    const store = createStore();
    store.upsert({ provider: "otari", key: "otk_a", router: "https://api.otari.ai/api/v1" });
    store.upsert({ provider: "otari", key: "otk_b", router: "https://api.otari.ai/api/v1" });
    expect(store.load().profiles.length).toBe(1);
    expect(store.load().profiles[0].key).toBe("otk_b");
  });
  test("removing the setup in use clears the tab's copy", () => {
    const store = createStore();
    const p = store.upsert({ key: "k1234567890", router: "https://a.example/v1" });
    store.applyToTab(p);
    expect(sessionStorage.getItem("nsweb-byok-router")).toBe("https://a.example/v1");
    store.remove(p.id);
    expect(sessionStorage.getItem("nsweb-byok-router")).toBe(null);
    expect(store.active()).toBe(null);
  });
  test("clear forgets everything", () => {
    const store = createStore();
    store.upsert({ key: "k1", router: "https://a.example/v1" });
    store.clear();
    expect(store.load().profiles.length).toBe(0);
  });
  test("key hint shows at most four characters", () => {
    expect(keyHint("otk_abcdefghijkl")).toBe("…ijkl");
    expect(keyHint("short")).toBe("…");
    expect(keyHint("")).toBe("");
  });
});

describe("providers", () => {
  test("recognises pasted keys by prefix", () => {
    const list = [otari(), openrouter(), packetwraithPay({ app: "news" })];
    expect(providerForKey(list, "sk-or-v1-x").id).toBe("openrouter");
    expect(providerForKey(list, "otk_v1_eu_x").id).toBe("otari");
    expect(providerForKey(list, "bk_x").id).toBe("packetwraith-pay");
    expect(providerForKey(list, "xyz")).toBe(null);
  });
  test("an Otari EU key goes to the EU API", () => {
    const o = otari();
    expect(o.routerForKey("otk_v1_eu_abc")).toBe("https://eu.api.otari.ai/api/v1");
    expect(o.routerForKey("otk_v1_abc")).toBe("https://api.otari.ai/api/v1");
  });
  test("the wallet accepts only its own message for this app", () => {
    const w = packetwraithPay({ app: "news" });
    expect(w.origin).toBe("https://pay.packetwraith.site");
    expect(w.accept({ type: "billing:connected", app: "news", api_key: "bk_1" })).toBe("bk_1");
    expect(w.accept({ type: "billing:connected", app: "other", api_key: "bk_1" })).toBe(null);
    expect(w.accept({ type: "x", app: "news", api_key: "bk_1" })).toBe(null);
    const url = new URL(w.url({ siteOrigin: "https://news.example.org" }));
    expect(url.searchParams.get("connect")).toBe("news");
    expect(url.searchParams.get("origin")).toBe("https://news.example.org");
  });
});

describe("redirect sign-in", () => {
  test("start sends PKCE, state and the origin as client ID, never a key", async () => {
    const o = otari();
    await startRedirect(o, { regionId: "eu" });
    const url = new URL(globalThis.__assigned);
    expect(url.origin).toBe("https://eu.api.otari.ai");
    expect(url.searchParams.get("client_id")).toBe("https://news.example.org");
    expect(url.searchParams.get("redirect_uri")).toBe("https://news.example.org/story/1");
    expect(url.searchParams.get("code_challenge_method")).toBe("S256");
    expect(url.searchParams.get("code_challenge").length).toBe(43);
    const pending = JSON.parse(sessionStorage.getItem("connect-llm-provider-pending-v1"));
    expect(pending.regionId).toBe("eu");
    expect(url.toString()).not.toContain(pending.verifier);
  });

  test("finish checks state and issuer, swaps the code and restores the address", async () => {
    const o = otari();
    await startRedirect(o, { regionId: "us" });
    const pending = JSON.parse(sessionStorage.getItem("connect-llm-provider-pending-v1"));
    setPage(`https://news.example.org/story/1?code=abc&state=${pending.state}&iss=https%3A%2F%2Fapi.otari.ai`);
    let sent = null;
    const fakeFetch = async (url, init) => { sent = { url, body: String(init.body) }; return new Response(JSON.stringify({ access_token: "otk_v1_new123456" }), { status: 200 }); };
    const store = createStore();
    const r = await finishSignIn({ providers: [o], store, fetch: fakeFetch });
    expect(r.status).toBe("connected");
    expect(sent.url).toBe("https://api.otari.ai/api/v1/oauth/apps/token");
    expect(sent.body).toContain(`code_verifier=${pending.verifier}`);
    expect(location.search).toBe("?x=1");
    expect(location.hash).toBe("#top");
    expect(store.active().key).toBe("otk_v1_new123456");
    expect(store.active().router).toBe("https://api.otari.ai/api/v1");
  });

  test("a reply from the wrong issuer is refused without a token request", async () => {
    const o = otari();
    await startRedirect(o, { regionId: "eu" });
    const pending = JSON.parse(sessionStorage.getItem("connect-llm-provider-pending-v1"));
    setPage(`https://news.example.org/story/1?code=abc&state=${pending.state}&iss=https%3A%2F%2Fapi.otari.ai`);
    let called = false;
    const r = await finishSignIn({ providers: [o], fetch: async () => { called = true; } });
    expect(r.status).toBe("failed");
    expect(called).toBe(false);
  });

  test("a wrong state is refused", async () => {
    const o = openrouter();
    await startRedirect(o);
    setPage("https://news.example.org/story/1?code=abc&state=forged");
    const r = await finishSignIn({ providers: [o], fetch: async () => { throw new Error("no"); } });
    expect(r.status).toBe("failed");
    expect(r.code).toBe("state_mismatch");
  });

  test("a page's own ?code= is left alone when no sign-in started", async () => {
    setPage("https://news.example.org/?code=page-own");
    const r = await finishSignIn({ providers: [otari()] });
    expect(r).toBe(null);
    expect(location.search).toBe("?code=page-own");
  });

  test("insecure pages cannot start a redirect sign-in", async () => {
    globalThis.isSecureContext = false;
    await expect(startRedirect(openrouter())).rejects.toThrow("insecure");
    const r = await startSignIn(openrouter()).done;
    expect(r.code).toBe("insecure");
  });

  test("cancelled sign-in reports cancelled", async () => {
    const o = otari();
    await startRedirect(o);
    setPage("https://news.example.org/story/1?error=access_denied");
    const r = await finishSignIn({ providers: [o] });
    expect(r.status).toBe("cancelled");
    expect(r.code).toBe("denied");
  });
});

describe("popup sign-in", () => {
  test("takes the key only from the wallet's origin and window", async () => {
    const w = packetwraithPay({ app: "news" });
    const listeners = [];
    const fakeWin = { closed: false };
    globalThis.open = () => fakeWin;
    globalThis.addEventListener = (t, f) => listeners.push(f);
    globalThis.removeEventListener = () => {};
    const store = createStore();
    const p = startPopup(w, { store });
    listeners.forEach((f) => f({ origin: "https://evil.example", source: fakeWin, data: { type: "billing:connected", app: "news", api_key: "bk_evil" } }));
    listeners.forEach((f) => f({ origin: "https://pay.packetwraith.site", source: fakeWin, data: { type: "billing:connected", app: "news", api_key: "bk_good1234" } }));
    const r = await p;
    expect(r.status).toBe("connected");
    expect(store.active().key).toBe("bk_good1234");
    expect(store.active().router).toBe("https://llm.packetwraith.site/v1");
  });
  test("a blocked popup says so", async () => {
    globalThis.open = () => null;
    const r = await startPopup(packetwraithPay({ app: "news" }));
    expect(r.code).toBe("popup_blocked");
  });
});

describe("own model", () => {
  test("address checks", () => {
    expect(checkAddress("https://llm.example.com/v1/").url).toBe("https://llm.example.com/v1");
    expect(checkAddress("http://localhost:11434/v1").ok).toBe(true);
    expect(checkAddress("http://192.168.1.20:8080/v1").reason).toBe("mixed");
    expect(checkAddress("https://x.example/v1?api_key=abc").reason).toBe("key-in-url");
    expect(checkAddress("https://x.example/sk-secret", { key: "sk-secret" }).reason).toBe("key-in-url");
    expect(checkAddress("ftp://x").reason).toBe("scheme");
    expect(checkAddress("").reason).toBe("empty");
  });
  test("test lists models and sends the key only as a header", async () => {
    let seen;
    const r = await testConnection("https://llm.example.com/v1", "sk-1", {
      fetch: async (url, init) => { seen = { url, init }; return new Response(JSON.stringify({ data: [{ id: "b" }, { id: "a" }] }), { status: 200 }); },
    });
    expect(r.ok).toBe(true);
    expect(r.models).toEqual(["a", "b"]);
    expect(seen.url).toBe("https://llm.example.com/v1/models");
    expect(seen.init.headers.Authorization).toBe("Bearer sk-1");
    expect(seen.url).not.toContain("sk-1");
  });
  test("401 is a refusal", async () => {
    const r = await testConnection("https://x/v1", "k", { fetch: async () => new Response("", { status: 401 }) });
    expect(r.reason).toBe("refused");
  });
});

describe("sign-in in a new window", () => {
  function fakeChannelBus() {
    const chans = [];
    globalThis.BroadcastChannel = class {
      constructor(name) { this.name = name; chans.push(this); }
      postMessage(data) { for (const c of chans) if (c !== this && c.name === this.name && c.onmessage) queueMicrotask(() => c.onmessage({ data })); }
      close() { const i = chans.indexOf(this); if (i >= 0) chans.splice(i, 1); }
    };
  }

  test("the window hands the code to the tab that started it, which saves the key", async () => {
    fakeChannelBus();
    const win = { location: { href: "" }, closed: false, close() { this.closed = true; } };
    globalThis.open = () => win;
    globalThis.addEventListener = () => {}; globalThis.removeEventListener = () => {};
    const o = otari();
    const store = createStore();
    const fakeFetch = async () => new Response(JSON.stringify({ access_token: "otk_v1_fromwindow99" }), { status: 200 });
    const handle = startSignIn(o, { regionId: "us", store, fetch: fakeFetch });
    await new Promise((r) => setTimeout(r, 20));
    const sent = new URL(win.location.href);
    expect(sent.origin).toBe("https://api.otari.ai");
    const state = sent.searchParams.get("state");
    expect(state.startsWith("bcp.")).toBe(true);
    // The provider sends the window back to this site; its page runs finishSignIn().
    const opener = { location: globalThis.location };
    setPage(`https://news.example.org/story/1?code=c1&state=${encodeURIComponent(state)}&iss=https%3A%2F%2Fapi.otari.ai`);
    globalThis.close = () => {};
    const relayed = await finishSignIn({ providers: [o], store, relayWaitMs: 500 });
    expect(relayed.status).toBe("relayed");
    expect(location.search).toBe("?x=1");
    const r = await handle.done;
    expect(r.status).toBe("connected");
    expect(store.active().key).toBe("otk_v1_fromwindow99");
    void opener;
  });

  test("cancel stops waiting and forgets the sign-in", async () => {
    fakeChannelBus();
    globalThis.open = () => ({ location: { href: "" }, close() {} });
    const handle = startSignIn(openrouter());
    await new Promise((r) => setTimeout(r, 10));
    handle.cancel();
    const r = await handle.done;
    expect(r.code).toBe("cancelled");
    expect(sessionStorage.getItem("connect-llm-provider-pending-v1")).toBe(null);
  });

  test("a blocked window falls back to this tab", async () => {
    globalThis.open = () => null;
    globalThis.__assigned = "";
    startSignIn(openrouter());
    await new Promise((r) => setTimeout(r, 30));
    expect(new URL(globalThis.__assigned).origin).toBe("https://openrouter.ai");
    const pending = JSON.parse(sessionStorage.getItem("connect-llm-provider-pending-v1"));
    expect(pending.mode).toBe("redirect");
  });
});

describe("errors and spec checks", () => {
  test("every error code has a sentence", () => {
    for (const code of ["denied", "cancelled", "popup_blocked", "state_mismatch", "wrong_issuer", "expired", "exchange_failed", "storage_blocked", "insecure", "framed", "no_popup", "save_failed", "something_new"]) {
      const m = messageFor(code, { name: "Otari", site: "otari.ai", reason: "bad code" });
      expect(m.length > 10).toBe(true);
      expect(m.includes("{")).toBe(false);
    }
  });
  test("spec checks flag a key in the address and a mismatched router", () => {
    const store = createStore();
    store.upsert({ name: "Mixed", provider: "otari", key: "otk_v1_abcdef12345", router: "https://evil.example/v1" });
    setPage("https://news.example.org/?key=otk_v1_abcdef12345");
    const checks = Object.fromEntries(specChecks({ store, providers: [otari()] }).map((c) => [c.id, c.result]));
    expect(checks["key-not-in-url"]).toBe("fail");
    expect(checks["key-matches-router"]).toBe("warn");
    setPage("https://news.example.org/");
    store.clear();
    const ok = Object.fromEntries(specChecks({ store, providers: [otari()] }).map((c) => [c.id, c.result]));
    expect(ok["key-not-in-url"]).toBe("pass");
  });
});

test("the headless entry has everything the README's no-component example uses", async () => {
  const h = await import("../src/headless.js");
  for (const name of ["startSignIn", "finishSignIn", "messageFor", "otari", "openrouter", "createStore", "specChecks", "testConnection", "STRINGS", "fill"]) {
    expect(typeof h[name]).not.toBe("undefined");
  }
});
