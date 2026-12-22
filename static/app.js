// Altera News: the reader's page. No framework, no third-party code (the CSP allows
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

async function api(method, path, body) {
  const o = { method, headers: { Accept: "application/json" }, credentials: "same-origin" };
  if (method !== "GET") {
    o.headers["X-News"] = "1";
    o.headers["Content-Type"] = "application/json";
    o.body = JSON.stringify(body || {});
  }
  const r = await fetch(path, o);
  let j = {};
  try { j = await r.json(); } catch (_) {}
  if (!r.ok) {
    const e = new Error(j.message || r.statusText);
    e.code = j.error || String(r.status);
    e.status = r.status;
    e.data = j;
    throw e;
  }
  return j;
}

// Turn an API error into a sentence in the reader's language.
const ERRS = ["signin", "subscribe", "funds", "house", "housekey", "scope", "busy", "nosources", "failed", "billing",
  "unauthorized", "nohouse", "archived", "own", "fetch", "feed", "feedurl", "kind", "length", "section", "samelang", "stale", "partial", "exists", "bot", "allowance", "local"];
function why(e) {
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
  staticText();
  if (rerender) { await loadTrends(); renderAccount(); route(); }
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
  document.title = S.pageTitle ? S.pageTitle + " · Altera News" : t("site.title");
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
    ? el("a", { href: "https://github.com/alexandre-k/altera-news/commit/" + S.commit, rel: "noopener", text: short })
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

function renderTopics(active) {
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
  $("trendBar").hidden = !S.trends.length;
  if (!S.trends.length) return;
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

function renderAccount() {
  const a = clear($("acct"));
  // A green dot while the membership runs; the handle alone on a phone.
  a.append(nav("/settings", S.me.signedIn
    ? [el("span", { class: "dot" + (isMember() ? " on" : ""), "aria-hidden": "true" }),
       el("span", { class: "acct-long", text: t("acct.you", { handle: S.me.handle }) }),
       el("span", { class: "acct-short", text: S.me.handle })]
    : t("acct.signin")));
}

// ── shared pieces ──────────────────────────────────────────────────────────────

// Links for a list of source numbers: every point leads to the reporting it rests on.
// In the article body the sources are cited as numbers, [1], as in print; the
// outlet shows on hover and in the source card. Elsewhere, by name.
let compactRefs = false;
function compact(fn) { const was = compactRefs; compactRefs = true; try { return fn(); } finally { compactRefs = was; } }
function refChips(story, nums) {
  const refs = story.refs || [];
  const list = (nums || []).map((n) => [n, refs[n - 1]]).filter((x) => x[1]);
  if (!list.length) return compactRefs ? null : el("span", { class: "src gen", text: t("story.general") });
  if (compactRefs) return el("span", { class: "refs refn" }, list.map(([n, r]) => {
    const a = ext(r.url, "[" + n + "]");
    a.classList.add("ref", "refn");
    if (r.rival) a.classList.add("rival");
    a.title = refTitle(r);
    a.setAttribute("aria-label", t("art.source", { n, who: r.outlet || r.site }));
    // The design's origin tag: the source's language, when it is not the story's.
    const written = story.lang || "en";
    return r.lang && r.lang.slice(0, 2) !== written.slice(0, 2) ? [a, el("sup", { class: "otag", lang: r.lang, title: nativeName(r.lang), text: langTag(r.lang) })] : a;
  }));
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
function labelTip(x) {
  const w = weightOf(x), v = toneOf(x);
  return [w ? t("w." + w) : "", catName(x), v !== null ? t("hl.toneIs", { tone: t("tone." + (v + 2)) }) : ""].filter(Boolean).join(" · ");
}
// The design's badges: evidence weight, then the dialectical category.
function pill(cls, text, title) { return el("span", { class: "pill " + cls, title: title || null }, el("i", { "aria-hidden": "true" }), el("span", { text })); }
function pills(x) {
  const w = weightOf(x), c = catOf(x), d = deviceOf(x);
  const out = [w ? pill("p-w-" + w, t("w." + w + "Long"), t("w." + w + ".what")) : null,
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
        el("span", { class: "dos-c" + (r.rival ? " rival" : ""), text: [country(r.country), r.rival ? t("src.rival") : r.origin ? t("src.origin") : ""].filter(Boolean).join(" · ") })),
      el("span", { class: "dos-r" }, w ? el("span", { class: "dos-w p-w-" + w, text: t("w." + w) }) : null, trBtn, ext(r.url, t("dos.original")))),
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
function selectionBar() {
  selBarEl = el("div", { id: "selBar", class: "sel-bar", role: "toolbar", "aria-label": t("sel.label"), hidden: true });
  document.body.append(selBarEl);
  const picked = () => {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || !sel.rangeCount) return null;
    const text = sel.toString().replace(/\s+/g, " ").trim();
    const r = sel.getRangeAt(0);
    const node = r.commonAncestorContainer.nodeType === 1 ? r.commonAncestorContainer : r.commonAncestorContainer.parentElement;
    if (text.length < 4 || text.length > 1200 || !node || !node.closest("#story") || node.closest("input,textarea,.dossier,#assistant")) return null;
    return { text, rect: r.getBoundingClientRect() };
  };
  const ask = (key) => {
    const p = picked() || selBarEl._last;
    selBarEl.hidden = true;
    window.getSelection().removeAllRanges();
    if (!p) return;
    openAssistant(t(key, { text: p.text.slice(0, 600), title: (S.current && S.current.title) || "", id: (S.current && S.current.id) || "" }) + " " + t("sel.publish"));
  };
  // The chosen words stay marked while Research works on them, even once the
  // browser's own selection is gone (CSS Custom Highlight API where there is one).
  const mark = (range) => {
    if (!(window.CSS && CSS.highlights && window.Highlight)) return;
    if (range) CSS.highlights.set("picked", new Highlight(range.cloneRange())); else CSS.highlights.delete("picked");
  };
  const count = el("span", { class: "sel-what", "aria-live": "polite" });
  const btn = (key, icon, starter) => el("button", { type: "button", "data-icon": icon, text: t(key),
    onpointerdown: (e) => e.preventDefault(), onclick: () => ask(starter) });
  selBarEl.append(count, btn("sel.verify", "search", "sel.verifyStarter"), btn("sel.refine", "research", "sel.refineStarter"), btn("sel.fake", "eye", "sel.fakeStarter"));
  let timer = 0;
  const update = () => {
    const p = picked();
    if (!p) { selBarEl.hidden = true; if (!$("assistant") || $("assistant").hidden) mark(null); return; }
    selBarEl._last = p;
    mark(window.getSelection().getRangeAt(0));
    count.textContent = t("sel.chosen", { n: p.text.split(" ").length });
    selBarEl.hidden = false;
    const narrow = window.matchMedia("(max-width:720px)").matches;
    selBarEl.classList.toggle("sheet", narrow);
    if (narrow) { selBarEl.style.left = selBarEl.style.top = ""; return; }
    const w = selBarEl.offsetWidth, h = selBarEl.offsetHeight;
    const left = Math.max(8, Math.min(p.rect.left + p.rect.width / 2 - w / 2, window.innerWidth - w - 8));
    const top = p.rect.top - h - 10 > 8 ? p.rect.top - h - 10 : p.rect.bottom + 10;
    selBarEl.style.left = left + "px";
    selBarEl.style.top = top + "px";
  };
  document.addEventListener("selectionchange", () => { clearTimeout(timer); timer = setTimeout(update, 250); });
  window.addEventListener("scroll", () => { if (!selBarEl.hidden) update(); }, { passive: true });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") selBarEl.hidden = true; });
}

function kicker(s) {
  const n = typeof s.refs === "number" ? s.refs : (s.refs || []).length;
  const rivals = s.rivalRefs ?? (Array.isArray(s.refs) ? s.refs.filter((r) => r.rival).length : 0);
  return el("div", { class: "kick" },
    el("span", { text: t("topic." + (s.topic || "world")) }),
    s.origin && s.origin.country ? el("span", { text: t("story.origin", { c: country(s.origin.country) }) }) : null,
    n ? el("span", { text: t(n === 1 ? "story.source1" : "story.sources", { n }) }) : null,
    rivals ? el("span", { class: "rd", text: t("story.rivalSources", { n: rivals }) }) : null,
    s.kind === "discussed" ? el("span", { text: t("story.discussed") }) : null,
    s.built ? el("span", { text: date(s.built, true) }) : null);
}

function card(s) {
  return el("article", { class: "card" },
    kicker(s),
    el("h3", {}, nav("/story/" + encodeURIComponent(s.id), s.title)),
    s.dek ? el("p", { text: s.dek }) : null,
    s.question ? el("p", { class: "q-small", text: s.question }) : null);
}

function grid(list) {
  return list.length ? el("div", { class: "grid" }, list.map(card)) : el("p", { class: "empty", text: t("list.empty") });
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
  // The assistant's starter questions follow the page (a story, or the rest).
  if ($("ns-msgs")) queueMicrotask(() => { askStarters(); askStatus(); });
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

async function frontStories(content, ed) {
  const list = ed.stories || [];
  $("ed").textContent = ed.created ? t("edition.of", { when: date(ed.created, true) }) : t("edition.none");
  if (!list.length) return content.replaceChildren(el("p", { class: "empty", text: t("edition.empty") }), await discussedBlock() || "");
  const lead = leadOf(list);
  const rest = list.filter((s) => s !== lead);
  const leadBox = el("section", { class: "lead" }, kicker(lead),
    el("h1", {}, nav("/story/" + encodeURIComponent(lead.id), lead.title)),
    lead.dek ? el("p", { class: "dek", text: lead.dek }) : null);
  // The edition shows at once; readers' picks and the lead's debate follow as they come.
  const discSlot = el("div", { hidden: true });
  content.replaceChildren(...[frontIntro(ed, list), leadBox,
    list.length > 1 ? el("div", { class: "secthd" }, el("h2", { text: t("edition.more") })) : null,
    list.length > 1 ? grid(rest) : null,
    discSlot].filter(Boolean));
  const disc = discussedBlock().then((d) => { if (d) discSlot.replaceWith(d); else discSlot.remove(); });
  // The lead story shows its debate on the front page.
  try {
    const full = await api("GET", "/api/stories/" + encodeURIComponent(lead.id) + "?lang=" + S.lang);
    if (full.story.question) leadBox.append(scale(full.story, 2));
    const more = nav("/story/" + encodeURIComponent(lead.id), t("story.read"));
    more.classList.add("readmore");
    leadBox.append(el("p", {}, more));
  } catch (_) {}
  await disc;
}

// What the site does, said before the first story, and what this edition read.
function frontIntro(ed, list) {
  const refs = (s) => typeof s.refs === "number" ? s.refs : (s.refs || []).length;
  const srcs = list.reduce((a, s) => a + refs(s), 0);
  const rivals = list.reduce((a, s) => a + (s.rivalRefs || 0), 0);
  const counts = [ed.created ? t("edition.of", { when: date(ed.created, true) }) : "",
    t(list.length === 1 ? "front.story1" : "front.stories", { n: list.length }),
    srcs ? t(srcs === 1 ? "story.source1" : "story.sources", { n: srcs }) : "",
    rivals ? t("story.rivalSources", { n: rivals }) : ""].filter(Boolean).join(" · ");
  return el("section", { class: "front-intro" },
    el("p", { class: "front-motto", text: t("front.motto") }),
    el("p", { class: "front-what", text: t("front.what") }),
    el("p", { class: "front-count", text: counts }));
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
    } else if (st.stalled) {
      kids.push(el("p", { class: "note", text: t("ed.stalled", { when: date(st.next || st.at, true) }) }));
    } else if (st.step === "failed") {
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

// The motion, the best case on each side, and the strongest reply to each point.
// One argument: how it persuades, what it says, who says it and where.
function argument(st, a, reply) {
  const tags = [reply ? el("b", { class: "reply-l", text: t("story.reply") }) : null, pills(a)].filter(Boolean);
  return el("div", { class: "argb c-" + (catOf(a) || "none") + (reply ? " reb" : "") },
    tags.length ? el("div", { class: "tags" }, tags) : null,
    el("p", { class: "arg" }, hl(a, a.text)),
    el("div", { class: "byline" }, a.by ? el("span", { class: "by" }, namePic(a.by, "person", 24), a.by) : null, refChips(st, a.refs)));
}

function scale(st, max) {
  const side = (cls, title, items) => el("div", { class: "side " + cls },
    el("h3", { text: title }),
    el("ul", {}, (items || []).slice(0, max || 99).map((a) => el("li", {},
      argument(st, a, false),
      a.rebuttal && a.rebuttal.text ? argument(st, a.rebuttal, true) : null))));
  return el("div", { class: "scale" },
    el("div", { class: "q" }, st.question),
    side("a", t("story.for"), st.caseFor),
    side("b", t("story.against"), st.caseAgainst));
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
  const tr = S.trShown.has(id) ? "&tr=1" : "";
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
  const line = (...kids) => el("p", { class: "tr-line", role: "note" }, ico("globe"), " ", ...kids, " ", status);
  const part = r.translationPart && r.translationPart.of ? r.translationPart : null;
  // The rest is translated here, with the reader's model, part by part (only what is missing).
  const rest = () => el("button", { type: "button", class: "mini go", "data-icon": "research", text: t("tr.rest", { n: part.of - part.done }),
    onclick: (ev) => assistantTranslate(id, ev.currentTarget, status) });
  if (shown !== written) {
    return line(el("span", { text: t(part ? "tr.showingPart" : "tr.showing", { lang: nativeName(shown), by: trBy(r.translatedBy), done: part ? part.done : 0, of: part ? part.of : 0 }) }), " ",
      el("button", { type: "button", class: "mini", text: t("tr.original", { lang: nativeName(written) }), onclick: () => { S.trShown.delete(id); storyPage(id); } }),
      part ? [" ", rest()] : null);
  }
  const show = el("button", { type: "button", class: "mini go", text: t("tr.show"), onclick: () => { S.trShown.add(id); storyPage(id); } });
  if (r.translation === "done") return line(el("span", { text: t("tr.ready", { lang: nativeName(S.lang) }) + " " }), show);
  if (r.translation === "partial") return line(el("span", { text: t("tr.partial", { lang: nativeName(S.lang), done: part ? part.done : 0, of: part ? part.of : 0 }) + " " }), show, " ", part ? rest() : null);
  if (r.translation === "pending") return line(el("span", { text: t("tr.wait") }));
  // The language it is written in, as its flag (the words stay for screen readers and on hover).
  const said = t("tr.written", { lang: nativeName(written) });
  const pic = flagPic(written);
  if (pic) pic.classList.add("tr-flag");
  return line(pic ? el("span", { class: "tr-written", role: "img", "aria-label": said, title: said }, pic) : el("span", { text: said }), " ",
    el("button", { type: "button", class: "mini go", "data-icon": "research", text: t("tr.siteGo", { lang: nativeName(S.lang) }), title: t("tl.asstNote"),
      onclick: (ev) => assistantTranslate(id, ev.target, status) }),
    "Translator" in self ? [" ", el("button", { type: "button", class: "mini", "data-icon": "globe", text: t("tr.browserGo"), onclick: () => browserTranslate(written, S.lang, status) })] : null);
}

// The site's model, only on request; then the translation is shown.
// The model set up in the Research assistant (the reader's own provider and key,
// or the site's assistant model when none), called from this page: translations
// are made on the reader's side, never by the site's configured models.
async function assistantLlm() {
  const { AssistantMount } = await import("/agent/site.js");
  const engine = S.engine || await AssistantMount.start();
  S.engine = engine;
  const llm = engine && engine.top && engine.top.llm;
  const model = ((engine && engine.modelOverride) || (engine && engine.callerModel && engine.callerModel()) || "").trim();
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

// A story, translated with the assistant's model, then published for every reader
// of that language (kept once per language). Each part is kept as soon as it is
// translated, so nothing done is lost; a part that fails is tried again in halves
// (shorter answers fit a small model's limit), and what still fails is offered again.
async function assistantTranslate(id, btn, status) {
  if (!S.me.signedIn) { status.textContent = t("tl.signin"); return; }
  btn.disabled = true;
  const lang = S.lang;
  try {
    const m = await assistantLlm();
    status.textContent = t("tl.withModel", { m: m.model });
    const src = await api("GET", "/api/stories/" + encodeURIComponent(id) + "/translation-source?lang=" + encodeURIComponent(lang));
    const items = src.items || src.texts || [];
    const parts = [];
    let part = [], chars = 0;
    for (const x of items) {
      if (part.length && (part.length >= 20 || chars + x.text.length > 3000)) { parts.push(part); part = []; chars = 0; }
      part.push(x); chars += x.text.length;
    }
    if (part.length) parts.push(part);
    let kept = 0, failed = 0;
    translateStrings.lastError = null;
    let tick = null;
    const one = async (p) => {
      const tr = await translateStrings(m, p.map((x) => x.text), lang, null, true, (n) => tick && tick.wrote(n));
      return p.map((x, i) => ({ path: x.path, text: tr[i] }));
    };
    for (const [n, p] of parts.entries()) {
      tick = ticking(status, t("tl.part", { m: m.model, n: n + 1, of: parts.length }));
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
      await api("POST", "/api/stories/" + encodeURIComponent(id) + "/translations", { lang, sig: src.sig, model: m.model, items: done });
      kept += done.length;
    }
    if (!kept) throw translateStrings.lastError || new Error(t("tl.badReply"));
    S.trShown.add(id);
    await storyPage(id);
    if (failed) {
      const bar = document.querySelector(".tr-line .note[aria-live]");
      const e = translateStrings.lastError;
      if (bar) bar.textContent = t("tl.someFailed", { n: failed }) + (e ? " " + (e.code ? why(e) : String(e.message || e)) : "");
    }
  } catch (e) { btn.disabled = false; status.textContent = e.code ? why(e) : String(e.message || e); }
}

async function siteTranslate(id, btn, status) {
  btn.disabled = true;
  const lang = S.lang;
  let st;
  try { st = (await api("POST", "/api/stories/" + encodeURIComponent(id) + "/translate", { lang })).status; }
  catch (e) { btn.disabled = false; status.textContent = e.code === "nohouse" ? t("tr.off") : why(e); return; }
  const show = () => { S.trShown.add(id); storyPage(id); };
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

function storyHead(st, r) {
  const refs = st.refs || [];
  const countries = new Set(refs.map((x) => x.country).filter(Boolean)).size;
  const rivals = refs.filter((x) => x.rival).length;
  const origin = st.origin && st.origin.country;
  const meta = [origin ? t("story.origin", { c: country(origin) }) : "",
    refs.length ? (countries > 1 ? t("art.across", { n: refs.length, c: countries }) : t(refs.length === 1 ? "story.source1" : "story.sources", { n: refs.length })) : ""].filter(Boolean).join(" · ");
  return el("header", { class: "art-head" },
    el("div", { class: "art-kick" },
      el("span", { class: "art-topic", text: [t("topic." + (st.topic || "world")), refs.length > 1 ? t("art.checked") : ""].filter(Boolean).join(" · ") }),
      meta ? el("span", { class: "art-meta", text: meta }) : null,
      rivals ? el("span", { class: "rd", text: t("story.rivalSources", { n: rivals }) }) : null,
      r.kind === "discussed" ? el("span", { class: "art-meta", text: t("story.discussed") }) : null,
      st.built ? el("time", { class: "art-date", dateTime: new Date(st.built * 1000).toISOString(), text: date(st.built) }) : null),
    el("h1", { text: st.title }),
    st.dek ? el("p", { class: "dek", text: st.dek }) : null);
}

// What happened, as prose: a few sentences to a paragraph, the first with a drop cap.
function leadBlock(st) {
  const xs = (st.happened || []).filter((x) => x && x.text);
  if (!xs.length) return null;
  const paras = [];
  for (let i = 0; i < xs.length; i += 3) paras.push(xs.slice(i, i + 3));
  return el("section", { class: "art-lead", "aria-label": t("story.happened") },
    paras.map((group) => el("p", {}, group.map((x, i) => [i ? " " : "", hl(x, x.text), " ", refChips(st, x.refs)]))));
}

// The case for and against, two columns under the question.
function questionBlock(st) {
  if (!st.question || !(st.caseFor || []).length || !(st.caseAgainst || []).length) return null;
  const head = (cls, title, list) => {
    const a = list[0] || {};
    const w = weightOf(a), c = catName(a);
    return el("div", { class: "aq-h" }, el("span", { class: "aq-t " + cls, text: title }),
      w || c ? el("span", { class: "aq-l" + (w ? " p-w-" + w : ""), text: [w ? t("w." + w) : "", c].filter(Boolean).join(" · ") }) : null);
  };
  const side = (cls, title, list) => el("div", { class: "aq-side " + cls }, head(cls, title, list),
    list.map((a) => el("div", { class: "aq-arg" }, argument(st, a, false), a.rebuttal && a.rebuttal.text ? argument(st, a.rebuttal, true) : null)));
  return el("section", { class: "art-q" },
    el("p", { class: "art-eyebrow", text: t("art.question") }),
    el("h2", { text: st.question }),
    el("div", { class: "aq-cols" }, side("a", t("story.for"), st.caseFor), side("b", t("story.against"), st.caseAgainst)));
}

function weightPill(w) { return w ? el("span", { class: "wpill p-w-" + w, title: t("w." + w + ".what"), text: t("w." + w) }) : null; }

// Confirmed facts and disputed claims, one row each.
function recordBlock(st) {
  const rows = [];
  for (const x of st.confirmed || []) if (x && x.text) rows.push({ x, text: hl(x, x.text), w: weightOf(x), refs: x.refs,
    assess: (x.refs || []).length > 1 ? t("art.confirmedBy", { n: x.refs.length }) : t("w." + (weightOf(x) || "prior") + ".what") });
  for (const d of st.disputed || []) {
    if (!d || !d.text) continue;
    const refs = [...new Set((d.claims || []).flatMap((c) => c.refs || []))];
    const by = (d.claims || []).map((c) => c.by).filter(Boolean);
    const ws = (d.claims || []).map(weightOf).filter(Boolean);
    const w = ws.includes("high") ? "high" : ws.includes("prior") ? "prior" : ws.length ? "null" : weightOf(d);
    rows.push({ x: d, text: hl(d, d.text), w, refs, disputed: true,
      assess: [t("art.disputedBy", { who: by.join(", ") || "?" }), ...(d.claims || []).map((c) => (c.by ? c.by + ": " : "") + (c.says || ""))] });
  }
  if (!rows.length) return null;
  return el("section", { class: "art-sec" },
    el("h2", { text: t("art.record") }),
    el("p", { class: "note", text: t("art.recordIntro") }),
    el("div", { class: "tbl-wrap" }, el("table", { class: "art-tbl rec" },
      el("thead", {}, el("tr", {}, [t("art.claim"), t("art.weight"), t("art.sources"), t("art.assess")].map((h) => el("th", { scope: "col", text: h })))),
      el("tbody", {}, rows.map((row) => el("tr", { class: row.disputed ? "disp" : null },
        el("td", { class: "c-claim" }, row.text),
        el("td", {}, weightPill(row.w), row.disputed ? el("span", { class: "wpill disp", text: t("story.disputed") }) : null),
        el("td", { class: "c-src" }, refChips(st, row.refs)),
        el("td", { class: "c-as" }, Array.isArray(row.assess)
          ? [el("b", { text: row.assess[0] }), ...row.assess.slice(1).map((l) => el("div", { text: l }))]
          : row.assess)))))),
    additionsFor(st, ["facts"]));
}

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
  for (const x of (st.confirmed || []).concat(st.happened || [])) if (x && x.text) pts.push({ text: x.text, w: weightOf(x) });
  const shown = pts.filter((p) => p.w).slice(0, 3);
  const sg = (st.signals || {}).sentiment || {};
  const toned = refs.map((x) => x.tone).filter((v) => TONES.includes(v));
  const overall = TONES.includes(sg.overall) ? sg.overall : toned.length ? Math.round(toned.reduce((a, b) => a + b, 0) / toned.length) : null;
  if (shown.length || overall !== null) cols.push(el("div", { class: "strip-c" }, head("info", t("art.railWeight")),
    shown.map((p) => el("div", { class: "meter" },
      el("div", { class: "meter-h" }, el("span", { class: "meter-t", text: p.text.length > 60 ? p.text.slice(0, 58) + "…" : p.text, title: p.text }),
        el("span", { class: "p-w-" + p.w, text: t("w." + p.w) })),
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
  const parts = [madeByBlock(st, r || {}), adminDetails(id, st), sentimentBlock(id, st), languageBlock(id, st), crossBlock(st), triangulationBlock(id, st), provenanceBlock(id, st),
    temporalBlock(id, st), mediaBlock(id, st), coverageBlock(st)].filter(Boolean);
  if (!parts.length) return null;
  return el("details", { class: "art-checked", id: "checked" },
    el("summary", {}, el("span", { text: t("art.howChecked") }), el("span", { class: "note", text: t("art.checkedNote") })), ...parts);
}

function renderStory(id, r) {
  const st = r.story;
  S.trActive = !!(r.shown && r.written && r.shown !== r.written);
  S.current = { id, title: st.title || "", dek: st.dek || "" };
  pageMeta(st.title, st.dek);
  S.story = st;
  S.written = r.written || st.lang || "en";
  const archived = !!r.archived;
  const recStatus = el("span", { class: "note", "aria-live": "polite" });
  const scroll = window.scrollY;

  const debated = st.question && (st.caseAgainst || []).length;
  const analysis = [
    compact(() => leadBlock(st)),
    additionsFor(st, debated ? [""] : ["", "debate"]),
    compact(() => questionBlock(st)),
    debated ? additionsFor(st, ["debate"]) : null,
    compact(() => recordBlock(st)),
    compact(() => divergeBlock(st)),
    compact(() => unsettledBlock(st)),
    checkedBlock(id, st, r),
  ].filter(Boolean);
  const column = el("div", { class: "art-main" },
    compact(() => likelyBlock(id, st)),
    st.rewrite ? compact(() => rewriteBlock(id, st)) : null,
    st.rewrite ? el("details", { class: "full-analysis" }, el("summary", {}, el("span", { text: t("rw.full") }), el("span", { class: "note", text: t("rw.fullNote") })), ...analysis) : null,
    ...(st.rewrite ? [] : analysis));
  const body = el("article", { id: "story", class: "art hl-on", lang: st.lang || r.written || null },
    el("p", { class: "back" }, nav("/", ico("back"), t("nav.front"))),
    storyHead(st, r),
    trBar(id, r),
    archived ? el("p", { class: "warn" }, t("story.archived"), " ", recoverButton(id, recStatus), " ", recStatus) : null,
    st.notes && st.notes.thin ? el("p", { class: "warn", text: t("story.thin") }) : null,
    complexityBox(id, st),
    storyStrip(st),
    el("div", { class: "art-grid one" }, column),
    sourcesBlock(st),
    el("div", { class: "art-after" },
      askBlock(id, st),
      analysesBlock(id, archived),
      commentsBlock(id, archived),
      el("p", { class: "note" }, r.keptUntil ? t("story.kept", { when: date(r.keptUntil) }) : "")));
  const same = $("story") && $("story").dataset.id === id;
  body.dataset.id = id;
  proseDossiers(body, st);
  dossierClicks(body);
  setMain(body);
  if (same) window.scrollTo(0, scroll);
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

function languageBlock(id, st) {
  const l = sigOf(st, "language");
  if (!l) return null;
  const sg = st.signals;
  const stanceCls = { supports: "st-sup", opposes: "st-opp", neutral: "st-neu", mixed: "st-mix" };
  const rows = (l.sources || []).map((x) => el("li", { class: "sig-row" },
    el("div", { class: "sig-h" }, el("b", { text: refName(st, x.ref) }),
      x.stance ? badge(stanceCls[x.stance] || "", t("stance." + x.stance)) : null,
      x.short ? el("span", { class: "note", text: t("sig.short") }) : null),
    x.stanceNote ? el("p", { class: "sig-txt", text: x.stanceNote }) : null,
    el("p", { class: "note" },
      typeof x.hedgePer1k === "number" ? t("sig.hedgeCert", { h: per1k(x.hedgePer1k), c: per1k(x.certaintyPer1k) }) : t("sig.noLexicon"),
      " · ", t("sig.stats", { s: per1k(x.avgSentence), v: Math.round((x.ttr || 0) * 100), q: x.quotes || 0, w: x.words || 0 }),
      (x.hedges || []).length ? [" · ", t("sig.markers"), " ", (x.hedges || []).concat(x.certainties || []).map((m) => el("code", { class: "mk", text: m }))] : null),
    (x.flags || []).length ? el("div", { class: "row tight wrap" }, x.flags.map((f) => badge("sig-flag", t("flag." + f)))) : null));
  const claims = (sg.claims || []).map((c) => el("li", { class: "sig-row" },
    el("p", { class: "sig-txt" }, el("b", { text: c.text }), c.by ? el("span", { class: "note", text: " · " + c.by }) : null),
    el("div", { class: "row tight wrap" },
      c.certainty ? badge("cert-" + c.certainty, t("cert." + c.certainty)) : null,
      (c.markers || []).map((m) => el("code", { class: "mk", text: m })),
      (c.support || []).length ? [el("span", { class: "note", text: t("sig.support") }), refChips(st, c.support)] : null,
      (c.oppose || []).length ? [el("span", { class: "note", text: t("sig.oppose") }), refChips(st, c.oppose)] : null),
    c.primary ? el("p", { class: "note", text: t("sig.primaryNamed", { p: c.primary }) }) : null));
  const qCls = { exact: "q-ok", close: "q-close", notFound: "q-no" };
  const quotes = (l.quotes || []).map((q) => el("li", { class: "sig-row" },
    el("blockquote", { class: "sig-q", text: "“" + q.text + "”" }),
    el("div", { class: "row tight wrap" }, q.speaker ? el("b", { text: q.speaker }) : null,
      badge(qCls[q.status] || "q-no", t("q." + q.status)),
      (q.foundIn || []).length ? [el("span", { class: "note", text: t("sig.foundIn") }), refChips(st, q.foundIn)] : null)));
  const ents = (l.entities || []).map((e) => el("li", {},
    el("b", { text: e.name }), " ", el("span", { class: "note", text: t("ent." + e.type) + " · " + t("sig.mentions", { n: e.mentions || 0 }) }), " ",
    e.wikidata ? [ext(e.wikidata.url, "Wikidata " + e.wikidata.id), e.wikidata.description ? el("span", { class: "note", text: " · " + e.wikidata.description }) : null]
      : badge("q-close", t("sig.noWikidata"))));
  const dups = (l.duplicates || []).map((d) => el("li", { text: t("sig.dup", { a: refName(st, d.a), b: refName(st, d.b), p: Math.round(d.overlap * 100) }) }));
  return signalSection(id, "language", t("sec.language"), t("sec.languageIntro"),
    sg.centralClaim ? el("p", { class: "sig-central" }, el("span", { class: "lg-h", text: t("sig.central") }), " ", sg.centralClaim) : null,
    rows.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sig.stanceTitle") }), el("ul", { class: "sig-list" }, rows)) : null,
    claims.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sig.claimsTitle") }), el("ul", { class: "sig-list" }, claims)) : null,
    quotes.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sig.quotesTitle") }), el("ul", { class: "sig-list" }, quotes)) : null,
    ents.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("sig.entitiesTitle") }), el("ul", { class: "sig-list plain" }, ents)) : null,
    el("div", { class: "sig-sub" }, el("h3", { text: t("sig.styleTitle") }),
      dups.length ? el("ul", { class: "sig-list plain" }, dups) : el("p", { class: "note", text: t("sig.noDup") }),
      reading(l.style)),
    reading(l.note),
    limitsNote(st, ["noModel"]));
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

function temporalBlock(id, st) {
  const m = sigOf(st, "temporal");
  if (!m) return null;
  const tl = (m.timeline || []).map((x) => el("li", { class: x.ref === m.first ? "first" : null },
    el("span", { class: "tl-at", text: date(x.at, true) }), " ", el("b", { text: refName(st, x.ref) }),
    x.ref === m.first ? [" ", badge("q-ok", t("tm.first"))] : null,
    x.from === "search" ? el("span", { class: "note", text: " · " + t("tm.fromSearch") }) : null,
    x.edited ? el("span", { class: "note", text: " · " + t("tm.edited", { d: date(x.edited, true) }) }) : null));
  const bursts = (m.bursts || []).map((b) => el("li", {}, t("tm.burst", { n: b.refs.length, d: date(b.from, true) }), " ", refChips(st, b.refs)));
  const co = (m.coordination || []).map((c) => el("li", {}, badge(c.kind === "wire" ? "q-ok" : c.kind === "sameTextFast" ? "q-no" : "q-close", t("co." + c.kind)), " ",
    t("co.overlap", { p: Math.round((c.overlap || 0) * 100) }), " ", refChips(st, c.refs)));
  return signalSection(id, "temporal", t("sec.temporal"), t("sec.temporalIntro"),
    typeof m.spanHours === "number" ? el("p", {}, t("tm.span", { h: m.spanHours, n: (m.timeline || []).length })) : null,
    tl.length ? el("ol", { class: "sig-list timeline" }, tl) : el("p", { class: "note", text: t("tm.none") }),
    bursts.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("tm.burstsTitle") }), el("ul", { class: "sig-list plain" }, bursts)) : null,
    el("div", { class: "sig-sub" }, el("h3", { text: t("tm.coTitle") }),
      co.length ? el("ul", { class: "sig-list plain" }, co) : el("p", { class: "note", text: t("tm.noCo") })),
    reading(m.note));
}

function mediaBlock(id, st) {
  const m = sigOf(st, "media");
  if (!m) return null;
  const imgs = (m.images || []).map((i) => {
    const x = i.exif || {};
    const facts = [
      i.width ? t("md.size", { w: i.width, h: i.height, kb: Math.round((i.bytes || 0) / 1024) }) : "",
      x.taken ? t("md.taken", { d: x.taken }) : "",
      x.camera ? t("md.camera", { c: x.camera }) : "",
      x.software ? t("md.software", { s: x.software }) : "",
      x.artist || x.copyright ? t("md.credit", { c: [x.artist, x.copyright].filter(Boolean).join(" / ") }) : "",
      x.gps ? t("md.gps") : "",
    ].filter(Boolean);
    const rv = i.reverse || {};
    return el("li", { class: "sig-row" },
      el("div", { class: "sig-h" }, ext(i.url, t("md.photo")), refChips(st, i.refs),
        i.c2pa ? badge("q-ok", t("md.c2pa")) : null,
        (i.sameAs || []).length ? badge("q-close", t("md.same", { o: i.sameAs.map((r) => refName(st, r)).join(", ") })) : null),
      el("p", { class: "note", text: i.fetched === false ? t("md.notFetched") : facts.length ? facts.join(" · ") : t("md.noExif") }),
      el("p", { class: "note" }, t("md.reverse"), " ", ext(rv.google, "Google Lens"), " · ", ext(rv.tineye, "TinEye"), " · ", ext(rv.yandex, "Yandex"), " · ", ext(rv.bing, "Bing")));
  });
  const vids = (m.videos || []).map((v) => el("li", {}, ext(v.url, t("md.video")), " ", refChips(st, [v.ref])));
  return signalSection(id, "media", t("sec.media"), t("sec.mediaIntro"),
    (m.authenticity || []).length ? el("div", { class: "sig-sub auth" }, el("h3", { text: t("auth.title") }), el("p", { class: "note", text: t("auth.note") }),
      el("ul", { class: "sig-list" }, m.authenticity.map((a) => el("li", {}, el("span", { class: "tag tag-emotion", text: t("auth." + a.what) }), " ", a.sign, " ", a.ref ? refChips(st, [a.ref]) : null)))) : null,
    imgs.length ? el("ul", { class: "sig-list" }, imgs) : el("p", { class: "note", text: t("md.none") }),
    vids.length ? el("div", { class: "sig-sub" }, el("h3", { text: t("md.videos") }), el("p", { class: "note", text: t("md.videoHow") }), el("ul", { class: "sig-list plain" }, vids)) : null,
    reading(m.note),
    limitsNote(st, ["imagesCapped", "enrichTimeout"]));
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

const SECTION_KEYS = ["sentiment", "language", "provenance", "temporal", "media", "triangulation", "debate", "facts"];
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
    additionsFor(S.story, [section]),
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
    if (!archived) box.append(S.me.signedIn ? analysisForm(id, load) : el("p", {}, el("span", { class: "note" }, t("an.signin"), " ", nav("/settings", t("member.how")))));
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

// Readers' analyses that are part of the story (written by its author or an admin,
// or added by an admin) are woven into the article where they belong: under the
// part they improve, or with the facts when they are about the whole story. Each
// says who wrote it, when, and with which model.
function additionsFor(st, sections) {
  // Additions a rewrite merged are in its text now (credited there).
  const adds = ((st && st.additions) || []).filter((a) => a && a.body && !a.merged && sections.includes(a.section || ""));
  if (!adds.length) return null;
  return el("div", { class: "inline-adds" }, adds.map((a) => {
    const status = el("span", { class: "note", "aria-live": "polite" });
    const links = (a.links || []).filter((l) => l && l.url);
    const kind = AN_KINDS.includes(a.kind) ? a.kind : "analysis";
    const text = el("div", { class: "md" }, ...md(a.body));
    return el("div", { class: "inline-add", id: "add-" + a.id, lang: a.lang || null },
      textLang({ lang: a.lang, translation: a.translation, url: "/api/analyses/" + a.id + "/translations", title: a.title, body: a.body }, text),
      text,
      el("p", { class: "byline" }, memberPic(a.author, 18), " ",
        t("add.byline", { kind: t("an.kind." + kind).toLowerCase(), handle: a.author, when: date(a.created, true) }),
        a.model ? " · " + t("an.model", { m: a.model }) : "",
        " · ", t(a.incorporatedBy === "author" ? "add.byAuthor" : "add.byEditor"),
        links.length ? [" · ", ...links.flatMap((l, k) => [k ? ", " : "", ext(l.url, l.title || domainOf(l.url))])] : null,
        S.me.admin ? [" ", incorporateButton(a, st.id, status), status] : null));
  }));
}
// ── a page that grew complex: the admin's rewrite (synth.rs) ──────────────────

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
    el("p", { class: "byline" }, memberPic(rw.by, 18), " ", t("rw.byline", { by: rw.by, when: date(rw.at, true) }),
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
  if (msgs) { msgs.append(box); msgs.scrollTop = msgs.scrollHeight; }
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
      if (msgs) msgs.scrollTop = msgs.scrollHeight;
    }
    box.dataset.debug = JSON.stringify({ question: title, job: j });
    if (j.build) { stages.replaceChildren(buildView(j.build) || ""); steps.hidden = !!j.build.stages; }
    if (j.status === "running" && Date.now() - t0 < 30 * 60 * 1000) return;
    stop();
    if (j.build && j.build.resumable) {
      end("failed", j.status === "stopped" ? t("bs.stopped") : t("rf.failed", { why: j.error || "" }), [el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("bs.resume"),
        onclick: () => { box.remove(); followJob({ title, sub, start: () => resumeBuild(job), stepText, finish, keep: Object.assign({}, keep, { key: (keep && keep.key) || "build:" + job }) }); } })]);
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
        if (!S.me.signedIn) { status.textContent = t("tl.signin"); return; }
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
            if (!S.me.signedIn) { status.textContent = t("tl.signin"); return; }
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
      memberPic(a.author, 24), el("b", { text: t("an.by", { handle: a.author }) }),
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

function analysisForm(id, reload) {
  const kind = el("select", { name: "kind", "aria-label": t("an.kindL") }, AN_KINDS.map((k) => el("option", { value: k, text: t("an.kind." + k) })));
  const sect = el("select", { "aria-label": t("an.sectionL") }, el("option", { value: "", text: t("an.wholeStory") }),
    SECTION_KEYS.map((k) => el("option", { value: k, text: t("sec." + k) })));
  const title = el("input", { type: "text", name: "title", maxlength: "200", placeholder: t("an.titleL"), "aria-label": t("an.titleL") });
  const body = el("textarea", { name: "body", maxlength: "12000", rows: "6", placeholder: t("an.bodyL"), "aria-label": t("an.bodyL") });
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
      try {
        const res = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/analyses",
          { kind: kind.value, section: sect.value, title: title.value.trim(), body: body.value.trim(), links: ls, model: model.value.trim(), lang: S.lang });
        AN_CACHE.id = null;
        if (res && res.incorporated) {
          await storyPage(id);
          const target = $("add-" + res.id);
          if (target) target.scrollIntoView({ block: "center" });
        } else await reload();
      } catch (e) { status.textContent = why(e); btn.disabled = false; }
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
      el("span", { class: "note", text: [country(r.country), r.state ? t("src.state") : "", r.rival ? t("src.rival") : ""].filter(Boolean).join(" · ") })),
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
    const tags = [country(r.country), t("type." + (r.type || "news")),
      r.state ? t("src.state") : "", r.origin ? t("src.origin") : "",
      r.reader ? t("src.reader") : "", r.lang ? nativeName(r.lang) : ""].filter(Boolean);
    return el("li", {},
      el("div", { class: "src-h" }, namePic(r.outlet || r.site, "outlet", 20), el("b", { text: r.outlet || r.site }),
        el("span", { class: "note", text: tags.join(" · ") }), r.rival ? el("span", { class: "rd", text: t("src.rival") }) : null, toneTag(r.tone)),
      el("div", { lang: r.lang || null }, ext(r.url, tt.main)),
      tt.sub ? el("div", { class: "note", lang: S.lang, text: tt.sub }) : null);
  })));
  return box;
}

