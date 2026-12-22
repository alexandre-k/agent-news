// connect.js - running an OAuth sign-in, finishing it, and testing the key it gave.
//
// Rules this file keeps (Open Agentic Web MVP Profile 0.3, sections 4 and 5, and the
// providers' own sign-in rules):
// - a key never goes in a URL; only a one-time code does, and it leaves the address bar
//   before anything else happens;
// - only the tab that started a sign-in finishes it (state + PKCE verifier kept in that
//   tab's sessionStorage), and the reply's state and issuer are checked;
// - a key is sent only to the model address it belongs to.
//
// A redirect (PKCE) sign-in opens in a new tab or window by default, so the page keeps its
// state. That window comes back to this site with the code, hands it to the tab that
// started the sign-in (BroadcastChannel, or window.opener) and closes. If the browser
// blocks the window, the sign-in runs in the same tab instead.

import { challengeFor, randomText, redirectSignInAvailability } from "./pkce.js";
import { createStore } from "./store.js";

const PENDING_ITEM = "connect-llm-provider-pending-v1";
const CHANNEL = "connect-llm-provider-v1";
// A state that starts with this marks a sign-in running in its own window.
const POPUP_STATE = "bcp.";

/**
 * Error codes in results. `messageFor()` in strings.js turns them into words.
 * @typedef {"denied"|"cancelled"|"popup_blocked"|"state_mismatch"|"wrong_issuer"|"expired"|"exchange_failed"|"storage_blocked"|"insecure"|"framed"|"no_popup"|"save_failed"} ErrorCode
 */

/**
 * @typedef {object} SignInResult
 * @property {"connected"|"cancelled"|"failed"|"relayed"} status
 * @property {string} providerId
 * @property {ErrorCode} [code]
 * @property {string} [reason]   The provider's own words, when it gave any.
 * @property {import("./store.js").Profile} [profile]
 */

/** Whether a provider's sign-in can run on this page, and why not. */
export function availability(provider) {
  if (provider.kind === "redirect") return redirectSignInAvailability();
  if (typeof globalThis.open !== "function") return { ok: false, reason: "no_popup" };
  return { ok: true };
}

/** The label a provider shows for the new key, e.g. "Altera News (news.example.org)". */
export function keyLabelFor(siteName) {
  const host = globalThis.location?.host || "";
  return siteName ? `${siteName} (${host})` : host;
}

/** The host the visitor signs in on, for "Continue to …" and the waiting message. */
export function signInHost(provider, regionId) {
  const region = provider.regions?.find((r) => r.id === regionId) || provider.regions?.[0];
  try {
    if (provider.kind === "popup") return new URL(provider.origin).host;
    return new URL(provider.signInUrl || region?.authorizeUrl || provider.router).host;
  } catch {
    return "";
  }
}

function readPending() {
  try {
    const p = JSON.parse(sessionStorage.getItem(PENDING_ITEM) || "null");
    for (const f of ["providerId", "verifier", "state", "path", "search", "hash"]) if (typeof p?.[f] !== "string") return null;
    return typeof p.startedAt === "number" ? p : null;
  } catch {
    return null;
  }
}
function takePending() {
  const p = readPending();
  try { sessionStorage.removeItem(PENDING_ITEM); } catch {}
  return p;
}

/** Whether this tab is waiting for, or coming back from, a sign-in it started. */
export function hasPendingSignIn() {
  return !!readPending();
}

async function preparePending(provider, { regionId, siteName, mode }) {
  const region = provider.regions?.find((r) => r.id === regionId) || provider.regions?.[0];
  const verifier = randomText(32);
  const state = (mode === "popup" ? POPUP_STATE : "") + randomText(16);
  const challenge = await challengeFor(verifier);
  const pending = {
    providerId: provider.id,
    regionId: region?.id || "",
    mode,
    verifier,
    state,
    path: location.pathname,
    search: location.search,
    hash: location.hash,
    startedAt: Date.now(),
  };
  try {
    sessionStorage.setItem(PENDING_ITEM, JSON.stringify(pending));
  } catch {
    throw Object.assign(new Error("storage_blocked"), { code: "storage_blocked" });
  }
  const url = provider.authorize({
    challenge,
    state,
    region,
    clientId: location.origin,
    redirectUri: location.origin + location.pathname,
    keyLabel: keyLabelFor(siteName),
  });
  return { pending, url };
}

const WINDOW_FEATURES = "popup,width=520,height=760";

