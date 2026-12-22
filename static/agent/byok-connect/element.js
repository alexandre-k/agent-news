// element.js - <byok-connect>, the "Choose your AI" panel.
//
// Builds its DOM with createElement only (no innerHTML), so it works under Trusted
// Types and a strict Content Security Policy. Its styles are a constructed stylesheet.

import { STRINGS, fill } from "./strings.js";
import { sharedSheet, CSS } from "./styles.js";
import { createStore, guessName, keyHint } from "./store.js";
import { defaultProviders, OWN_MODEL_PRESETS, providerForKey } from "./providers.js";
import { availability, checkAddress, finishSignIn, hasPendingSignIn, startPopup, startRedirect, testConnection } from "./connect.js";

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
let uid = 0;

export class ByokConnectElement extends HTMLElement {
  static get observedAttributes() { return ["site-name", "builtin", "builtin-active", "site-model"]; }

  constructor() {
    super();
    this._root = this.attachShadow({ mode: "open" });
    const sheet = sharedSheet();
    if (sheet) this._root.adoptedStyleSheets = [sheet];
    else this._root.append(h("style", { text: CSS })); // very old browsers only
    this._providers = defaultProviders();
    this._store = createStore();
    this._strings = STRINGS;
    this._presets = OWN_MODEL_PRESETS;
    this._id = `byok${++uid}`;
    this._choice = null;
    this._busy = "";
    this._regions = {};
    this._test = null;
  }

  /** The sign-in providers to offer (see providers.js). */
  get providers() { return this._providers; }
  set providers(v) { this._providers = Array.isArray(v) ? v : []; this._render(); }
  /** Where setups are kept (createStore()). */
  get store() { return this._store; }
  set store(v) { if (v) { this._store = v; this._render(); } }
  /** Overrides for any text in strings.js. */
  get strings() { return this._strings; }
  set strings(v) { this._strings = { ...STRINGS, ...(v || {}) }; this._render(); }
  /** Presets for "Use my own model". */
  get presets() { return this._presets; }
  set presets(v) { this._presets = Array.isArray(v) ? v : OWN_MODEL_PRESETS; this._render(); }

  connectedCallback() {
    this._render();
    // Finish a redirect sign-in here if the host page did not do it at boot.
    if (hasPendingSignIn() && !this.hasAttribute("no-auto-finish")) {
      finishSignIn({ providers: this._providers, store: this._store }).then((r) => r && this.showResult(r));
    }
  }

  attributeChangedCallback() { if (this.isConnected) this._render(); }

  t(key, vars) { return fill(this._strings[key] ?? STRINGS[key] ?? key, vars); }

  /**
   * Show what a sign-in came to, e.g. the result of finishSignIn() run at page boot.
   * A connected result also applies the setup (byok-apply), unless `apply` is false,
   * as when the page already booted with it.
   * @param {import("./connect.js").SignInResult} result
   * @param {{apply?: boolean}} [opts]
   */
  showResult(result, { apply = true } = {}) {
    if (!result) return;
    const p = this._providers.find((x) => x.id === result.providerId);
    const name = p?.name || result.providerId;
    this._choice = "account";
    this._busy = "";
    this._render();
    if (result.status === "connected") {
      this._message("ok", this.t("msgConnected", { name }));
      this.dispatchEvent(new CustomEvent("byok-signin", { bubbles: true, composed: true, detail: { status: result.status, providerId: result.providerId } }));
      if (apply) this._apply(result.profile, { already: true });
      else { this.removeAttribute("builtin-active"); this._render(); this._message("ok", this.t("msgConnected", { name })); }
    } else {
      const text = result.status === "cancelled"
        ? this.t("msgCancelled", { name })
        : result.reason === "popup-blocked" ? this.t("msgPopupBlocked", { name }) : this.t("msgFailed", { name, reason: result.reason || "unknown error" });
      this._message(result.status === "cancelled" ? "" : "bad", text, p ? { label: this.t("tryAgain"), run: () => this._connect(p) } : null);
      this.dispatchEvent(new CustomEvent("byok-signin", { bubbles: true, composed: true, detail: { status: result.status, providerId: result.providerId, reason: result.reason } }));
    }
  }

  // ── state helpers ───────────────────────────────────────────────────────────

