// store.js - saved AI setups ("profiles") in this browser, for this site only.
//
// The default storage keys and shape are the ones the nsDeploy / agentic-web browser
// runtime reads (byok.js), so a site that runs that runtime picks up a setup saved
// here with no glue code. Keys are never written to URLs or cookies.

const DEFAULTS = {
  storeKey: "nsweb-byok-profiles-v1",
  tabKeyItem: "nsweb-byok-tab-key",
  tabRouterItem: "nsweb-byok-router",
  tabModelItem: "nsweb-byok-model",
  // Older nsDeploy pages keep a loose key here; cleared with the tab setup.
  looseKeyItem: "nsweb-byok-key",
};
const VERSION = 1;
const MAX_PROFILES = 12;

/**
 * @typedef {object} Profile
 * @property {string} id
 * @property {string} name
 * @property {string} key       The credential. Only ever sent to `router`.
 * @property {string} model
 * @property {string} router    OpenAI-compatible base URL, e.g. https://api.otari.ai/api/v1
 * @property {string} [provider] Provider id that made it (otari, openrouter, ...).
 * @property {boolean} runner
 * @property {string} updatedAt
 */

/**
 * Create a store. Pass other item names to keep setups apart from the nsDeploy runtime.
 * @param {Partial<typeof DEFAULTS> & {local?: Storage, session?: Storage}} [options]
 */
export function createStore(options = {}) {
  const names = { ...DEFAULTS, ...options };
  const local = () => options.local || globalThis.localStorage;
  const session = () => options.session || globalThis.sessionStorage;

  const read = () => {
    try { return normalizeStore(JSON.parse(local().getItem(names.storeKey) || "null")) || empty(); }
    catch { return empty(); }
  };
  const write = (store) => {
    const normalized = normalizeStore(store) || empty();
    try { local().setItem(names.storeKey, JSON.stringify(normalized)); } catch {}
    return normalized;
  };

  return {
    names,
    /** @returns {{version:number, selectedId:string, updatedAt:string, profiles: Profile[]}} */
    load: read,
    /** @returns {Profile|null} */
    selected() {
      const s = read();
      return s.profiles.find((p) => p.id === s.selectedId) || null;
    },
    /**
     * Save or update a setup. A profile with the same provider and router as an
     * existing one replaces it, so connecting twice does not add a second row.
     * @param {Partial<Profile>} profile
     * @param {{select?: boolean}} [opts]
     * @returns {Profile|null}
     */
    upsert(profile, { select = true } = {}) {
      const s = read();
      const now = new Date().toISOString();
      let id = profile.id || "";
      if (!id && profile.provider) {
        id = s.profiles.find((p) => p.provider === profile.provider && p.router === profile.router)?.id || "";
      }
      id = id || newId();
      const existing = s.profiles.find((p) => p.id === id) || {};
      const next = normalizeProfile({ ...existing, ...profile, id, updatedAt: now });
      if (!next) return null;
      const profiles = [next, ...s.profiles.filter((p) => p.id !== id)].slice(0, MAX_PROFILES);
      write({ version: VERSION, selectedId: select ? id : s.selectedId, updatedAt: now, profiles });
      return next;
    },
    /** Remove one setup. If it was in use, nothing is selected afterwards. */
    remove(id) {
      const s = read();
      const profiles = s.profiles.filter((p) => p.id !== id);
      const selectedId = s.selectedId === id ? "" : s.selectedId;
      if (s.selectedId === id) this.applyToTab(null);
      return write({ version: VERSION, selectedId, updatedAt: new Date().toISOString(), profiles });
    },
    /** Delete every saved setup and this tab's applied setup. */
    clear() {
      try { local().removeItem(names.storeKey); } catch {}
      this.applyToTab(null);
      return empty();
    },
    /** Select a saved setup ("" selects none, which means the site's built-in helper). */
    select(id) {
      const s = read();
      const selectedId = s.profiles.some((p) => p.id === id) ? id : "";
      return write({ ...s, selectedId, updatedAt: new Date().toISOString() });
    },
    /**
     * Pin a setup to this tab (sessionStorage), as the nsDeploy runtime does, so another
     * tab cannot pair this tab's key with a different router. null clears it.
     * The router item is written last, because it marks the setup as complete.
     * @param {{key?: string, router?: string, model?: string} | null} setup
     */
    applyToTab(setup) {
      for (const n of [names.tabRouterItem, names.tabModelItem, names.tabKeyItem, names.looseKeyItem]) {
        try { session().removeItem(n); } catch {}
      }
      if (!setup) return;
      try {
        if (setup.key) {
          session().setItem(names.tabKeyItem, setup.key);
          session().setItem(names.looseKeyItem, setup.key);
        }
        session().setItem(names.tabModelItem, setup.model || "");
        session().setItem(names.tabRouterItem, setup.router || "");
      } catch {
        this.applyToTab(null);
      }
    },
    /** The setup this tab uses: the one pinned to it, else the selected saved one. null means the site's built-in model. */
    active() {
      try {
        const router = session().getItem(names.tabRouterItem);
        if (router !== null) {
          const key = session().getItem(names.tabKeyItem) || "";
          // An empty setup pinned to the tab means the site's built-in model.
          if (!router && !key) return null;
          return { key, router, model: session().getItem(names.tabModelItem) || "" };
        }
      } catch {}
      const p = this.selected();
      return p ? { key: p.key, router: p.router, model: p.model } : null;
    },
  };
}

