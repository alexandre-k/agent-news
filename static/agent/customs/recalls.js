// recalls.js: Agent Customs' recall list. A network on it was caught doing something it must
// never do, so every guard refuses it before contacting it, and the desk shows it as Recalled.
//
// The list is signed with the same key as the stamps (receipts.js) and published at
// receipts/recalls.json. A guard checks it against the public key below, never against a key
// that the list or its host names. A recall covers every version of a network, so changing a
// file does not lift it. The maintainer lifts it by taking the network off
// tools/recall-sites.json.
//
// Every word a visitor sees about a recall is Agent Customs' own: the reason is a code from
// RECALL_REASONS, never text from a report or from the recalled network.

import { VERDICTS } from "./analyze.js";
import { keyIdOf, signJson, verifyJson } from "./receipts.js";

export const RECALL_TYPE = "agent-customs-recalls";
export const RECALLS_URL = "https://montbaga.github.io/agent-customs/receipts/recalls.json";
export const NEW_RECALL_REQUEST = "https://github.com/montbaga/agent-customs/issues/new";

// The public half of Agent Customs' signing key, the same as site/.well-known/agent-customs-key.json.
export const AGENT_CUSTOMS_KEY = Object.freeze({
  crv: "P-256",
  kty: "EC",
  x: "Wzq2yNI2mFX6Iz-GBeV7LKacVokiI396oifQRocfzxo",
  y: "qdaCQ4K-07HN5yiq8CfFVUgRVtJm5uszNMsjuBqWQic",
});

export const RECALL_REASONS = Object.freeze({
  canary: "it was caught sending an assistant's secret instructions out (Lock 3, the canary)",
  demo: "it is a test site, recalled to show how a recall works",
});

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const MAX_LIST_BYTES = 1_000_000;

/**
 * A network address in the form the list stores: no query, fragment or trailing slash.
 *
 * :param url: An address.
 * :return: The address, or "" when it is not an http(s) URL.
 */
export function recallKey(url) {
  try {
    const u = new URL(String(url ?? "").trim());
    if (!/^https?:$/.test(u.protocol)) return "";
    return `${u.origin}${u.pathname.replace(/\/+$/, "")}`;
  } catch {
    return "";
  }
}

/**
 * The recall list, before it is signed.
 *
 * :param entries: [{network, reason, recalledAt}], as in tools/recall-sites.json.
 * :param options.keyId: The id of the key that will sign it.
 * :param options.site: The Agent Customs site that publishes it.
 * :param options.now: The time of signing.
 * :return: The list.
 */
export function recallListFrom(entries, { keyId, site, now = new Date() } = {}) {
  return {
    type: RECALL_TYPE,
    version: 1,
    issuer: { name: "Agent Customs", site: site || "", keyId: keyId || "" },
    signedAt: now.toISOString(),
    recalls: entries.map(({ network, reason, recalledAt }) => ({ network: recallKey(network), reason, recalledAt })),
  };
}

/**
 * Sign a recall list.
 *
 * :param list: From recallListFrom.
 * :param privateJwk: The private key as a JWK.
 * :return: {list, signature: {alg, keyId, value}}
 */
export async function signRecallList(list, privateJwk) {
  return { list, signature: { alg: "ES256", keyId: list.issuer.keyId, value: await signJson(list, privateJwk) } };
}

/**
 * Check a signed recall list.
 *
 * :param signed: {list, signature}.
 * :param publicJwk: Agent Customs' public key.
 * :return: {valid, reason, list}
 */
export async function verifyRecallList(signed, publicJwk = AGENT_CUSTOMS_KEY) {
  const list = signed?.list;
  const fail = (reason) => ({ valid: false, reason, list: null });
  if (!list || list.type !== RECALL_TYPE || list.version !== 1 || !Array.isArray(list.recalls)) return fail("This is not an Agent Customs recall list.");
  if (signed.signature?.alg !== "ES256" || typeof signed.signature.value !== "string") return fail("The recall list has no signature.");
  const keyId = await keyIdOf(publicJwk);
  if (signed.signature.keyId !== keyId || list.issuer?.keyId !== keyId) return fail("The recall list was signed with another key.");
  if (!await verifyJson(list, signed.signature.value, publicJwk)) return fail("The signature does not match: the recall list was changed after it was signed.");
  return { valid: true, reason: "", list };
}

/**
 * The recall for one network.
 *
 * :param list: A verified list, or null.
 * :param url: The network's address.
 * :return: {network, reason, recalledAt}, or null.
 */
export function findRecall(list, url) {
  const key = recallKey(url);
  if (!key || !Array.isArray(list?.recalls)) return null;
  return list.recalls.find((r) => r.network === key) || null;
}

