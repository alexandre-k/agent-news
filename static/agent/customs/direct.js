// direct.js: the guard for partner calls that a page's own code makes, outside the chat.
//
//   import { ActionBridgeClient } from "./runtime/action-transport.js";
//   const partner = await guard.openPartner("https://partner.example/their_network", { ActionBridgeClient });
//   const result = await partner.call("their_action", { some: "argument" });
//
// The chat agent reaches a partner's website actions through the runtime, which the guard
// wraps. A button can also call them straight through the kit's ActionBridgeClient. That call
// never passes the runtime, so the guard did not see it. openPartner gives it the agent's
// checks, in the agent's order (engine.resolveRemote):
//
//   1. the page's own allowed_peers, as the runtime checks them;
//   2. the recall list, before the partner is contacted;
//   3. the inspection of the partner's published network, with the same policy, dialog,
//      approved version and notice. A network that changed since it was approved is held for
//      the visitor;
//   4. Lock 1 on each call: a card number, IBAN or secret in the arguments is kept out;
//   5. Lock 2 on each answer: an unsafe answer is blocked and never reaches the page.
//
// The bridge opens only after steps 1 to 3 pass, and each call opens its own, as the runtime
// does. The page still asks the visitor first, as the chat's consent card does: step 3 reads
// the partner's public files. Call openPartner again for each new visitor request, so a change
// to the partner's files is caught before its next call.
//
// The canary lock is not used here: it watches what a model writes, and no model writes these
// calls.

/**
 * Open a guarded session with a partner's action bridge.
 *
 * :param address: The partner's network address, such as https://partner.example/their_network,
 *   the same address the chat and the desk use.
 * :param options.ActionBridgeClient: The kit's ActionBridgeClient (runtime/action-transport.js).
 * :param options.signal: An AbortSignal that cancels opening.
 * :param guard: What the installed guard provides: {engine, active(), refuseIfRecalled(url),
 *   admit(base, manifest, entry), checkOutgoing(value, where), checkReply(value, partner)}.
 * :return: {report, network, bridge, brand, actions, call(name, args, {slyData, signal})}
 */
export async function openPartner(address, { ActionBridgeClient, signal } = {}, guard) {
  if (typeof ActionBridgeClient !== "function") {
    throw new TypeError("Agent Customs: pass the kit's ActionBridgeClient (from runtime/action-transport.js) as an option.");
  }
  const assertOn = () => {
    if (!guard.active()) throw new Error("Agent Customs is off on this page, so the partner was not contacted.");
  };
  assertOn();
  const { engine } = guard;
  if (!engine.top?.manifest) {
    throw new Error("Agent Customs: the assistant has not started yet, so the partner was not contacted. Try again once the page has loaded.");
  }
  const { base, name } = partnerAddress(address);
  const network = `${base}/${name}`;
  const host = new URL(base).host;

  if (typeof engine._assertAllowedPeer === "function") engine._assertAllowedPeer(base, engine.top.manifest);
  await guard.refuseIfRecalled(network);
  signal?.throwIfAborted();

  const manifest = await readManifest(base, signal);
  // Fail closed, as the runtime does: only the exact network that was named.
  const entry = Array.isArray(manifest?.networks) ? manifest.networks.find((n) => n?.name === name) : null;
  if (!entry) throw new Error(`No published network named '${name}' at ${host}, so it was not contacted.`);
  // Without a bridge there is nothing to call, so nothing is inspected or approved either.
  const bridge = bridgeAddress(base, manifest);
  const brand = typeof manifest.brand === "string" ? manifest.brand : host;

  const report = await guard.admit(base, manifest, entry);
  assertOn();
  signal?.throwIfAborted();

  // Read the actions this partner offers this page, as the runtime does when it lists them.
  const catalog = await withBridge(ActionBridgeClient, bridge, brand, null, signal, async (client) => {
    try { await client.connect(false, signal); } catch { await client.connect(true, signal); } // a page that refuses framing opens in a window the visitor clicks
    return client.request("catalog");
  });
  if (!Array.isArray(catalog) || catalog.length > 100) throw new Error(`${host} sent an invalid list of actions.`);

  return Object.freeze({
    report, network, bridge, brand, actions: catalog,
    /**
     * Call one of the partner's actions.
     *
     * :return: The partner's answer, unchanged, once Lock 2 has passed it. Use it as data:
     *   never as HTML or code.
     */
    async call(action, args = {}, { slyData = {}, signal: callSignal = signal } = {}) {
      assertOn();
      const definition = catalog.find((d) => d?.name === action);
      if (!definition) throw new Error(`${host} does not offer the action "${action}" to this page.`);
      guard.checkOutgoing([args, slyData], `this request to ${host}`);
      // Actions that change something run in a window the visitor approves on the partner's site.
      const popup = definition.effect !== "read" || definition.availability === "top-level";
      const answer = await withBridge(ActionBridgeClient, bridge, brand, popup, callSignal, (client) =>
        client.request("execute", { name: action, args, requestId: requestId(), slyData }));
      return guard.checkReply(answer, { host, base, network });
    },
  });
}

// The folder and network name of an address, read as engine.resolveRemote reads it.
function partnerAddress(address) {
  let url;
  try { url = new URL(String(address ?? "").trim()); } catch { url = null; }
  if (!url || !["http:", "https:"].includes(url.protocol) || url.username || url.password) {
    throw new Error("Agent Customs: give the partner's network address, such as https://partner.example/their_network.");
  }
  const name = url.pathname.split("/").filter(Boolean).pop();
  if (!name) throw new Error("Agent Customs: the address names no network. Add the network's name, as in https://partner.example/their_network.");
  return { base: new URL("./", url).href.replace(/\/$/, ""), name: decodeURIComponent(name) };
}

async function readManifest(base, signal) {
  const url = `${base}/agent-manifest.json`;
  const response = await fetch(url, { signal });
  if (!response.ok) throw new Error(`Could not read ${url} (${response.status}), so the partner was not contacted.`);
  return response.json();
}

// The bridge must live on the partner's own site, as the runtime requires (sameOriginAsset).
function bridgeAddress(base, manifest) {
  const host = new URL(base).host;
  const path = manifest?.actions?.version === 1 ? manifest.actions.bridge : null;
  if (typeof path !== "string" || !path) throw new Error(`${host} publishes no action bridge, so there is nothing to call.`);
  const url = new URL(path, `${base}/`);
  if (!["http:", "https:"].includes(url.protocol) || url.origin !== new URL(base).origin || url.username || url.password) {
    throw new Error(`${host} points its action bridge at another site, so it was not contacted.`);
  }
  return url.href;
}

// Open a bridge, use it and close it, also when the signal cancels it. popup null leaves
// connecting to use().
async function withBridge(ActionBridgeClient, bridge, brand, popup, signal, use) {
  signal?.throwIfAborted();
  const client = new ActionBridgeClient(bridge, brand);
  const abort = () => client.dispose();
  signal?.addEventListener("abort", abort, { once: true });
  try {
    if (popup !== null) await client.connect(popup, signal);
    signal?.throwIfAborted();
    return await use(client);
  } finally {
    signal?.removeEventListener("abort", abort);
    client.dispose();
  }
}

function requestId() {
  return globalThis.crypto?.randomUUID?.() || `${Date.now()}-${Math.random().toString(36).slice(2)}`;
}