function askBlock(id, st) {
  const out = el("div", { class: "answer", "aria-live": "polite" });
  const input = el("input", { maxlength: "600", autocomplete: "off", placeholder: t("ask.placeholder"), "aria-label": t("ask.title") });
  const btn = el("button", { class: "go", text: t("ask.go") });
  const form = el("form", { onsubmit: async (ev) => {
    ev.preventDefault();
    if (!isMember()) { clear(out).append(memberPrompt()); return; }
    const q = input.value.trim();
    if (q.length < 3) return;
    btn.disabled = true;
    const note = el("p", { class: "note", "aria-live": "polite", text: t("ask.thinking") });
    clear(out).append(note);
    try {
      const r = await askInBackground(id, q, note);
      const a = r.answer || {};
      // append writes a null argument as the text "null", so leave it out.
      clear(out).append(...[el("p", { class: "ans" }, a.answer, " ", refChips(st, a.refs)),
        a.unsure ? el("p", { class: "warn", text: t("ask.unsure") }) : null,
        el("p", { class: "note", text: r.paidBy === "allowance" ? t("ask.allowance") : t("ask.credit") })].filter(Boolean));
      loadMe();
    } catch (e) { clear(out).append(el("p", { class: "warn" }, why(e), " ", fundsLink(e))); }
    btn.disabled = false;
  } }, input, btn);
  return el("section", { class: "ask blk panel" }, el("h2", { text: t("ask.title") }), el("p", { class: "note", text: t("ask.intro") }), form, out);
}