const empty = () => ({ version: VERSION, selectedId: "", updatedAt: "", profiles: [] });

function normalizeStore(raw) {
  if (!raw || typeof raw !== "object") return null;
  const profiles = (Array.isArray(raw.profiles) ? raw.profiles : []).map(normalizeProfile).filter(Boolean).slice(0, MAX_PROFILES);
  const selectedId = profiles.some((p) => p.id === raw.selectedId) ? String(raw.selectedId) : "";
  return { version: VERSION, selectedId, updatedAt: typeof raw.updatedAt === "string" ? raw.updatedAt : "", profiles };
}

/** @returns {Profile|null} */
export function normalizeProfile(raw) {
  if (!raw || typeof raw !== "object") return null;
  const key = String(raw.key || "").trim();
  const model = String(raw.model || "").trim();
  const router = String(raw.router || "").trim().replace(/\/+$/, "");
  if (!key && !model && !router) return null;
  const out = {
    id: String(raw.id || "").trim() || newId(),
    name: String(raw.name || guessName({ router, model })).trim().slice(0, 80) || "AI setup",
    key,
    model,
    router,
    runner: !!raw.runner,
    updatedAt: typeof raw.updatedAt === "string" ? raw.updatedAt : "",
  };
  if (raw.provider) out.provider = String(raw.provider).slice(0, 40);
  return out;
}

/** A readable default name from the address and model. */
export function guessName({ router = "", model = "" } = {}) {
  const hay = `${router} ${model}`.toLowerCase();
  if (/localhost|127\.0\.0\.1|\[::1\]|:11434|ollama/.test(hay)) return "Local model";
  if (/otari/.test(hay)) return "Otari";
  if (/openrouter/.test(hay)) return "OpenRouter";
  if (/anthropic/.test(hay)) return "Anthropic";
  if (/openai\.com/.test(hay)) return "OpenAI";
  try { return new URL(router).hostname || model || "AI setup"; } catch { return model || "AI setup"; }
}

/** The last 4 characters of a key, for display. Never show more. */
export function keyHint(key) {
  const k = String(key || "");
  return k.length > 8 ? `…${k.slice(-4)}` : k ? "…" : "";
}

function newId() {
  try { if (crypto?.randomUUID) return crypto.randomUUID(); } catch {}
  return `p_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 10)}`;
}
