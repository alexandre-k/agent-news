// element.js - <connect-llm-provider>, "Choose your AI": sign in with an AI account over OAuth.
//
// After the Stitch screens: one tile per provider with its own Connect button, a notice
// for what a sign-in came to, the connected tile (model, limit, test, disconnect), and
// the setups saved in this browser.
//
// Builds its DOM with createElement only (no innerHTML), so it works under Trusted
// Types and a strict Content Security Policy. Its styles are a constructed stylesheet.
// A host page can add its own cards around the sign-in card with slot="before-account"
// and slot="after-account" (for example disabled "Coming soon" options).

import { STRINGS, fill, messageFor } from "./strings.js";
import { sharedSheet, CSS } from "./styles.js";
import { createStore, keyHint } from "./store.js";
import { defaultProviders, providerForKey } from "./providers.js";
import { availability, finishSignIn, hasPendingSignIn, signInHost, startSignIn, testConnection } from "./connect.js";

const SVG = "http://www.w3.org/2000/svg";
const ICONS = {
  account: "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm0 4a3 3 0 1 1 0 6 3 3 0 0 1 0-6zm0 14.2a7.2 7.2 0 0 1-6-3.22c.03-1.99 4-3.08 6-3.08s5.97 1.09 6 3.08a7.2 7.2 0 0 1-6 3.22z",
  open: "M19 19H5V5h7V3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14c1.1 0 2-.9 2-2v-7h-2v7zM14 3v2h3.59l-9.83 9.83 1.41 1.41L19 6.41V10h2V3h-7z",
  error: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm1 15h-2v-2h2v2zm0-4h-2V7h2v6z",
  check: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm-2 15-5-5 1.41-1.41L10 14.17l7.59-7.59L19 8l-9 9z",
  lock: "M18 8h-1V6A5 5 0 0 0 7 6v2H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V10a2 2 0 0 0-2-2zm-6 9a2 2 0 1 1 0-4 2 2 0 0 1 0 4zm3.1-9H8.9V6a3.1 3.1 0 0 1 6.2 0v2z",
  saved: "M19 18l2 1V3a2 2 0 0 0-2-2H8.99A2 2 0 0 0 7 3h10a2 2 0 0 1 2 2v13zM15 5H5a2 2 0 0 0-2 2v16l7-3 7 3V7a2 2 0 0 0-2-2z",
  info: "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm1 15h-2v-6h2v6zm0-8h-2V7h2v2z",
  more: "M16.59 8.59 12 13.17 7.41 8.59 6 10l6 6 6-6z",
};

function icon(name) {
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("class", "ico");
  svg.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(SVG, "path");
  path.setAttribute("d", ICONS[name]);
  svg.append(path);
  return svg;
}

function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k === "class") el.className = v;
    else if (k === "text") el.textContent = v;
    else if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
    else if (k in el && typeof v !== "string") el[k] = v;
    else el.setAttribute(k, v === true ? "" : String(v));
  }
  for (const kid of kids.flat()) if (kid !== null && kid !== undefined && kid !== false) el.append(kid);
  return el;
}

const hostOf = (url) => { try { return new URL(url).host; } catch { return url || ""; } };
const markOf = (p) => p.mark || (p.name.match(/[A-Z]/g) || [p.name[0] || "?"]).slice(0, 2).join("");
let uid = 0;

export class ConnectLlmProviderElement extends HTMLElement {
  static get observedAttributes() { return ["site-name"]; }

  constructor() {
    super();
    this._root = this.attachShadow({ mode: "open" });
    const sheet = sharedSheet();
    if (sheet) this._root.adoptedStyleSheets = [sheet];
    else this._root.append(h("style", { text: CSS })); // very old browsers only
    this._providers = defaultProviders();
    this._store = createStore();
    this._strings = STRINGS;
    this._id = `clp${++uid}`;
    this._busy = "";      // id of the provider whose sign-in is running
    this._signIn = null;
    this._notice = null;  // { tone: "ok"|"info"|"bad", title?, text, retry? }
    this._regions = {};
    this._test = null;
    this._models = {};
    this._limits = {};
    this._confirmClear = false;
    this._tested = "";
  }

  /** The sign-in providers to offer (see providers.js). */
  get providers() { return this._providers; }
  set providers(v) { this._providers = Array.isArray(v) ? v : []; this._render(); }
  /** Where setups are kept (createStore()). */
  get store() { return this._store; }
  set store(v) { if (v) { this._store = v; this._test = null; this._render(); } }
  /** Overrides for any text in strings.js. */
  get strings() { return this._strings; }
  set strings(v) { this._strings = { ...STRINGS, ...(v || {}) }; this._render(); }