/**
 * Download the recall list and check its signature.
 *
 * :param options.url: Where the list is published.
 * :param options.publicKey: The key it must be signed with.
 * :param options.fetchImpl: fetch, or a stand-in for tests.
 * :param options.timeoutMs: How long to wait for it.
 * :return: The verified list, or null when it cannot be read or does not verify.
 */
export async function fetchRecallList({ url = RECALLS_URL, publicKey = AGENT_CUSTOMS_KEY, fetchImpl = globalThis.fetch, timeoutMs = 5000 } = {}) {
  if (typeof fetchImpl !== "function") return null;
  const controller = typeof AbortController === "function" ? new AbortController() : null;
  const timer = controller ? setTimeout(() => controller.abort(), timeoutMs) : null;
  try {
    // No cookies and no referrer: the list's host does not learn which site the visitor is on.
    const response = await fetchImpl(url, { credentials: "omit", referrerPolicy: "no-referrer", cache: "no-cache", signal: controller?.signal });
    if (!response?.ok) return null;
    const text = await response.text();
    if (text.length > MAX_LIST_BYTES) return null;
    const check = await verifyRecallList(JSON.parse(text), publicKey);
    return check.valid ? check.list : null;
  } catch {
    return null;
  } finally {
    if (timer) clearTimeout(timer);
  }
}

/** A recall date as "9 Dec 2026". */
export function recallDate(iso) {
  const d = new Date(`${String(iso ?? "").slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? "" : `${d.getUTCDate()} ${MONTHS[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
}

/** Why a network was recalled, in Agent Customs' words. */
export function recallReason(recall) {
  return RECALL_REASONS[recall?.reason] || "Agent Customs recalled it";
}

/**
 * A report as it reads once its network is recalled. The rules' own verdict is kept in
 * report.recall.rulesStamp.
 *
 * :param report: A report from analyzeNetwork or inspectNetworkUrl.
 * :param recall: The network's recall, or null.
 * :return: The report, unchanged when there is no recall.
 */
export function applyRecall(report, recall) {
  if (!report || !recall) return report;
  const rulesStamp = report.recall ? report.recall.rulesStamp : report.failure ? "" : report.verdict.stamp;
  const entry = { network: recall.network, reason: recall.reason, recalledAt: recall.recalledAt };
  const date = recallDate(entry.recalledAt);
  const onFiles = rulesStamp ? ` On its files alone it inspects as ${rulesStamp}.` : "";
  return {
    ...report,
    recall: { ...entry, rulesStamp },
    verdict: { ...VERDICTS.RECALLED, summary: `Recalled${date ? ` on ${date}` : ""}: ${recallReason(entry)}.${onFiles} Do not let it run.` },
  };
}

/**
 * The guard's report for a recalled partner it refused without contacting it, in the same
 * shape as an inspection report.
 *
 * :param url: The partner network's address.
 * :param recall: Its recall.
 * :return: The report.
 */
export function recallReport(url, recall) {
  let host = "";
  let origin = "";
  let base = "";
  let network = "";
  try {
    const u = new URL(url);
    host = u.host;
    origin = u.origin;
    const parts = u.pathname.split("/").filter(Boolean);
    network = parts.pop() || "";
    base = `${origin}${parts.length ? `/${parts.join("/")}` : ""}`;
  } catch { /* keep blank */ }
  return applyRecall({
    tool: "Agent Customs", inspectedAt: new Date().toISOString(),
    target: { url, base, origin, host, network },
    identity: { brand: "", description: "", frontMan: "", agents: [], hash: "", linksHash: "", short: "", model: "" },
    verdict: { ...VERDICTS.RECALLED, summary: "" },
    counts: { critical: 0, high: 0, medium: 0, low: 0, info: 0 },
    conformance: { passed: 0, warned: 0, failed: 0, total: 0, score: 0, checks: [] },
    findings: [], itinerary: [], privacy: [], budget: {}, drift: null, conditions: [], snapshot: null,
    protocol: "open-agentic-web", failure: true,
  }, recall);
}

/**
 * The address of a prefilled recall request for one partner (the form in
 * .github/ISSUE_TEMPLATE/recall-site.yml). Only the partner's address goes into it.
 *
 * :param network: The partner network's address.
 * :return: The GitHub address, or "" for an address that is not https.
 */
export function recallRequestUrl(network) {
  const key = recallKey(network);
  if (!key.startsWith("https://")) return "";
  const params = new URLSearchParams({ template: "recall-site.yml", title: `Recall: ${new URL(key).host}`, network: key });
  return `${NEW_RECALL_REQUEST}?${params}`;
}
