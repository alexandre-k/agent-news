// providers.js - the services a visitor can sign in with.
//
// Two kinds of sign-in, both ending with a key saved in this browser for this site:
//   redirect: OAuth 2.0 authorization code with PKCE (S256). The page goes to the
//             provider, the visitor approves a key, and the provider sends them back
//             with a one-time code that this tab swaps for the key.
//   popup:    the provider opens in a small window and hands the key back with
//             window.postMessage, which is accepted only from the provider's exact origin.
//
// Add your own with pkceProvider() or popupProvider(). Every URL can be overridden.

/**
 * @typedef {object} Region
 * @property {string} id
 * @property {string} label
 * @property {string} issuer      The `iss` the provider names in its reply (RFC 9207).
 * @property {string} authorizeUrl
 * @property {string} tokenUrl
 * @property {string} router      The OpenAI-compatible API a key of this region works at.
 */

/**
 * @typedef {object} Provider
 * @property {string} id
 * @property {"redirect"|"popup"} kind
 * @property {string} name
 * @property {string} [by]        Who runs it, shown under the name.
 * @property {string} [fact]      One line on what the visitor gets.
 * @property {string} router
 * @property {string} model
 * @property {string} [keyPrefix] Recognises a pasted key from this provider.
 * @property {string} [manageUrl] Where the visitor sees spending or revokes the key.
 * @property {string} [site]      The provider's site as visitors know it, e.g. "otari.ai".
 * @property {(ctx: {key: string, router: string, fetch: typeof fetch}) => Promise<{limit?: string}|null>} [describeKey]
 *   Optional: what the provider says about a key, such as its spending limit.
 * @property {Region[]} [regions]
 */

/**
 * A redirect (OAuth + PKCE) sign-in provider.
 * @param {object} cfg
 * @param {string} cfg.id
 * @param {string} cfg.name
 * @param {(ctx: {challenge:string, state:string, redirectUri:string, clientId:string, region?:Region, keyLabel:string}) => string} cfg.authorize
 *   Returns the provider URL to send the visitor to.
 * @param {(ctx: {code:string, verifier:string, redirectUri:string, clientId:string, region?:Region, fetch: typeof fetch}) => Promise<string>} cfg.exchange
 *   Swaps the one-time code for a key.
 * @param {(params: URLSearchParams, region?: Region) => string|null} [cfg.checkReply]
 *   Returns a reason when the reply must be refused (wrong issuer...), else null.
 * @returns {Provider & {authorize: Function, exchange: Function, checkReply: Function, lifetimeMs: number}}
 */
export function pkceProvider(cfg) {
  return {
    kind: "redirect",
    lifetimeMs: 30 * 60 * 1000,
    checkReply: () => null,
    ...cfg,
  };
}

/**
 * A popup sign-in provider that answers with window.postMessage.
 * @param {object} cfg
 * @param {string} cfg.id
 * @param {string} cfg.name
 * @param {string} cfg.origin   The only origin whose messages are accepted.
 * @param {(ctx: {siteOrigin: string}) => string} cfg.url  The popup's address.
 * @param {(data: any) => string|null} cfg.accept  Returns the key from a valid message, else null.
 * @returns {Provider & {origin: string, url: Function, accept: Function, features: string, lifetimeMs: number}}
 */
export function popupProvider(cfg) {
  return {
    kind: "popup",
    features: "popup,width=480,height=760",
    lifetimeMs: 10 * 60 * 1000,
    ...cfg,
  };
}

async function readJson(response) {
  try { return await response.json(); } catch { return null; }
}

async function post(fetchFn, url, init, who) {
  let response;
  try {
    response = await fetchFn(url, { method: "POST", cache: "no-store", signal: AbortSignal.timeout(15000), ...init });
  } catch {
    throw new Error(`could not reach ${who}`);
  }
  const reply = await readJson(response);
  if (!response.ok) {
    const reason = reply?.error_description || reply?.error?.message || (typeof reply?.error === "string" ? reply.error : "") || `${who} answered ${response.status}`;
    throw new Error(String(reason).replace(/\.$/, ""));
  }
  return reply;
}

/**
 * Otari, by Mozilla.ai. A site needs no app registration: its client ID is its own
 * origin. Each account region (US, EU) signs in, names itself as issuer and swaps
 * codes on its own host, and its keys only work at that region's API.
 * Addresses follow cognizant-ai-labs/agentic-web docs/providers/otari.md (Dec 2026).
 * @param {{model?: string, limit?: string, expiration?: string, us?: Partial<Region>, eu?: Partial<Region>}} [opts]
 */