/**
 * Start a sign-in with a provider.
 *
 * Redirect (PKCE) provider: opens the provider in a new window and resolves once that
 * window hands back the code and the key is saved. If the window is blocked, or `sameTab`
 * is set, this page goes to the provider instead; call finishSignIn() at the next load.
 * Popup provider: opens its window and waits for its message.
 *
 * @param {any} provider
 * @param {{regionId?: string, siteName?: string, store?: ReturnType<typeof createStore>, fetch?: typeof fetch, sameTab?: boolean}} [opts]
 * @returns {{done: Promise<SignInResult>, reopen: () => boolean, cancel: () => void}}
 */
export function startSignIn(provider, opts = {}) {
  if (provider.kind === "popup") return startPopupSignIn(provider, opts);
  const { store = createStore(), fetch: fetchFn = globalThis.fetch?.bind(globalThis), sameTab = false } = opts;
  const base = { providerId: provider.id };
  let win = null;
  let url = "";
  let finish = null;
  let cancelled = false;
  const done = new Promise((resolve) => {
    const avail = redirectSignInAvailability();
    if (!avail.ok) return resolve({ ...base, status: "failed", code: avail.reason });
    // Open the window now, inside the click, so the browser lets it through; the
    // provider's address follows once the PKCE challenge is ready.
    if (!sameTab) win = globalThis.open("", `llm-${provider.id}`, provider.features || WINDOW_FEATURES);
    preparePending(provider, { ...opts, mode: win ? "popup" : "redirect" }).then(({ pending, url: u }) => {
      url = u;
      if (cancelled) return;
      if (!win) { location.assign(url); return; }
      try { win.location.href = url; } catch { win = globalThis.open(url, `llm-${provider.id}`, provider.features || WINDOW_FEATURES); }
      let channel = null;
      let settled = false;
      finish = (r) => {
        if (settled) return;
        settled = true;
        try { channel?.close(); } catch {}
        removeEventListener("message", onMessage);
        clearTimeout(timer);
        resolve(r);
      };
      const onCallback = async (search, reply) => {
        const params = new URLSearchParams(search || "");
        if (params.get("state") !== pending.state || settled) return; // not ours
        reply({ state: pending.state });
        const p = takePending();
        if (!p) return finish({ ...base, status: "failed", code: "expired" });
        finish(await completeCallback(provider, p, params, { store, fetch: fetchFn }));
      };
      try {
        channel = new BroadcastChannel(CHANNEL);
        channel.onmessage = (ev) => {
          if (ev.data?.type === "callback") onCallback(ev.data.search, (m) => channel.postMessage({ type: "ack", ...m }));
        };
      } catch {}
      const onMessage = (ev) => {
        if (ev.origin !== location.origin || ev.data?.type !== "connect-llm-provider:callback") return;
        onCallback(ev.data.search, (m) => { try { ev.source?.postMessage({ type: "connect-llm-provider:ack", ...m }, location.origin); } catch {} });
      };
      addEventListener("message", onMessage);
      const timer = setTimeout(() => { takePending(); finish({ ...base, status: "failed", code: "expired" }); }, provider.lifetimeMs);
    }).catch((e) => {
      try { win?.close(); } catch {}
      resolve({ ...base, status: "failed", code: e.code || "storage_blocked" });
    });
  });
  return {
    done,
    // "Open tab again": the same sign-in, so the code still matches this tab's verifier.
    reopen() {
      if (!url) return false;
      win = globalThis.open(url, `llm-${provider.id}`, provider.features || WINDOW_FEATURES);
      return !!win;
    },
    cancel() {
      cancelled = true;
      takePending();
      try { win?.close(); } catch {}
      if (finish) finish({ ...base, status: "cancelled", code: "cancelled" });
    },
  };
}

/** A same-tab redirect sign-in (0.1 API). */
export async function startRedirect(provider, opts = {}) {
  const avail = redirectSignInAvailability();
  if (!avail.ok) throw Object.assign(new Error(avail.reason), { code: avail.reason });
  const { url } = await preparePending(provider, { ...opts, mode: "redirect" });
  location.assign(url);
}

// Put the address back as it was before the sign-in, so the code leaves the address bar
// (and the history entry) before any network call.
function restoreAddress(pending, params) {
  let address;
  if (pending && location.pathname === pending.path) {
    address = pending.path + pending.search + pending.hash;
  } else {
    for (const n of ["code", "state", "iss", "error", "error_description"]) params.delete(n);
    const q = params.toString();
    address = location.pathname + (q ? `?${q}` : "") + location.hash;
  }
  try { history.replaceState(history.state, "", address); } catch {}
}