  connectedCallback() {
    this._render();
    // Finish a sign-in here if the host page did not do it at boot.
    if (hasPendingSignIn() && !this.hasAttribute("no-auto-finish")) {
      finishSignIn({ providers: this._providers, store: this._store }).then((r) => r && r.status !== "relayed" && this.showResult(r, { apply: true }));
    }
  }

  attributeChangedCallback() { if (this.isConnected) this._render(); }

  t(key, vars) { return fill(this._strings[key] ?? STRINGS[key] ?? key, vars); }

  /**
   * Show what a sign-in came to, e.g. the result of finishSignIn() run at page boot.
   * A connected result applies the setup (llm-apply) unless `apply` is false, as when
   * the page already booted with it.
   * @param {import("./connect.js").SignInResult} result
   * @param {{apply?: boolean}} [opts]
   */
  showResult(result, { apply = true } = {}) {
    if (!result || result.status === "relayed") return;
    this._signIn = null;
    this._busy = "";
    const prov = this._provider(result.providerId);
    const name = prov?.name || result.providerId || "";
    this.dispatchEvent(new CustomEvent("llm-signin", { bubbles: true, composed: true, detail: { status: result.status, providerId: result.providerId, code: result.code } }));
    if (result.status === "connected") {
      this._notice = { tone: "ok", text: this.t("noticeConnected", { name }) };
      this._test = null;
      this._render();
      this._runTest();
      if (apply) this._applied(result.profile);
      return;
    }
    const code = result.code || "unknown";
    this._notice = code === "cancelled"
      ? { tone: "info", text: this.t("noticeCancelled", { name }), retry: result.providerId }
      : { tone: "bad", title: this.t("failedTitle", { name }), text: messageFor(code, { name, site: this._site(prov), reason: result.reason || "no reason given" }, this._strings), retry: result.providerId };
    this._render();
    this._root.getElementById(`${this._id}-retry`)?.focus();
  }

  // ── state ───────────────────────────────────────────────────────────────────

  _provider(id) { return this._providers.find((p) => p.id === id) || null; }
  _site(p) { return p ? p.site || signInHost(p, this._regions[p.id]) : ""; }

  _activeProfile() {
    const a = this._store.active();
    if (!a || !(a.key || a.router)) return null;
    return this._store.load().profiles.find((p) => p.router === a.router && p.key === a.key && p.model === a.model) || null;
  }
  _providerOf(profile) {
    if (!profile) return null;
    return this._provider(profile.provider) || providerForKey(this._providers, profile.key);
  }
  _connectedProfile() {
    const p = this._activeProfile();
    return p && this._providerOf(p) ? p : null;
  }

  _public(profile) {
    if (!profile) return null;
    const { key, ...rest } = profile;
    return { ...rest, hasKey: !!key, keyHint: keyHint(key) };
  }

  // A setup was chosen: tell the host. The key itself is never in an event.
  _applied(profile) {
    const ev = new CustomEvent("llm-apply", { bubbles: true, composed: true, cancelable: true, detail: { setup: this._public(profile) } });
    if (this.dispatchEvent(ev) && this.hasAttribute("reload")) location.reload();
  }

  // ── actions ─────────────────────────────────────────────────────────────────

  /** Start the sign-in for one provider (its tile's Connect button). */
  _connect(id) {
    const p = this._provider(id);
    if (!p || !availability(p).ok) return;
    this._signIn?.cancel();
    this._notice = null;
    this._busy = p.id;
    this._signIn = startSignIn(p, { regionId: this._regions[p.id], siteName: this.getAttribute("site-name") || "", store: this._store });
    this._render();
    this._root.getElementById(`${this._id}-cancel`)?.focus();
    const handle = this._signIn;
    handle.done.then((r) => { if (this._signIn === handle) this.showResult(r); });
  }

  _cancel() {
    const id = this._busy;
    this._signIn?.cancel();
    this._signIn = null;
    this._busy = "";
    this._render();
    this._root.getElementById(`${this._id}-go-${id}`)?.focus();
  }

  _disconnect() {
    const p = this._connectedProfile();
    if (p) {
      this._store.remove(p.id);
      this.dispatchEvent(new CustomEvent("llm-remove", { bubbles: true, composed: true, detail: { id: p.id, wasActive: true } }));
    }
    this._test = null;
    this._notice = null;
    this._render();
  }