export function otari(opts = {}) {
  const regions = [
    {
      id: "us", label: "US account",
      issuer: "https://api.otari.ai",
      authorizeUrl: "https://api.otari.ai/api/v1/oauth/apps/authorize",
      tokenUrl: "https://api.otari.ai/api/v1/oauth/apps/token",
      router: "https://api.otari.ai/api/v1",
      ...opts.us,
    },
    {
      id: "eu", label: "EU account",
      issuer: "https://eu.api.otari.ai",
      authorizeUrl: "https://eu.api.otari.ai/api/v1/oauth/apps/authorize",
      tokenUrl: "https://eu.api.otari.ai/api/v1/oauth/apps/token",
      router: "https://eu.api.otari.ai/api/v1",
      ...opts.eu,
    },
  ];
  return pkceProvider({
    id: "otari",
    name: "Otari",
    by: "by Mozilla.ai",
    site: "otari.ai",
    fact: "You set the spending limit and expiry",
    router: regions[0].router,
    model: opts.model || "alibaba/qwen3.8-flash",
    keyPrefix: "otk_",
    manageUrl: "https://otari.ai/dashboard#/keys",
    regions,
    // An EU key only works at the EU API; the US API answers 421.
    routerForKey: (key) => (String(key).startsWith("otk_v1_eu_") ? regions[1].router : regions[0].router),
    authorize({ challenge, state, redirectUri, clientId, region }) {
      const url = new URL((region || regions[0]).authorizeUrl);
      url.searchParams.set("client_id", clientId);
      url.searchParams.set("redirect_uri", redirectUri);
      url.searchParams.set("response_type", "code");
      url.searchParams.set("state", state);
      url.searchParams.set("code_challenge", challenge);
      url.searchParams.set("code_challenge_method", "S256");
      url.searchParams.set("limit", opts.limit || "5");
      url.searchParams.set("expiration", opts.expiration || "30-days");
      return url.toString();
    },
    checkReply(params, region) {
      const iss = params.get("iss") || "";
      return iss === (region || regions[0]).issuer ? null : "the reply did not come from Otari's sign-in for your region";
    },
    async exchange({ code, verifier, redirectUri, clientId, region, fetch }) {
      const reply = await post(fetch, (region || regions[0]).tokenUrl, {
        headers: { "Content-Type": "application/x-www-form-urlencoded" },
        body: new URLSearchParams({ grant_type: "authorization_code", client_id: clientId, redirect_uri: redirectUri, code, code_verifier: verifier }),
      }, "Otari");
      const key = typeof reply?.access_token === "string" ? reply.access_token.trim() : "";
      if (!key) throw new Error("Otari sent no key");
      return key;
    },
  });
}

/**
 * OpenRouter. No app registration; the visitor approves a key named after the site.
 * @param {{model?: string}} [opts]
 */
export function openrouter(opts = {}) {
  return pkceProvider({
    id: "openrouter",
    name: "OpenRouter",
    by: "Hundreds of models",
    site: "openrouter.ai",
    fact: "Starts on a free model with a daily limit",
    router: "https://openrouter.ai/api/v1",
    model: opts.model || "google/gemma-4-31b-it:free",
    keyPrefix: "sk-or-",
    manageUrl: "https://openrouter.ai/settings/keys",
    lifetimeMs: 10 * 60 * 1000,
    authorize({ challenge, state, redirectUri, keyLabel }) {
      const url = new URL("https://openrouter.ai/auth");
      url.searchParams.set("callback_url", redirectUri);
      url.searchParams.set("code_challenge", challenge);
      url.searchParams.set("code_challenge_method", "S256");
      url.searchParams.set("state", state);
      if (keyLabel) url.searchParams.set("key_label", keyLabel.slice(0, 100));
      return url.toString();
    },
    // OpenRouter's key endpoint reports the key's credit limit (null when it has none).
    async describeKey({ key, fetch }) {
      try {
        const r = await fetch("https://openrouter.ai/api/v1/key", { headers: { Authorization: `Bearer ${key}` }, cache: "no-store", credentials: "omit", signal: AbortSignal.timeout(10000) });
        if (!r.ok) return null;
        const limit = (await r.json())?.data?.limit;
        return typeof limit === "number" ? { limit: `$${limit.toFixed(2)}` } : null;
      } catch {
        return null;
      }
    },
    async exchange({ code, verifier, fetch }) {
      const reply = await post(fetch, "https://openrouter.ai/api/v1/auth/keys", {
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ code, code_verifier: verifier, code_challenge_method: "S256" }),
      }, "OpenRouter");
      const key = typeof reply?.key === "string" ? reply.key.trim() : "";
      if (!key) throw new Error("OpenRouter sent no key");
      return key;
    },
  });
}

/**
 * Packetwraith Pay: a prepaid credits wallet. The site must be registered with the
 * wallet (its `app` id and origin). The wallet's popup posts
 * {type: "billing:connected", app, api_key} to this exact origin, and the key is spent
 * at the wallet's model gateway.
 * @param {{app: string, wallet?: string, router?: string, model?: string, services?: string[]}} opts
 */
export function packetwraithPay(opts) {
  if (!opts?.app) throw new Error("packetwraithPay needs the app id the wallet registered for this site");
  const wallet = (opts.wallet || "https://pay.packetwraith.site").replace(/\/+$/, "");
  return popupProvider({
    id: "packetwraith-pay",
    name: "Packetwraith Pay",
    by: "Prepaid credits wallet",
    site: new URL(wallet).host,
    fact: "Top up once, use across sites",
    origin: new URL(wallet).origin,
    router: opts.router || "https://llm.packetwraith.site/v1",
    model: opts.model || "tools",
    keyPrefix: "bk_",
    manageUrl: `${wallet}/`,
    url({ siteOrigin }) {
      const url = new URL(`${wallet}/`);
      url.searchParams.set("connect", opts.app);
      url.searchParams.set("origin", siteOrigin);
      url.searchParams.set("services", (opts.services || ["llm"]).join(","));
      return url.toString();
    },
    accept(data) {
      if (!data || data.type !== "billing:connected" || data.app !== opts.app) return null;
      return typeof data.api_key === "string" && data.api_key.trim() ? data.api_key.trim() : null;
    },
  });
}

/** The default provider list: Otari and OpenRouter. Add packetwraithPay({app}) yourself. */
export function defaultProviders() {
  return [otari(), openrouter()];
}

/** The provider a pasted key belongs to, from its prefix. */
export function providerForKey(providers, key) {
  const k = String(key || "").trim();
  return providers.find((p) => p.keyPrefix && k.startsWith(p.keyPrefix)) || null;
}
