// pkce.js - PKCE (RFC 7636) helpers for browser sign-ins.
//
// The verifier never leaves the tab that made it: it is kept in sessionStorage
// and only sent in the body of the token request, never in a URL.

/**
 * Encode bytes as base64url without padding.
 * @param {Uint8Array} bytes
 * @returns {string}
 */
export function base64Url(bytes) {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/**
 * Random base64url text; 32 bytes make a 43-character PKCE verifier.
 * @param {number} byteCount
 * @returns {string}
 */
export function randomText(byteCount = 32) {
  return base64Url(crypto.getRandomValues(new Uint8Array(byteCount)));
}

/**
 * The S256 challenge for a verifier.
 * @param {string} verifier
 * @returns {Promise<string>}
 */
export async function challengeFor(verifier) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
  return base64Url(new Uint8Array(digest));
}

/**
 * PKCE needs WebCrypto, which browsers expose only in a secure context (https, or
 * localhost). A sign-in page also cannot be shown inside a frame.
 * @returns {{ok: boolean, reason?: "insecure" | "framed"}}
 */
export function redirectSignInAvailability() {
  const g = globalThis;
  if (!(g.isSecureContext && g.crypto?.subtle)) return { ok: false, reason: "insecure" };
  try {
    if (g.top !== g.self) return { ok: false, reason: "framed" };
  } catch {
    return { ok: false, reason: "framed" };
  }
  return { ok: true };
}
