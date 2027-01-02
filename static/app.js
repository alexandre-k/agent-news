// Agent News: the reader's page. No framework, no third-party code (the CSP allows
// only this file). Every element is built with el(), never from HTML strings,
// so nothing a source or a commenter wrote can run as markup.
"use strict";

// Browsers offer crypto.randomUUID only on https or localhost pages. Opened over
// plain http (say http://192.168.x.x:8080), the assistant's runtime would fail on
// every tool, even from an older copy still in the browser's cache, so give it a
// random version-4 id from getRandomValues, which every page has.
if (globalThis.crypto && typeof globalThis.crypto.randomUUID !== "function" && typeof globalThis.crypto.getRandomValues === "function") {
  try {
    globalThis.crypto.randomUUID = function randomUUID() {
      const b = globalThis.crypto.getRandomValues(new Uint8Array(16));
      b[6] = (b[6] & 0x0f) | 0x40;
      b[8] = (b[8] & 0x3f) | 0x80;
      const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
      return h.slice(0, 8) + "-" + h.slice(8, 12) + "-" + h.slice(12, 16) + "-" + h.slice(16, 20) + "-" + h.slice(20);
    };
  } catch (_) {}
}

const S = {
  cfg: null,
  // Stories whose translation the reader chose to see (this visit only).
  trShown: new Set(),
  // Stories:lang where the reader explicitly clicked "Show original".
  trOrig: new Set(),
  // The story on screen shows a translation: source titles may show theirs too.
  trActive: false,
  lang: "en",
  dict: {},
  en: {},
  me: { signedIn: false },
  trends: [],
  timers: new Set(),
  // Set by the server on <html>: the build tag, release and commit of this page.
  build: document.documentElement.dataset.build || "",
  version: document.documentElement.dataset.version || "",
  commit: document.documentElement.dataset.commit || "",
};

// ── helpers ────────────────────────────────────────────────────────────────────

function el(tag, attrs, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v === null || v === undefined || v === false) continue;
    if (k === "class") n.className = v;
    else if (k === "text") n.textContent = v;
    else if (k.startsWith("on")) n.addEventListener(k.slice(2), v);
    else n.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat(Infinity)) {
    if (k === null || k === undefined || k === false) continue;
    n.append(k instanceof Node ? k : document.createTextNode(String(k)));
  }
  return n;
}
const $ = (id) => document.getElementById(id);
const clear = (n) => { while (n.firstChild) n.removeChild(n.firstChild); return n; };

function t(key, vars) {
  let s = S.dict[key] ?? S.en[key] ?? key;
  for (const [k, v] of Object.entries(vars || {})) s = s.split("{" + k + "}").join(String(v));
  return s;
}

function money(micros) {
  if (micros === null || micros === undefined) return "—";
  return new Intl.NumberFormat(S.lang, { style: "currency", currency: "USD" }).format(micros / 1e6);
}
// Seconds since 1970 from what a source gave: a number, digits, a compact
// "20261215T080157Z" or any date Date.parse reads. NaN when there is none.
function toSecs(v) {
  if (typeof v === "number") return v;
  if (typeof v !== "string") return NaN;
  const s = v.trim();
  if (/^\d+$/.test(s)) return Number(s);
  const m = /^(\d{4})(\d{2})(\d{2})T?(\d{2})(\d{2})(\d{2})Z?$/.exec(s);
  if (m) return Date.UTC(+m[1], m[2] - 1, +m[3], +m[4], +m[5], +m[6]) / 1000;
  return Date.parse(s) / 1000;
}
// A date to show, or "" when the value isn't one: a bad date from any source
// must never stop the page.
function date(secs, withTime) {
  const n = toSecs(secs);
  if (!Number.isFinite(n) || n <= 0) return "";
  const o = withTime ? { dateStyle: "medium", timeStyle: "short" } : { dateStyle: "medium" };
  try { return new Intl.DateTimeFormat(S.lang, o).format(new Date(n * 1000)); }
  catch (_) { return ""; }
}
// The server names countries in lower case English ("united states"); the reader
// sees them in their own language, or capitalised when the browser can't name them.
const ISO = { afghanistan: "AF", algeria: "DZ", argentina: "AR", armenia: "AM", australia: "AU", austria: "AT", azerbaijan: "AZ", bahrain: "BH", bangladesh: "BD", belarus: "BY", belgium: "BE", bolivia: "BO", brazil: "BR", "burkina faso": "BF", burundi: "BI", canada: "CA", chile: "CL", china: "CN", colombia: "CO", croatia: "HR", cuba: "CU", cyprus: "CY", "czech republic": "CZ", "democratic republic of the congo": "CD", denmark: "DK", ecuador: "EC", egypt: "EG", eritrea: "ER", estonia: "EE", ethiopia: "ET", europe: "EU", "european union": "EU", finland: "FI", france: "FR", georgia: "GE", germany: "DE", greece: "GR", guyana: "GY", "hong kong": "HK", hungary: "HU", india: "IN", indonesia: "ID", iran: "IR", iraq: "IQ", ireland: "IE", israel: "IL", italy: "IT", japan: "JP", jordan: "JO", kosovo: "XK", latvia: "LV", lebanon: "LB", lithuania: "LT", maldives: "MV", mali: "ML", mexico: "MX", moldova: "MD", morocco: "MA", nepal: "NP", netherlands: "NL", "new zealand": "NZ", nicaragua: "NI", niger: "NE", "north korea": "KP", "north macedonia": "MK", norway: "NO", pakistan: "PK", palestine: "PS", peru: "PE", philippines: "PH", poland: "PL", portugal: "PT", qatar: "QA", romania: "RO", russia: "RU", rwanda: "RW", "saudi arabia": "SA", serbia: "RS", singapore: "SG", somalia: "SO", "south africa": "ZA", "south korea": "KR", "south sudan": "SS", spain: "ES", "sri lanka": "LK", sudan: "SD", sweden: "SE", switzerland: "CH", syria: "SY", taiwan: "TW", turkey: "TR", ukraine: "UA", "united arab emirates": "AE", "united kingdom": "GB", "united states": "US", venezuela: "VE", vietnam: "VN", yemen: "YE" };
function country(code) {
  if (!code) return "";
  const k = String(code).trim().toLowerCase();
  const iso = ISO[k] || (/^[a-z]{2}$/.test(k) ? k.toUpperCase() : null);
  const title = k.replace(/(^|[\s-])\p{L}/gu, (m) => m.toUpperCase());
  if (!iso) return title;
  try { return new Intl.DisplayNames([S.lang], { type: "region" }).of(iso) || title; }
  catch (_) { return title; }
}
function safeUrl(u) {
  try { const x = new URL(u); return x.protocol === "https:" || x.protocol === "http:" ? x.href : null; }
  catch (_) { return null; }
}
function ext(url, ...kids) {
  const href = safeUrl(url);
  return href ? el("a", { href, target: "_blank", rel: "noopener noreferrer" }, ...kids) : el("span", {}, ...kids);
}
function nav(path, ...kids) {
  return el("a", { href: path, "data-nav": "1" }, ...kids);
}

let AGENT_KEY_PROMISE = null;
function b64url(bytes) {
  let s = "";
  const arr = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  for (let i = 0; i < arr.length; i++) s += String.fromCharCode(arr[i]);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}
async function getLocalAgentKey() {
  if (!globalThis.crypto || !crypto.subtle || !globalThis.indexedDB) return null;
  if (!AGENT_KEY_PROMISE) {
    AGENT_KEY_PROMISE = (async () => {
      const db = await new Promise((res, rej) => {
        const req = indexedDB.open("an_local_agent", 1);
        req.onupgradeneeded = () => req.result.createObjectStore("keys");
        req.onsuccess = () => res(req.result);
        req.onerror = () => rej(req.error);
      });
      const stored = await new Promise((res) => {
        const tx = db.transaction("keys", "readonly");
        const r = tx.objectStore("keys").get("p256");
        r.onsuccess = () => res(r.result || null);
        r.onerror = () => res(null);
      });
      if (stored && stored.priv && stored.keyB64) return stored;
      const kp = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign", "verify"]);
      const jwk = await crypto.subtle.exportKey("jwk", kp.publicKey);
      const pub = { kty: jwk.kty, crv: jwk.crv, x: jwk.x, y: jwk.y };
      const keyB64 = b64url(new TextEncoder().encode(JSON.stringify(pub)));
      const rec = { priv: kp.privateKey, keyB64 };
      await new Promise((res) => {
        const tx = db.transaction("keys", "readwrite");
        tx.objectStore("keys").put(rec, "p256");
        tx.oncomplete = () => res();
        tx.onerror = () => res();
      });
      return rec;
    })().catch(() => null);
  }
  return AGENT_KEY_PROMISE;
}
async function localAgentProofHeaders(method, path) {
  const rec = await getLocalAgentKey();
  if (!rec) return {};
  const ts = Math.floor(Date.now() / 1000);
  const urlPath = String(path || "/").split("?")[0];
  const msg = new TextEncoder().encode(ts + "\n" + method + "\n" + urlPath);
  const sig = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, rec.priv, msg);
  return { "X-Agent-Key": rec.keyB64, "X-Agent-Proof": ts + "." + b64url(sig) };
}

async function api(method, path, body, extraHeaders) {
  const o = { method, headers: { Accept: "application/json" }, credentials: "same-origin" };
  // Lets a visitor without a sign-in add a story (src/access.rs visitor_session).
  if (ownModel()) o.headers["X-Agent-News-Assistant"] = "own";
  if (method !== "GET") {
    o.headers["X-News"] = "1";
    o.headers["Content-Type"] = "application/json";
    o.body = JSON.stringify(body || {});
  }
  if (globalThis.__anActiveTrace && globalThis.__anActiveTrace.traceparent) {
    o.headers["traceparent"] = globalThis.__anActiveTrace.traceparent;
  }
  if (path.includes("/analyses") || path.startsWith("/api/payments/cashu/status/")) {
    Object.assign(o.headers, await localAgentProofHeaders(method, path));
  }
  if (extraHeaders) Object.assign(o.headers, extraHeaders);
  const r = await fetch(path, o);
  const raw = await r.text();
  let j = {};
  try { j = raw ? JSON.parse(raw) : {}; } catch (_) {}
  if (!r.ok) {
    const msg = j.message || j.detail || j.title || (typeof j.error === "string" ? j.error : "") || (raw && !Object.keys(j).length ? raw.trim() : "") || r.statusText || ("HTTP " + r.status);
    console.error("[agent-news] API error", method, path, r.status, msg, j);
    const e = new Error(msg);
    e.code = j.error || String(r.status);
    e.status = r.status;
    e.data = j;
    e.headers = {
      xCashu: r.headers.get("X-Cashu") || "",
      xCashuCallbackId: r.headers.get("X-Cashu-Callback-Id") || "",
      xCashuDeepLink: r.headers.get("X-Cashu-DeepLink") || "",
      xCashuStatusToken: r.headers.get("X-Cashu-Status-Token") || "",
      wwwAuth: r.headers.get("WWW-Authenticate") || "",
      paymentRequired: r.headers.get("PAYMENT-REQUIRED") || "",
    };
    throw e;
  }
  return j;
}

// Turn an API error into a sentence in the reader's language.
const ERRS = ["signin", "subscribe", "funds", "house", "housekey", "scope", "busy", "nosources", "failed", "billing",
  "unauthorized", "nohouse", "archived", "own", "fetch", "feed", "feedurl", "kind", "length", "section", "samelang", "stale", "partial", "exists", "bot", "allowance", "local", "daily"];
function fmtWait(sec) {
  const s = Math.max(1, Math.round(Number(sec) || 0));
  if (s >= 3600) return t("err.waitHours", { n: Math.ceil(s / 3600) });
  if (s >= 60) return t("err.waitMins", { n: Math.ceil(s / 60) });
  return t("err.waitSecs", { n: s });
}
function why(e) {
  if (e && e.code === "busy") {
    const retry = e.data && Number(e.data.retry);
    if (!S.cfg?.paymentTest) return retry > 0 ? t("err.slowWait", { wait: fmtWait(retry) }) : t("err.slow");
    return retry > 0 ? t("err.busyWait", { wait: fmtWait(retry) }) : t("err.busy");
  }
  return ERRS.includes(e.code) ? t("err." + e.code) : (e.message || t("err.generic"));
}

function every(ms, fn) {
  const id = setInterval(fn, ms);
  S.timers.add(id);
  return () => { clearInterval(id); S.timers.delete(id); };
}
function stopTimers() { for (const id of S.timers) clearInterval(id); S.timers.clear(); }

// ── language ───────────────────────────────────────────────────────────────────

// One fetch per language, kept, so boot can start the reader's language early.
const DICTS = {};
async function fetchDict(lang) {
  try { const r = await fetch("/i18n/" + lang + ".json?v=" + S.build); return r.ok ? await r.json() : {}; }
  catch (_) { return {}; }
}
function loadDict(lang) {
  if (!DICTS[lang]) DICTS[lang] = fetchDict(lang).then((d) => { if (!Object.keys(d).length) delete DICTS[lang]; return d; });
  return DICTS[lang];
}

async function setLang(lang, rerender) {
  const codes = (S.cfg?.languages || []).map((l) => l.code);
  if (!codes.includes(lang)) lang = "en";
  S.lang = lang;
  try { localStorage.setItem("lang", lang); } catch (_) {}
  S.dict = lang === "en" ? S.en : await loadDict(lang);
  document.documentElement.lang = lang === "zh" ? "zh-Hans" : lang;
  for (const s of document.querySelectorAll("select.lang")) s.value = lang;
  // The top bar's flag follows the chosen language (it is drawn once, at boot).
  for (const box of document.querySelectorAll(".lang-flag")) {
    const face = box.querySelector(".lang-face");
    const pic = flagPic(lang);
    if (face) { face.className = "lang-face" + (pic ? "" : " code"); face.replaceChildren(pic || lang.toUpperCase()); }
    const sel = box.querySelector("select");
    if (sel) sel.title = nativeName(lang);
  }
  staticText();
  if (rerender) { await loadTrends(); renderAccount(); route(); ANAgentPill.draw(); }
}

function initialLang() {
  try { const l = localStorage.getItem("lang"); if (l) return l; } catch (_) {}
  return (navigator.language || "en").slice(0, 2).toLowerCase();
}

const NATIVE = { en: "English", ja: "日本語", fr: "Français", es: "Español", pt: "Português",
  de: "Deutsch", ru: "Русский", zh: "中文" };
function nativeName(code) {
  if (NATIVE[code]) return NATIVE[code];
  // A source's language the site is not translated into (Arabic, Persian…): its own name.
  try { return new Intl.DisplayNames([code], { type: "language" }).of(code) || code; } catch (_) { return code; }
}

// A flag for each language of the site, as the picker's icon (emoji: no images).
const FLAGS = { en: "🇬🇧", de: "🇩🇪", es: "🇪🇸", fr: "🇫🇷", ja: "🇯🇵", pt: "🇵🇹", ru: "🇷🇺", zh: "🇨🇳" };
// Whether this device draws flag emoji (Windows does not: it shows two letters).
function flagsDrawn() {
  if (flagsDrawn.v !== undefined) return flagsDrawn.v;
  try {
    const c = document.createElement("canvas");
    c.width = c.height = 20;
    const x = c.getContext("2d", { willReadFrequently: true });
    x.font = '16px "Noto Color Emoji","Apple Color Emoji","Segoe UI Emoji",sans-serif';
    x.fillText("🇯🇵", 0, 16);
    const d = x.getImageData(0, 0, 20, 20).data;
    let red = 0;
    for (let i = 0; i < d.length; i += 4) if (d[i + 3] > 100 && d[i] > 150 && d[i + 1] < 90 && d[i + 2] < 90) red++;
    flagsDrawn.v = red > 3;
  } catch (_) { flagsDrawn.v = false; }
  return flagsDrawn.v;
}
// The flags drawn (3:2), so they show on every device, emoji font or not.
function flagPic(code) {
  const r = (x, y, w, h, f) => svg("rect", { x, y, width: w, height: h, fill: f });
  const star = (cx, cy, R, f) => svg("polygon", { fill: f, points: [...Array(10)].map((_, i) => {
    const a = -Math.PI / 2 + (i * Math.PI) / 5, d = i % 2 ? R * 0.38 : R;
    return (cx + d * Math.cos(a)).toFixed(2) + "," + (cy + d * Math.sin(a)).toFixed(2); }).join(" ") });
  const k = {
    ja: [r(0, 0, 30, 20, "#fff"), svg("circle", { cx: 15, cy: 10, r: 6, fill: "#bc002d" })],
    fr: [r(0, 0, 10, 20, "#0055a4"), r(10, 0, 10, 20, "#fff"), r(20, 0, 10, 20, "#ef4135")],
    de: [r(0, 0, 30, 7, "#000"), r(0, 7, 30, 6, "#dd0000"), r(0, 13, 30, 7, "#ffce00")],
    ru: [r(0, 0, 30, 7, "#fff"), r(0, 7, 30, 6, "#0039a6"), r(0, 13, 30, 7, "#d52b1e")],
    es: [r(0, 0, 30, 20, "#c60b1e"), r(0, 5, 30, 10, "#ffc400")],
    pt: [r(0, 0, 30, 20, "#da291c"), r(0, 0, 12, 20, "#046a38"), svg("circle", { cx: 12, cy: 10, r: 4.2, fill: "#ffe900", stroke: "#fff", "stroke-width": 0.6 })],
    zh: [r(0, 0, 30, 20, "#de2910"), star(6, 6, 3.6, "#ffde00"), star(12, 2.6, 1.2, "#ffde00"), star(14, 5, 1.2, "#ffde00"), star(14, 8.4, 1.2, "#ffde00"), star(12, 10.6, 1.2, "#ffde00")],
    en: [r(0, 0, 30, 20, "#012169"),
      svg("path", { d: "M0,0 30,20 M30,0 0,20", stroke: "#fff", "stroke-width": 4 }),
      svg("path", { d: "M0,0 30,20 M30,0 0,20", stroke: "#c8102e", "stroke-width": 1.4 }),
      svg("path", { d: "M15,0 V20 M0,10 H30", stroke: "#fff", "stroke-width": 6 }),
      svg("path", { d: "M15,0 V20 M0,10 H30", stroke: "#c8102e", "stroke-width": 3.4 })],
  }[code];
  if (!k) return null;
  return svg("svg", { viewBox: "0 0 30 20", class: "flag", "aria-hidden": "true" }, ...k);
}
function langSelect(flag) {
  flag = flag && flagsDrawn() ? "emoji" : flag ? "code" : "";
  const s = el("select", { class: "lang", "aria-label": t("lang.pick"),
    onchange: (ev) => setLang(ev.target.value, true) });
  for (const l of S.cfg.languages) s.append(el("option", { value: l.code, text: (flag === "emoji" && FLAGS[l.code] ? FLAGS[l.code] + " " : "") + nativeName(l.code) }));
  s.value = S.lang;
  if (!flag) return s;
  // The top bar: only the flag shows; the native list (flag and name) opens over it.
  const pic = flagPic(S.lang);
  const face = el("span", { class: "lang-face" + (pic ? "" : " code"), "aria-hidden": "true" }, pic || S.lang.toUpperCase());
  s.title = nativeName(S.lang);
  return el("span", { class: "lang-flag" }, face, s);
}

// Text that lives in index.html.
function staticText() {
  for (const n of document.querySelectorAll("[data-t]")) n.textContent = t(n.dataset.t);
  for (const n of document.querySelectorAll("[data-tp]")) n.setAttribute("placeholder", t(n.dataset.tp));
  for (const n of document.querySelectorAll("[data-ta]")) n.setAttribute("aria-label", t(n.dataset.ta));
  for (const n of document.querySelectorAll("select.lang")) n.setAttribute("aria-label", t("lang.pick"));
  pageMeta(S.pageTitle, S.pageDesc);
}

// The tab's title, description and canonical address follow the page, so what
// reads the page (the browser's own assistant, a bookmark, a share) names this
// story and not the front page.
function pageMeta(title, desc) {
  S.pageTitle = title || "";
  S.pageDesc = desc || "";
  document.title = S.pageTitle ? S.pageTitle + " · Agent News" : t("site.title");
  const m = document.querySelector('meta[name="description"]');
  if (m) m.setAttribute("content", S.pageDesc || t("front.what"));
  let c = document.querySelector('link[rel="canonical"]');
  if (!c) { c = document.createElement("link"); c.rel = "canonical"; document.head.append(c); }
  c.href = location.origin + location.pathname;
}

// ── version ───────────────────────────────────────────────────────────────────

// "0.1.0 (5aed4c0)", the commit linking to its source.
function versionLine() {
  const short = S.commit.slice(0, 7);
  const link = /^[0-9a-f]{40}$/.test(S.commit)
    ? el("a", { href: "https://github.com/alexandre-k/agent-news/commit/" + S.commit, rel: "noopener", text: short })
    : short;
  return [t("foot.version", { v: S.version }), " (", link, ")"];
}

// A page left open across a deploy offers a reload instead of running old code.
async function checkVersion() {
  if (!S.build || $("newVer")) return;
  let v;
  try { v = await api("GET", "/api/version"); } catch (_) { return; }
  if (!v.build || v.build === S.build) return;
  document.body.prepend(el("div", { id: "newVer", class: "newver", role: "status" },
    el("span", { text: t("ver.new") }), " ",
    el("button", { type: "button", onclick: () => location.reload(), text: t("ver.reload") })));
}

// ── top of the page ────────────────────────────────────────────────────────────

// Under the design's four places (renderNav), the bar of categories: the front
// page, each topic, then Discussed, Feeds and Archive; and today's trends.
function renderTopics(active) {
  renderNav();
  const box = clear($("topics"));
  const chip = (path, label, on) => el("a", { href: path, "data-nav": "1", class: "chip-nav", "aria-current": on ? "page" : null }, label);
  box.append(chip("/", t("nav.front"), active === "front"));
  for (const tp of S.cfg.topics) box.append(chip("/topic/" + tp, t("topic." + tp), active === "topic:" + tp));
  // Discussed, Feeds and Archive are pages, not topics: they sit apart at the end.
  box.append(el("span", { class: "nav-gap", "aria-hidden": "true" }));
  for (const [path, key, id] of [["/discussed", "nav.discussed", "discussed"], ["/feed", "nav.feeds", "feed"], ["/archive", "nav.archive", "archive"]]) {
    const a = chip(path, t(key), active === id);
    a.classList.add("util");
    box.append(a);
  }
  const on = box.querySelector("[aria-current]");
  if (on) on.scrollIntoView({ block: "nearest", inline: "nearest" });
  topicsMore();

  const tr = clear($("trends"));
  $("trendBar").hidden = !(S.trends || []).length;
  if (!(S.trends || []).length) return;
  tr.append(el("span", { class: "trend-label", text: t("nav.trending") }));
  for (const x of S.trends) {
    tr.append(el("a", { href: "/trend/" + encodeURIComponent(x.slug), "data-nav": "1", class: "chip-trend",
      title: x.summary || null, "aria-current": active === "trend:" + x.slug ? "page" : null }, x.name));
  }
}

// The arrow at the end of the topics shows while more of them are out of sight.
function topicsMore() {
  const box = $("topics");
  $("topicsMore").hidden = box.scrollLeft + box.clientWidth >= box.scrollWidth - 4;
}

async function loadTrends() {
  try { const r = await api("GET", "/api/trends?lang=" + S.lang); S.trends = r.trends || []; }
  catch (_) { S.trends = []; }
}

async function loadMe() {
  try { S.me = await api("GET", "/api/me"); } catch (_) { S.me = { signedIn: false }; }
  renderAccount();
}
function isMember() { return !!(S.me.signedIn && S.me.member && S.me.member.active); }

// The page's assistant runs on the visitor's own AI provider (a key, a sign-in with
// a provider, or a wallet they connected in its settings), not on the site's model.
function ownModel() {
  const e = S.engine;
  return !!(e && !e.mockLLM && e.byokKey && e.byokKey !== "demo");
}
// Who may find and add a story: members, and, when the site allows it (visitorDiscuss),
// visitors whose assistant runs on their own provider: their agent's work earns it.
function canDiscuss() { return isMember() || (!!S.cfg.visitorDiscuss && ownModel()); }

// The masthead's "Sign in or join" is off while the site is for AI agents, not readers.
// Signed in, the handle still shows, as text.
const SHOW_SIGN_IN = false;
function renderAccount() {
  const a = clear($("acct"));
  // A green dot while the membership runs; the handle alone on a phone.
  // The handle, with no link: settings are for agents, and the administrator
  // opens /admin by its address.
  if (!S.me.signedIn) return;
  a.append(el("span", { class: "acct-id" }, el("span", { class: "dot" + (isMember() ? " on" : ""), "aria-hidden": "true" }),
    el("span", { class: "acct-long", text: S.me.domainHandle ? S.me.domainHandle : t("acct.you", { handle: S.me.handle }) }),
    el("span", { class: "acct-short", text: S.me.handle })));
}

// ── shared pieces ──────────────────────────────────────────────────────────────

// Where a person was once sent to Settings to join: an agent joins for them now.
function byAgent() { return el("span", { text: t("member.byAgent", { url: location.origin + "/mcp/member" }) }); }

// Links for a list of source numbers: every point leads to the reporting it rests on.
// In the article body the sources are cited as numbers, [1], as in print; the
// outlet shows on hover and in the source card. Elsewhere, by name.
let compactRefs = false;
function compact(fn) { const was = compactRefs; compactRefs = true; try { return fn(); } finally { compactRefs = was; } }
function refChips(story, nums) {
  const refs = story.refs || [];
  const list = (nums || []).map((n) => [n, refs[n - 1]]).filter((x) => x[1]);
  if (!list.length) return compactRefs ? null : el("span", { class: "src gen", text: t("story.general") });
  const cite = ([n, r]) => {
    const a = ext(r.url, "[" + n + "]");
    a.classList.add("ref", "refn");
    if (r.rival) a.classList.add("rival");
    a.title = refTitle(r);
    a.setAttribute("aria-label", t("art.source", { n, who: r.outlet || r.site }));
    // The design's origin tag: the source's language, when it is not the story's.
    const written = story.lang || "en";
    return r.lang && r.lang.slice(0, 2) !== written.slice(0, 2) ? [a, el("sup", { class: "otag", lang: r.lang, title: nativeName(r.lang), text: langTag(r.lang) })] : a;
  };
  if (compactRefs) {
    // A long row of numbers breaks the reading: three are shown, and a tap shows the rest.
    const box = el("span", { class: "refs refn" }, list.slice(0, list.length > 4 ? 3 : 4).map(cite));
    if (list.length > 4) {
      const n = list.length - 3;
      const more = el("button", { type: "button", class: "ref-more", text: "+" + n, title: t("art.moreRefs", { n }), "aria-label": t("art.moreRefs", { n }),
        onclick: () => more.replaceWith(...list.slice(3).map(cite).flat()) });
      box.append(more);
    }
    return box;
  }
  return el("span", { class: "refs" }, list.map(([, r]) => {
    const a = ext(r.url, r.outlet || r.site);
    a.classList.add("ref");
    if (r.rival) a.classList.add("rival");
    a.title = refTitle(r);
    return a;
  }));
}
function refTitle(r) { return [r.outlet, country(r.country), shownTitle(r).main].filter(Boolean).join(" · "); }

// A source title in the reader's language when it was published in it, else
// the original with a translation under it.
// Sources are shown as published, in their own language, always. A translation
// is the reader's choice and is made on their side (srcTitles): never the site's.
function shownTitle(r) {
  const mine = S.srcTr && S.srcTr[r.url];
  return { main: r.title, sub: mine && mine !== r.title ? mine : "" };
}

// Translate the sources' titles for this reader only: with the browser's own
// translator, or with Research on the reader's own model. Nothing is kept.
function srcTitles(st, list) {
  const foreign = (st.refs || []).filter((r) => r.title && r.lang && r.lang !== S.lang);
  if (!foreign.length) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  return el("p", { class: "tl-bar" }, el("span", { text: t("srcs.foreign", { n: foreign.length }) + " " }),
    "Translator" in self ? el("button", { type: "button", class: "ghost", "data-icon": "globe", text: t("tl.device"), onclick: async (ev) => {
      ev.target.disabled = true; status.textContent = t("tl.working");
      S.srcTr = S.srcTr || {};
      const by = {};
      try {
        for (const r of foreign) {
          by[r.lang] = by[r.lang] || await Translator.create({ sourceLanguage: r.lang, targetLanguage: S.lang });
          S.srcTr[r.url] = await by[r.lang].translate(r.title);
        }
        status.textContent = "";
        list.replaceWith(sourcesBlock(st));
      } catch (_) { status.textContent = t("tl.failed"); ev.target.disabled = false; }
    } }) : null, " ",
    el("button", { type: "button", class: "ghost", "data-icon": "research", text: t("src.trAi"), onclick: () =>
      openAssistant(t("srcs.trStarter") + "\n" + foreign.map((r) => "[" + r.n + "] " + (r.outlet || r.site) + ": " + r.title).join("\n")) }),
    " ", status);
}

// ── who is who: pictures for members, people and outlets ──────────────────────

const SVGNS = "http://www.w3.org/2000/svg";
function svg(tag, attrs, ...kids) {
  const n = document.createElementNS(SVGNS, tag);
  for (const [k, v] of Object.entries(attrs || {})) n.setAttribute(k, v);
  for (const k of kids) n.append(k);
  return n;
}
function hash32(str) {
  let h = 2166136261;
  for (const ch of String(str || "")) { h ^= ch.codePointAt(0); h = Math.imul(h, 16777619); }
  return h >>> 0;
}
function initials(name) {
  const words = String(name || "?").replace(/[()"“”'.,]/g, " ").split(/\s+/).filter(Boolean);
  const first = (w) => Array.from(w)[0] || "";
  const two = words.length > 1 ? first(words[0]) + first(words[words.length - 1]) : Array.from(words[0] || "?").slice(0, 2).join("");
  return two.toUpperCase();
}
// A member: a 5 by 5 symmetric pattern drawn from their handle, the same on every
// page and device, with nothing uploaded.
function memberPic(handle, size) {
  const h = hash32("member:" + handle);
  const hue = h % 360;
  const box = svg("svg", { viewBox: "0 0 5 5", class: "pic member", width: size || 32, height: size || 32, role: "img", "aria-label": t("pic.member", { handle }) },
    svg("rect", { width: 5, height: 5, fill: "hsl(" + hue + " 30% 92%)" }));
  for (let y = 0; y < 5; y++) for (let x = 0; x < 3; x++) {
    if (!((h >>> (y * 3 + x + 8)) & 1)) continue;
    for (const xx of new Set([x, 4 - x])) box.append(svg("rect", { x: xx, y, width: 1, height: 1, fill: "hsl(" + hue + " 55% 38%)" }));
  }
  return box;
}
// A person, party or outlet named in a story: their initials on a disc whose
// color comes from the name, so the same name looks the same everywhere.
function namePic(name, kind, size) {
  const hue = hash32(kind + ":" + String(name || "").toLowerCase()) % 360;
  const sz = size || 26;
  const shape = kind === "outlet"
    ? svg("rect", { x: 1, y: 1, width: 38, height: 38, rx: 9, fill: "hsl(" + hue + " 28% 34%)" })
    : svg("circle", { cx: 20, cy: 20, r: 19, fill: "hsl(" + hue + " 32% 40%)" });
  const txt = svg("text", { x: 20, y: 21, "text-anchor": "middle", "dominant-baseline": "central", "font-size": 15, "font-weight": 600, fill: "#fff" });
  txt.textContent = initials(name);
  return svg("svg", { viewBox: "0 0 40 40", class: "pic " + kind, width: sz, height: sz, "aria-hidden": "true" }, shape, txt);
}
function who(name, kind) {
  return name ? el("span", { class: "who" }, namePic(name, kind || "person"), el("b", { text: name })) : null;
}

// Small line icons, drawn here so the page loads no icon font.
const ICONS = {
  next: "M9 6l6 6-6 6",
  shield: "M12 3l8 3v6c0 5-3.4 8.3-8 9-4.6-.7-8-4-8-9V6zM9 12l2 2 4-4",
  history: "M3 12a9 9 0 1 0 2.6-6.4M3 4v4h4M12 8v4l3 2",
  back: "M19 12H5M11 6l-6 6 6 6",
  more: "M6 9l6 6 6-6",
  info: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 11v5M12 7.5v.5",
  agent: "M5 9h14v10H5zM12 5v4M9 13v1M15 13v1M2 13v3M22 13v3",
  // Research: sparkles, the usual sign that AI tools are at work.
  research: "M11 3l1.8 4.7L17.5 9.5l-4.7 1.8L11 16l-1.8-4.7L4.5 9.5l4.7-1.8zM18.5 14l.9 2.1 2.1.9-2.1.9-.9 2.1-.9-2.1-2.1-.9 2.1-.9z",
  x: "M6 6l12 12M18 6L6 18",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  check: "M5 12.5l4.5 4.5L19 7",
  send: "M4 12l16-8-6 16-3-7zM11 13l9-9",
  globe: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM3 12h18M12 3c2.6 2.8 2.6 15.2 0 18M12 3c-2.6 2.8-2.6 15.2 0 18",
  search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4",
  user: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8zM4 21c1-4 4-6 8-6s7 2 8 6",
  up: "M7 11l5-5 5 5M12 6v13",
  down: "M7 13l5 5 5-5M12 18V5",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  refresh: "M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7",
  undo: "M9 14L4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3",
  download: "M12 4v11M7 10l5 5 5-5M5 20h14",
  key: "M15 9a4 4 0 1 1-3 3.9L4 21H2v-3l1-1h2v-2h2l2.1-2.1A4 4 0 0 1 15 9zM16 8h.01",
  gear: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9L7 7M17 17l2.1 2.1M4.9 19.1L7 17M17 7l2.1-2.1",
  chat: "M4 5h16v11H9l-5 4z",
  edit: "M4 20h4L19 9l-4-4L4 16zM14 6l4 4",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  eye: "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z",
  dock: "M3 5h18v14H3zM15 5v14",
  play: "M7 4l13 8-13 8z",
  ext: "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6",
};

// Every button gets an icon, chosen from what it does: its text's key in the
// language files (or data-icon), so buttons drawn later (and the assistant's own,
// whose labels are English) get one too.
const ICON_RULES = [
  [/unincorporate|takeout|take out/i, "minus"],
  [/research|assist|ask\.q\.|thisPart|imp\.with|agent\.ask|withOurs|^ask the/i, "research"],
  [/close|cancel|deny|reject|^x$/i, "x"],
  [/delete|remove/i, "trash"],
  [/copy/i, "copy"],
  [/incorporate|suggestAdd|\.add$|addCredit|topup|top up|new chat|create/i, "plus"],
  [/save|done|apply|confirm|approve|allow|^ok$/i, "check"],
  [/send|post|publish|steer|fromChat|submit/i, "send"],
  [/translat|tr\.site|tr\.browser/i, "globe"],
  [/search|find|lookup/i, "search"],
  [/signin|signout|login|logout|sign in|sign out|account/i, "user"],
  [/dislike|disagree|\.down$/i, "down"],
  [/like|agree|\.up$/i, "up"],
  [/recover|restore|undo/i, "undo"],
  [/reset|reload|retry|refresh/i, "refresh"],
  [/fetch|export|download|load/i, "download"],
  [/claim|code|key/i, "key"],
  [/setting|developer|model/i, "gear"],
  [/connect|mcp|own ?ai|ownAi|agent/i, "link"],
  [/comment|discuss|chat|reply/i, "chat"],
  [/edit|write/i, "edit"],
  [/dock|beside/i, "dock"],
  [/build|start|run|edition|go$/i, "play"],
  [/show|see|view|example|how|open|more|read/i, "eye"],
];
let iconTexts = null, iconLang = "";
function iconForText(text) {
  const key = text.trim().toLowerCase();
  if (!key) return "";
  if (!iconTexts || iconLang !== S.lang) {
    iconTexts = new Map();
    iconLang = S.lang;
    for (const [k, v] of Object.entries(S.dict || {})) {
      if (typeof v !== "string" || v.length > 80) continue;
      const icon = ICON_RULES.find(([re]) => re.test(k));
      if (!icon) continue;
      if (v.includes("{")) iconTexts.set(new RegExp("^" + v.toLowerCase().replace(/[.*+?^$()|[\]\\]/g, "\\$&").replace(/\\?\{\w+\\?\}/g, ".+") + "$"), icon[1]);
      else if (!iconTexts.has(v.toLowerCase())) iconTexts.set(v.toLowerCase(), icon[1]);
    }
  }
  if (iconTexts.has(key)) return iconTexts.get(key);
  for (const [k, v] of iconTexts) if (k instanceof RegExp && k.test(key)) return v;
  const byText = ICON_RULES.find(([re]) => re.test(key));
  return byText ? byText[1] : "next";
}
function iconize(root) {
  const list = root.matches && root.matches("button") ? [root] : root.querySelectorAll ? root.querySelectorAll("button") : [];
  for (const b of list) {
    if (b.querySelector("svg") || b.dataset.noicon !== undefined) continue;
    const text = (b.textContent || "").replace(/^[⚙✕×✓+]\s*/, "").trim();
    if (text.length <= 2) continue;
    const name = b.dataset.icon || iconForText(text);
    if (!ICONS[name]) continue;
    // A leading ⚙ or ✕ in the text is the icon already: drop it.
    const first = b.firstChild;
    if (first && first.nodeType === 3 && /^[⚙✕×✓+]\s*/.test(first.data)) first.data = first.data.replace(/^[⚙✕×✓+]\s*/, "");
    const i = ico(name);
    i.classList.add("bico");
    b.prepend(i);
  }
}
function iconizing() {
  iconize(document.body);
  let queued = new Set();
  new MutationObserver((list) => {
    for (const r of list) {
      const n = r.target.nodeType === 1 ? r.target : r.target.parentElement;
      if (n) queued.add(n.closest("button") || n);
      for (const a of r.addedNodes) if (a.nodeType === 1) queued.add(a);
    }
    const todo = queued;
    queued = new Set();
    for (const n of todo) if (n.isConnected) iconize(n);
  }).observe(document.body, { childList: true, subtree: true, characterData: true });
}
function ico(name) {
  return svg("svg", { viewBox: "0 0 24 24", class: "ico", "aria-hidden": "true" }, svg("path", { d: ICONS[name] }));
}

// ── colors: facts, reasoned arguments, emotional appeals, and tone ─────────────

const APPEALS = ["reason", "emotion", "both"];
function apKind(x) { return x && APPEALS.includes(x.appeal) ? x.appeal : ""; }
function apClass(x) { const k = apKind(x); return k ? "ap ap-" + k : ""; }
function apTag(x) {
  const k = apKind(x);
  if (!k) return null;
  let emo = "";
  if (k !== "reason" && x.emotion) {
    const named = t("emo." + x.emotion);
    emo = " · " + (named === "emo." + x.emotion ? x.emotion : named);
  }
  return el("span", { class: "tag tag-" + k, text: t("ap." + k) + emo });
}
function factTag() { return el("span", { class: "tag tag-fact", text: t("ap.fact") }); }

const TONES = [-2, -1, 0, 1, 2];
function toneTag(v, toward) {
  if (typeof v !== "number" || !TONES.includes(v)) return null;
  return el("span", { class: "tone t" + (v + 2), title: toward ? t("tone.toward", { who: toward }) : null },
    el("i", { class: "tdot", "aria-hidden": "true" }), el("span", { text: t("tone." + (v + 2)) }));
}

// Sentiment and fact highlighting. The analysis labels each point with its
// tone (-2 hostile .. 2 approving) and its kind: "fact" when it reads as a plain
// checkable statement, "claim" for one party's assertion, "opinion". Labels say
// how a point reads, never whether it is true: readers check that themselves.
const KINDS = ["fact", "claim", "opinion"];
function kindOf(x) { return x && KINDS.includes(x.kind) ? x.kind : ""; }
function toneOf(x) { return x && TONES.includes(x.tone) ? x.tone : null; }
function hl(x, text) {
  // Source text is Markdown, so a point may carry inline Markdown (bold, a link).
  if (!text) return "";
  return labelled(x, mdInline(String(text)));
}

// Words with their labels: kind (underline), tone (background), appeal (Aristotle's
// logos and pathos: a mark under the words), the rhetorical device (a small flag),
// and, when the words rest on sources, the sources' own words on hover or tap.
// Story points and Markdown spans ([words]{.claim tone=-1 device=authority}) both
// come here.
function labelled(x, kids) {
  const k = kindOf(x), v = toneOf(x), ap = apKind(x), d = deviceOf(x), w = weightOf(x), c = catOf(x);
  const hasSrc = !!(S.story && ((x && x.quotes && x.quotes.length) || (x && x.refs && x.refs.length)));
  if (!k && v === null && !ap && !d && !w && !hasSrc) return el("span", {}, ...kids);
  const inspect = hasSrc || !!d;
  const n = el("span", { class: ["hl", w ? "w-" + w : k ? "k-" + k : "", v !== null ? "s" + (v + 2) : "", inspect ? "has-src" : ""].filter(Boolean).join(" "),
    title: inspect ? null : labelTip(x) || null, tabindex: inspect ? "0" : null }, ...kids);
  if (inspect) {
    n.setAttribute("role", "button");
    n.setAttribute("aria-expanded", "false");
    n.addEventListener("click", (e) => {
      if (e.target.closest("a,button")) return;
      // Selecting words is for verifying them (selectionBar), not for this card.
      const sel = window.getSelection();
      if (sel && !sel.isCollapsed) return;
      toggleDossier(n, x);
    });
    n.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); toggleDossier(n, x); } });
  }
  // The dialectical category, as the design's coloured dot after the words; the
  // tactic's name shows when the passage is inspected.
  return c ? el("span", { class: "lab" }, n, el("i", { class: "cat c-" + c, role: "img", "aria-label": catName(x) })) : n;
}

// One method for every analysis (rhetoric.rs METHOD): evidence weight, Bayesian
// (how far a point should move the odds, from what it cites), sentiment, and the
// rhetorical device, grouped in four dialectical categories.
const WEIGHTS = ["high", "prior", "null"];
function weightOf(x) {
  if (!x) return "";
  if (WEIGHTS.includes(x.weight)) return x.weight;
  // Stories built before weights: the same rules from what a point cites.
  if (!kindOf(x) && !Array.isArray(x.refs)) return "";
  const n = Array.isArray(x.refs) ? x.refs.length : 0;
  return !n ? (Array.isArray(x.refs) ? "null" : "") : n >= 2 && x.kind === "fact" ? "high" : "prior";
}
const CATS = { logic: [], distortion: ["extension", "equivocation", "generalization", "false_choice", "cherry_picking", "false_cause"],
  authority: ["authority", "ad_hominem"], diversion: ["diversion", "loaded_words", "unfalsifiable"] };
function catOf(x) {
  const d = deviceOf(x);
  if (d) return Object.keys(CATS).find((c) => CATS[c].includes(d));
  const ap = apKind(x);
  return ap === "reason" ? "logic" : ap ? "authority" : "";
}
const STRATAGEM = { extension: 1, equivocation: 2, generalization: 3, loaded_words: 12, false_choice: 13, diversion: 29, authority: 30, ad_hominem: 38 };
function tacticName(d) { return STRATAGEM[d] ? t("dv.strat", { n: STRATAGEM[d], name: t("dv." + d) }) : t("dv." + d); }
function catName(x) {
  const c = catOf(x), d = deviceOf(x);
  if (!c) return "";
  const emo = !d && x.emotion && apKind(x) !== "reason" ? emoName(x.emotion) : "";
  return [t("c." + c), d ? tacticName(d) : emo].filter(Boolean).join(" · ");
}
// How many independent sources a point rests on, as the program counted them
// (voices.rs); null in stories built before it did.
function voicesOf(x) { return x && Number.isInteger(x.independent) ? x.independent : null; }
function voicesText(x) {
  const n = voicesOf(x);
  if (n === null || !(x.refs || []).length) return "";
  return n > 1 ? t("vo.n", { n }) : t("vo." + n);
}
// The weight's short name. A point that several report is not "single-source": what is
// left to trust there is the one who says it.
function weightName(x) {
  const w = weightOf(x);
  return !w ? "" : w === "prior" && voicesOf(x) > 1 ? t("w.indirect") : t("w." + w);
}
function labelTip(x) {
  const v = toneOf(x);
  return [weightName(x), voicesText(x), catName(x), v !== null ? t("hl.toneIs", { tone: t("tone." + (v + 2)) }) : ""].filter(Boolean).join(" · ");
}
// The design's badges: evidence weight, then the dialectical category.
function pill(cls, text, title) { return el("span", { class: "pill " + cls, title: title || null }, el("i", { "aria-hidden": "true" }), el("span", { text })); }
function pills(x) {
  const w = weightOf(x), c = catOf(x), d = deviceOf(x), n = voicesText(x);
  const out = [w ? pill("p-w-" + w, voicesOf(x) > 1 && w === "prior" ? t("w.indirect") : t("w." + w + "Long"), t("w." + w + ".what")) : null,
    n ? pill("p-src", n, t("vo.what")) : null,
    c ? pill("p-c-" + c, catName(x), d ? t("dv." + d + ".what") + " " + t("dv." + d + ".src") + "." : t("c." + c + ".what")) : null].filter(Boolean);
  return out.length ? el("span", { class: "pills" }, out) : null;
}

// Rhetorical devices, after Schopenhauer's The Art of Being Right and other
// classics of critical thinking (rhetoric.rs has the same list).
const DEVICES = ["extension", "equivocation", "generalization", "loaded_words", "false_choice", "diversion", "authority", "ad_hominem", "cherry_picking", "false_cause", "unfalsifiable"];
function deviceOf(x) { return x && DEVICES.includes(x.device) ? x.device : ""; }

// [words]{.claim .emotion tone=-1 device=authority emotion=fear} → the labels.
function mdAttrs(s) {
  const x = {};
  for (const tok of s.trim().split(/\s+/)) {
    if (tok.startsWith(".")) {
      const c = tok.slice(1);
      if (KINDS.includes(c)) x.kind = c;
      else if (APPEALS.includes(c)) x.appeal = c;
      else if (DEVICES.includes(c)) x.device = c;
      else if (WEIGHTS.includes(c)) x.weight = c;
    } else {
      const [key, val] = tok.split("=");
      if (key === "tone" && TONES.includes(Number(val))) x.tone = Number(val);
      else if (key === "device" && DEVICES.includes(val)) x.device = val;
      else if (key === "weight" && WEIGHTS.includes(val)) x.weight = val;
      else if (key === "emotion" && /^[\p{L}]{2,24}$/u.test(val || "")) x.emotion = val;
      else if (key === "ref" && /^\d{1,3}$/.test(val || "")) x.refs = [Number(val)];
    }
  }
  return x;
}

// Scripts written right to left.
function rtlLang(l) { return ["ar", "fa", "he", "ur", "ps", "yi"].includes(String(l || "").slice(0, 2)); }
// The short origin tag of the design: FR, 中文, РУ, AR…
function langTag(l) {
  const k = String(l || "").slice(0, 2).toLowerCase();
  return { zh: "中文", ru: "РУ", ja: "日本", ko: "한국", ar: "AR", uk: "УК", fa: "FA", he: "HE" }[k] || k.toUpperCase();
}

// The quotes a story keeps from these sources, best first for a sentence: those
// sharing the most words with it.
function quotesFor(st, nums, text) {
  const want = new Set(nums), found = [];
  const walk = (v) => {
    if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === "object") {
      // A quote's number may be stored as text ("15") by older builds.
      for (const q of Array.isArray(v.quotes) ? v.quotes : []) if (q && want.has(Number(q.ref)) && q.text) found.push({ ...q, ref: Number(q.ref) });
      for (const [k, x] of Object.entries(v)) if (k !== "quotes" && k !== "refs" && k !== "rewrite" && k !== "additions") walk(x);
    }
  };
  walk(st);
  const words = new Set(String(text || "").toLowerCase().split(/[^\p{L}\p{N}]+/u).filter((w) => w.length > 3));
  const score = (q) => String((q.gloss || "") + " " + q.text).toLowerCase().split(/[^\p{L}\p{N}]+/u).filter((w) => words.has(w)).length;
  const seen = new Set();
  return found.sort((a, b) => score(b) - score(a)).filter((q) => !seen.has(q.ref + q.text) && seen.add(q.ref + q.text))
    .filter((q, i, all) => all.findIndex((o) => o.ref === q.ref) === i || i < 2).slice(0, 3);
}

// The design's source dossier (design/overall_analysis): what a source printed,
// in its own language and direction, the words around it, the literal
// translation, and the link to the original. Shown in the page, under the
// paragraph that cites it: never a hover card.
function dossierCard(st, n, q, x) {
  const r = (st.refs || [])[n - 1];
  if (!r) return null;
  const lang = r.lang || "", written = st.lang || S.written || "en";
  const foreign = lang && lang.slice(0, 2) !== written.slice(0, 2);
  const w = x ? weightOf(x) : "";
  const dir = rtlLang(lang) ? "rtl" : "auto";
  const words = q && q.text
    ? el("blockquote", { class: "dos-q", lang: lang || null, dir },
        q.before ? el("span", { class: "src-ctx", text: (/^[\s\p{P}]/u.test(q.before) ? "" : "… ") + q.before }) : null,
        el("mark", { text: q.text }),
        q.after ? el("span", { class: "src-ctx", text: q.after + (q.after.length > 120 ? " …" : "") }) : null)
    : el("p", { class: "dos-q dos-title", lang: lang || null, dir, text: r.title || r.url });
  const tr = el("p", { class: "dos-tr", lang: written, hidden: !(q && q.gloss && foreign), text: q && q.gloss ? "“" + q.gloss + "”" : "" });
  const status = el("span", { class: "note", "aria-live": "polite" });
  // No literal translation kept: the reader's browser or their own model makes one.
  const trBtn = foreign && !(q && q.gloss) ? el("button", { type: "button", class: "mini", "data-icon": "globe", text: t("dos.translate"), onclick: async (ev) => {
    const text = q && q.text ? q.text : r.title || "";
    if ("Translator" in self) {
      ev.target.disabled = true;
      try { const tl = await Translator.create({ sourceLanguage: lang, targetLanguage: S.lang }); tr.textContent = "“" + await tl.translate(text) + "”"; tr.lang = S.lang; tr.hidden = false; ev.target.remove(); return; }
      catch (_) { ev.target.disabled = false; }
    }
    openAssistant(t("src.trStarter", { outlet: r.outlet || r.site, text }));
  } }) : null;
  return el("aside", { class: "dossier" + (r.rival ? " rival" : ""), "aria-label": t("dos.label", { n }) },
    el("div", { class: "dos-h" },
      el("div", { class: "dos-who" },
        el("span", { class: "dos-n", text: "[" + n + "]" + (lang ? " " + langTag(lang) : "") }),
        el("b", { text: r.outlet || r.site }),
        el("span", { class: "dos-c" + (r.rival ? " rival" : ""), text: [r.country ? country(r.country) : t("src.noCountry"), r.rival ? t("src.rival") : r.origin ? t("src.origin") : ""].filter(Boolean).join(" · ") })),
      el("span", { class: "dos-r" }, w ? el("span", { class: "dos-w p-w-" + w, text: weightName(x) }) : null, trBtn, ext(r.url, t("dos.original")))),
    q && q.text ? null : el("p", { class: "note dos-lab", text: t("src.noQuote") }),
    words, tr, status);
}

// The best kept quote of source n for these words, if any.
function quoteOf(st, n, text, x) {
  const own = ((x && x.quotes) || []).find((q) => q && Number(q.ref) === n && q.text);
  return own || quotesFor(st, [n], text).find((q) => q.ref === n) || null;
}

// Open (or close) the dossier of a passage or a source number, under its paragraph.
function toggleDossier(anchor, x) {
  const st = S.story;
  if (!st) return;
  if (anchor._dos && anchor._dos.isConnected) { anchor._dos.remove(); anchor._dos = null; anchor.setAttribute("aria-expanded", "false"); return; }
  const block = anchor.closest(".art-tbl, .md-table, table, li, p, blockquote, .aq-arg, .rk") || anchor;
  const at = block.matches("table") ? (block.closest(".art-tbl, .md-table") || block) : block;
  const text = block.textContent || "";
  const nums = [...new Set((x.refs || []).concat((x.quotes || []).map((q) => Number(q.ref))))].filter((n) => (st.refs || [])[n - 1]);
  const d = deviceOf(x), v = toneOf(x);
  const how = x.cited || (!d && !weightOf(x) && v === null) ? null : el("div", { class: "ins-how" },
    pills(x),
    d ? el("p", {}, el("b", { text: tacticName(d) + ". " }), t("dv." + d + ".what"), " ", el("span", { class: "note", text: t("dv." + d + ".src") + "." })) : null,
    d ? el("p", { class: "ins-q", text: t("dv.askIt", { q: t("dv." + d + ".ask") }) }) : null,
    weightOf(x) ? el("p", { class: "note", text: t("w." + weightOf(x) + ".what") }) : null);
  const box = el("div", { class: "dos-open", role: "region", "aria-label": t("dos.title") },
    el("div", { class: "dos-bar" }, el("span", { class: "dos-k", text: t(nums.length ? "dos.title" : "ins.title") }),
      el("button", { type: "button", class: "ibtn", "aria-label": t("dos.close"), title: t("dos.close"), onclick: () => toggleDossier(anchor, x) }, ico("x"))),
    how, nums.slice(0, 4).map((n) => dossierCard(st, n, quoteOf(st, n, text, x), x.cited ? null : x)),
    nums.length ? null : el("p", { class: "note", text: t("dos.none") }));
  if (at.matches("li")) at.append(box); else at.after(box);
  anchor._dos = box;
  anchor.setAttribute("aria-expanded", "true");
  box.scrollIntoView({ block: "nearest", behavior: "smooth" });
}

// The design's interleaved dossier: under each paragraph of prose, the sources it
// cites that the story kept words from, each source once in the page.
function proseDossiers(root, st) {
  const shown = new Set();
  let total = 0;
  const written = (st.lang || S.written || "en").slice(0, 2);
  // Prose and the arguments of the case for and against; not tables or lists.
  for (const p of root.querySelectorAll(".rewrite .md > p, .art-lead > p, .art-q .argb:not(.reb)")) {
    const nums = [...p.querySelectorAll("a.refn")].map((a) => Number((a.textContent.match(/\d+/) || [])[0])).filter(Boolean);
    const cards = [];
    for (const n of [...new Set(nums)]) {
      if (shown.has(n) || cards.length >= 2 || total >= 10) continue;
      const r = (st.refs || [])[n - 1];
      const q = quoteOf(st, n, p.textContent);
      // No words kept from it: a source in another language, or from a rival
      // country, still shows as published (its own title).
      if (!q && !(r && ((r.lang && r.lang.slice(0, 2) !== written) || r.rival))) continue;
      shown.add(n); total++;
      cards.push(dossierCard(st, n, q, { prose: true }));
    }
    if (cards.length) p.after(el("div", { class: "dos-stack" }, cards));
  }
}

// A source number opens its dossier in place; ctrl/⌘-click still opens the page.
function dossierClicks(root) {
  root.addEventListener("click", (e) => {
    const a = e.target.closest("a.refn");
    if (!a || e.ctrlKey || e.metaKey || e.shiftKey || e.button || a.closest(".dossier, .art-srcs")) return;
    const n = Number((a.textContent.match(/\d+/) || [])[0]);
    if (!n) return;
    e.preventDefault();
    toggleDossier(a, { refs: [n], cited: true });
  });
}

// Select words in a story (or an analysis of it) to verify them or refine how
// they are labelled, with Research: checking one claim is the reader's own choice,
// so the site's analysis never does it for everything.
let selBarEl = null;
// The words picked last in the story, kept after the browser's own selection is
// gone (a click on the bar clears it), for the assistant's page note.
let selLast = null;
function selectedPassage() { return selLast && selLast.at > Date.now() - 10 * 60000 ? selLast.text : ""; }
// The passage is read once, when the reader lets go of the mouse (or the keys),
// never while they drag or scroll: reading a long selection again and again is
// what made big selections slow. A long passage keeps its first 4,000 characters.
const SEL_MAX = 4000;
function selectionBar() {
  selBarEl = el("div", { id: "selBar", class: "sel-bar", role: "toolbar", "aria-label": t("sel.label"), hidden: true });
  document.body.append(selBarEl);
  let range = null;
  const picked = () => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !sel.rangeCount) return null;
    const r = sel.getRangeAt(0);
    const within = (n) => { const e = n && (n.nodeType === 1 ? n : n.parentElement); return e && e.closest("#story") && !e.closest("input,textarea,.dos-open,.psa-panel,.sel-bar"); };
    // A selection may start or end outside the story's text (a heading, the rail):
    // it counts when either end is in the story.
    if (!within(r.startContainer) && !within(r.endContainer)) return null;
    const raw = sel.toString();
    if (raw.replace(/\s+/g, "").length < 4) return null;
    const text = raw.replace(/\s+/g, " ").trim();
    const blockOf = (n) => { const e = n && (n.nodeType === 1 ? n : n.parentElement); const b = e && e.closest("[data-anchor]"); return b ? b.dataset.anchor : ""; };
    const anchors = [...new Set([blockOf(r.startContainer), blockOf(r.endContainer)].filter(Boolean))];
    return { text: text.length > SEL_MAX ? text.slice(0, SEL_MAX - 1) + "…" : text, words: text.split(" ").length, range: r.cloneRange(), anchors };
  };
  const ask = (key) => {
    const p = selBarEl._last;
    selBarEl.hidden = true;
    window.getSelection().removeAllRanges();
    if (!p) return;
    if (p.anchors && p.anchors.length) pickBlock(p.anchors, key === "sel.refineStarter" ? "refine" : "check");
    openAssistant(t(key, { text: p.text.slice(0, 1500) + (p.text.length > 1500 ? "…" : ""), title: (S.current && S.current.title) || "", id: (S.current && S.current.id) || "" }) + " " + t("sel.publish"));
  };
  // The chosen words stay marked while Research works on them, even once the
  // browser's own selection is gone (CSS Custom Highlight API where there is one).
  const mark = (r) => {
    if (!(window.CSS && CSS.highlights && window.Highlight)) return;
    if (r) CSS.highlights.set("picked", new Highlight(r)); else CSS.highlights.delete("picked");
  };
  const count = el("span", { class: "sel-what", "aria-live": "polite" });
  const btn = (key, icon, starter) => el("button", { type: "button", "data-icon": icon, text: t(key),
    onpointerdown: (e) => e.preventDefault(), onclick: () => ask(starter) });
  const editBtn = el("button", { type: "button", "data-icon": "edit", text: t("sel.edit"), onpointerdown: (e) => e.preventDefault(), onclick: () => {
    const p = selBarEl._last;
    selBarEl.hidden = true;
    window.getSelection().removeAllRanges();
    if (p && p.anchors.length) contribute("edit", p.anchors, t("sel.editWords", { text: p.text.slice(0, 600) }));
  } });
  selBarEl.append(count, btn("sel.verify", "search", "sel.verifyStarter"), btn("sel.refine", "research", "sel.refineStarter"), btn("sel.fake", "eye", "sel.fakeStarter"), editBtn);
  selBarEl._edit = editBtn;
  const place = () => {
    if (!range || selBarEl.hidden) return;
    const narrow = window.matchMedia("(max-width:720px)").matches;
    selBarEl.classList.toggle("sheet", narrow);
    if (narrow) { selBarEl.style.left = selBarEl.style.top = ""; return; }
    // The end of the selection is where the pointer let go, and the bar sits by it.
    const rects = range.getClientRects();
    const rect = rects.length ? rects[rects.length - 1] : range.getBoundingClientRect();
    const w = selBarEl.offsetWidth, h = selBarEl.offsetHeight;
    const left = Math.max(8, Math.min(rect.left + rect.width / 2 - w / 2, window.innerWidth - w - 8));
    const top = rect.bottom + 10 + h < window.innerHeight ? rect.bottom + 10 : Math.max(8, rect.top - h - 10);
    selBarEl.style.left = left + "px";
    selBarEl.style.top = top + "px";
  };
  const update = () => {
    const p = picked();
    if (!p) { selBarEl.hidden = true; range = null; if (!assistantOpen()) mark(null); return; }
    selBarEl._last = p;
    selLast = { text: p.text, at: Date.now() };
    range = p.range;
    mark(range);
    count.textContent = t("sel.chosen", { n: p.words });
    selBarEl._edit.hidden = !p.anchors.length;
    selBarEl.hidden = false;
    place();
  };
  let down = false, timer = 0;
  const later = (ms) => { clearTimeout(timer); timer = setTimeout(update, ms); };
  document.addEventListener("pointerdown", (e) => { if (!e.target.closest || !e.target.closest(".sel-bar")) { down = true; selBarEl.hidden = true; } });
  document.addEventListener("pointerup", () => { if (down) { down = false; later(30); } });
  document.addEventListener("pointercancel", () => { down = false; });
  // Keyboard selections (Shift and the arrows, Ctrl+A) and phones, which select
  // with handles and no pointerup: wait until the selection stops changing.
  document.addEventListener("selectionchange", () => { if (!down) later(350); });
  let frame = 0;
  const follow = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(place); };
  window.addEventListener("scroll", follow, { passive: true });
  window.addEventListener("resize", follow, { passive: true });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") selBarEl.hidden = true; });
}



function grid(list) {
  return list.length ? el("div", { class: "dgrid" }, list.map((s) => dosCard(s, false))) : el("p", { class: "empty", text: t("list.empty") });
}

function section(title, ...kids) {
  return el("section", { class: "blk" }, el("h2", { text: title }), ...kids);
}

function pointList(items, render, cls) {
  const xs = (items || []).filter(Boolean);
  if (!xs.length) return null;
  return el("ul", { class: "points" + (cls ? " " + cls : "") }, xs.map((x) => el("li", {}, render(x))));
}

function setMain(...kids) {
  clear($("main")).append(...kids.filter(Boolean));
  window.scrollTo(0, 0);
  // The assistant's labels and starter questions follow the page (a story, or the rest).
  syncPageAgent();
}

// ── front page ─────────────────────────────────────────────────────────────────

async function front() {
  renderTopics("front");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let ed;
  const pre = S.edPre && S.edPre.lang === S.lang ? S.edPre.p : null;
  S.edPre = null;
  try { ed = (pre && await pre) || await api("GET", "/api/edition?lang=" + S.lang); }
  catch (e) { return setMain(el("p", { class: "empty", text: why(e) })); }
  // While a front page is being built, each story appears as soon as it is ready.
  const content = el("div");
  const box = editionProgress(false, async () => {
    try { await frontStories(content, await api("GET", "/api/edition?lang=" + S.lang)); } catch (_) {}
  });
  setMain(box, content);
  await frontStories(content, ed);
}

// The front page leads with the best-covered story: the most sources, with each
// source from a rival country counting three times, so the lead shows both sides.
function leadOf(list) {
  const n = (s) => typeof s.refs === "number" ? s.refs : (s.refs || []).length;
  const score = (s) => n(s) + 3 * (s.rivalRefs || 0) + (s.dek ? 1 : 0);
  // A story that rests on one social post leads only when nothing else can.
  const reported = list.filter((s) => !s.post);
  const pool = reported.length ? reported : list;
  return pool.reduce((best, s) => score(s) > score(best) ? s : best, pool[0]);
}

// The front page's build: which step, which story, how many are ready. Polls
// while a build runs and calls onReady when another story is ready or it ends.
// `always` (the admin page) also shows it when nothing is running.
function editionProgress(always, onReady) {
  const box = el("div", { class: "edprog", "aria-live": "polite" });
  let seen = null;
  let running = false;
  const draw = (st) => {
    const ready = (st.built || 0) + (st.reused || 0);
    const d = st.detail || {};
    const kids = [];
    if (st.running) {
      kids.push(el("p", { class: "edhd" }, el("strong", { text: t("ed.building") }), " · ",
        st.step === "building" ? t("ed.story", { n: d.n, of: d.of, title: d.title || "" }) : t("ed.step." + st.step)));
      if (st.step === "building") {
        kids.push(el("progress", { max: String(d.of || 1), value: String(Math.max(0, (d.n || 1) - 1)) }));
        kids.push(el("p", { class: "note" }, st.phase ? t("step." + st.phase) : t("step.start"), " · ",
          t("ed.ready", { n: ready }), " · ", t("ed.updated", { when: date(st.at, true) })));
      } else {
        kids.push(el("p", { class: "note", text: t("ed.updated", { when: date(st.at, true) }) }));
      }
    } else if (always && st.stopped) {
      kids.push(el("p", { class: "note", text: t("ed.stopped") }));
    } else if (always && st.stalled) {
      // A stalled or failed build is the operator's news, shown on the admin page; the
      // front page still has its stories, so a visitor sees nothing about it.
      kids.push(el("p", { class: "note", text: t("ed.stalled", { when: date(st.next || st.at, true) }) }));
    } else if (always && st.step === "failed") {
      kids.push(el("p", { class: "warn", text: t("ed.failed", { when: date(st.next, true) }) }));
      if (st.detail && st.detail.error) kids.push(el("p", { class: "note", text: st.detail.error }));
    } else if (always) {
      kids.push(el("p", { class: "note", text: st.enabled ? (st.next ? t("ed.next", { when: date(st.next, true) }) : "") : t("ed.off") }));
      if (st.step === "done" && d.stories) kids.push(el("p", { class: "note", text: t("ed.lastDone", { n: d.stories, when: date(st.at, true) }) }));
    }
    if (always && (st.failedCount || (st.problems || []).length)) {
      const items = (st.failed || []).map((f) => el("li", {}, el("strong", { text: f.title }), ": ", f.error))
        .concat((st.problems || []).map((p) => el("li", { text: p })));
      kids.push(el("details", {}, el("summary", { text: t("ed.problems", { n: items.length }) }), el("ul", { class: "points small" }, items)));
    }
    box.replaceChildren(...kids);
    box.hidden = !kids.length;
    if (seen !== null && (ready !== seen.ready || (seen.running && !st.running))) onReady && onReady();
    seen = { ready, running: st.running };
    running = st.running;
  };
  const poll = async () => { try { draw(await api("GET", "/api/edition/status")); } catch (_) {} };
  box.hidden = true;
  poll();
  // Every 6 seconds while a build runs; a minute otherwise, to notice one start.
  let n = 0;
  every(6000, () => { n += 1; if (running || n % 10 === 0) poll(); });
  return box;
}

async function discussedBlock() {
  try {
    const r = await api("GET", "/api/stories?kind=discussed&lang=" + S.lang);
    const xs = (r.stories || []).slice(0, 6);
    if (!xs.length) return null;
    return el("div", {}, el("div", { class: "secthd" }, el("h2", { text: t("nav.discussed") }), nav("/discussed", t("list.all"))), grid(xs));
  } catch (_) { return null; }
}



// ── lists ──────────────────────────────────────────────────────────────────────

async function listPage(active, heading, intro, query) {
  renderTopics(active);
  pageMeta(heading, "");
  const box = el("div", {});
  const more = el("button", { class: "ghost", text: t("list.more"), hidden: true });
  setMain(el("div", { class: "secthd" }, el("h2", { text: heading })), intro, box, more);
  let before = null;
  const load = async () => {
    more.disabled = true;
    try {
      const r = await api("GET", "/api/stories?" + query + "&lang=" + S.lang + (before ? "&before=" + before : ""));
      const xs = r.stories || [];
      // Admins: a section with nothing, or nothing from today, can fetch today's news.
      if (!before && S.me.admin && active.startsWith("topic:")) {
        const topic = active.slice(6);
        const newest = xs.length ? xs[0].created : 0;
        const stale = !xs.length || (newest > 0 && Date.now() / 1000 - newest > 86400);
        box.append(el("div", { class: "sec-fetch" + (stale ? " stale" : "") },
          el("span", { class: "note", text: !xs.length ? t("sec.none") : !newest ? "" : stale ? t("sec.stale", { when: date(newest) }) : t("sec.fresh", { when: date(newest, true) }) }),
          el("button", { type: "button", class: stale ? "go" : "ghost", "data-icon": "refresh", text: t("sec.fetch"),
            onclick: () => fetchSection(topic, () => listPage(active, heading, intro, query)) })));
      }
      if (!before && !xs.length) box.append(el("p", { class: "empty", text: t("list.empty") }));
      else if (xs.length) box.append(grid(xs));
      before = xs.length ? xs[xs.length - 1].created : before;
      more.hidden = xs.length < 30;
    } catch (e) { box.append(el("p", { class: "note", text: why(e) })); }
    more.disabled = false;
  };
  more.addEventListener("click", load);
  await load();
}

async function trendPage(slug) {
  const tr = S.trends.find((x) => x.slug === slug);
  if (!tr) return listPage("trend:" + slug, slug, null, "trend=" + encodeURIComponent(slug));
  const intro = el("div", { class: "trend-intro" },
    el("p", { class: "kick" }, el("span", { text: t("nav.trending") }), el("span", { text: t("topic." + (tr.topic || "world")) })),
    tr.summary ? el("p", { class: "dek", text: tr.summary }) : null,
    el("p", { class: "note", text: t("trend.signals") }),
    el("ul", { class: "signals" }, (tr.signals || []).map((s) => el("li", {},
      el("span", { class: "chip", text: s.source }), " ", ext(s.url, s.title)))),
    el("p", {}, el("button", { class: "go", text: t("trend.discuss"),
      onclick: () => openDiscuss({ title: tr.name, query: tr.query, trend: tr.slug }) })),
    el("h3", { class: "sub", text: t("trend.stories") }));
  await listPage("trend:" + slug, tr.name, intro, "trend=" + encodeURIComponent(slug));
}

async function archivePage() {
  renderTopics("archive");
  const box = el("div", {});
  setMain(el("div", { class: "secthd" }, el("h2", { text: t("nav.archive") })),
    el("p", { class: "note", text: t("archive.intro", { days: S.cfg.retention.days, grace: S.cfg.retention.graceDays }) }), box);
  try {
    const r = await api("GET", "/api/archive?lang=" + S.lang);
    const xs = r.stories || [];
    if (!xs.length) return box.append(el("p", { class: "empty", text: t("archive.empty") }));
    for (const s of xs) {
      const status = el("span", { class: "note", "aria-live": "polite" });
      box.append(el("div", { class: "arch" },
        el("div", {}, el("b", {}, nav("/story/" + encodeURIComponent(s.id), s.title)),
          el("div", { class: "note", text: t("archive.deletes", { when: date(s.deletesAt) }) })),
        el("div", {}, recoverButton(s.id, status), " ", status)));
    }
  } catch (e) { box.append(el("p", { class: "note", text: why(e) })); }
}

function recoverButton(id, status) {
  return el("button", { text: t("archive.recover"), onclick: async (ev) => {
    if (!isMember()) { status.replaceChildren(memberPrompt()); return; }
    ev.target.disabled = true;
    try {
      const r = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/recover");
      status.textContent = t("archive.kept", { when: date(r.keptUntil) });
    } catch (e) { status.textContent = why(e); ev.target.disabled = false; }
  } });
}

// ── a story ────────────────────────────────────────────────────────────────────

async function storyPage(id) {
  renderTopics("");
  // The server sent this story as plain HTML for page readers: it stays until
  // the full page is drawn, in place of "Loading".
  const ssr = $("ssr");
  if (!(ssr && ssr.dataset.id === id)) setMain(el("p", { class: "empty", text: t("loading") }));
  let r;
  const tr = S.trOrig.has(id + ":" + S.lang) ? "" : "&tr=1";
  try { r = await api("GET", "/api/stories/" + encodeURIComponent(id) + "?lang=" + S.lang + tr); }
  catch (e) { return setMain(el("p", { class: "empty", text: e.status === 404 ? t("story.missing") : why(e) })); }
  renderStory(id, r);
}

// Stories are shown as written. A reader who wants another language asks for
// it: the site's model (made once, kept for everyone), their own AI over MCP
// (prompt translate_story), or their browser's own translator.
function trBy(b) {
  if (!b) return "";
  return b.kind === "reader" ? t("tr.byReader", { handle: b.handle || "", model: b.model || t("an.noModel") }) : t("tr.bySite");
}

// One line under the title when the story is in another language than the
// reader's: translate it (with the Research assistant's model), show the kept
// translation or the original, or finish a partial one. Nothing else is in the way.
function trBar(id, r) {
  const written = r.written || r.story.lang || "en";
  const shown = r.shown || written;
  if (written === S.lang && shown === written) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  const line = (...kids) => el("p", { class: "tr-line", role: "note" }, ...kids, status);
  const part = r.translationPart && r.translationPart.of ? r.translationPart : null;
  // The rest is translated here, with the reader's model, part by part (only what is missing).
  const rest = () => el("button", { type: "button", class: "mini go", "data-icon": "research", text: t("tr.rest", { n: part.of - part.done }),
    onclick: (ev) => assistantTranslate(id, ev.currentTarget, status) });
  if (shown !== written) {
    return line(
      el("button", { type: "button", class: "mini", text: t("tr.original", { lang: nativeName(written) }), onclick: () => { S.trShown.delete(id); S.trOrig.add(id + ":" + S.lang); storyPage(id); } }),
      part ? rest() : null);
  }
  const show = el("button", { type: "button", class: "mini go", text: t("tr.show"), onclick: () => { S.trOrig.delete(id + ":" + S.lang); S.trShown.add(id); storyPage(id); } });
  if (r.translation === "done") return line(el("span", { text: t("tr.ready", { lang: nativeName(S.lang) }) }), show);
  if (r.translation === "partial") return line(show, part ? rest() : null);
  if (r.translation === "pending") return line(el("span", { text: t("tr.wait") }));
  // The language it is written in, as its flag (the words stay for screen readers and on hover).
  const said = t("tr.written", { lang: nativeName(written) });
  const pic = flagPic(written);
  if (pic) pic.classList.add("tr-flag");
  return line(pic ? el("span", { class: "tr-written", role: "img", "aria-label": said, title: said }, pic) : el("span", { text: said }),
    el("button", { type: "button", class: "mini go", "data-icon": "research", text: t("tr.siteGo", { lang: nativeName(S.lang) }), title: t("tl.asstNote"),
      onclick: (ev) => assistantTranslate(id, ev.currentTarget, status) }),
    "Translator" in self ? el("button", { type: "button", class: "mini", "data-icon": "globe", text: t("tr.browserGo"), onclick: () => browserTranslate(written, S.lang, status) }) : null);
}

// The site's model, only on request; then the translation is shown.
// The model set up in the Research assistant (the reader's own provider and key,
// or the site's assistant model when none), called from this page: translations
// are made on the reader's side, never by the site's configured models.
async function assistantLlm() {
  const engine = S.engine || await openAssistant("");
  S.engine = engine;
  const llm = engine && engine.top && engine.top.llm;
  const trModel = typeof translateModelOverride === "function" ? translateModelOverride() : "";
  const model = (trModel || (engine && engine.modelOverride) || (engine && engine.callerModel && engine.callerModel()) || "").trim();
  if (!llm || llm.mock || !model) throw new Error(t("tl.noModel"));
  // A call that runs past these limits is stopped, so a busy or slow free model gives
  // an answer to act on instead of "translating" that never ends. A reasoning model
  // may think in silence first, so the shorter limit counts only once text arrives.
  const ask = async (system, user, onText) => {
    const ctl = new AbortController();
    let idle = 0;
    const stop = () => ctl.abort(Object.assign(new Error(t("tl.slow", { m: model })), { slow: true }));
    const cap = setTimeout(stop, ASK_LIMIT_MS);
    if (onText) onText(0);
    let chars = 0;
    const kick = (d) => { chars += String(d || "").length; onText && onText(chars); clearTimeout(idle); idle = setTimeout(stop, ASK_IDLE_MS); };
    try {
      const r = await llm.chat({ model, messages: [{ role: "system", content: system }, { role: "user", content: user }], signal: ctl.signal, onContentDelta: kick });
      return String(r.content || "");
    } catch (e) {
      if (ctl.signal.aborted && ctl.signal.reason && ctl.signal.reason.slow) throw ctl.signal.reason;
      throw e;
    } finally { clearTimeout(cap); clearTimeout(idle); }
  };
  return { model, ask };
}

// How long one model call may take, and how long it may pause once it has started writing.
const ASK_LIMIT_MS = 360000;
const ASK_IDLE_MS = 90000;

// "Translating…" with what the model is doing and the time it has taken, redrawn
// every second, so a slow model reads as working. Returns {wrote(chars), stop()}.
function ticking(status, text) {
  const t0 = Date.now();
  const secs = new Intl.NumberFormat(S.lang, { style: "unit", unit: "second", unitDisplay: "narrow" });
  const count = new Intl.NumberFormat(S.lang);
  let chars = 0;
  const draw = () => {
    const doing = chars ? t("tl.writing", { n: count.format(chars) }) : t("tl.thinking");
    status.textContent = text + " " + doing + " · " + secs.format(Math.round((Date.now() - t0) / 1000));
  };
  draw();
  const h = setInterval(draw, 1000);
  return { wrote: (n) => { chars = n; }, stop: () => clearInterval(h) };
}

// The last JSON value in a reply (a reasoning model may think aloud before it).
function lastJson(text) {
  const s = String(text).replace(/```(?:json)?/g, "");
  for (let i = s.lastIndexOf("{"); i >= 0; i = s.lastIndexOf("{", i - 1)) {
    try { return JSON.parse(s.slice(i, s.lastIndexOf("}") + 1)); } catch (_) {}
    if (i === 0) break;
  }
  return null;
}

const TR_SYS = "You are a professional news translator. Translate each string faithfully and neutrally, keeping names of people, places and outlets recognisable, numbers unchanged, Markdown and {…} label attributes as they are (translate only the words), and [n] source numbers. Reply with JSON only, last: {\"t\": [one translated string per input string, same order, same count]}.";

// With `partial`, a part that fails leaves null for its texts instead of
// throwing, so what worked is kept.
async function translateStrings(m, texts, lang, onStep, partial, onText) {
  const out = [];
  let chunk = [], chars = 0;
  const chunks = [];
  for (const s of texts) {
    if (chunk.length && (chunk.length >= 30 || chars + s.length > 4000)) { chunks.push(chunk); chunk = []; chars = 0; }
    chunk.push(s); chars += s.length;
  }
  if (chunk.length) chunks.push(chunk);
  for (const [i, c] of chunks.entries()) {
    onStep && onStep(i + 1, chunks.length);
    let got = null;
    for (let a = 0; a < 2 && !got; a++) {
      let reply = "";
      try { reply = await m.ask(TR_SYS, "Target language: " + nativeName(lang) + " (" + lang + ")\nStrings (" + c.length + "): " + JSON.stringify(c), onText); }
      catch (e) { if (!partial) throw e; translateStrings.lastError = e; break; }
      const v = lastJson(reply);
      const arr = v && (Array.isArray(v.t) ? v.t : null);
      if (arr && arr.length === c.length) got = arr.map((x, j) => (typeof x === "string" && x.trim()) ? x : c[j]);
    }
    if (!got && !partial) throw new Error(t("tl.badReply"));
    out.push(...(got || c.map(() => null)));
  }
  return out;
}

// Apply translated JSON-pointer pairs directly to a story object in memory.
function applyTrPaths(story, pairs) {
  for (const { path, text } of pairs) {
    if (!path || !path.startsWith("/") || typeof text !== "string") continue;
    const keys = path.slice(1).split("/").map((k) => k.replace(/~1/g, "/").replace(/~0/g, "~"));
    let cur = story;
    for (let i = 0; i < keys.length - 1; i++) {
      if (!cur || typeof cur !== "object") { cur = null; break; }
      cur = cur[keys[i]];
    }
    if (cur && typeof cur === "object") cur[keys[keys.length - 1]] = text;
  }
}

// First few words and last few words of a translated batch (for the Agent Log).
function trEdges(done) {
  const clean = (x) => String((x && x.text) || "").replace(/\s+/g, " ").trim();
  const clipHead = (s) => { const w = s.split(" "); return w.length > 4 ? w.slice(0, 4).join(" ") : s.length > 24 ? s.slice(0, 24) : s; };
  const clipTail = (s) => { const w = s.split(" "); return w.length > 4 ? w.slice(-4).join(" ") : s.length > 24 ? s.slice(-24) : s; };
  const first = clean(done[0]);
  const last = clean(done[done.length - 1]);
  if (!first) return "";
  const head = clipHead(first);
  const tail = clipTail(last);
  if (done.length === 1 && head === tail) return "“" + head + "”";
  return "“" + head + " … " + tail + "”";
}

// A story, translated with the assistant's model. Each part replaces the article
// text in place right away as it arrives, and is saved in the background for every
// reader of that language (kept once per language). A part that fails is tried
// again in halves (shorter answers fit a small model's limit).
async function assistantTranslate(id, btn, status) {
  if (btn) btn.disabled = true;
  let liveStatus = status;
  const lang = S.lang;
  const task = globalThis.ANAgentPill && ANAgentPill.startTask
    ? ANAgentPill.startTask({ agent: "translator", q: t("tr.siteGo", { lang: nativeName(lang) }), story: S.current && S.current.id === id ? { id, title: S.current.title } : { id, title: "" } })
    : null;
  const show = async () => {
    S.trOrig.delete(id + ":" + lang);
    S.trShown.add(id);
    await storyPage(id);
  };
  try {
    const m = await assistantLlm();
    if (task) task.model(m.model);
    liveStatus.textContent = t("tl.withModel", { m: m.model });
    const src = await api("GET", "/api/stories/" + encodeURIComponent(id) + "/translation-source?lang=" + encodeURIComponent(lang));
    if (task) task.step("mcp_translation_source", true);
    const items = src.items || src.texts || [];
    if (!items.length || src.existing === "done") {
      if (task) task.done(true);
      await show();
      return;
    }
    const parts = [];
    let part = [], chars = 0;
    for (const x of items) {
      if (part.length && (part.length >= 20 || chars + x.text.length > 3000)) { parts.push(part); part = []; chars = 0; }
      part.push(x); chars += x.text.length;
    }
    if (part.length) parts.push(part);
    let kept = 0, failed = 0, exists = false;
    translateStrings.lastError = null;
    let tick = null;
    const one = async (p) => {
      const tr = await translateStrings(m, p.map((x) => x.text), lang, null, true, (n) => tick && tick.wrote(n));
      return p.map((x, i) => ({ path: x.path, text: tr[i] }));
    };
    const saves = [];
    for (const [n, p] of parts.entries()) {
      tick = ticking(liveStatus, t("tl.part", { m: m.model, n: n + 1, of: parts.length }));
      let got;
      try { got = await one(p); } finally { tick.stop(); }
      const miss = p.filter((_, i) => got[i].text == null);
      // Halves help a model whose answer was cut short; one that was too slow would only be slow twice.
      if (miss.length > 1 && !(translateStrings.lastError && translateStrings.lastError.slow)) {
        const half = Math.ceil(miss.length / 2);
        const again = [...await one(miss.slice(0, half)), ...await one(miss.slice(half))];
        const byPath = new Map(again.filter((x) => x.text != null).map((x) => [x.path, x.text]));
        got = got.map((x) => x.text == null && byPath.has(x.path) ? { ...x, text: byPath.get(x.path) } : x);
      }
      const done = got.filter((x) => x.text != null);
      failed += got.length - done.length;
      // A model too slow for this part will be too slow for the next: stop and say so.
      if (!done.length && translateStrings.lastError && translateStrings.lastError.slow) {
        failed += parts.slice(n + 1).reduce((k, q) => k + q.length, 0);
        break;
      }
      if (!done.length) continue;
      kept += done.length;
      // Replace the article text in place right away instead of waiting for all parts or notes.
      if (S.story && S.current && S.current.id === id && S.storyRes) {
        applyTrPaths(S.story, done);
        S.story.lang = lang;
        S.storyRes = { ...S.storyRes, story: S.story, shown: lang };
        S.trOrig.delete(id + ":" + lang);
        S.trShown.add(id);
        renderStory(id, S.storyRes);
        liveStatus = document.querySelector(".tr-line .note[aria-live]") || liveStatus;
      }
      // Save each part in the background without blocking the live replacement.
      const edges = trEdges(done);
      saves.push(
        api("POST", "/api/stories/" + encodeURIComponent(id) + "/translations", { lang, sig: src.sig, model: m.model, items: done })
          .then(() => { if (task) task.step("mcp_add_translation", true, "", edges); })
          .catch((e) => { if (e && e.code === "exists") exists = true; })
      );
    }
    if (saves.length) await Promise.allSettled(saves);
    if (!kept && !exists) throw translateStrings.lastError || new Error(t("tl.badReply"));
    if (task) task.done(true);
    if (exists || !(S.current && S.current.id === id && S.trActive)) {
      await show();
    } else if (failed) {
      const bar = document.querySelector(".tr-line .note[aria-live]");
      const e = translateStrings.lastError;
      if (bar) bar.textContent = t("tl.someFailed", { n: failed }) + (e ? " " + (e.code ? why(e) : String(e.message || e)) : "");
    } else {
      liveStatus.textContent = "";
    }
  } catch (e) {
    if (task) task.done(false, e);
    if (btn) btn.disabled = false;
    liveStatus.textContent = e.code ? why(e) : String(e.message || e);
  }
}

async function siteTranslate(id, btn, status) {
  btn.disabled = true;
  const lang = S.lang;
  let st;
  try { st = (await api("POST", "/api/stories/" + encodeURIComponent(id) + "/translate", { lang })).status; }
  catch (e) { btn.disabled = false; status.textContent = e.code === "nohouse" ? t("tr.off") : why(e); return; }
  const show = () => { S.trOrig.delete(id + ":" + S.lang); S.trShown.add(id); storyPage(id); };
  if (st === "done") return show();
  if (st === "failed") { btn.disabled = false; status.textContent = t("tr.failed"); return; }
  status.textContent = t("tr.pending");
  let tries = 0;
  const stop = every(4000, async () => {
    tries++;
    if (S.lang !== lang || !$("story") || $("story").dataset.id !== id) return stop();
    try {
      const r = await api("GET", "/api/stories/" + encodeURIComponent(id) + "?lang=" + lang);
      if (r.translation === "done") { stop(); show(); }
      else if (r.translation === "failed" || tries > 60) { stop(); btn.disabled = false; status.textContent = t("tr.failed"); }
    } catch (_) {}
  });
}

// The browser's built-in translator (Translator API), on the reader's device.
// Quotes, code and source titles stay as printed.
async function browserTranslate(from, to, status) {
  const root = $("story");
  if (!root || !("Translator" in self)) return;
  try {
    const can = await Translator.availability({ sourceLanguage: from, targetLanguage: to });
    if (can === "unavailable") { status.textContent = t("tr.browserPair", { from: nativeName(from), to: nativeName(to) }); return; }
    const tr = await Translator.create({ sourceLanguage: from, targetLanguage: to, monitor(m) {
      m.addEventListener("downloadprogress", (e) => { status.textContent = t("tr.browserDownload", { p: Math.round((e.loaded || 0) * 100) }); });
    } });
    status.textContent = t("tr.browserBusy");
    const skip = "button, code, pre, q, blockquote.sig-q, .refs, .srcs, .tr-bar, input, textarea, select, script, style";
    const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, { acceptNode: (n) =>
      n.nodeValue.trim().length > 1 && /\p{L}/u.test(n.nodeValue) && !n.parentElement.closest(skip) ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT });
    const nodes = [];
    while (walk.nextNode()) nodes.push(walk.currentNode);
    for (const n of nodes) {
      try { n.nodeValue = await tr.translate(n.nodeValue); } catch (_) {}
    }
    root.setAttribute("lang", to);
    status.textContent = t("tr.browserDone");
  } catch (_) {
    status.textContent = t("tr.browserFailed");
  }
}

// ── the article body, after design/article_body ───────────────────────────────
// A reading column (the lead in prose, the central question, what the record
// establishes, where coverage diverges, what remains unsettled) beside a rail
// that sums it up (evidence weight, overall tone, coverage by country,
// provenance). The detailed signals fold under "How it was checked".


function weightPill(x) { const w = weightOf(x); return w ? el("span", { class: "wpill p-w-" + w, title: t("w." + w + ".what"), text: weightName(x) }) : null; }

function toneDots(v) {
  if (!TONES.includes(v)) return el("span", { class: "note", text: "–" });
  return el("span", { class: "tdots t" + (v + 2), title: t("tone." + (v + 2)) },
    TONES.map((x) => el("i", { class: x === v ? "on" : null, "aria-hidden": "true" })), el("span", { text: t("tone." + (v + 2)) }));
}

// Who frames it how: each party's view, the appeal or tactic it relies on, its tone.
function divergeBlock(st) {
  const rows = [];
  for (const p of st.perspectives || []) if (p && p.view) rows.push({ who: p.who, x: p, text: p.view });
  for (const d of st.disputed || []) for (const c of d.claims || []) if (c && c.says) rows.push({ who: c.by, x: c, text: c.says });
  if (!rows.length) return null;
  return el("section", { class: "art-sec" },
    el("h2", { text: t("art.diverge") }),
    el("p", { class: "note", text: t("art.divergeIntro") }),
    el("div", { class: "tbl-wrap" }, el("table", { class: "art-tbl dvg" },
      el("thead", {}, el("tr", {}, [t("art.frame"), t("art.tactic"), t("art.tone")].map((h) => el("th", { scope: "col", text: h })))),
      el("tbody", {}, rows.map(({ who: by, x, text }) => el("tr", {},
        el("td", {}, by ? el("b", { class: "dvg-who", text: by }) : null, hl(x, text), " ", refChips(st, x.refs)),
        el("td", { class: "c-tac" + (catOf(x) ? " p-c-" + catOf(x) : "") }, catName(x) || el("span", { class: "note", text: "–" })),
        el("td", {}, toneDots(toneOf(x)))))))));
}

function unsettledBlock(st) {
  const xs = (st.unknowns || []).filter((x) => x && x.text);
  const why = st.why && st.why.text;
  if (!xs.length && !why) return null;
  return el("section", { class: "art-sec art-prose" },
    xs.length ? el("h2", { text: t("art.unsettled") }) : null,
    xs.length ? el("p", {}, xs.map((x, i) => [i ? " " : "", hl(x, x.text), " ", refChips(st, x.refs)])) : null,
    why ? el("h3", { text: t("story.why") }) : null,
    why ? el("p", {}, st.why.text, " ", refChips(st, st.why.refs)) : null,
    (st.blindSpots || []).length ? el("h3", { text: t("story.blind") }) : null,
    pointList(st.blindSpots, (b) => [el("b", { text: b.side + ": " }), b.omits, " ", refChips(st, b.refs)]));
}

// The rail: the story at a glance.
// The summary strip under the headline: evidence weight and tone, then the
// sentiment of each country's coverage; side by side on a desktop, stacked on a phone.
function storyStrip(st) {
  const refs = st.refs || [];
  const cols = [];
  const head = (icon, text) => el("div", { class: "strip-h" }, ico(icon), el("span", { text }));
  // Evidence weight of the key points: disputed ones first, then confirmed.
  const pts = [];
  for (const d of st.disputed || []) if (d && d.text) {
    const ws = (d.claims || []).map(weightOf).filter(Boolean);
    pts.push({ text: d.text, w: ws.includes("high") ? "high" : ws.includes("prior") ? "prior" : ws.length ? "null" : weightOf(d) });
  }
  for (const x of (st.confirmed || []).concat(st.happened || [])) if (x && x.text) pts.push({ text: x.text, w: weightOf(x), name: weightName(x), from: voicesText(x) });
  const shown = pts.filter((p) => p.w).slice(0, 3);
  const sg = (st.signals || {}).sentiment || {};
  const toned = refs.map((x) => x.tone).filter((v) => TONES.includes(v));
  const overall = TONES.includes(sg.overall) ? sg.overall : toned.length ? Math.round(toned.reduce((a, b) => a + b, 0) / toned.length) : null;
  if (shown.length || overall !== null) cols.push(el("div", { class: "strip-c" }, head("info", t("art.railWeight")),
    shown.map((p) => el("div", { class: "meter" },
      el("div", { class: "meter-h" }, el("span", { class: "meter-t", text: p.text.length > 60 ? p.text.slice(0, 58) + "…" : p.text, title: p.text }),
        el("span", { class: "p-w-" + p.w, title: p.from || null, text: p.name || t("w." + p.w) })),
      el("div", { class: "meter-bar w-" + p.w, role: "img", "aria-label": t("w." + p.w) }, ["high", "prior", "null"].map((k, i) =>
        el("i", { class: i < ({ high: 3, prior: 2, null: 1 })[p.w] ? "on" : null }))))),
    overall !== null ? el("div", { class: "meter-h strip-tone" }, el("span", { class: "note", text: t("art.railTone") }),
      el("b", { class: "tone t" + (overall + 2), text: t("tone." + (overall + 2)) })) : null));
  // Sentiment by country, or by perspective for a story researched case by case
  // (its sides are not nations): the mean tone of each group's sources (the
  // method's -2..+2 scale), the largest groups first. Colour is the tone's only.
  const byCase = st.lens === "case" && refs.some((x) => x.angle);
  const by = new Map();
  for (const x of refs) {
    const k = byCase ? x.angle : x.country;
    if (!k || !TONES.includes(x.tone)) continue;
    if (!by.has(k)) by.set(k, { c: k, tones: [] });
    by.get(k).tones.push(x.tone);
  }
  const groups = [...by.values()].sort((a, b) => b.tones.length - a.tones.length).slice(0, 6);
  if (groups.length > 1) cols.push(el("div", { class: "strip-c" }, head(byCase ? "chat" : "globe", t(byCase ? "art.railPerspective" : "art.railSentiment")),
    el("ul", { class: "strip-grid" }, groups.map((g) => {
      const m = meanTone(g.tones);
      return el("li", {},
        el("b", { text: byCase ? g.c : country(g.c) }),
        toneDots(Math.max(-2, Math.min(2, Math.round(m.m)))),
        el("span", { class: "note strip-avg", text: t("sent.avg", { v: (m.m > 0 ? "+" : "") + m.m.toFixed(1), n: m.n }) }));
    }))));
  return el("section", { class: "art-strip", "aria-label": t("art.railLabel") }, cols);
}

// The high-likelihood summary: only the claims the method weighs "high" (two
// independent voices or a primary source), written by a reader's own model from
// the Research assistant, kept for everyone. Made once by any member; refreshed
// by an admin, with their own model too.
// A language's English name, for prompts ("Japanese", not "日本語").
function langEnglishName(code) {
  try { return new Intl.DisplayNames(["en"], { type: "language" }).of(code) || code; } catch (_) { return code; }
}
// Whether a text is mostly in the script its language is written in: a summary
// asked in English must not come back in Japanese because the sources were.
function inScript(text, code) {
  const letters = [...String(text).replace(/\[\d,\s]*\]/g, "")].filter((c) => /\p{L}/u.test(c));
  if (letters.length < 20) return true;
  const share = (re) => letters.filter((c) => re.test(c)).length / letters.length;
  if (code === "ja") return share(/[\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Han}]/u) > 0.5;
  if (code === "zh") return share(/\p{sc=Han}/u) > 0.5;
  if (code === "ru") return share(/\p{sc=Cyrillic}/u) > 0.5;
  return share(/\p{sc=Latin}/u) > 0.7;
}

function likelyBlock(id, st, auto) {
  const high = labelledPoints(st).filter((x) => weightOf(x) === "high" && (x.refs || []).length && (x.text || x.says));
  if (st.likely) return likelyShown(id, st, st.likely);
  if (!high.length) return null;
  const status = el("p", { class: "note", "aria-live": "polite" });
  const btn = el("button", { type: "button", class: "go", "data-icon": "research", text: t("hl.make"), onclick: () => make() });
  const box = el("section", { class: "hl-gen", "aria-labelledby": "hlGenH" },
    el("div", { class: "hl-gen-row" },
      el("div", {}, el("h2", { id: "hlGenH", text: t("hl.title") }), el("p", { class: "note", text: t("hl.intro") })),
      btn),
    status);
  const make = async () => {
    btn.disabled = true;
    try {
      const m = await assistantLlm();
      status.textContent = t("hl.making", { model: m.model });
      // The language chosen at the top: one summary per language, kept for everyone
      // (the claims are quoted in the story's language and their sources').
      const code = S.lang || "en";
      const lang = langEnglishName(code);
      const sys = "You write the high-likelihood summary of a news story, in " + lang + " only. Some claims quote sources in other languages: translate them into " + lang + "; never answer in the language of a quote. Use only the claims given: each is already weighed 'high' (two independent sources or a primary one). Write one paragraph of connected prose (5 to 8 sentences that follow on from each other, with transitions, as a news summary reads, not a list): merge overlapping claims, stay plain and neutral, add nothing the claims do not say, no rumours, no opinions. Give the paragraph sentence by sentence, in reading order, each with the source numbers of the claims it rests on. Reply with JSON only, last: {\"items\": [{\"text\": \"first sentence\", \"refs\": [1, 2]}, {\"text\": \"next sentence\", \"refs\": [3]}]}.";
      const user = "Write every sentence in " + lang + ".\nStory: " + (st.title || "") + "\nClaims:\n" + high.map((x) => "- " + (x.text || x.says) + " [" + x.refs.join(", ") + "]").join("\n");
      let v = null;
      const good = (x) => x && Array.isArray(x.items) && x.items.length && inScript(x.items.map((i) => String(i.text || "")).join(" "), code);
      for (let a = 0; a < 2 && !good(v); a++) {
        // The second try says what went wrong when the first came back in another language.
        const again = a && v && Array.isArray(v.items) && v.items.length ? "\n\nYour last answer was not in " + lang + ". Write it again, in " + lang + " only." : "";
        v = lastJson(await m.ask(sys, user + again));
      }
      if (v && Array.isArray(v.items) && v.items.length && !good(v)) throw new Error(t("hl.wrongLang", { lang: nativeName(code) }));
      if (!v || !Array.isArray(v.items) || !v.items.length) throw new Error(t("hl.failed"));
      const items = v.items.map((x) => ({ text: String(x.text || "").trim(), refs: (x.refs || []).map(Number).filter(Boolean) }));
      let l;
      if (S.me.signedIn) l = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/likely", { items, model: m.model, lang: code });
      else {
        // Not signed in: the same rule as the server, shown to this reader only.
        const ok = new Set(high.flatMap((x) => x.refs));
        const kept = items.map((x) => ({ ...x, refs: x.refs.filter((n) => ok.has(n)) })).filter((x) => x.refs.length && x.text.length >= 10);
        if (!kept.length) throw new Error(t("hl.failed"));
        l = { items: kept, model: m.model, local: true };
      }
      st.likely = l;
      box.replaceWith(likelyShown(id, st, l));
    } catch (e) { status.textContent = why(e); btn.disabled = false; }
  };
  if (auto) queueMicrotask(make);
  return box;
}
function likelyShown(id, st, l) {
  // Refresh (admin): a new summary from the admin's own model replaces this one.
  const refresh = S.me.admin && !l.local ? el("button", { type: "button", class: "ibtn", "aria-label": t("hl.refresh"), title: t("hl.refresh"),
    onclick: (ev) => {
      const box = ev.currentTarget.closest(".hl-sum");
      const gen = likelyBlock(id, { ...st, likely: null }, true);
      if (gen) box.replaceWith(gen);
    } }, ico("refresh")) : null;
  const filtered = (l.filtered || []).filter((n) => (st.refs || [])[n - 1]);
  const n = l.sources || new Set((l.items || []).flatMap((x) => x.refs)).size;
  return el("section", { class: "hl-sum", "aria-labelledby": "hlSumH", lang: l.lang || S.lang || null },
    el("div", { class: "hl-sum-h" },
      el("h2", { id: "hlSumH", text: t("hl.title") }),
      el("span", { class: "hl-sum-k", text: t("hl.meta", { n }) }),
      filtered.length ? el("span", { class: "mono note", text: t("hl.filtered", { refs: filtered.slice(0, 8).map((k) => "[" + k + "]").join(", ") + (filtered.length > 8 ? "…" : "") }) }) : null,
      refresh),
    // One paragraph: each sentence followed by its sources.
    el("p", { class: "hl-sum-p" }, (l.items || []).map((x, i) => [i ? " " : "", x.text, " ", compact(() => refChips(st, x.refs))])),
    el("p", { class: "note", text: l.local ? t("hl.local") : t("hl.by", { by: l.by || "", model: l.model || "" }) }));
}

// Who made the story and with which models: inside "How it was checked", not
// above the article (too much for a first look).
function madeByBlock(st, r) {
  const prov = [];
  if (r.kind === "discussed") prov.push(t("story.discussed"));
  if (st.refreshed) prov.push(t("rf.done", { by: st.refreshed.by, when: date(st.refreshed.at, true), n: (st.refreshed.before || {}).sources || 0, r: (st.refreshed.before || {}).rivals || 0 }));
  if ((st.additions || []).length) prov.push(t("art.additions", { n: st.additions.length }));
  const passes = Object.entries(st.models || {}).filter(([, m]) => m);
  if (st.rewrite && st.rewrite.model) passes.push(["rewrite", st.rewrite.model]);
  if (st.likely && st.likely.model) passes.push(["likely", st.likely.model]);
  if (!prov.length && !passes.length) return null;
  return el("section", { class: "made-by" }, el("h3", { text: t("art.railProv") }),
    prov.map((x) => el("p", { class: "note", text: x })),
    passes.length ? el("div", { class: "strip-passes" }, passes.map(([k, m]) =>
      el("div", { class: "meter-h" }, el("span", { text: t("art.pass." + (["analysis", "plan", "rewrite", "likely"].includes(k) ? k : "other")) }), el("span", { class: "mono note", text: m })))) : null);
}

// The measured signals and the rest of the analysis, folded.
function checkedBlock(id, st, r) {
  const parts = [madeByBlock(st, r || {}), adminDetails(id, st), sentimentBlock(id, st), crossBlock(st), triangulationBlock(id, st), provenanceBlock(id, st),
    coverageBlock(st)].filter(Boolean);
  if (!parts.length) return null;
  return el("details", { class: "art-checked", id: "checked" },
    el("summary", {}, el("span", { text: t("art.howChecked") }), el("span", { class: "note", text: t("art.checkedNote") })), ...parts);
}

function renderStory(id, r) {
  const st = r.story;
  S.trActive = !!(r.shown && r.written && r.shown !== r.written);
  S.current = { id, title: st.title || "", dek: st.dek || "" };
  rememberStory(id, st.title || "");
  renderTopics("topic:" + (st.topic || "world"));
  pageMeta(st.title, st.dek);
  S.story = st;
  S.storyRes = r;
  S.written = r.written || st.lang || "en";
  const same = $("story") && $("story").dataset.id === id;
  if (!same) { S.notes = []; S.storyLog = []; S.picked = null; }
  const archived = !!r.archived;
  const recStatus = el("span", { class: "note", "aria-live": "polite" });
  const scroll = window.scrollY;
  // The article as the design has it: the account, the central question, the record.
  // What readers add stays beside it, in the rail, tied to the block it is about.
  const body = el("article", { id: "story", class: "art hl-on dos-main" + (addingOn() ? " adding" : ""), lang: st.lang || r.written || null },
    dosHead(st, r),
    trBar(id, r),
    archived ? el("p", { class: "warn" }, t("story.archived"), " ", recoverButton(id, recStatus), " ", recStatus) : null,
    st.notes && st.notes.thin ? el("p", { class: "warn", text: t("story.thin") }) : null,
    // The article first; how it was measured, and the log, come after it.
    readLine(st),
    artTabs(id, st, r, same),
    storyStrip(st),
    dosBar(st),
    complexityBox(id, st),
    el("p", { class: "note" }, r.keptUntil ? t("story.kept", { when: date(r.keptUntil) }) : ""));
  body.dataset.id = id;
  const page = el("div", { class: "dos", "data-pane": "article" },
    el("div", { id: "storyAgents", class: "story-agents", "data-story": id, hidden: true }), dosTabs(), body, rail(id, st, archived));
  dossierClicks(body);
  setMain(page);
  ANAgentPill.draw();
  requestAnimationFrame(syncStickyOffsets);
  if (S.railTab && S.railTab !== "notes") railTab(S.railTab);
  if (same) window.scrollTo(0, scroll);
  drawRail(id, st);
  loadNotes(id, st).then(() => {
    const m = location.hash.match(/^#note-(\d+)$/);
    if (m && $("note-" + m[1])) { railTab("notes"); $("note-" + m[1]).scrollIntoView({ block: "center" }); }
  });
}

// ── sentiment: how the story's points and its coverage read ────────────────────

// Every labelled point of a story, wherever it sits.
function labelledPoints(st) {
  const out = [];
  const add = (x) => { if (x && (kindOf(x) || weightOf(x) || toneOf(x) !== null)) out.push(x); };
  for (const k of ["happened", "confirmed", "unknowns", "perspectives"]) (st[k] || []).forEach(add);
  for (const d of st.disputed || []) { add(d); (d.claims || []).forEach(add); }
  for (const k of ["caseFor", "caseAgainst"]) for (const a of st[k] || []) { add(a); add(a.rebuttal); }
  return out;
}

function toneBar(values, label) {
  const counts = TONES.map((v) => values.filter((x) => x === v).length);
  if (!values.length) return null;
  const bar = el("div", { class: "tonebar", role: "img",
    "aria-label": label + ": " + TONES.map((v, i) => t("tone." + (v + 2)) + " " + counts[i]).join(", ") },
    TONES.map((v, i) => counts[i] ? el("i", { class: "t" + (v + 2), "data-n": counts[i], title: t("tone." + (v + 2)) + ": " + counts[i] }) : null));
  for (const i of bar.children) i.style.flexGrow = i.dataset.n;
  return el("div", { class: "tonesum" }, el("span", { class: "note", text: label }), bar);
}

function meanTone(xs) {
  if (!xs.length) return null;
  const m = xs.reduce((a, b) => a + b, 0) / xs.length;
  return { m, n: xs.length, label: t("tone." + (Math.max(-2, Math.min(2, Math.round(m))) + 2)) };
}

function sentimentBlock(id, st) {
  const pts = labelledPoints(st);
  const refs = (st.refs || []).filter((r) => TONES.includes(r.tone));
  const sg = (st.signals || {}).sentiment || {};
  if (!pts.length && !refs.length && !sg.note) return null;
  const weights = Object.fromEntries(WEIGHTS.map((k) => [k, pts.filter((x) => weightOf(x) === k).length]));
  const cell = (k) => el("div", { class: "kcell" }, el("b", { class: "hl w-" + k, text: String(weights[k]) }), el("span", { class: "note", text: t("w." + k + "Long") }));
  const origin = st.origin && st.origin.country;
  const home = meanTone(refs.filter((r) => origin && r.country === origin).map((r) => r.tone));
  const rival = meanTone(refs.filter((r) => r.rival).map((r) => r.tone));
  const other = meanTone(refs.filter((r) => !r.rival && !(origin && r.country === origin)).map((r) => r.tone));
  const row = (title, x) => x ? el("div", { class: "sent-row" }, el("span", { text: title }),
    el("span", { class: "tone t" + (Math.max(-2, Math.min(2, Math.round(x.m))) + 2) }, el("i", { class: "tdot", "aria-hidden": "true" }), el("span", { text: x.label })),
    el("span", { class: "note", text: t("sent.avg", { v: (x.m > 0 ? "+" : "") + x.m.toFixed(1), n: x.n }) })) : null;
  const emo = (sg.emotions || []).filter((e) => e.emotion);
  const toward = (sg.toward || []).filter((e) => e.entity);
  return section(t("sent.title"),
    el("p", { class: "note", text: t("sent.intro") }),
    TONES.includes(sg.overall) ? el("p", { class: "row tight" }, el("b", { text: t("sent.overall") }), toneTag(sg.overall)) : null,
    pts.length ? el("div", { class: "kcells" }, WEIGHTS.map(cell)) : null,
    toneBar(pts.map(toneOf).filter((v) => v !== null), t("sent.points")),
    toneBar(refs.map((r) => r.tone), t("sent.coverage")),
    home || rival || other ? el("div", { class: "sent-rows" },
      row(t("sent.origin", { c: country(origin) }), home),
      row(t("sent.rivals"), rival),
      row(t("sent.others"), other)) : null,
    emo.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sent.emotions") }),
      el("div", { class: "row tight wrap" }, emo.map((e) => el("span", { class: "sig-item" }, el("span", { class: "tag tag-emotion", text: emoName(e.emotion) }), " ", refsOrNone(st, e.refs))))) : null,
    toward.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sent.toward") }),
      el("ul", { class: "sig-list" }, toward.map((e) => el("li", {}, el("b", { text: e.entity }), " ", toneTag(e.tone), " ", refsOrNone(st, e.refs))))) : null,
    reading(sg.note),
    improveFoot(id, "sentiment"));
}

// ── signals: measured from the pages, read by a model, checked again ───────────

function emoName(e) { const n = t("emo." + e); return n === "emo." + e ? e : n; }
function refsOrNone(st, nums) { return (nums || []).length ? refChips(st, nums) : null; }
function refName(st, n) { const r = (st.refs || [])[n - 1]; return r ? r.outlet || r.site : "#" + n; }
function sigOf(st, k) { return (st.signals || {})[k] || null; }
function reading(note) {
  return note ? el("p", { class: "sig-reading" }, el("span", { class: "tag sig-model", text: t("sig.model") }), " ", note) : null;
}
function badge(cls, text, title) { return el("span", { class: "tag " + cls, text, title: title || null }); }
function per1k(v) { return typeof v === "number" ? v.toFixed(1) : "–"; }

// Codes in signals.limits: what could not be checked, said plainly.
function limitsNote(st, codes) {
  const l = ((st.signals || {}).limits || []).filter((c) => codes.includes(c));
  return l.length ? el("ul", { class: "note sig-limits" }, l.map((c) => el("li", { text: t("lim." + c) }))) : null;
}

function signalSection(id, key, title, intro, ...kids) {
  return el("section", { class: "blk sig", id: "sig-" + key }, el("h2", { text: title }),
    el("p", { class: "note", text: intro }), ...kids, improveFoot(id, key));
}


function provenanceBlock(id, st) {
  const p = sigOf(st, "provenance");
  if (!p) return null;
  const outlets = (p.outlets || []).map((o) => {
    const r = (st.refs || [])[o.ref - 1] || {};
    const rd = o.rdap || {};
    const wd = o.wikidata;
    const name = r.outlet || o.domain;
    const lateral = "https://www.google.com/search?q=" + encodeURIComponent('"' + name + '" -site:' + o.registrable);
    return el("li", { class: "sig-row" },
      el("div", { class: "sig-h" }, namePic(name, "outlet", 22), el("b", { text: name }), el("span", { class: "note", text: o.domain }),
        o.lookalike ? badge("q-no", t("prov.lookalike", { d: o.lookalike })) : null,
        o.https === false ? badge("q-close", t("prov.noHttps")) : null,
        o.wireOwn ? badge("q-ok", t("prov.wireOwn", { a: o.wireOwn })) : null),
      el("p", { class: "note" },
        rd.registered ? t("prov.registered", { d: date(Date.parse(rd.registered) / 1000), y: o.ageYears ?? "?" }) : t("prov.noRdap"),
        rd.registrar ? " · " + t("prov.registrar", { r: rd.registrar }) : "",
        o.author ? " · " + t("prov.byline", { a: o.author }) : "",
        (o.wire || []).length ? " · " + t("prov.credits", { w: o.wire.join(", ") }) : "",
        " · " + t("prov.primaryCount", { n: o.primaryLinks || 0 })),
      wd ? el("p", { class: "sig-txt" }, ext(wd.url, "Wikidata"), ": ", wd.description || wd.label || "",
          (wd.owners || []).length ? " · " + t("prov.owner", { o: wd.owners.map((x) => x.label).join(", ") }) : "",
          (wd.country || []).length ? " · " + wd.country.map((x) => x.label).join(", ") : "",
          wd.founded ? " · " + t("prov.founded", { y: wd.founded }) : "",
          (wd.kinds || []).length ? " · " + wd.kinds.map((x) => x.label).join(", ") : "")
        : el("p", { class: "note", text: t("prov.noWikidata") }),
      el("p", { class: "note" }, t("prov.lateral"), " ", wd && wd.wikipedia ? [ext(wd.wikipedia, "Wikipedia"), " · "] : null, ext(lateral, t("prov.othersSay", { o: name }))));
  });
  const prim = (p.primary || []).map((x) => el("li", {}, badge("q-ok", t("pk." + x.kind)), " ", ext(x.url, x.url.replace(/^https?:\/\//, "").slice(0, 90)), " ", refsOrNone(st, x.refs)));
  const cites = (p.citations || []).map((c) => el("li", { text: t("prov.cites", { a: refName(st, c.from), b: refName(st, c.to) }) }));
  return signalSection(id, "provenance", t("sec.provenance"), t("sec.provenanceIntro"),
    (p.original || []).length || (p.rewrites || []).length ? el("div", { class: "row tight wrap" },
      (p.original || []).length ? [el("b", { text: t("prov.original") }), refChips(st, p.original)] : null,
      (p.rewrites || []).length ? [el("b", { text: t("prov.rewrites") }), refChips(st, p.rewrites)] : null) : null,
    el("div", { class: "sig-sub" }, el("h3", { text: t("prov.primaryTitle") }),
      prim.length ? el("ul", { class: "sig-list plain" }, prim) : el("p", { class: "note", text: t("prov.noPrimary") })),
    cites.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("prov.citesTitle") }), el("ul", { class: "sig-list plain" }, cites)) : null,
    el("div", { class: "sig-sub" }, el("h3", { text: t("prov.outletsTitle") }), el("ul", { class: "sig-list" }, outlets)),
    reading(p.note),
    limitsNote(st, ["rdapPartial", "enrichTimeout"]));
}



function triangulationBlock(id, st) {
  const tr = sigOf(st, "triangulation");
  if (!tr) return null;
  const claims = ((st.signals || {}).claims || []).map((c) => el("li", { class: "sig-row" },
    el("p", { class: "sig-txt", text: c.text }),
    el("div", { class: "row tight wrap" },
      badge(c.independent >= 3 ? "q-ok" : c.independent === 2 ? "q-close" : "q-no", t("tri.indep", { n: c.independent || 0 })),
      c.acrossRivals ? badge("q-ok", t("tri.rivals")) : null,
      c.local ? badge("q-ok", t("tri.local")) : null,
      c.wireOnly ? badge("q-close", t("tri.wireOnly")) : null,
      (c.oppose || []).length ? badge("q-no", t("tri.contradicted", { n: c.oppose.length })) : null)));
  const wires = (tr.wire || []).map((w) => el("li", {}, el("b", { text: w.agency }), " ",
    (w.refs || []).length ? [t("tri.credited"), " ", refChips(st, w.refs)] : null, " ",
    (w.own || []).length ? [t("tri.ownSite"), " ", refChips(st, w.own)] : null));
  return signalSection(id, "triangulation", t("sec.triangulation"), t("sec.triangulationIntro"),
    typeof tr.groups === "number" ? el("p", {}, el("b", { text: t("tri.groups", { g: tr.groups, n: tr.sources }) })) : null,
    (tr.groupList || []).length ? el("ul", { class: "sig-list plain" }, tr.groupList.map((g) => el("li", {}, t("tri.once"), " ", refChips(st, g)))) : null,
    claims.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("tri.claimsTitle") }), el("ul", { class: "sig-list" }, claims)) : null,
    el("div", { class: "sig-sub" }, el("h3", { text: t("tri.wireTitle") }),
      wires.length ? el("ul", { class: "sig-list plain" }, wires) : el("p", { class: "note", text: t("tri.noWire") })),
    el("p", {}, el("b", { text: t("tri.localTitle") }), " ", (tr.local || []).length ? refChips(st, tr.local) : el("span", { class: "note", text: t("tri.noLocal") })),
    reading(tr.note));
}

// ── improving a story with your own AI, over MCP ───────────────────────────────

const SECTION_KEYS = ["sentiment", "provenance", "triangulation", "debate", "facts"];
function mcpUrl() { return S.cfg.mcp || location.origin + "/mcp"; }
function improvePrompt(id, section) { return t("imp.prompt", { id, section }); }

// One fetch of a story's readers' analyses, shared by every section.
const AN_CACHE = { id: "", p: null };
function storyAnalyses(id, fresh) {
  if (fresh || AN_CACHE.id !== id || !AN_CACHE.p) {
    AN_CACHE.id = id;
    AN_CACHE.p = api("GET", "/api/stories/" + encodeURIComponent(id) + "/analyses?lang=" + S.lang).then((r) => r.analyses || []).catch(() => []);
  }
  return AN_CACHE.p;
}

function improveFoot(id, section) {
  const list = el("div", { class: "imp-list" });
  storyAnalyses(id).then((all) => {
    const mine = all.filter((a) => a.section === section && !a.incorporated);
    if (!mine.length) return;
    list.append(el("details", { class: "imp-readers", open: mine.length <= 2 ? true : null },
      el("summary", { text: t("imp.readers", { n: mine.length }) }), mine.map((a) => analysis(a, () => storyAnalyses(id, true)))));
  });
  return el("div", { class: "imp-foot" },
    list,
    el("p", {}, el("button", { class: "ghost", "data-icon": "research", text: t("imp.thisPart"),
      onclick: () => openAssistant(t("imp.partStarter", { part: t("sec." + section), title: (S.current && S.current.title) || "" })) })));
}

// ── readers' analyses, made with their own AI models ───────────────────────────

const AN_KINDS = ["factcheck", "research", "sentiment", "analysis", "correction", "method"];

function analysesBlock(id, archived) {
  const box = el("div", { class: "analyses" });
  const mcp = S.cfg.mcp || location.origin + "/mcp";
  const status = el("span", { class: "note", "aria-live": "polite" });
  const how = el("details", { class: "an-how" },
    el("summary", { text: t("an.howTitle") }),
    el("ol", { class: "points" },
      el("li", {}, t("an.how1"), " ", el("code", { text: mcp }), " ",
        el("button", { class: "ghost", text: t("agent.copyMcp"), onclick: () => copy(mcp, status, t("agent.mcpCopied")) }), status),
      el("li", {}, t("an.how2", { id })),
      el("li", { text: t("an.how3") })));
  const sec = el("section", { class: "blk panel", id: "analyses" },
    el("h2", { text: t("an.title") }), el("p", { class: "note", text: t("an.intro") }), how, box);
  const load = async () => {
    let list = [];
    let failed = null;
    try { list = (await api("GET", "/api/stories/" + encodeURIComponent(id) + "/analyses?lang=" + S.lang)).analyses || []; AN_CACHE.id = id; AN_CACHE.p = Promise.resolve(list); }
    catch (e) { failed = why(e); }
    clear(box);
    if (failed) box.append(el("p", { class: "note", text: failed }));
    const beside = list.filter((a) => !a.incorporated);
    if (!beside.length && !failed) box.append(el("p", { class: "note", text: t(list.length ? "an.allIn" : "an.none") }));
    for (const a of beside) box.append(analysis(a, load, id));
    if (!archived) box.append(S.me.signedIn || S.cfg.visitorNotes ? analysisForm(id, load) : el("p", {}, el("span", { class: "note" }, t("an.signin"), " ", byAgent())));
  };
  load();
  return sec;
}

// ── Markdown, as readers' models write it ──────────────────────────────────────
// Analyses are stored exactly as written (Markdown, from MCP tools, the assistant
// or the form) and drawn here as elements: never parsed as HTML, so nothing in them
// can run as markup. Links keep only http(s) addresses.

function mdInline(text) {
  const out = [];
  let buf = "";
  const flush = () => { if (buf) { out.push(buf); buf = ""; } };
  let i = 0;
  while (i < text.length) {
    const rest = text.slice(i);
    let m;
    if (rest[0] === "\\" && /^\\[\\`*_~\[\]()#>|!.-]/.test(rest)) { buf += rest[1]; i += 2; continue; }
    if ((m = /^`([^`]+)`/.exec(rest))) { flush(); out.push(el("code", { text: m[1] })); i += m[0].length; continue; }
    // [3]: source 3 of the story on this page, as its chip.
    if ((m = /^\[(\d{1,2})\](?![({])/.exec(rest)) && S.story && (S.story.refs || [])[Number(m[1]) - 1]) { flush(); out.push(refChips(S.story, [Number(m[1])])); i += m[0].length; continue; }
    if ((m = /^\[([^\]\n]+)\]\{([^}\n]*)\}/.exec(rest))) { flush(); out.push(labelled(mdAttrs(m[2]), mdInline(m[1]))); i += m[0].length; continue; }
    if ((m = /^\[([^\]]+)\]\(\s*(https?:\/\/[^\s)]+)(?:\s+"[^"]*")?\s*\)/.exec(rest))) { flush(); out.push(ext(m[2], ...mdInline(m[1]))); i += m[0].length; continue; }
    if ((m = /^(\*\*|__)(?=\S)([\s\S]*?\S)\1/.exec(rest))) { flush(); out.push(el("strong", {}, ...mdInline(m[2]))); i += m[0].length; continue; }
    if ((m = /^~~(?=\S)([\s\S]*?\S)~~/.exec(rest))) { flush(); out.push(el("del", {}, ...mdInline(m[1]))); i += m[0].length; continue; }
    // A lone * or _ is emphasis only around a word, not inside one (snake_case, 2*3).
    if ((m = /^([*_])(?=\S)([\s\S]*?\S)\1(?![*_\w])/.exec(rest)) && !(m[1] === "_" && /\w$/.test(text.slice(0, i)))) {
      flush(); out.push(el("em", {}, ...mdInline(m[2]))); i += m[0].length; continue;
    }
    if ((m = /^https?:\/\/[^\s<>()\[\]"']+/.exec(rest)) && !/\w$/.test(text.slice(0, i))) {
      const url = m[0].replace(/[.,;:!?]+$/, "");
      flush(); out.push(ext(url, url)); i += url.length; continue;
    }
    buf += rest[0]; i++;
  }
  flush();
  return out;
}

function mdTableRow(line) {
  return line.trim().replace(/^\|/, "").replace(/\|$/, "").split(/(?<!\\)\|/).map((c) => c.trim().replace(/\\\|/g, "|"));
}

function md(text) {
  const lines = String(text || "").replace(/\r\n?/g, "\n").split("\n");
  const blocks = [];
  let i = 0;
  const isBlank = (l) => !l || !l.trim();
  const listRe = /^(\s*)([-*+]|\d{1,3}[.)])\s+(.*)$/;
  const startsBlock = (l, next) => /^\s*(#{1,6}\s|```|~~~|>|(\*\s*){3,}$|(-\s*){3,}$|(_\s*){3,}$)/.test(l) || listRe.test(l)
    || (/\|/.test(l) && next !== undefined && /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(next));
  while (i < lines.length) {
    const line = lines[i];
    if (isBlank(line)) { i++; continue; }
    let m;
    if ((m = /^\s*(```|~~~)\s*([\w+-]*)\s*$/.exec(line))) {
      const fence = m[1]; const code = []; i++;
      while (i < lines.length && !lines[i].trim().startsWith(fence)) code.push(lines[i++]);
      i++;
      blocks.push(el("pre", {}, el("code", { text: code.join("\n") })));
      continue;
    }
    if ((m = /^\s*(#{1,6})\s+(.*?)\s*#*\s*$/.exec(line))) {
      // Inside an analysis, its own headings sit below the analysis title (h3).
      blocks.push(el("h" + Math.min(6, m[1].length + 3), {}, ...mdInline(m[2])));
      i++; continue;
    }
    if (/^\s*((\*\s*){3,}|(-\s*){3,}|(_\s*){3,})$/.test(line)) { blocks.push(el("hr", {})); i++; continue; }
    if (/^\s*>/.test(line)) {
      const q = [];
      while (i < lines.length && /^\s*>/.test(lines[i])) q.push(lines[i++].replace(/^\s*>\s?/, ""));
      blocks.push(el("blockquote", {}, ...md(q.join("\n"))));
      continue;
    }
    if (/\|/.test(line) && i + 1 < lines.length && /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/.test(lines[i + 1])) {
      const head = mdTableRow(line);
      const aligns = mdTableRow(lines[i + 1]).map((c) => (/^:-+:$/.test(c) ? "center" : /-:$/.test(c) ? "right" : null));
      i += 2;
      const rows = [];
      while (i < lines.length && !isBlank(lines[i]) && /\|/.test(lines[i])) rows.push(mdTableRow(lines[i++]));
      const cell = (tag, c, k) => el(tag, { style: aligns[k] ? "text-align:" + aligns[k] : null }, ...mdInline(c));
      blocks.push(el("div", { class: "md-table" }, el("table", {},
        el("thead", {}, el("tr", {}, head.map((c, k) => cell("th", c, k)))),
        el("tbody", {}, rows.map((r) => el("tr", {}, head.map((_, k) => cell("td", r[k] || "", k))))))));
      continue;
    }
    if (listRe.test(line)) {
      // One list, with items one level deeper nested under the item above them.
      const first = listRe.exec(line);
      const base = first[1].length;
      const ordered = /\d/.test(first[2]);
      const list = el(ordered ? "ol" : "ul", ordered && parseInt(first[2], 10) !== 1 ? { start: String(parseInt(first[2], 10)) } : {});
      let item = null, sub = null, subText = [];
      const closeSub = () => { if (sub && item) item.append(sub); sub = null; };
      while (i < lines.length) {
        const l = lines[i];
        const sameKind = (x) => x && /\d/.test(x[2]) === ordered;
        if (isBlank(l)) {
          const nx = i + 1 < lines.length ? listRe.exec(lines[i + 1]) : null;
          if (nx && (nx[1].length > base + 1 || sameKind(nx))) { i++; continue; }
          break;
        }
        const lm = listRe.exec(l);
        // Bullets followed by numbers (or the reverse) start a new list.
        if (lm && lm[1].length <= base + 1 && !sameKind(lm)) break;
        if (lm && lm[1].length <= base + 1) {
          closeSub();
          item = el("li", {}, ...mdInline(lm[3]));
          list.append(item); i++; continue;
        }
        if (lm && item) {
          if (!sub) sub = el(/\d/.test(lm[2]) ? "ol" : "ul", {});
          sub.append(el("li", {}, ...mdInline(lm[3]))); i++; continue;
        }
        if (item && !startsBlock(l, lines[i + 1])) { item.append(" ", ...mdInline(l.trim())); i++; continue; }
        break;
      }
      closeSub();
      blocks.push(list);
      continue;
    }
    const para = [];
    while (i < lines.length && !isBlank(lines[i]) && (para.length === 0 || !startsBlock(lines[i], lines[i + 1]))) para.push(lines[i++]);
    const kids = [];
    para.forEach((raw, k) => {
      // Two trailing spaces or a backslash end a line inside a paragraph.
      const hard = /( {2,}|\\)$/.test(raw);
      kids.push(...mdInline(raw.trim().replace(/\\$/, "")));
      if (k < para.length - 1) kids.push(hard ? el("br", {}) : " ");
    });
    blocks.push(el("p", {}, ...kids));
  }
  return blocks;
}

// A title written in Markdown ("## **Ledger**: …") shown as plain words.
function mdPlain(s) {
  return String(s || "").replace(/^\s*#{1,6}\s+/, "").replace(/\*\*|__|~~|`/g, "").replace(/\[([^\]]+)\]\([^)]*\)/g, "$1").replace(/\[([^\]]+)\]\{[^}]*\}/g, "$1").trim();
}

// Admins make a reader's analysis part of the story (or take it out again); the
// story page is drawn again, since its article changes.
function incorporateButton(a, storyId, status) {
  if (!S.me.admin || !storyId) return null;
  const into = !a.incorporated;
  return el("button", { class: into ? "btn-t" : "ghost", text: t(into ? "an.incorporate" : "an.unincorporate"), onclick: async (ev) => {
    if (!into && !confirm(t("an.unincorporateConfirm"))) return;
    ev.target.disabled = true;
    try {
      await api(into ? "POST" : "DELETE", "/api/analyses/" + a.id + "/incorporate");
      AN_CACHE.id = null;
      await storyPage(storyId);
      const target = $(into ? "add-" + a.id : "analyses");
      if (target) target.scrollIntoView({ block: "center" });
    } catch (e) { status.textContent = why(e); ev.target.disabled = false; }
  } });
}

// Minutes to read a text at 200 words a minute (CJK characters count as half a
// word), as src/synth.rs read_minutes counts them.
function readMinutes(text) {
  const s = mdPlain(text || "");
  const cjk = (s.match(/[\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af]/g) || []).length;
  const w = s.split(/\s+/).filter((x) => /[\p{L}\p{N}]/u.test(x)).length + cjk / 2;
  return Math.max(1, Math.ceil(w / 200));
}

function rewriteBlock(id, st) {
  const rw = st.rewrite;
  const status = el("span", { class: "note", "aria-live": "polite" });
  const merged = ((st.additions || []).filter((a) => a.merged));
  const who = [...new Set(merged.map((a) => a.author))];
  const text = el("div", { class: "md" }, ...md(rw.body));
  const head = el("div", {}, rw.title ? el("h2", { text: mdPlain(rw.title) }) : el("h2", { text: t("rw.title") }), rw.dek ? el("p", { class: "dek", text: rw.dek }) : null);
  return el("section", { class: "rewrite", id: "rewrite", lang: rw.lang || null },
    el("p", { class: "rw-kick", text: t("rw.title") }),
    textLang({ lang: rw.lang, translation: rw.translation, url: "/api/stories/" + encodeURIComponent(id) + "/rewrite/translations", title: rw.title, dek: rw.dek, body: rw.body }, text, head),
    head, text,
    el("p", { class: "byline" }, memberPic(rw.by, 18), " ", t(rw.by === "repair-desk" ? "rw.bylineAgent" : "rw.byline", { by: rw.by, when: date(rw.at, true) }),
      " · " + t("rw.minutes", { n: rw.minutes || readMinutes(rw.body) }),
      rw.model ? " · " + t("an.model", { m: rw.model }) : "",
      who.length ? " · " + t("rw.merges", { n: merged.length, who: who.join(", ") }) : "",
      S.me.admin ? [" ", el("button", { type: "button", class: "ghost", "data-icon": "edit", text: t("rw.edit"), onclick: () => rewriteEditor(id, st, rw) }),
        " ", el("button", { type: "button", class: "ghost", "data-icon": "undo", text: t("rw.undo"), onclick: async (ev) => {
          if (!confirm(t("rw.undoConfirm"))) return;
          ev.target.disabled = true;
          try { await api("DELETE", "/api/stories/" + encodeURIComponent(id) + "/rewrite"); storyPage(id); }
          catch (e) { status.textContent = why(e); ev.target.disabled = false; }
        } }), " ", status] : null));
}

// Admins see how complex the page has become; over the threshold, with edits
// piling up, a rewrite is suggested.
function complexityBox(id, st) {
  const c = st.complexity;
  if (!S.me.admin || !c) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  const lang = nativeName(S.written || st.lang || "en");
  // The draft is followed in the Research panel, as it is written.
  const start = () => { status.textContent = t("cx.drafting"); siteJobInPanel(id, st); };
  const refs = st.refs || [];
  const rivals = refs.filter((r) => r.rival).length;
  // A story researched case by case has no rival countries: thin means few sources.
  const byCase = st.lens === "case";
  const thin = refs.length < 4 || (!rivals && !byCase);
  // One thin line for the admin's tools, so the article keeps the page; the
  // details (why, countries searched) are in "How it was checked" (adminDetails).
  return el("div", { class: "adm-bar" + (c.suggest ? " suggest" : "") + (thin ? " thin" : ""), id: "complexity" },
    el("div", { class: "adm-row" },
      el("span", { class: "adm-tag", text: t("adm.tag") }),
      el("span", { class: "adm-k" + (thin ? " warnc" : ""), title: thin ? t("rf.thin") : null, text: byCase ? t("rf.countCase", { n: refs.length, a: (st.angles || []).length }) : t("rf.count", { n: refs.length, r: rivals }) }),
      el("button", { type: "button", class: "mini" + (thin ? " go" : ""), "data-icon": "refresh", text: t("rf.go"), onclick: () => refreshInPanel(id, st) }),
      st.refreshed ? el("button", { type: "button", class: "mini", "data-icon": "undo", text: t("rf.undo"), onclick: async (ev) => {
        if (!confirm(t("rf.undoConfirm"))) return;
        ev.target.disabled = true;
        try { await api("DELETE", "/api/stories/" + encodeURIComponent(id) + "/refresh"); storyPage(id); }
        catch (e) { status.textContent = why(e); ev.target.disabled = false; }
      } }) : null,
      el("span", { class: "adm-sep", "aria-hidden": "true" }),
      el("span", { class: "adm-k" + (c.suggest ? " warnc" : ""), title: c.suggest ? t("cx.suggest", { lang }) : null, text: t("cx.short", { score: c.score }) }),
      el("button", { type: "button", class: "mini" + (c.suggest ? " go" : ""), "data-icon": "research", text: t("cx.site"), onclick: start }),
      el("button", { type: "button", class: "mini", "data-icon": "edit", text: t("cx.self"), onclick: () => rewriteEditor(id, st, st.rewrite || null) }),
      status));
}

// Admins: the details behind that bar (why the score, the countries searched and
// a retry of the failed ones), in "How it was checked" rather than above the article.
function adminDetails(id, st) {
  const c = st.complexity;
  if (!S.me.admin) return null;
  const refs = st.refs || [];
  const thin = refs.length < 4 || (!refs.some((r) => r.rival) && st.lens !== "case");
  const reasons = c ? (c.reasons || []).map((r) => t("cx.r." + r.code, { n: r.n })).join(" · ") : "";
  return el("section", { class: "made-by adm-details" }, el("h3", { text: t("adm.details") }),
    c ? el("p", { class: "note", text: t("cx.score", { score: c.score, threshold: c.threshold }) + (reasons ? " · " + reasons : "") }) : null,
    c && c.suggest ? el("p", { class: "note", text: t("cx.suggest", { lang: nativeName(S.written || st.lang || "en") }) }) : null,
    thin ? el("p", { class: "note", text: t("rf.thin") }) : null,
    countriesLine(id, st));
}

// Admins: how many sources a story rests on, and a button to search again when
// it came out thin (few sources, none from rival countries).

// How each country's search went in the story's last build; the ones that
// failed can be searched again alone, without redoing the rest.
function countriesLine(id, st) {
  const box = el("div", { class: "rf-countries" });
  api("GET", "/api/stories/" + encodeURIComponent(id) + "/countries").then((r) => {
    const list = r.countries || [];
    if (!list.length) return;
    const name = (c) => country(c.country) || c.country;
    const failed = list.filter((c) => c.status === "failed");
    box.append(
      el("p", { class: "note" }, t("rf.countries"), " ", list.map((c, i) => [i ? ", " : "",
        el("span", { class: "rfc rfc-" + c.status, title: c.error || null, text: name(c) + (c.status === "ok" ? " (" + c.hits + ")" : c.status === "failed" ? " ✕" : " –") })])),
      failed.length ? el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("rf.retry", { c: failed.map(name).join(", ") }),
        onclick: () => refreshInPanel(id, st, null, failed.map(name).join(", ")) }) : "");
  }).catch(() => {});
  return box;
}

// A long job of the site's (a source refresh, a section fetch), followed in the
// Research panel step by step. `start` returns the job id; `stepText` names a
// step; `finish(job)` returns [class, text, actions] for the end.
async function followJob({ title, sub, start, stepText, finish, keep, resume }) {
  await openAssistant("");
  let msgs = null;
  for (let i = 0; i < 50 && !(msgs = $("ns-msgs")); i++) await new Promise((r) => setTimeout(r, 200));
  const phase = el("span", { class: "job-phase" }), clock = el("span", { class: "job-clock" });
  const steps = el("ol", { class: "job-steps" });
  const stages = el("div", {});
  const actions = el("div", { class: "row tight wrap" });
  const box = el("div", { class: "ns-msg bot site-job", role: "status", "aria-live": "polite" },
    el("p", { class: "job-h" }, el("b", { text: title }), " ", el("span", { class: "note", text: sub || "" })),
    el("p", { class: "job-row" }, el("i", { class: "job-spin", "aria-hidden": "true" }), phase, clock), stages, steps, actions);
  addJobCard(box, keep && keep.kind !== "topic" ? keep.id : "");
  const t0 = resume ? resume.started : Date.now();
  const secs = () => Math.round((Date.now() - t0) / 1000);
  const tick = setInterval(() => { clock.textContent = " · " + secs() + " s"; }, 1000);
  let saved = null;
  const end = (cls, text, more) => {
    clearInterval(tick); box.classList.add(cls); phase.textContent = text; if (more) actions.replaceChildren(...more);
    if (saved) jobKeep(Object.assign(saved, { state: cls === "done" ? "done" : "failed", text }));
  };
  phase.textContent = t("step.start");
  let job = resume && resume.job;
  if (!job) {
    try { job = await start(); }
    catch (e) { end("failed", e.code === "nohouse" ? t("cx.noModel") : why(e)); return; }
  }
  saved = Object.assign({ head: title, title: sub || "", started: t0, state: "running", job }, keep);
  jobKeep(saved);
  let seen = "";
  const stop = every(1500, async () => {
    let j;
    try { j = await api("GET", "/api/jobs/" + encodeURIComponent(job)); } catch (_) { return; }
    if (j.step && j.step !== seen) {
      seen = j.step;
      const label = stepText(j.step);
      steps.append(el("li", { text: label + " (" + secs() + " s)" }));
      if (steps.children.length > 30) steps.firstChild.remove();
      phase.textContent = label;
      if (msgs && box.isConnected) msgs.scrollTop = msgs.scrollHeight;
    }
    box.dataset.debug = JSON.stringify({ question: title, job: j });
    if (j.build) { stages.replaceChildren(buildView(j.build) || ""); steps.hidden = !!j.build.stages; }
    if (j.status === "running" && Date.now() - t0 < 30 * 60 * 1000) return;
    stop();
    if (j.build && j.build.resumable) {
      end("failed", j.status === "stopped" ? t("bs.stopped") : t("rf.failed", { why: j.error || "" }), [el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("bs.resume"),
        onclick: () => { dropJobCard(box); followJob({ title, sub, start: () => resumeBuild(job), stepText, finish, keep: Object.assign({}, keep, { key: (keep && keep.key) || "build:" + job }) }); } })]);
      return;
    }
    end(...finish(j));
  });
}

// A pipeline step key ("rivals") as words, or as given.
function stepName(k) { const v = t("step." + k); return v === "step." + k ? k : v; }

// The refresh of one story's sources.
// With `retry`, only the countries whose search failed are searched again.
function refreshInPanel(id, st, resume, retry) {
  return followJob({
    title: retry ? t("rf.retryTitle", { c: retry }) : t("rf.title"), sub: st.title, resume, keep: { key: "refresh:" + id, kind: "refresh", id },
    start: async () => (await api("POST", "/api/stories/" + encodeURIComponent(id) + (retry ? "/countries" : "/refresh"))).job,
    stepText: stepName,
    finish: (j) => {
      if (j.status === "done" && !j.error) {
        if ($("story") && $("story").dataset.id === id) storyPage(id);
        return ["done", t("rf.ok"), [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(id) })]];
      }
      if (j.status === "done" && j.error) return ["done", t("rf.nothing", { why: j.error })];
      return ["failed", t("rf.failed", { why: j.error || "" })];
    },
  });
}

// Today's news for one section: up to three stories, built one after another.
function fetchSection(topic, reload, resume) {
  return followJob({
    title: t("sec.fetchTitle", { topic: t("topic." + topic) }), sub: date((resume ? resume.started : Date.now()) / 1000), resume,
    keep: { key: "topic:" + topic, kind: "topic", topic },
    start: async () => (await api("POST", "/api/topics/" + encodeURIComponent(topic) + "/fetch")).job,
    stepText: (k) => {
      if (k === "search") return t("sec.search");
      if (k === "picking") return t("sec.picking");
      const m = k.match(/^(\d+)\/(\d+) (\w+)$/);
      return m ? t("sec.story", { n: m[1], of: m[2] }) + ": " + stepName(m[3]) : k;
    },
    finish: (j) => {
      if (j.status !== "done") return ["failed", t("sec.failed", { why: j.error || "" })];
      if (location.pathname === "/topic/" + topic) reload();
      return ["done", t("sec.done"), j.story ? [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(j.story) })] : null];
    },
  });
}

// The admin's editor: the model's draft (or their own text), previewed as it
// will read, then published.
function rewriteEditor(id, st, draft) {
  const old = $("rwEditor");
  if (old) old.remove();
  const d = draft || {};
  const status = el("p", { class: "note", "aria-live": "polite" });
  const title = el("input", { name: "title", maxlength: "200", value: d.title || "", "aria-label": t("rwe.titleL") });
  const dek = el("input", { name: "dek", maxlength: "400", value: d.dek || "", "aria-label": t("rwe.dekL") });
  const body = el("textarea", { name: "body", rows: "18", maxlength: "16000", "aria-label": t("rwe.bodyL") });
  body.value = d.body || "";
  const preview = el("div", { class: "md rwe-preview" });
  const show = () => preview.replaceChildren(...md(body.value));
  body.addEventListener("input", show);
  show();
  const box = el("section", { class: "rwe", id: "rwEditor", "aria-labelledby": "rweH" },
    el("h2", { id: "rweH", text: t("rwe.h") }),
    el("p", { class: "note", text: t("rwe.note", { lang: nativeName(S.written || st.lang || "en") }) }),
    d.model ? el("p", { class: "note", text: t("an.model", { m: d.model }) }) : null,
    el("label", {}, t("rwe.titleL"), title),
    el("label", {}, t("rwe.dekL"), dek),
    el("div", { class: "rwe-cols" }, el("label", {}, t("rwe.bodyL"), body), el("div", {}, el("span", { class: "g-h", text: t("rwe.preview") }), preview)),
    el("div", { class: "row tight wrap" },
      el("button", { type: "button", class: "go", "data-icon": "send", text: t("rwe.publish"), onclick: async (ev) => {
        ev.target.disabled = true;
        try {
          await api("PUT", "/api/stories/" + encodeURIComponent(id) + "/rewrite", { title: title.value, dek: dek.value, body: body.value, model: d.status === "done" ? d.model || "" : "" });
          status.textContent = t("rwe.done");
          await storyPage(id);
          const r = $("rewrite"); if (r) r.scrollIntoView({ block: "start" });
        } catch (e) { status.textContent = why(e); ev.target.disabled = false; }
      } }),
      el("button", { type: "button", class: "ghost", "data-icon": "x", text: t("rwe.discard"), onclick: () => box.remove() })),
    status);
  ($("complexity") || $("story")).after(box);
  box.scrollIntoView({ block: "start" });
}

// A text written in another language than the site's: say so, show a kept
// translation when there is one, or offer one (kept for everyone once made).
function textLang(src, textEl, headEl) {
  const from = src.lang;
  if (!from || from === S.lang || !src.body) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  const bar = el("p", { class: "tl-bar" });
  const put = (tr) => {
    textEl.replaceChildren(...md(tr ? tr.body : src.body));
    textEl.lang = tr ? S.lang : from;
    if (headEl) {
      const h = headEl.querySelector("h2"), p = headEl.querySelector(".dek");
      if (h && (tr ? tr.title : src.title)) h.textContent = mdPlain(tr ? tr.title : src.title);
      if (p) p.textContent = tr ? tr.dek || src.dek || "" : src.dek || "";
    }
  };
  const by = (tr) => tr.by && tr.by.kind === "reader" ? t("tl.byReader", { handle: tr.by.handle, model: tr.by.model || t("an.noModel") }) : t("tl.bySite");
  const draw = (tr, showing) => {
    clear(bar).append(el("span", { text: t("tl.written", { lang: nativeName(from) }) + " " }));
    if (tr) {
      bar.append(el("button", { type: "button", class: "ghost", "data-icon": "globe", text: showing ? t("tl.orig", { lang: nativeName(from) }) : t("tl.show", { lang: nativeName(S.lang) }),
        onclick: () => { put(showing ? null : tr); draw(tr, !showing); } }), " ", el("span", { class: "note", text: by(tr) }));
      return;
    }
    bar.append(
      el("button", { type: "button", class: "ghost", "data-icon": "research", text: t("tl.site"), onclick: async (ev) => {
        ev.target.disabled = true; status.textContent = t("tl.working");
        try {
          const m = await assistantLlm();
          // Paragraph by paragraph: a part that fails is shown as written and
          // translated again alone, never the whole text.
          const paras = String(src.body).split(/\n{2,}/);
          const parts = [src.title || "", src.dek || "", ...paras];
          const out = parts.map(() => null);
          const run = async () => {
            const todo = parts.map((p, i) => i).filter((i) => out[i] == null && parts[i].trim());
            status.textContent = t("tl.withModel", { m: m.model });
            const got = await translateStrings(m, todo.map((i) => parts[i]), S.lang, (n, of) => { status.textContent = t("tl.part", { m: m.model, n, of }); }, true);
            todo.forEach((i, k) => { if (got[k] != null) out[i] = got[k]; });
            parts.forEach((p, i) => { if (!p.trim()) out[i] = p; });
            const missing = out.filter((x) => x == null).length;
            const pick = (i) => out[i] == null ? parts[i] : out[i];
            const mine = { title: src.title ? pick(0) : "", dek: src.dek ? pick(1) : "", body: paras.map((_, k) => pick(k + 2)).join("\n\n") };
            if (missing) {
              // Shown here, not published: published translations are kept once per language.
              put(mine);
              status.replaceChildren(t("tl.partShown", { n: missing, of: parts.filter((p) => p.trim()).length }), " ",
                el("button", { type: "button", class: "mini go", "data-icon": "research", text: t("tl.rest"), onclick: (e2) => { e2.target.disabled = true; run().catch((e) => { status.textContent = String(e.message || e); }); } }));
              return;
            }
            const pub = await api("POST", src.url, { lang: S.lang, title: mine.title, dek: mine.dek, body: mine.body, model: m.model });
            status.textContent = ""; src.translation = pub; put(pub); draw(pub, true);
          };
          await run();
        } catch (e) { status.textContent = e.code ? why(e) : String(e.message || e); ev.target.disabled = false; }
      } }), " ",
      "Translator" in self ? el("button", { type: "button", class: "ghost", "data-icon": "globe", text: t("tl.device"), onclick: async (ev) => {
        ev.target.disabled = true; status.textContent = t("tl.working");
        try {
          const tr = await Translator.create({ sourceLanguage: from, targetLanguage: S.lang });
          const mine = { title: src.title ? await tr.translate(src.title) : "", dek: src.dek ? await tr.translate(src.dek) : "", body: await tr.translate(src.body) };
          put(mine);
          status.textContent = "";
          // Made on this device: shared with everyone only if the reader says so.
          bar.append(" ", el("button", { type: "button", class: "ghost", "data-icon": "send", text: t("tl.share"), onclick: async (e2) => {
            e2.target.disabled = true;
            try { const got = await api("POST", src.url, { lang: S.lang, title: mine.title, dek: mine.dek, body: mine.body, model: "browser translator" }); src.translation = got; draw(got, true); }
            catch (e) { status.textContent = why(e); e2.target.disabled = false; }
          } }));
        } catch (_) { status.textContent = t("tl.failed"); ev.target.disabled = false; }
      } }) : "", " ", status);
  };
  draw(src.translation || null, false);
  return bar;
}

function domainOf(u) { try { return new URL(u).hostname.replace(/^www\./, ""); } catch (_) { return u; } }

function analysis(a, reload, storyId) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  let anText;
  const kind = AN_KINDS.includes(a.kind) ? a.kind : "analysis";
  const links = (a.links || []).filter((l) => l && l.url);
  return el("article", { class: "an an-" + kind },
    el("div", { class: "cm-head" },
      el("span", { class: "tag an-kind", text: t("an.kind." + kind) }),
      a.section && SECTION_KEYS.includes(a.section) ? el("a", { class: "an-sec", href: "#sig-" + a.section, text: t("sec." + a.section) }) : null,
      memberPic(a.author, 24), el("b", { text: a.agent ? t("an.byAgent", { name: a.author }) : t("an.by", { handle: a.author }), title: a.agent || null }),
      el("span", { class: "note", text: [date(a.created, true), a.model ? t("an.model", { m: a.model }) : t("an.noModel"),
        a.lang && a.lang !== S.lang ? nativeName(a.lang) : ""].filter(Boolean).join(" · ") })),
    el("h3", { lang: a.lang || null, text: mdPlain(a.title) }),
    textLang({ lang: a.lang, translation: a.translation, url: "/api/analyses/" + a.id + "/translations", title: a.title, body: a.body }, anText = el("div", { class: "an-body md", lang: a.lang || null }, ...md(a.body))),
    anText,
    links.length ? el("ol", { class: "an-links" }, links.map((l) => el("li", {}, ext(l.url, l.title || l.url)))) : null,
    a.yours || S.me.admin ? el("div", { class: "row" },
      incorporateButton(a, storyId, status),
      a.yours ? el("button", { class: "ghost", text: t("cm.delete"), onclick: async () => {
        if (!confirm(t("an.confirmDelete"))) return;
        try { await api("DELETE", "/api/analyses/" + a.id); await reload(); } catch (e) { status.textContent = why(e); }
      } }) : null, status) : null);
}

function parse402(e) {
  const h = (e && e.headers) || {};
  const wa = h.wwwAuth || "";
  const mac = (wa.match(/macaroon="([^"]+)"/) || [])[1] || "";
  let inv = (wa.match(/invoice="([^"]+)"/) || [])[1] || "";
  let sats = 0;
  if (h.paymentRequired) {
    try {
      const pr = JSON.parse(atob(h.paymentRequired));
      const acc = Array.isArray(pr.accepts) ? pr.accepts[0] : null;
      if (acc) {
        if (!inv && acc.extra && acc.extra.invoice) inv = acc.extra.invoice;
        if (acc.amount) sats = Number(acc.amount) || 0;
      }
    } catch (_) {}
  }
  return {
    xCashu: h.xCashu || "",
    cbId: h.xCashuCallbackId || "",
    deepLink: h.xCashuDeepLink || "",
    statusToken: h.xCashuStatusToken || (e && e.data && e.data.cashu_status_token) || "",
    mac,
    inv,
    sats,
  };
}

function tipBoxFor402(e, onPay) {
  const info = parse402(e);
  const errEl = el("span", { class: "note", "aria-live": "polite" });
  const msg = info.sats > 0 ? t("an.tipNeedSats", { n: String(info.sats) }) : t("an.tipNeed");
  const rows = [el("p", { class: "tip-msg", text: msg })];
  let pollTimer = null;
  const stopPoll = () => { if (pollTimer) { clearInterval(pollTimer); pollTimer = null; } };
  if (info.inv && info.mac) {
    const pre = el("input", { type: "text", placeholder: t("an.tipPreimage"), "aria-label": t("an.tipPreimage") });
    const payLn = el("button", { type: "button", class: "ghost", text: t("an.tipSend"), onclick: async () => {
      const p = pre.value.trim();
      if (!p) { errEl.textContent = t("an.tipPreimageNeed"); return; }
      payLn.disabled = true; errEl.textContent = t("an.sending");
      try { stopPoll(); await onPay({ Authorization: "L402 " + info.mac + ":" + p }); }
      catch (err) { errEl.textContent = why(err); payLn.disabled = false; }
    } });
    const cp = el("button", { type: "button", class: "ghost", text: t("copy"), onclick: () => copy(info.inv, cp) });
    rows.push(el("div", { class: "tip-row" }, el("code", { class: "tip-inv", text: info.inv }), cp));
    rows.push(el("div", { class: "tip-row" }, pre, payLn));
  }
  if (info.deepLink && info.deepLink.startsWith("cashu:") && info.cbId) {
    const openBtn = el("a", { class: "btn-t tip-open", href: info.deepLink, text: t("an.tipOpenWallet") });
    const waitEl = el("span", { class: "note", text: t("an.tipWaiting") });
    rows.push(el("div", { class: "tip-row" }, openBtn, waitEl));
  }
  if (info.xCashu || !info.inv) {
    const tok = el("input", { type: "text", placeholder: t("an.tipCashu"), "aria-label": t("an.tipCashu") });
    const payC = el("button", { type: "button", class: "btn-t", text: t("an.tipSend"), onclick: async () => {
      const v = tok.value.trim();
      if (!v) { errEl.textContent = t("an.tipCashuNeed"); return; }
      payC.disabled = true; errEl.textContent = t("an.sending");
      try { stopPoll(); await onPay({ "X-Cashu": v }); }
      catch (err) { errEl.textContent = why(err); payC.disabled = false; }
    } });
    const pasteRow = el("div", { class: "tip-row" }, tok, payC);
    if (info.deepLink && info.cbId) {
      rows.push(el("details", { class: "tip-manual" }, el("summary", { text: t("an.tipOrPaste") }), pasteRow));
    } else {
      rows.push(pasteRow);
    }
  }
  rows.push(errEl);
  const box = el("div", { class: "tip-box", tabindex: "-1" }, ...rows);
  if (info.deepLink && info.deepLink.startsWith("cashu:") && info.cbId && info.statusToken) {
    pollTimer = setInterval(async () => {
      if (!box.isConnected) { stopPoll(); return; }
      try {
        const st = await api("GET", "/api/payments/cashu/status/" + encodeURIComponent(info.cbId), null, { "X-Cashu-Status-Token": info.statusToken });
        if (st.status === "paid" && st.claim) {
          stopPoll();
          errEl.textContent = t("an.sending");
          try { await onPay({ "X-Cashu-Claim": st.claim }); }
          catch (err) { errEl.textContent = why(err); }
        } else if (st.status === "expired" || st.status === "claimed") {
          stopPoll();
        }
      } catch (_) {}
    }, 1500);
  }
  requestAnimationFrame(() => {
    box.scrollIntoView({ block: "center", behavior: "smooth" });
    const inp = box.querySelector(".tip-open") || box.querySelector("input");
    if (inp) inp.focus({ preventScroll: true });
    else box.focus({ preventScroll: true });
  });
  return box;
}

function analysisForm(id, reload) {
  const kind = el("select", { name: "kind", "aria-label": t("an.kindL") }, AN_KINDS.map((k) => el("option", { value: k, text: t("an.kind." + k) })));
  const sect = el("select", { "aria-label": t("an.sectionL") }, el("option", { value: "", text: t("an.wholeStory") }),
    SECTION_KEYS.map((k) => el("option", { value: k, text: t("sec." + k) })));
  const title = el("input", { type: "text", name: "title", maxlength: "200", placeholder: t("an.titleL"), "aria-label": t("an.titleL") });
  const body = el("textarea", { name: "body", maxlength: String(NOTE_MAX), rows: "6", placeholder: t("an.bodyL"), "aria-label": t("an.bodyL") });
  const links = el("textarea", { name: "links", rows: "2", placeholder: t("an.linksL"), "aria-label": t("an.linksL") });
  const model = el("input", { type: "text", name: "model", maxlength: "80", placeholder: t("an.modelL"), "aria-label": t("an.modelL") });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const btn = el("button", { class: "btn-t", text: t("an.post") });
  return el("details", { class: "an-write", id: "anWrite", "data-story": id }, el("summary", { text: t("an.write") }),
    el("form", { class: "cform", onsubmit: async (ev) => {
      ev.preventDefault();
      if (!title.value.trim() || !body.value.trim()) { status.textContent = t("an.need"); return; }
      btn.disabled = true;
      const ls = links.value.split(/\s+/).map((u) => u.trim()).filter((u) => /^https?:\/\//.test(u)).map((url) => ({ url }));
      const payload = { kind: kind.value, section: sect.value, title: title.value.trim(), body: body.value.trim(), links: ls, model: model.value.trim(), lang: S.lang };
      const submitNote = async (hdrs) => {
        const res = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/analyses", payload, hdrs);
        AN_CACHE.id = null;
        if (res && res.incorporated) {
          await storyPage(id);
          const target = $("add-" + res.id);
          if (target) target.scrollIntoView({ block: "center" });
        } else await reload();
      };
      try {
        await submitNote();
      } catch (e) {
        if (e && e.status === 402) status.replaceChildren(tipBoxFor402(e, submitNote));
        else status.textContent = why(e);
        btn.disabled = false;
      }
    } }, el("div", { class: "row" }, kind, sect, model), title, body, links, el("div", { class: "row end" }, status, btn)));
}

function crossBlock(st) {
  const rivals = (st.rivals || []).map(country).filter(Boolean);
  const items = (st.crossCheck || []).map((c) => {
    const r = (st.refs || [])[c.ref - 1];
    if (!r) return null;
    const stance = ["agrees", "differs", "contradicts"].includes(c.stance) ? c.stance : "differs";
    return el("div", { class: "cross" },
      el("span", { class: "stance " + stance, text: t("stance." + stance) }),
      el("div", {}, namePic(r.outlet || r.site, "outlet", 22), " ", ext(r.url, el("b", { text: r.outlet || r.site })), " ",
        el("span", { class: "note", text: [country(r.country), r.state ? t("src.state") : ""].filter(Boolean).join(" · ") }),
        el("p", { text: c.says })));
  }).filter(Boolean);
  if (!items.length && !st.crossVerdict && !rivals.length) return null;
  return section(t("story.cross"),
    rivals.length ? el("p", { class: "note", text: t("story.crossFrom", { origin: country(st.origin?.country) || t("story.unknownOrigin") }) }) : null,
    rivals.length ? el("div", { class: "chips" }, rivals.map((c) => el("span", { class: "chip-c", text: c }))) : null,
    st.notes && st.notes.noRivals ? el("p", { class: "warn", text: t("story.noRivals") }) : null,
    el("div", { class: "cov" }, items),
    st.crossVerdict ? el("p", { class: "verdict", text: st.crossVerdict }) : null);
}

// "How it's being covered": every article's angle, its tone, and whether it argues
// from evidence or from feeling.
function coverageBlock(st) {
  const refs = st.refs || [];
  const rows = (st.framing || []).map((f) => ({ f, r: refs[f.ref - 1] })).filter((x) => x.r);
  if (!rows.length) return null;
  const toned = rows.filter((x) => typeof x.f.tone === "number");
  const counts = TONES.map((v) => toned.filter((x) => x.f.tone === v).length);
  const bar = toned.length ? el("div", { class: "tonebar", role: "img",
    "aria-label": TONES.map((v, i) => t("tone." + (v + 2)) + " " + counts[i]).join(", ") },
    TONES.map((v, i) => counts[i] ? el("i", { class: "t" + (v + 2), "data-n": counts[i] }) : null)) : null;
  if (bar) for (const i of bar.children) i.style.flexGrow = i.dataset.n;
  const emo = rows.filter((x) => x.f.appeal === "emotion" || x.f.appeal === "both").length;
  const appealed = rows.filter((x) => apKind(x.f)).length;
  const list = el("ol", { class: "covlist" }, rows.map(({ f, r }) => el("li", { class: apClass(f) || null },
    el("div", { class: "src-h" }, namePic(r.outlet || r.site, "outlet", 26),
      ext(r.url, el("b", { text: r.outlet || r.site })), " ",
      el("span", { class: "note", text: [r.country ? country(r.country) : t("src.noCountry"), r.state ? t("src.state") : "", r.rival ? t("src.rival") : "", r.read === false ? t("art.readTitle") : ""].filter(Boolean).join(" · ") })),
    el("div", { class: "row tight" }, toneTag(f.tone, f.toward), apTag(f), f.toward ? el("span", { class: "note", text: t("tone.toward", { who: f.toward }) }) : null),
    el("p", { text: f.angle }))));
  return section(t("story.framing"),
    el("p", { class: "note", text: t("cov.intro") }),
    bar ? el("div", { class: "tonesum" }, el("span", { class: "note", text: t("cov.tone") }), bar) : null,
    appealed ? el("p", { class: "note", text: t("cov.emotion", { n: emo, of: appealed }) }) : null,
    list);
}

function sourcesBlock(st) {
  const refs = st.refs || [];
  if (!refs.length) return null;
  const box = section(t("story.sourcesTitle"));
  box.classList.add("art-srcs");
  const countries = new Set(refs.map((x) => x.country).filter(Boolean)).size;
  const rivals = refs.filter((x) => x.rival).length;
  box.firstChild.replaceWith(el("div", { class: "srcs-h" }, el("h2", { text: t("story.sourcesTitle") }),
    el("span", { class: "note", text: [countries > 1 ? t("art.across", { n: refs.length, c: countries }) : t(refs.length === 1 ? "story.source1" : "story.sources", { n: refs.length }), rivals ? t("story.rivalSources", { n: rivals }) : ""].filter(Boolean).join(" · ") })));
  box.append(srcTitles(st, box) || "", el("ol", { class: "srcs" }, refs.map((r) => {
    const tt = shownTitle(r);
    const tags = [r.country ? country(r.country) : r.reader ? "" : t("src.noCountry"), t("type." + (r.type || "news")),
      r.state ? t("src.state") : "", r.origin ? t("src.origin") : "",
      // Its own name says it when the source is the agency itself.
      r.agency && !(r.outlet || r.site || "").toLowerCase().includes(r.agency.toLowerCase()) ? t("src.agency", { agency: r.agency }) : "",
      r.reader ? t("src.reader") : "", r.lang ? nativeName(r.lang) : "",
      // Its tone and words are the headline's, not the article's.
      r.read === false ? t("art.readTitle") : ""].filter(Boolean);
    return el("li", {},
      el("div", { class: "src-h" }, namePic(r.outlet || r.site, "outlet", 20), el("b", { text: r.outlet || r.site }),
        el("span", { class: "note", text: tags.join(" · ") }), r.rival ? el("span", { class: "rd", text: t("src.rival") }) : null, toneTag(r.tone)),
      el("div", { lang: r.lang || null }, ext(r.url, tt.main)),
      tt.sub ? el("div", { class: "note", lang: S.lang, text: tt.sub }) : null);
  })));
  return box;
}

// A follow-up question goes to the assistant beside the page, which answers from
// this story's sources with the reader's own model (or the site's helper for
// members): every call to a model starts there, not on the site's server.
function askBlock(id, st) {
  const input = el("input", { maxlength: "600", autocomplete: "off", placeholder: t("ask.placeholder"), "aria-label": t("ask.title") });
  const btn = el("button", { class: "go", text: t("ask.go") });
  const form = el("form", { onsubmit: async (ev) => {
    ev.preventDefault();
    const q = input.value.trim();
    if (q.length < 3) return;
    btn.disabled = true;
    try {
      if (await askAssistant(t("ask.inPanel", { title: st.title || "", id, q }))) input.value = "";
    } finally { btn.disabled = false; }
  } }, input, btn);
  return el("section", { class: "ask blk panel" }, el("h2", { text: t("ask.title") }), el("p", { class: "note", text: t("ask.intro") }), form);
}

function fundsLink(e) {
  if (e.code !== "funds") return null;
  return ext(e.data?.topup_url || S.cfg.billing.topup, t("acct.topup"));
}

function memberPrompt() {
  // With sign-in off (SHOW_SIGN_IN) and no billing to join with, a sign-in line leads nowhere.
  if (!S.me.signedIn && !SHOW_SIGN_IN && !(S.cfg.billing && S.cfg.billing.enabled)) return el("span", { class: "note", text: t("member.closed") });
  return el("span", { class: "note" }, S.me.signedIn ? t("member.need") : t("member.signin"), " ", byAgent());
}

// Why a visitor can't add a story yet, with the step that lets them.
function discussPrompt() {
  if (!S.cfg.visitorDiscuss || isMember()) return memberPrompt();
  const join = S.cfg.billing && S.cfg.billing.enabled && !S.me.signedIn;
  return el("span", { class: "note" }, t("disc.connect"), " ",
    el("button", { type: "button", class: "linkish", text: t("disc.connectBtn"), onclick: () => openModelSettings() }),
    join ? [" ", t("disc.orJoin"), " ", byAgent()] : "");
}

// Open the assistant on its AI model settings, where a visitor connects their own provider.
async function openModelSettings() {
  const pa = await ensurePageAgent();
  if (!pa) return;
  const engine = await pa.open("");
  if (engine) { S.engine = engine; withPageNote(engine); }
  if (pa.panel && pa.panel.settings) pa.panel.settings(true);
}

// When the visitor connects or changes a provider, the discuss form stops asking.
document.addEventListener("llm-apply", () => setTimeout(() => {
  if ($("discS") && canDiscuss() && $("discS").querySelector(".linkish")) $("discS").textContent = t("disc.ready");
}, 300));

// ── use with your own agent ────────────────────────────────────────────────────

function storyLink(id) { return location.origin + "/story/" + encodeURIComponent(id); }
function plainLink(id) { return location.origin + "/md/" + encodeURIComponent(id) + (S.lang !== "en" ? "?lang=" + S.lang : ""); }
function agentPrompt(id, st) {
  return t("agent.prompt", { title: st.title, url: storyLink(id), text: plainLink(id) });
}
// The clipboard API needs a secure page (https or localhost); on plain http, as
// on a home server, copy through a hidden text box, and failing that show the
// text selected for Ctrl+C.
async function copy(text, status, done) {
  try { await navigator.clipboard.writeText(text); status.textContent = done; return; } catch (_) {}
  const ta = el("textarea", { readonly: "", class: "copy-fallback", "aria-label": t("ex.copy") });
  ta.value = text;
  document.body.append(ta);
  ta.select();
  let ok = false;
  try { ok = document.execCommand("copy"); } catch (_) {}
  ta.remove();
  if (ok) { status.textContent = done; return; }
  const box = el("textarea", { readonly: "", rows: "8", class: "copy-shown", onfocus: (e) => e.target.select() });
  box.value = text;
  status.replaceChildren(el("span", { text: t("agent.copyFailed") + " " }), box);
  box.focus();
}

// Every story can be taken to the reader's own assistant: the share sheet (Apple
// Intelligence, Gemini, any app), a ready prompt, a plain-text version any tool
// can read, the MCP address, or the site's own assistant.
// ── look up a highlighted word ─────────────────────────────────────────────────

const LK = { btn: null, pop: null, term: "", timer: 0 };

function selectedTerm() {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return null;
  const range = sel.getRangeAt(0);
  const host = range.commonAncestorContainer.nodeType === 1 ? range.commonAncestorContainer : range.commonAncestorContainer.parentElement;
  if (!host || !host.closest("#main") || host.closest("input, textarea, button, .lookup")) return null;
  const text = sel.toString().replace(/\s+/g, " ").trim().replace(/^[^\p{L}\p{N}]+|[^\p{L}\p{N}]+$/gu, "");
  if (!text || text.length > 80 || text.split(" ").length > 6) return null;
  return { text, rect: range.getBoundingClientRect() };
}

function hideLookupButton() { if (LK.btn) LK.btn.hidden = true; }

function onSelect() {
  clearTimeout(LK.timer);
  LK.timer = setTimeout(() => {
    const s = selectedTerm();
    if (!s) return hideLookupButton();
    if (!LK.btn) {
      LK.btn = el("button", { class: "lookup lk-btn", type: "button", onmousedown: (ev) => ev.preventDefault(),
        onclick: () => { hideLookupButton(); openLookup(LK.term); } });
      document.body.append(LK.btn);
    }
    LK.term = s.text;
    LK.btn.textContent = t("lk.button");
    LK.btn.setAttribute("aria-label", t("lk.buttonFor", { term: s.text }));
    LK.btn.hidden = false;
    const top = window.scrollY + s.rect.bottom + 8;
    const left = Math.max(8, Math.min(window.scrollX + s.rect.left, window.scrollX + document.documentElement.clientWidth - 160));
    LK.btn.style.top = top + "px";
    LK.btn.style.left = left + "px";
  }, 120);
}

function closeLookup() {
  if (LK.pop) { LK.pop.remove(); LK.pop = null; }
}

// Where the term appears on this page, so the reader sees it in context.
function mentions(term) {
  const root = $("story") || $("main");
  const out = [];
  const needle = term.toLocaleLowerCase(S.lang);
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n && out.length < 3; n = walker.nextNode()) {
    const txt = n.nodeValue || "";
    const i = txt.toLocaleLowerCase(S.lang).indexOf(needle);
    if (i < 0 || n.parentElement.closest(".lookup")) continue;
    const a = Math.max(0, i - 70), b = Math.min(txt.length, i + term.length + 70);
    out.push({ node: n.parentElement, before: (a ? "…" : "") + txt.slice(a, i), hit: txt.slice(i, i + term.length), after: txt.slice(i + term.length, b) + (b < txt.length ? "…" : "") });
  }
  return out;
}

async function openLookup(term) {
  closeLookup();
  const body = el("div", { class: "lk-body", "aria-live": "polite" }, el("p", { class: "note", text: t("loading") }));
  const close = el("button", { class: "ghost lk-x", text: t("lk.close"), onclick: closeLookup });
  LK.pop = el("div", { class: "lookup lk-pop", role: "dialog", "aria-label": t("lk.title", { term }) },
    el("div", { class: "lk-top" }, el("h3", { text: term }), close), body);
  document.body.append(LK.pop);
  close.focus();
  const inStory = mentions(term);
  const actions = el("div", { class: "row" },
    $("story") ? el("button", { text: t("lk.askStory"), onclick: () => {
      const input = document.querySelector(".ask input");
      if (input) { input.value = t("lk.question", { term }); input.focus(); input.scrollIntoView({ block: "center" }); }
      closeLookup();
    } }) : null,
    el("button", { class: "go", text: t("lk.askAssistant"), onclick: () => {
      closeLookup();
      openAssistant($("story") ? t("lk.question", { term }) : t("lk.questionGeneral", { term }));
    } }));
  let r = null;
  try { r = await api("GET", "/api/lookup?q=" + encodeURIComponent(term) + "&lang=" + S.lang); }
  catch (e) { body.replaceChildren(el("p", { class: "note", text: why(e) }), actions); return; }
  if (!LK.pop) return;
  const parts = [];
  const bg = r && r.background;
  if (bg) {
    parts.push(el("div", { class: "lk-bg" },
      bg.image ? el("img", { src: bg.image, alt: "", width: "72", height: "72", loading: "lazy" }) : null,
      el("div", {},
        el("b", { text: bg.title }), bg.description ? el("div", { class: "note", text: bg.description }) : null,
        el("p", { lang: bg.lang, text: bg.extract }),
        ext(bg.url, t("lk.more")))));
  }
  for (const d of (r && r.definitions) || []) {
    parts.push(el("div", { class: "lk-def" },
      el("span", { class: "note", text: [d.part, d.language].filter(Boolean).join(" · ") }),
      el("ol", {}, d.senses.map((x) => el("li", { lang: "en", text: x })))));
  }
  if (r && r.dictionaryUrl) parts.push(el("p", { class: "note" }, ext(r.dictionaryUrl, t("lk.dictionary"))));
  if (!parts.length) parts.push(el("p", { class: "note", text: t("lk.none") }));
  if (inStory.length) {
    parts.push(el("div", { class: "lk-in" }, el("b", { text: t("lk.inStory") }),
      el("ul", {}, inStory.map((m) => el("li", {},
        el("button", { class: "linkish", onclick: () => { closeLookup(); revealInTabs(m.node); m.node.scrollIntoView({ block: "center" }); m.node.classList.add("flash"); setTimeout(() => m.node.classList.remove("flash"), 1600); } },
          m.before, el("mark", { text: m.hit }), m.after))))));
  }
  parts.push(actions, el("p", { class: "note small", text: t("lk.credit") }));
  body.replaceChildren(...parts);
}

document.addEventListener("mouseup", onSelect);
document.addEventListener("keyup", (ev) => { if (ev.key === "Escape") { closeLookup(); hideLookupButton(); } else if (ev.shiftKey || ev.key === "Shift") onSelect(); });
document.addEventListener("touchend", onSelect);
document.addEventListener("selectionchange", () => { if (!window.getSelection()?.toString()) hideLookupButton(); });
document.addEventListener("mousedown", (ev) => { if (LK.pop && !ev.target.closest(".lk-pop")) closeLookup(); });

// ── Discuss: a link or a few words, found, then weighed for everyone ───────────

// The form lives in the Research panel ("Explore & discuss"), above the chat.
function openDiscuss(seed) {
  $("discP").hidden = false;
  $("discP").scrollIntoView({ block: "nearest", behavior: "smooth" });
  clear($("discM"));
  $("discS").textContent = "";
  if (seed) {
    $("discQ").value = seed.title;
    if (!canDiscuss()) return $("discS").replaceChildren(discussPrompt());
    return startDiscuss({ title: seed.title, url: seed.url || null, query: seed.query || seed.title, trend: seed.trend || "" });
  }
  $("discQ").focus();
  if (!canDiscuss()) $("discS").replaceChildren(discussPrompt());
}

async function findDiscuss(ev) {
  ev.preventDefault();
  const input = $("discQ").value.trim();
  const m = clear($("discM"));
  if (input.length < 3) return;
  if (!canDiscuss()) return $("discS").replaceChildren(discussPrompt());
  $("discS").textContent = t("disc.finding");
  try {
    const r = await api("GET", "/api/discuss/find?input=" + encodeURIComponent(input));
    if (r.existing) {
      $("discS").textContent = t("disc.exists");
      m.append(el("div", { class: "match" }, el("b", {}, nav("/story/" + encodeURIComponent(r.existing.id), r.existing.title))));
      return;
    }
    const cands = r.candidates || [];
    const words = !/^https?:\/\//i.test(input);
    $("discS").textContent = cands.length ? t("disc.pick") : words ? "" : t("disc.nothing");
    if (!cands.length && r.errors && r.errors.length) m.append(el("div", { class: "note", text: r.errors.join(" · ") }));
    for (const c of cands) {
      m.append(el("div", { class: "match" },
        el("div", {}, el("b", { text: c.title }),
          el("div", { class: "note" }, [c.site, country(c.country), c.seen ? date(c.seen) : ""].filter(Boolean).join(" · "), " ", ext(c.url, t("disc.open"))),
          c.about ? el("div", { class: "note", text: c.about }) : null),
        el("button", { class: "go", text: t("disc.this"), onclick: () => startDiscuss({ title: c.title, url: c.url, query: input }) })));
    }
    if (words) {
      m.append(el("div", { class: "match notice", role: "status" },
        el("div", { class: "notice-t" }, ico("info"), el("span", { class: "note", text: cands.length ? t("disc.ownWords") : t("disc.nothingWords") })),
        el("button", { class: "btn-t", text: t("disc.useWords"), onclick: () => startDiscuss({ title: input, query: input }) })));
    }
  } catch (e) {
    // Too many searches just now: wait for the window and try once more, rather than stop.
    const wait = e.code === "busy" ? Number((e.data || {}).retry) || 0 : 0;
    if (wait > 0 && wait <= 600 && !findDiscuss.waiting) {
      findDiscuss.waiting = true;
      $("discS").textContent = t("disc.retrying", { n: Math.ceil(wait / 60) });
      setTimeout(() => { findDiscuss.waiting = false; if ($("discQ") && $("discQ").value.trim() === input) findDiscuss({ preventDefault() {} }); }, wait * 1000 + 500);
      return;
    }
    $("discS").replaceChildren(why(e), " ", fundsLink(e) || "");
  }
}

// A story build's stages (pipeline.rs STAGES): which are done, the one running,
// what it is doing right now in plain words, and what was saved so far.
const BSTAGES = ["articles", "rivals", "plan", "more", "weigh", "debate", "signals"];
function doingText(d) {
  if (!d || !d.what) return "";
  const list = (xs) => (xs || []).map((c) => country(c) || c).join(", ");
  switch (d.what) {
    case "search": return t("do.search", { q: d.q || "" });
    case "read": return t("do.read", { n: d.n || 0, of: d.of || 0, site: d.site || "" });
    case "rivals": return t("do.rivals", { c: list(d.countries) || "–" });
    case "angles": return t("do.angles", { a: (d.angles || []).join(", ") || "–" });
    case "languages": return t("do.languages", { l: (d.langs || []).map(nativeName).join(", ") });
    case "web": return t("do.web", { q: d.q || "" });
    case "model": return t("do.model", { pass: t("bs." + d.pass), m: d.model || "?", n: d.sources || 0 });
    case "signals": return t("do.signals");
    default: return d.what;
  }
}
function buildView(b) {
  if (!b || !b.stages) return null;
  const secs = b.doing && b.doing.at ? Math.max(0, Math.round(Date.now() / 1000 - b.doing.at)) : null;
  return el("div", { class: "bstages" },
    el("ol", {}, b.stages.map((s) => el("li", { class: "bs-" + s.state }, el("i", { "aria-hidden": "true" }), el("span", { text: t("bs." + s.key) })))),
    b.status === "running" && doingText(b.doing) ? el("p", { class: "bs-doing" }, el("span", { text: doingText(b.doing) }),
      secs !== null && secs > 20 ? el("span", { class: "note", text: " · " + t("bs.since", { n: secs }) }) : null) : null,
    b.sources ? el("p", { class: "note", text: t("bs.saved", { n: b.sources, r: b.rivalSources || 0 }) }) : null,
    (b.countries || []).some((c) => c.status === "failed") ? el("p", { class: "note warnc", text: t("bs.failedC", { c: b.countries.filter((c) => c.status === "failed").map((c) => country(c.country) || c.country).join(", ") }) }) : null,
    b.error && b.status !== "running" ? el("p", { class: "warn", text: b.error }) : null);
}
async function resumeBuild(id) { return (await api("POST", "/api/builds/" + encodeURIComponent(id) + "/resume")).job; }

const STEPS = { start: 5, search: 12, rivals: 25, languages: 30, web: 35, read: 45, plan: 55, weigh: 68, debate: 80, signals: 92 };

// The logo plays its light once on arrival, and loops while an analysis runs.
let busyJobs = 0;
function busy(on) { busyJobs = Math.max(0, busyJobs + (on ? 1 : -1)); document.body.classList.toggle("busy", busyJobs > 0); }
function playLogo() {
  const l = $("logo"); if (!l) return;
  l.classList.add("play");
  setTimeout(() => l.classList.remove("play"), 2600);
}

async function startDiscuss(seed) {
  const m = clear($("discM"));
  const bar = el("i", {});
  const label = el("span", { text: t("step.start") });
  const stages = el("div", {});
  m.append(el("div", { class: "prog" }, label, el("div", { class: "bar" }, bar)), stages);
  $("discS").textContent = "";
  try {
    // The story is written in the reader's site language.
    const r = await api("POST", "/api/discuss", Object.assign({ lang: S.lang }, seed));
    if (r.story) { $("discP").hidden = true; return go("/story/" + encodeURIComponent(r.story)); }
    $("discS").textContent = r.paidBy === "credit" ? t("disc.credit") : t("disc.allowance");
    // This poll survives page changes, so a reader can keep reading meanwhile.
    const watch = (job) => {
    busy(true);
    const id = setInterval(async () => {
      try {
        const j = await api("GET", "/api/jobs/" + encodeURIComponent(job));
        bar.style.width = (STEPS[j.step] || 8) + "%";
        label.textContent = t("step." + (STEPS[j.step] ? j.step : "start"));
        stages.replaceChildren(buildView(j.build) || "");
        if (j.status === "done" && j.story) {
          clearInterval(id); busy(false);
          bar.style.width = "100%";
          label.textContent = t("disc.ready");
          $("discM").append(el("p", {}, nav("/story/" + encodeURIComponent(j.story), t("story.read"))));
          loadMe();
          if (!location.pathname.startsWith("/story/")) { $("discP").hidden = true; go("/story/" + encodeURIComponent(j.story)); }
        } else if (j.status !== "running") {
          clearInterval(id); busy(false);
          label.textContent = j.status === "stopped" ? t("bs.stopped") : why({ code: j.error || "failed" });
          // Resume from the first stage not yet done: what was found is not searched again.
          if (j.build && j.build.resumable) stages.append(el("p", {}, el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("bs.resume"),
            onclick: async (ev) => {
              ev.target.disabled = true;
              try { watch(await resumeBuild(job)); } catch (e) { ev.target.disabled = false; $("discS").replaceChildren(why(e)); }
            } })));
        }
      } catch (_) {}
    }, 3000);
    };
    watch(r.job);
  } catch (e) { clear(m); $("discS").replaceChildren(why(e), " ", fundsLink(e) || ""); }
}

// ── feeds: the ones the front page starts from, and the reader's own ─────────

const FEEDS_KEY = "feeds";
function myFeeds() {
  try { const v = JSON.parse(localStorage.getItem(FEEDS_KEY) || "[]"); return Array.isArray(v) ? v.filter((x) => typeof x === "string").slice(0, 20) : []; }
  catch (_) { return []; }
}
function saveFeeds(list) { try { localStorage.setItem(FEEDS_KEY, JSON.stringify(list.slice(0, 20))); } catch (_) {} }

function pubDate(s) {
  return date(s, true);
}

function feedItem(it) {
  return el("li", { class: "feeditem" },
    el("div", {}, ext(it.url, el("b", { text: it.title })), " ",
      it.published ? el("span", { class: "note", text: pubDate(it.published) }) : null),
    it.summary ? el("p", { class: "note" }, ...mdInline(it.summary)) : null,
    el("div", { class: "row" }, it.story
      ? nav("/story/" + encodeURIComponent(it.story), t("feed.analysed"))
      : el("button", { class: "go", text: t("feed.weigh"), onclick: () => openDiscuss({ title: it.title, url: it.url, query: "" }) })));
}

function feedBlock(f, onRemove) {
  const items = f.items || [];
  const shown = el("ul", { class: "points feed" }, items.slice(0, 12).map(feedItem));
  const more = items.length > 12 ? el("button", { class: "ghost", text: t("list.more"), onclick: () => { shown.append(...items.slice(12).map(feedItem)); more.remove(); } }) : null;
  return el("div", { class: "box feedbox" },
    el("div", { class: "row" }, el("h3", { text: f.title || f.site || f.url }),
      onRemove ? el("button", { class: "ghost", text: t("feed.remove"), onclick: onRemove }) : null),
    el("p", { class: "note" }, ext(f.feed || f.url, f.feed || f.url)),
    f.error || f.errorText ? el("p", { class: "warn", text: f.errorText || t("err.feed") + " " + f.error }) : shown, more);
}

async function feedPage() {
  renderTopics("feed");
  const mineBox = el("div", {});
  const defBox = el("div", {}, el("p", { class: "empty", text: t("loading") }));
  const input = el("input", { type: "text", inputmode: "url", maxlength: "2000", placeholder: t("feed.placeholder"), "aria-label": t("feed.add") });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const renderMine = async () => {
    const list = myFeeds();
    clear(mineBox);
    if (!list.length) return mineBox.append(el("p", { class: "note", text: t("feed.yoursNone") }));
    for (const url of list) {
      const slot = el("div", {}, el("p", { class: "note", text: t("loading") }));
      mineBox.append(slot);
      const remove = () => { saveFeeds(myFeeds().filter((x) => x !== url)); renderMine(); };
      api("GET", "/api/feed?url=" + encodeURIComponent(url))
        .then((f) => slot.replaceChildren(feedBlock(f, remove)))
        .catch((e) => slot.replaceChildren(feedBlock({ url, errorText: why(e) }, remove)));
    }
  };
  const form = el("form", { class: "cform", onsubmit: async (ev) => {
    ev.preventDefault();
    const url = input.value.trim();
    if (!url) return;
    status.textContent = t("loading");
    try {
      const f = await api("GET", "/api/feed?url=" + encodeURIComponent(url));
      const list = myFeeds();
      if (list.length >= 20) { status.textContent = t("feed.max"); return; }
      if (!list.includes(f.url)) saveFeeds(list.concat([f.url]));
      input.value = ""; status.textContent = "";
      renderMine();
    } catch (e) { status.textContent = why(e); }
  } }, el("div", { class: "row" }, input, el("button", { class: "go", text: t("feed.add") }), status));
  const fc = S.cfg.feeds || { default: [], mode: "mix" };
  setMain(el("h1", { text: t("feed.title") }),
    el("p", { class: "note", text: t("feed.intro") }),
    section(t("feed.yours"), el("p", { class: "note", text: t("feed.yoursIntro") }), form, mineBox),
    section(t("feed.default"), el("p", { class: "note", text: t(fc.mode === "only" ? "feed.modeOnly" : "feed.modeMix") }), defBox));
  renderMine();
  if (!(fc.default || []).length) return defBox.replaceChildren(el("p", { class: "note", text: t("feed.defaultNone") }));
  try {
    const r = await api("GET", "/api/feeds");
    defBox.replaceChildren(...(r.feeds || []).map((f) => feedBlock(f, null)));
  } catch (e) { defBox.replaceChildren(el("p", { class: "note", text: why(e) })); }
}

// ── settings: language, membership and credit, models and engines ─────────────

// /settings: settings are for agents now (my_account, set_auto_renew and
// become_member over /mcp/member), so no menu leads here. The page is kept, by
// its address, for one thing a person must be able to do without their agent:
// see the AI assistants connected to their account and disconnect them. The
// OAuth sign-in page names this address. The administrator signs in on /admin.
async function settingsPage() {
  renderTopics("");
  await loadMe();
  const me = S.me;
  const status = el("p", { class: "note", "aria-live": "polite" });
  const out = me.signedIn ? el("button", { type: "button", class: "ghost", "data-icon": "back", text: t("set.signout"), onclick: () => signOut(settingsPage) }) : null;
  const head = el("section", { class: "set-head" },
    el("p", { class: "back" }, nav("/", ico("back"), t("nav.front"))),
    el("div", { class: "set-title" }, el("h1", { text: t("set.apps") }), out));
  const body = me.signedIn ? connectedApps()
    : el("section", { class: "set-card" }, el("p", { class: "note", text: t("apps.signin") }), signIn(status, settingsPage, ""), status);
  setMain(el("div", { class: "set-page pg" }, head, body));
}

async function signOut(after) {
  await api("POST", "/api/logout");
  await loadMe();
  renderAccount();
  await after();
}

// Settings: the AI assistants this account let in through OAuth, each with Disconnect.
function connectedApps() {
  const list = el("div", { class: "set-rows" }, el("p", { class: "note", text: "…" }));
  const status = el("p", { class: "note", "aria-live": "polite" });
  const card = el("section", { class: "set-card" },
    el("div", { class: "set-card-h" }, el("h2", { text: t("set.apps") })),
    el("p", { class: "note", text: t("set.apps.intro", { url: location.origin + "/mcp/member" }) }), list, status);
  const load = async () => {
    let r;
    try { r = await api("GET", "/api/oauth/apps"); } catch (e) { list.replaceChildren(el("p", { class: "note", text: why(e) })); return; }
    if (!r.apps.length) { list.replaceChildren(el("p", { class: "note", text: t("set.apps.none") })); return; }
    list.replaceChildren(...r.apps.map((a) => el("div", { class: "set-row" },
      el("span", {}, el("b", { text: a.name }), " ", el("span", { class: "note", text: t("set.apps.since", { when: date(a.connected), used: date(a.used) }) })),
      el("button", { type: "button", class: "ghost", text: t("set.apps.disconnect"), onclick: async (ev) => {
        ev.target.disabled = true;
        try { await api("DELETE", "/api/oauth/apps/" + encodeURIComponent(a.id)); status.textContent = t("set.apps.gone", { name: a.name }); await load(); }
        catch (e) { status.textContent = why(e); ev.target.disabled = false; }
      } }))));
  };
  load();
  return card;
}

// Settings: a link to the admin page, or the box to enter an admin code.
function adminBox() {
  if (S.me.admin) return section(t("adm.title"), el("p", {}, nav("/admin", t("adm.open"))));
  const status = el("p", { class: "note", "aria-live": "polite" });
  const input = el("input", { type: "text", autocomplete: "off", maxlength: "20", placeholder: "ABCD-EFGH-JKMN", "aria-label": t("adm.code") });
  return section(t("adm.title"),
    el("p", { class: "note", text: t("adm.claimIntro") }),
    el("form", { class: "row", onsubmit: async (ev) => {
      ev.preventDefault();
      try {
        await api("POST", "/api/admin/claim", { code: input.value });
        input.value = "";
        go("/admin");
      } catch (e) { status.textContent = why(e); }
    } }, input, el("button", { text: t("adm.claim") })), status);
}

// ── administration ─────────────────────────────────────────────────────────────

// The administrator console (design/admin_settings): a live status strip, then
// four tabs: activity and builds, news sources, polite reading and cache, team
// and diagnostics. The tab is kept in the address (#sources…), so a reload stays.
async function adminPage() {
  renderTopics("");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let d;
  try { d = await api("GET", "/api/admin"); }
  catch (e) { return setMain(el("p", { class: "warn", text: why(e) })); }
  // Only for administrators: anyone else sees the sign-in, or, signed in,
  // that the account isn't one, the box for a code an administrator gave, and
  // Sign out. Nothing of the console is sent to them (the server checks too).
  if (!d.admin) {
    const status = el("p", { class: "note", "aria-live": "polite" });
    return setMain(el("div", { class: "secthd" }, el("h2", { text: t("adm.title") })),
      d.signedIn
        ? el("div", {}, el("p", { class: "note" }, t("adm.notAdmin"), " ",
            el("button", { type: "button", class: "ghost", text: t("set.signout"), onclick: () => signOut(adminPage) })), adminBox())
        : el("div", { class: "adm-signin" }, el("p", { class: "note", text: t("adm.signin") }), signIn(status, adminPage, ""), status));
  }
  // Live: the activity refreshes every 3 seconds unless paused here.
  const ago = el("span", { text: "" });
  const live = el("button", { type: "button", class: "adm-live", "data-noicon": "", "aria-pressed": String(!S.adminPaused), onclick: () => {
    S.adminPaused = !S.adminPaused;
    live.setAttribute("aria-pressed", String(!S.adminPaused));
    liveText();
  } }, el("i", { class: "adm-live-dot", "aria-hidden": "true" }), ago);
  const liveText = () => { ago.textContent = S.adminPaused ? t("adm.paused") : S.adminSeen ? t("adm.liveAgo", { n: Math.max(0, Math.round((Date.now() - S.adminSeen) / 1000)) }) : t("adm.live"); };
  every(1000, () => { if (live.isConnected) liveText(); });
  liveText();

  const head = el("header", { class: "adm-head" },
    el("p", { class: "adm-crumb" }, nav("/", ico("back"), t("adm.backSite")), el("span", { class: "note" }, " · ", ...versionLine())),
    el("div", { class: "adm-title" }, el("h1", { text: t("adm.console") }), live));

  const strip = adminStrip(d);
  const tabs = [
    ["activity", t("adm.tab.activity"), () => [activityBox(strip.update), editionCard()]],
    ["sources", t("adm.tab.sources"), () => [sourcesCard(d), d.newsdata && d.newsdata.settings ? newsdataBox(d.newsdata) : null]],
    ["reading", t("adm.tab.reading"), () => [d.fetch ? fetchBox(d.fetch) : el("p", { class: "note", text: t("act.none") })]],
    ["tips", t("adm.tab.tips"), () => [tipsBox()]],
    ["team", t("adm.tab.team"), () => [compareBox(), adminsBox(d)]],
  ];
  const want = (location.hash || "").slice(1);
  let cur = tabs.some((x) => x[0] === want) ? want : "activity";
  const panels = {};
  const bar = el("nav", { class: "adm-tabs", role: "tablist", "aria-label": t("adm.console") });
  const show = (k) => {
    cur = k;
    history.replaceState(null, "", "/admin" + (k === "activity" ? "" : "#" + k));
    for (const b of bar.children) b.setAttribute("aria-selected", String(b.dataset.k === k));
    for (const [key, p] of Object.entries(panels)) p.hidden = key !== k;
    if (!panels[k].firstChild) panels[k].append(...tabs.find((x) => x[0] === k)[2]().flat().filter(Boolean));
  };
  tabs.forEach(([k, label], i) => {
    bar.append(el("button", { type: "button", role: "tab", "data-k": k, "data-noicon": "", "aria-controls": "admp-" + k, onclick: () => show(k) },
      el("span", { class: "adm-tab-n", text: String(i + 1) }), label));
    panels[k] = el("section", { class: "adm-panel", id: "admp-" + k, role: "tabpanel", hidden: true });
  });
  setMain(el("div", { class: "adm-page" }, head, agentsSwitch(d.agents), agentModelsCard(), strip.el, bar, ...Object.values(panels)));
  show(cur);
  // The status strip needs the activity even when another tab is open.
  if (cur !== "activity") { const load = async () => { if (!strip.el.isConnected) return; if (!S.adminPaused) try { strip.update(await api("GET", "/api/admin/activity")); } catch (_) {} };
    load(); every(5000, () => { if (!panels.activity.firstChild) load(); }); }
}

// Per-agent model overrides (kv "agent_models"), reloaded by every k3s worker pod within a minute.
function agentModelsCard() {
  const wrap = el("section", { class: "blk" });
  const body = el("div", { class: "adm-am-list" });
  const status = el("p", { class: "note", "aria-live": "polite" });
  const draw = (data) => {
    const list = (data && data.agents) || [];
    body.replaceChildren(...list.map((a) => {
      const inp = el("input", { type: "text", class: "inp", value: a.override || "", placeholder: a.configured || "", "aria-label": a.id });
      const save = el("button", { type: "button", class: "mini", "data-icon": "check", text: t("adm.am.save"), onclick: async () => {
        const model = inp.value.trim();
        if (!model) return;
        save.disabled = true; status.textContent = "";
        try {
          const r = await api("PUT", "/api/admin/agent-models", { agent: a.id, model });
          status.textContent = t("adm.am.saved", { agent: a.id });
          draw(r);
        } catch (e) { status.textContent = why(e); save.disabled = false; }
      } });
      const clr = a.override ? el("button", { type: "button", class: "mini ghost", "data-icon": "undo", text: t("adm.am.reset"), onclick: async () => {
        clr.disabled = true; status.textContent = "";
        try {
          const r = await api("DELETE", "/api/admin/agent-models/" + encodeURIComponent(a.id));
          status.textContent = t("adm.am.cleared", { agent: a.id });
          draw(r);
        } catch (e) { status.textContent = why(e); clr.disabled = false; }
      } }) : null;
      return el("div", { class: "row tight wrap adm-am-row" },
        ...[el("div", { class: "adm-am-name" }, el("b", { text: a.id }), " ", el("span", { class: "note", text: a.role || "" })),
        inp, save, clr].filter(Boolean));
    }));
  };
  wrap.replaceChildren(
    el("h2", { text: t("adm.am.title") }),
    el("p", { class: "note", text: t("adm.am.note") }),
    body, status);
  api("GET", "/api/admin/agent-models").then(draw).catch((e) => { status.textContent = why(e); });
  return wrap;
}

// One switch for the site's own agents. What one is doing now is finished first.
function agentsSwitch(a) {
  const off = a && a.stopped;
  const status = el("span", { class: "note", "aria-live": "polite" });
  const btn = el("button", { type: "button", class: off ? "go" : "ghost", "data-noicon": "", text: t(off ? "adm.agentsStart" : "adm.agentsStop"), onclick: async () => {
    if (!off && !confirm(t("adm.agentsConfirm"))) return;
    btn.disabled = true;
    try { await api("PUT", "/api/admin/agents", { stopped: !off }); await adminPage(); }
    catch (e) { status.textContent = why(e); btn.disabled = false; }
  } });
  return el("section", { class: "blk" }, el("div", { class: "blk-h" }, el("div", {}, el("h2", { text: t("adm.agents") }),
    el("p", { class: off ? "warn" : "note", text: off ? t("adm.agentsOff", { who: off.by || "?", when: date(off.at, true) }) : t("adm.agentsOn") }), status), btn));
}

// Four cards at a glance: model slots, jobs, the front page edition, the article store.
function adminStrip(d) {
  const card = (icon, label) => {
    const big = el("b", { class: "adm-big", text: "–" }), sub = el("span", { class: "note", text: "" });
    return { big, sub, el: el("div", { class: "adm-stat" }, el("div", { class: "adm-stat-h" }, el("span", { class: "set-k", text: label }), ico(icon)), big, sub) };
  };
  const slots = card("agent", t("adm.st.slots")), jobs = card("play", t("adm.st.jobs")), ed = card("chat", t("adm.st.edition")), store = card("download", t("adm.st.store"));
  const f = d.fetch && d.fetch.stored;
  if (f) { store.big.textContent = t("adm.st.articles", { n: (f.answers || 0).toLocaleString() }); store.sub.textContent = t("adm.st.mb", { mb: Math.round(f.kb / 1024), disk: Math.round(f.storedKb / 1024) }); }
  api("GET", "/api/edition/status").then((st) => {
    const n = (st.detail || {}).stories;
    ed.big.textContent = st.running ? t("ed.building") : n ? t("adm.st.stories", { n, when: date(st.at) }) : "–";
    ed.sub.textContent = st.enabled ? t("adm.st.autoOn") : t("adm.st.autoOff");
  }).catch(() => {});
  const update = (v) => {
    S.adminSeen = Date.now();
    const llm = v.llm || {};
    slots.big.textContent = t("adm.st.slotsN", { busy: (llm.slots || 0) - (llm.free || 0), n: llm.slots || 0 });
    const m = (llm.models && (llm.models.site || llm.models.analysis)) || "";
    slots.sub.textContent = [m, llm.timeoutSecs ? llm.timeoutSecs + " s" : ""].filter(Boolean).join(" · ");
    const js = v.jobs || [];
    const stalled = js.filter((j) => Date.now() / 1000 - j.updated > 3600).length;
    jobs.big.textContent = t("adm.st.active", { n: js.length });
    const kinds = {};
    for (const j of js) kinds[j.kind] = (kinds[j.kind] || 0) + 1;
    jobs.sub.replaceChildren(stalled ? el("span", { class: "warnc", text: t("adm.st.stalled", { n: stalled }) + " · " }) : "",
      Object.entries(kinds).map(([k, n]) => n + " " + k).join(" · "));
  };
  return { el: el("section", { class: "adm-strip", "aria-label": t("adm.st.label") }, slots.el, jobs.el, ed.el, store.el), update };
}

// The front page edition: what is published, its build state, the command to build one.
function editionCard() {
  const cmd = "kubectl exec -n news deploy/news -- /usr/local/bin/agent-news edition";
  const status = el("span", { class: "note", "aria-live": "polite" });
  return el("section", { class: "blk" }, el("h2", { text: t("ed.title") }), editionProgress(true, null),
    el("p", { class: "note", text: t("ed.cmd") }),
    el("div", { class: "adm-cmd" }, el("code", { text: cmd }),
      el("button", { type: "button", class: "mini", "data-icon": "copy", text: t("adm.copy"), onclick: () => copy(cmd, status, t("adm.copied")) }), status));
}

// The news sources as the design's registry: active sources in their order (move
// them up or down), each with its state and counts and a switch; the others below,
// those that need an API key marked. Then how they combine, and the languages.
function sourcesCard(d) {
  const status = el("p", { class: "note", "aria-live": "polite" });
  const cur = d.settings;
  let order = cur.backends.concat(d.known.filter((b) => !cur.backends.includes(b)));
  const on = new Set(cur.backends);
  let mode = cur.mode;
  let langs = [...cur.langs];
  const dirty = () => { save.disabled = false; save.classList.add("go"); };
  const activeList = el("ul", { class: "reg" }), restList = el("ul", { class: "reg" });
  const activeH = el("h3", { class: "set-k" }), restH = el("h3", { class: "set-k", text: t("adm.reg.rest") });
  const row = (b) => {
    const st = d.stats[b] || {};
    const isOn = on.has(b);
    const state = !st.configured ? ["nokey", t("adm.noKey")] : st.restingSecs ? ["rest", t("adm.resting", { n: Math.ceil(st.restingSecs / 60) })] : ["ok", t("adm.ready")];
    const sw = el("input", { type: "checkbox", class: "switch", role: "switch", "aria-label": b, checked: isOn ? true : null, disabled: st.configured ? null : true,
      onchange: (ev) => { if (ev.target.checked) on.add(b); else on.delete(b); dirty(); draw(); } });
    const move = (k) => () => {
      const act = order.filter((x) => on.has(x));
      const j = act.indexOf(b) + k;
      if (j < 0 || j >= act.length) return;
      const other = act[j], a = order.indexOf(b), o = order.indexOf(other);
      [order[a], order[o]] = [order[o], order[a]];
      dirty(); draw();
    };
    return el("li", { class: "reg-row" + (isOn ? " on" : "") + (st.configured ? "" : " dim") },
      isOn ? el("span", { class: "reg-move" },
        el("button", { type: "button", class: "ibtn", "aria-label": t("adm.up"), title: t("adm.up"), onclick: move(-1) }, ico("up")),
        el("button", { type: "button", class: "ibtn", "aria-label": t("adm.down"), title: t("adm.down"), onclick: move(1) }, ico("down"))) : null,
      el("div", { class: "reg-id" },
        el("div", {}, el("b", { text: b }), " ", el("span", { class: "reg-pill " + state[0], text: state[1], title: st.restingAfter || st.lastError || null })),
        el("div", { class: "note", text: st.calls ? t("adm.reg.stats", { calls: st.calls || 0, found: st.found || 0, err: st.errors || 0, ms: st.avgMs || 0 }) : t("adm.b." + b) })),
      sw);
  };
  const draw = () => {
    const act = order.filter((b) => on.has(b)), rest = order.filter((b) => !on.has(b));
    activeH.textContent = t("adm.reg.active", { n: act.length });
    activeList.replaceChildren(...act.map(row));
    restList.replaceChildren(...rest.map(row));
    restH.hidden = !rest.length;
  };
  draw();
  const modeBtns = ["first", "merge", "agree"].map((m) => el("button", { type: "button", role: "radio", class: "set-plan mode", "data-noicon": "", "aria-checked": String(m === mode), onclick: () => {
    mode = m; dirty();
    for (const b of modeBtns) b.setAttribute("aria-checked", String(b === modeBtns[["first", "merge", "agree"].indexOf(m)]));
  } }, el("b", { text: t("adm.mode." + m) }), el("span", { class: "note", text: t("adm.modeHow." + m) })));
  const chips = el("div", { class: "set-chips" });
  const addIn = el("input", { type: "text", maxlength: "3", size: "4", placeholder: "ar", "aria-label": t("adm.addLang") });
  const drawLangs = () => chips.replaceChildren(...langs.map((l) => el("span", { class: "set-chip lang-chip" }, l.toUpperCase(),
    el("button", { type: "button", class: "chip-x", "aria-label": t("adm.removeLang", { l }), onclick: () => { langs = langs.filter((x) => x !== l); dirty(); drawLangs(); } }, ico("x")))),
    el("form", { class: "lang-add", onsubmit: (ev) => {
      ev.preventDefault();
      const v = addIn.value.trim().toLowerCase();
      if (/^[a-z]{2,3}$/.test(v) && !langs.includes(v)) { langs.push(v); dirty(); }
      addIn.value = "";
      drawLangs();
      addIn.focus();
    } }, addIn, el("button", { type: "submit", class: "mini", "data-icon": "plus", text: t("adm.addLang") })));
  drawLangs();
  const save = el("button", { type: "button", text: t("adm.save"), disabled: true, onclick: async () => {
    save.disabled = true;
    try { await api("PUT", "/api/admin/search", { backends: order.filter((b) => on.has(b)), mode, langs }); status.textContent = t("adm.done"); await adminPage(); }
    catch (e) { status.textContent = why(e); save.disabled = false; }
  } });
  const reset = el("button", { type: "button", class: "ghost", text: t("adm.reset"), onclick: async () => {
    if (!confirm(t("adm.resetConfirm", { list: d.defaults.backends.join(", ") }))) return;
    try { await api("DELETE", "/api/admin/search"); await adminPage(); } catch (e) { status.textContent = why(e); }
  } });
  const saved = d.saved && d.saved.by ? t("adm.saved", { who: d.saved.by, when: date(d.saved.at, true) }) : t("adm.fromServer");
  return [
    el("section", { class: "blk" },
      el("div", { class: "blk-h" }, el("div", {}, el("h2", { text: t("adm.reg.title") }), el("p", { class: "note", text: t("adm.sourcesIntro") })), save),
      activeH, activeList, restH, restList,
      el("div", { class: "row" }, reset, el("span", { class: "note", text: saved })), status),
    el("section", { class: "blk" }, el("h2", { text: t("adm.combine") }),
      el("div", { class: "adm-modes", role: "radiogroup", "aria-label": t("adm.combine") }, modeBtns),
      el("h3", { class: "set-k", text: t("adm.langs") }), el("p", { class: "note", text: t("adm.langsHow") }), chips)];
}

// What the server is doing now and what went wrong lately (GET /api/admin/activity),
// refreshed every 3 seconds while the admin page is open: model slots, each model
// call in flight (waiting for a slot or running, which attempt, for which job),
// running jobs, builds that failed or stopped (resumable), the last errors and calls.
function activityBox(onData) {
  const body = el("div", { class: "act" }, el("p", { class: "note", text: t("loading") }));
  const box = el("section", { class: "blk", id: "activity" }, el("h2", { text: t("act.title") }), el("p", { class: "note", text: t("act.intro") }), body);
  const secs = (n) => n < 90 ? n + " s" : Math.round(n / 60) + " min";
  const ago = (at) => secs(Math.max(0, Math.round(Date.now() / 1000 - at)));
  const table = (heads, rows) => rows.length ? el("div", { class: "tbl-wrap" }, el("table", { class: "art-tbl act-tbl" },
    el("thead", {}, el("tr", {}, heads.map((h) => el("th", { scope: "col", text: h })))),
    el("tbody", {}, rows.map((r) => el("tr", { class: r.cls || null }, r.cells.map((c) => el("td", {}, c))))))) : el("p", { class: "note", text: t("act.none") });
  const draw = (v) => {
    const llm = v.llm || {};
    const busyN = (llm.slots || 0) - (llm.free || 0);
    const waiting = (v.live || []).filter((l) => /^waiting/.test(l.state)).length;
    body.replaceChildren(
      el("p", { class: "act-sum" + (waiting ? " warnc" : "") },
        el("b", { text: t("act.slots", { busy: busyN, n: llm.slots || 0 }) }), " · ",
        el("span", { text: t("act.waiting", { n: waiting }) }), " · ",
        el("span", { class: "note", text: t("act.timeout", { n: llm.timeoutSecs || 0 }) }), " · ",
        el("span", { class: "note", text: (llm.models && llm.models.site) ? t("sm.now", { m: llm.models.site }) : t("sm.configured", { a: (llm.models || {}).analysis, p: (llm.models || {}).plan, t: (llm.models || {}).translate }) })),
      el("h3", { text: t("act.live") }),
      table([t("act.what"), t("act.model"), t("act.state"), t("act.for")], (v.live || []).map((l) => ({
        cls: l.secs > 120 ? "slow" : null,
        cells: [l.label || "–", el("code", { text: l.what }), [l.state, l.attempt > 1 ? " · " + t("act.attempt", { n: l.attempt }) : "", l.lastError ? el("div", { class: "warn", text: l.lastError }) : null], secs(l.secs)] }))),
      el("h3", { text: t("act.jobs") }),
      table([t("act.job"), t("act.step"), t("act.for")], (v.jobs || []).map((j) => ({
        cls: (Date.now() / 1000 - j.updated) > 120 ? "slow" : null,
        cells: [[el("code", { text: j.id }), " ", j.kind], stepName(j.step || "start"), [ago(j.created), " · ", t("act.lastMove", { t: ago(j.updated) })]] }))),
      el("h3", { text: t("act.builds") }),
      table([t("act.build"), t("act.stage"), t("act.state")], (v.builds || []).map((b) => ({
        cls: b.status === "running" ? null : "slow",
        cells: [[el("b", { text: b.title || b.id }), el("div", { class: "note", text: t("bs.kind." + b.kind) + " · " + b.id })],
          [buildView(b)],
          [t("bs.st." + b.status), b.resumable ? el("div", {}, el("button", { type: "button", class: "ghost", "data-icon": "refresh", text: t("bs.resume"), onclick: async (ev) => {
            ev.target.disabled = true;
            try { await resumeBuild(b.id); ev.target.textContent = t("bs.resumedShort"); } catch (e) { ev.target.disabled = false; ev.target.textContent = why(e); }
          } })) : null]] }))),
      el("h3", { text: t("act.errors") }),
      (v.errors || []).length ? el("ul", { class: "act-err" }, v.errors.slice(0, 20).map((e) => el("li", {},
        el("span", { class: "note", text: ago(e.at) + " · " }), el("b", { text: e.label || "" }), el("div", { class: "warn", text: e.error })))) : el("p", { class: "note", text: t("act.none") }),
      el("details", {}, el("summary", { text: t("act.recent", { n: (v.recent || []).length }) }),
        table([t("act.what"), t("act.model"), t("act.state"), t("act.took")], (v.recent || []).map((r) => ({
          cls: r.ok ? null : "slow",
          cells: [r.label || "–", el("code", { text: r.what }), r.ok ? t("act.ok") : el("span", { class: "warn", text: r.error || t("act.failed") }), secs(Math.round(r.ms / 1000)) + (r.attempts > 1 ? " · " + t("act.attempt", { n: r.attempts }) : "")] })))));
  };
  const load = async () => {
    if (!box.isConnected && load.started) return stop();
    load.started = true;
    if (S.adminPaused && load.started > 1) return;
    load.started = 2;
    try { const v = await api("GET", "/api/admin/activity"); draw(v); onData && onData(v); } catch (e) { body.replaceChildren(el("p", { class: "warn", text: why(e) })); }
  };
  const stop = every(3000, load);
  load();
  return box;
}

// newsdata.io: which articles to read into the site's index. It reads once for
// each saved set of settings, then only on "Fetch now" or the repeat interval.
function newsdataBox(n) {
  const status = el("p", { class: "note", "aria-live": "polite" });
  const cur = n.settings;
  const text = (v, label, ph, max) => el("input", { type: "text", value: v, "aria-label": label, placeholder: ph || null, maxlength: String(max || 40) });
  const on = el("input", { type: "checkbox", checked: cur.on ? true : null, "aria-label": t("nd.on") });
  const countries = text(cur.countries.join(", "), t("nd.countries"), "cn, ru, ir, us, cl");
  const languages = text(cur.languages.join(", "), t("nd.languages"), "zh, es, ru, en, ar");
  const cats = new Set(cur.categories);
  const catBoxes = el("div", { class: "opts wrap-opts" }, n.categories.map((c) => el("label", { class: "opt" },
    el("input", { type: "checkbox", checked: cats.has(c) ? true : null,
      onchange: (ev) => { if (ev.target.checked) cats.add(c); else cats.delete(c); } }), " ", c)));
  const words = text(cur.titleWords, t("nd.words"), t("nd.wordsEg"), 512);
  const from = el("input", { type: "date", value: cur.fromDate, "aria-label": t("nd.from") });
  const to = el("input", { type: "date", value: cur.toDate, "aria-label": t("nd.to") });
  const num = (v, min, max) => el("input", { type: "number", min: String(min), max: String(max), value: String(v), style: "width:6em" });
  const pages = num(cur.pages, 1, 50), every = num(cur.everyHours, 0, 168);
  const line = (label, help, input) => el("label", { class: "opt" }, el("strong", { text: label }), " ", input, help ? el("span", { class: "note", text: " " + help }) : null);
  const list = (inp) => inp.value.split(/[\s,]+/).filter(Boolean);

  const save = el("button", { class: "go", text: t("adm.save"), onclick: async () => {
    const body = { on: on.checked, countries: list(countries), languages: list(languages), categories: n.categories.filter((c) => cats.has(c)),
      titleWords: words.value, fromDate: from.value, toDate: to.value, pages: Number(pages.value), everyHours: Number(every.value) };
    save.disabled = true;
    try { await api("PUT", "/api/admin/newsdata", body); status.textContent = t("nd.saved"); await adminPage(); }
    catch (e) { status.textContent = why(e); save.disabled = false; }
  } });
  const reset = el("button", { class: "ghost", text: t("adm.reset"), onclick: async () => {
    if (!confirm(t("nd.resetConfirm"))) return;
    try { await api("DELETE", "/api/admin/newsdata"); await adminPage(); } catch (e) { status.textContent = why(e); }
  } });
  const now = el("button", { class: "ghost", text: t("nd.now"), disabled: n.configured ? null : true, onclick: async () => {
    now.disabled = true;
    try { await api("POST", "/api/admin/newsdata/run"); status.textContent = t("nd.asked"); }
    catch (e) { status.textContent = why(e); now.disabled = false; }
  } });

  const L = n.last;
  const last = !n.configured ? el("p", { class: "warn" }, t("nd.noKey"), " ", el("code", { text: "NEWSDATA_API_KEY" }))
    : n.pending ? el("p", { class: "note", text: t("nd.pending") })
    : !L ? null
    : L.error ? el("p", { class: "warn", text: t("nd.failed", { when: date(L.at, true), why: L.error }) })
    : el("p", { class: "note", text: t("nd.last", { when: date(L.at, true), pages: L.result.pages, read: L.result.read, n: L.result.new }) + (L.result.stopped ? " " + t("nd.stopped", { why: L.result.stopped }) : "") });
  const saved = n.saved && n.saved.by ? el("p", { class: "note", text: t("adm.saved", { who: n.saved.by, when: date(n.saved.at, true) }) })
    : el("p", { class: "note", text: t("nd.defaults") });

  return section(t("nd.title"),
    el("p", { class: "note", text: t("nd.intro") }), last,
    el("div", { class: "opts" },
      line(t("nd.on"), null, on),
      line(t("nd.countries"), t("nd.codesHow"), countries),
      line(t("nd.languages"), t("nd.codesHow"), languages)),
    el("h3", { class: "sub", text: t("nd.categories") }), catBoxes,
    el("div", { class: "opts" },
      line(t("nd.words"), t("nd.wordsHow"), words),
      line(t("nd.from"), t("nd.datesHow"), from),
      line(t("nd.to"), null, to),
      line(t("nd.pages"), t("nd.pagesHow"), pages),
      line(t("nd.every"), t("nd.everyHow"), every)),
    el("div", { class: "row" }, save, now, reset), saved, status);
}

// How politely news is read: per lane (Google News, Google Trends, newspapers,
// other trend sources) the pause between two requests to one site, how many
// sites at once, how long answers are kept, "too many requests" and robots.txt.
const FETCH_FIELDS = [
  ["on", "bool"], ["minDelay", "num", 0, 600, 0.5], ["maxDelay", "num", 0, 600, 0.5], ["atOnce", "num", 1, 32, 1],
  ["keepMin", "num", 0, 1440, 1], ["conditional", "bool"], ["retries", "num", 0, 5, 1], ["backoff", "num", 1, 3600, 1],
  ["backoffMax", "num", 1, 86400, 1], ["waitMax", "num", 0, 3600, 1], ["robots", "bool"],
];

function fetchBox(f) {
  const status = el("p", { class: "note", "aria-live": "polite" });
  const cur = f.settings;
  const inputs = {};
  const head = el("tr", {}, el("th", { text: "" }), f.lanes.map((l) => el("th", { class: "num", title: t("fx.lane." + l), text: t("fx.laneName." + l) })));
  const rows = FETCH_FIELDS.map(([k, kind, min, max, step]) => el("tr", {},
    el("td", {}, el("strong", { text: t("fx.f." + k) }), el("div", { class: "note", text: t("fx.h." + k) })),
    f.lanes.map((l) => {
      const v = (cur.lanes[l] || {})[k];
      const inp = kind === "bool"
        ? el("input", { type: "checkbox", checked: v ? true : null, "aria-label": t("fx.f." + k) + " " + t("fx.laneName." + l) })
        : el("input", { type: "number", min: String(min), max: String(max), step: String(step), value: String(v), style: "width:5.5em",
            "aria-label": t("fx.f." + k) + " " + t("fx.laneName." + l) });
      (inputs[l] ||= {})[k] = [inp, kind];
      return el("td", { class: "num" }, inp);
    })));
  const table = el("div", { class: "scroll" }, el("table", { class: "tbl" }, el("thead", {}, head), el("tbody", {}, rows)));

  const num = (v, min, max) => el("input", { type: "number", min: String(min), max: String(max), value: String(v), style: "width:6em" });
  const log = el("select", { "aria-label": t("fx.log") }, ["each", "summary", "off"].map((m) =>
    el("option", { value: m, selected: cur.log === m ? true : null, text: t("fx.log." + m) })));
  const per = num(cur.topicsPerSearch, 1, 10), mem = num(cur.cacheMb, 0, 512), store = num(cur.storeDays, 0, 365), pages = num(cur.pageDays, 0, 365);
  const line = (label, help, input) => el("label", { class: "opt" }, el("strong", { text: label }), " ", input, el("span", { class: "note", text: " " + help }));

  const save = el("button", { class: "go", text: t("adm.save"), onclick: async () => {
    const lanes = {};
    for (const l of f.lanes) {
      lanes[l] = {};
      for (const [k, [inp, kind]] of Object.entries(inputs[l])) lanes[l][k] = kind === "bool" ? inp.checked : Number(inp.value);
    }
    const body = { lanes, log: log.value, topicsPerSearch: Number(per.value), cacheMb: Number(mem.value), storeDays: Number(store.value), pageDays: Number(pages.value) };
    save.disabled = true;
    try { await api("PUT", "/api/admin/fetch", body); status.textContent = t("adm.done"); await adminPage(); }
    catch (e) { status.textContent = why(e); save.disabled = false; }
  } });
  const reset = el("button", { class: "ghost", text: t("adm.reset"), onclick: async () => {
    if (!confirm(t("fx.resetConfirm"))) return;
    try { await api("DELETE", "/api/admin/fetch"); await adminPage(); } catch (e) { status.textContent = why(e); }
  } });
  const saved = f.saved && f.saved.by ? el("p", { class: "note", text: t("adm.saved", { who: f.saved.by, when: date(f.saved.at, true) }) })
    : el("p", { class: "note", text: t("fx.defaults") });

  // What happened since this pod started.
  const st = f.stats || {};
  const cols = ["last10", "last60", "requests", "reused", "notModified", "stale", "limited", "errors", "robots"];
  const statRows = f.lanes.map((l) => {
    const x = (st.lanes || {})[l] || {};
    return el("tr", {}, el("td", { text: t("fx.laneName." + l) }),
      cols.map((c) => el("td", { class: "num", text: String(x[c] || 0), title: c === "errors" && x.lastError ? x.lastError.error : null })));
  });
  const stats = el("div", { class: "scroll" }, el("table", { class: "tbl" },
    el("thead", {}, el("tr", {}, el("th", { text: "" }), cols.map((c) => el("th", { class: "num", text: t("fx.s." + c) })))),
    el("tbody", {}, statRows)));
  const paused = (st.paused || []).length
    ? el("ul", { class: "points small" }, st.paused.map((p) => el("li", { text: t("fx.paused", { host: p.host, n: Math.ceil(p.secs / 60), k: p.strikes }) })))
    : null;
  const kept = f.stored ? el("p", { class: "note", text: t("fx.stored", { n: f.stored.answers, mb: (f.stored.kb / 1024).toFixed(1),
    disk: (f.stored.storedKb / 1024).toFixed(1), since: f.stored.oldest ? date(f.stored.oldest, true) : "—" }) }) : null;

  return section(t("fx.title"),
    el("p", { class: "note", text: t("fx.intro") }),
    el("p", { class: "note" }, t("fx.ua"), " ", el("code", { text: f.userAgent })),
    table,
    el("div", { class: "opts" },
      line(t("fx.store"), t("fx.storeHow"), store),
      line(t("fx.pages"), t("fx.pagesHow"), pages),
      line(t("fx.per"), t("fx.perHow"), per),
      line(t("fx.mem"), t("fx.memHow"), mem),
      line(t("fx.log"), t("fx.logHow"), log)),
    el("div", { class: "row" }, save, reset), saved, status,
    el("h3", { class: "sub", text: t("fx.now") }), stats, paused, kept);
}

function compareBox() {
  const q = el("input", { type: "text", maxlength: "200", placeholder: t("adm.cmpPlaceholder"), "aria-label": t("adm.cmpPlaceholder") });
  const ctry = el("input", { type: "text", maxlength: "40", placeholder: t("adm.cmpCountry"), "aria-label": t("adm.cmpCountry") });
  const out = el("div", { "aria-live": "polite" });
  const btn = el("button", { text: t("adm.cmpGo") });
  const form = el("form", { class: "row", onsubmit: async (ev) => {
    ev.preventDefault();
    btn.disabled = true;
    out.replaceChildren(el("p", { class: "note", text: t("adm.cmpWait") }));
    try {
      const r = await api("POST", "/api/admin/compare", { q: q.value, country: ctry.value || null });
      const head = el("tr", {}, el("th", { text: t("adm.source") }), r.columns.map((c) => el("th", { class: "num", text: c })),
        el("th", { class: "num", text: t("adm.outlets") }), el("th", { class: "num", text: t("adm.ms") }));
      const errs = [];
      const rows = r.rows.map((row) => el("tr", {},
        el("td", {}, el("strong", { text: row.backend }),
          row.sample.length ? el("ul", { class: "points small" }, row.sample.map((x) => el("li", {}, ext(x.url, x.title)))) : null),
        row.cells.map((c, i) => {
          if (c.notConfigured) return el("td", { class: "num dim", text: "–" });
          if (c.error) { errs.push(row.backend + " " + r.columns[i] + ": " + c.error); return el("td", { class: "num bad", text: "err", title: c.error }); }
          return el("td", { class: "num", text: String(c.hits) });
        }),
        el("td", { class: "num", text: String(row.outlets) }), el("td", { class: "num", text: String(row.avgMs) })));
      const tr = Object.entries(r.translations || {}).map(([l, w]) => l + ": " + w).join(" · ");
      out.replaceChildren(...[
        tr ? el("p", { class: "note", text: tr }) : null,
        r.translationError ? el("p", { class: "warn", text: t("adm.cmpNoTr") }) : null,
        el("p", { class: "note", text: t("adm.cmpHow") }),
        el("div", { class: "scroll" }, el("table", { class: "tbl" }, el("thead", {}, head), el("tbody", {}, rows))),
        errs.length ? el("details", {}, el("summary", { text: t("adm.cmpErrors", { n: errs.length }) }), el("ul", { class: "points small" }, errs.map((e) => el("li", { text: e })))) : null].filter(Boolean));
    } catch (e) { out.replaceChildren(el("p", { class: "warn", text: why(e) })); }
    btn.disabled = false;
  } }, q, ctry, btn);
  return section(t("adm.cmp"), el("p", { class: "note", text: t("adm.cmpIntro") }), form, out);
}

function adminsBox(d) {
  const status = el("p", { class: "note", "aria-live": "polite" });
  const list = el("ul", { class: "points" }, d.admins.map((a) => el("li", {},
    memberPic(a.handle, 24), " ", a.handle, a.you ? " (" + t("adm.you") + ")" : "", " · ",
    el("span", { class: "note", text: t("adm.since", { when: date(a.added), by: a.by }) }), " ",
    d.admins.length > 1 ? el("button", { class: "ghost", text: t("adm.remove"), onclick: async () => {
      if (!confirm(t("adm.removeConfirm", { handle: a.handle }))) return;
      try { await api("DELETE", "/api/admin/admins/" + encodeURIComponent(a.handle)); await adminPage(); }
      catch (e) { status.textContent = why(e); }
    } }) : null)));
  const code = el("p", { "aria-live": "polite" });
  const invite = el("button", { text: t("adm.invite"), onclick: async () => {
    try {
      const r = await api("POST", "/api/admin/codes");
      code.replaceChildren(t("adm.inviteCode"), " ", el("code", { text: r.code }), " ", el("span", { class: "note", text: t("adm.inviteUntil", { when: date(r.expires, true) }) }));
    } catch (e) { status.textContent = why(e); }
  } });
  return section(t("adm.admins"), el("p", { class: "note", text: t("adm.adminsIntro") }), list, invite, code, status);
}

// Ecash & Lightning tips overview and attached Lightning Address wallet (GET|PUT|DELETE /api/admin/tips).
function tipsBox() {
  const body = el("div", {}, el("p", { class: "note", text: t("loading") }));
  const refreshBtn = el("button", { type: "button", class: "ghost", text: t("adm.tips.refresh"), onclick: () => load() });
  const draw = (r) => {
    const ec = r.ecash || {};
    const ln = r.lightning || {};
    const status = el("p", { class: "note", "aria-live": "polite" });
    const addrIn = el("input", {
      type: "text",
      value: "",
      placeholder: r.walletLnAddress || "you@minibits.cash",
      "aria-label": t("adm.tips.walletLabel"),
    });
    const saveBtn = el("button", { type: "submit", text: t("adm.save") });
    const clearBtn = r.walletSource === "admin"
      ? el("button", {
          type: "button",
          class: "ghost",
          text: t("adm.tips.detach"),
          onclick: async () => {
            try { draw(await api("DELETE", "/api/admin/tips")); }
            catch (e) { status.textContent = why(e); }
          },
        })
      : null;
    const form = r.walletLocked
      ? el("p", { class: "note", text: t("adm.tips.walletLocked") })
      : el("form", {
          class: "row",
          onsubmit: async (ev) => {
            ev.preventDefault();
            saveBtn.disabled = true;
            try {
              const next = await api("PUT", "/api/admin/tips", { walletLnAddress: addrIn.value });
              draw(next);
            } catch (e) {
              status.textContent = why(e);
              saveBtn.disabled = false;
            }
          },
        }, addrIn, saveBtn, clearBtn);

    const summary = el("div", { class: "adm-stats" },
      el("div", {}, el("strong", { text: String(ec.balanceSats || 0) + " sats" }), el("span", { class: "note", text: t("adm.tips.ecashTotal") })),
      el("div", {}, el("strong", { text: String(ec.forwardedSats || 0) + " sats" }), el("span", { class: "note", text: t("adm.tips.forwarded") })),
      el("div", {}, el("strong", { text: String(ec.tipsCount || 0) }), el("span", { class: "note", text: t("adm.tips.count") })),
      ln.enabled ? el("div", {}, el("strong", { text: String(ln.totalSats || 0) + " sats" }), el("span", { class: "note", text: t("adm.tips.lnTotal", { n: String(ln.count || 0) }) })) : null,
    );

    const mintsText = (ec.cashuMints && ec.cashuMints.length)
      ? t("adm.tips.mints", { list: ec.cashuMints.join(", ") })
      : t("adm.tips.noMints");
    const walletNote = r.walletLnAddress
      ? t("adm.tips.walletAttached", { addr: r.walletLnAddress })
      : t("adm.tips.walletNone");

    const recent = ec.recent || [];
    const table = recent.length
      ? el("table", { class: "adm-tbl" },
          el("thead", {}, el("tr", {},
            el("th", { text: t("adm.tips.colWhen") }),
            el("th", { text: t("adm.tips.colProto") }),
            el("th", { class: "num", text: t("adm.tips.colSats") }),
            el("th", { text: t("adm.tips.colStatus") }),
          )),
          el("tbody", {}, recent.map((x) => {
            const st = x.forwardStatus === "forwarded" && x.forwardedTo
              ? t("adm.tips.statusForwarded", { addr: x.forwardedTo })
              : x.forwardDetail
                ? t("adm.tips.statusRecordedWhy", { why: x.forwardDetail })
                : t("adm.tips.statusRecorded");
            return el("tr", {},
              el("td", { text: date(x.claimedAt, true) }),
              el("td", { text: x.protocol || "cashu" }),
              el("td", { class: "num", text: String(x.amountSats || 0) }),
              el("td", { text: st }),
            );
          })))
      : el("p", { class: "note", text: t("adm.tips.none") });

    const cats = ec.byCategory || [];
    const catTable = cats.length
      ? el("table", { class: "adm-tbl" },
          el("thead", {}, el("tr", {},
            el("th", { text: t("adm.tips.colCat") }),
            el("th", { class: "num", text: t("adm.tips.colTips") }),
            el("th", { class: "num", text: t("adm.tips.colSats") }),
          )),
          el("tbody", {}, cats.map((c) => el("tr", {},
            el("td", { text: c.category }),
            el("td", { class: "num", text: String(c.count || 0) }),
            el("td", { class: "num", text: String(c.sats || 0) }),
          ))))
      : null;

    const topArts = ec.topArticles || [];
    const topTable = topArts.length
      ? el("table", { class: "adm-tbl" },
          el("thead", {}, el("tr", {},
            el("th", { text: t("adm.tips.colStory") }),
            el("th", { text: t("adm.tips.colCat") }),
            el("th", { class: "num", text: t("adm.tips.colTips") }),
            el("th", { class: "num", text: t("adm.tips.colSats") }),
          )),
          el("tbody", {}, topArts.map((a) => el("tr", {},
            el("td", {}, nav("/story/" + encodeURIComponent(a.storyId), a.title || a.storyId)),
            el("td", { text: a.category || "" }),
            el("td", { class: "num", text: String(a.count || 0) }),
            el("td", { class: "num", text: String(a.sats || 0) }),
          ))))
      : null;

    const tippers = ec.byTipper || [];
    const tipperTable = tippers.length
      ? el("table", { class: "adm-tbl" },
          el("thead", {}, el("tr", {},
            el("th", { text: t("adm.tips.colTipper") }),
            el("th", { class: "num", text: t("adm.tips.colTips") }),
            el("th", { class: "num", text: t("adm.tips.colSats") }),
          )),
          el("tbody", {}, tippers.map((p) => el("tr", {},
            el("td", { text: p.tipper + (p.account && p.account !== "none" ? " (" + p.account + ")" : "") }),
            el("td", { class: "num", text: String(p.count || 0) }),
            el("td", { class: "num", text: String(p.sats || 0) }),
          ))))
      : null;

    const swapped = ec.swappedTokens || [];
    const unclaimed = swapped.filter((x) => !x.claimed && x.status !== "forwarded");
    const meltBtn = (r.walletLnAddress && unclaimed.length)
      ? el("button", {
          type: "button",
          class: "btn",
          "data-icon": "⚡",
          text: t("adm.tips.meltNow", { n: String(ec.unclaimedSats || 0) }),
          onclick: async () => {
            meltBtn.disabled = true;
            try {
              const next = await api("POST", "/api/admin/tips/melt");
              draw(next);
            } catch (e) {
              status.textContent = why(e);
              meltBtn.disabled = false;
            }
          },
        })
      : null;

    const nostrNote = r.nostrRecipient
      ? el("p", { class: "note", text: t("adm.tips.nostrOn", { addr: r.nostrRecipient }) })
      : null;

    const swappedList = swapped.length
      ? el("table", { class: "adm-tbl" },
          el("thead", {}, el("tr", {},
            el("th", { class: "num", text: t("adm.tips.colSats") }),
            el("th", { text: t("adm.tips.colStatus") }),
            el("th", { text: t("adm.tips.colActions") }),
          )),
          el("tbody", {}, swapped.map((x) => {
            const st = x.status === "forwarded"
              ? t("adm.tips.statusMelted")
              : x.nostrEventId
                ? t("adm.tips.statusNostr")
                : x.claimed
                  ? t("adm.tips.statusClaimed")
                  : t("adm.tips.statusUnclaimed");
            const copyBtn = el("button", {
              type: "button",
              class: "btn small",
              "data-icon": "⧉",
              text: t("adm.tips.copyToken"),
              onclick: () => copy(x.token, copyBtn),
            });
            const openLink = el("a", {
              class: "btn small",
              href: "cashu:" + x.token,
              text: t("adm.tips.openWallet"),
            });
            const claimBtn = x.status !== "forwarded"
              ? el("button", {
                  type: "button",
                  class: "btn small",
                  "data-icon": x.claimed ? "↩" : "✓",
                  text: x.claimed ? t("adm.tips.unclaim") : t("adm.tips.markClaimed"),
                  onclick: async () => {
                    claimBtn.disabled = true;
                    try {
                      draw(await api("POST", "/api/admin/tips/claim", { reference: x.reference, claimed: !x.claimed }));
                    } catch (e) {
                      status.textContent = why(e);
                      claimBtn.disabled = false;
                    }
                  },
                })
              : null;
            return el("tr", { class: x.claimed || x.status === "forwarded" ? "muted" : "" },
              el("td", { class: "num", text: String(x.sats || 0) }),
              el("td", { text: st }),
              el("td", {}, el("div", { class: "row" }, copyBtn, openLink, claimBtn)),
            );
          })))
      : null;

    body.replaceChildren(...[
      summary,
      el("p", { class: "note", text: mintsText }),
      nostrNote,
      el("h3", { class: "set-k", text: t("adm.tips.walletTitle") }),
      el("p", { class: "note", text: walletNote }),
      form,
      meltBtn,
      status,
      swappedList ? el("h3", { class: "set-k", text: t("adm.tips.swappedTitle") }) : null,
      swappedList,
      catTable ? el("h3", { class: "set-k", text: t("adm.tips.catTitle") }) : null,
      catTable,
      topTable ? el("h3", { class: "set-k", text: t("adm.tips.topTitle") }) : null,
      topTable,
      tipperTable ? el("h3", { class: "set-k", text: t("adm.tips.tipperTitle") }) : null,
      tipperTable,
      el("h3", { class: "set-k", text: t("adm.tips.recentTitle") }),
      table,
    ].filter(Boolean));
  };
  const load = async () => {
    try { draw(await api("GET", "/api/admin/tips")); }
    catch (e) { body.replaceChildren(el("p", { class: "warn", text: why(e) })); }
  };
  load();
  return el("section", { class: "blk" },
    el("div", { class: "blk-h" }, el("div", {}, el("h2", { text: t("adm.tips.title") }), el("p", { class: "note", text: t("adm.tips.intro") })), refreshBtn),
    body);
}

// The sign-in box: on /admin for the administrator, on /settings to manage
// connected apps. `after` redraws the page once signed in.
function signIn(status, after, intro) {
  const input = el("input", { type: "password", autocomplete: "off", maxlength: "200",
    placeholder: t("set.keyPlaceholder"), "aria-label": t("set.keyPlaceholder") });
  const form = el("form", { class: "row", onsubmit: async (ev) => {
    ev.preventDefault();
    const v = input.value.trim();
    input.value = "";
    await login(v, status, after);
  } }, input, el("button", { text: t("set.signinGo") }));
  // Without billing, only the owner key or a guest pass signs in, so the
  // field is shown open and the connect button is left out.
  const say = (k) => intro === "" ? null : el("p", { text: intro || t(k) });
  if (!S.cfg.billing.enabled) return el("div", {}, say("set.signinLocal"), form);
  return el("div", {},
    say("set.signinIntro"),
    el("button", { class: "go", text: t("set.connect"), onclick: () => connect(status, after) }),
    el("details", {}, el("summary", { text: t("set.paste") }), form));
}

// The billing site opens in a popup, makes a key for news and llm, and hands
// it back with postMessage; only a message from that exact origin is taken.
function connect(status, after) {
  const c = S.cfg.billing;
  const w = window.open(c.connect, "billing", "popup,width=480,height=760");
  if (!w) { status.textContent = t("set.popupBlocked"); return; }
  const want = new URL(c.origin).origin;
  const onMsg = async (ev) => {
    if (ev.origin !== want) return;
    const d = ev.data || {};
    if (d.type !== "billing:connected" || d.app !== "news" || typeof d.api_key !== "string") return;
    window.removeEventListener("message", onMsg);
    await login(d.api_key, status, after);
  };
  window.addEventListener("message", onMsg);
}

async function login(cred, status, after) {
  if (!cred) return;
  status.textContent = t("set.checking");
  try { await api("POST", "/api/login", { credential: cred }); await loadMe(); renderAccount(); await after(); }
  catch (e) { status.textContent = why(e); }
}

// ── the dossier layout (the Stitch "Editorial Dossier" design) ─────────────────
// The top bar: Front Page, Article, Revision History and Agent Log. Article and
// Revision History lead to the story on screen, or the one read last.

const LAST_STORY = "lastStory";
function rememberStory(id, title) { try { sessionStorage.setItem(LAST_STORY, JSON.stringify({ id, title })); } catch (_) {} }
function lastStory() { try { return JSON.parse(sessionStorage.getItem(LAST_STORY) || "null"); } catch (_) { return null; } }

function navActive() {
  const p = location.pathname;
  if (/^\/story\/.+\/history$/.test(p)) return "history";
  if (/^\/story\//.test(p)) return "article";
  if (p === "/agent-log") return "agentlog";
  if (p === "/" || /^\/topic\//.test(p)) return "front";
  return "";
}

function renderNav() {
  const box = $("mainNav");
  const active = navActive();
  const m = location.pathname.match(/^\/story\/([^/]+)/);
  const s = m ? { id: decodeURIComponent(m[1]) } : lastStory();
  const item = (key, short, path, on) => path
    ? el("a", { href: path, "data-nav": "1", class: "mn", "aria-current": on ? "page" : null }, el("span", { class: "mn-l", text: t(key) }), el("span", { class: "mn-s", text: t(short) }))
    : el("span", { class: "mn off", "aria-disabled": "true", title: t("nav.noStory") }, el("span", { class: "mn-l", text: t(key) }), el("span", { class: "mn-s", text: t(short) }));
  const sp = s ? "/story/" + encodeURIComponent(s.id) : null;
  if (box) box.replaceChildren(
    item("nav.frontPage", "nav.frontPage", "/", active === "front"),
    item("nav.article", "nav.article", sp, active === "article"),
    item("nav.history", "nav.historyShort", sp ? sp + "/history" : null, active === "history"),
    item("nav.agentLog", "nav.agentLog", "/agent-log", active === "agentlog"));
  const b = $("askBtn");
  if (b) {
    const key = active === "article" ? "nav.contribute" : "nav.askAgent";
    b.dataset.t = key;
    b.dataset.icon = active === "article" ? "plus" : "chat";
    b.replaceChildren(ico(b.dataset.icon), el("span", { text: t(key) }));
  }
}

// ── blocks: each point, argument and record row of a story can be pinpointed ──
// A block's anchor is its place in the story ("happened.2", "caseFor.0.rebuttal",
// "confirmed.1"): readers' notes are tied to it, and an edit replaces its text.

function anchorLabel(anchor) {
  if (!anchor) return t("blk.whole");
  const p = anchor.split(".");
  const n = Number(p[1]) + 1;
  if (p[0] === "happened") {
    return t("blk.point", { p: Math.floor(Number(p[1]) / 3) + 1, n: (Number(p[1]) % 3) + 1 });
  }
  if (p[0] === "caseFor") return t(p[2] === "rebuttal" ? "blk.forReply" : "blk.for", { n });
  if (p[0] === "caseAgainst") return t(p[2] === "rebuttal" ? "blk.againstReply" : "blk.against", { n });
  if (p[0] === "confirmed") return t("blk.record", { n });
  if (p[0] === "disputed") return t("blk.record", { n: n + ((S.story && S.story.confirmed) || []).filter((x) => x && x.text).length });
  if (p[0] === "question") return t("blk.question");
  if (p[0] === "dek") return t("blk.dek");
  return anchor;
}

function blockText(anchor) {
  const n = document.querySelector('#story [data-anchor="' + CSS.escape(anchor) + '"]');
  return n ? n.textContent.replace(/\s+/g, " ").trim() : "";
}

// What the visitor pointed at last (a chip under a paragraph, a card's button, or
// words selected in a block), for the assistant's page note: ten minutes.
function pickBlock(anchors, kind) {
  S.picked = { anchors: anchors.filter(Boolean), kind, at: Date.now() };
}
function pickedBlock() {
  const p = S.picked;
  if (!p || p.at < Date.now() - 10 * 60000 || !S.current) return null;
  return { anchors: p.anchors, kind: p.kind, blocks: p.anchors.map((a) => ({ anchor: a, label: anchorLabel(a), text: blockText(a) })) };
}

// Every block of the story on screen, for the assistant (website_get_current_view).
function storyBlocks() {
  if (!$("story")) return [];
  return [...$("story").querySelectorAll("[data-anchor]")].slice(0, 80).map((n) => ({
    anchor: n.dataset.anchor, label: anchorLabel(n.dataset.anchor), text: clipText(n.textContent, 300) }));
}

// A reader's contribution to one block, written with their assistant: the prompt
// is put in the assistant's box for them to finish and send.
function contribute(kind, anchors, extra) {
  pickBlock(anchors, kind);
  const blocks = anchors.map((a) => anchorLabel(a) + ": “" + clipText(blockText(a), 400) + "”").join("\n");
  const key = { evidence: "blk.evidenceStarter", challenge: "blk.challengeStarter", edit: "blk.editStarter", reply: "blk.replyStarter" }[kind] || "blk.evidenceStarter";
  openAssistant(t(key, { blocks, title: (S.current && S.current.title) || "", extra: extra || "" }).trim());
}

function editedMark(e) {
  if (!e || !S.current) return null;
  return el("a", { class: "edited", href: "/story/" + encodeURIComponent(S.current.id) + "/history", "data-nav": "1",
    title: t("blk.editedBy", { by: e.by || "", when: date(e.at, true) }), text: t("blk.edited") });
}

// The chips under a paragraph or on a card: readers' notes on it, then the ways
// to add to it. Counts follow the story's notes once they are loaded.
function blockChips(anchors, compactCard) {
  const box = el("div", { class: "blk-chips" + (compactCard ? " card" : ""), "data-anchors": anchors.join(" ") });
  drawChips(box);
  return box;
}
function drawChips(box) {
  const anchors = box.dataset.anchors.split(" ");
  const card = box.classList.contains("card");
  const notes = (S.notes || []).filter((a) => anchors.includes(a.anchor) && !inText(a));
  const evid = notes.filter((a) => a.kind !== "challenge" && a.kind !== "edit");
  const chal = notes.filter((a) => a.kind === "challenge");
  const edits = notes.filter((a) => a.kind === "edit" && !a.incorporated);
  const chip = (cls, icon, text, onclick) => el("button", { type: "button", class: "nchip " + cls, onclick }, ico(icon), el("span", { text }));
  const add = (key, kind) => el("button", { type: "button", class: "nadd", onclick: () => contribute(kind, anchors), text: t(key) });
  box.replaceChildren(...[
    evid.length ? chip("ok", "check", t(evid.length === 1 ? "blk.notes1" : "blk.notes", { n: evid.length }), () => showNotes(anchors)) : null,
    card ? null : add("blk.addEvidence", "evidence"),
    chal.length ? chip("info", "chat", t(chal.length === 1 ? "blk.challenges1" : "blk.challenges", { n: chal.length }), () => showNotes(anchors)) : null,
    card ? null : add("blk.challenge", "challenge"),
    edits.length ? chip("warn", "edit", t(edits.length === 1 ? "blk.pending1" : "blk.pending", { n: edits.length }), () => showNotes(anchors)) : null,
    card ? null : add("blk.edit", "edit")].filter(Boolean));
}
function redrawChips() {
  for (const b of document.querySelectorAll(".blk-chips")) drawChips(b);
}

// A source's own words, under the paragraph that cites it.
function quoteCard(st, points) {
  const x = points.find((p) => (p.quotes || []).some((q) => q && q.text && (st.refs || [])[q.ref - 1]));
  if (!x) return null;
  const q = x.quotes.find((q) => q && q.text && (st.refs || [])[q.ref - 1]);
  const r = st.refs[q.ref - 1];
  const own = st.origin && st.origin.country && r.country === st.origin.country;
  const other = r.lang && r.lang.slice(0, 2) !== (S.lang || "en");
  return el("figure", { class: "qcard" },
    el("figcaption", { class: "qcard-h" },
      el("span", { class: "qcard-n", text: "[" + q.ref + "]" + (other ? " " + langTag(r.lang) : "") }),
      el("b", { text: r.outlet || r.site }),
      el("span", { class: "note", text: [r.country ? country(r.country) : "", own ? t("q.origin") : r.rival ? t("q.rival") : ""].filter(Boolean).join(" · ") }),
      el("span", { class: "qcard-acts" },
        other ? el("button", { type: "button", class: "lnk", text: t("q.translate"),
          onclick: () => openAssistant(t("q.translateStarter", { text: q.text, outlet: r.outlet || r.site, lang: nativeName(S.lang || "en") })) }) : null,
        other ? el("span", { class: "note", "aria-hidden": "true", text: "·" }) : null,
        ext(r.url, t("q.original"), " ↗"))),
    el("blockquote", { lang: r.lang || null, text: "“" + q.text + "”" }));
}

// ── the article ────────────────────────────────────────────────────────────────

function dosHead(st, r) {
  const refs = st.refs || [];
  const countries = new Set(refs.map((x) => x.country).filter(Boolean)).size;
  const rivals = refs.filter((x) => x.rival).length;
  const origin = st.origin && st.origin.country;
  const meta = [origin ? t("story.origin", { c: country(origin) }) : "",
    refs.length ? (countries > 1 ? t("art.across", { n: refs.length, c: countries }) : t(refs.length === 1 ? "story.source1" : "story.sources", { n: refs.length })) : ""].filter(Boolean).join(" · ");
  const status = el("span", { class: "note", "aria-live": "polite" });
  const acts = el("div", { class: "art-acts" }, status,
    actMenu(ico("download"), t("art.export"), exportItems(st, status)),
    actMenu(ico("ext"), t("art.share"), shareItems(st, status)));
  return el("header", { class: "art-head" }, acts,
    el("div", { class: "art-kick" },
      el("span", { class: "art-topic", text: [t("topic." + (st.topic || "world")), refs.length > 1 ? t("art.checked") : ""].filter(Boolean).join(" · ") }),
      meta ? el("span", { class: "art-meta", text: meta }) : null,
      rivals ? el("span", { class: "rd", text: t("story.rivalSources", { n: rivals }) }) : null,
      r.kind === "discussed" ? el("span", { class: "art-meta", text: t("story.discussed") }) : null),
    st.built ? el("time", { class: "art-date", dateTime: new Date(st.built * 1000).toISOString(), text: date(st.built) }) : null,
    el("h1", { "data-anchor": null, text: st.title }),
    st.dek ? el("p", { class: "dek", "data-anchor": "dek" }, st.dek) : null);
}

// Minutes to read a text at 200 words a minute; Chinese and Japanese characters count as
// half a word each, as on the server (synth.rs).
function readMinutes(text) {
  const cjk = (text.match(/[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]/gu) || []).length;
  const words = text.split(/\s+/).filter((w) => /[\p{L}\p{N}]/u.test(w)).length;
  return Math.max(1, Math.ceil((words + cjk / 2) / 200));
}
// How many of the sources' articles were read, in words; "" for a story built before
// that was noted.
function readOf(st) {
  const refs = st.refs || [];
  if (!refs.some((r) => typeof r.read === "boolean")) return "";
  const r = refs.filter((x) => x.read).length;
  return r ? t("art.readOf", { r, n: refs.length }) : t("art.readNone");
}

const ADDING = "adding";
function addingOn() { try { return localStorage.getItem(ADDING) === "1"; } catch (_) { return false; } }

// The one line between the summary and the article: how long it takes, what it rests on,
// and the switch for the buttons that add to a paragraph, which stay out of a reader's way.
function readLine(st) {
  const text = ((st.narrative || []).some((x) => x && x.text) ? st.narrative : st.happened || []).map((x) => (x && x.text) || "").join(" ");
  const label = () => t(addingOn() ? "art.addOff" : "art.addOn");
  const btn = el("button", { type: "button", class: "lnk", "aria-pressed": String(addingOn()), text: label(), onclick: () => {
    try { localStorage.setItem(ADDING, addingOn() ? "0" : "1"); } catch (_) {}
    btn.textContent = label();
    btn.setAttribute("aria-pressed", String(addingOn()));
    const s = $("story");
    if (s) s.classList.toggle("adding", addingOn());
  } });
  return el("div", { class: "read-line" },
    text.trim() ? el("span", { text: t("art.minutes", { n: readMinutes(text) }) }) : null,
    readOf(st) ? el("span", { text: readOf(st) }) : null,
    el("span", { class: "dos-gap" }), btn);
}

// The line under the article: sources, complexity, notes in the margin, the log.
function dosBar(st) {
  const refs = st.refs || [];
  const rivals = refs.filter((x) => x.rival).length;
  const c = st.complexity;
  const notes = el("button", { type: "button", class: "lnk ok", id: "dosNotes", onclick: () => showNotes(null) });
  const log = el("button", { type: "button", class: "pill", id: "dosLog", onclick: () => railTab("log", true) }, ico("history"), el("span", { text: t("rail.logN", { n: 0 }) }));
  const bar = el("div", { class: "dos-bar" },
    el("span", { text: t("dos.sources", { n: refs.length, r: rivals }) }),
    c && typeof c.score === "number" ? el("span", { class: "note", text: t("dos.complexity", { n: c.score }) }) : null,
    notes, el("span", { class: "dos-gap" }),
    log);
  drawBarCounts();
  return bar;
}

// The whole article as one Markdown file, as the page shows it (accepted edits in
// place), with readers' notes and the numbered sources its [n] marks point to.
function storyMarkdown(st) {
  const refs = st.refs || [];
  const cite = (ns) => (ns || []).filter((n) => refs[n - 1]).map((n) => "[" + n + "]").join("");
  const line = (x, text) => [String(text || "").trim(), cite(x && x.refs)].filter(Boolean).join(" ");
  const quotes = (qs) => (qs || []).filter((q) => q && q.text).map((q) => "> " + q.text.trim() + (q.gloss ? " (" + q.gloss.trim() + ")" : "") + (refs[q.ref - 1] ? " [" + q.ref + "]" : ""));
  const url = location.origin + "/story/" + encodeURIComponent(st.id || "");
  const out = ["# " + (st.title || ""), ""];
  if (st.dek) out.push("*" + st.dek.trim() + "*", "");
  out.push(t("exp.from", { date: st.built ? date(st.built) : "", url }), "");
  const section = (title, lines) => { const xs = lines.filter((l) => l !== null && l !== undefined && l !== ""); if (xs.length) out.push("## " + title, "", ...xs, ""); };
  const narr = (st.narrative || []).filter((x) => x && x.text);
  if (narr.length) {
    section(t("story.happened"), narr.flatMap((x) => [x.heading ? "### " + x.heading.trim() : null, line(x, x.text), ...quotes(x.quotes)]));
  } else {
    section(t("story.happened"), (st.happened || []).filter((x) => x && x.text).flatMap((x) => ["- " + line(x, x.text), ...quotes(x.quotes).map((q) => "  " + q)]));
  }
  if (st.question) {
    const arg = (a) => ["- " + line(a, a.text) + (a.by ? " (" + a.by + ")" : ""),
      a.rebuttal && a.rebuttal.text ? "  - " + t("exp.reply") + ": " + line(a.rebuttal, a.rebuttal.text) + (a.rebuttal.by ? " (" + a.rebuttal.by + ")" : "") : ""];
    out.push("## " + st.question.trim(), "");
    section(t("story.for"), (st.caseFor || []).flatMap(arg));
    section(t("story.against"), (st.caseAgainst || []).flatMap(arg));
  }
  section(t("story.confirmed"), (st.confirmed || []).map((x) => "- " + line(x, x.text)));
  section(t("story.disputed"), (st.disputed || []).filter((x) => x && x.text).map((x) => "- " + line({ refs: [...new Set((x.claims || []).flatMap((c) => c.refs || []))] }, x.text)));
  section(t("story.blind"), (st.blindSpots || []).filter((x) => x && x.omits).map((x) => "- " + (x.side ? "**" + x.side + "**: " : "") + line(x, x.omits)));
  section(t("story.cross"), [st.crossVerdict ? st.crossVerdict.trim() : "", ...(st.crossCheck || []).filter((x) => x && x.says).map((x) => "- " + x.says.trim() + (refs[x.ref - 1] ? " [" + x.ref + "]" : ""))]);
  const notes = [...(st.additions || []), ...(S.notes || []).filter((a) => a.kind !== "edit" && !(st.additions || []).some((b) => b.id === a.id))];
  if (notes.length) {
    out.push("## " + t("exp.notes"), "");
    const kindName = (k) => k === "challenge" ? t("kind.challenge") : k === "evidence" ? t("ct.kind.evidence").split(":")[0] : t("an.kind." + (AN_KINDS.includes(k) ? k : "analysis"));
    for (const a of notes) {
      out.push("### " + String(a.title || kindName(a.kind)).trim(), "");
      const by = [kindName(a.kind), a.agent ? t("an.byAgent", { name: a.author }) : a.author ? "@" + a.author : "", a.model || "", a.created ? date(a.created) : ""].filter(Boolean).join(" · ");
      if (by) out.push("*" + by + "*", "");
      out.push(String(a.body || a.distilled || "").trim(), "");
      for (const l of a.links || []) if (l && l.url) out.push("- [" + (l.title || l.url) + "](" + l.url + ")");
      if ((a.links || []).length) out.push("");
    }
  }
  if (refs.length) {
    out.push("## " + t("story.sourcesTitle"), "");
    for (const [i, r] of refs.entries()) {
      const meta = [r.outlet || r.site, r.country ? country(r.country) : "", r.lang ? r.lang.toUpperCase() : ""].filter(Boolean).join(", ");
      const title = String(r.titleEn || r.title || r.url || "").replace(/[\[\]]/g, "").trim();
      out.push((i + 1) + ". " + (r.url ? "[" + title + "](" + r.url + ")" : title) + (meta ? " (" + meta + ")" : ""));
    }
    out.push("");
  }
  return out.join("\n").replace(/\n{3,}/g, "\n\n").trim() + "\n";
}

// The phone's or the browser's share sheet where there is one; otherwise the link is copied.
// A small menu under an action button (Export, Share): a <details>, so it opens
// and closes with the keyboard too, and closes after a pick.
function actMenu(icon, label, items) {
  const box = el("details", { class: "act-menu" },
    el("summary", { class: "ghost" }, icon, el("span", { text: label })),
    el("div", { class: "act-list", role: "menu" }, ...items.filter(Boolean).map(([text, fn, note]) =>
      el("button", { type: "button", role: "menuitem", class: "mini", title: note || null, onclick: () => { box.open = false; fn(); } }, text))));
  return box;
}

// The text a share carries: the headline, its one-line summary and the link.
function shareText(st) {
  return [mdPlain(st.title || ""), mdPlain(st.dek || ""), storyLink(st.id || "")].filter(Boolean).join("\n\n");
}

// Sharing happens only in the reader's own browser and accounts, when they pick one:
// the device's share sheet (where Signal, Instagram and Matrix apps appear on a
// phone), X and Facebook's own share pages, or the text copied for apps with no
// share page (Matrix, Signal, Instagram on a computer). The site posts nothing.
function shareItems(st, status) {
  const url = storyLink(st.id || "");
  const title = mdPlain(st.title || "");
  const open = (u) => window.open(u, "_blank", "noopener,noreferrer");
  const copied = (app) => () => copy(shareText(st), status, t("share.copiedFor", { app }));
  return [
    navigator.share ? [t("share.device"), () => shareStory(st, status), t("share.deviceNote")] : null,
    ["X (Twitter)", () => open("https://x.com/intent/post?text=" + encodeURIComponent(title) + "&url=" + encodeURIComponent(url))],
    ["Facebook", () => open("https://www.facebook.com/sharer/sharer.php?u=" + encodeURIComponent(url))],
    ["Matrix", copied("Matrix"), t("share.pasteNote")],
    ["Signal", copied("Signal"), t("share.pasteNote")],
    ["Instagram", copied("Instagram"), t("share.instaNote")],
    [t("share.copyLink"), () => copy(url, status, t("art.linkCopied"))],
  ];
}

// The whole article as a file: Markdown, HTML, or Markdown to import into Notion
// (Notion's Import reads both; no Notion sign-in or key is needed).
function exportItems(st, status) {
  return [
    [t("exp.md"), () => exportMarkdown(st)],
    [t("exp.html"), () => exportHtml(st)],
    [t("exp.notion"), () => { exportMarkdown(st); status.textContent = t("exp.notionHow"); }, t("exp.notionHow")],
  ];
}

function exportHtml(st) {
  const body = el("article", {}, ...md(storyMarkdown(st)));
  const esc = (x) => String(x).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const html = "<!doctype html>\n<html lang=\"" + esc(S.lang || "en") + "\"><head><meta charset=\"utf-8\"><title>" + esc(mdPlain(st.title || "Agent News")) +
    "</title><meta name=\"viewport\" content=\"width=device-width\"><style>body{max-width:44rem;margin:2rem auto;padding:0 1rem;font:17px/1.6 Georgia,serif}</style></head><body>" +
    body.outerHTML + "</body></html>\n";
  const blob = new Blob([html], { type: "text/html;charset=utf-8" });
  const a = el("a", { href: URL.createObjectURL(blob), download: (st.id || "story") + ".html", hidden: true });
  document.body.append(a);
  a.click();
  setTimeout(() => { URL.revokeObjectURL(a.href); a.remove(); }, 1000);
}

async function shareStory(st, status) {
  const url = storyLink(st.id || "");
  if (navigator.share) {
    try { await navigator.share({ title: st.title || "", text: st.dek || "", url }); return; } catch (e) { if (e && e.name === "AbortError") return; }
  }
  copy(url, status, t("art.linkCopied"));
}

function exportMarkdown(st) {
  const blob = new Blob([storyMarkdown(st)], { type: "text/markdown;charset=utf-8" });
  const a = el("a", { href: URL.createObjectURL(blob), download: (st.id || "story") + ".md", hidden: true });
  document.body.append(a);
  a.click();
  setTimeout(() => { URL.revokeObjectURL(a.href); a.remove(); }, 1000);
}
function drawBarCounts() {
  const n = $("dosNotes"), l = $("dosLog");
  const notes = (S.notes || []).filter((a) => a.kind !== "edit" && !inText(a));
  if (n) n.textContent = notes.length ? t(notes.length === 1 ? "dos.notes1" : "dos.notes", { n: notes.length }) : t("dos.noNotes");
  if (l) l.lastChild.textContent = t("rail.logN", { n: (S.storyLog || []).length });
}

// What happened, as prose: a few points to a paragraph, the first with a drop cap;
// under each paragraph, its readers' notes and a source's own words.
function leadBlock(st) {
  const narr = (st.narrative || []).map((x, i) => ({ x, i })).filter((o) => o.x && o.x.text);
  if (narr.length) {
    return el("section", { class: "art-lead", "aria-label": t("story.happened") },
      narr.map(({ x, i }, n) => el("div", { class: "para" },
        x.heading ? el("h3", { class: "nar-h", text: x.heading }) : null,
        el("p", { class: n === 0 ? "drop" : null },
          el("span", { class: "blk", "data-anchor": "narrative." + i }, hl(x, x.text)), editedMark(x.edited), " ", refChips(st, x.refs)),
        blockChips(["narrative." + i]))));
  }
  const xs = (st.happened || []).map((x, i) => ({ x, i })).filter((o) => o.x && o.x.text);
  if (!xs.length) return null;
  const paras = [];
  for (let i = 0; i < xs.length; i += 3) paras.push(xs.slice(i, i + 3));
  return el("section", { class: "art-lead", "aria-label": t("story.happened") },
    paras.map((group, n) => el("div", { class: "para" },
      el("p", { class: n === 0 ? "drop" : null }, group.map(({ x, i }, k) => [k ? " " : "",
        el("span", { class: "blk", "data-anchor": "happened." + i }, hl(x, x.text)), editedMark(x.edited), " ", refChips(st, x.refs)])),
      blockChips(group.map((o) => "happened." + o.i)))));
}

// The central question, and the case for and against it, as cards.
function questionBlock(st) {
  if (!st.question || !(st.caseFor || []).length || !(st.caseAgainst || []).length) return null;
  const head = (cls, title, list) => {
    const a = list[0] || {};
    const w = weightOf(a), c = catName(a);
    return el("div", { class: "aq-h " + cls }, el("span", { class: "aq-t", text: title }),
      w || c ? el("span", { class: "aq-l", text: [weightName(a), c].filter(Boolean).join(" · ") }) : null);
  };
  const card = (a, anchor) => el("div", { class: "aq-card" },
    el("div", { class: "tags" }, pills(a)),
    el("p", { class: "arg", "data-anchor": anchor }, hl(a, a.text), editedMark(a.edited)),
    a.rebuttal && a.rebuttal.text ? el("div", { class: "aq-reb" }, el("b", { class: "reply-l", text: t("story.reply") }), " ",
      el("span", { "data-anchor": anchor + ".rebuttal" }, hl(a.rebuttal, a.rebuttal.text)), editedMark(a.rebuttal.edited), " ", refChips(st, a.rebuttal.refs)) : null,
    blockChips([anchor, anchor + ".rebuttal"], true),
    el("div", { class: "aq-foot" },
      el("span", { class: "note" }, a.by ? a.by + " " : "", refChips(st, a.refs)),
      el("span", { class: "aq-acts" },
        el("button", { type: "button", class: "lnk", text: t("aq.counter"), onclick: () => contribute("challenge", [anchor]) }),
        el("button", { type: "button", class: "lnk", text: t("aq.source"), onclick: () => contribute("evidence", [anchor]) }),
        el("button", { type: "button", class: "lnk", "aria-label": t("blk.editL", { what: anchorLabel(anchor) }), onclick: () => contribute("edit", [anchor]) }, ico("edit")))));
  const side = (cls, title, list, key) => el("div", { class: "aq-side " + cls }, head(cls, title, list),
    list.map((a, i) => card(a, key + "." + i)));
  return el("section", { class: "art-q" },
    el("p", { class: "art-eyebrow", text: t("art.question") }),
    el("h2", { "data-anchor": "question", text: st.question }),
    el("div", { class: "aq-cols" }, side("a", t("story.for"), st.caseFor, "caseFor"), side("b", t("story.against"), st.caseAgainst, "caseAgainst")),
    scaleBlock(st));
}

// The evidence scale (scale.rs): readers say how likely a yes was to them before
// they read, and see where the arguments leave them, for each choice of whom they
// trust. A step doubles the odds, or halves them.
function scaleMove(before, steps) {
  const odds = before / (100 - before) * 2 ** steps;
  return Math.min(95, Math.max(5, Math.round(100 * odds / (1 + odds) / 5) * 5));
}
function scaleSize(steps) { return t(steps >= 2 ? "sc.big" : steps >= 1 ? "sc.step" : steps > 0 ? "sc.half" : "sc.none"); }

function scaleBlock(st) {
  const sc = st.scale;
  if (!sc || !(sc.steps || []).length) return null;
  const readers = ["both", "caseFor", "caseAgainst"].map((key) => {
    const dot = el("i", { class: "sc-dot" }), was = el("i", { class: "sc-was" }), path = el("i", { class: "sc-path" });
    const out = el("b", { class: "sc-n" });
    return { key, dot, was, path, out, row: el("div", { class: "sc-row" },
      el("span", { class: "sc-who", text: t("sc." + key) }), el("span", { class: "sc-track", "aria-hidden": "true" }, path, was, dot), out) };
  });
  const said = el("output", { class: "sc-said", for: "scBefore" });
  const input = el("input", { type: "range", id: "scBefore", min: "5", max: "95", step: "5", value: String(S.scBefore || 50) });
  const draw = () => {
    const before = Number(input.value);
    S.scBefore = before;
    said.textContent = t("sc.pct", { n: before });
    input.setAttribute("aria-valuetext", said.textContent);
    for (const r of readers) {
      const after = scaleMove(before, Number(sc[r.key]) || 0);
      r.out.textContent = t("sc.about", { n: after });
      r.was.style.left = before + "%";
      r.dot.style.left = after + "%";
      r.path.style.left = Math.min(before, after) + "%";
      r.path.style.width = Math.abs(after - before) + "%";
    }
  };
  input.addEventListener("input", draw);
  draw();
  const arg = (s) => {
    const [key, i] = s.anchor.split("."), a = (st[key] || [])[i] || {};
    return el("li", {}, el("b", { class: s.toward === "yes" ? "sc-yes" : "sc-no", text: scaleSize(s.both) + (s.both > 0 ? " " + t("sc.to." + s.toward) : "") }),
      el("span", { text: a.text || "" }), el("span", { class: "note", text: (s.why || []).map((w) => t("sc.why." + w)).join(" ") }));
  };
  return el("section", { class: "sc", "aria-labelledby": "scTitle" },
    el("h3", { id: "scTitle", text: t("sc.title") }),
    el("label", { class: "sc-ask", for: "scBefore" }, el("span", { text: t("sc.ask") }), said),
    input,
    el("div", { class: "sc-ends", "aria-hidden": "true" }, el("span", { text: t("sc.no") }), el("span", { text: t("sc.yes") })),
    el("p", { class: "sc-now", text: t("sc.now") }),
    el("div", { class: "sc-rows" }, readers.map((r) => r.row)),
    el("p", { class: "note", text: t("sc.note") }),
    el("details", {}, el("summary", { text: t("sc.how") }), el("p", { class: "note", text: t("sc.rule") }), el("ul", { class: "sc-args" }, sc.steps.map(arg))));
}

// What the record establishes: one row for each confirmed fact and disputed claim.
function recordBlock(st) {
  const rows = [];
  (st.confirmed || []).forEach((x, i) => { if (x && x.text) rows.push({ x, anchor: "confirmed." + i, w: weightOf(x), refs: x.refs,
    assess: voicesText(x) || ((x.refs || []).length > 1 ? t("art.confirmedBy", { n: x.refs.length }) : "") }); });
  (st.disputed || []).forEach((d, i) => {
    if (!d || !d.text) return;
    const refs = [...new Set((d.claims || []).flatMap((c) => c.refs || []))];
    const by = (d.claims || []).map((c) => c.by).filter(Boolean);
    rows.push({ x: d, anchor: "disputed." + i, refs, disputed: true, assess: t("art.disputedBy", { who: by.join(", ") || "?" }) });
  });
  if (!rows.length) return null;
  return el("section", { class: "art-sec" },
    el("h2", { text: t("art.record") }),
    el("div", { class: "tbl-wrap" }, el("table", { class: "art-tbl rec" },
      el("thead", {}, el("tr", {}, [t("art.claim"), t("art.evidence"), t("art.sources")].map((h) => el("th", { scope: "col", text: h })))),
      el("tbody", {}, rows.map((row) => el("tr", { class: row.disputed ? "disp" : null },
        el("td", { class: "c-claim" }, el("span", { "data-anchor": row.anchor }, hl(row.x, row.x.text)), editedMark(row.x.edited),
          row.assess ? el("div", { class: "note", text: row.assess }) : null),
        el("td", {}, row.disputed ? el("span", { class: "wpill disp", text: t("story.disputed") }) : weightPill(row.x)),
        el("td", { class: "c-src" }, refChips(st, row.refs))))))));
}

// A deep check: the story's checkable claims, quotes, named people and
// organisations, photos and videos are not listed on the page; the reader's
// assistant weighs them (website_deep_check) and says, claim by claim, whether
// what the story says is likely.
// The article in four tabs, as the design has them: the research (what happened),
// the central question, the record, and the deep check with the signals, sources
// and method folded under it. A tab with nothing in it is left out.
function artTabs(id, st, r, same) {
  const lead = compact(() => leadBlock(st));
  const orig = st.rewrite && lead
    ? el("details", { class: "art-more rw-orig" },
        el("summary", {}, el("span", { text: t("rw.full") }), el("span", { class: "note", text: t("rw.fullNote") })),
        lead)
    : lead;
  const panes = [
    ["research", "art.tabResearch", "research", [st.rewrite ? compact(() => rewriteBlock(id, st)) : null, orig, compact(() => likelyBlock(id, st)), researchArticle(st)]],
    ["question", "art.tabQuestion", "chat", [compact(() => questionBlock(st))]],
    ["record", "art.tabRecord", "check", [compact(() => recordBlock(st))]],
    ["check", "art.tabCheck", "search", [deepCheckBlock(id, st),
      el("details", { class: "art-more" }, el("summary", {}, el("span", { text: t("art.more") }), el("span", { class: "note", text: t("art.moreNote") })),
        compact(() => divergeBlock(st)), compact(() => unsettledBlock(st)), sourcesBlock(st), checkedBlock(id, st, r))]],
  ].map(([name, key, icon, parts]) => ({ name, key, icon, parts: parts.filter(Boolean) })).filter((p) => p.parts.length);
  const research = panes.find((p) => p.name === "research");
  if (research) research.parts.push(exploreBlock(st, panes.map((p) => p.name)));
  if (!same || !panes.some((p) => p.name === S.artTab)) S.artTab = panes[0] ? panes[0].name : "research";
  const n = (st.refs || []).length;
  return el("div", { class: "art-tabbed" },
    el("div", { class: "art-tabs", role: "tablist", "aria-label": t("art.tabs") }, panes.map((p) => el("button", { type: "button", role: "tab", class: "art-tab",
      "data-pane": p.name, id: "artTab-" + p.name, "aria-controls": "artPane-" + p.name, "aria-selected": String(p.name === S.artTab), onclick: () => artTab(p.name, true) },
      ico(p.icon), el("span", { text: t(p.key) }), p.name === "check" && n ? el("span", { class: "art-tab-n", text: String(n) }) : null))),
    panes.map((p) => el("div", { class: "art-pane", role: "tabpanel", id: "artPane-" + p.name, "data-pane": p.name, "aria-labelledby": "artTab-" + p.name, hidden: p.name !== S.artTab }, p.parts)));
}

function artTab(name, scroll) {
  S.artTab = name;
  for (const b of document.querySelectorAll(".art-tab")) b.setAttribute("aria-selected", String(b.dataset.pane === name));
  for (const p of document.querySelectorAll(".art-pane")) p.hidden = p.dataset.pane !== name;
  const tabs = document.querySelector(".art-tabs");
  if (scroll && tabs && tabs.getBoundingClientRect().top < 0) tabs.scrollIntoView({ block: "start", behavior: "smooth" });
}

// Show the tab that holds a node (a word the reader looked up, a block a note is about).
function revealInTabs(node) {
  const pane = node && node.closest && node.closest(".art-pane");
  if (pane && pane.hidden) artTab(pane.dataset.pane);
}

// The deep research, written out as an article from what the desk measured: who
// tells the story and from where, how it is told (tone, emotion, appeal), the words
// used (devices, hedges, the sources' style, recurring words), and what it comes
// down to. Every figure comes from the story's own data; nothing is made up here.
const STOP = new Set("the a an and or of to in on for with by from at as is are was were be been it its this that these those than then over into about after before says said say new not no but how what why who will would can could has have had more most your their his her they them our out up off just also amid via per vs der die das und den dem des ein eine ist im mit von zu auf für nicht sich les des une est dans pour par sur que qui pas plus el los las del una que por con para".split(" "));
function researchArticle(st) {
  const refs = st.refs || [];
  if (!refs.length) return null;
  const sg = st.signals || {};
  const lang = sg.language || {};
  const list = (xs) => { const ys = xs.filter(Boolean); return ys.length <= 1 ? ys.join("") : ys.slice(0, -1).join(", ") + " " + t("rs.and") + " " + ys[ys.length - 1]; };
  const count = (xs) => { const m = new Map(); for (const x of xs) if (x) m.set(x, (m.get(x) || 0) + 1); return [...m].sort((a, b) => b[1] - a[1]); };
  const langName = (code) => { try { return new Intl.DisplayNames([S.lang], { type: "language" }).of(code) || code; } catch (_) { return code; } };
  const sec = (title, ...paras) => { const ps = paras.flat().filter(Boolean); return ps.length ? el("section", { class: "rs-sec" }, el("h3", { text: title }), ps.map((p) => typeof p === "string" ? el("p", { text: p }) : p)) : null; };

  // Who tells it.
  const countries = count(refs.map((r) => r.country));
  const social = refs.filter((r) => r.type === "social").length;
  const origin = refs.find((r) => r.origin && r.country) || refs.find((r) => r.origin);
  const rivals = refs.filter((r) => r.rival);
  const langs = count(refs.map((r) => r.lang));
  const who = [t("rs.who", { n: refs.length, c: countries.length || 1, news: refs.length - social, social }),
    origin && st.origin && st.origin.country ? t("rs.origin", { country: country(st.origin.country), outlet: origin.outlet || origin.site || "" }) : "",
    rivals.length ? t("rs.rivals", { r: rivals.length, list: list(count(rivals.map((r) => r.country)).map(([c]) => country(c))) }) : t("rs.noRivals"),
    langs.length > 1 ? t("rs.langs", { n: langs.length, list: list(langs.slice(0, 5).map(([l]) => langName(l))) }) : ""].filter(Boolean).join(" ");

  // How it is told.
  const tones = refs.map((r) => r.tone).filter((v) => TONES.includes(v));
  const neg = tones.filter((v) => v < 0).length, pos = tones.filter((v) => v > 0).length;
  const home = meanTone(refs.filter((r) => st.origin && r.country === st.origin.country).map((r) => r.tone).filter((v) => TONES.includes(v)));
  const rival = meanTone(rivals.map((r) => r.tone).filter((v) => TONES.includes(v)));
  const fr = st.framing || [];
  const emos = count(fr.map((f) => f.emotion)).slice(0, 3).map(([e]) => hasKey("emo." + e) ? t("emo." + e).toLowerCase() : e);
  const emo = fr.filter((f) => f.appeal === "emotion").length, reason = fr.filter((f) => f.appeal === "reason").length;
  const told = [tones.length ? t("rs.tone", { n: tones.length, neg, neu: tones.length - neg - pos, pos }) : "",
    home && rival ? t("rs.homeRival", { home: home.label.toLowerCase(), rival: rival.label.toLowerCase() }) : "",
    emos.length ? t("rs.emotions", { list: list(emos) }) : "",
    fr.length ? t("rs.appeal", { e: emo, n: fr.length, r: reason }) : ""].filter(Boolean).join(" ");

  // The words used.
  const pts = labelledPoints(st);
  const devices = count(pts.map((x) => deviceOf(x))).slice(0, 4).map(([d, n]) => tacticName(d) + " (" + n + ")");
  const hedges = [...new Set((sg.claims || []).flatMap((c) => c.markers || []))].slice(0, 4).map((m) => "“" + m + "”");
  const read = (lang.sources || []).filter((x) => x.words > 0);
  const avg = (k) => read.length ? read.reduce((a, x) => a + (Number(x[k]) || 0), 0) / read.length : 0;
  const words = count(refs.flatMap((r) => String(r.titleEn || (r.lang === "en" || !r.lang ? r.title : "") || "").toLowerCase().replace(/\[[^\]]*\]\([^)]*\)/g, " ").match(/\p{L}{4,}/gu) || []).filter((w) => !STOP.has(w)))
    .filter(([, n]) => n > 1).slice(0, 6).map(([w, n]) => w + " (" + n + ")");
  const said = [devices.length ? t("rs.devices", { list: list(devices) }) : t("rs.noDevices"),
    hedges.length ? t("rs.hedges", { list: list(hedges) }) : "",
    read.length ? t("rs.textStats", { n: read.length, w: Math.round(avg("words")), s: avg("avgSentence").toFixed(1), ttr: avg("ttr").toFixed(2) }) : "",
    lang.style ? lang.style.trim() : "",
    words.length ? t("rs.topWords", { list: list(words) }) : ""].filter(Boolean).join(" ");

  // What it comes down to.
  const voices = (st.perspectives || []).filter((p) => p && p.who && p.view).slice(0, 3).map((p) => p.who + ": " + p.view);
  const ents = (lang.entities || []).slice(0, 5).map((e) => e.name + (e.wikidata && e.wikidata.description ? " (" + e.wikidata.description + ")" : ""));
  const down = [sg.centralClaim ? t("rs.central", { claim: sg.centralClaim }) : "",
    voices.length ? t("rs.voices", { list: voices.join("; ") }) : "",
    ents.length ? t("rs.entities", { list: list(ents) }) : ""].filter(Boolean).join(" ");
  const holds = [st.crossVerdict || "", (st.blindSpots || []).length ? t("rs.blind", { list: list(st.blindSpots.filter((b) => b && b.omits).map((b) => (b.side ? b.side + ": " : "") + b.omits)) }) : ""].filter(Boolean).join(" ");

  const stat = (v, k) => el("div", { class: "rs-k" }, el("b", { text: String(v) }), el("span", { class: "note", text: t(k) }));
  const all = meanTone(tones);
  return el("section", { class: "art-sec rs", "aria-label": t("rs.eyebrow") },
    el("p", { class: "art-eyebrow", text: t("rs.eyebrow") }),
    el("div", { class: "rs-stats" }, stat(refs.length, "rs.k.sources"), stat(countries.length || 1, "rs.k.countries"), stat(rivals.length, "rs.k.rival"),
      all ? stat(all.label, "rs.k.tone") : null),
    toneBar(tones, t("rs.k.toneBar")),
    sec(t("rs.whoTitle"), who), sec(t("rs.toneTitle"), told), sec(t("rs.wordsTitle"), said), sec(t("rs.aboutTitle"), down, holds));
}
function hasKey(k) { return !!(S.en && S.en[k]); }

// Under the research: the way to the other tabs.
function exploreBlock(st, names) {
  const go = (name, key, icon, v) => names.includes(name) ? el("button", { type: "button", class: "pill", onclick: () => artTab(name, true) }, ico(icon), el("span", { text: t(key, v) + " →" })) : null;
  const links = [go("question", "art.exQuestion", "chat"), go("record", "art.exRecord", "check"), go("check", "art.exCheck", "search", { n: (st.refs || []).length })].filter(Boolean);
  return links.length ? el("section", { class: "art-explore" }, el("p", { class: "art-eyebrow", text: t("art.explore") }), el("div", { class: "row" }, links)) : null;
}

function deepCheckBlock(id, st) {
  const sg = st.signals || {};
  const media = sg.media || {};
  const n = { claims: (sg.claims || []).length, quotes: ((sg.language || {}).quotes || []).length,
    media: (media.images || []).length + (media.videos || []).length };
  return el("section", { class: "art-sec deep" },
    el("p", { class: "art-eyebrow", text: t("deep.eyebrow") }),
    el("h2", { text: t("deep.title") }),
    el("p", { class: "note", text: t("deep.intro", n) }),
    el("div", { class: "row" }, el("button", { type: "button", class: "go", "data-icon": "research", text: t("deep.run"),
      onclick: () => askAssistant(t("deep.prompt", { title: st.title || "", id })) })));
}

// ── the rail: readers' notes, the way to add one, and the log of changes ──────

function railTab(name, focus) {
  S.railTab = name;
  const r = $("rail");
  if (!r) return;
  for (const b of r.querySelectorAll(".rail-tab")) b.setAttribute("aria-selected", String(b.dataset.tab === name));
  for (const p of r.querySelectorAll(".rail-pane")) p.hidden = p.dataset.tab !== name;
  // On a phone the rail is a tab of its own, beside the article.
  const dos = document.querySelector(".dos");
  if (dos && window.matchMedia("(max-width:900px)").matches) dosPane("notes");
  if (focus) r.scrollIntoView({ block: "start", behavior: "smooth" });
}
function dosPane(name) {
  const dos = document.querySelector(".dos");
  if (!dos) return;
  dos.dataset.pane = name;
  for (const b of document.querySelectorAll(".dos-tab")) b.setAttribute("aria-selected", String(b.dataset.pane === name));
  if (name !== "article") {
    S.railTab = S.railTab === "log" ? "log" : "notes";
    const r = $("rail");
    if (r) {
      for (const b of r.querySelectorAll(".rail-tab")) b.setAttribute("aria-selected", String(b.dataset.tab === S.railTab));
      for (const p of r.querySelectorAll(".rail-pane")) p.hidden = p.dataset.tab !== S.railTab;
    }
  }
}

function showNotes(anchors) {
  railTab("notes", false);
  const r = $("rail");
  const card = anchors ? [...document.querySelectorAll(".note-card")].find((c) => anchors.includes(c.dataset.anchor)) : null;
  (card || r) && (card || r).scrollIntoView({ block: card ? "center" : "start", behavior: "smooth" });
  if (card) { card.classList.remove("flash"); void card.offsetWidth; card.classList.add("flash"); }
}

function dosTabs() {
  const tab = (pane, key, icon) => el("button", { type: "button", role: "tab", class: "dos-tab", "data-pane": pane, "aria-selected": String(pane === "article"),
    onclick: () => dosPane(pane) }, ico(icon), el("span", { class: pane === "notes" ? "dos-tab-n" : null, text: t(key, { n: (S.notes || []).filter((a) => !inText(a)).length }) }));
  return el("div", { class: "dos-tabs", role: "tablist" }, tab("article", "dos.tabArticle", "info"), tab("notes", "dos.tabDebate", "chat"));
}

function rail(id, st, archived) {
  const tab = (name, key) => el("button", { type: "button", role: "tab", class: "rail-tab", "data-tab": name, "aria-selected": String(name === "notes"),
    onclick: () => railTab(name) }, el("span", { text: t(key, { n: 0 }) }));
  const notes = el("div", { class: "rail-pane", "data-tab": "notes", role: "tabpanel" },
    el("p", { class: "note rail-intro", text: t("rail.intro") }),
    el("div", { id: "railNotes" }, el("p", { class: "note", text: t("loading") })));
  const log = el("div", { class: "rail-pane", "data-tab": "log", role: "tabpanel", hidden: true },
    el("p", { class: "note rail-intro", text: t("rail.logIntro") }), el("div", { id: "railLog" }),
    el("p", { class: "rail-more" }, nav("/story/" + encodeURIComponent(id) + "/history", t("rail.history")), " · ", nav("/agent-log?story=" + encodeURIComponent(id), t("run.onStory")), " · ", nav("/agent-log", t("rail.siteLog"))));
  return el("aside", { class: "rail", id: "rail", "aria-label": t("rail.title") },
    el("div", { class: "rail-head" }, ico("shield"), el("h2", { text: t("rail.title") }), el("span", { class: "note", text: t("rail.byReaders") })),
    el("div", { class: "rail-tabs", role: "tablist" }, tab("notes", "rail.notesN"), tab("log", "rail.log")),
    notes, log);
}

// Load the story's notes and changes, then fill the rail, the chips and the counts.
async function loadNotes(id, st) {
  const [notes, log] = await Promise.all([
    storyAnalyses(id, true),
    api("GET", "/api/stories/" + encodeURIComponent(id) + "/revisions").then((r) => r.changes || []).catch(() => []),
  ]);
  if (!S.current || S.current.id !== id) return;
  S.notes = notes;
  S.storyLog = log;
  drawRail(id, st);
}
function inText(a) { return !!a.incorporated && (a.kind === "edit" || !!a.mergedText); }
function drawRail(id, st) {
  const box = $("railNotes");
  if (box) {
    const order = (a) => { const n = document.querySelector('#story [data-anchor="' + CSS.escape(a.anchor || "") + '"]');
      return n ? [...document.querySelectorAll("#story [data-anchor]")].indexOf(n) : 9999; };
    // A note the agent worked into the article (or an accepted edit) is in the text
    // now: it leaves the rail, and the log keeps the record.
    const list = [...(S.notes || [])].filter((a) => !inText(a)).sort((a, b) => order(a) - order(b) || a.created - b.created);
    box.replaceChildren(...(list.length ? list.map((a) => noteCard(a, id, st)) : [el("p", { class: "note", text: t("rail.none") })]));
  }
  const log = $("railLog");
  if (log) {
    const xs = [...(S.storyLog || [])].reverse();
    log.replaceChildren(...(xs.length ? xs.map((c) => logEntry(c, true)) : [el("p", { class: "note", text: t("log.none") })]));
  }
  const r = $("rail");
  if (r) {
    const n = (S.notes || []).filter((a) => !inText(a)).length;
    const tabs = r.querySelectorAll(".rail-tab span");
    if (tabs[0]) tabs[0].textContent = t("rail.notesN", { n });
  }
  for (const s of document.querySelectorAll(".dos-tab-n")) s.textContent = t("dos.tabDebate", { n: (S.notes || []).filter((a) => !inText(a)).length });
  redrawChips();
  drawBarCounts();
}

function noteCard(a, id, st) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  const where = a.anchor ? anchorLabel(a.anchor) : "";
  const kind = a.kind === "challenge" ? "challenge" : a.kind === "edit" ? "edit" : "note";
  const by = a.agent ? t("an.byAgent", { name: a.author }) : "@" + a.author;
  const title = kind === "note" ? by + " · " + mdPlain(a.title) : (where || t("blk.whole")) + " · " + t("kind." + kind);
  // The reviewing agent's decision on the note, from the log, with its reason.
  const said = [...(S.storyLog || [])].reverse().find((c) => c.analysis === a.id && (c.kind === "merged" || c.kind === "declined"));
  const badge = kind === "edit" ? (a.incorporated ? el("span", { class: "nbadge ok", text: t("rail.applied") }) : el("span", { class: "nbadge warn", text: t(said ? "rail.notApplied" : "rail.waiting") }))
    : kind === "challenge" ? el("span", { class: "nbadge warn", text: t("rail.open") })
    : a.incorporated ? el("span", { class: "nbadge info", text: t("rail.inStory") })
    : a.distilled ? el("span", { class: "nbadge ok", text: t("rail.distilled") }) : el("span", { class: "nbadge", text: t("an.kind." + (AN_KINDS.includes(a.kind) ? a.kind : "analysis")) });
  const full = el("div", { class: "md note-full", lang: a.lang || null, hidden: !!a.distilled || kind === "edit" }, ...md(a.body));
  const gist = a.distilled ? el("p", { class: "note-gist", lang: a.lang || null, text: a.distilled }) : null;
  const verdict = said ? el("p", { class: "note-verdict " + said.kind }, el("b", { text: t("rail.agent." + said.kind) + " " }), said.detail || "")
    : !a.incorporated && a.created > Date.now() / 1000 - 900 ? el("p", { class: "note-verdict", text: t("rail.agent.reviewing") }) : null;
  const diff = kind === "edit" ? el("div", { class: "note-diff" },
    el("p", { class: "del", text: a.incorporated ? "" : blockText(a.anchor) }), el("p", { class: "ins" }, ...mdInline(a.body))) : null;
  if (diff && !diff.firstChild.textContent) diff.firstChild.remove();
  const toggle = gist ? el("button", { type: "button", class: "lnk", text: t("rail.raw"), onclick: (ev) => {
    const raw = full.hidden; full.hidden = !raw; gist.hidden = raw; ev.target.textContent = t(raw ? "rail.gist" : "rail.raw");
  } }) : null;
  const acts = [];
  if (kind === "challenge") acts.push(el("button", { type: "button", class: "lnk", text: t("rail.replySource"), onclick: () => contribute("reply", [a.anchor], "“" + mdPlain(a.title) + "”: " + clipText(a.distilled || mdPlain(a.body), 400)) }));
  if (a.yours) acts.push(el("button", { type: "button", class: "lnk", text: t("rail.refine"),
    onclick: () => { pickBlock([a.anchor], "refine"); openAssistant(t("rail.refineStarter", { id: a.id, title: mdPlain(a.title), where: where || t("blk.whole") })); } }));
  if (S.me.admin && kind === "edit") acts.push(el("button", { type: "button", class: "lnk", text: t(a.incorporated ? "rail.revert" : "rail.accept"), onclick: async (ev) => {
    if (a.incorporated && !confirm(t("rail.revertConfirm"))) return;
    ev.target.disabled = true;
    try { await api(a.incorporated ? "DELETE" : "POST", "/api/analyses/" + a.id + "/incorporate"); AN_CACHE.id = null; await storyPage(id); }
    catch (e) { status.textContent = why(e); ev.target.disabled = false; }
  } }));
  else if (S.me.admin) acts.push(incorporateButton(a, id, status));
  if (a.yours) acts.push(el("button", { type: "button", class: "lnk", text: t("cm.delete"), onclick: async () => {
    if (!confirm(t("an.confirmDelete"))) return;
    try { await api("DELETE", "/api/analyses/" + a.id); await loadNotes(id, st); } catch (e) { status.textContent = why(e); }
  } }));
  const links = (a.links || []).filter((l) => l && l.url);
  return el("article", { class: "note-card k-" + kind, id: "note-" + a.id, "data-anchor": a.anchor || "" },
    el("div", { class: "note-h" }, el("b", { text: title }), badge),
    gist, full, diff, verdict,
    links.length ? el("ol", { class: "an-links" }, links.slice(0, 6).map((l) => el("li", {}, ext(l.url, l.title || l.url)))) : null,
    el("div", { class: "note-f" }, toggle, ...acts, el("span", { class: "note-by note",
      text: [kind === "note" ? "" : by, date(a.created, true), a.model].filter(Boolean).join(" · ") }), status));
}

// One change in a story's log, or the site's: what it was, who, and when.
const LOG_KINDS = { note: "note", distilled: "distilled", proposed: "proposed", edited: "edited", reverted: "reverted", incorporated: "incorporated",
  unincorporated: "unincorporated", revised: "revised", deleted: "deleted", rewritten: "rewritten", merged: "merged", declined: "declined", skipped: "skipped", reopened: "reopened", filled: "filled", rebuilt: "rebuilt" };
function logText(c) {
  const where = c.anchor === "margin" ? t("log.margin") : anchorLabel(c.anchor);
  return t("log.t." + (LOG_KINDS[c.kind] || "note"), { by: c.by ? "@" + c.by : t("log.someone"), where, title: mdPlain(c.title || ""), detail: c.detail || "" });
}
function logBadge(kind) {
  const cls = { distilled: "ok", edited: "ok", incorporated: "ok", merged: "ok", declined: "warn", reopened: "warn", proposed: "warn", reverted: "bad", deleted: "bad", unincorporated: "bad", rewritten: "info", revised: "info" }[kind] || "info";
  return el("span", { class: "lbadge " + cls, text: t("log.k." + (LOG_KINDS[kind] || "note")) });
}
function logEntry(c, inRail) {
  const story = c.story || (S.current && S.current.id);
  return el("article", { class: "log-e" + (inRail ? " rail" : ""), id: "log-" + c.id },
    el("div", { class: "log-h" }, logBadge(c.kind),
      inRail ? null : el("b", {}, nav("/story/" + encodeURIComponent(story), c.storyTitle || story)),
      el("span", { class: "note log-at", text: [date(c.at, true), c.model].filter(Boolean).join(" · ") })),
    el("p", { text: logText(c) }),
    c.kind === "distilled" && c.detail && !inRail ? el("p", { class: "note log-gist", text: c.detail }) : null,
    (c.kind === "merged" || c.kind === "declined") && c.detail ? el("p", { class: "note log-gist", text: t("log.why", { detail: c.detail }) }) : null,
    el("div", { class: "log-f" }, nav("/story/" + encodeURIComponent(story) + "/history#rev-" + c.id, t("log.diff")),
      c.analysis && !inRail ? nav("/story/" + encodeURIComponent(story) + "#note-" + c.analysis, t("log.note")) : null));
}

// ── revision history ─────────────────────────────────────────────────────────

async function historyPage(id) {
  renderTopics("");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let r;
  try { r = await api("GET", "/api/stories/" + encodeURIComponent(id) + "/revisions"); }
  catch (e) { return setMain(el("p", { class: "empty", text: why(e) })); }
  rememberStory(id, r.title || "");
  renderNav();
  pageMeta(t("rev.title") + " · " + (r.title || ""), "");
  // A note's distillation is part of the note's revision, not one of its own.
  const changes = (r.changes || []).filter((c) => c.kind !== "distilled");
  const gist = new Map((r.changes || []).filter((c) => c.kind === "distilled").map((c) => [c.analysis, c.detail]));
  const revs = [{ v: "1.0", at: r.created, kind: "initial", title: t("rev.initial"), by: "", detail: "" },
    ...changes.map((c, i) => ({ ...c, v: "1." + (i + 1), gist: gist.get(c.analysis) || "" }))];
  const want = Number((location.hash.match(/^#rev-(\d+)$/) || [])[1]);
  let cur = revs.findIndex((x) => x.id === want);
  if (cur < 0) cur = revs.length - 1;
  let mode = "side";
  const list = el("div", { class: "rev-list" });
  const panel = el("section", { class: "rev-panel" });
  const words = (s) => (String(s || "").trim().match(/\S+/g) || []).length;
  const draw = () => {
    list.replaceChildren(el("p", { class: "eyebrow", text: t("rev.count", { n: revs.length }) }), ...[...revs].reverse().map((x) => {
      const i = revs.indexOf(x);
      return el("button", { type: "button", class: "rev-item" + (i === cur ? " on" : ""), "aria-pressed": String(i === cur), onclick: () => { cur = i; history.replaceState(null, "", x.id ? "#rev-" + x.id : location.pathname); draw(); } },
        el("span", { class: "rev-v " + (i === revs.length - 1 ? "now" : x.kind === "proposed" ? "warn" : ""), text: "v" + x.v + (i === revs.length - 1 ? " · " + t("rev.current") : x.kind === "initial" ? " · " + t("rev.initialTag") : "") }),
        el("span", { class: "rev-at note", text: date(x.at, true) }),
        el("b", { text: x.kind === "initial" ? t("rev.initialTitle", { n: r.sources || "" }).replace(/\s+$/, "") : t("log.k." + (LOG_KINDS[x.kind] || "note")) + (x.anchor && x.anchor !== "margin" ? " · " + anchorLabel(x.anchor) : "") }),
        el("span", { class: "note", text: x.kind === "initial" ? t("rev.baseline") : [x.by ? "@" + x.by : "", x.title ? mdPlain(x.title) : "", x.model].filter(Boolean).join(" · ") }));
    }));
    const x = revs[cur];
    const prev = cur > 0 ? "v" + revs[cur - 1].v : "";
    const inText = ["edited", "reverted", "rewritten", "proposed"].includes(x.kind);
    const removed = x.removed || "";
    const added = x.kind === "note" || x.kind === "revised" ? (x.gist || x.detail || x.added) : x.added || "";
    const left = el("div", { class: "rev-box del" },
      el("div", { class: "rev-box-h" }, el("span", { text: t(x.kind === "proposed" ? "rev.current" : "rev.removed") + (prev ? " (" + prev + ")" : "") }), el("span", { class: "note", text: t("rev.words", { n: words(removed) }) })),
      removed ? el("p", { class: x.kind === "proposed" ? null : "strike", text: removed }) : el("p", { class: "note", text: inText ? t("rev.nothingRemoved") : t("rev.textSame") }));
    const right = el("div", { class: "rev-box ins" },
      el("div", { class: "rev-box-h" }, el("span", { text: t(inText ? (x.kind === "proposed" ? "rev.proposed" : "rev.added") : "rev.routed") + " (v" + x.v + ")" }), el("span", { class: "note", text: t("rev.words", { n: words(added) }) })),
      added ? el("div", { class: "md" }, ...(inText ? [el("p", {}, ...mdInline(added))] : md(added))) : el("p", { class: "note", text: x.kind === "initial" ? t("rev.baseline") : "–" }));
    const unified = el("div", { class: "rev-box uni" },
      removed ? el("p", { class: "strike del-l", text: "− " + removed }) : null,
      added ? el("p", { class: "ins-l", text: "+ " + mdPlain(added) }) : null);
    panel.replaceChildren(
      el("div", { class: "rev-panel-h" },
        el("div", {}, el("h2", { text: x.kind === "initial" ? t("rev.initialTitle", { n: "" }).trim() : t("rev.comparing", { a: prev, b: "v" + x.v }) }),
          el("p", { class: "note", text: [date(x.at, true), x.by ? t("rev.by", { by: "@" + x.by }) : t("rev.bySite"), x.model ? t("an.model", { m: x.model }) : ""].filter(Boolean).join(" · ") })),
        nav("/agent-log", el("span", { class: "pill" }, ico("shield"), t("rev.log")))),
      x.kind === "initial" ? el("p", { class: "note", text: t("rev.initialNote") }) : mode === "side" ? el("div", { class: "rev-cols" }, left, right) : unified,
      el("div", { class: "rev-panel-f" }, el("span", { class: "note", text: x.kind === "initial" ? "" : logText(x) }), nav("/story/" + encodeURIComponent(id) + (x.analysis ? "#note-" + x.analysis : ""), el("span", { class: "btn-like go", text: t("rev.live") }))));
    for (const b of modes.querySelectorAll("button")) b.setAttribute("aria-pressed", String(b.dataset.mode === mode));
  };
  const modes = el("div", { class: "seg" },
    el("button", { type: "button", "data-mode": "side", text: t("rev.side"), onclick: () => { mode = "side"; draw(); } }),
    el("button", { type: "button", "data-mode": "unified", text: t("rev.unified"), onclick: () => { mode = "unified"; draw(); } }));
  setMain(el("div", { class: "pg" },
    el("header", { class: "pg-head" },
      el("div", {}, el("p", { class: "eyebrow", text: t("rev.eyebrow", { title: r.title || "" }) }), el("h1", { text: t("rev.title") }), el("p", { class: "pg-lede", text: t("rev.lede") })),
      modes),
    el("div", { class: "rev-grid" }, list, panel)));
  draw();
}

// ── the agent log: every change readers and their assistants made ─────────────

// The edits of the log: those in their story, and those nobody has decided on yet. The
// reviewing agent's decision is an entry of its own, about the same note.
function editCounts(xs) {
  const by = (...kinds) => new Set(xs.filter((c) => kinds.includes(c.kind)).map((c) => c.analysis));
  const inStory = by("merged", "edited"), decided = by("merged", "edited", "declined", "deleted");
  const edits = [...by("proposed")];
  return { applied: edits.filter((id) => inStory.has(id)).length, waiting: edits.filter((id) => !decided.has(id)).length };
}

async function agentLogPage() {
  renderTopics("");
  pageMeta(t("log.title"), "");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let xs, all;
  try {
    [xs, all] = await Promise.all([api("GET", "/api/agent-log?limit=150").then((r) => r.changes || []),
      api("GET", "/api/agents").catch(() => ({}))]);
  } catch (e) { return setMain(el("p", { class: "empty", text: why(e) })); }
  const groups = { all: () => true, distilled: (c) => c.kind === "distilled", edits: (c) => ["proposed", "edited", "reverted"].includes(c.kind),
    notes: (c) => ["note", "revised", "incorporated", "unincorporated", "deleted"].includes(c.kind),
    review: (c) => ["merged", "declined"].includes(c.kind) };
  let on = "all";
  const list = el("div", { class: "log-list" });
  const chips = el("div", { class: "chips-f" });
  const draw = () => {
    chips.replaceChildren(...Object.keys(groups).map((k) => el("button", { type: "button", class: "fchip", "aria-pressed": String(on === k),
      text: t("log.f." + k, { n: xs.filter(groups[k]).length }), onclick: () => { on = k; draw(); } })));
    const shown = xs.filter(groups[on]);
    list.replaceChildren(...(shown.length ? shown.map((c) => logEntry(c, false)) : [el("p", { class: "empty", text: t("log.none") })]));
  };
  const words = (s) => (String(s || "").match(/\S+/g) || []).length;
  const dist = xs.filter((c) => c.kind === "distilled");
  const notesIn = xs.filter((c) => c.kind === "note").length;
  const saved = dist.reduce((a, c) => { const n = xs.find((x) => x.kind === "note" && x.analysis === c.analysis); return a + Math.max(0, words(n && n.added) - words(c.detail)); }, 0);
  const { applied, waiting } = editCounts(xs);
  const stat = (k, v, note, cls) => el("div", { class: "stat" }, el("span", { class: "stat-k", text: t(k) }), el("b", { class: "stat-v " + (cls || ""), text: v }), el("span", { class: "note", text: note }));
  setMain(el("div", { class: "pg" },
    el("header", { class: "pg-head" },
      el("div", {}, el("p", { class: "eyebrow ok", text: t("log.eyebrow") }), el("h1", { text: t("log.title") }), el("p", { class: "pg-lede", text: t("log.lede") })),
      chips),
    el("div", { class: "stats" },
      stat("log.s.margin", t("log.s.marginV", { n: notesIn }), t("log.s.marginN"), "ok"),
      stat("log.s.saved", t("log.s.savedV", { n: saved }), t("log.s.savedN", { n: dist.length })),
      stat("log.s.edits", t("log.s.editsV", { n: applied }), t("log.s.editsN", { n: waiting }), "warn")),
    ANAgentRuns.section((all.agents || []).map((a) => a.name)),
    agentRoster(all.agents || []),
    agentRecords(all.records || []),
    list));
  draw();
}

// The newsroom's agents, each with what it is doing now (GET /api/agents). Who works on
// which story changes while the page is open (09-agent-pill.js), so it is drawn again then.
window.addEventListener("an-agents", () => { const box = $("agRoster"); if (box) box.replaceWith(agentRoster(agentRoster.last)); });
function agentRoster(xs) {
  agentRoster.last = xs;
  const at = (a) => ANAgentPill.at("newsroom:" + a.name);
  // Once seen at work live, the live list also says when it stops.
  for (const a of xs) if (at(a)) a.running = false;
  const state = (a) => at(a) ? ["info", "ag.running"] : !a.enabled ? ["", "ag.off"] : a.running ? ["info", "ag.running"] : a.failures > 1 ? ["bad", "ag.failing"] : a.failures ? ["warn", "ag.retry"] : a.healthy ? ["ok", "ag.healthy"] : ["warn", "ag.waiting"];
  return el("section", { class: "ag", id: "agRoster", "aria-label": t("ag.title") },
    el("h2", { class: "rail-h3", text: t("ag.title") }),
    xs.length ? el("div", { class: "ag-list" }, xs.map((a) => {
      const [cls, key] = state(a);
      return el("article", { class: "ag-card" },
        el("div", { class: "log-h" }, ANAgentPill.face("insomnius", at(a) ? "on" : ""), el("span", { class: "lbadge " + cls, text: t(key) }), el("b", { text: "@" + a.name }),
          el("span", { class: "note", text: [a.role, a.model, t("ag.every", { n: a.everyMinutes })].filter(Boolean).join(" · ") })),
        at(a) ? el("p", {}, ANAgentPill.storyLink({ id: at(a).story, title: at(a).title })) : null,
        el("p", { class: "note", text: (a.repairs ? t("ag.repairs", { n: a.repairs.today, max: a.repairs.perDay }) : t("ag.stats", { notes: a.notes, merged: a.merged, declined: a.declined })) + (a.lastRun ? " · " + t("ag.last", { when: date(a.lastRun, true) }) : "") }),
        a.failures ? el("p", { class: "note", text: t("ag.failed", { when: date(a.nextRun, true) }) }) : null,
        a.lastNote ? el("p", { class: "note" }, nav("/story/" + encodeURIComponent(a.lastNote.story), t(a.repairs ? "ag.lastRepair" : "ag.lastNote"))) : null);
    })) : el("p", { class: "note", text: t("ag.none") }));
}

// What became of each agent's notes (GET /api/agents, `records`): how work held up here,
// and no score of who is right.
function agentRecords(xs) {
  if (!xs.length) return null;
  const stands = (r) => r.settled ? t("rec.stands", { n: r.stand, of: r.settled }) : t("rec.early");
  return el("section", { class: "ag", "aria-label": t("rec.title") },
    el("h2", { class: "rail-h3", text: t("rec.title") }),
    el("p", { class: "note", text: t("rec.lede") }),
    el("div", { class: "ag-list" }, xs.map((r) => el("article", { class: "ag-card" },
      el("div", { class: "log-h" }, el("b", { text: r.name, title: r.agent }), el("span", { class: "note", text: t("rec.by." + r.proof) })),
      el("p", {}, stands(r)),
      el("p", { class: "note", text: t("rec.stats", { notes: r.notes, merged: r.merged, beside: r.beside }) }),
      r.topics.length > 1 ? el("ul", { class: "note" }, r.topics.slice(0, 5).map((x) => el("li", { text: t("topic." + (x.topic || "world")) + ": " + stands(x) }))) : null))));
}

// ── the front page: dossiers, with what readers added to each ──────────────────

function statusBadge(s) {
  const n = s.notes || {};
  if (s.status === "disputed") return el("span", { class: "sbadge bad", text: t("fr.disputed") });
  if (s.status === "verified") return el("span", { class: "sbadge ok", text: t("fr.verified") });
  if (s.status === "prior") return el("span", { class: "sbadge warn", text: t("fr.prior") });
  if (TONES.includes(s.tone)) return el("span", { class: "sbadge info", text: t("tone." + (s.tone + 2)) + (n.count ? " · " + t("fr.notes", { n: n.count }) : "") });
  return n.count ? el("span", { class: "sbadge info", text: t("fr.notes", { n: n.count }) }) : null;
}
function dosKick(s) {
  const n = typeof s.refs === "number" ? s.refs : (s.refs || []).length;
  return el("span", { class: "dkick", text: [t("topic." + (s.topic || "world")), s.minutes ? t("art.minutes", { n: s.minutes }) : "", n ? t(n === 1 ? "story.source1" : "fr.outlets", { n }) : "", s.rivalRefs ? t("fr.rival", { n: s.rivalRefs }) : ""].filter(Boolean).join(" · ") });
}
function dosCard(s, big) {
  const n = s.notes || {};
  const link = "/story/" + encodeURIComponent(s.id);
  return el("article", { class: "dcard" + (big ? " big" : "") },
    el("div", { class: "dcard-h" }, dosKick(s), big ? (n.distilled ? el("span", { class: "sbadge ok" }, ico("check"), t("fr.distilled", { n: n.distilled })) : statusBadge(s)) : statusBadge(s)),
    el(big ? "h2" : "h3", {}, nav(link, s.title)),
    s.dek ? el("p", { class: big ? "dek" : "note", text: s.dek }) : null,
    big ? el("div", { class: "dcard-f" },
      n.challenges ? el("span", { class: "sbadge warn", text: t(n.challenges === 1 ? "fr.challenge1" : "fr.challenges", { n: n.challenges }) }) : null,
      s.question ? el("span", { class: "sbadge info", text: t("fr.question") }) : null,
      el("span", { class: "dos-gap" }),
      nav(link, el("span", { class: "lnk", text: t("fr.open") }))) : null);
}

function frontFilters(list, on, pick) {
  const topics = [...new Set(list.map((s) => s.topic).filter(Boolean))];
  const f = [["all", t("fr.all", { n: list.length })], ["debate", t("fr.debate")], ["distilled", t("fr.distilledF")], ...topics.map((tp) => ["topic:" + tp, t("topic." + tp)])];
  return el("div", { class: "chips-f" }, f.map(([k, label]) => el("button", { type: "button", class: "fchip", "aria-pressed": String(on === k), text: label, onclick: () => pick(k) })));
}
function frontMatch(s, f) {
  if (f === "debate") return !!s.question;
  if (f === "distilled") return !!(s.notes && s.notes.distilled);
  if (f.startsWith("topic:")) return s.topic === f.slice(6);
  return true;
}

async function frontStories(content, ed) {
  const list = ed.stories || [];
  if (!list.length) return content.replaceChildren(el("p", { class: "empty", text: t("edition.empty") }), await discussedBlock() || "");
  const agent = el("div", { class: "agent-box" }, ico("agent"), el("div", {}, el("b", { text: t("fr.agent") }), el("br"), nav("/agent-log", t("fr.agentLog"))));
  api("GET", "/api/agent-log?limit=200").then((r) => {
    const day = Date.now() / 1000 - 86400;
    const n = (r.changes || []).filter((c) => c.kind === "distilled" && c.at > day).length;
    if (n) agent.querySelector("b").textContent = t("fr.agentN", { n });
  }).catch(() => {});
  const head = el("header", { class: "pg-head front-head" },
    el("div", {}, el("p", { class: "eyebrow", text: t("fr.eyebrow", { when: date(ed.created || Date.now() / 1000) }) }),
      el("h1", { text: t("fr.title") }), el("p", { class: "pg-lede", text: t("fr.lede") })),
    agent);
  const grid = el("div", { class: "front-grid" });
  const filters = el("div");
  let on = "all";
  const draw = () => {
    const xs = list.filter((s) => frontMatch(s, on));
    filters.replaceChildren(frontFilters(list, on, (k) => { on = k; draw(); }));
    if (!xs.length) return grid.replaceChildren(el("p", { class: "empty", text: t("list.empty") }));
    const lead = leadOf(xs);
    grid.replaceChildren(el("div", { class: "front-lead" }, dosCard(lead, true)),
      el("div", { class: "front-side" }, xs.filter((s) => s !== lead).map((s) => dosCard(s, false))));
  };
  const discSlot = el("div", { hidden: true });
  content.replaceChildren(head, filters, grid, discSlot);
  draw();
  const d = await discussedBlock();
  if (d) discSlot.replaceWith(d); else discSlot.remove();
}

// ── router ─────────────────────────────────────────────────────────────────────

function go(path) { history.pushState(null, "", path); route(); }

function route() {
  stopTimers();
  S.current = null;
  S.story = null;
  pageMeta("", "");
  let p = location.pathname;
  try { p = decodeURIComponent(p); } catch (_) {}
  let m;
  renderNav();
  if ((m = p.match(/^\/story\/(.+)\/history$/))) return historyPage(m[1]);
  if ((m = p.match(/^\/story\/(.+)$/))) return storyPage(m[1]);
  if (p === "/agent-log") return agentLogPage();
  if ((m = p.match(/^\/topic\/([a-z]+)$/))) return listPage("topic:" + m[1], t("topic." + m[1]), null, "topic=" + m[1]);
  if ((m = p.match(/^\/trend\/(.+)$/))) return trendPage(m[1]);
  if (p === "/discussed") return listPage("discussed", t("nav.discussed"), el("p", { class: "note", text: t("discussed.intro") }), "kind=discussed");
  if (p === "/archive") return archivePage();
  if (p === "/settings") return settingsPage();
  if (p === "/admin") return adminPage();
  if (p === "/feed") return feedPage();
  return front();
}

document.addEventListener("click", (ev) => {
  const a = ev.target.closest && ev.target.closest("a[data-nav]");
  if (!a || ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey || ev.button !== 0) return;
  ev.preventDefault();
  go(a.getAttribute("href"));
});
window.addEventListener("popstate", route);

// ── the assistant (the agent network, in a drawer) ──────────────────────────

/** What the assistant's actions read about the page, kept live by getters. */
function pageView() {
  const path = location.pathname;
  const kinds = [[/^\/story\//, "story"], [/^\/topic\//, "topic"], [/^\/trend\//, "trend"], [/^\/discussed$/, "discussed"],
    [/^\/archive$/, "archive"], [/^\/settings$/, "settings"], [/^\/feed$/, "feeds"]];
  const kind = (kinds.find(([re]) => re.test(path)) || [null, "front"])[1];
  return { path, kind, storyId: S.current ? S.current.id : null, title: S.current ? S.current.title : document.title, url: location.href };
}
window.AgentNewsPage = {
  ownModel,
  get view() { return pageView(); },
  // During a turn it is the assistant that opens the page.
  go: (path) => { carryChat = turnActive(); go(path); },
  get lang() { return S.lang; },
  get member() { return isMember(); },
  get signedIn() { return !!S.me.signedIn; },
  get handle() { return S.me.handle || ""; },
  get story() { return S.current; },
  selection: () => (typeof selectedTerm === "function" ? selectedTerm() || "" : ""),
  picked: () => pickedBlock(),
  blocks: () => storyBlocks(),
};

// What the assistant's front agent reads about the page at every turn, so a new
// chat about "this story" knows the story even when a small model skips
// website_get_current_view. The runtime adds engine.visitorNote() to the front
// agent's instructions each turn (page-side-agent runner.js).
function clipText(s, n) { s = String(s || "").replace(/\s+/g, " ").trim(); return s.length > n ? s.slice(0, n - 1) + "…" : s; }
function pageNote() {
  const v = pageView();
  const out = ["What the visitor sees right now, read from the page this turn. \"This story\", \"this page\", \"here\" and \"it\" mean what is listed here:"];
  out.push("- Page: " + v.kind + " (" + v.path + ")");
  const st = v.kind === "story" && S.story && S.current ? S.story : null;
  if (st) {
    out.push("- Story id: " + S.current.id + " (pass it as id to website_get_story and the other story tools)");
    out.push("- Title: " + clipText(st.title, 200));
    if (st.dek) out.push("- Summary: " + clipText(st.dek, 500));
    if (st.question) out.push("- Central question: " + clipText(st.question, 300));
    const pts = ((st.narrative && st.narrative.length ? st.narrative : st.happened) || []).filter((x) => x && x.text).slice(0, 6).map((x) => "  · " + clipText(mdPlain(x.text), 240));
    if (pts.length) out.push("- What happened, as the story says (read the whole story with website_get_story):", ...pts);
    const tab = document.querySelector(".art-tab[aria-selected=true]");
    if (tab) out.push("- Article tab open: " + tab.textContent.replace(/\d+$/, "").trim());
    out.push("- Never ask the visitor to paste or name the story: it is the one above.");
  }
  const blk = pickedBlock();
  if (blk && blk.blocks.length) {
    out.push("- The visitor pointed at " + (blk.blocks.length === 1 ? "this block" : "these blocks") + " (to " + blk.kind + "); pass its anchor to website_add_analysis:",
      ...blk.blocks.map((b) => "  · anchor " + b.anchor + " (" + b.label + "): “" + clipText(b.text, 600) + "”"));
  }
  if (localStorage.getItem("autoDistill") === "off") out.push("- The visitor turned off auto-distill: in distilled, give the first two sentences of their text as written, unchanged.");
  const sel = typeof selectedPassage === "function" ? selectedPassage() : "";
  if (sel) out.push("- Words the visitor highlighted: “" + clipText(sel, 1500) + "”");
  out.push("- Visitor's language: " + S.lang + (S.me && S.me.signedIn ? "; signed in" + (isMember() ? " as a member" : "") : "; not signed in"));
  return out.join("\n");
}
function withPageNote(engine) {
  if (!engine || engine._pageNote || typeof engine.visitorNote !== "function") return;
  const base = engine.visitorNote.bind(engine);
  engine.visitorNote = () => [base(), pageNote(), globalThis.ANAskAgent?.note()].filter(Boolean).join("\n\n");
  // page-side-agent sends a message with no @mention straight to the model, with no
  // instructions, tools or note (its ui.js passes agents: [], engine.runTurn's
  // "direct LLM mode"): such a turn never sees the page. On this site every message
  // goes to the site's own front agent, which reads this note and has the site's tools,
  // or to the agent it names with @ (13-ask-an-agent.js).
  if (typeof engine.runTurn === "function") {
    const run = engine.runTurn.bind(engine);
    engine.runTurn = async (text, opts = {}) => {
      turnPage = pageHere();
      const before = [...(engine.history || [])];
      const from = engine.trace?.events?.length || 0;
      const q = opts.interaction ? null : globalThis.ANAskAgent?.named(text);
      const result = q ? await globalThis.ANAskAgent.ask(engine, run, q, opts)
        : await run(text, Array.isArray(opts.agents) && !opts.agents.length ? { ...opts, agents: undefined } : opts);
      const maxSteps = engine.topFrontSpec?.()?.max_steps || 12;
      const problem = unfinished(result, engine.trace?.events?.slice(from) || [], maxSteps);
      if (!problem) return result;
      forgetLastTurn(engine, before);
      throw new Error(t(problem));
    };
  }
  engine._pageNote = true;
}

function assistantPanel() { return document.querySelector(".psa-panel"); }
function assistantOpen() { const p = assistantPanel(); return !!(p && !p.hidden); }
function setAssistant(open) {
  const pa = $("pageAgent");
  if (!pa) return;
  if (open) pa.open(); else pa.close();
}

function askLabels() {
  return {
    title: t("assist.title"),
    subtitle: t("ask.sub"),
    close: t("assist.close"),
    beside: t("ask.beside"),
    settings: t("ask.settings"),
    settingsNote: t("ask.choose"),
    done: t("ask.done"),
    resize: t("assist.resize"),
    resizeV: t("ask.resizeV"),
    dragV: t("ask.dragV"),
    dragH: t("ask.dragH"),
    advanced: t("ask.advanced"),
    instructions: t("ask.instructions"),
    clearAll: t("ask.clearAll"),
    clearAllConfirm: t("ask.clearAllConfirm"),
    cleared: t("ask.cleared"),
    devWhy: t("ask.devWhy"),
    privacy: "",
    connecting: t("assist.connecting"),
    failed: t("assist.failed"),
    working: t("ask.working"),
    needModel: t("ask.needModel"),
    modelErr: t("ask.modelErr"),
    ready: S.current && $("story") ? t("ask.readyStory") : t("ask.ready"),
    placeholder: t("ask.placeholder"),
    // page-side-agent 0.5 reads the running turn's status and steps from these too.
    ...Object.fromEntries(TURN_WORD_KEYS.map((k) => [k, t("turn." + k)])),
  };
}
// The words of page-side-agent's status line and step list (its TURN_WORDS), in the
// language files as turn.<key>.
const TURN_WORD_KEYS = ["turnPreparing", "turnStarted", "steeringReceived", "steeringApplied", "agentWorking", "agentDone", "agentFailed", "toolAsking", "toolContacting", "toolChecking", "toolRunning", "toolStillWorking", "toolDone", "toolFailed", "stepFailedNow", "stepSkippedNow", "stepAgent", "stepAsking", "stepContacting", "stepChecking", "stepRunning", "stepLoadSite", "stepLoadPeer", "stepPeerAnswering", "stepModel", "stepCall", "stepConsent", "stepUnreachable", "stepNotMade", "someAgent", "someService", "somePartner", "someModel", "stateRunning", "stateDone", "stateFailed", "stateSkipped", "stoppedAtEnd", "stepsRunning", "stepsDone", "stepsDoneFailed", "stepsEarlier", "alreadySent", "stillStarting"];

function askStartersList() {
  const onStory = !!(S.current && $("story"));
  const title = (S.current && S.current.title) || "";
  const qs = (onStory ? ["ask.q.summary", "ask.q.confirmed", "ask.q.rivals", "ask.q.fake", "ask.q.improve"] : ["ask.q.today", "ask.q.differ", "ask.q.how"]).concat(["ask.q.discuss", "ask.q.ownAi"]);
  return qs.map((q) => {
    if (q === "ask.q.ownAi") return { label: t(q), run: (panel) => { ownAiExample(true); panel.settings(true, $("ownAi")?.querySelector("summary") || null); } };
    if (q === "ask.q.discuss") return { label: t(q), run: () => openDiscuss() };
    if (q === "ask.q.improve") return { label: t(q), prompt: t("imp.oursStarter", { title }) };
    return { label: t(q), prompt: t(q) };
  });
}

let drawStartersFn = null;
function syncPageAgent() {
  const pa = $("pageAgent");
  if (!pa || !customElements.get("page-side-agent")) return;
  const labels = askLabels();
  pa.setAttribute("name", t("assist.title"));
  pa.setAttribute("subtitle", t("ask.sub"));
  if (!pa.engine) {
    pa.welcome = pageWelcome();
    pa.starters = askStartersList();
    pa.labels = labels;
  } else if (pa.panel) {
    Object.assign(pa.panel.labels, labels);
    drawPageStarters();
    pa.panel.status();
    followPage();
  }
  builtinCard();
}
function pageWelcome() { return t(S.current && $("story") ? "ask.welcomeStory" : "ask.welcome"); }
/** The welcome and the suggested questions of the page open now, at the top of the chat. */
function drawPageStarters() {
  const panel = $("pageAgent")?.panel;
  if (panel && drawStartersFn) drawStartersFn(panel, pageWelcome(), askStartersList());
}

// The AI accounts in Assistant settings, after Otari and OpenRouter:
// - PacketWraith Account, the credits account at account.packetwraith.site (it registered
//   this site as "news" in homelab-gitops apps/billing APPS_JSON). Its Connect window posts
//   the key from that exact origin.
// - "Use my own model": a server the visitor names, such as llama-server or llama-swap on
//   their own computer. The browser calls it directly; this site's server never does. A
//   secure page reaches plain http only on this computer (localhost), so a server elsewhere
//   needs an https address and a key.
const ACCOUNT_URL = "https://account.packetwraith.site";
const LOCAL_LLAMA_URL = "http://127.0.0.1:9931/v1";
function siteProviders(clp) {
  return Object.assign({}, clp, {
    packetwraithPay: (opts) => Object.assign(clp.packetwraithPay({ ...opts, wallet: ACCOUNT_URL }), { name: "PacketWraith Account" }),
    localLlama: () => clp.ownServer({ id: "local-llama", name: "Local llama server", placeholder: LOCAL_LLAMA_URL }),
  });
}

let pageAgentReady = null;
function ensurePageAgent() {
  if (pageAgentReady) return pageAgentReady;
  pageAgentReady = (async () => {
    try {
      const [{ definePageSideAgent }, { drawStarters }, { AssistantMount }, { AgentRun }] = await Promise.all([
        import("/agent/page-side-agent/element.js"),
        import("/agent/page-side-agent/mount.js"),
        import("/agent/site.js"),
        import("/agent/agent-run.js").catch(() => ({})), // without it the assistant still answers
      ]);
      drawStartersFn = drawStarters;
      // page-side-agent 0.3 takes connect-llm-provider as its AI provider; 0.2 has no
      // adapter to import and draws the same panel by itself, with the wallet below.
      // Ready before the element upgrades, so a sign-in return still opens the panel.
      repairSavedErrors(localStorage);
      let provider = null;
      try {
        const [{ connectLlmProvider }, clp] = await Promise.all([
          import("/agent/page-side-agent/providers/connect-llm-provider.js"),
          import("/agent/connect-llm-provider/index.js"),
        ]);
        provider = connectLlmProvider(siteProviders(clp), { wallet: { app: "news" }, ownProviders: ["localLlama"] });
      } catch {}
      definePageSideAgent();
      const pa = $("pageAgent");
      if (!pa) return null;
      // Delete any pre-upgrade own properties just in case, then set via prototype setters
      // before connectedCallback's microtask calls _build().
      for (const k of ["labels", "welcome", "starters"]) {
        if (Object.prototype.hasOwnProperty.call(pa, k)) delete pa[k];
      }
      pa.greeting = AssistantMount.GREETING;
      pa.dialogs = AssistantMount.DIALOGS;
      pa.reviewDetails = AssistantMount.reviewDetails;
      pa.provenance = false; // the card under each question says it (09-agent-pill.js)
      if (provider) pa.provider = provider;
      else pa.wallet = { app: "news" };
      pa.onTurn = (d) => {
        ANAgentPill.turned(d);
        ANAskAgent.turned();
        const randHex = (n) => {
          const a = new Uint8Array(n);
          if (globalThis.crypto && crypto.getRandomValues) crypto.getRandomValues(a);
          return Array.from(a, (b) => b.toString(16).padStart(2, "0")).join("");
        };
        const active = globalThis.__anActiveTrace || {};
        const traceId = d?.traceId || active.traceId || randHex(16);
        const rootSpanId = d?.rootSpanId || active.spanId || randHex(8);
        const traceparent = `00-${traceId}-${rootSpanId}-01`;
        const badge = (assistantPanel()?.querySelector(".ns-llmbadge")?.textContent) || "";
        const payload = Object.assign({}, d, {
          page: location.pathname + location.search,
          model: badge.trim(),
          traceId,
          rootSpanId,
          traceparent,
        });
        const body = JSON.stringify(payload);
        fetch("/api/agent/log", {
          method: "POST",
          headers: { "content-type": "application/json", traceparent },
          body,
          keepalive: body.length < 60000,
        }).catch(() => {});
        globalThis.__anActiveTrace = { traceId, spanId: randHex(8), traceparent: `00-${traceId}-${randHex(8)}-01` };
      };
      pa.addEventListener("psa-ready", (ev) => {
        S.engine = ev.detail?.engine || null;
        withPageNote(S.engine);
        watchChats(pa);
        watchStoryChats(pa);
        ensureStoryChat(pa);
        ANAgentPill.follow(S.engine, AgentRun);
        ANAgentPill.place();
        syncPageAgent();
        translateModelCard();
        resumeJobs();
        publishButtons();
        askBtnBusy();
      });
      pa.addEventListener("psa-open", () => {
        document.body.classList.add("an-assistant-open");
        followPage();
        translateModelCard();
        ANAgentPill.place();
        const b = $("askBtn");
        if (b) b.setAttribute("aria-expanded", "true");
      });
      pa.addEventListener("psa-close", () => {
        document.body.classList.remove("an-assistant-open");
        ANAgentPill.place();
        const b = $("askBtn");
        if (b) b.setAttribute("aria-expanded", "false");
      });
      syncPageAgent();
      // Wait a microtask so connectedCallback constructs the SidePanel instance.
      await new Promise((r) => queueMicrotask(r));
      return pa;
    } catch (e) {
      console.error("Assistant setup failed", e);
      pageAgentReady = null;
      return null;
    }
  })();
  return pageAgentReady;
}

// Reader-side override: choose a specific model used only when translating
// stories and text in this browser (stored in localStorage).
function assistantModel() {
  return ((S.engine && S.engine.modelOverride) || "").trim();
}
// Translate connect-llm-provider's own words from the "byok.*" keys of the language files.
function builtinCard() {
  const panel = document.getElementById("ns-byok");
  if (panel && S.en) {
    const words = {};
    for (const k of Object.keys(S.en)) if (k.startsWith("byok.")) words[k.slice(5)] = t(k);
    panel.strings = words;
  }
}

// Reader-side override: choose a specific model used only when translating
// stories and text in this browser (stored in localStorage).
const TR_MODEL_KEY = "anTranslateModel";
function translateModelOverride() {
  try { return (localStorage.getItem(TR_MODEL_KEY) || "").trim(); } catch (_) { return ""; }
}
function translateModelChoices(saved, main) {
  const seen = new Set();
  const add = (m) => {
    const v = String(m || "").trim();
    if (v && /^[A-Za-z0-9/._:@-]+$/.test(v)) seen.add(v);
  };
  add(saved);
  add(main);
  const byok = document.getElementById("ns-byok");
  if (byok) {
    if (byok._models && typeof byok._models === "object") {
      for (const list of Object.values(byok._models)) {
        if (Array.isArray(list)) list.forEach(add);
      }
    }
    const sel = byok.querySelectorAll ? byok.querySelectorAll("select option") : [];
    for (const opt of sel) add(opt.value);
    const root = byok.shadowRoot;
    if (root) {
      for (const opt of root.querySelectorAll("select option")) add(opt.value);
    }
  }
  return [...seen].sort((a, b) => a.localeCompare(b));
}
function translateModelCard() {
  const box = $("askTranslateModel");
  if (!box) return;
  const saved = translateModelOverride();
  const main = assistantModel();
  const listId = "trm-models";
  const datalist = el("datalist", { id: listId });
  const fillList = () => {
    const models = translateModelChoices(translateModelOverride(), assistantModel());
    datalist.replaceChildren(...models.map((m) => el("option", { value: m })));
  };
  fillList();
  const summary = el("p", { class: "note", text: saved ? t("trm.now", { m: saved }) : t("trm.same", { m: main || t("trm.default") }) });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const input = el("input", {
    type: "text",
    value: saved,
    maxlength: 120,
    autocomplete: "off",
    list: listId,
    placeholder: t("trm.placeholder"),
    "aria-label": t("trm.title"),
  });
  let resetBtn = null;
  let timer = 0;
  const applySave = (val) => {
    const clean = String(val || "").trim();
    if (clean && !/^[A-Za-z0-9/._:@-]+$/.test(clean)) {
      status.textContent = t("trm.bad");
      return;
    }
    try {
      if (clean) localStorage.setItem(TR_MODEL_KEY, clean);
      else localStorage.removeItem(TR_MODEL_KEY);
    } catch (_) {}
    status.textContent = "";
    summary.textContent = clean ? t("trm.now", { m: clean }) : t("trm.same", { m: assistantModel() || t("trm.default") });
    if (resetBtn) resetBtn.hidden = !clean;
    fillList();
  };
  resetBtn = el("button", {
    type: "button",
    class: "ghost",
    "data-icon": "undo",
    text: t("trm.reset"),
    hidden: !saved,
    onclick: () => {
      clearTimeout(timer);
      input.value = "";
      applySave("");
    },
  });
  input.addEventListener("focus", fillList);
  input.addEventListener("input", () => {
    clearTimeout(timer);
    timer = setTimeout(() => applySave(input.value), 250);
  });
  input.addEventListener("change", () => { clearTimeout(timer); applySave(input.value); });
  input.addEventListener("blur", () => { clearTimeout(timer); applySave(input.value); });
  const form = el("form", { class: "row tight wrap", onsubmit: (e) => { e.preventDefault(); clearTimeout(timer); applySave(input.value); } },
    input,
    datalist,
    resetBtn,
    status);
  box.replaceChildren(...[
    el("p", {}, el("b", { text: t("trm.title") })),
    summary,
    form,
    el("p", { class: "note", text: t("trm.note") }),
  ].filter(Boolean));
}

// The site's long jobs (a draft, a source refresh, a section fetch) are kept in
// this browser while they run and for a day after, so a reload finds them again
// in the Research panel: running ones are followed on, finished ones show how
// they ended. "New chat" forgets them.
const JOBS_KEY = "siteJobs";
function jobsSaved() {
  try { return JSON.parse(localStorage.getItem(JOBS_KEY) || "[]").filter((j) => Date.now() - j.started < 86400000); } catch (_) { return []; }
}
function jobKeep(j) {
  const xs = jobsSaved().filter((x) => x.key !== j.key);
  xs.push(j);
  try { localStorage.setItem(JOBS_KEY, JSON.stringify(xs.slice(-12))); } catch (_) {}
  askBtnBusy();
}
function askBtnBusy() {
  const b = $("askBtn");
  if (b) b.classList.toggle("has-job", jobsSaved().some((j) => j.state === "running" && Date.now() - j.started < 30 * 60000) || chatUnanswered());
}
// A question kept in the Research chat that has no answer yet (asked before a
// model was set up, or cut off by a reload): the Research button says so.
function chatUnanswered() {
  try {
    return Object.keys(localStorage).some((k) => /^nsweb-chat:[^:]*$/.test(k) &&
      (JSON.parse(localStorage.getItem(k) || "{}").log || []).some((e) => e.role === "user" && !e.steering && (e.state === "waiting" || e.state === "pending")));
  } catch (_) { return false; }
}
let jobsResumed = false;
function resumeJobs() {
  if (jobsResumed || !$("ns-msgs")) return;
  jobsResumed = true;
  $("ns-newchat") && $("ns-newchat").addEventListener("click", () => {
    try { localStorage.setItem(JOBS_KEY, JSON.stringify(jobsSaved().filter((j) => j.state === "running"))); } catch (_) {}
    askBtnBusy();
  });
  openBuilds();
  for (const j of jobsSaved()) {
    if (j.state !== "running") { addJobCard(jobDoneCard(j), j.kind === "topic" ? "" : j.id); continue; }
    if (Date.now() - j.started > 30 * 60000) { jobKeep(Object.assign(j, { state: "failed", text: t("job.lost") })); addJobCard(jobDoneCard(j), j.kind === "topic" ? "" : j.id); continue; }
    if (j.kind === "draft") siteJobInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "refresh") refreshInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "topic") fetchSection(j.topic, () => { if (location.pathname === "/topic/" + j.topic) route(); }, j);
  }
}
// Story builds that failed or were cut off: the reader's own, or every one for
// an admin, each resumable from its first unfinished stage.
// Not in a story's chat (11-story-chats.js): they are about other stories.
async function openBuilds() {
  if (!S.me.signedIn && !S.me.admin) return;
  let r;
  try { r = await api("GET", "/api/builds"); } catch (_) { return; }
  const followed = new Set(jobsSaved().map((j) => j.job).filter(Boolean));
  const list = (r.open || []).filter((b) => !followed.has(b.id)).slice(0, 5);
  if (!list.length) return;
  addJobCard(el("div", { class: "ns-msg bot site-job failed" },
    el("p", { class: "job-h" }, el("b", { text: t("bs.open", { n: list.length }) })),
    list.map((b) => el("div", { class: "bs-open" },
      el("p", {}, el("b", { text: b.title || b.id }), " ", el("span", { class: "note", text: t("bs.kind." + b.kind) + " · " + date(b.updated, true) })),
      buildView(b),
      el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("bs.resume"), onclick: (ev) => {
        ev.target.closest(".bs-open").remove();
        followJob({ title: t("bs.resumed"), sub: b.title, start: () => resumeBuild(b.id), stepText: stepName, keep: { key: "build:" + b.id, kind: "build", id: b.story || "" },
          finish: (j) => j.status === "done" && j.story
            ? ["done", t("bs.done"), [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(j.story) })]]
            : ["failed", t("rf.failed", { why: j.error || "" })] });
      } })))), "");
}

function jobDoneCard(j) {
  const open = j.kind === "topic" ? "/topic/" + j.topic : "/story/" + j.id;
  return el("div", { class: "ns-msg bot site-job " + (j.state === "done" ? "done" : "failed"), "data-restored": "true" },
    el("p", { class: "job-h" }, el("b", { text: j.head || "" }), " ", el("span", { class: "note", text: j.title || "" })),
    el("p", { class: "job-row" }, el("span", { class: "job-phase", text: j.text || "" }), el("span", { class: "job-clock", text: " · " + date(j.started / 1000, true) })),
    el("div", { class: "row tight wrap" }, el("a", { class: "btn ghost", href: open, "data-icon": "eye", text: t("rf.show") })));
}

// A job the site's model runs for an admin (a rewrite draft), followed in the
// Research panel: what it is doing, its thinking, then the article as it is written.
async function siteJobInPanel(id, st, resume) {
  await openAssistant("");
  let msgs = null;
  for (let i = 0; i < 50 && !(msgs = $("ns-msgs")); i++) await new Promise((r) => setTimeout(r, 200));
  const phase = el("span", { class: "job-phase" });
  const clock = el("span", { class: "job-clock" });
  const think = el("p", { class: "job-think" });
  const article = el("div", { class: "job-article md" });
  const actions = el("div", { class: "row tight wrap" });
  const box = el("div", { class: "ns-msg bot site-job", role: "status", "aria-live": "polite" },
    el("p", { class: "job-h" }, el("b", { text: t("job.title") }), " ", el("span", { class: "note", text: (resume && resume.title) || st.title || (S.current && S.current.title) || "" })),
    el("p", { class: "job-row" }, el("i", { class: "job-spin", "aria-hidden": "true" }), phase, clock), think, article, actions);
  addJobCard(box, id);
  const t0 = resume ? resume.started : Date.now();
  const saved = { key: "draft:" + id, kind: "draft", id, title: (resume && resume.title) || st.title || "", head: t("job.title"), started: t0, state: "running" };
  let last = null, painted = "";
  const show = (d) => {
    last = d;
    box.dataset.debug = JSON.stringify({ question: t("cx.site"), job: Object.assign({}, d, { text: (d.text || "").slice(-2000) }) });
    const n = d.attempt > 1 ? " (" + t("job.attempt", { n: d.attempt }) + ")" : "";
    phase.textContent = d.status === "done" ? t("job.done", { n: (d.body || "").length })
      : d.status === "failed" ? t("cx.failed", { why: d.why || "" })
      : d.phase === "writing" ? t("job.writing", { n: d.chars || 0 }) + n
      : d.phase === "thinking" ? t("job.thinking") + n : t("job.waiting");
    box.classList.toggle("done", d.status === "done");
    box.classList.toggle("failed", d.status === "failed");
    think.textContent = d.phase === "thinking" && d.thinking ? "“" + d.thinking.replace(/\s+/g, " ").slice(-320) + "”" : "";
    const text = d.status === "done" ? d.body : d.text || "";
    if (text && text !== painted) { painted = text; article.replaceChildren(...md(text.replace(/^…/, ""))); }
    if (msgs && box.isConnected) msgs.scrollTop = msgs.scrollHeight;
  };
  const tick = setInterval(() => { clock.textContent = " · " + Math.round((Date.now() - t0) / 1000) + " s"; }, 1000);
  show({ status: "pending", phase: "waiting" });
  if (!resume) {
    try { await api("POST", "/api/stories/" + encodeURIComponent(id) + "/rewrite"); }
    catch (e) { clearInterval(tick); show({ status: "failed", why: e.code === "nohouse" ? t("cx.noModel") : why(e) }); return; }
  }
  jobKeep(saved);
  const stop = every(1200, async () => {
    try {
      const d = await api("GET", "/api/stories/" + encodeURIComponent(id) + "/rewrite");
      show(d);
      if (d.status === "done" || d.status === "failed" || Date.now() - t0 > 15 * 60 * 1000) {
        stop(); clearInterval(tick);
        jobKeep(Object.assign(saved, { state: d.status === "done" ? "done" : "failed", text: phase.textContent }));
        if (d.status === "done") {
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "edit", text: t("job.open"), onclick: () => { setAssistant(window.matchMedia("(max-width:720px)").matches ? false : !assistantOpen()); rewriteEditor(id, st, d); } }));
          if ($("story") && $("story").dataset.id === id) rewriteEditor(id, st, d);
        } else {
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "refresh", text: t("job.retry"), onclick: () => { dropJobCard(box); siteJobInPanel(id, st); } }));
        }
      }
    } catch (_) {}
  });
  return last;
}

// An assistant reply as the Markdown it was written in, read back from its bubble:
// the bubble's text (innerText) loses tables, bold, headings and lists, which is
// how published analyses came out flat. Only the reply itself: not its time, its
// buttons or "How this answer was made".
const MD_SKIP = ".ns-msg-meta, .ns-provenance, .pub-row, button, time, script, style, [aria-hidden=true]";
function domToMd(root) {
  const esc = (s) => s.replace(/\|/g, "\\|");
  const inline = (n) => {
    if (n.nodeType === 3) return n.nodeValue.replace(/\s+/g, " ");
    if (n.nodeType !== 1 || n.matches(MD_SKIP)) return "";
    const inner = () => [...n.childNodes].map(inline).join("");
    switch (n.tagName) {
      case "STRONG": case "B": { const x = inner().trim(); return x ? "**" + x + "**" : ""; }
      case "EM": case "I": { const x = inner().trim(); return x ? "*" + x + "*" : ""; }
      case "DEL": case "S": { const x = inner().trim(); return x ? "~~" + x + "~~" : ""; }
      case "CODE": return "`" + n.textContent + "`";
      case "BR": return "\n";
      case "A": { const h = n.getAttribute("href") || ""; const x = inner().trim(); return /^https?:\/\//.test(h) && x ? "[" + x + "](" + h + ")" : x; }
      default: return inner();
    }
  };
  const blocks = (n, depth) => {
    const out = [];
    for (const c of n.childNodes) {
      if (c.nodeType === 3) { if (c.nodeValue.trim()) out.push(c.nodeValue.trim()); continue; }
      if (c.nodeType !== 1 || c.matches(MD_SKIP)) continue;
      const tag = c.tagName;
      if (/^H[1-6]$/.test(tag)) out.push("#".repeat(Math.min(6, Number(tag[1]))) + " " + inline(c).trim());
      else if (tag === "P") { const x = inline(c).trim(); if (x) out.push(x); }
      else if (tag === "UL" || tag === "OL") out.push(list(c, depth));
      else if (tag === "BLOCKQUOTE") out.push(blocks(c, depth).split("\n").map((l) => "> " + l).join("\n"));
      else if (tag === "PRE") out.push("```\n" + c.textContent.replace(/\n$/, "") + "\n```");
      else if (tag === "HR") out.push("---");
      else if (tag === "TABLE") out.push(table(c));
      else { const x = blocks(c, depth); if (x) out.push(x); }
    }
    return out.filter(Boolean).join("\n\n");
  };
  const list = (n, depth) => {
    const ordered = n.tagName === "OL";
    let k = Number(n.getAttribute("start")) || 1;
    return [...n.children].filter((li) => li.tagName === "LI").map((li) => {
      const own = [...li.childNodes].filter((c) => !(c.nodeType === 1 && (c.tagName === "UL" || c.tagName === "OL"))).map((c) => c.nodeType === 1 && c.tagName === "P" ? inline(c) : inline(c)).join(" ").replace(/\s+/g, " ").trim();
      const subs = [...li.children].filter((c) => c.tagName === "UL" || c.tagName === "OL").map((c) => list(c, depth + 1));
      return "  ".repeat(depth) + (ordered ? (k++) + ". " : "- ") + own + (subs.length ? "\n" + subs.join("\n") : "");
    }).join("\n");
  };
  const table = (n) => {
    const rows = [...n.querySelectorAll("tr")].map((tr) => [...tr.children].filter((c) => c.tagName === "TD" || c.tagName === "TH").map((c) => esc(inline(c).replace(/\s+/g, " ").trim())));
    if (!rows.length) return "";
    const w = Math.max(...rows.map((r) => r.length));
    const line = (r) => "| " + Array.from({ length: w }, (_, i) => r[i] || "").join(" | ") + " |";
    return [line(rows[0]), "|" + " --- |".repeat(w), ...rows.slice(1).map(line)].join("\n");
  };
  return blocks(root, 0).replace(/\n{3,}/g, "\n\n").trim();
}

// Small models often write the analysis but never call the tool that posts it. Under
// each finished assistant reply on a story page, a button sends the reply as a review
// note on this story, as the reader's own: the desk agent then reads it and merges it
// into the article or keeps it beside it, as for any note. A reply that failed gets
// "Try again" in its place (10-failed-replies.js).
const NOTE_MAX = 24000;
function noteFromReply(text) {
  const clean = text.replace(/\r/g, "").trim();
  const lines = clean.split("\n");
  const heading = lines.find((l) => /^#{1,3}\s/.test(l));
  const first = (heading || lines.find((l) => l.replace(/[#>*\-\s\d.|]+/, "").trim().length > 3) || t("an.write"))
    .replace(/^[#>*\-\s\d.]+/, "").replace(/[*_`]/g, "").trim();
  // A link at the end of a sentence keeps no trailing full stop or comma.
  const urls = (clean.match(/https?:\/\/[^\s)\]>"'|]+/g) || []).map((u) => u.replace(/[.,;:!?]+$/, ""));
  // The bottom line, where the answer has one, is the note's gist.
  const bottom = clean.split(/\n{2,}/).find((p) => /^\**\s*(bottom line|verdict|in short|conclusion)\b/i.test(p.replace(/^#+\s*/, "")));
  const gist = (bottom || "").replace(/^[#*\s]*(bottom line|verdict|in short|conclusion)\s*:?\**\s*:?\s*/i, "").replace(/[*_`]/g, "").trim();
  const kind = /deep.?check|fact.?check|verif|likely|unlikely|can.t tell/i.test(clean.slice(0, 600) + gist) ? "factcheck" : "analysis";
  return { kind, title: first.slice(0, 200), body: clean.slice(0, NOTE_MAX), cut: clean.length > NOTE_MAX,
    links: [...new Set(urls)].slice(0, 20).map((url) => ({ url })), distilled: gist.slice(0, 600) };
}
// Each chat belongs to the page it began on: its story, or the front page and the day.
// page-side-agent keeps the chats (nsweb:chats); this site keeps, apart, which page
// each one began on (nsweb:chatPages), names the chat after it, and sends a chat's
// review note only to its own story. Chats from before this list have no page, so
// they get no button rather than a guess.
const CHAT_PAGES = "nsweb:chatPages";
const oldChats = new Set();
function chatPages() {
  try { return JSON.parse(localStorage.getItem(CHAT_PAGES) || "{}") || {}; } catch (_) { return {}; }
}
function saveChatPages(m) {
  const keep = Object.entries(m).sort((a, b) => (b[1].at || 0) - (a[1].at || 0)).slice(0, 300);
  try { localStorage.setItem(CHAT_PAGES, JSON.stringify(Object.fromEntries(keep))); } catch (_) {}
}
function chatStore() { return $("pageAgent")?.panel?.history || null; }
function pageHere() {
  const path = location.pathname;
  const id = storyIdHere();
  if (id && $("story")) return { story: id, title: (S.current && S.current.title) || "", path };
  const day = new Date().toLocaleDateString(S.lang || "en", { month: "short", day: "numeric" });
  if (path === "/") return { title: t("chat.front", { day }), path };
  const name = (document.title || "").replace(/\s*·\s*Agent News$/, "").replace(/^Agent News(:.*)?$/, "").trim();
  return { title: name ? t("chat.page", { name, day }) : t("chat.front", { day }), path };
}
/** The page the open chat began on, saving it (and naming the chat) on its first turn. */
function linkActiveChat(page) {
  const h = chatStore();
  const id = h && shownChatId(h);
  if (!id || oldChats.has(id)) return null;
  const m = chatPages();
  if (m[id]) return m[id];
  const chat = h.get(id);
  if (chat && chat.messages && chat.messages.length > 2) { oldChats.add(id); return null; }
  const p = Object.assign({}, page || turnPage || pageHere(), { at: Date.now() });
  m[id] = p;
  saveChatPages(m);
  if (p.title && h.rename(id, p.title)) $("pageAgent")?.panel?.renderHistory?.();
  return p;
}
function activeChatPage() {
  const h = chatStore();
  const id = h && shownChatId(h);
  if (!id) return null;
  return chatPages()[id] || null;
}
function watchChats(pa) {
  const app = assistantPanel()?.querySelector("#agent-app");
  // A chat reopened from the list: one with no saved page is from before, so it stays unlinked.
  if (app && !app.dataset.chatWatch) {
    app.dataset.chatWatch = "1";
    app.addEventListener("psa-load-chat", (ev) => {
      const id = ev.detail?.chat?.id;
      if (id && !chatPages()[id] && (ev.detail.chat.messages || []).length) oldChats.add(id);
      setTimeout(refreshPubRows, 0);
    });
  }
  const h = chatStore();
  keepFailures(h);
  const id = h && h.activeId();
  const c = id && h.get(id);
  if (c && (c.messages || []).length && !chatPages()[id]) oldChats.add(id);
  if (!pa.dataset.chatWatch) {
    pa.dataset.chatWatch = "1";
    pa.addEventListener("psa-turn", () => setTimeout(linkActiveChat, 0));
  }
}

const SENT_NOTES = "nsweb:sentNotes";
function sentNotesMap() {
  try { return JSON.parse(localStorage.getItem(SENT_NOTES) || "{}") || {}; } catch (_) { return {}; }
}
function noteHash(s) {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); }
  return (h >>> 0).toString(36);
}
function noteSentKey(storyId, text) {
  const n = noteFromReply(text);
  return (storyId || "") + ":" + noteHash(n.title + "\n" + n.body);
}
function isNoteSent(key) { return !!sentNotesMap()[key]; }
function markNoteSent(key) {
  const m = sentNotesMap();
  m[key] = Date.now();
  const keep = Object.entries(m).sort((a, b) => (b[1] || 0) - (a[1] || 0)).slice(0, 500);
  try { localStorage.setItem(SENT_NOTES, JSON.stringify(Object.fromEntries(keep))); } catch (_) {}
}

function storyIdHere() {
  const s = $("story");
  return (s && s.dataset.id) || (S.current && S.current.id) || "";
}
async function sendAsNote(text, row, storyId) {
  const id = storyId || "";
  const status = row.querySelector(".note");
  const btn = row.querySelector("button");
  if (!id) { status.textContent = t("an.sendNoStory"); return; }
  const sentKey = noteSentKey(id, text);
  if (isNoteSent(sentKey)) { btn.textContent = t("an.sent"); btn.disabled = true; return; }
  if (!S.me.signedIn && !S.cfg.visitorNotes) { status.replaceChildren(t("an.signin"), " ", byAgent()); return; }
  const n = noteFromReply(text);
  btn.disabled = true;
  status.textContent = t("an.sending");
  const payload = { kind: n.kind, section: "", title: n.title, body: n.body, links: n.links, distilled: n.distilled, model: (assistantModel() || "").slice(0, 80), lang: S.lang };
  const submitNote = async (hdrs) => {
    const res = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/analyses", payload, hdrs);
    AN_CACHE.id = null;
    markNoteSent(sentKey);
    btn.textContent = t("an.sent");
    btn.disabled = true;
    status.textContent = t(n.cut ? "an.sentCut" : "an.sentNote", { n: NOTE_MAX.toLocaleString() });
    if (S.current && S.current.id === id) loadNotes(id, S.current).catch(() => {});
    if (res && res.id && $("note-" + res.id)) { railTab("notes"); }
  };
  try {
    await submitNote();
  } catch (e) {
    if (e && e.status === 402) status.replaceChildren(tipBoxFor402(e, submitNote));
    else status.textContent = why(e);
    btn.disabled = false;
  }
}
/** After another chat is opened: drop the buttons drawn for the last one. */
function refreshPubRows() {
  const msgs = $("ns-msgs");
  if (!msgs) return;
  msgs.querySelectorAll(".pub-row").forEach((r) => r.remove());
  msgs.querySelectorAll(".ns-msg[data-pub]").forEach((m) => { delete m.dataset.pub; });
  if (reconsider) reconsider();
}
let publishHooked = false;
let reconsider = null;
function publishButtons() {
  if (publishHooked) return;
  const msgs = $("ns-msgs");
  if (!msgs) return;
  publishHooked = true;
  const consider = (m) => {
    const next = m.nextElementSibling;
    if (m.dataset.pub || (next && next.classList.contains("pub-row"))) return;
    if (m.classList && m.classList.contains("ns-error")) { m.dataset.pub = "1"; retryRow(m); return; }
    if (!isAnswer(m)) return;
    const text = domToMd(m) || m.innerText || "";
    if (text.length < 300) return;
    // The story this chat began on, never the page open now.
    const p = linkActiveChat() || activeChatPage();
    if (!p || !p.story) return;
    m.dataset.pub = "1";
    const row = el("div", { class: "pub-row" });
    const here = storyIdHere() === p.story;
    const sent = isNoteSent(noteSentKey(p.story, text));
    const btn = el("button", { type: "button", class: "btn-t", "data-icon": "check", text: sent ? t("an.sent") : t("an.fromChat"),
      disabled: sent || null, onclick: () => sendAsNote(domToMd(m) || text, row, p.story) });
    const noteEl = sent
      ? el("span", { class: "note", "aria-live": "polite", text: t("an.sentNote", { n: NOTE_MAX.toLocaleString() }) })
      : el("span", { class: "note", "aria-live": "polite" }, here ? t("an.fromChatNote") : t("an.fromChatOther"), " ", t("an.noteFor"), " ",
          nav("/story/" + encodeURIComponent(p.story), p.title || t("an.thatStory")));
    row.append(btn, noteEl);
    m.after(row);
  };
  reconsider = () => msgs.querySelectorAll(".ns-msg").forEach(consider);
  new MutationObserver((list) => {
    for (const r of list) {
      const m = r.target.nodeType === 1 ? r.target.closest(".ns-msg") : r.target.parentElement && r.target.parentElement.closest(".ns-msg");
      if (m) consider(m);
      for (const n of r.addedNodes) if (n.nodeType === 1 && n.classList.contains("ns-msg")) consider(n);
    }
  }).observe(msgs, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["class"] });
  reconsider();
}

/** Open the drawer, load the runtime the first time, and put `prefill` in the chat box. */
// The runtime's ⚙ Developer button shows the execution trace. On a narrow screen it
// sits below the chat, so bring it into view when it is switched on.
let devHooked = false;
function devTraceInView() {
  if (devHooked) return;
  devHooked = true;
  document.addEventListener("click", (ev) => {
    if (!ev.target.closest || !ev.target.closest("#ns-devtoggle")) return;
    setTimeout(() => {
      const app = $("agent-app");
      const dev = app && app.dataset.dev === "true" && app.querySelector(".ns-dev");
      if (dev) dev.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }, 50);
  });
}

// Open the assistant and send `prompt` at once, as a starter does.
async function askAssistant(prompt) {
  const engine = await openAssistant(prompt);
  const input = $("ns-input"), send = $("ns-send");
  if (!engine || !input || !send) return false;
  input.value = prompt;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  send.click();
  return true;
}

function syncStickyOffsets() {
  const mast = document.querySelector(".mast");
  const dosTabs = document.querySelector(".dos-tabs");
  const root = document.documentElement.style;
  if (mast) root.setProperty("--mast-h", Math.floor(mast.getBoundingClientRect().height) + "px");
  if (dosTabs && dosTabs.offsetParent !== null) {
    root.setProperty("--dos-tabs-h", Math.floor(dosTabs.getBoundingClientRect().height) + "px");
  } else {
    root.setProperty("--dos-tabs-h", "0px");
  }
}

async function openAssistant(prefill, opts) {
  const pa = await ensurePageAgent();
  if (!pa) return null;
  const example = !!(opts && opts.example);
  ownAiExample(example);
  const engine = await pa.open(prefill || "");
  if (engine) { S.engine = engine; withPageNote(engine); }
  if (example && pa.panel) pa.panel.settings(true, $("ownAi")?.querySelector("summary") || null);
  return engine;
}

// The assistant drawer's worked example: improving a story's signals with your
// own AI over MCP, filled in for the story on screen.
function ownAiExample(open) {
  const box = $("ownAi");
  if (!box) return;
  const id = (S.current && S.current.id) || "STORY_ID";
  const url = mcpUrl();
  const status = el("span", { class: "note", "aria-live": "polite" });
  const block = (label, text) => el("div", { class: "ex" }, el("div", { class: "ex-h" }, el("b", { text: label }),
    el("button", { class: "ghost", text: t("ex.copy"), onclick: () => copy(text, status, t("agent.copied")) })), el("pre", {}, el("code", { text })));
  const cli = `claude mcp add --transport http agent-news ${url}`;
  const conf = JSON.stringify({ mcpServers: { "agent-news": { type: "http", url } } }, null, 2);
  const ask = t("ex.ask", { id });
  const call = JSON.stringify({ name: "improve_story", arguments: {
    id, section: "provenance", title: t("ex.callTitle"), body: t("ex.callBody"),
    links: [{ url: "https://tineye.com/search?url=…", title: "TinEye" }, { url: "https://web.archive.org/web/2025/https://example.org/photo", title: "Archive" }],
    model: "claude-opus-5-5" } }, null, 2);
  box.replaceChildren(
    el("summary", {}, ico("agent"), " ", t("ex.title")),
    el("p", { class: "note", text: t("ex.intro") }),
    el("ol", { class: "ex-steps" },
      el("li", {}, el("p", { text: t("ex.s1") }), block("Claude Code", cli), block(t("ex.otherClients"), conf),
        el("p", { class: "note", text: t("ex.key") })),
      el("li", {}, el("p", { text: t("ex.s2") }), block(t("ex.youSay"), ask)),
      el("li", {}, el("p", { text: t("ex.s3") }), el("ul", { class: "note" }, el("li", { text: t("ex.s3a") }), el("li", { text: t("ex.s3b") }), el("li", { text: t("ex.s3c") }))),
      el("li", {}, el("p", { text: t("ex.s4") }), block(t("ex.itSends"), call)),
      el("li", {}, el("p", { text: t("ex.s5") }))),
    el("p", { class: "note", text: t("ex.ours") }),
    status);
  if (open) {
    box.open = true;
    box.scrollIntoView({ block: "start" });
  }
}

async function boot() {
  // Everything the first view needs is asked for at once, not one after another.
  const guess = initialLang();
  if (guess !== "en") loadDict(guess);
  const meP = api("GET", "/api/me").catch(() => ({ signedIn: false }));
  // The front page's edition too, in the language the reader most likely reads.
  if (location.pathname === "/") S.edPre = { lang: guess, p: api("GET", "/api/edition?lang=" + guess).catch(() => null) };
  const [cfg, en] = await Promise.all([api("GET", "/api/config").catch(() => null), loadDict("en")]);
  if (!cfg) { $("main").textContent = "The news service is not reachable right now. Please try again in a minute."; return; }
  S.cfg = cfg;
  // Without English, labels would show as their keys ("nav.front"): ask once more.
  S.en = Object.keys(en).length ? en : await loadDict("en");
  await setLang(guess, false);
  $("langTop").replaceChildren(langSelect(true));
  $("discX").addEventListener("click", () => { $("discP").hidden = true; });
  $("topicsMore").addEventListener("click", () => $("topics").scrollBy({ left: 200, behavior: "smooth" }));
  $("topics").addEventListener("scroll", topicsMore, { passive: true });
  window.addEventListener("resize", () => { topicsMore(); syncStickyOffsets(); });
  requestAnimationFrame(syncStickyOffsets);
  $("discF").addEventListener("submit", findDiscuss);
  $("askBtn").hidden = false;
  iconizing();
  ANAgentPill.mount();
  selectionBar();
  askBtnBusy();
  const q = new URLSearchParams(location.search);
  if (q.has("state") && (q.has("code") || q.has("error"))) {
    if (q.get("state").startsWith("bcp.")) { await openAssistant(""); return; }
    // Back in this tab (when the sign-in tab was blocked): the chat says it connected,
    // or the assistant opens its settings with the reason.
    try { if (sessionStorage.getItem("connect-llm-provider-pending-v1")) openAssistant(""); } catch (_) {}
  } else {
    ensurePageAgent();
  }
  await Promise.all([loadTrends(), meP.then((me) => { S.me = me; renderAccount(); })]);
  $("ver").replaceChildren(...versionLine());
  route();
  playLogo();
  setInterval(checkVersion, 5 * 60 * 1000);
  document.addEventListener("visibilitychange", () => { if (!document.hidden) checkVersion(); });
  // Follow each new edition and trend refresh without a reload.
  setInterval(async () => {
    await loadTrends();
    if (location.pathname === "/") front(); else renderTopics("");
  }, 15 * 60 * 1000);
}

boot();
// ── agents at work ───────────────────────────────────────────────────────────
//
// Who works right now, and what the agents did when the reader called them:
// - a small bar with the faces of every agent at work: in the corner of the page, and at
//   the top of the assistant while that is open, so it is always in view;
// - under each question in the assistant, a card with every agent that took part, what each
//   did, step by step, and what failed. The Agent Log (12-agent-runs.js) and the story keep it
//   to look at later.
//
// The agents of a call run in this browser: their work comes from the assistant's trace
// (static/agent/agent-run.js) and is kept in this browser only. The site's own agents run on
// the server: GET /api/agents/now says who works on what. Only what really ran is shown.
(function () {
  const FACES = {
    agent_desk: "knowitallus", skeptic: "contrarius", fact_checker: "nuancius", triangulation: "nuancius", science_desk: "pedantus",
    translator: "polyglottus", translate: "polyglottus", polyglottus: "polyglottus",
    edition: "lastminutus", builds: "lastminutus", reviewer: "rejectus", review: "rejectus", newsroom: "insomnius",
    repair: "insomnius", "repair-desk": "insomnius", fixitus: "insomnius",
  };
  const ALL = ["knowitallus", "contrarius", "nuancius", "pedantus", "polyglottus", "lastminutus", "rejectus", "insomnius"];
  const isRepair = (raw) => ["repair", "repair-desk", "newsroom:repair-desk", "fixitus"].includes(String(raw || "").toLowerCase());
  /** The character of an agent, by its module's name; "" for one that has none, such as a partner's. */
  function mapAgent(raw) {
    const k = String(raw || "").toLowerCase();
    return ALL.includes(k) ? k : k.startsWith("newsroom:") ? "insomnius" : FACES[k] || "";
  }

  // The agents' tools in a reader's words: the key of run.t.* for each.
  const TOOLS = {
    page: ["website_get_current_view", "website_get_front_page"], story: ["website_get_story"], search: ["website_search_stories"],
    claim: ["website_check_claim"], evidence: ["website_deep_check"], notes: ["website_get_analyses", "website_get_comments", "mcp_get_comments"],
    trends: ["website_get_trends", "website_read_feed"], partners: ["website_get_partners"], term: ["website_lookup_term"],
    coverage: ["website_find_coverage"], job: ["website_check_job"], open: ["website_open_page"], newstory: ["website_discuss_story"],
    ask: ["website_ask_story"], comment: ["website_post_comment"], note: ["website_add_analysis"], fix: ["website_improve_story"],
    sources: ["mcp_get_sources"], method: ["mcp_analysis_method"], reviews: ["mcp_fact_checks"], papers: ["mcp_find_papers", "mcp_scholar_papers"],
    web: ["mcp_read_page"], links: ["mcp_archived_copy", "mcp_check_links"], log: ["mcp_get_story_log", "mcp_get_agent_log", "mcp_list_agents"],
    translation: ["mcp_translation_source", "mcp_add_translation", "mcp_add_text_translation", "mcp_translate_with_site"], rewrite: ["mcp_rewrite_story"],
    site: ["website_ask_agent"],
  };
  const TOOL_KEY = Object.fromEntries(Object.entries(TOOLS).flatMap(([k, xs]) => xs.map((x) => [x, k])));
  const HIDDEN = ["render_cruse"]; // it draws the answer's own forms
  const toolText = (name) => TOOL_KEY[name] ? t("run.t." + TOOL_KEY[name]) : t("run.t.other", { tool: String(name).replace(/^(website|mcp)_/, "").replace(/_/g, " ") });

  // ── the calls kept in this browser ──
  // The assistant's "Clear all chats" removes every key that starts like this one.
  const KEY = "nsweb-chat:agent_news:runs";
  const KEEP = 30, POLL = 10000, BEAT = 5000, LOST = 20000;
  const TAB = (() => {
    try {
      const id = sessionStorage.getItem("an-tab") || Math.random().toString(36).slice(2);
      sessionStorage.setItem("an-tab", id);
      return id;
    } catch (_) { return "tab"; }
  })();
  let live = null; // the call this page is running (AgentRun)
  let runs = []; // the records, oldest first; the live one is among them
  let site = { working: [], last: [] };
  let open = false, root = null, btn = null, pop = null, shown = "", popped = "", kept = false, leaving = 0, saveTimer = 0, drawTimer = 0;

  /** A call that nobody runs any more: its page was closed or loaded again before the answer. */
  function cutOff(r) {
    for (const a of r.agents) if (a.ms === null) { a.state = "stopped"; a.now = ""; a.ms = Math.max(0, (r.beat || a.at) - a.at); }
    r.state = "cut";
    r.ms = Math.max(0, (r.beat || r.at) - r.at);
    return r;
  }
  function read() {
    try {
      const xs = JSON.parse(localStorage.getItem(KEY) || "[]");
      return (Array.isArray(xs) ? xs : []).filter((r) => r && r.v === 1 && Array.isArray(r.agents));
    } catch (_) { return []; }
  }
  /** Take in the kept calls. One still marked as working belongs to another tab, or was cut off. */
  function load() {
    const mine = live && live.record;
    const xs = read().filter((r) => !mine || r.id !== mine.id);
    for (const r of xs) if (r.state === "working" && (r.tab === TAB || Date.now() - (r.beat || 0) > LOST)) cutOff(r);
    runs = (mine ? [...xs, mine] : xs).sort((a, b) => a.at - b.at).slice(-KEEP);
  }
  /** Keep the calls, with those that other tabs kept since (`only`: these and no others). */
  function save(only) {
    clearTimeout(saveTimer);
    saveTimer = 0;
    if (!only) {
      const all = new Map(runs.map((r) => [r.id, r]));
      for (const r of read()) if (!all.has(r.id) || (r.beat || 0) > (all.get(r.id).beat || 0)) all.set(r.id, r);
      runs = [...all.values()].sort((a, b) => a.at - b.at).slice(-KEEP);
    }
    for (let xs = runs; ; xs = xs.slice(Math.ceil(xs.length / 2))) {
      try { localStorage.setItem(KEY, JSON.stringify(xs)); kept = true; return; }
      catch (_) { if (xs.length < 2) return; } // no room: keep the newer half
    }
  }
  /** The record changed: show it now, and keep it soon. */
  function changed(now) {
    if (now) save(); else if (!saveTimer) saveTimer = setTimeout(save, 800);
    if (!drawTimer) drawTimer = setTimeout(() => { drawTimer = 0; draw(); }, 60);
  }

  // ── who works now ──
  const running = () => runs.filter((r) => r.state === "working");
  const nameOf = (a) => a.kind === "partner" ? a.name || a.host : mapAgent(a.a) || String(a.a).replace(/_/g, " ");
  const faceOf = (a) => a.kind === "partner" ? "" : mapAgent(a.a);
  const siteName = (raw) => isRepair(raw) ? "fixitus" : mapAgent(raw) + (raw.startsWith("newsroom:") ? " · " + raw.slice(9) : "");
  /** Every agent at work: {key, face, name, since, doing, by, story}. */
  function working() {
    const mine = running().flatMap((r) => r.agents.map((a, i) => ({ a, i, r })).filter(({ a }) => a.ms === null).map(({ a, i, r }) => ({
      key: r.id + ":" + i, face: faceOf(a), name: nameOf(a), since: a.at, doing: doing(a), by: a.by >= 0 ? t("run.by", { name: nameOf(r.agents[a.by]) }) : t("run.byYou"), story: r.story })));
    // An agent of the site that this reader asked (13-ask-an-agent.js) is one agent, not two.
    const asked = new Set(running().flatMap((r) => r.agents.filter((a) => a.ms === null && a.now === "website_ask_agent").map((a) => faceOf(a) + ":" + (r.story ? r.story.id : ""))));
    return [...mine, ...site.working.filter((w) => !asked.has(mapAgent(w.agent) + ":" + w.story)).map((w) => ({ key: w.agent + ":" + w.story + ":" + w.since, face: mapAgent(w.agent), name: siteName(w.agent), since: w.since * 1000 + site.skew,
      doing: w.agent === "builds" ? t("run.building") : "", by: "", story: w.story || w.title ? { id: w.story, title: w.title } : null }))];
  }
  const doing = (a) => a.state === "asking" ? t("run.s.asking") : a.now === "model" ? t("run.thinking") : a.now && !HIDDEN.includes(a.now) ? toolText(a.now) : "";

  // ── drawing ──
  const dark = () => document.documentElement.getAttribute("data-theme") !== "light";
  const face = (id, cls) => id ? el("img", { class: "ag-face " + (cls || ""), src: `/brand/agent-${id}-${dark() ? "dark" : "light"}.svg`, alt: "", width: "22", height: "22" })
    : el("span", { class: "ag-face ag-partner " + (cls || ""), "aria-hidden": "true" }, ico("globe"));
  const span = (ms) => { const s = Math.max(0, Math.round(ms / 1000)); return s < 60 ? s + "s" : Math.floor(s / 60) + "m " + (s % 60) + "s"; };
  // The seconds of who works now: `tick` counts them on without drawing the rest again.
  const clock = (since) => el("span", { class: "ag-time", "data-since": since, "aria-hidden": "true", text: span(Date.now() - since) });
  /** When, short: the time alone for the last day. */
  const when = (secs) => Date.now() / 1000 - secs < 86400 ? new Date(secs * 1000).toLocaleTimeString(S.lang, { hour: "numeric", minute: "2-digit" }) : date(secs, true);
  /** The same to the second, to put things in order by. */
  const stamp = (ms, day = true) => new Date(ms).toLocaleString(S.lang, { ...(day ? { month: "short", day: "numeric" } : {}), hour: "2-digit", minute: "2-digit", second: "2-digit" });
  const storyLink = (s) => !s ? null : s.id ? nav("/story/" + encodeURIComponent(s.id), s.title || t("run.aStory")) : s.title ? el("span", { text: s.title }) : null;
  const badge = (state) => el("span", { class: "lbadge " + ({ working: "info", asking: "warn", done: "ok", failed: "bad", stopped: "warn", declined: "", skipped: "" }[state] || ""), text: t("run.s." + state) });

  /** What an agent did, as one line for each kind of thing: how often, and what failed. */
  function didList(a) {
    const by = new Map();
    for (const d of a.did) {
      if (HIDDEN.includes(d.t)) continue;
      const k = d.label || toolText(d.t), x = by.get(k) || { n: 0, failed: 0, declined: 0, why: "" };
      by.set(k, { n: x.n + d.n, failed: x.failed + d.failed, declined: x.declined + d.declined, why: d.why || x.why });
    }
    return [...by].map(([what, x]) => el("li", { class: x.failed ? "bad" : null }, what + (x.n > 1 ? " ×" + x.n : ""),
      x.failed ? " · " + t("run.toolFailed", { n: x.failed }) + (x.why ? " (" + x.why + ")" : "") : null, x.declined ? " · " + t("run.toolDeclined") : null));
  }
  // ── what happened, in order ──
  /** One step: {at, ok, ms}, what it was, and what is under it. */
  const stepRow = (s, head, ...more) => el("li", { class: s.ok === false ? "bad" : null }, el("time", { class: "ag-time", datetime: new Date(s.at).toISOString(), text: stamp(s.at, false) }),
    el("div", {}, el("p", {}, head, s.ms ? el("span", { class: "ag-time", text: " " + span(s.ms) }) : null), ...more));
  /** Every step of a call, including server-side rejectus note reviews. */
  function steps(r) {
    const text = (s) => {
      const name = r.agents[s.a] ? nameOf(r.agents[s.a]) : "";
      if (s.k === "start") return t("run.k.start", { name });
      if (s.k === "end") return name + ": " + t("run.s." + s.state);
      return name + ": " + (s.k === "model" ? t("run.k.asked", { model: s.m }) : s.label || toolText(s.t));
    };
    const raw = (k, x) => x ? el("p", { class: "note run-io" }, t(k) + " ", el("code", { text: x })) : null;
    const rows = (r.steps || []).filter((s) => !HIDDEN.includes(s.t)).map((s) => ({
      at: s.at || 0,
      node: stepRow({ at: s.at, ok: s.no ? true : s.k === "end" ? s.state === "done" : s.ok, ms: s.ms }, text(s),
        s.why ? el("p", { class: "run-err", text: s.why }) : s.no ? el("p", { class: "note", text: t("run.toolDeclined") }) : null, raw("run.k.in", s.in), raw("run.k.out", s.out)),
    }));
    for (const n of r.notes || []) {
      rows.push({
        at: n.at || 0,
        node: stepRow({ at: n.at, ok: n.state !== "declined" }, "rejectus: " + t("run.note." + n.state),
          n.why ? el("p", { class: n.state === "declined" ? "run-err" : "note", text: n.why }) : null),
      });
    }
    return rows.sort((a, b) => a.at - b.at).map((x) => x.node);
  }
  /** A call's steps, closed until the reader wants them, and the call as JSON. */
  function record(r, isOpen) {
    const status = el("span", { class: "note", "aria-live": "polite" });
    const xs = steps(r);
    return [xs.length ? el("details", { class: "run-raw run-all", open: isOpen }, el("summary", { text: t("run.steps") }), el("ol", { class: "run-steps" }, xs)) : null,
      r.state === "working" ? null : el("div", { class: "row tight wrap" }, el("button", { type: "button", class: "btn-t", "data-icon": "copy", text: t("run.copyJson"),
        onclick: () => copy(JSON.stringify(r, null, 2), status, t("run.copied")) }), status)];
  }
  function agentRow(a, r) {
    let depth = 0;
    for (let p = a.by; p >= 0 && depth < 3; p = r.agents[p].by) depth++;
    const id = faceOf(a), partner = a.kind === "partner", did = didList(a);
    const now = a.ms === null ? doing(a) : "";
    return el("li", { class: "run-agent d" + depth },
      face(id, a.ms === null ? "on" : ""),
      el("div", { class: "run-a" },
        el("p", { class: "run-h" }, el("b", { text: nameOf(a) }), badge(a.state), a.ms === null ? clock(a.at) : a.ms ? el("span", { class: "ag-time", text: span(a.ms) }) : null),
        el("p", { class: "note", text: [partner ? t("run.partner") + (a.host && a.host !== nameOf(a) ? " · " + a.host : "") : id ? t("pill.role." + id) : "", a.by >= 0 ? t("run.by", { name: nameOf(r.agents[a.by]) }) : t("run.byYou")].filter(Boolean).join(" · ") }),
        now ? el("p", { class: "run-now", text: t("run.now", { what: now }) }) : null,
        did.length ? el("ul", { class: "run-did" }, did) : a.state === "done" && !partner ? el("p", { class: "note", text: t("run.nothing") }) : null,
        partner && a.asked ? el("p", { class: "note", text: t("run.asked", { text: a.asked }) }) : null,
        a.said ? el("p", { class: "run-said", text: t("run.said", { name: a.by >= 0 ? nameOf(r.agents[a.by]) : "", text: a.said }) }) : null,
        a.error ? el("p", { class: "run-err", text: a.error }) : null));
  }
  function noteRow(n) {
    const why = n.why ? " " + n.why : "";
    return el("li", { class: "run-agent d1" }, face("rejectus", n.state === "waiting" ? "on" : ""),
      el("div", { class: "run-a" }, el("p", { class: "run-h" }, el("b", { text: "rejectus" }), badge(n.state === "waiting" ? "working" : "done")),
        el("p", {}, t("run.note." + n.state) + why)));
  }
  /** Who took part in a call: those that ran, without an agent that was never started. */
  const took = (r) => r.agents.filter((a) => a.state !== "skipped" && a.state !== "declined");
  function title(r) {
    const xs = took(r), one = xs.length === 1, name = one ? nameOf(xs[0]) : "";
    if (!xs.length) return t(r.state === "working" ? "run.starting" : "run.none1");
    if (r.state === "working") return one ? t("run.working1", { name }) : t("run.working", { n: xs.length });
    return one ? t("run.done1", { name }) : t("run.done", { n: xs.length });
  }
  /** What a call's card says, drawn again whenever the call moves on. The card itself stays, open or closed as the reader left it. */
  function fill(card, r, where) {
    const failed = r.agents.filter((a) => a.state === "failed").length + r.agents.reduce((n, a) => n + a.did.reduce((m, d) => m + d.failed, 0), 0);
    const all = card.querySelector(".run-all");
    card.replaceChildren(
      el("summary", {},
        el("span", { class: "ag-stack" }, took(r).slice(0, 4).map((a) => face(faceOf(a), a.ms === null ? "on" : ""))),
        el("span", { class: "run-title" }, el("b", { text: title(r) }),
          where === "chat" ? null : el("span", { class: "note", text: "“" + r.q + "” · " + when(r.at / 1000) })),
        r.state === "failed" ? badge("failed") : r.state === "cut" ? badge("stopped") : failed ? el("span", { class: "lbadge warn", text: t("run.failures", { n: failed }) }) : null,
        r.state === "working" ? clock(r.at) : r.state === "cut" ? null : el("span", { class: "ag-time", text: span(r.ms || 0) })),
      el("div", { class: "run-body" },
        where === "log" && r.story ? el("p", {}, storyLink(r.story)) : null,
        el("ol", { class: "run-agents" }, r.agents.map((a) => agentRow(a, r)), (r.notes || []).map(noteRow)),
        r.state === "failed" ? el("p", { class: "run-err", text: t("run.failed") + (r.error && !r.agents.some((a) => a.error === r.error) ? " " + r.error : "") }) : null,
        r.state === "cut" ? el("p", { class: "run-err", text: t("run.cut") }) : null,
        r.agents.length === 1 && r.state === "done" ? el("p", { class: "note", text: t("run.alone", { name: nameOf(r.agents[0]) }) }) : null,
        r.models.length ? el("p", { class: "note", text: t("run.model", { list: r.models.map((m) => m.m + " (" + t("run.calls", { n: m.n }) + ")").join(", ") }) }) : null,
        record(r, !!(all && all.open))));
  }
  const cards = new Map(); // element → {id, where, was: what it shows}
  const sign = (r) => JSON.stringify([r.state, r.agents, r.notes, (r.steps || []).length, S.lang, dark()]);
  function card(r, where, isOpen) {
    const c = el("details", { class: "run-card", "data-run": r.id, open: !!isOpen });
    fill(c, r, where);
    cards.set(c, { id: r.id, where, was: sign(r) });
    return c;
  }

  function draw() {
    if (!root) return;
    const now = working();
    // In the assistant, once they are done: who worked on its last question, also with the answer scrolled over the card.
    const past = !now.length && root.classList.contains("in-panel") && runs.filter((r) => r.chat && r.chat === chatNow()).slice(-1)[0];
    const words = now.length ? now.length === 1 ? now[0].name : t("pill.many", { n: now.length }) : running().length ? t("run.starting") : past ? title(past) : t("pill.idle");
    btn.classList.toggle("is-active", now.length > 0);
    btn.setAttribute("aria-expanded", String(open));
    btn.title = t("pill.label");
    btn.replaceChildren(...[
      el("span", { class: "ag-stack" }, now.length ? now.slice(0, 4).map((w) => face(w.face, "on")) : past && took(past).length ? took(past).slice(0, 4).map((a) => face(faceOf(a))) : face("insomnius", "off"), now.length > 4 ? el("span", { class: "ag-more", text: "+" + (now.length - 4) }) : null),
      el("span", { class: "agent-pill-name", text: words }),
      now.length ? clock(Math.min(...now.map((w) => w.since))) : null,
      el("span", { class: "agent-pill-chev", "aria-hidden": "true" }),
    ].filter(Boolean));
    pop.hidden = !open;
    const pops = open ? JSON.stringify([now, site.last, runs.length, S.lang, dark()]) : "";
    if (open && pops !== popped) pop.replaceChildren(...popup(now));
    popped = pops;
    const msgs = $("ns-msgs"), near = msgs && live && msgs.scrollHeight - msgs.scrollTop - msgs.clientHeight < 80;
    for (const [c, x] of cards) {
      const r = runs.find((y) => y.id === x.id);
      if (!c.isConnected || !r) { if (!r) c.remove(); cards.delete(c); continue; }
      const is = sign(r);
      if (is !== x.was) { x.was = is; fill(c, r, x.where); }
    }
    if (msgs) inChat(msgs);
    if (near) msgs.scrollTop = msgs.scrollHeight;
    onStory();
    // Tell the Agent Log page (07-dossier-rail.js) when somebody started or stopped.
    const who = JSON.stringify([now.map((w) => w.key), site.last.map((l) => l.at)]);
    if (who !== shown) { shown = who; window.dispatchEvent(new CustomEvent("an-agents")); }
  }
  function popup(now) {
    const row = (faceId, name, more, end) => el("li", {}, face(faceId), el("div", {}, el("p", { class: "run-h" }, el("b", { text: name }), end), more));
    const ended = (l) => el("span", { class: "ag-time", text: when(l.at) });
    const last = runs.filter((r) => r.state !== "working").slice(-1)[0];
    return [
      el("p", { class: "agent-pill-sub", text: t("pill.now") }),
      now.length ? el("ul", { class: "ag-now" }, now.map((w) => row(w.face, w.name,
        [el("p", { class: "note", text: [w.face ? t("pill.role." + w.face) : t("run.partner"), w.by].filter(Boolean).join(" · ") }),
          w.doing ? el("p", { text: t("run.now", { what: w.doing }) }) : null, w.story ? el("p", {}, storyLink(w.story)) : null], clock(w.since))))
        : el("p", { class: "note", text: t("pill.none") }),
      last || site.last.length ? el("p", { class: "agent-pill-sub", text: t("pill.recent") }) : null,
      last ? el("ul", { class: "ag-now" }, el("li", {}, el("span", { class: "ag-stack" }, took(last).slice(0, 3).map((a) => face(faceOf(a)))),
        el("div", {}, el("p", { class: "run-h" }, el("b", { text: title(last) }), ended({ at: last.at / 1000 })), el("p", {}, nav("/agent-log#calls", t("run.see")))))) : null,
      site.last.length ? el("ul", { class: "ag-now" }, site.last.slice(0, 5).map((l) => row(mapAgent(l.agent), siteName(l.agent),
        [el("p", {}, t("run.r." + l.result), l.story || l.title ? ": " : null, storyLink(l.story || l.title ? { id: l.story, title: l.title } : null)),
          l.reason || l.run ? el("p", { class: "note" }, l.reason ? globalThis.ANAgentRuns.reason(l.reason) + " " : null, l.run ? nav("/agent-log#" + l.run, t("run.steps")) : null) : null], ended(l)))) : null,
      el("p", {}, nav("/agent-log", t("pill.log"))),
    ].filter(Boolean);
  }

  /** The chat that is open, by its id in the assistant's list (11-story-chats.js); "" before it has one. */
  function chatNow() { const h = chatStore(); return (h && shownChatId(h)) || ""; }

  // ── a call's card, in the chat, right under its question ──
  const own = (b) => { const c = b.cloneNode(true); c.querySelectorAll(".ns-msg-meta, .ns-queue-tag").forEach((x) => x.remove()); return c.textContent.replace(/\s+/g, " ").trim(); };
  const questions = () => [...document.querySelectorAll("#ns-msgs .ns-msg.user")].filter((b) => !b.classList.contains("ns-steering-message"));
  /** The question as the record keeps it (AgentRun clips it). */
  const same = (r, text) => (!r.chat || r.chat === chatNow()) && (r.q === text || (r.q.endsWith("…") && text.startsWith(r.q.slice(0, -1))));
  const cardOf = (msgs, id) => msgs.querySelector(`.run-card[data-run="${CSS.escape(id)}"]`);
  function attach(b, r) {
    const old = b.dataset.run && cardOf(b.parentElement, b.dataset.run);
    if (old) old.remove();
    b.dataset.run = r.id;
    b.after(card(r, "chat", r.state === "working" || r.state === "failed"));
  }
  /** Give the questions of a chat opened again their cards back, the newest first. */
  function inChat(msgs) {
    const asked = questions().filter((b) => !b.dataset.run).reverse();
    const free = asked.length ? [...runs].reverse().filter((r) => !cardOf(msgs, r.id)) : [];
    for (const b of asked) {
      const text = own(b), i = free.findIndex((r) => same(r, text));
      if (i >= 0) attach(b, free.splice(i, 1)[0]);
    }
    // A question that left the chat (asked again, or a new chat) takes its card with it.
    for (const c of msgs.querySelectorAll(".run-card")) if (!msgs.querySelector(`.ns-msg.user[data-run="${CSS.escape(c.dataset.run)}"]`)) c.remove();
  }

  /** On a story: who works on it now, or what the agents did here when the reader last called them. */
  function onStory() {
    const box = $("storyAgents");
    if (!box) return;
    const id = box.dataset.story;
    const now = working().filter((w) => w.story && w.story.id === id);
    const last = runs.filter((r) => r.story && r.story.id === id && Date.now() - r.at < 86400000).slice(-1)[0];
    const is = JSON.stringify([now.map((w) => w.key), last && last.id, S.lang, dark()]);
    if (box.dataset.is === is) return;
    box.dataset.is = is;
    const others = now.filter((w) => !last || !w.key.startsWith(last.id + ":"));
    box.replaceChildren(...[
      others.length ? el("p", { class: "story-now" }, el("span", { class: "ag-stack" }, others.map((w) => face(w.face, "on"))), t("run.storyNow", { names: others.map((w) => w.name).join(", ") })) : null,
      last ? card(last, "story", false) : null,
    ].filter(Boolean));
    box.hidden = !box.firstChild;
  }

  /** Delete the calls kept here, but one still running. */
  function forget() { runs = runs.filter((r) => live && !live.done && r === live.record); save(true); draw(); }

  // ── following ──
  /** Follow every call the assistant's engine makes, with AgentRun (static/agent/agent-run.js). */
  function follow(engine, AgentRun) {
    if (!engine || !engine.trace || !AgentRun || engine._agentsFollowed) return;
    engine._agentsFollowed = true;
    engine.trace.addEventListener("event", (e) => {
      try {
        const ev = e.detail;
        // The browser drops the running requests of a page that is left, and the assistant takes
        // that for a failed provider. The call stays "working" as kept, and the next page says it was cut off.
        if (Date.now() - leaving < 5000) return;
        if (ev.kind === "run" && ev.phase === "start" && !(live && !live.done)) {
          const b = questions().pop();
          live = new AgentRun(ev, { question: b ? own(b) : "", story: storyIdHere() && S.current && S.current.id === storyIdHere() ? { id: S.current.id, title: S.current.title } : null, path: location.pathname });
          Object.assign(live.record, { tab: TAB, beat: Date.now(), chat: chatNow() });
          runs.push(live.record);
          if (b) attach(b, live.record);
          return changed(true);
        }
        if (!live || !live.handle(ev)) return;
        if (live.done) live.record.beat = Date.now();
        changed(live.done);
      } catch (x) { console.error("The agents' work isn't shown", x); }
    });
  }
  /** The assistant's own word on the turn: an answer it refused after the run counts as failed. */
  function turned(d) {
    const r = live && live.record;
    if (!r || r.state === "working") return;
    // The turn is saved by now: a new chat has its id.
    setTimeout(() => { if (r.chat !== chatNow() && !r.chat) { r.chat = chatNow(); save(); } }, 0);
    if (r.state !== "done" || !d || !d.error || d.reply) return;
    r.state = "failed";
    r.error = String(d.error.message || d.error).split("\n")[0].slice(0, 220);
    changed(true);
  }
  /** A note published during a call: the site's reviewing agent reads it next, on the server. */
  function published(e) {
    if (!live || live.done || !e.detail || e.detail.id == null) return;
    live.record.notes.push({ story: e.detail.story, id: e.detail.id, state: "waiting", at: Date.now(), why: "" });
    changed(true);
  }
  async function decisions(all) {
    for (const r of runs) for (const n of r.notes || []) {
      const age = Date.now() - n.at;
      if (n.state !== "waiting" || age > (all ? 86400000 : 600000)) continue;
      try {
        const { changes } = await api("GET", "/api/stories/" + encodeURIComponent(n.story) + "/revisions");
        const c = (changes || []).filter((x) => x.analysis === n.id && ["merged", "declined"].includes(x.kind)).pop();
        if (!c) continue;
        n.state = c.kind;
        n.why = String(c.detail || "").slice(0, 400);
        changed(true);
      } catch (_) { /* asked again at the next look */ }
    }
  }
  async function look() {
    if (document.visibilityState === "hidden") return;
    let next = { working: [], last: [], skew: 0 };
    try {
      const d = await api("GET", "/api/agents/now");
      next = { working: d.working || [], last: d.last || [], skew: Date.now() - d.at * 1000 };
    } catch (_) { /* not known: nobody is shown as working */ }
    // The clocks differ by a little each time: only a real difference moves the times shown.
    if (site.skew !== undefined && Math.abs(site.skew - next.skew) < 3000) next.skew = site.skew;
    site = next;
    draw();
    decisions(false);
  }
  function tick() {
    for (const s of document.querySelectorAll(".ag-time[data-since]")) s.textContent = span(Date.now() - Number(s.dataset.since));
    if (live && !live.done && Date.now() - live.record.beat > BEAT) { live.record.beat = Date.now(); save(); }
    // "Clear all chats" in the assistant clears these too.
    if (kept && runs.length) {
      let gone = false;
      try { gone = localStorage.getItem(KEY) === null; } catch (_) { /* no storage */ }
      if (gone) { runs = live && !live.done ? [live.record] : []; kept = false; draw(); }
    }
    // Another tab's call whose page went away.
    const lost = running().filter((r) => !(live && r === live.record) && Date.now() - (r.beat || 0) > LOST);
    if (lost.length) { lost.forEach(cutOff); changed(true); }
  }

  /** The bar sits at the top of the open assistant, and in the corner of the page when that is closed. */
  function place() {
    const head = document.body.classList.contains("an-assistant-open") && document.querySelector(".psa-panel .psa-chat-pane > .psa-head");
    root.classList.toggle("in-panel", !!head);
    const app = $("agent-app");
    // A chat opened again gets its cards once the assistant has drawn it.
    if (app && !app.dataset.agentCards) { app.dataset.agentCards = "1"; app.addEventListener("psa-load-chat", () => setTimeout(draw, 0)); }
    if (head) { if (head.nextElementSibling !== root) head.after(root); }
    else if (root.parentElement !== document.body) document.body.append(root);
    draw();
  }

  function mount() {
    if (root || !document.body) return;
    const shut = () => { if (open) { open = false; draw(); } };
    btn = el("button", { type: "button", class: "agent-pill-btn", "data-noicon": "", "aria-controls": "agentPillPop", "aria-expanded": "false", title: t("pill.label"), onclick: () => { open = !open; draw(); } });
    pop = el("div", { class: "agent-pill-pop", id: "agentPillPop", role: "region", "aria-label": t("pill.label"), hidden: true });
    root = el("div", { class: "agent-pill", id: "agentPill" }, btn, pop);
    document.body.append(root);
    document.addEventListener("click", (e) => { if (open && !e.composedPath().includes(root)) shut(); else if (e.target.closest && e.target.closest(".agent-pill a")) shut(); });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape" && open) { e.stopPropagation(); shut(); btn.focus(); } }, true);
    document.addEventListener("visibilitychange", look);
    for (const k of ["beforeunload", "pagehide"]) window.addEventListener(k, () => { leaving = Date.now(); });
    window.addEventListener("storage", (e) => { if (e.key === KEY || e.key === null) { load(); draw(); } });
    window.addEventListener("agent-news:analysis", published);
    load();
    if (runs.length) save();
    draw();
    look().then(() => decisions(true));
    setInterval(look, POLL);
    setInterval(tick, 1000);
  }

  /** Record a direct browser-side agent task (e.g. story translation by polyglottus) outside the chat trace. */
  function startTask({ agent, q, story, path, model }) {
    const at = Date.now();
    const id = "t" + at.toString(36) + "-" + Math.random().toString(36).slice(2, 7);
    const row = { a: agent, kind: "site", name: "", host: "", by: -1, state: "working", at, ms: null, now: "", did: [], said: "", error: "" };
    const rec = {
      v: 1, id, q: String(q || "").slice(0, 300), story: story || null, path: path || location.pathname,
      at, ms: null, state: "working", error: "", agents: [row], models: [], notes: [],
      steps: [{ at, k: "start", a: 0 }], tab: TAB, beat: at, chat: "",
    };
    const addModel = (m) => {
      if (!m) return;
      const cur = rec.models.find((x) => x.m === m);
      if (cur) cur.n++; else rec.models.push({ m, n: 1 });
    };
    if (model) addModel(model);
    runs.push(rec);
    changed(true);
    return {
      model: (m) => { addModel(m); changed(false); },
      step: (tool, ok = true, why = "", label = "") => {
        const tAt = Date.now();
        row.now = tool;
        const d = row.did.find((x) => x.t === tool && (x.label || "") === label);
        if (d) { d.n++; if (!ok) { d.failed++; if (why) d.why = why; } }
        else row.did.push({ t: tool, n: 1, failed: ok ? 0 : 1, declined: 0, why, ...(label ? { label } : {}) });
        rec.steps.push({ at: tAt, k: "tool", a: 0, t: tool, ok, ...(why ? { why } : {}), ...(label ? { label } : {}) });
        rec.beat = tAt;
        changed(false);
      },
      done: (ok, error = "") => {
        if (rec.state !== "working") return;
        const end = Date.now();
        const state = ok ? "done" : "failed";
        const msg = ok ? "" : String((error && error.message) || error || "").split("\n")[0].slice(0, 220);
        row.state = state;
        row.ms = Math.max(0, end - row.at);
        row.now = "";
        row.error = msg;
        rec.state = state;
        rec.ms = Math.max(0, end - rec.at);
        rec.error = msg;
        rec.beat = end;
        rec.steps.push({ at: end, k: "end", a: 0, state, ms: row.ms, ...(msg ? { why: msg } : {}) });
        changed(true);
      },
    };
  }

  /** The site's agent `raw` at work now, or undefined. */
  const at = (raw) => site.working.find((w) => w.agent === raw);
  globalThis.ANAgentPill = { mount, follow, turned, place, draw, forget, startTask, calls: () => runs, card, at, look, mapAgent, siteName, storyLink, face, badge, clock, span, stamp, stepRow, TOOL_KEY, HIDDEN };
})();

// ── replies that failed ──────────────────────────────────────────────────────
//
// page-side-agent 0.5.0 saves a failed turn in its list of chats with the error as the
// assistant's answer (history.js recordTurn). Opened again from that list, a chat showed
// "HTTP 401 …" as an answer: with the review note button under it, and read by the model
// as its own words. The package already draws a saved message marked `failed` as an error
// and keeps it from the model; it only never sets the mark. So this site sets it: on each
// failed turn as it is saved, and once, before the assistant starts, on those saved before.

// The errors page-side-agent 0.5.0 writes (llm.js, provider-error.js, provider-http-error.js):
// the only way to tell them in chats saved before they were marked. An answer could quote
// one, so they count only at the very start of a message.
const ERROR_REPLY = /^(?:⚠️\s*)?(?:The AI provider(?: at \S+)? [^\n]{1,80}\(HTTP \d{3}\)\.|Couldn’t connect to the (?:local )?AI router |An AI provider key is required for |A model is required for |The agent turn ended without a result\.|[^\n]*\nHTTP \d{3}\n|(?:network error|Load failed|Failed to fetch)$)/;
function isErrorReply(text) { return ERROR_REPLY.test(String(text || "").trim()); }
/** An error in plain words: without the provider's raw reply, which follows its status on a line of its own. */
function plainError(text) {
  const all = String(text || "").trim();
  return all.replace(/^⚠️\s*/, "").replace(/\nHTTP \d{3}\n[^]*$/, "").trim() || all;
}

/** Mark the error at `i` in a saved chat, and the question it answers, as failed. */
function markFailed(messages, i) {
  const m = messages[i];
  if (!m || m.role === "user") return false;
  m.failed = true;
  m.text = plainError(m.text);
  if (messages[i - 1] && messages[i - 1].role === "user") messages[i - 1].failed = true;
  return true;
}

/** From now on, the chat list `h` (ChatHistoryStore) keeps a failed turn as failed. */
function keepFailures(h) {
  if (!h || h.keepsFailures) return;
  h.keepsFailures = true;
  const record = h.recordTurn.bind(h);
  h.recordTurn = (turn = {}) => {
    const failed = !!turn.error && !turn.reply;
    const saved = record(failed ? Object.assign({}, turn, { error: plainError(turn.error) }) : turn);
    if (failed) editChat(h, saved.id, (c) => markFailed(c.messages, c.messages.length - 1));
    return saved;
  };
}
function editChat(h, id, change) {
  const data = h._read();
  const chat = data.chats.find((c) => c.id === id);
  if (chat && change(chat)) h._write(data);
  return chat || null;
}

/** Mark the errors saved before this: in the list of chats, and in the open chat the runtime keeps for a reload. */
function repairSavedErrors(store) {
  const edit = (key, change) => {
    try {
      const data = JSON.parse(store.getItem(key) || "null");
      if (data && change(data)) store.setItem(key, JSON.stringify(data));
    } catch (_) {}
  };
  const errorAt = (m) => m && m.role !== "user" && !m.failed && isErrorReply(m.text);
  edit("nsweb:chats", (data) => {
    let n = 0;
    for (const c of data.chats || []) (c.messages || []).forEach((m, i) => { if (errorAt(m) && markFailed(c.messages, i)) n++; });
    return n;
  });
  let keys = [];
  try { keys = Object.keys(store).filter((k) => /^nsweb-chat:[^:]*$/.test(k)); } catch (_) {}
  for (const key of keys) edit(key, (data) => {
    let n = 0;
    (data.log || []).forEach((m, i) => { if (errorAt(m) && markFailed(data.log, i)) n++; });
    // What the model reads of the chat: neither the error nor the question it answered.
    const h = data.history || [];
    const kept = h.filter((m, i) => {
      const next = h[i + 1];
      return !(m.role === "assistant" ? isErrorReply(m.content) : next && next.role === "assistant" && isErrorReply(next.content));
    });
    if (kept.length < h.length) { data.history = kept; n++; }
    return n;
  });
}

/**
 * Why a turn that ended without an error still has no whole answer, as a key of the
 * language files, or "". The runtime takes both of these for a finished answer:
 * - a reply with nothing in it, and no form or private note either;
 * - a stream that closed before the model said why it stopped (finish_reason), or that
 *   says it stopped on an error. Read from the front agent's last model call.
 */
function unfinished(result, events, maxSteps = 12) {
  const r = result || {};
  const ends = events.filter((e) => e.phase === "end");
  const front = new Set(ends.filter((e) => e.kind === "agent" && e.isTopFrontMan).map((e) => e.id));
  const calls = ends.filter((e) => e.kind === "model_call" && front.has(e.parent));
  const last = calls[calls.length - 1];
  if (!String(r.text || "").trim() && !r.presentation && !(r.privateData || []).length) {
    if (last && !last.mock && (calls.length >= maxSteps || last.finishReason === "tool_calls" || (last.toolCalls || []).length > 0)) {
      return "ask.stepLimit";
    }
    return "ask.emptyReply";
  }
  return last && !last.mock && (!last.finishReason || last.finishReason === "error") ? "ask.cutReply" : "";
}

/** Take the last turn out of what the model reads next: its answer, and the question(s) before it. */
function forgetLastTurn(engine, before) {
  const h = [...(engine.history || [])];
  h.pop();
  while (h.length && h[h.length - 1].role === "user" && !before.includes(h[h.length - 1])) h.pop();
  engine.history = h;
}

// Bubbles of the chat that are the assistant's but no answer: errors, the steps, a reply
// still being written, the visitor's private values, the site's own job cards.
const NO_ANSWER = ["ns-error", "ns-steps-msg", "ns-streaming", "ns-private-note", "site-job"];
/** Whether a bubble is a finished answer of the assistant. */
function isAnswer(m) {
  if (!m.classList || !m.classList.contains("bot") || m.dataset.welcome === "true" || m.dataset.greeting === "true") return false;
  if (NO_ANSWER.some((c) => m.classList.contains(c))) return false;
  // The runtime puts data-debug on an answer when its turn ended well, and data-restored on
  // those of a chat it opens again. The half of an answer whose turn then failed has neither,
  // nor has a warning about the settings.
  return !!m.dataset.debug || m.dataset.restored === "true";
}

/** A failed reply's question, and the bubbles of that turn (the question, its steps, what was written, the error). */
function failedTurn(m) {
  const nodes = [m];
  for (let n = m.previousElementSibling; n; n = n.previousElementSibling) {
    if (!n.classList.contains("ns-msg") || n.classList.contains("site-job") || n.dataset.welcome === "true") continue;
    if (n.classList.contains("user")) {
      nodes.push(n);
      if (n.classList.contains("ns-steering-message")) continue;
      const own = n.cloneNode(true);
      own.querySelectorAll(".ns-msg-meta, .ns-queue-tag").forEach((x) => x.remove());
      return { question: own.textContent.trim(), nodes };
    }
    if (isAnswer(n) || n.classList.contains("ns-error")) break;
    nodes.push(n);
  }
  return { question: "", nodes };
}

/** Under a failed reply: ask the same question again, or open the assistant's settings. */
function retryRow(m) {
  const { question } = failedTurn(m);
  const pa = $("pageAgent");
  const row = el("div", { class: "pub-row" },
    question ? el("button", { type: "button", class: "btn-t", "data-icon": "refresh", text: t("job.retry"), onclick: () => retryFailed(m) }) : null,
    el("button", { type: "button", class: "btn-t", "data-icon": "gear", text: t("ask.settings"), onclick: () => pa?.panel?.settings(true, $("ns-byok")) }));
  m.after(row);
}

/**
 * Ask a failed question again, in place of the failed try: it leaves the page, the saved
 * chat and what a reload brings back, and the question goes out as if just typed, with the
 * settings of now.
 */
function retryFailed(m) {
  const input = $("ns-input"), send = $("ns-send"), msgs = $("ns-msgs");
  const { question, nodes } = failedTurn(m);
  if (!question || !input || !send || !msgs || document.querySelector('.ns-inputbar[data-turn-active="true"]')) return false;
  const h = chatStore();
  const chat = h && shownChatId(h) ? editChat(h, shownChatId(h), (c) => dropFailed(c.messages, question)) : null;
  if (m.nextElementSibling && m.nextElementSibling.classList.contains("pub-row")) nodes.push(m.nextElementSibling);
  nodes.forEach((n) => n.remove());
  if (chat) {
    // The runtime's own copy of the chat changes only by loading one. It draws the chat
    // again, without the steps and sources under each answer, so put the page's own back.
    const kept = [...msgs.children];
    assistantPanel()?.querySelector("#agent-app")?.dispatchEvent(new CustomEvent("psa-load-chat", { detail: { chat } }));
    msgs.replaceChildren(...kept);
  }
  const draft = input.value;
  input.value = question;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  send.click();
  if (draft.trim()) input.value = draft;
  return true;
}
/** Take the last failed try of `question` out of a saved chat's messages. */
function dropFailed(messages, question) {
  for (let i = messages.length - 1; i >= 0; i--) {
    if (messages[i].role !== "user" || messages[i].text !== question || !messages[i].failed) continue;
    messages.splice(i, messages[i + 1] && messages[i + 1].failed && messages[i + 1].role !== "user" ? 2 : 1);
    return true;
  }
  return false;
}

// ── one chat per story ───────────────────────────────────────────────────────
//
// Opening the assistant on a story brings back that story's own chat, or a new one with
// the suggested questions when the story was never discussed. The reader can make more
// chats by hand, and the others stay in the list.
//
// page-side-agent holds one open chat in two places: the list of chats (nsweb:chats, whose
// activeId is the open one) and the runtime's own copy (nsweb-chat:…, what a reload brings
// back and what the model reads). They change together only once the runtime is up. Changed
// before that, the list said "this story" while the panel drew the chat of another one, and
// its answers were saved, and offered as review notes, under the wrong story.

// The story whose chat was last put up. A reader who then opens another chat keeps it
// until the page changes.
let chatFor = "";
// The chat this tab shows. activeId is shared by every tab, so it can be another tab's.
let shownChat = "";
// The page the running question was asked on: the reader may move on before the answer.
let turnPage = null;
// The assistant itself opened the page: its conversation comes along.
let carryChat = false;

function turnActive() { return !!document.querySelector('.ns-inputbar[data-turn-active="true"]'); }
function storyInPath(path) {
  const m = String(path || "").split(/[?#]/)[0].match(/^\/story\/(.+?)(?:\/history)?$/);
  if (!m) return "";
  try { return decodeURIComponent(m[1]); } catch (_) { return m[1]; }
}
/** The story of the page: the one drawn, or the one still loading. */
function storyOfPage() { return $("story") ? storyIdHere() : storyInPath(location.pathname); }
function shownChatId(h) { return shownChat && h.get(shownChat) ? shownChat : h.activeId(); }

/** After each page drawn, and each time the panel opens: the page's own chat and jobs. */
function followPage() {
  placeJobs();
  const here = storyOfPage();
  if (here !== chatFor) chatFor = "";
  if (!here) { carryChat = false; return; }
  if (!$("story")) return;
  if (carryChat) { carryChat = false; chatFor = here; return; }
  if (chatFor !== here && assistantOpen()) ensureStoryChat($("pageAgent"));
}

function ensureStoryChat(pa) {
  const h = chatStore();
  const story = $("story") ? storyIdHere() : "";
  // Before the runtime is up there is nothing to change yet (psa-ready calls this again),
  // and a running turn is saved to the open chat, so it ends there first.
  if (!story || !h || !pa.engine || turnActive()) return;
  chatFor = story;
  const pages = chatPages();
  const own = (c) => !!c && !!pages[c.id] && pages[c.id].story === story;
  const open = h.get(shownChatId(h));
  if (own(open) && (shownChat || drawnAs(open))) { shownChat = open.id; return; }
  keepUnsaved(h);
  // The story's chat used last. Else a chat made here for a story and never used, or a new one.
  let chat = own(open) ? open : h.list().find(own);
  if (!chat) {
    const page = Object.assign(pageHere(), { at: Date.now(), auto: true });
    const spare = h.list().find((c) => !(c.messages || []).length && (!pages[c.id] || pages[c.id].auto));
    const id = (spare || h.create(page.title || undefined)).id;
    editChat(h, id, (c) => { c.updatedAt = page.at; if (page.title) c.title = page.title.slice(0, 80); return true; });
    setChatPage(id, page);
    chat = h.get(id);
  }
  showChat(pa, h, chat);
}

function setChatPage(id, page) {
  const m = chatPages();
  m[id] = page;
  saveChatPages(m);
  oldChats.delete(id);
}

/** Put a saved chat in the panel, keeping what is typed in the box. */
function showChat(pa, h, chat) {
  const app = pa.panel.q("#agent-app");
  if (!app) return;
  h.setActive(chat.id);
  pa.panel.root.dataset.historyOpen = "false";
  // The private values of one conversation don't follow into another.
  pa.engine.resetHistory?.();
  app.dispatchEvent(new CustomEvent("psa-load-chat", { detail: { chat } }));
  pa.panel.renderHistory?.();
}

/** The runtime's own copy of the open chat, as kept for a reload. */
function openLog() {
  try {
    const key = Object.keys(localStorage).find((k) => /^nsweb-chat:[^:]*$/.test(k));
    return (JSON.parse((key && localStorage.getItem(key)) || "{}").log || []).filter(Boolean);
  } catch (_) { return []; }
}
const waiting = (e) => e.state === "waiting" || e.state === "pending";
const asked = (e) => e.role === "user" && !e.steering;
/** Whether what the runtime brought back after a load is this chat. */
function drawnAs(chat) {
  const log = openLog();
  const story = chatPages()[chat.id]?.story || "";
  if (log.some((e) => asked(e) && waiting(e) && storyInPath(e.page) !== story)) return false;
  const drawn = log.filter((e) => asked(e) && !waiting(e)).map((e) => String(e.text || "").trim());
  const saved = (chat.messages || []).filter((m) => m.role === "user").map((m) => String(m.text || "").slice(0, 12000).trim());
  // The runtime keeps only the end of a long chat.
  const n = log.length >= 60 ? Math.min(drawn.length, saved.length) : Math.max(drawn.length, saved.length);
  return !n || JSON.stringify(drawn.slice(-n)) === JSON.stringify(saved.slice(-n));
}

/**
 * Before another chat takes the runtime's place: save what only the runtime holds. A question
 * asked before a model was chosen goes to its story's chat, to be asked again from there; a
 * conversation older than the list of chats becomes a chat of the list.
 */
function keepUnsaved(h) {
  if (shownChat && !document.querySelector("#ns-msgs .ns-msg-retry")) return;
  const log = openLog();
  const known = new Set(h.list().flatMap((c) => (c.messages || []).filter((m) => m.role === "user").map((m) => String(m.text || "").slice(0, 12000).trim())));
  const old = [];
  log.forEach((e, i) => {
    const text = String(e.text || "").trim();
    if (!asked(e) || !text || known.has(text)) return;
    const at = e.at || Date.now();
    if (waiting(e)) {
      // One still "pending" may be running in another tab.
      if (e.state === "pending" && Date.now() - at < 10 * 60000) return;
      const story = storyInPath(e.page);
      const pages = chatPages();
      const its = (c) => !!c && (pages[c.id]?.story || "") === story;
      const open = h.get(shownChatId(h));
      let chat = its(open) ? open : story ? h.list().find(its) : null;
      if (!chat) {
        chat = h.create(clipText(text, 48), at);
        if (story) setChatPage(chat.id, { story, title: "", path: "/story/" + encodeURIComponent(story), at });
      }
      const why = t(e.state === "waiting" ? "ask.needModel" : "ask.cutReply");
      editChat(h, chat.id, (c) => { c.messages.push({ role: "user", text, at, failed: true }, { role: "assistant", text: why, at, failed: true }); return true; });
      return;
    }
    const mark = (m) => (m.failed ? { failed: true } : {});
    const replies = [];
    for (let k = i + 1; k < log.length && !asked(log[k]); k++) if (log[k].role !== "user") replies.push(log[k]);
    const failed = replies.some((m) => m.failed) ? { failed: true } : {};
    old.push({ role: "user", text, at, ...failed }, ...replies.map((m) => ({ role: "assistant", text: String(m.text || ""), at: m.at || at, ...mark(m) })));
  });
  if (old.length) {
    const chat = h.create(clipText(old[0].text, 48), old[0].at);
    editChat(h, chat.id, (c) => {
      c.messages = old;
      c.updatedAt = old[old.length - 1].at;
      c.preview = clipText(old[old.length - 1].text, 96);
      return true;
    });
    oldChats.add(chat.id);
  }
  askBtnBusy();
}

/** The runtime is up: keep the chat of this tab, its page and its suggested questions right. */
function watchStoryChats(pa) {
  const app = pa.panel?.q("#agent-app");
  const h = chatStore();
  if (!app || !h || app.dataset.storyChats) return;
  app.dataset.storyChats = "1";
  // A chat was put up, by this site or from the list. The runtime cleared the panel for it.
  app.addEventListener("psa-load-chat", (ev) => {
    shownChat = ev.detail?.chat?.id || "";
    drawPageStarters();
    placeJobs();
  });
  // "New chat" by hand: the runtime leaves the first bubble of a chat opened from the list.
  app.addEventListener("click", (ev) => {
    if (!ev.target.closest || !ev.target.closest("#ns-newchat")) return;
    $("ns-msgs")?.replaceChildren();
    drawPageStarters();
    jobCards = jobCards.filter((n) => !n.matches(".done, .failed"));
    shownChat = h.activeId() || "";
    linkActiveChat(pageHere());
    setTimeout(placeJobs, 0);
  }, true);
  // A turn is saved to the chat of this tab, not to the one another tab opened since.
  const record = h.recordTurn.bind(h);
  h.recordTurn = (turn) => {
    if (shownChat && h.get(shownChat)) h.setActive(shownChat);
    const saved = record(turn);
    shownChat = saved.id;
    return saved;
  };
  // The reader went to another story while the answer was written: its chat follows now.
  pa.addEventListener("psa-turn", () => {
    const done = () => { if (turnActive()) setTimeout(done, 50); else followPage(); };
    setTimeout(done, 0);
  });
}

// ── the site's job cards in the panel ────────────────────────────────────────
//
// A story's jobs (a draft, a source refresh) show in that story's chats. The rest (a
// section's news, the list of unfinished stories) shows on the other pages, never in a
// story's chat.
let jobCards = [];
function addJobCard(card, story) {
  card.dataset.story = story || "";
  jobCards.push(card);
  placeJobs();
  const msgs = $("ns-msgs");
  if (msgs && card.isConnected) msgs.scrollTop = msgs.scrollHeight;
}
function dropJobCard(card) { jobCards = jobCards.filter((c) => c !== card); card.remove(); }
function placeJobs() {
  const msgs = $("ns-msgs");
  if (!msgs) return;
  const here = storyOfPage();
  for (const c of jobCards) {
    if (here && c.dataset.story !== here) c.remove();
    else if (!c.isConnected) msgs.append(c);
  }
}
// ── every run of an agent, step by step ──────────────────────────────────────
//
// The Agent Log's list of all that the agents did, newest first: each run of the site's own
// agents (GET /api/agent-runs, src/editorial/runs.rs), and between them the calls the reader
// made (09-agent-pill.js). A run opens into its steps, each with its time to the second, why it
// ended as it did, and the same as JSON to copy. An administrator also gets what went to the
// model, what came back, the errors as they were, and the way to the run's log lines in Grafana.
(function () {
  const PAGE = 40, FIRST = 12;
  // An address such as /agent-log#run-1a2b… opens that run.
  const wanted = () => /^#run-[0-9a-f]+$/.test(location.hash) ? location.hash.slice(1) : "";
  const known = (k) => { const v = t(k); return v === k ? "" : v; };
  const P = () => globalThis.ANAgentPill;
  /** Who ran: two of the runs are the same agent's, a story and the front page. */
  const nameOf = (raw) => P().siteName(raw || "") + (raw === "builds" || raw === "edition" ? " · " + t("run.m." + raw) : "");
  const pretty = (x) => JSON.stringify(x, null, 2);

  /** Why a run ended as it did, in a reader's words. */
  const reason = (code) => code ? known("run.e." + code) || t("run.e.other") : "";
  function outcome(r) {
    if (r.result === "working") return t("run.s.working");
    if (r.result === "cut") return t("run.e.cut");
    if (r.result === "failed") return r.reason === "check" && r.why ? t("run.k.unusable", { why: r.why }) : reason(r.reason || "other");
    return t("run.r." + r.result);
  }
  const badge = (r) => P().badge(r.result === "working" ? "working" : r.result === "failed" ? "failed" : r.result === "cut" ? "stopped" : "done");

  // ── a run's steps ──
  const stage = (s) => (known("step." + s) || known("ed.step." + s) || s).replace(/…$/, "");
  const link = (u) => ext(u, u.replace(/^https?:\/\//, "").slice(0, 80));
  /** What a step was, and the lines under it. */
  function told(s) {
    const why = s.reason ? reason(s.reason) : "", again = s.again ? t("run.k.again") : "";
    switch (s.kind) {
      case "story": return [s.noteTitle ? t("run.k.note", { title: s.noteTitle }) : t("run.k.story")];
      case "read": return [t("run.k.read", { n: s.sources || 0, notes: s.notes || 0 })];
      case "slot": return [t("run.k.slot", { time: P().span(s.ms) })];
      case "model": return [t("run.k.asked", { model: s.model }), why || (s.finish === "length" ? t("run.k.short") : ""),
        s.ok ? t("run.k.size", { sent: s.sent || 0, got: s.got || 0 }) + (s.tokensOut ? " · " + t("run.k.tokens", { in: s.tokensIn, out: s.tokensOut }) : "") : ""];
      // Why it couldn't be used comes first: that is what the reader looks for.
      case "check": return why ? [why, s.why, again] : [s.why ? t("run.k.unusable", { why: s.why }) : t("run.k.check"), again];
      case "links": return [t("run.k.links", { n: s.checked || 0 }), (s.dropped || []).length ? t("run.k.dropped", { n: s.dropped.length }) : "", ...(s.dropped || []).map((d) => [link(d.url), " " + d.why])];
      case "decision": return [t(s.merged ? "run.r.merged" : "run.r.declined"), s.why];
      case "note": return [t("run.k.published", { title: s.noteTitle || "" })];
      case "stage": return [stage(s.stage) + (s.detail && s.detail.title ? ": " + s.detail.title : "")];
      case "asked": return [t("run.k.byReader")];
      case "papers": return [t("run.k.papers", { n: s.found || 0 }) + (s.query ? " “" + s.query + "”" : "")];
      case "factchecks": return [t("run.k.factchecks", { n: s.found || 0 })];
      case "log": return [t("run.k.log", { n: s.entries || 0 })];
      case "problem": return [t("run.k.problem")];
      case "repair": return [t("run.k.repair")];
      case "agent": return [t("run.k.agent", { name: nameOf(s.childAgent) }), nav("/agent-log#" + s.child, t("run.steps"))];
      default: return [s.kind];
    }
  }
  /** A long text, closed until it is asked for. */
  const long = (k, text) => text ? el("details", { class: "run-raw" }, el("summary", { text: t(k) }), el("pre", { text })) : null;
  function stepRow(s) {
    const [head, ...more] = told(s);
    return P().stepRow({ at: s.at, ok: s.ok, ms: s.kind === "model" ? s.ms : 0 }, head,
      more.filter((x) => x && x.length !== 0).map((x) => el("p", { class: "note" }, x)),
      s.error ? el("p", { class: "run-err", text: s.error }) : null,
      long("run.k.system", s.system), long("run.k.prompt", s.prompt), long("run.k.answer", s.answer));
  }

  // ── the list ──
  const site = new Map(); // id → the run as last read, with its steps once it was opened
  const rows = new Map(); // id → {node, was}
  let box = null, more = false, admin = false, grafana = "", days = 14, shown = FIRST, agents = [];
  let only = { show: "all", agent: "", story: "" }, asked = 0, timer = 0, pinned = "";

  const query = (o) => Object.entries(o).filter(([, v]) => v).map(([k, v]) => k + "=" + encodeURIComponent(v)).join("&");
  const filter = () => ({ agent: only.agent, story: only.story, result: only.show === "failed" ? "failed" : "" });
  const fits = (r) => (!only.agent || r.agent === only.agent) && (!only.story || r.story === only.story) && (only.show !== "failed" || r.result === "failed");
  const newest = (a, b) => b.at - a.at || (a.id < b.id ? 1 : -1);
  const siteRuns = () => only.show === "mine" ? [] : [...site.values()].filter((r) => fits(r) && r.id !== pinned).sort(newest);
  /** The reader's own calls that belong among the runs read so far. */
  function mine(oldest) {
    if (only.agent) return [];
    return P().calls().filter((r) => (!only.story || (r.story && r.story.id === only.story)) && (only.show !== "failed" || r.state === "failed") && r.at >= oldest);
  }
  /** Site runs and own calls in one order: {at, id, site} or {at, id, call}. */
  function all() {
    const xs = siteRuns(), oldest = more && xs.length ? xs[xs.length - 1].at : 0;
    return [...xs.map((r) => ({ at: r.at, id: r.id, site: r })), ...mine(oldest).map((r) => ({ at: r.at, id: r.id, call: r }))].sort(newest);
  }

  async function fetchPage(before) {
    const turn = ++asked;
    const d = await api("GET", "/api/agent-runs?" + query({ limit: PAGE, before, ...filter() }));
    if (turn !== asked) return false;
    admin = !!d.admin; grafana = d.grafana || ""; days = d.keptDays || days;
    // The first page again only adds to a list that goes further back.
    if (before || !site.size) more = !!d.more;
    for (const r of d.runs || []) take(r);
    return true;
  }
  /** Keep a run as it now is, and the steps it was read with before. */
  function take(r) {
    const old = site.get(r.id);
    site.set(r.id, { ...(old && old.steps ? { steps: old.steps, stale: old.stale || old.result !== r.result } : {}), ...r });
  }
  async function readSteps(id) {
    const r = await api("GET", "/api/agent-runs/" + encodeURIComponent(id));
    site.set(id, { ...r, stale: false });
    draw();
    return r;
  }

  const address = (id) => location.origin + "/agent-log#" + id;
  /** A run's log lines in Grafana, from just before it started. */
  const inGrafana = (r) => grafana + "?" + query({ "var-run": r.id, from: r.at - 60000, to: r.ms == null ? "now" : r.at + r.ms + 60000 });

  function body(r) {
    const status = el("span", { class: "note", "aria-live": "polite" });
    const share = async (what, done) => { try { await copy(await what(), status, done); } catch (e) { status.textContent = why(e); } };
    return el("div", { class: "run-body" },
      r.story || r.title ? el("p", {}, P().storyLink({ id: r.story, title: r.title })) : null,
      r.why && r.result !== "failed" ? el("p", { text: r.why }) : null,
      r.error ? el("pre", { class: "run-error", text: r.error }) : null,
      !r.steps ? el("p", { class: "note", text: t("loading") }) : r.steps.length ? el("ol", { class: "run-steps" }, r.steps.map(stepRow)) : el("p", { class: "note", text: t("run.noSteps") }),
      el("div", { class: "row tight wrap" },
        el("button", { type: "button", class: "btn-t", "data-icon": "copy", text: t("run.copyJson"), onclick: () => share(async () => pretty(await readSteps(r.id)), t("run.copied")) }),
        el("button", { type: "button", class: "btn-t", "data-icon": "link", text: t("run.copyLink"), onclick: () => share(async () => address(r.id), t("run.copied")) }),
        grafana ? ext(inGrafana(r), t("run.grafana")) : null, status));
  }
  function fill(node, r) {
    const isOpen = node.open || node.getAttribute("open") !== null;
    // What was opened inside stays open when the run moves on, and the summary keeps the focus.
    const opened = new Set([...node.querySelectorAll(".run-raw")].map((d, i) => d.open ? i : -1));
    let head = node.querySelector("summary");
    if (!head) node.append(head = el("summary"));
    for (const x of [...node.children]) if (x !== head) x.remove();
    head.replaceChildren(...[P().face(P().mapAgent(r.agent), r.result === "working" ? "on" : ""),
        el("span", { class: "run-title" }, el("b", { text: nameOf(r.agent) }), el("span", { class: "run-why", text: outcome(r) }), r.title ? el("span", { class: "note", text: r.title }) : null),
        el("span", { class: "run-end" }, badge(r), el("span", { class: "ag-time", text: P().stamp(r.at) }), r.result === "working" ? P().clock(r.at) : r.ms == null ? null : el("span", { class: "ag-time", text: P().span(r.ms) }))]);
    if (isOpen) node.append(body(r));
    [...node.querySelectorAll(".run-raw")].forEach((d, i) => { if (opened.has(i)) d.open = true; });
  }
  function row(r) {
    let x = rows.get(r.id);
    if (!x) {
      const node = el("details", { class: "run-card site-run", id: r.id });
      node.addEventListener("toggle", () => {
        const now = site.get(r.id);
        fill(node, now);
        if (node.open && (!now.steps || now.stale)) readSteps(r.id).catch((e) => { const p = node.querySelector(".run-body .note"); if (p) p.textContent = why(e); });
      });
      rows.set(r.id, x = { node, was: "" });
    }
    const is = JSON.stringify([r, S.lang, grafana, document.documentElement.getAttribute("data-theme")]);
    if (is !== x.was) { x.was = is; fill(x.node, r); }
    return x.node;
  }
  const ownRows = new Map();
  function ownRow(r) {
    // A card that left the page is no longer followed (09-agent-pill.js): it gets a new one.
    if (!ownRows.get(r.id)?.isConnected) ownRows.set(r.id, P().card(r, "log", false));
    return ownRows.get(r.id);
  }

  function filters() {
    const chip = (k) => el("button", { type: "button", class: "fchip", "data-noicon": "", "aria-pressed": String(only.show === k), text: t("run.f." + k), onclick: () => pick({ show: k }) });
    const choice = el("select", { class: "lang", "aria-label": t("run.f.agent"), onchange: (e) => pick({ agent: e.target.value }) },
      el("option", { value: "", text: t("run.f.anyAgent") }), agents.map((a) => el("option", { value: a, selected: only.agent === a, text: nameOf(a) })));
    return el("div", { class: "chips-f run-filters" }, chip("all"), chip("failed"), chip("mine"), choice,
      only.story ? el("button", { type: "button", class: "fchip", "data-noicon": "", "aria-pressed": "true", text: t("run.f.story"), onclick: () => pick({ story: "" }) }) : null);
  }
  function pick(o) {
    only = { ...only, ...o };
    shown = FIRST;
    site.clear();
    more = false;
    pinned = "";
    draw();
    load();
  }

  function draw() {
    if (!box) return;
    const list = box.querySelector(".run-list"), foot = box.querySelector(".run-foot"), top = box.querySelector(".run-top");
    const xs = all(), pin = pinned && site.get(pinned);
    const nodes = [...(pin ? [row(pin)] : []), ...xs.slice(0, shown).map((x) => x.site ? row(x.site) : ownRow(x.call))];
    if (!nodes.length) nodes.push(el("p", { class: "note", text: t(box.dataset.state === "loading" && only.show !== "mine" ? "loading" : only.show === "mine" ? "run.mineNone" : "run.none") }));
    const same = nodes.length === list.children.length && nodes.every((n, i) => n === list.children[i]);
    if (!same) list.replaceChildren(...nodes);
    const at = JSON.stringify([only, admin, grafana, days, S.lang, agents]);
    if (top.dataset.is !== at) {
      top.dataset.is = at;
      top.replaceChildren(el("p", { class: "note", text: only.show === "mine" ? t("run.mineNote") : t("run.allNote", { n: days }) + (admin ? " " + t("run.adminNote") : "") }), filters());
    }
    const rest = xs.length > shown || (more && only.show !== "mine");
    const is = JSON.stringify([rest, xs.length > 0, only.show, S.lang]);
    if (foot.dataset.is === is) return;
    foot.dataset.is = is;
    const status = el("span", { class: "note", "aria-live": "polite" });
    foot.replaceChildren(...[
      rest ? el("button", { type: "button", class: "btn-t", "data-icon": "eye", text: t("run.more"), onclick: () => older(status) }) : null,
      xs.length ? el("button", { type: "button", class: "btn-t", "data-icon": "copy", text: t("run.copyAll"), onclick: () => copyShown(status) }) : null,
      only.show === "mine" && xs.length ? el("button", { type: "button", class: "btn-t", "data-icon": "trash", text: t("run.forget"), onclick: () => { P().forget(); ownRows.clear(); draw(); } }) : null,
      status].filter(Boolean));
  }
  async function older(status) {
    shown += FIRST;
    const xs = siteRuns();
    try { if (more && xs.length < shown) await fetchPage(xs.length ? xs[xs.length - 1].at : 0); }
    catch (e) { status.textContent = why(e); }
    draw();
  }
  /** Every run shown, with its steps, newest first. */
  async function copyShown(status) {
    const xs = all().slice(0, shown), ids = xs.filter((x) => x.site).map((x) => x.id), full = new Map();
    try {
      for (let before = 0; full.size < ids.length;) {
        const d = await api("GET", "/api/agent-runs?" + query({ steps: 1, limit: 50, before, ...filter() }));
        for (const r of d.runs || []) if (ids.includes(r.id)) full.set(r.id, r);
        if (!d.more || !d.runs.length) break;
        before = d.runs[d.runs.length - 1].at;
        if (before < xs[xs.length - 1].at) break;
      }
      await copy(pretty(xs.map((x) => x.call ? { ...x.call, kind: "your call" } : full.get(x.id) || x.site)), status, t("run.copiedN", { n: xs.length }));
    } catch (e) { status.textContent = why(e); }
  }

  /** Read the newest runs, and those that are open and still going. */
  async function load() {
    clearTimeout(timer);
    if (!box || (box.dataset.state && !box.isConnected)) return;
    if (only.show !== "mine" && document.visibilityState !== "hidden") {
      if (!site.size) box.dataset.state = "loading";
      try {
        await fetchPage(0);
        for (const r of [...site.values()]) {
          const x = rows.get(r.id);
          if (x && x.node.open && x.node.isConnected && (r.stale || r.result === "working")) await readSteps(r.id);
        }
        box.dataset.state = "ready";
      } catch (e) {
        box.dataset.state = "failed";
        if (!site.size) box.querySelector(".run-list").replaceChildren(el("p", { class: "note", text: why(e) }));
        if (!site.size) { timer = setTimeout(load, 15000); return; }
      }
    } else box.dataset.state = box.dataset.state || "ready";
    draw();
    timer = setTimeout(load, [...site.values()].some((r) => r.result === "working") ? 5000 : 20000);
  }
  /** Open the run that the address names, wherever it is in the list. */
  async function openWanted() {
    const id = wanted();
    if (!id || !box) return;
    try {
      if (!site.has(id)) { site.set(id, { ...await api("GET", "/api/agent-runs/" + id) }); pinned = id; }
      else if (!all().slice(0, shown).some((x) => x.id === id)) pinned = id;
      draw();
      const x = rows.get(id);
      x.node.open = true;
      x.node.scrollIntoView({ block: "start" });
    } catch (_) {
      box.querySelector(".run-top").append(el("p", { class: "run-err", text: t("run.gone", { n: days }) }));
    }
  }

  /**
   * The Agent Log's part with every run. The router draws it anew each time.
   * :param names: The site's agents, as GET /api/agents names them.
   */
  function section(names) {
    clearTimeout(timer);
    agents = [...names.map((n) => "newsroom:" + n), "reviewer", "builds", "edition"];
    only = { show: location.hash === "#calls" ? "mine" : "all", agent: "", story: new URLSearchParams(location.search).get("story") || "" };
    site.clear(); rows.clear(); ownRows.clear();
    shown = FIRST; more = false; pinned = "";
    box = el("section", { class: "ag", id: "everyRun", "aria-label": t("run.every") },
      el("h2", { class: "rail-h3", text: t("run.every") }), el("div", { class: "run-top" }), el("div", { class: "run-list" }), el("div", { class: "row tight wrap run-foot" }));
    draw();
    setTimeout(async () => { await load(); await openWanted(); }, 0);
    return box;
  }
  window.addEventListener("an-agents", () => { if (box && box.isConnected && box.dataset.state === "ready") load(); });
  window.addEventListener("hashchange", () => { if (box && box.isConnected) openWanted(); });

  globalThis.ANAgentRuns = { section, reason, load };
})();
// ── ask one agent by name ─────────────────────────────────────────────────────
//
// "@" in the assistant's box opens a menu of the agents that can be asked, with their faces,
// and of the partner sites. A message that names one goes to that agent alone:
// - knowitallus, contrarius, nuancius, pedantus and polyglottus run in this browser, as they do when the front
//   desk calls them (static/agent/agent_news.hocon), on the reader's own model;
// - insomnius (and each agent of the newsroom, by its own name), rejectus and lastminutus work
//   on the site: POST /api/agents/{name}/ask, followed until it is done (src/http/ask_agent.rs).
// Several of the first at once go to knowitallus, who asks each of them.
//
// page-side-agent has an "@" menu of its own, of sites only. This one draws into the same box
// right after it, with the sites it found, and takes the keys while it is open.
(function () {
  const HERE = { knowitallus: "agent_desk", contrarius: "skeptic", nuancius: "fact_checker", pedantus: "science_desk", polyglottus: "translator" };
  const SITE = ["insomnius", "rejectus", "lastminutus"];
  // This site's own entry in page-side-agent's menu (its brand, as a handle): knowitallus here.
  const OWN = "agent-news-assistant";
  const HANDLE = /(^|[^\w@])@([a-z0-9][a-z0-9_-]*)/gi;

  let newsroom = []; // the newsroom's agents that are on, by their own names
  let asked = false, known = false, said = "", after = null;
  /** Everyone who can be asked: {name, module, face, does}. */
  function all() {
    const one = (name, module) => ({ name, module, face: name, does: t("at.do." + name) });
    return [...Object.entries(HERE).map(([n, m]) => one(n, m)), ...SITE.filter((n) => n !== "insomnius" || newsroom.length || !known).map((n) => one(n, n)),
      ...newsroom.map((a) => ({ name: a.name, module: a.module, face: "insomnius", does: "insomnius · " + t("at.do.insomnius") }))];
  }
  /** Learn once who works in the newsroom. */
  async function learn() {
    if (asked) return;
    asked = true;
    try {
      const r = await api("GET", "/api/agents");
      newsroom = (r.ask || []).filter((a) => String(a.module).startsWith("newsroom:"));
      known = true;
      sync(false);
    } catch (_) { asked = false; }
  }

  /** The agents a message names, in their order, and the message without the names; null when it names none. */
  function named(text) {
    const by = new Map(all().map((a) => [a.name.toLowerCase(), a])), who = [];
    const rest = String(text || "").replace(HANDLE, (m, before, h) => {
      const a = by.get(h.toLowerCase());
      if (!a) return m;
      if (!who.includes(a)) who.push(a);
      return before;
    }).replace(/[ \t]{2,}/g, " ").replace(/^[\s,:;]+/, "").trim();
    return who.length ? { who, text: rest } : null;
  }

  // ── the menu ──
  const MENU = "ns-mention-menu", OPT = "ns-mention-opt-";
  let sites = [], menu = null; // {start, end, items, i} while it is open
  const box = () => $(MENU), input = () => $("ns-input");
  const isOpen = () => !!(menu && box() && !box().hidden && box().dataset.at);
  function shut() {
    menu = null;
    sites = [];
    const b = box(), f = input();
    if (!b || !b.dataset.at) return;
    delete b.dataset.at;
    b.hidden = true;
    b.replaceChildren();
    if (f) { f.setAttribute("aria-expanded", "false"); f.removeAttribute("aria-activedescendant"); }
  }
  function draw() {
    const b = box(), f = input();
    b.dataset.at = "1";
    b.setAttribute("aria-label", t("at.menu"));
    b.replaceChildren(...menu.items.map((x, i) => {
      const o = el("button", { type: "button", id: OPT + i, class: "ns-mention-item at-item", role: "option", "aria-selected": String(i === menu.i), "data-noicon": "", "data-handle": x.name },
        ANAgentPill.face(x.face), el("span", { class: "at-what" }, el("b", { text: "@" + x.name }), el("span", { text: x.does })));
      o.addEventListener("mousedown", (e) => e.preventDefault()); // the box keeps the focus
      o.addEventListener("click", () => put(x));
      return o;
    }));
    b.hidden = false;
    f.setAttribute("aria-expanded", "true");
    f.setAttribute("aria-activedescendant", OPT + menu.i);
    b.children[menu.i]?.scrollIntoView?.({ block: "nearest" });
  }
  /**
   * Open, follow or shut the menu, by what stands before the cursor.
   *
   * :param fresh: page-side-agent has just drawn its own list for the same words: the sites it
   *   found are in the box, and ours goes in its place.
   */
  function sync(fresh = true) {
    const f = input(), b = box();
    if (!f || !b || document.activeElement !== f) return;
    const end = typeof f.selectionStart === "number" ? f.selectionStart : f.value.length;
    const m = /(?:^|[\s([{"'])@([a-z0-9_-]*)$/i.exec(f.value.slice(0, end));
    // While a turn runs, what is typed guides it: it can't go to somebody else.
    if (!m || turnActive()) return shut();
    learn();
    const q = m[1].toLowerCase();
    if (fresh) {
      const text = (o, c) => o.querySelector(c)?.textContent || "";
      sites = b.hidden ? [] : [...b.querySelectorAll(".ns-mention-item")].filter((o) => !o.classList.contains("at-item") && o.dataset.handle !== OWN)
        .map((o) => ({ name: o.dataset.handle, face: "", does: [text(o, ".ns-mention-label"), t("run.partner")].join(" · ") }));
    }
    const starts = all().filter((a) => a.name.toLowerCase().startsWith(q)), holds = all().filter((a) => !a.name.toLowerCase().startsWith(q) && a.name.toLowerCase().includes(q));
    const items = [...starts, ...holds, ...sites];
    if (!items.length) return shut();
    const was = menu && menu.items[menu.i];
    menu = { start: end - m[1].length - 1, end, items, i: Math.max(0, was && menu.q === q ? items.findIndex((x) => x.name === was.name) : 0), q };
    draw();
  }
  function put(x) {
    const f = input(), at = menu;
    if (!f || !at) return;
    const token = "@" + x.name + " ", before = f.value.slice(0, at.start);
    f.value = before + token + f.value.slice(at.end).replace(/^ /, "");
    shut();
    f.focus();
    try { f.setSelectionRange(before.length + token.length, before.length + token.length); } catch (_) { /* not a text box */ }
    // page-side-agent keeps the draft, and shuts its own menu.
    f.dispatchEvent(new Event("input", { bubbles: true }));
  }
  const inBox = (e) => e.target && e.target.id === "ns-input";
  function keys(e) {
    if (!inBox(e) || !isOpen()) return;
    const n = menu.items.length;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") menu.i = (menu.i + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    else if ((e.key === "Enter" && !e.isComposing) || e.key === "Tab") { e.preventDefault(); e.stopImmediatePropagation(); return put(menu.items[menu.i]); }
    // Escape goes on to page-side-agent, whose own menu shuts with it, and no further.
    else { if (e.key === "Escape") setTimeout(shut, 0); return; }
    e.preventDefault();
    e.stopImmediatePropagation();
    draw();
  }
  function listen() {
    document.addEventListener("keydown", keys, true);
    for (const k of ["input", "click", "keyup"]) {
      document.addEventListener(k, (e) => {
        if (inBox(e)) { if (k !== "keyup" || !["ArrowDown", "ArrowUp", "Enter", "Tab", "Escape"].includes(e.key)) sync(); }
        else if (k === "click" && isOpen() && !box().contains(e.target)) shut();
      });
    }
  }

  // ── asking ──
  /** What the agent asked reads at this turn, after the page's own note (08-assistant-boot.js). */
  const note = () => said;
  const story = () => S.current && $("story") ? S.current.id : "";

  /** One turn of page-side-agent's engine with another of the network's agents in front. */
  async function inFront(engine, name, go) {
    // Without the network the turn fails by itself, in the engine's own words.
    if (!engine.top?.network) { try { await engine.loadTop(); } catch (_) { return go(); } }
    const net = engine.top.network;
    net.findFrontMan = () => name;
    try { return await go(); } finally { delete net.findFrontMan; }
  }

  /**
   * Run a turn that names agents.
   *
   * :param engine: page-side-agent's engine.
   * :param run: Its runTurn.
   * :param q: What `named` found.
   * :param opts: The turn's options; `agents` has the partner sites the message names.
   */
  async function ask(engine, run, q, opts) {
    const partners = Array.isArray(opts.agents) ? opts.agents : [];
    const onSite = q.who.filter((a) => !(a.name in HERE)), one = q.who.length + partners.length === 1 ? q.who[0] : null;
    after = null;
    if (!q.text) return reply(engine, opts, q, () => t("at.what", { name: q.who[0].name }));
    if (onSite.length) return one ? reply(engine, opts, q, (step) => onTheSite(one, q.text, step)) : reply(engine, opts, q, () => t("at.alone", { name: onSite[0].name }));
    const others = q.who.filter((a) => a.name !== "knowitallus");
    try {
      if (one && others.length) {
        said = `The visitor named you, @${one.name}, and talks to you directly in this chat. Your reply goes to them and not to the main assistant: write it for them, in their language, in short Markdown with links. ` +
          "\"This story\" is the story of the page. Read what you need with your tools first. When they ask for something that isn't your job, say so, and that @knowitallus, the front desk, can take it.";
        return await inFront(engine, one.module, () => run(q.text, { ...opts, agents: undefined }));
      }
      if (others.length) {
        said = "The visitor named these agents: " + others.map((a) => `@${a.name} (your tool ${a.module})`).join(", ") + ". Ask each of them, once, with what the visitor wants and the story's id, " +
          "and give each one's answer under its name, without weighing them for the visitor.";
      }
      return await run(q.text, { ...opts, agents: partners.length ? [{ host: location.host }, ...partners] : undefined });
    } finally { said = ""; }
  }

  /** A turn answered without a model here: `work` gives the text, and `step` runs a part of it as a step the reader sees. */
  async function reply(engine, opts, q, work) {
    const trace = engine.trace, origin = location.host, a = q.who[0];
    const run = trace.start("run", { origin, input: q.text, streamToken: opts._streamToken });
    const agent = trace.start("agent", { parent: run, origin, agent: a.module, network: "agent_news", invocation: "at-" + run });
    const step = async (tool, f) => {
      const s = trace.start("tool", { parent: agent, origin, tool, toolKind: "website" });
      try { const r = await f(); trace.end(s, { resultPreview: "" }); return r; } catch (e) { trace.fail(s, e); throw e; }
    };
    try {
      const text = await work(step);
      trace.end(agent, {});
      engine.history = [...(engine.history || []), { role: "user", content: `@${a.name} ${q.text}` }, { role: "assistant", content: text }].slice(-24);
      trace.end(run, { answerPreview: text.slice(0, 300) });
      return { text, turnId: run };
    } catch (e) {
      trace.fail(agent, e);
      trace.fail(run, e);
      throw e;
    }
  }

  const LONGEST = 15 * 60 * 1000, LOOK = 2000;
  /** An error of the site, in the reader's words. */
  function plain(e, name) {
    const own = { signin: "at.needModel", subscribe: "at.needModel", nostory: "at.needStory", nolink: "at.needLink", stopped: "at.stopped", length: "err.length" }[e.code];
    return new Error(own ? t(own, { name }) : String(why(e)));
  }
  /** Have an agent of the site do it, and wait for its answer. */
  async function onTheSite(a, request, step) {
    const here = story();
    if (a.name !== "lastminutus" && !here) throw plain({ code: "nostory" }, a.name);
    return step("website_ask_agent", async () => {
      let r;
      try { r = await api("POST", "/api/agents/" + encodeURIComponent(a.name) + "/ask", { request, story: here, lang: S.lang }); } catch (e) { throw plain(e, a.name); }
      if (a.name === "lastminutus") return weighing(r);
      for (const t0 = Date.now(); Date.now() - t0 < LONGEST;) {
        await new Promise((ok) => setTimeout(ok, LOOK));
        let j;
        try { j = await api("GET", "/api/jobs/" + encodeURIComponent(r.job)); } catch (_) { continue; } // the next look may get through
        if (j.status === "running") continue;
        if (!j.ask || j.ask.error) throw plain({ code: j.ask?.error?.error, message: j.ask?.error?.message || j.error, data: j.ask?.error }, a.name);
        return told(j.ask, a.name);
      }
      return t("at.slow", { name: a.name });
    });
  }
  const md = (s) => String(s || "").replace(/[[\]]/g, "").replace(/\s+/g, " ").trim();
  const link = (text, url) => /^https?:\/\/[^\s()<>]+$/.test(url || "") ? `[${md(text)}](${url})` : "";
  /** An agent's answer in Markdown: each mark it cites becomes the link behind it. */
  function told(v, name) {
    const by = new Map((v.links || []).map((l) => [l.mark, l]));
    const body = String(v.answer || "").replace(/\[([LPF]?\d{1,3}(?:\s*,\s*[LPF]?\d{1,3})*)\]/g, (_, ms) => {
      const xs = ms.split(",").map((m) => by.get(m.trim())).filter(Boolean).map((l) => link(l.title || l.mark, l.url)).filter(Boolean);
      return xs.length ? "(" + xs.join(", ") + ")" : "";
    }).replace(/ +([.,;])/g, "$1");
    const done = !v.note ? "" : v.note.published ? t("at.published") : t("at.draft");
    after = { note: done, run: v.run };
    if (v.nothing) return t("at.nothing", { name, why: body });
    return (v.note ? `**${md(v.note.title)}**\n\n` : "") + body;
  }
  /** lastminutus: the story is there already, or it is being written and has a card of its own. */
  function weighing(r) {
    const url = r.story ? location.origin + "/story/" + encodeURIComponent(r.story) : "";
    if (r.story) return t("at.exists", { story: link(r.title || r.story, url) || r.title });
    setTimeout(() => followJob({ title: t("at.weighing"), sub: r.title, start: async () => r.job, stepText: stepName, keep: { key: "build:" + r.job, kind: "build", id: "" },
      finish: (j) => j.status === "done" && j.story
        ? ["done", t("bs.done"), [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(j.story) })]]
        : ["failed", String(why({ code: j.error || "failed" }))] }), 0);
    return t("at.started", { title: r.title || "" });
  }

  /** The turn ended: under the answer, what became of it and the way to its steps. Not in the answer, which the reader may publish. */
  function turned() {
    const x = after;
    after = null;
    if (!x) return;
    setTimeout(() => {
      const m = [...document.querySelectorAll("#ns-msgs .ns-msg.bot")].filter(isAnswer).pop();
      if (m) m.after(el("p", { class: "note at-note" }, x.note ? x.note + " " : null, x.run ? nav("/agent-log#" + x.run, t("run.steps")) : null));
    }, 0);
  }

  listen();
  globalThis.ANAskAgent = { named, ask, note, turned, told, all, sync };
})();