// A question is answered in the background, since an answer can take longer than the
// proxy in front of the site waits for one reply. The job is read every few seconds,
// and the note says what is happening and for how long.
async function askInBackground(id, question, note) {
  const { job } = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/ask", { question, lang: S.lang, background: true });
  const t0 = Date.now();
  const secs = new Intl.NumberFormat(S.lang, { style: "unit", unit: "second", unitDisplay: "narrow" });
  let step = "sources";
  const draw = () => { note.textContent = t(step === "model" ? "ask.model" : "ask.thinking") + " " + secs.format(Math.round((Date.now() - t0) / 1000)); };
  draw();
  const tick = setInterval(draw, 1000);
  try {
    for (;;) {
      await new Promise((r) => setTimeout(r, 3000));
      let j;
      try { j = await api("GET", "/api/jobs/" + encodeURIComponent(job)); }
      catch (e) { if (e.status >= 500 || !e.status) continue; throw e; }
      if (j.step) step = j.step;
      if (j.status === "done" && j.ask) return j.ask;
      if (j.status !== "running") {
        const b = (j.ask && j.ask.error) || {};
        const e = new Error(b.message || j.error || t("err.generic"));
        e.code = b.error || "failed";
        e.data = b;
        throw e;
      }
      if (Date.now() - t0 > 15 * 60000) throw new Error(t("ask.slow"));
    }
  } finally { clearInterval(tick); }
}

