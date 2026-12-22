// connect.js - running a sign-in, finishing it, and checking a model address.
//
// Rules this file keeps (Open Agentic Web MVP Profile 0.3, section 4, and the
// providers' own sign-in rules):
// - a key never goes in a URL; only a one-time code does, and it is removed from the
//   address bar before anything else happens;
// - only the tab that started a sign-in finishes it (state + PKCE verifier in that
//   tab's sessionStorage), and the reply's state and issuer are checked;
// - a key is sent only to the model address it belongs to.

import { challengeFor, randomText, redirectSignInAvailability } from "./pkce.js";
import { createStore } from "./store.js";

const PENDING_ITEM = "byok-connect-pending-v1";

/**
 * @typedef {object} SignInResult
 * @property {"connected"|"cancelled"|"failed"} status
 * @property {string} providerId
 * @property {string} [reason]   Plain words, for "failed".
 * @property {import("./store.js").Profile} [profile]
 */

/** Whether a provider's sign-in can run on this page, and why not. */
export function availability(provider) {
  if (provider.kind === "redirect") return redirectSignInAvailability();
  if (typeof globalThis.open !== "function") return { ok: false, reason: "no-popup" };
  return { ok: true };
}

/** The label a provider shows for the new key, e.g. "Altera News (news.example.org)". */
export function keyLabelFor(siteName) {
  const host = globalThis.location?.host || "";
  return siteName ? `${siteName} (${host})` : host;
}

/**
 * Start a redirect sign-in: the page leaves for the provider.
 * @param {ReturnType<import("./providers.js").pkceProvider>} provider
 * @param {{regionId?: string, siteName?: string}} [opts]
 */
export async function startRedirect(provider, { regionId, siteName } = {}) {
  const ok = redirectSignInAvailability();
  if (!ok.ok) throw Object.assign(new Error(ok.reason), { code: ok.reason });
  const region = provider.regions?.find((r) => r.id === regionId) || provider.regions?.[0];
  const verifier = randomText(32);
  const state = randomText(16);
  const challenge = await challengeFor(verifier);
  const pending = {
    providerId: provider.id,
    regionId: region?.id || "",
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
    throw Object.assign(new Error("this browser blocks session storage for this site"), { code: "storage" });
  }
  const url = provider.authorize({
    challenge,
    state,
    region,
    clientId: location.origin,
    redirectUri: location.origin + location.pathname,
    keyLabel: keyLabelFor(siteName),
  });
  location.assign(url);
}

/** Whether this tab is coming back from a sign-in it started. Cheap; call it at boot. */
export function hasPendingSignIn() {
  try { return !!sessionStorage.getItem(PENDING_ITEM); } catch { return false; }
}

function takePending() {
  let raw = null;
  try {
    raw = sessionStorage.getItem(PENDING_ITEM);
    sessionStorage.removeItem(PENDING_ITEM);
  } catch {
    return null;
  }
  if (!raw) return null;
  try {
    const p = JSON.parse(raw);
    for (const f of ["providerId", "verifier", "state", "path", "search", "hash"]) if (typeof p?.[f] !== "string") return null;
    return typeof p.startedAt === "number" ? p : null;
  } catch {
    return null;
  }
}

// Put the address back as it was before the sign-in, so the code leaves the address bar
// (and the history entry) before any network call.
function restoreAddress(pending, params) {
  let address;
  if (location.pathname === pending.path) {
    address = pending.path + pending.search + pending.hash;
  } else {
    for (const n of ["code", "state", "iss", "error", "error_description"]) params.delete(n);
    const q = params.toString();
    address = location.pathname + (q ? `?${q}` : "") + location.hash;
  }
  try { history.replaceState(history.state, "", address); } catch {}
}

/**
 * Finish a redirect sign-in after the provider sent the visitor back. Run it once, early,
 * before anything reads the saved setup (e.g. before the agent runtime boots). It does
 * nothing (returns null) unless this tab started a sign-in.
 * @param {{providers: any[], store?: ReturnType<typeof createStore>, fetch?: typeof fetch}} opts
 * @returns {Promise<SignInResult|null>}
 */
export async function finishSignIn({ providers, store = createStore(), fetch: fetchFn = globalThis.fetch.bind(globalThis) }) {
  const pending = takePending();
  if (!pending) return null;
  const provider = providers.find((p) => p.id === pending.providerId && p.kind === "redirect");
  const params = new URLSearchParams(location.search);
  const code = params.get("code") || "";
  const state = params.get("state") || "";
  const error = params.get("error") || "";
  restoreAddress(pending, params);
  if (!provider) return null;
  const region = provider.regions?.find((r) => r.id === pending.regionId) || provider.regions?.[0];
  const expired = Date.now() - pending.startedAt > provider.lifetimeMs;
  const base = { providerId: provider.id };
  if (!code) {
    if (expired) return null; // an old, abandoned sign-in is dropped quietly
    return { ...base, status: "cancelled", reason: error === "access_denied" ? "denied" : "" };
  }
  if (state !== pending.state) return { ...base, status: "failed", reason: "the reply did not match the sign-in this tab started" };
  const refused = provider.checkReply(params, region);
  if (refused) return { ...base, status: "failed", reason: refused };
  if (expired) return { ...base, status: "failed", reason: "the sign-in took too long" };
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
    return { ...base, status: "failed", reason: e.message };
  }
  const profile = saveConnected(store, provider, key, region);
  return { ...base, status: profile ? "connected" : "failed", reason: profile ? undefined : "this browser would not save the key", profile };
}

/**
 * Run a popup sign-in. Resolves when the provider posts the key, the window closes,
 * or the sign-in times out.
 * @param {ReturnType<import("./providers.js").popupProvider>} provider
 * @param {{store?: ReturnType<typeof createStore>}} [opts]
 * @returns {Promise<SignInResult>}
 */
export function startPopup(provider, { store = createStore() } = {}) {
  const base = { providerId: provider.id };
  const w = globalThis.open(provider.url({ siteOrigin: location.origin }), `byok-${provider.id}`, provider.features);
  if (!w) return Promise.resolve({ ...base, status: "failed", reason: "popup-blocked" });
  return new Promise((resolve) => {
    let done = false;
    const finish = (r) => {
      if (done) return;
      done = true;
      removeEventListener("message", onMessage);
      clearInterval(poll);
      clearTimeout(timer);
      resolve(r);
    };
    const onMessage = (ev) => {
      if (ev.origin !== provider.origin || ev.source !== w) return;
      const key = provider.accept(ev.data);
      if (!key) return;
      const profile = saveConnected(store, provider, key);
      finish({ ...base, status: profile ? "connected" : "failed", profile });
    };
    addEventListener("message", onMessage);
    // A closed window without a message means the visitor gave up. Give a late message
    // a moment to arrive first.
    const poll = setInterval(() => { if (w.closed) setTimeout(() => finish({ ...base, status: "cancelled" }), 400); }, 500);
    const timer = setTimeout(() => finish({ ...base, status: "failed", reason: "the sign-in took too long" }), provider.lifetimeMs);
  });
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
 * Check a model address the visitor typed.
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
export async function testConnection(router, key = "", { fetch: fetchFn = globalThis.fetch.bind(globalThis), timeoutMs = 15000 } = {}) {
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