  _use(profile) {
    this._store.select(profile.id);
    this._store.applyToTab(profile);
    this._test = null;
    this._notice = null;
    this._render();
    if (this._providerOf(profile)) this._runTest();
    this._applied(profile);
  }

  _setModel(model) {
    const p = this._connectedProfile();
    if (!p || !model || model === p.model) return;
    const next = this._store.upsert({ ...p, model }, { select: true });
    this._store.applyToTab(next);
    this._render();
    this._applied(next);
  }

  async _runTest() {
    const p = this._connectedProfile();
    if (!p) return;
    const prov = this._providerOf(p);
    this._tested = p.id;
    this._test = { state: "busy", text: this.t("testing") };
    this._paintTest();
    const r = await testConnection(p.router, p.key);
    if (this._connectedProfile()?.id !== p.id) return;
    if (r.ok) {
      this._test = { state: "ok", text: this.t("testOk") };
      if (r.models.length) this._models[p.id] = r.models;
    } else {
      const vars = { name: prov?.name || p.name, status: r.status, host: hostOf(p.router) };
      this._test = { state: "bad", text: this.t(r.reason === "refused" ? "testRefused" : r.reason === "http" ? "testHttp" : "testUnreachable", vars) };
    }
    if (prov?.describeKey && !(p.id in this._limits)) {
      this._limits[p.id] = null;
      prov.describeKey({ key: p.key, router: p.router, fetch: globalThis.fetch.bind(globalThis) }).then((d) => {
        if (d?.limit) { this._limits[p.id] = d.limit; this._render(); }
      }).catch(() => {});
    }
    this._render();
  }

  _paintTest() {
    const box = this._root.getElementById(`${this._id}-result`);
    const btn = this._root.getElementById(`${this._id}-test`);
    if (!box) return;
    const t = this._test;
    box.hidden = !t;
    if (t) {
      box.dataset.state = t.state;
      box.replaceChildren(t.state === "ok" ? icon("check") : t.state === "bad" ? icon("error") : h("span", { class: "spin", "aria-hidden": "true" }), h("span", { text: t.text }));
    }
    if (btn) { btn.disabled = t?.state === "busy"; btn.textContent = t?.state === "busy" ? this.t("testing") : this.t("test"); }
  }

  // ── rendering ───────────────────────────────────────────────────────────────

  _render() {
    if (!this.isConnected) return;
    const focused = this._root.activeElement?.id;
    const on = this._connectedProfile();
    if (on && this._tested !== on.id && !this._test) queueMicrotask(() => this._runTest());
    const wrap = h("div", { class: "wrap" },
      this._noticeBox(),
      this.hasAttribute("hide-header") ? null : this._head(),
      h("slot", { name: "before-account" }),
      this._card(),
      h("slot", { name: "after-account" }),
      this.hasAttribute("hide-saved") ? null : this._saved(),
      this.hasAttribute("hide-footer") ? null : h("div", { class: "foot" }, icon("lock"), h("p", { text: this.t("privacy") })));
    this._root.replaceChildren(...[...this._root.childNodes].filter((n) => n.nodeName === "STYLE"), wrap);
    this._paintTest();
    if (focused) this._root.getElementById(focused)?.focus();
  }

  _noticeBox() {
    const n = this._notice;
    if (!n) return null;
    const retry = n.retry && this._provider(n.retry);
    return h("div", { class: "notice", "data-tone": n.tone, role: n.tone === "bad" ? "alert" : "status", "aria-live": "polite" },
      h("div", { class: "msg" }, icon(n.tone === "ok" ? "check" : n.tone === "bad" ? "error" : "info"),
        h("span", {}, n.title ? h("b", { text: n.title }) : null, n.text)),
      retry ? h("button", { type: "button", class: "link accent", id: `${this._id}-retry`, disabled: !availability(retry).ok, text: this.t("tryAgain"), onclick: () => this._connect(retry.id) }) : null);
  }

  _head() {
    return h("div", { class: "head" },
      h("h2", { text: this.t("title") }),
      h("p", { class: "sub", text: this.t("subtitle") }),
      this._status());
  }

  // "Connecting to {name}…" with the name in bold.
  _withName(key, name) {
    const [before, after = ""] = (this._strings[key] ?? STRINGS[key]).split("{name}");
    return [before, h("b", { text: name }), after];
  }