function fundsLink(e) {
  if (e.code !== "funds") return null;
  return ext(e.data?.topup_url || S.cfg.billing.topup, t("acct.topup"));
}

function memberPrompt() {
  return el("span", { class: "note" }, S.me.signedIn ? t("member.need") : t("member.signin"), " ", nav("/settings", t("member.how")));
}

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
        el("button", { class: "linkish", onclick: () => { closeLookup(); m.node.scrollIntoView({ block: "center" }); m.node.classList.add("flash"); setTimeout(() => m.node.classList.remove("flash"), 1600); } },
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

// ── comments ───────────────────────────────────────────────────────────────────

function commentsBlock(id, archived) {
  const box = el("div", { class: "comments" });
  const sec = el("section", { class: "blk panel" }, el("h2", { text: t("cm.title") }), el("p", { class: "note", text: t("cm.intro") }), box);
  const load = async () => {
    let list = [];
    let failed = null;
    try { list = (await api("GET", "/api/stories/" + encodeURIComponent(id) + "/comments")).comments || []; }
    catch (e) { failed = why(e); }
    clear(box);
    if (failed) box.append(el("p", { class: "note", text: failed }));
    if (!archived) box.append(isMember() ? commentForm(id, load) : el("p", {}, memberPrompt()));
    if (!list.length && !failed) box.append(el("p", { class: "note", text: t("cm.none") }));
    for (const c of list) box.append(comment(c, load));
  };
  load();
  return sec;
}

function commentForm(id, reload) {
  const ta = el("textarea", { maxlength: "2000", rows: "3", placeholder: t("cm.placeholder"), "aria-label": t("cm.title") });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const btn = el("button", { class: "btn-t", text: t("cm.post") });
  return el("form", { class: "cform", onsubmit: async (ev) => {
    ev.preventDefault();
    const body = ta.value.trim();
    if (!body) return;
    btn.disabled = true;
    try { await api("POST", "/api/stories/" + encodeURIComponent(id) + "/comments", { body, lang: S.lang }); ta.value = ""; await reload(); }
    catch (e) { status.textContent = why(e); btn.disabled = false; }
  } }, ta, el("div", { class: "row end" }, status, btn));
}

function comment(c, reload) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  const head = el("div", { class: "cm-head" }, memberPic(c.author, 28), el("b", { text: t("cm.member", { handle: c.author }) }), " ",
    el("span", { class: "note", text: date(c.created, true) + (c.lang && c.lang !== S.lang ? " · " + nativeName(c.lang) : "") }));
  const body = el("p", { class: "cm-body", lang: c.lang || null, text: c.body });
  if (c.yours) {
    return el("div", { class: "cm" }, head, body, el("div", { class: "row" },
      el("span", { class: "note", text: t("cm.score", { up: c.likes, down: c.dislikes }) }),
      el("button", { class: "ghost", text: t("cm.delete"), onclick: async () => {
        if (!confirm(t("cm.confirmDelete"))) return;
        try { await api("DELETE", "/api/comments/" + c.id); await reload(); } catch (e) { status.textContent = why(e); }
      } }), status));
  }
  let mine = c.vote;
  const likes = el("span", { text: String(c.likes) });
  const dislikes = el("span", { text: String(c.dislikes) });
  const up = el("button", { class: "vote", "aria-label": t("cm.like") }, "▲ ", likes);
  const down = el("button", { class: "vote", "aria-label": t("cm.dislike") }, "▼ ", dislikes);
  const paint = () => {
    up.setAttribute("aria-pressed", mine === 1 ? "true" : "false");
    down.setAttribute("aria-pressed", mine === -1 ? "true" : "false");
  };
  paint();
  const cast = async (v) => {
    if (!isMember()) { status.replaceChildren(memberPrompt()); return; }
    try {
      const r = await api("POST", "/api/comments/" + c.id + "/vote", { v: mine === v ? 0 : v });
      mine = r.vote; likes.textContent = r.likes; dislikes.textContent = r.dislikes;
      paint();
      status.textContent = "";
    } catch (e) { status.textContent = why(e); }
  };
  up.addEventListener("click", () => cast(1));
  down.addEventListener("click", () => cast(-1));
  return el("div", { class: "cm" }, head, body, el("div", { class: "row" }, up, down, status));
}