  _builtinOn() { return this.hasAttribute("builtin"); }
  _builtinActive() { return this._builtinOn() && this.hasAttribute("builtin-active"); }
  _active() {
    if (this._builtinActive()) return null;
    const a = this._store.active();
    return a && (a.key || a.router) ? a : null;
  }
  _activeProfile() {
    const a = this._active();
    if (!a) return null;
    return this._store.load().profiles.find((p) => p.router === a.router && p.key === a.key && p.model === a.model) || { name: guessName(a), ...a };
  }
  _providerOf(profile) {
    if (!profile) return null;
    return this._providers.find((p) => p.id === profile.provider) || providerForKey(this._providers, profile.key);
  }

  // Safe copy for events: never the key itself.
  _public(profile) {
    if (!profile) return null;
    const { key, ...rest } = profile;
    return { ...rest, hasKey: !!key, keyHint: keyHint(key) };
  }

  _apply(profile, { already = false } = {}) {
    if (!already) {
      if (profile?.id) this._store.select(profile.id);
      this._store.applyToTab(profile);
    }
    this.removeAttribute("builtin-active");
    const ev = new CustomEvent("byok-apply", { bubbles: true, composed: true, cancelable: true, detail: { mode: "own", setup: this._public(profile) } });
    this._render();
    if (this.dispatchEvent(ev) && this.hasAttribute("reload")) location.reload();
  }

  _applyBuiltin() {
    this._store.select("");
    // An empty router pinned to the tab means "no key here": the site's own model.
    this._store.applyToTab({ key: "", router: "", model: "" });
    this.setAttribute("builtin-active", "");
    this._message("ok", this.t("msgBuiltin"));
    const ev = new CustomEvent("byok-apply", { bubbles: true, composed: true, cancelable: true, detail: { mode: "builtin", setup: null } });
    this._render();
    if (this.dispatchEvent(ev) && this.hasAttribute("reload")) location.reload();
  }

  _message(tone, text, action = null) {
    this._msg = { tone, text, action };
    const box = this._root.querySelector(".msg");
    if (box) this._fillMessage(box);
  }

  _fillMessage(box) {
    const m = this._msg;
    box.hidden = !m;
    if (!m) return;
    box.dataset.tone = m.tone || "";
    box.replaceChildren(h("span", { text: m.text }), m.action ? h("button", { type: "button", class: "text", text: m.action.label, onclick: m.action.run }) : null);
  }

  async _connect(provider) {
    const region = this._regions[provider.id];
    this._msg = null;
    this._busy = provider.id;
    this._render();
    try {
      if (provider.kind === "redirect") {
        await startRedirect(provider, { regionId: region, siteName: this.getAttribute("site-name") || "" });
        return; // the page is leaving
      }
      const result = await startPopup(provider, { store: this._store });
      this.showResult(result);
    } catch (e) {
      this._busy = "";
      this.showResult({ providerId: provider.id, status: "failed", reason: e.message });
    }
  }

  // ── rendering ───────────────────────────────────────────────────────────────

  _render() {
    if (!this.isConnected) return;
    const focused = this._root.activeElement?.id;
    const own = this._ownDraft();
    if (!this._choice) this._choice = this._initialChoice();
    const site = this.getAttribute("site-name") || "this site";
    const wrap = h("div", { class: "wrap" },
      h("div", {}, h("h2", { text: this.t("title") }), h("p", { class: "sub", text: this.t("subtitle") })),
      this._statusLine(),
      h("div", { class: "msg", role: "status", "aria-live": "polite" }),
      h("fieldset", { class: "choices" },
        h("legend", { class: "sr", text: this.t("choiceLegend") }),
        this._builtinOn() ? this._card("builtin", this.t("builtinTitle", { site }), this.t("builtinDesc"), h("span", { class: "badge", text: this.t("builtinBadge") }), this._builtinBody()) : null,
        this._providers.length ? this._card("account", this.t("accountTitle"), this.t("accountDesc"), null, this._accountBody()) : null,
        this._card("own", this.t("ownTitle"), this.t("ownDesc"), null, this._ownBody(own))),
      this._savedList(),
      h("p", { class: "privacy", text: this.t("privacy") }));
    this._root.replaceChildren(...[...this._root.childNodes].filter((n) => n.nodeName === "STYLE"), wrap);
    this._fillMessage(wrap.querySelector(".msg"));
    if (focused) this._root.getElementById(focused)?.focus();
  }