async function completeCallback(provider, pending, params, { store, fetch: fetchFn }) {
  const base = { providerId: provider.id };
  const region = provider.regions?.find((r) => r.id === pending.regionId) || provider.regions?.[0];
  const code = params.get("code") || "";
  const error = params.get("error") || "";
  if (!code) {
    if (error === "access_denied") return { ...base, status: "cancelled", code: "denied" };
    return { ...base, status: "cancelled", code: "cancelled", reason: params.get("error_description") || undefined };
  }
  if (params.get("state") !== pending.state) return { ...base, status: "failed", code: "state_mismatch" };
  if (provider.checkReply(params, region)) return { ...base, status: "failed", code: "wrong_issuer" };
  if (Date.now() - pending.startedAt > provider.lifetimeMs) return { ...base, status: "failed", code: "expired" };
  let key;
  try {
    key = await provider.exchange({
      code,
      verifier: pending.verifier,
      region,
      clientId: location.origin,
      redirectUri: location.origin + pending.path,
      fetch: fetchFn,
    });
  } catch (e) {
    return { ...base, status: "failed", code: "exchange_failed", reason: e.message };
  }
  const profile = saveConnected(store, provider, key, region);
  return profile ? { ...base, status: "connected", profile } : { ...base, status: "failed", code: "save_failed" };
}

/**
 * Run once, early, on every page load, before anything reads the saved setup.
 *
 * - In the window a sign-in opened: hands the code to the tab that started it and closes
 *   (status "relayed"). If that tab is gone, it finishes the sign-in itself.
 * - In a tab that came back from a same-tab sign-in: swaps the code for a key and saves it.
 * - Otherwise it does nothing and returns null. A page's own ?code= is left alone.
 *
 * @param {{providers: any[], store?: ReturnType<typeof createStore>, fetch?: typeof fetch, relayWaitMs?: number}} opts
 * @returns {Promise<SignInResult|null>}
 */
export async function finishSignIn({ providers, store = createStore(), fetch: fetchFn = globalThis.fetch?.bind(globalThis), relayWaitMs = 1500 }) {
  const params = new URLSearchParams(location.search);
  const state = params.get("state") || "";
  const looksLikeReply = params.has("code") || params.has("error");
  if (looksLikeReply && state.startsWith(POPUP_STATE)) {
    const search = location.search;
    // Browsers copy sessionStorage into a window a page opens. That copy must not
    // finish the sign-in while the tab that started it is still there.
    const copy = readPending();
    restoreAddress(copy, params);
    if (await relay(search, state, relayWaitMs)) {
      try { sessionStorage.removeItem(PENDING_ITEM); } catch {}
      try { globalThis.close(); } catch {}
      return { providerId: copy?.providerId || "", status: "relayed" };
    }
    const own = takePending();
    const provider = own && providers.find((p) => p.id === own.providerId && p.kind === "redirect");
    if (!provider || own.state !== state) return { providerId: own?.providerId || "", status: "failed", code: "expired" };
    return completeCallback(provider, own, new URLSearchParams(search), { store, fetch: fetchFn });
  }
  const pending = readPending();
  if (!pending || pending.mode === "popup") return null;
  takePending();
  const provider = providers.find((p) => p.id === pending.providerId && p.kind === "redirect");
  restoreAddress(pending, params);
  if (!provider) return null;
  if (!looksLikeReply) return Date.now() - pending.startedAt > provider.lifetimeMs ? null : { providerId: provider.id, status: "cancelled", code: "cancelled" };
  return completeCallback(provider, pending, params, { store, fetch: fetchFn });
}

// Hand the reply to the tab that started the sign-in; true once it answers.
function relay(search, state, waitMs) {
  return new Promise((resolve) => {
    let channel = null;
    let t = null;
    const done = (ok) => {
      clearTimeout(t);
      try { channel?.close(); } catch {}
      removeEventListener("message", onAck);
      resolve(ok);
    };
    const onAck = (ev) => { if (ev.origin === location.origin && ev.data?.type === "connect-llm-provider:ack" && ev.data.state === state) done(true); };
    addEventListener("message", onAck);
    try {
      channel = new BroadcastChannel(CHANNEL);
      channel.onmessage = (ev) => { if (ev.data?.type === "ack" && ev.data.state === state) done(true); };
      channel.postMessage({ type: "callback", search });
    } catch {}
    try { globalThis.opener?.postMessage({ type: "connect-llm-provider:callback", search }, location.origin); } catch {}
    t = setTimeout(() => done(false), waitMs);
  });
}