// ── Discuss: a link or a few words, found, then weighed for everyone ───────────

// The form lives in the Research panel ("Explore & discuss"), above the chat.
function openDiscuss(seed) {
  if ($("assistant").hidden) openAssistant("");
  $("discP").hidden = false;
  clear($("discM"));
  $("discS").textContent = "";
  if (seed) {
    $("discQ").value = seed.title;
    if (!isMember()) return $("discS").replaceChildren(memberPrompt());
    return startDiscuss({ title: seed.title, url: seed.url || null, query: seed.query || seed.title, trend: seed.trend || "" });
  }
  $("discQ").focus();
  if (!isMember()) $("discS").replaceChildren(memberPrompt());
}

async function findDiscuss(ev) {
  ev.preventDefault();
  const input = $("discQ").value.trim();
  const m = clear($("discM"));
  if (input.length < 3) return;
  if (!isMember()) return $("discS").replaceChildren(memberPrompt());
  $("discS").textContent = t("disc.finding");
  try {
    const r = await api("POST", "/api/discuss/find", { input });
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
  } catch (e) { $("discS").replaceChildren(why(e), " ", fundsLink(e) || ""); }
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

async function settingsPage() {
  renderTopics("");
  await loadMe();
  const c = S.cfg, me = S.me;
  const status = el("p", { class: "note", "aria-live": "polite" });
  const out = me.signedIn ? el("button", { type: "button", class: "ghost", "data-icon": "back", text: t("set.signout"), onclick: async () => { await api("POST", "/api/logout"); await settingsPage(); } }) : null;
  const head = el("section", { class: "set-head" },
    el("p", { class: "back" }, nav("/", ico("back"), t("nav.front"))),
    el("div", { class: "set-title" }, el("h1", { text: t("set.pageTitle") }), out));

  // Only an admin sees this card; becoming one is on /admin, with a code.
  const admin = me.signedIn && me.admin ? el("section", { class: "set-card set-admin" },
    el("div", { class: "set-admin-id" }, el("span", { class: "set-badge", "aria-hidden": "true" }, ico("key")),
      el("div", {}, el("h2", {}, t("set.adminTitle"), " ", el("span", { class: "set-chip", text: t("set.adminTag") })),
        el("p", { class: "note", text: t("set.adminIntro") }))),
    nav("/admin", el("span", { class: "set-go" }, t("adm.open"), ico("next")))) : null;

  const member = el("section", { class: "set-card" },
    el("div", { class: "set-card-h" }, el("h2", { text: t("set.member") }),
      me.member && me.member.active ? el("span", { class: "note", text: t("set.untilShort", { when: date(me.member.paidUntil) }) }) : null),
    el("div", { class: "set-split" }, memberLeft(status), memberRight(status)),
    status);

  const chips = (xs) => el("div", { class: "set-chips" }, (xs || []).map((x) => el("span", { class: "set-chip", text: x })));
  const cell = (k, v, on) => el("div", { class: "set-cell" }, el("span", { class: "set-k", text: t(k) }),
    el("span", { class: "set-v" + (on ? " on" : "") }, on ? el("i", { class: "set-dot", "aria-hidden": "true" }) : null, v));
  const site = el("section", { class: "set-card" },
    el("div", { class: "set-card-h" }, el("h2", { text: t("set.site") }),
      c.stats ? el("span", { class: "mono note", text: t("set.stats", { stories: c.stats.stories ?? 0, comments: c.stats.comments ?? 0, members: c.stats.members ?? 0 }) }) : null),
    el("div", { class: "set-cells" },
      cell("set.m.house", c.house ? t("set.on") : t("set.off"), c.house),
      cell("set.m.edition", c.edition.enabled ? t("set.every", { n: Math.max(1, Math.round(c.edition.everyMinutes / 60)) }) : t("set.off"), c.edition.enabled),
      cell("set.m.retention", t("set.keep", { days: c.retention.days, grace: c.retention.graceDays }))),
    el("div", { class: "set-rows" },
      el("div", { class: "set-row" }, el("span", { class: "set-k", text: t("set.m.search") }), chips(c.search)),
      el("div", { class: "set-row" }, el("span", { class: "set-k", text: t("set.m.trends") }), chips(c.trendSources))),
    el("p", { class: "note", text: t("set.modelsIntro") }));

  const foot = el("footer", { class: "set-foot" }, el("p", { class: "note", text: t("set.method") }), el("span", { class: "mono note" }, ...versionLine()));
  setMain(el("div", { class: "set-page" }, head, admin, member, me.signedIn ? connectedApps() : null, site, foot));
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

// Membership, left: who you are, your credit, this month's use, renewal; or sign in.
function memberLeft(status) {
  const me = S.me, m = me.member, c = S.cfg;
  if (!me.signedIn) {
    if ((c.billing && c.billing.enabled) || c.signIn) return el("div", { class: "set-col" }, signIn(status));
    return el("div", { class: "set-col" }, el("p", { class: "warn", text: t("set.billingOff") }));
  }
  const local = me.kind === "owner" || me.kind === "pass";
  const plan = local ? t("set.plan." + me.kind) : m ? t("set.plan." + m.plan) : "";
  const state = !m && !local ? el("span", { class: "set-pill", text: t("set.notMember") })
    : local || m.active ? el("span", { class: "set-pill on" }, el("i", { class: "set-dot", "aria-hidden": "true" }), t("set.activePlan", { plan }))
    : el("span", { class: "set-pill", text: t("set.ended", { when: date(m.paidUntil) }) });
  const bar = (label, n, of) => el("div", { class: "set-use" },
    el("div", { class: "set-use-h" }, el("span", { text: label }), el("span", { class: "mono note", text: t("set.usedOf", { n, of }) })),
    (() => { const i = el("i"); i.style.width = Math.min(100, of ? (100 * n) / of : 0) + "%";
      return el("div", { class: "set-bar", role: "progressbar", "aria-label": label, "aria-valuenow": String(n), "aria-valuemin": "0", "aria-valuemax": String(of) }, i); })());
  const col = el("div", { class: "set-col" },
    el("div", { class: "set-who" }, el("div", { class: "set-id" }, memberPic(me.handle, 40),
      el("div", {}, el("b", { class: "mono", text: me.handle }), el("div", { class: "note", text: t("set.handle") }))), state),
    local ? el("p", { class: "note", text: t("set.local." + me.kind) }) : el("div", { class: "set-credit" },
      el("div", {}, el("span", { class: "set-k", text: t("set.balance") }), el("b", { class: "set-money", text: money(me.balanceMicros) })),
      ext(me.topup, t("acct.topup"))),
    (m && m.active) || local ? el("div", { class: "set-uses" },
      bar(t("set.u.discuss"), (me.usage || {}).discuss || 0, (me.allowance || {}).discuss || 0),
      bar(t("set.u.ask"), (me.usage || {}).ask || 0, (me.allowance || {}).ask || 0),
      me.usage ? el("p", { class: "note", text: t("set.resets", { when: date(me.usage.resets) }) }) : null) : null);
  if (m && !local) {
    const cb = el("input", { type: "checkbox", id: "auto", checked: m.autoRenew ? true : null, onchange: async (ev) => {
      try {
        await api("POST", "/api/subscribe/auto", { on: ev.target.checked });
        status.textContent = ev.target.checked ? t("set.autoOn") : t("set.autoOff");
      } catch (e) { status.textContent = why(e); ev.target.checked = !ev.target.checked; }
    } });
    col.append(el("div", { class: "set-auto" }, cb, el("label", { for: "auto" }, el("b", { text: t("set.auto") }), el("span", { class: "note", text: t("set.creditHow") }))));
  }
  return col;
}

// Membership, right: add time (one month or one year) and what membership includes.
function memberRight(status) {
  const me = S.me, c = S.cfg, m = me.member;
  const local = me.kind === "owner" || me.kind === "pass";
  const al = c.allowance || me.allowance || {};
  const inc = el("div", { class: "set-inc" }, el("h3", { class: "set-k", text: t("set.included") }),
    el("ul", {}, [t("set.inc.read"), t("set.inc.comment"), t("set.inc.discuss", { n: al.discuss ?? "–" }), t("set.inc.ask", { n: al.ask ?? "–" }), t("set.inc.keep"), t("set.inc.credit")]
      .map((x) => el("li", {}, ico("check"), el("span", { text: x })))));
  if (local || !(c.billing && c.billing.enabled) || !c.plans) return el("div", { class: "set-col" }, inc);
  let pick = "month";
  const month = c.plans.month.micros, year = c.plans.year.micros;
  const save = month ? Math.round(100 - (100 * year) / (12 * month)) : 0;
  const go = el("button", { type: "button", class: "go set-wide" });
  const label = () => { go.textContent = t(m && m.active ? "set.extendBy" : "set.joinBy", { plan: t("set.plan." + pick), price: money(c.plans[pick].micros) }); };
  const opts = ["month", "year"].map((p) => el("button", { type: "button", role: "radio", class: "set-plan", "data-noicon": "", "aria-checked": String(p === pick), onclick: () => {
    pick = p;
    for (const o of opts) o.setAttribute("aria-checked", String(o === opts[p === "month" ? 0 : 1]));
    label();
  } }, el("span", { class: "set-plan-h" }, el("span", { text: t("set.one." + p) }), p === "year" && save > 0 ? el("span", { class: "set-save", text: t("set.save", { n: save }) }) : null),
    el("b", { class: "set-money", text: money(c.plans[p].micros) })));
  label();
  go.onclick = async () => {
    if (!me.signedIn) { status.textContent = t("member.signin"); return; }
    const price = money(c.plans[pick].micros);
    if (!confirm(t("set.confirmBuy", { price, plan: t("set.plan." + pick) }))) return;
    go.disabled = true;
    try {
      const r = await api("POST", "/api/subscribe", { plan: pick });
      await settingsPage();
      $("main").prepend(el("p", { class: "ok", text: t("set.bought", { when: date(r.paidUntil) }) }));
    } catch (e) { status.replaceChildren(why(e), " ", fundsLink(e) || ""); go.disabled = false; }
  };
  return el("div", { class: "set-col" },
    el("div", { class: "set-ext" }, el("h3", { class: "set-k", text: t(m && m.active ? "set.extend" : "set.join") }),
      el("div", { class: "set-plans", role: "radiogroup", "aria-label": t("set.extend") }, opts), go),
    inc);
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
  if (!d.admin) {
    return setMain(el("div", { class: "secthd" }, el("h2", { text: t("adm.title") })),
      el("p", { class: "note" }, t(d.signedIn ? "adm.notAdmin" : "member.signin"), " ", nav("/settings", t("adm.toSettings"))),
      d.signedIn ? adminBox() : null);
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
  setMain(el("div", { class: "adm-page" }, head, strip.el, bar, ...Object.values(panels)));
  show(cur);
  // The status strip needs the activity even when another tab is open.
  if (cur !== "activity") { const load = async () => { if (!strip.el.isConnected) return; if (!S.adminPaused) try { strip.update(await api("GET", "/api/admin/activity")); } catch (_) {} };
    load(); every(5000, () => { if (!panels.activity.firstChild) load(); }); }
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
  const cmd = "kubectl exec -n news deploy/news -- /usr/local/bin/altera-news edition";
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

function signIn(status) {
  const input = el("input", { type: "password", autocomplete: "off", maxlength: "200",
    placeholder: t("set.keyPlaceholder"), "aria-label": t("set.keyPlaceholder") });
  const form = el("form", { class: "row", onsubmit: async (ev) => {
    ev.preventDefault();
    const v = input.value.trim();
    input.value = "";
    await login(v, status);
  } }, input, el("button", { text: t("set.signinGo") }));
  // Without billing, only the owner key or a guest pass signs in, so the
  // field is shown open and the connect button is left out.
  if (!S.cfg.billing.enabled) return el("div", {}, el("p", { text: t("set.signinLocal") }), form);
  return el("div", {},
    el("p", { text: t("set.signinIntro") }),
    el("button", { class: "go", text: t("set.connect"), onclick: () => connect(status) }),
    el("details", {}, el("summary", { text: t("set.paste") }), form));
}

// The billing site opens in a popup, makes a key for news and llm, and hands
// it back with postMessage; only a message from that exact origin is taken.
function connect(status) {
  const c = S.cfg.billing;
  const w = window.open(c.connect, "billing", "popup,width=480,height=760");
  if (!w) { status.textContent = t("set.popupBlocked"); return; }
  const want = new URL(c.origin).origin;
  const onMsg = async (ev) => {
    if (ev.origin !== want) return;
    const d = ev.data || {};
    if (d.type !== "billing:connected" || d.app !== "news" || typeof d.api_key !== "string") return;
    window.removeEventListener("message", onMsg);
    await login(d.api_key, status);
  };
  window.addEventListener("message", onMsg);
}

async function login(cred, status) {
  if (!cred) return;
  status.textContent = t("set.checking");
  try { await api("POST", "/api/login", { credential: cred }); await settingsPage(); }
  catch (e) { status.textContent = why(e); }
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
  if ((m = p.match(/^\/story\/(.+)$/))) return storyPage(m[1]);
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
window.AlteraPage = {
  get view() { return pageView(); },
  go: (path) => go(path),
  get lang() { return S.lang; },
  get member() { return isMember(); },
  get signedIn() { return !!S.me.signedIn; },
  get handle() { return S.me.handle || ""; },
  get story() { return S.current; },
  selection: () => (typeof selectedTerm === "function" ? selectedTerm() || "" : ""),
};

let assistantCss = false;
function setAssistant(open) {
  const d = $("assistant"), b = $("askBtn");
  d.hidden = !open;
  b.setAttribute("aria-expanded", String(open));
  document.body.classList.toggle("drawer", open);
  drawerLayout();
  if (!open) b.focus();
}

// The drawer's width (dragged on its left edge, or arrow keys there) and whether it
// sits beside the page instead of over it. Both are kept in this browser.
// On a phone the drawer is a bottom sheet instead, dragged up or down on its top edge.
const DRAWER_MIN = 320, DRAWER_MAX = 720;
const SHEET_MIN = 35, SHEET_MAX = 92;
function drawerMax() { return Math.max(DRAWER_MIN, Math.min(DRAWER_MAX, window.innerWidth - 240)); }
function narrowScreen() { return window.matchMedia("(max-width:720px)").matches; }
function sheetHeight() { const h = parseFloat(localStorage.getItem("assistH") || ""); return Number.isFinite(h) ? h : null; }
function setSheetHeight(vh) {
  localStorage.setItem("assistH", String(Math.round(Math.min(Math.max(vh, SHEET_MIN), SHEET_MAX))));
  drawerLayout();
}
function drawerWidth() { const w = parseInt(localStorage.getItem("assistW") || "", 10); return Number.isFinite(w) ? w : null; }
function drawerDocked() { return localStorage.getItem("assistDock") === "1"; }
function drawerLayout() {
  const d = $("assistant");
  const w = drawerWidth();
  if (w) d.style.setProperty("--drawer-w", Math.min(Math.max(w, DRAWER_MIN), drawerMax()) + "px");
  else d.style.removeProperty("--drawer-w");
  const h = sheetHeight();
  if (h) d.style.setProperty("--sheet-h", h + "vh");
  else d.style.removeProperty("--sheet-h");
  const docked = drawerDocked() && !narrowScreen();
  document.body.classList.toggle("drawer-docked", docked && !d.hidden);
  document.documentElement.style.setProperty("--drawer-room", docked && !d.hidden ? d.getBoundingClientRect().width + "px" : "0px");
  const btn = $("assistantDock");
  if (btn) btn.setAttribute("aria-pressed", String(docked));
  const grip = $("drawerGrip");
  if (grip) {
    grip.setAttribute("aria-label", t("assist.resize"));
    grip.setAttribute("aria-valuenow", String(Math.round(d.getBoundingClientRect().width)));
    grip.setAttribute("aria-valuemin", String(DRAWER_MIN));
    grip.setAttribute("aria-valuemax", String(drawerMax()));
  }
  const sg = $("sheetGrip");
  if (sg) {
    sg.setAttribute("aria-label", t("ask.resizeV"));
    sg.setAttribute("aria-valuenow", String(Math.round(d.getBoundingClientRect().height / window.innerHeight * 100)));
    sg.setAttribute("aria-valuemin", String(SHEET_MIN));
    sg.setAttribute("aria-valuemax", String(SHEET_MAX));
  }
}
function setDrawerWidth(px) {
  localStorage.setItem("assistW", String(Math.round(Math.min(Math.max(px, DRAWER_MIN), drawerMax()))));
  drawerLayout();
}
function drawerResizing() {
  const grip = $("drawerGrip"), d = $("assistant");
  let drag = false;
  grip.addEventListener("pointerdown", (e) => { drag = true; grip.setPointerCapture(e.pointerId); document.body.classList.add("drawer-resizing"); e.preventDefault(); });
  grip.addEventListener("pointermove", (e) => { if (drag) setDrawerWidth(window.innerWidth - e.clientX); });
  const end = () => { drag = false; document.body.classList.remove("drawer-resizing"); };
  grip.addEventListener("pointerup", end);
  grip.addEventListener("pointercancel", end);
  grip.addEventListener("dblclick", () => { localStorage.removeItem("assistW"); drawerLayout(); });
  grip.addEventListener("keydown", (e) => {
    const w = d.getBoundingClientRect().width;
    if (e.key === "ArrowLeft") setDrawerWidth(w + 40);
    else if (e.key === "ArrowRight") setDrawerWidth(w - 40);
    else if (e.key === "Home") setDrawerWidth(drawerMax());
    else if (e.key === "End") setDrawerWidth(DRAWER_MIN);
    else return;
    e.preventDefault();
  });
  // The bottom sheet's top edge (phones).
  const sg = $("sheetGrip");
  let vdrag = false;
  sg.addEventListener("pointerdown", (e) => { vdrag = true; sg.setPointerCapture(e.pointerId); document.body.classList.add("drawer-resizing", "sheet-resizing"); e.preventDefault(); });
  sg.addEventListener("pointermove", (e) => { if (vdrag) setSheetHeight((window.innerHeight - e.clientY) / window.innerHeight * 100); });
  const vend = () => { vdrag = false; document.body.classList.remove("drawer-resizing", "sheet-resizing"); };
  sg.addEventListener("pointerup", vend);
  sg.addEventListener("pointercancel", vend);
  sg.addEventListener("dblclick", () => { localStorage.removeItem("assistH"); drawerLayout(); });
  sg.addEventListener("keydown", (e) => {
    const vh = d.getBoundingClientRect().height / window.innerHeight * 100;
    if (e.key === "ArrowUp") setSheetHeight(vh + 5);
    else if (e.key === "ArrowDown") setSheetHeight(vh - 5);
    else if (e.key === "Home") setSheetHeight(SHEET_MAX);
    else if (e.key === "End") setSheetHeight(SHEET_MIN);
    else return;
    e.preventDefault();
  });
  for (const g of document.querySelectorAll("[data-ask-gear]")) {
    g.title = t("ask.settings");
    g.addEventListener("click", () => askSheet($("askSheet").hidden));
  }
  $("askDone").addEventListener("click", () => askSheet(false));
  d.addEventListener("keydown", (e) => { if (e.key === "Escape" && !$("askSheet").hidden) { e.stopPropagation(); askSheet(false); } });
  $("assistantDock").addEventListener("click", () => {
    localStorage.setItem("assistDock", drawerDocked() ? "0" : "1");
    drawerLayout();
  });
  window.addEventListener("resize", () => { if (!d.hidden) drawerLayout(); });
  // Developer mode widens the drawer by itself; keep the page's room in step.
  new ResizeObserver(() => { if (!d.hidden && drawerDocked()) drawerLayout(); }).observe(d);
}

// The settings sheet over the chat: the AI model, the worked example, Developer.
function askSheet(open, focusIn) {
  const sh = $("askSheet");
  sh.hidden = !open;
  if (open) builtinCard();
  for (const g of document.querySelectorAll("[data-ask-gear]")) g.setAttribute("aria-expanded", String(open));
  if (open) siteModelCard();
  if (open) (focusIn || $("askDone")).focus();
  else {
    const g = [...document.querySelectorAll("[data-ask-gear]")].find((x) => x.offsetParent);
    if (g) g.focus();
  }
}

// One quiet line on what the assistant is doing, read from the runtime's own state.
function askStatus() {
  const app = $("agent-app"), line = $("assistant-status");
  if (!app || !line) return;
  const box = line.parentElement;
  const badge = app.querySelector(".ns-llmbadge");
  const busy = app.querySelector('.ns-inputbar[data-turn-active="true"]');
  let state = "ok", text;
  if (!app.querySelector("#ns-msgs")) return;
  if (busy) { state = "busy"; text = t("ask.working"); }
  else if (badge && badge.classList.contains("error")) {
    state = "warn";
    text = /required/i.test(badge.textContent) ? t("ask.needModel") : t("ask.modelErr");
  } else text = S.current && $("story") ? t("ask.readyStory") : t("ask.ready");
  box.dataset.state = state;
  if (line.textContent !== text) line.textContent = text;
  app.classList.toggle("ask-needs-model", state === "warn");
}

// What the assistant works with: the site's tools (its MCP server, /mcp), which it
// uses on its own; the list is read from the server, once.
let mcpTools = null;
function toolsNote() {
  const list = el("ul", { class: "mcp-list" });
  const box = el("details", { class: "mcp-note" },
    el("summary", {}, ico("link"), " ", el("span", { text: t("ask.tools") })),
    el("p", { class: "note", text: t("ask.toolsNote") }), list,
    el("p", { class: "note" }, t("ask.toolsOwn"), " ", el("code", { text: mcpUrl() })));
  const draw = (tools) => list.replaceChildren(...tools.map((x) => el("li", {}, el("code", { text: x.name }), " ", el("span", { class: "note", text: x.title || "" }),
    x.annotations && x.annotations.readOnlyHint === false ? el("span", { class: "mcp-w", text: " · " + t("ask.toolConfirm") }) : null)));
  if (mcpTools) draw(mcpTools);
  else fetch("/mcp", { method: "POST", headers: { "content-type": "application/json", accept: "application/json" }, body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "tools/list" }) })
    .then((r) => r.json()).then((j) => { mcpTools = (j.result && j.result.tools) || []; draw(mcpTools); box.querySelector("summary span").textContent = t("ask.toolsN", { n: mcpTools.length }); })
    .catch(() => {});
  return box;
}

// The welcome card and three one-tap questions, at the top of the chat. They stay
// through "New chat" (the runtime keeps welcome items) and hide once you ask.
function askStarters() {
  const msgs = $("ns-msgs");
  if (!msgs) return;
  const onStory = !!(S.current && $("story"));
  // The story page's "improve this analysis" and "use your own agent" boxes live
  // here now, as suggestions like the others.
  const title = (S.current && S.current.title) || "";
  const qs = (onStory ? ["ask.q.summary", "ask.q.confirmed", "ask.q.rivals", "ask.q.fake", "ask.q.improve"] : ["ask.q.today", "ask.q.differ", "ask.q.how"]).concat(["ask.q.discuss", "ask.q.ownAi"]);
  const prompts = { "ask.q.improve": () => t("imp.oursStarter", { title }) };
  const ask = (q) => {
    if (q === "ask.q.ownAi") { ownAiExample(true); askSheet(true, $("ownAi").querySelector("summary")); return; }
    // Finding and weighing a story needs no model: the site does it.
    if (q === "ask.q.discuss") { openDiscuss(); return; }
    const input = $("ns-input"), send = $("ns-send");
    if (!input || !send) return;
    input.value = prompts[q] ? prompts[q]() : t(q);
    input.dispatchEvent(new Event("input", { bubbles: true }));
    // Without a model the question is kept in the chat, to continue once one is set up.
    const needs = $("agent-app").classList.contains("ask-needs-model");
    send.click();
    if (needs) askSheet(true, $("ns-byok") || null);
  };
  const card = el("div", { class: "ask-start", "data-welcome": "true" },
    el("div", { class: "ask-welcome" }, el("p", { text: t(onStory ? "ask.welcomeStory" : "ask.welcome") }), toolsNote()),
    el("div", { class: "ask-starters" }, qs.map((q) => el("button", { type: "button", class: "ask-starter", "data-icon": q === "ask.q.ownAi" ? "link" : q === "ask.q.discuss" ? "chat" : "research", text: t(q), onclick: () => ask(q) }))));
  const old = msgs.querySelector(".ask-start");
  if (old) old.replaceWith(card);
  else msgs.prepend(card);
  // The runtime's own first message names the agent network: the card says it plainly.
  const intro = [...msgs.children].find((m) => m.classList.contains("ns-msg") && m.classList.contains("bot"));
  if (intro && !intro.classList.contains("ns-turn-status")) intro.classList.add("ask-intro");
  // The runtime's "17 website actions connected" list is not shown: the tools note says it plainly.
  const acts = $("agent-app").querySelector(".ns-chat > .ns-action-status");
  if (acts) acts.remove();
  const bar = $("agent-app").querySelector(".ns-inputbar");
  if (bar && !bar.querySelector(".ask-hint")) bar.append(el("span", { class: "ask-hint", text: t("ask.dragH") }));
  const input = $("ns-input");
  if (input) { input.placeholder = t("ask.placeholder"); input.setAttribute("aria-label", t("ask.placeholder")); }
}
let askWatching = false;
function askWatch() {
  if (askWatching || !$("ns-msgs")) return;
  askWatching = true;
  let queued = false;
  new MutationObserver(() => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; askStatus(); askBtnBusy(); if (!$("ns-msgs").querySelector(".ask-start")) askStarters(); });
  }).observe($("agent-app"), { subtree: true, childList: true, attributes: true, attributeFilter: ["class", "data-turn-active"] });
}