  _initialChoice() {
    if (this._builtinActive()) return "builtin";
    const p = this._activeProfile();
    if (p) return this._providerOf(p) && p.provider ? "account" : "own";
    return this._providers.length ? "account" : "own";
  }

  _statusLine() {
    const p = this._activeProfile();
    const line = h("div", { class: "status", role: "status", "data-state": p || this._builtinActive() ? "on" : "none" }, h("span", { class: "dot", "aria-hidden": "true" }), h("b", { text: `${this.t("inUse")}:` }));
    if (this._builtinActive()) { line.append(h("span", { text: this.t("inUseBuiltin") })); return line; }
    if (!p) { line.append(h("span", { text: this._builtinOn() ? this.t("inUseBuiltin") : this.t("inUseNone") })); return line; }
    const prov = this._providerOf(p);
    const bits = [p.name, p.model && h("span", { class: "mono", text: p.model }), p.key && this.t("key", { hint: keyHint(p.key) }), p.router && this.t("goesTo", { host: hostOf(p.router) })].filter(Boolean);
    bits.forEach((b, i) => { if (i) line.append(h("span", { class: "sep", "aria-hidden": "true", text: "·" })); line.append(typeof b === "string" ? h("span", { text: b }) : b); });
    if (prov?.manageUrl) line.append(h("a", { href: prov.manageUrl, target: "_blank", rel: "noopener noreferrer", text: `${this.t("manageKey", { name: prov.name })} ↗` }));
    return line;
  }

  _card(value, title, desc, badge, body) {
    const on = this._choice === value;
    const id = `${this._id}-${value}`;
    const radio = h("input", { type: "radio", name: `${this._id}-choice`, value, id, checked: on,
      onchange: () => { this._choice = value; this._msg = null; this._render(); this._root.getElementById(id)?.focus(); } });
    body.hidden = !on;
    return h("div", { class: `card${on ? " on" : ""}` },
      h("label", { for: id }, radio, h("span", {}, h("span", { class: "t" }, title, badge), h("span", { class: "d", text: desc }))),
      body);
  }

  _builtinBody() {
    const active = this._builtinActive();
    return h("div", { class: "body" },
      active ? h("p", { class: "note" }, h("span", { class: "badge ok", text: `✓ ${this.t("savedInUse")}` }))
        : h("div", { class: "actions" }, h("button", { type: "button", class: "primary", id: `${this._id}-builtin-use`, text: this.t("builtinUse"), onclick: () => this._applyBuiltin() })));
  }

  _accountBody() {
    const activeProv = this._providerOf(this._activeProfile());
    const tiles = this._providers.map((p) => {
      const av = availability(p);
      const busy = this._busy === p.id;
      const isOn = activeProv?.id === p.id && !this._builtinActive();
      const btnId = `${this._id}-connect-${p.id}`;
      const btn = h("button", { type: "button", id: btnId, class: isOn ? "" : "primary", disabled: !av.ok || !!this._busy,
        "aria-describedby": `${btnId}-d`, onclick: () => this._connect(p) },
        busy ? h("span", { class: "spin", "aria-hidden": "true" }) : null,
        busy ? this.t("connecting") : isOn ? this.t("reconnect") : this.t("connect"));
      const why = !av.ok ? this.t(av.reason === "framed" ? "unavailableFramed" : av.reason === "insecure" ? "unavailableInsecure" : "unavailablePopup") : "";
      let regions = null;
      if (p.regions?.length > 1) {
        const group = `${this._id}-region-${p.id}`;
        const current = this._regions[p.id] || p.regions[0].id;
        regions = h("div", { class: "regions", role: "radiogroup", "aria-label": this.t("regionLabel", { name: p.name }) },
          p.regions.map((r) => h("label", {}, h("input", { type: "radio", name: group, value: r.id, checked: r.id === current,
            onchange: () => { this._regions[p.id] = r.id; } }), r.label)));
      }
      return h("div", { class: "tile" },
        h("span", { class: "logo", "aria-hidden": "true", text: p.name.slice(0, 1) }),
        h("div", { id: `${btnId}-d` },
          h("div", { class: "n" }, p.name, isOn ? h("span", { class: "badge ok", text: ` ✓ ${this.t("connected")}` }) : null),
          p.by ? h("div", { class: "by", text: p.by }) : null,
          p.fact ? h("div", { class: "f", text: p.fact + (p.kind === "popup" ? `. ${this.t("popupNote")}` : "") }) : null),
        btn,
        regions,
        why ? h("div", { class: "why", text: why }) : null);
    });
    return h("div", { class: "body" }, h("div", { class: "tiles" }, tiles), h("p", { class: "note", text: this.t("accountNote") }));
  }