function startPopupSignIn(provider, { store = createStore() } = {}) {
  const base = { providerId: provider.id };
  let win = null;
  let finish = null;
  const done = new Promise((resolve) => {
    win = globalThis.open(provider.url({ siteOrigin: location.origin }), `llm-${provider.id}`, provider.features);
    if (!win) return resolve({ ...base, status: "failed", code: "popup_blocked" });
    let settled = false;
    let poll = null;
    let timer = null;
    finish = (r) => {
      if (settled) return;
      settled = true;
      removeEventListener("message", onMessage);
      clearInterval(poll);
      clearTimeout(timer);
      resolve(r);
    };
    const onMessage = (ev) => {
      if (ev.origin !== provider.origin || ev.source !== win) return;
      const key = provider.accept(ev.data);
      if (!key) return;
      const profile = saveConnected(store, provider, key);
      finish(profile ? { ...base, status: "connected", profile } : { ...base, status: "failed", code: "save_failed" });
    };
    addEventListener("message", onMessage);
    // A closed window without a message means the visitor gave up. Give a late message
    // a moment to arrive first.
    poll = setInterval(() => { if (win.closed) setTimeout(() => finish({ ...base, status: "cancelled", code: "cancelled" }), 400); }, 500);
    timer = setTimeout(() => finish({ ...base, status: "failed", code: "expired" }), provider.lifetimeMs);
  });
  return {
    done,
    reopen() { try { win?.focus(); } catch {} return !!win && !win.closed; },
    cancel() { try { win?.close(); } catch {} finish?.({ ...base, status: "cancelled", code: "cancelled" }); },
  };
}

/** A popup sign-in (0.1 API). */
export function startPopup(provider, opts) {
  return startPopupSignIn(provider, opts).done;
}

function saveConnected(store, provider, key, region) {
  const router = provider.routerForKey?.(key) || region?.router || provider.router;
  const regionLabel = region && provider.regions?.length > 1 && region.id !== provider.regions[0].id ? ` ${region.id.toUpperCase()}` : "";
  const profile = store.upsert({
    name: provider.name + regionLabel,
    provider: provider.id,
    key,
    router,
    model: provider.model,
  }, { select: true });
  if (profile) store.applyToTab(profile);
  return profile;
}

const LOOPBACK = new Set(["localhost", "127.0.0.1", "::1", "[::1]"]);

/**
 * Check a model address before a key is sent to it.
 * @param {string} value
 * @param {{key?: string}} [opts]
 * @returns {{ok: true, url: string} | {ok: false, reason: "empty"|"invalid"|"scheme"|"mixed"|"key-in-url"}}
 */
export function checkAddress(value, { key = "" } = {}) {
  const raw = String(value || "").trim();
  if (!raw) return { ok: false, reason: "empty" };
  let url;
  try { url = new URL(raw); } catch { return { ok: false, reason: "invalid" }; }
  if (url.protocol !== "https:" && url.protocol !== "http:") return { ok: false, reason: "scheme" };
  // The key belongs in a header, never in the address (spec 4: no credentials in URLs).
  const k = String(key || "").trim();
  if (url.username || url.password || (k && raw.includes(k)) || /[?&](api[_-]?key|key|token|access_token)=/i.test(url.search)) {
    return { ok: false, reason: "key-in-url" };
  }
  // A secure page may not call plain http, except this computer's own address.
  if (url.protocol === "http:" && globalThis.location?.protocol === "https:" && !LOOPBACK.has(url.hostname)) {
    return { ok: false, reason: "mixed" };
  }
  return { ok: true, url: url.toString().replace(/\/+$/, "") };
}

/**
 * Ask an OpenAI-compatible server for its models, with the key if there is one.
 * @param {string} router
 * @param {string} [key]
 * @param {{fetch?: typeof fetch, timeoutMs?: number}} [opts]
 * @returns {Promise<{ok: boolean, status?: number, ms?: number, models: string[], reason?: "refused"|"unreachable"|"http"}>}
 */
export async function testConnection(router, key = "", { fetch: fetchFn = globalThis.fetch?.bind(globalThis), timeoutMs = 15000 } = {}) {
  const t0 = performance.now();
  const headers = key ? { Authorization: `Bearer ${key}` } : {};
  let r;
  try {
    r = await fetchFn(`${router.replace(/\/+$/, "")}/models`, { headers, cache: "no-store", credentials: "omit", signal: AbortSignal.timeout(timeoutMs) });
  } catch {
    return { ok: false, models: [], reason: "unreachable" };
  }
  const ms = Math.round(performance.now() - t0);
  if (r.status === 401 || r.status === 403) return { ok: false, status: r.status, ms, models: [], reason: "refused" };
  // Some servers publish no model list; they still answered.
  if (r.status === 404 || r.status === 405) return { ok: true, status: r.status, ms, models: [] };
  if (!r.ok) return { ok: false, status: r.status, ms, models: [], reason: "http" };
  let body = null;
  try { body = await r.json(); } catch {}
  const list = Array.isArray(body?.data) ? body.data : Array.isArray(body?.models) ? body.models : [];
  const models = list.map((m) => (typeof m === "string" ? m : m?.id || m?.name || "")).filter(Boolean).map((m) => m.replace(/^models\//, ""));
  return { ok: true, status: r.status, ms, models: [...new Set(models)].sort() };
}