// Each Research turn, with its steps, reply and raw answer, goes to the site's
// log (POST /api/agent/log): an ERROR when it failed. Never the reader's key.
let turnLogging = false;
function turnLogs() {
  if (turnLogging) return;
  turnLogging = true;
  document.addEventListener("ns-turn-log", (ev) => {
    const d = ev.detail || {};
    const badge = (($("agent-app") && $("agent-app").querySelector(".ns-llmbadge")) || {}).textContent || "";
    const body = JSON.stringify(Object.assign({}, d, { page: location.pathname + location.search, model: badge.trim() }));
    fetch("/api/agent/log", { method: "POST", headers: { "content-type": "application/json" }, body, keepalive: body.length < 60000 }).catch(() => {});
  });
}

// Admins: the model chosen in the Research assistant for every model call of the
// site (analysis, plan, translation, rewrites), through the site's own gateway
// and key; or back to the configured models. Every server follows in a minute.
function assistantModel() {
  return ((S.engine && S.engine.modelOverride) || "").trim();
}
// The settings panel (connect-llm-provider) signs in with an AI account. The two cards after it,
// the built-in helper and the visitor's own model, are coming later. The panel's own
// words stay in English for now.
function builtinCard() {
  const say = (id, key) => { const n = document.getElementById(id); if (n) n.textContent = t(key); };
  say("ns-site-name", "ask.siteName");
  say("ns-site-desc", "ask.siteReady");
  say("ns-own-name", "ask.ownName");
  say("ns-own-desc", "ask.ownDesc");
  say("ns-own-soon", "ask.soon");
  say("ns-site-soon", "ask.soon");
  // The sign-in panel's own words, from the "byok.*" keys of the language files.
  const panel = document.getElementById("ns-byok");
  if (panel) {
    const words = {};
    for (const k of Object.keys(S.en)) if (k.startsWith("byok.")) words[k.slice(5)] = t(k);
    panel.strings = words;
  }
}