  _status() {
    const line = (state, ...kids) => h("div", { class: "status", role: "status", "aria-live": "polite", "data-state": state }, ...kids);
    const row = (...kids) => h("div", { class: "r" }, h("span", { class: "dot", "aria-hidden": "true" }), h("span", {}, ...kids));
    if (this._busy) return line("busy", row(...this._withName("statusConnecting", this._provider(this._busy)?.name || "")));
    const p = this._activeProfile();
    if (!p) return line("none", row(h("b", { text: this.t("statusNone") })));
    const prov = this._providerOf(p);
    const bits = [p.model ? h("span", { class: "mono", text: p.model }) : null,
      h("span", { class: "mono", text: p.key ? this.t("keyEnding", { hint: keyHint(p.key) }) : this.t("noKey") }),
      h("span", {}, `${this.t("goesTo")} `, h("span", { class: "mono", text: hostOf(p.router) }))].filter(Boolean);
    return line("on",
      row(`${this.t("statusInUse")} `, h("b", { text: prov?.name || p.name }), ...bits.flatMap((b) => [" · ", b])),
      prov?.manageUrl ? h("a", { href: prov.manageUrl, target: "_blank", rel: "noopener noreferrer" }, `${this.t("manageKey", { name: prov.name })} ↗`) : null);
  }

  _card() {
    const titleId = `${this._id}-acct`;
    return h("section", { class: "card", "aria-labelledby": titleId },
      h("div", { class: "top" }, icon("account"), h("div", {}, h("h3", { class: "t", id: titleId, text: this.t("accountTitle") }), h("p", { class: "d", text: this.t("accountDesc") }))),
      h("div", { class: "flow" },
        h("ul", { class: "tiles", "aria-label": this.t("providersLabel") }, this._providers.map((p) => this._tile(p))),
        h("p", { class: "note", text: this.t("backHere") })));
  }

  _tile(p) {
    const conn = this._connectedProfile();
    const on = !!conn && this._providerOf(conn)?.id === p.id;
    const busy = this._busy === p.id;
    const av = availability(p);
    const goId = `${this._id}-go-${p.id}`;
    const go = busy
      ? h("button", { type: "button", class: "go", id: goId, "aria-busy": "true", disabled: true }, h("span", { class: "spin", "aria-hidden": "true" }), h("span", { text: this.t("connecting") }))
      : h("button", { type: "button", class: "go", id: goId, disabled: !av.ok || !!this._busy, "aria-label": this.t("connectTo", { name: p.name }),
        text: on ? this.t("connectAgain") : this.t("connect"), onclick: () => this._connect(p.id) });
    let regions = null;
    if (p.regions?.length > 1) {
      const current = this._regions[p.id] || p.regions[0].id;
      regions = h("div", { class: "regions", role: "group", "aria-label": this.t("regionLabel", { name: p.name }) },
        p.regions.map((r) => h("button", { type: "button", id: `${this._id}-r-${p.id}-${r.id}`, "aria-pressed": r.id === current ? "true" : "false", disabled: busy,
          text: this._strings[`region.${r.id}`] ?? r.label, onclick: () => { this._regions[p.id] = r.id; this._render(); } })));
    }
    // A provider's own words can be translated too: strings["otari.by"], ["otari.fact"], ["region.eu"].
    const by = this._strings[`${p.id}.by`] ?? p.by;
    const pf = this._strings[`${p.id}.fact`] ?? p.fact;
    const fact = [pf ? `${pf.replace(/[.。]$/, "")}${/[\u3000-\u9fff]/.test(pf) ? "。" : "."}` : "", p.kind === "popup" ? this.t("opensWindow") : ""].filter(Boolean).join(" ");
    const why = av.ok ? "" : this.t(av.reason === "framed" ? "unavailableFramed" : av.reason === "insecure" ? "unavailableInsecure" : "unavailablePopup");
    return h("li", { class: `tile${on ? " on" : ""}${busy ? " busy" : ""}`, "data-provider": p.id },
      h("div", { class: "r1" },
        h("div", { class: "who" }, h("span", { class: "mark", "aria-hidden": "true", text: markOf(p) }),
          h("div", { class: "nm" },
            h("span", { class: "n" }, h("span", { text: p.name }), on ? h("span", { class: "badge ok", text: this.t("connected") }) : null),
            by ? h("span", { class: "by", text: by }) : null)),
        go),
      fact ? h("p", { class: "note", text: fact }) : null,
      regions,
      why ? h("p", { class: "why", text: why }) : null,
      busy ? this._waiting(p) : null,
      on && !busy ? this._details(conn, p) : null);
  }

