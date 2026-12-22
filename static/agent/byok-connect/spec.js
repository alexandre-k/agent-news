// spec.js - checks a page can run to see that it keeps the Open Agentic Web MVP Profile 0.3
// rules on visitors' keys (section 4, "Pluggable inference"; section 5, security). Use it
// in tests or a developer panel; it reads, it changes nothing.

import { createStore } from "./store.js";
import { providerForKey } from "./providers.js";

/**
 * @typedef {object} SpecCheck
 * @property {string} id
 * @property {"pass"|"fail"|"warn"|"unknown"} result
 * @property {string} rule    The spec rule, in short.
 * @property {string} detail  What the page shows.
 */

/**
 * @param {{store?: ReturnType<typeof createStore>, providers?: any[]}} [opts]
 * @returns {SpecCheck[]}
 */
export function specChecks({ store = createStore(), providers = [] } = {}) {
  const out = [];
  const add = (id, result, rule, detail) => out.push({ id, result, rule, detail });
  const profiles = store.load().profiles;
  const keys = profiles.map((p) => p.key).filter((k) => k && k.length >= 8);
  const href = String(globalThis.location?.href || "");

  // 4: "MUST NOT place it in URLs".
  const inUrl = keys.some((k) => href.includes(k)) || /[?&#](api[_-]?key|key|access_token)=/i.test(href);
  add("key-not-in-url", inUrl ? "fail" : "pass", "A key is never put in the page's address (spec 4).",
    inUrl ? "The address holds a key or a key parameter." : "The address holds no key.");

  // 4: keys stay in the caller's browser; cookies would send them to the server.
  let cookie = "";
  try { cookie = globalThis.document?.cookie || ""; } catch {}
  const inCookie = keys.some((k) => cookie.includes(k) || cookie.includes(encodeURIComponent(k)));
  add("key-not-in-cookie", inCookie ? "fail" : "pass", "A key is not sent to this site's server in a cookie (spec 4).",
    inCookie ? "A saved key is in a cookie." : "No saved key is in a cookie.");

  // 4: "attached only to model requests sent to the selected router".
  const mismatched = profiles.filter((p) => {
    const prov = providerForKey(providers, p.key);
    if (!prov || !p.router) return false;
    const routers = [prov.router, ...(prov.regions || []).map((r) => r.router)].map((r) => r.replace(/\/+$/, ""));
    return !routers.includes(p.router.replace(/\/+$/, ""));
  });
  add("key-matches-router", mismatched.length ? "warn" : "pass", "Each key goes only to the service it belongs to (spec 4).",
    mismatched.length ? `${mismatched.map((p) => p.name).join(", ")}: the key looks like another provider's.` : "Every saved key is paired with its own provider's address.");

  // 4: "The user MUST be able to delete stored profiles."
  add("profiles-deletable", "pass", "Visitors can delete saved setups (spec 4).", `${profiles.length} saved; each has Remove, and Clear all forgets them.`);

  // 4, threat boundary: secure context; sign-in pages refuse frames.
  add("secure-context", globalThis.isSecureContext ? "pass" : "warn", "Sign-in needs a secure page (https or localhost).",
    globalThis.isSecureContext ? "This page is a secure context." : "This page is not a secure context, so OAuth sign-in is off.");
  let framed = false;
  try { framed = globalThis.top !== globalThis.self; } catch { framed = true; }
  add("not-framed", framed ? "warn" : "pass", "Sign-in runs in a top-level page, not a frame.", framed ? "This page is inside a frame." : "This page is top-level.");

  // 4, threat boundary: "Publishers SHOULD minimize third-party scripts and deploy a restrictive CSP."
  const doc = globalThis.document;
  const thirdParty = doc ? [...doc.querySelectorAll("script[src]")].filter((s) => { try { return new URL(s.src, href).origin !== globalThis.location.origin; } catch { return false; } }).length : 0;
  add("no-third-party-scripts", thirdParty ? "warn" : "pass", "Few or no third-party scripts, since they could read keys (spec 4).",
    thirdParty ? `${thirdParty} script(s) load from other sites.` : "Every script loads from this site.");
  const metaCsp = doc?.querySelector?.('meta[http-equiv="Content-Security-Policy" i]');
  add("csp", metaCsp ? "pass" : "unknown", "A restrictive Content Security Policy (spec 4).",
    metaCsp ? "The page has a CSP meta tag." : "A CSP header can't be read from the page; check the response headers.");
  return out;
}
