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