  _waiting(p) {
    return h("div", { class: "wait" },
      h("p", { text: this.t("waitingText", { site: this._site(p) }) }),
      h("div", { class: "actions" },
        h("button", { type: "button", class: "small", id: `${this._id}-again`, onclick: () => this._signIn?.reopen() }, h("span", { text: this.t("openAgain") }), icon("open")),
        h("button", { type: "button", class: "quiet small", id: `${this._id}-cancel`, text: this.t("cancel"), onclick: () => this._cancel() })));
  }

  _details(p, prov) {
    const models = [...new Set([p.model, ...(this._models[p.id] || [])].filter(Boolean))];
    const limit = this._limits[p.id];
    const selId = `${this._id}-model`;
    return h("div", { class: "more" },
      limit ? h("p", { class: "lim" }, `${this.t("limit")} `, h("b", { text: limit })) : null,
      h("label", { class: "field", for: selId }, this.t("model"),
        h("span", { class: "sel" },
          h("select", { id: selId, onchange: (e) => this._setModel(e.target.value) }, models.map((m) => h("option", { value: m, text: m, selected: m === p.model }))),
          icon("more"))),
      h("p", { class: "result", id: `${this._id}-result`, role: "status", "aria-live": "polite", hidden: true }),
      h("div", { class: "actions" },
        h("button", { type: "button", id: `${this._id}-test`, text: this.t("test"), onclick: () => this._runTest() }),
        h("button", { type: "button", class: "danger", id: `${this._id}-disconnect`, text: this.t("disconnect"), onclick: () => this._disconnect() })));
  }

  _saved() {
    const { profiles } = this._store.load();
    const active = this._activeProfile();
    const head = h("div", { class: "h" }, h("h3", { id: `${this._id}-saved` }, icon("saved"), h("span", { text: this.t("savedTitle") })));
    const list = h("ul", {}, profiles.map((p) => {
      const on = !!active && active.id === p.id;
      const prov = this._providerOf(p);
      const limit = this._limits[p.id];
      const where = [p.model, prov?.site || hostOf(p.router), p.key ? this.t("keyEnding", { hint: keyHint(p.key) }) : this.t("noKey"), limit ? this.t("savedLimit", { limit }) : ""].filter(Boolean).join(" · ");
      return h("li", { class: `item${on ? " on" : ""}` },
        h("div", { class: "info" },
          h("span", { class: "n" }, p.name, on ? h("span", { class: "badge ok", text: this.t("savedInUse") }) : null),
          h("span", { class: "s", text: where })),
        h("div", { class: "acts" },
          on ? null : h("button", { type: "button", class: "small", "aria-label": this.t("savedUseLabel", { name: p.name }), text: this.t("savedUse"), onclick: () => this._use(p) }),
          h("button", { type: "button", class: "danger small", "aria-label": this.t("savedRemoveLabel", { name: p.name }), text: this.t("savedRemove"),
            onclick: () => {
              this._store.remove(p.id);
              if (on) this._test = null;
              this._render();
              this.dispatchEvent(new CustomEvent("llm-remove", { bubbles: true, composed: true, detail: { id: p.id, wasActive: on } }));
            } })));
    }));
    const forget = !profiles.length ? null : this._confirmClear
      ? h("div", { class: "confirm", role: "group", "aria-labelledby": `${this._id}-clear-q` },
        h("span", { id: `${this._id}-clear-q`, text: this.t("clearConfirm") }),
        h("button", { type: "button", class: "danger small", id: `${this._id}-clear-yes`, text: this.t("clearYes"),
          onclick: () => {
            this._confirmClear = false;
            this._store.clear();
            this._test = null;
            this._notice = null;
            this._render();
            this.dispatchEvent(new CustomEvent("llm-remove", { bubbles: true, composed: true, detail: { id: "*", wasActive: true } }));
          } }),
        h("button", { type: "button", class: "quiet small", text: this.t("clearNo"), onclick: () => { this._confirmClear = false; this._render(); this._root.getElementById(`${this._id}-clear`)?.focus(); } }))
      : h("button", { type: "button", class: "link forget", id: `${this._id}-clear`, text: this.t("forgetAll"),
        onclick: () => { this._confirmClear = true; this._render(); this._root.getElementById(`${this._id}-clear-yes`)?.focus(); } });
    return h("section", { class: "saved", "aria-labelledby": `${this._id}-saved` },
      head, profiles.length ? list : h("p", { class: "empty", text: this.t("savedEmpty") }), forget);
  }
}

/** Register <connect-llm-provider> (or another tag name). Safe to call twice. */
export function defineConnectLlmProvider(tag = "connect-llm-provider") {
  if (!customElements.get(tag)) customElements.define(tag, class extends ConnectLlmProviderElement {});
  return customElements.get(tag);
}