  _ownDraft() {
    const q = (s) => this._root.querySelector(s);
    if (!q(`#${this._id}-addr`)) {
      const p = this._activeProfile();
      const own = p && !(this._providerOf(p) && p.provider);
      return { preset: "", router: own ? p.router : "", key: own ? p.key : "", model: own ? p.model : "", name: own ? p.name : "" };
    }
    return {
      preset: this._preset || "",
      router: q(`#${this._id}-addr`).value,
      key: q(`#${this._id}-key`).value,
      model: q(`#${this._id}-model`).value,
      name: q(`#${this._id}-name`).value,
      keyShown: q(`#${this._id}-key`).type === "text",
    };
  }

  _ownBody(d) {
    const id = this._id;
    const preset = this._presets.find((p) => p.id === d.preset);
    const keyOptional = preset?.keyOptional || (this._test?.ok && this._test?.withoutKey);
    const siteModel = this.hasAttribute("site-model");
    const invalidate = () => { this._test = null; this._paintTest(); };
    const addr = h("input", { id: `${id}-addr`, class: "mono", type: "url", inputmode: "url", spellcheck: "false", autocomplete: "off",
      placeholder: "https://llm.example.com/v1", value: d.router, "aria-describedby": `${id}-addr-h`, oninput: invalidate });
    const key = h("input", { id: `${id}-key`, class: "mono", type: d.keyShown ? "text" : "password", autocomplete: "off", spellcheck: "false",
      value: d.key, "aria-describedby": `${id}-key-h`, oninput: () => { invalidate(); this._onKeyPasted(); } });
    const show = h("button", { type: "button", id: `${id}-show`, "aria-pressed": d.keyShown ? "true" : "false", "aria-label": d.keyShown ? this.t("hideKey") : this.t("showKey"),
      text: d.keyShown ? this.t("hide") : this.t("show"),
      onclick: () => {
        const showing = key.type === "password";
        key.type = showing ? "text" : "password";
        show.textContent = showing ? this.t("hide") : this.t("show");
        show.setAttribute("aria-pressed", String(showing));
        show.setAttribute("aria-label", showing ? this.t("hideKey") : this.t("showKey"));
      } });
    const listId = `${id}-models`;
    const model = h("input", { id: `${id}-model`, class: "mono", list: listId, spellcheck: "false", autocomplete: "off", value: d.model,
      placeholder: siteModel ? this.t("modelSitePlaceholder") : this.t("modelPlaceholder") });
    const datalist = h("datalist", { id: listId }, (this._test?.models || []).map((m) => h("option", { value: m })));
    const chips = h("div", { class: "chips", role: "group", "aria-label": this.t("presetsLabel") },
      this._presets.map((p) => h("button", { type: "button", "aria-pressed": d.preset === p.id ? "true" : "false", text: p.label,
        onclick: () => {
          this._preset = p.id;
          const draft = this._ownDraft();
          draft.router = p.router || "";
          this._test = null;
          this._choice = "own";
          this._renderOwn(draft);
          this._root.getElementById(`${id}-addr`)?.focus();
        } })));
    const testBtn = h("button", { type: "button", id: `${id}-test`, text: this.t("test"), onclick: () => this._runTest() });
    const useBtn = h("button", { type: "button", id: `${id}-use`, class: "primary", onclick: () => this._saveOwn() });
    const body = h("div", { class: "body", "data-own": "" },
      h("div", {}, h("div", { class: "hint", text: this.t("presetsLabel") }), chips),
      h("label", { class: "field" }, this.t("address"), addr, h("span", { class: "hint", id: `${id}-addr-h`, text: this.t("addressHint") })),
      h("label", { class: "field", for: `${id}-key` }, this.t("keyLabel"),
        h("span", { class: "keyrow" }, key, show),
        h("span", { class: "hint", id: `${id}-key-h`, text: keyOptional ? this.t("keyOptionalHint") : this.t("keyHint") })),
      h("label", { class: "field" }, this.t("model"), model, datalist),
      h("label", { class: "field" }, this.t("name"), h("input", { id: `${id}-name`, value: d.name, autocomplete: "off" })),
      h("div", { class: "actions" }, testBtn, useBtn),
      h("div", { class: "result", id: `${id}-result`, role: "status", "aria-live": "polite", hidden: true }));
    queueMicrotask(() => this._paintTest());
    return body;
  }