function siteModelCard() {
  const box = $("askSiteModel");
  if (!box) return;
  if (!S.me.admin) { box.hidden = true; return; }
  box.hidden = false;
  const m = S.cfg.models || {};
  const chosen = assistantModel();
  const status = el("span", { class: "note", "aria-live": "polite" });
  const save = async (method, body) => {
    status.textContent = "";
    try {
      const r = await api(method, "/api/admin/model", body);
      S.cfg.models = r.models;
      status.textContent = t("sm.saved");
      siteModelCard();
    } catch (e) { status.textContent = why(e); }
  };
  // Following: the site moves to the assistant's model as soon as it changes.
  if (m.follow && chosen && chosen !== m.site && !siteModelCard.busy) {
    siteModelCard.busy = true;
    save("PUT", { model: chosen, follow: true }).finally(() => { siteModelCard.busy = false; });
  }
  const follow = el("input", { type: "checkbox", checked: m.follow ? "" : null, disabled: !chosen && !m.follow ? "" : null,
    onchange: (e) => e.target.checked ? save("PUT", { model: chosen || m.site, follow: true }) : save("PUT", { model: m.site || chosen, follow: false }) });
  // replaceChildren writes a null argument as the text "null", so leave those out.
  box.replaceChildren(...[
    el("p", {}, el("b", { text: t("sm.title") })),
    el("p", { class: "note", text: m.site ? t("sm.now", { m: m.site }) : t("sm.configured", { a: m.analysis || "?", p: m.plan || "?", t: m.translate || "?" }) }),
    m.refused ? el("p", { class: "warn", text: t("sm.refused", { m: m.refused }) }) : null,
    el("label", { class: "ask-check" }, follow, " ", el("span", { text: t("sm.follow") })),
    el("div", { class: "row tight wrap" },
      chosen && chosen !== m.site && !m.follow ? el("button", { type: "button", class: "go", "data-icon": "check", text: t("sm.use", { m: chosen }), onclick: () => save("PUT", { model: chosen, follow: false }) }) : null,
      !chosen && !m.site ? el("span", { class: "note", text: t("sm.pick") }) : null,
      m.site ? el("button", { type: "button", class: "ghost", "data-icon": "undo", text: t("sm.reset"), onclick: () => save("DELETE") }) : null,
      status),
    el("p", { class: "note", text: t("sm.note") })].filter(Boolean));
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
    if (j.state !== "running") { $("ns-msgs").append(jobDoneCard(j)); continue; }
    if (Date.now() - j.started > 30 * 60000) { jobKeep(Object.assign(j, { state: "failed", text: t("job.lost") })); $("ns-msgs").append(jobDoneCard(j)); continue; }
    if (j.kind === "draft") siteJobInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "refresh") refreshInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "topic") fetchSection(j.topic, () => { if (location.pathname === "/topic/" + j.topic) route(); }, j);
  }
}
// Story builds that failed or were cut off: the reader's own, or every one for
// an admin, each resumable from its first unfinished stage.
async function openBuilds() {
  if (!S.me.signedIn && !S.me.admin) return;
  let r;
  try { r = await api("GET", "/api/builds"); } catch (_) { return; }
  const followed = new Set(jobsSaved().map((j) => j.job).filter(Boolean));
  const list = (r.open || []).filter((b) => !followed.has(b.id)).slice(0, 5);
  if (!list.length || !$("ns-msgs")) return;
  $("ns-msgs").append(el("div", { class: "ns-msg bot site-job failed" },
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
      } })))));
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
  if (msgs) { msgs.append(box); msgs.scrollTop = msgs.scrollHeight; }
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
    if (msgs) msgs.scrollTop = msgs.scrollHeight;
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
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "edit", text: t("job.open"), onclick: () => { setAssistant(narrowScreen() ? false : !$("assistant").hidden); rewriteEditor(id, st, d); } }));
          if ($("story") && $("story").dataset.id === id) rewriteEditor(id, st, d);
        } else {
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "refresh", text: t("job.retry"), onclick: () => { box.remove(); siteJobInPanel(id, st); } }));
        }
      }
    } catch (_) {}
  });
  return last;
}