  _renderOwn(draft) {
    const old = this._root.querySelector("[data-own]");
    if (!old) return this._render();
    const fresh = this._ownBody(draft);
    old.replaceWith(fresh);
  }

  _onKeyPasted() {
    const keyEl = this._root.getElementById(`${this._id}-key`);
    const addrEl = this._root.getElementById(`${this._id}-addr`);
    const modelEl = this._root.getElementById(`${this._id}-model`);
    const prov = providerForKey(this._providers, keyEl.value);
    if (prov && !addrEl.value.trim()) {
      addrEl.value = prov.routerForKey?.(keyEl.value.trim()) || prov.router;
      if (!modelEl.value.trim()) modelEl.value = prov.model;
    }
  }

  _paintTest() {
    const box = this._root.getElementById(`${this._id}-result`);
    const useBtn = this._root.getElementById(`${this._id}-use`);
    const testBtn = this._root.getElementById(`${this._id}-test`);
    if (!box || !useBtn) return;
    const t = this._test;
    box.hidden = !t;
    if (t) {
      box.dataset.state = t.state;
      box.textContent = t.text;
    }
    testBtn.disabled = t?.state === "busy";
    testBtn.textContent = t?.state === "busy" ? this.t("testing") : this.t("test");
    useBtn.disabled = !t || t.state === "busy" || (t.state === "bad" && t.blocking);
    useBtn.textContent = t?.state === "bad" ? this.t("useAnyway") : this.t("use");
  }

  async _runTest() {
    const d = this._ownDraft();
    const chk = checkAddress(d.router, { key: d.key });
    if (!chk.ok) {
      const map = { empty: "addrEmpty", invalid: "addrInvalid", scheme: "addrScheme", mixed: "addrMixed", "key-in-url": "addrKeyInUrl" };
      this._test = { state: "bad", blocking: true, text: this.t(map[chk.reason]) };
      this._paintTest();
      this._root.getElementById(`${this._id}-addr`)?.focus();
      return;
    }
    this._test = { state: "busy", text: this.t("testing") };
    this._paintTest();
    const r = await testConnection(chk.url, d.key.trim());
    if (r.ok) {
      const count = r.models.length;
      const text = count ? `${this.t("testOk", { ms: r.ms })} · ${this.t("testModels", { count })}` : `${this.t("testOk", { ms: r.ms })}. ${this.t("testNoList")}`;
      this._test = { state: "ok", text, models: r.models, url: chk.url, withoutKey: !d.key.trim() };
      const list = this._root.getElementById(`${this._id}-models`);
      list?.replaceChildren(...r.models.map((m) => h("option", { value: m })));
      const modelEl = this._root.getElementById(`${this._id}-model`);
      if (modelEl && !modelEl.value && count === 1) modelEl.value = r.models[0];
    } else {
      const text = r.reason === "refused" ? this.t("testRefused", { status: r.status })
        : r.reason === "http" ? this.t("testHttp", { status: r.status }) : this.t("testUnreachable", { url: chk.url });
      this._test = { state: "bad", blocking: false, text, url: chk.url };
    }
    this._paintTest();
  }

  _saveOwn() {
    const d = this._ownDraft();
    const chk = checkAddress(d.router, { key: d.key });
    if (!chk.ok) return this._runTest();
    const preset = this._presets.find((p) => p.id === this._preset);
    const key = d.key.trim();
    if (!key && !(preset?.keyOptional || this._test?.withoutKey)) {
      this._test = { state: "bad", blocking: true, text: this.t("needKey") };
      this._paintTest();
      this._root.getElementById(`${this._id}-key`)?.focus();
      return;
    }
    const model = d.model.trim();
    if (!model && !this.hasAttribute("site-model")) {
      this._test = { state: "bad", blocking: true, text: this.t("needModel") };
      this._paintTest();
      this._root.getElementById(`${this._id}-model`)?.focus();
      return;
    }
    const prov = providerForKey(this._providers, key);
    // Some runtimes refuse a setup with no key; `placeholder-key` stands in for a server
    // that needs none (it is sent only to that server, which ignores it).
    const stored = key || this.getAttribute("placeholder-key") || "";
    const profile = this._store.upsert({ name: d.name.trim() || guessName({ router: chk.url, model }), key: stored, router: chk.url, model, provider: prov?.id }, { select: true });
    if (!profile) return;
    this._message("ok", this.t("msgSaved", { name: profile.name }));
    this._test = null;
    this._apply(profile);
  }

  _savedList() {
    const { profiles } = this._store.load();
    const active = this._activeProfile();
    const list = h("ul", {}, profiles.map((p) => {
      const isOn = !!active && active.id === p.id;
      return h("li", { class: "row" },
        h("div", { class: "n" }, p.name, isOn ? h("span", { class: "badge ok", text: this.t("savedInUse") }) : null),
        h("div", { class: "m" }, [p.model && h("span", { class: "mono", text: p.model }), hostOf(p.router), p.key ? this.t("key", { hint: keyHint(p.key) }) : ""].filter(Boolean).flatMap((x, i) => (i ? [" · ", x] : [x]))),
        h("div", { class: "acts" },
          isOn ? null : h("button", { type: "button", "aria-label": this.t("savedUseLabel", { name: p.name }), text: this.t("savedUse"),
            onclick: () => { this._message("ok", this.t("msgSaved", { name: p.name })); this._apply(p); } }),
          h("button", { type: "button", class: "danger", "aria-label": this.t("savedRemoveLabel", { name: p.name }), text: this.t("savedRemove"),
            onclick: () => {
              this._store.remove(p.id);
              this._message("", this.t("msgRemoved", { name: p.name }));
              this._render();
              this.dispatchEvent(new CustomEvent("byok-remove", { bubbles: true, composed: true, detail: { id: p.id, wasActive: isOn } }));
            } })));
    }));
    return h("section", { class: "saved", "aria-labelledby": `${this._id}-saved` },
      h("h3", { id: `${this._id}-saved`, text: this.t("savedTitle") }),
      profiles.length ? list : h("p", { class: "note", text: this.t("savedEmpty") }),
      profiles.length ? this._forgetAll() : null);
  }

  // Forgetting every key asks once, inside the panel (no window.confirm, which sandboxed
  // frames refuse).
  _forgetAll() {
    const id = `${this._id}-forget`;
    if (!this._confirmForget) {
      return h("button", { type: "button", id, class: "text danger", text: this.t("forgetAll"),
        onclick: () => { this._confirmForget = true; this._render(); this._root.getElementById(`${id}-yes`)?.focus(); } });
    }
    const done = () => { this._confirmForget = false; };
    return h("div", { class: "msg", "data-tone": "bad", role: "group", "aria-labelledby": `${id}-q` },
      h("span", { id: `${id}-q`, text: this.t("forgetAllConfirm") }),
      h("button", { type: "button", id: `${id}-yes`, class: "danger", text: this.t("forgetAllYes"),
        onclick: () => {
          done();
          this._store.clear();
          this._message("", this.t("msgForgot"));
          this._render();
          this.dispatchEvent(new CustomEvent("byok-remove", { bubbles: true, composed: true, detail: { id: "*", wasActive: true } }));
        } }),
      h("button", { type: "button", class: "text", text: this.t("forgetAllNo"), onclick: () => { done(); this._render(); this._root.getElementById(id)?.focus(); } }));
  }
}

/** Register <byok-connect> (or another tag name). Safe to call twice. */
export function defineByokConnect(tag = "byok-connect") {
  if (!customElements.get(tag)) customElements.define(tag, class extends ByokConnectElement {});
  return customElements.get(tag);
}