// Small models often write the analysis but never call the tool that posts it. Under
// each finished assistant reply on a story page, a button puts the reply into the
// story's own analysis form, where the reader checks it and posts it themselves.
function prefillAnalysis(text) {
  const box = $("anWrite");
  if (!box) return false;
  const f = box.querySelector("form");
  const clean = text.replace(/\r/g, "").trim();
  const first = clean.split("\n").map((l) => l.replace(/^[#>*\-\s\d.]+/, "").replace(/[*_`]/g, "").trim()).find((l) => l.length > 3) || t("an.write");
  f.elements.title.value = first.slice(0, 200);
  f.elements.body.value = clean.slice(0, 12000);
  // A link at the end of a sentence keeps no trailing full stop or comma.
  const urls = (clean.match(/https?:\/\/[^\s)\]>"']+/g) || []).map((u) => u.replace(/[.,;:!?]+$/, ""));
  f.elements.links.value = [...new Set(urls)].slice(0, 20).join("\n");
  const m = assistantModel();
  if (m && !f.elements.model.value) f.elements.model.value = m.slice(0, 80);
  if (/fact.?check|verif/i.test(clean.slice(0, 400))) f.elements.kind.value = "factcheck";
  box.open = true;
  // Keep the chat open beside the page while the reader checks the form (wide
  // screens); on a phone the drawer closes, since it covers the whole page.
  if (window.innerWidth >= 900) {
    if (!drawerDocked()) { document.body.classList.add("drawer-docked"); document.documentElement.style.setProperty("--drawer-room", $("assistant").getBoundingClientRect().width + "px"); }
  } else setAssistant(false);
  requestAnimationFrame(() => box.scrollIntoView({ block: "center" }));
  f.elements.title.focus({ preventScroll: true });
  return true;
}
let publishHooked = false;
function publishButtons() {
  if (publishHooked) return;
  const msgs = $("ns-msgs");
  if (!msgs) return;
  publishHooked = true;
  const timers = new WeakMap();
  const consider = (m) => {
    if (!m.classList || !m.classList.contains("bot") || m.dataset.welcome === "true") return;
    clearTimeout(timers.get(m));
    // Wait until the reply stops changing: it streams in.
    timers.set(m, setTimeout(() => {
      const text = m.innerText || "";
      const next = m.nextElementSibling;
      if (text.length < 300 || (next && next.classList.contains("pub-row"))) return;
      if (!$("anWrite")) return;
      m.after(el("div", { class: "pub-row" },
        el("button", { type: "button", class: "btn-t", text: t("an.fromChat"), onclick: () => prefillAnalysis(text) }),
        el("span", { class: "note", text: t("an.fromChatNote") })));
    }, 1500));
  };
  new MutationObserver((list) => {
    for (const r of list) {
      const m = r.target.nodeType === 1 ? r.target.closest(".ns-msg") : r.target.parentElement && r.target.parentElement.closest(".ns-msg");
      if (m) consider(m);
      for (const n of r.addedNodes) if (n.nodeType === 1 && n.classList.contains("ns-msg")) consider(n);
    }
  }).observe(msgs, { childList: true, subtree: true, characterData: true });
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

async function openAssistant(prefill, opts) {
  if (!assistantCss) {
    assistantCss = true;
    document.head.append(el("link", { rel: "stylesheet", href: "/agent/assistant.css" }));
  }
  setAssistant(true);
  const example = !!(opts && opts.example);
  ownAiExample(example);
  devTraceInView();
  if (example) askSheet(true, $("ownAi").querySelector("summary") || null);
  else $("assistantX").focus();
  const status = $("assistant-status");
  if (!$("ns-msgs")) { status.parentElement.dataset.state = "busy"; status.textContent = t("assist.connecting"); }
  try {
    const { AssistantMount } = await import("/agent/site.js");
    const engine = await AssistantMount.start();
    S.engine = engine;
    siteModelCard();
    askStarters();
    askStatus();
    askWatch();
    resumeJobs();
    if (engine && prefill) AssistantMount.prefill(prefill);
    publishButtons();
  } catch (e) {
    status.parentElement.dataset.state = "warn";
    status.textContent = t("assist.failed");
    console.error(e);
  }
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
  const cli = `claude mcp add --transport http altera-news ${url} \\\n  --header "Authorization: Bearer YOUR_BILLING_KEY"`;
  const conf = JSON.stringify({ mcpServers: { "altera-news": { type: "http", url, headers: { Authorization: "Bearer YOUR_BILLING_KEY" } } } }, null, 2);
  const ask = t("ex.ask", { id });
  const call = JSON.stringify({ name: "improve_story", arguments: {
    id, section: "media", title: t("ex.callTitle"), body: t("ex.callBody"),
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
    if ($("askAdv")) $("askAdv").open = true;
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
  $("discF").addEventListener("submit", findDiscuss);
  $("topicsMore").addEventListener("click", () => $("topics").scrollBy({ left: 200, behavior: "smooth" }));
  $("topics").addEventListener("scroll", topicsMore, { passive: true });
  window.addEventListener("resize", topicsMore);
  $("askBtn").hidden = false;
  $("askBtn").addEventListener("click", () => ($("assistant").hidden ? openAssistant("") : setAssistant(false)));
  iconizing();
  selectionBar();
  askBtnBusy();
  // Escape closes the assistant: its settings first, then the panel. A card or a
  // selection bar open on the page closes first (their own Escape handlers).
  window.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.isComposing || $("assistant").hidden) return;
    if (selBarEl && !selBarEl.hidden) return;
    if (document.querySelector("#assistant dialog[open], #assistant .ns-consent:focus-within")) return;
    e.preventDefault();
    if (!$("askSheet").hidden) askSheet(false); else setAssistant(false);
  }, true);
  // Every chat this browser kept (one per assistant network) and the followed jobs.
  $("askClearAll").addEventListener("click", () => {
    if (!confirm(t("ask.clearAllConfirm"))) return;
    let n = 0;
    try {
      for (const k of Object.keys(localStorage)) if (k.startsWith("nsweb-chat:")) { localStorage.removeItem(k); n++; }
      localStorage.removeItem(JOBS_KEY);
    } catch (_) {}
    const nc = document.getElementById("ns-newchat");
    if (nc) nc.click();
    document.querySelectorAll("#ns-msgs .site-job").forEach((x) => x.remove());
    askBtnBusy();
    $("askClearStatus").textContent = t("ask.cleared", { n });
  });
  turnLogs();
  // Settings icons that are not buttons (the sheet's title and Advanced).
  for (const sp of document.querySelectorAll("#askSheet span[data-icon]")) if (!sp.firstChild) sp.append(ico(sp.dataset.icon));
  // The front agent's instructions, shown by the assistant's own viewer.
  $("askInstr").addEventListener("click", () => { const a = $("agent-app"); if (a) a.dispatchEvent(new CustomEvent("ns-show-instructions")); });
  // The assistant wants its settings (no model yet, a key refused): open the sheet.
  document.addEventListener("ns-open-settings", () => { if ($("askSheet").hidden) askSheet(true, document.getElementById("ns-byok") || null); });
  // A sign-in finished: back to the chat, where the assistant says it is connected.
  document.addEventListener("ns-close-settings", () => {
    if (!$("askSheet").hidden) askSheet(false);
    document.querySelector("#agent-app .ns-inputbar input")?.focus();
  });
  $("assistantX").addEventListener("click", () => setAssistant(false));
  drawerResizing();
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && !$("assistant").hidden && !document.querySelector("dialog[open]") && !document.querySelector(".lk-pop")) setAssistant(false);
  });
  // Back from an AI provider's sign-in (connect-llm-provider): the assistant finishes it as it
  // starts, before anything reads the address. In the sign-in window it hands the code
  // to the tab that opened it and closes.
  const q = new URLSearchParams(location.search);
  if (q.has("state") && (q.has("code") || q.has("error"))) {
    if (q.get("state").startsWith("bcp.")) { openAssistant(""); return; }
    // Back in this tab (when the sign-in tab was blocked): the chat says it connected,
    // or the assistant opens its settings with the reason.
    try { if (sessionStorage.getItem("connect-llm-provider-pending-v1")) openAssistant(""); } catch (_) {}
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
