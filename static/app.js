// Altera News: the reader's page. No framework, no third-party code (the CSP allows
// only this file). Every element is built with el(), never from HTML strings,
// so nothing a source or a commenter wrote can run as markup.
"use strict";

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
function country(code) {
  if (!code) return "";
  try { return new Intl.DisplayNames([S.lang], { type: "region" }).of(code.toUpperCase()) || code; }
  catch (_) { return code; }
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
  "unauthorized", "nohouse", "archived", "own", "fetch", "feed", "feedurl", "kind", "length", "section", "samelang", "stale", "partial", "exists", "bot"];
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

async function loadDict(lang) {
  try { const r = await fetch("/i18n/" + lang + ".json?v=" + S.build); return r.ok ? r.json() : {}; }
  catch (_) { return {}; }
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
function nativeName(code) { return NATIVE[code] || code; }

function langSelect() {
  const s = el("select", { class: "lang", "aria-label": t("lang.pick"),
    onchange: (ev) => setLang(ev.target.value, true) });
  for (const l of S.cfg.languages) s.append(el("option", { value: l.code, text: nativeName(l.code) }));
  s.value = S.lang;
  return s;
}

// Text that lives in index.html.
function staticText() {
  for (const n of document.querySelectorAll("[data-t]")) n.textContent = t(n.dataset.t);
  for (const n of document.querySelectorAll("[data-tp]")) n.setAttribute("placeholder", t(n.dataset.tp));
  for (const n of document.querySelectorAll("[data-ta]")) n.setAttribute("aria-label", t(n.dataset.ta));
  for (const n of document.querySelectorAll("select.lang")) n.setAttribute("aria-label", t("lang.pick"));
  document.title = t("site.title");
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
  box.append(chip("/discussed", t("nav.discussed"), active === "discussed"));
  box.append(chip("/feed", t("nav.feeds"), active === "feed"));
  box.append(chip("/archive", t("nav.archive"), active === "archive"));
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
function refChips(story, nums) {
  const refs = story.refs || [];
  const list = (nums || []).map((n) => refs[n - 1]).filter(Boolean);
  if (!list.length) return el("span", { class: "src gen", text: t("story.general") });
  return el("span", { class: "refs" }, list.map((r) => {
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
function shownTitle(r) {
  // Source titles stay as published unless the reader chose a translation.
  if (!S.trActive || (r.lang && r.lang === S.lang)) return { main: r.title, sub: "" };
  const tr = S.lang === "en" ? (r.titleEn || "") : (r.titleTr || "");
  return { main: r.title, sub: tr && tr !== r.title ? tr : "" };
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
};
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
  const k = kindOf(x);
  const v = toneOf(x);
  if (!text || (!k && v === null)) return text || "";
  const tip = [k ? t("hl." + k) : "", v !== null ? t("hl.toneIs", { tone: t("tone." + (v + 2)) }) : ""].filter(Boolean).join(" · ");
  return el("span", { class: ["hl", k ? "k-" + k : "", v !== null ? "s" + (v + 2) : ""].filter(Boolean).join(" "), title: tip }, text);
}

const HL_KEY = "highlight";
function highlightOn() { try { return localStorage.getItem(HL_KEY) !== "off"; } catch (_) { return true; } }
function setHighlight(on) {
  try { localStorage.setItem(HL_KEY, on ? "on" : "off"); } catch (_) {}
  const s = $("story");
  if (s) s.classList.toggle("hl-on", on);
}

function legend() {
  const sw = (cls, key) => el("span", { class: "lg" }, el("i", { class: "sw " + cls }), t(key));
  const mk = (k) => el("span", { class: "lg" }, el("span", { class: "hl k-" + k, text: t("hl." + k) }));
  const box = el("input", { type: "checkbox", checked: highlightOn() ? "" : null, onchange: (ev) => setHighlight(ev.target.checked) });
  return el("div", { class: "legend", role: "note" },
    el("label", { class: "lg-toggle" }, box, t("hl.toggle")),
    el("div", { class: "lg-group" }, el("span", { class: "lg-h", text: t("hl.reads") }), mk("fact"), mk("claim"), mk("opinion")),
    el("span", { class: "lg" }, el("span", { class: "tone-cells", "aria-hidden": "true" }, TONES.map((x) => el("i", { class: "t" + (x + 2) }))),
      t("lg.tone")),
    el("div", { class: "lg-group" }, el("span", { class: "lg-h", text: t("lg.appeal") }),
      sw("sw-reason", "ap.reason"), sw("sw-emotion", "ap.emotion"), sw("sw-both", "ap.both")),
    el("p", { class: "note lg-note", text: t("hl.note") }));
}

function kicker(s) {
  const n = typeof s.refs === "number" ? s.refs : (s.refs || []).length;
  const rivals = s.rivalRefs ?? (Array.isArray(s.refs) ? s.refs.filter((r) => r.rival).length : 0);
  return el("div", { class: "kick" },
    el("span", { text: t("topic." + (s.topic || "world")) }),
    s.origin && s.origin.country ? el("span", { text: t("story.origin", { c: country(s.origin.country) }) }) : null,
    n ? el("span", { text: t("story.sources", { n }) }) : null,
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
}

// ── front page ─────────────────────────────────────────────────────────────────

async function front() {
  renderTopics("front");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let ed;
  try { ed = await api("GET", "/api/edition?lang=" + S.lang); }
  catch (e) { return setMain(el("p", { class: "empty", text: why(e) })); }
  // While a front page is being built, each story appears as soon as it is ready.
  const content = el("div");
  const box = editionProgress(false, async () => {
    try { await frontStories(content, await api("GET", "/api/edition?lang=" + S.lang)); } catch (_) {}
  });
  setMain(box, content);
  await frontStories(content, ed);
}

async function frontStories(content, ed) {
  const list = ed.stories || [];
  $("ed").textContent = ed.created ? t("edition.of", { when: date(ed.created, true) }) : t("edition.none");
  if (!list.length) return content.replaceChildren(el("p", { class: "empty", text: t("edition.empty") }), await discussedBlock() || "");
  const lead = list[0];
  const leadBox = el("section", { class: "lead" }, kicker(lead),
    el("h1", {}, nav("/story/" + encodeURIComponent(lead.id), lead.title)),
    lead.dek ? el("p", { class: "dek", text: lead.dek }) : null);
  const disc = await discussedBlock();
  content.replaceChildren(...[leadBox,
    list.length > 1 ? el("div", { class: "secthd" }, el("h2", { text: t("edition.more") })) : null,
    list.length > 1 ? grid(list.slice(1)) : null,
    disc].filter(Boolean));
  // The lead story shows its debate on the front page.
  try {
    const full = await api("GET", "/api/stories/" + encodeURIComponent(lead.id) + "?lang=" + S.lang);
    if (full.story.question) leadBox.append(scale(full.story, 2));
    const more = nav("/story/" + encodeURIComponent(lead.id), t("story.read"));
    more.classList.add("readmore");
    leadBox.append(el("p", {}, more));
  } catch (_) {}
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
  const tags = [reply ? el("b", { class: "reply-l", text: t("story.reply") }) : null, apTag(a)].filter(Boolean);
  return el("div", { class: "argb ap-" + (apKind(a) || "none") + (reply ? " reb" : "") },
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
  const box = el("div", {});
  const more = el("button", { class: "ghost", text: t("list.more"), hidden: true });
  setMain(el("div", { class: "secthd" }, el("h2", { text: heading })), intro, box, more);
  let before = null;
  const load = async () => {
    more.disabled = true;
    try {
      const r = await api("GET", "/api/stories?" + query + "&lang=" + S.lang + (before ? "&before=" + before : ""));
      const xs = r.stories || [];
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
  setMain(el("p", { class: "empty", text: t("loading") }));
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

function trBar(id, r) {
  const written = r.written || r.story.lang || "en";
  const shown = r.shown || written;
  if (written === S.lang && shown === written) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  if (shown !== written) {
    return el("div", { class: "tr-bar", role: "note" },
      el("p", {}, t("tr.showing", { lang: nativeName(shown), by: trBy(r.translatedBy) }), " ",
        el("button", { class: "ghost", text: t("tr.original", { lang: nativeName(written) }), onclick: () => { S.trShown.delete(id); storyPage(id); } })));
  }
  const prompt = t("tr.ownPrompt", { id, lang: S.lang });
  const opt = (title, note, ...kids) => el("div", { class: "tr-opt" }, el("h3", { text: title }), el("p", { class: "note", text: note }), ...kids);
  const site = r.translation === "done"
    ? opt(t("tr.ready", { lang: nativeName(S.lang) }), trBy(r.translatedBy),
        el("button", { class: "go", text: t("tr.show"), onclick: () => { S.trShown.add(id); storyPage(id); } }))
    : opt(t("tr.site"), t("tr.siteNote"),
        el("button", { class: "btn-t", text: r.translation === "pending" ? t("tr.wait") : t("tr.siteGo", { lang: nativeName(S.lang) }),
          onclick: (ev) => siteTranslate(id, ev.target, status) }));
  const hasApi = "Translator" in self;
  const browser = opt(t("tr.browser"), hasApi ? t("tr.browserNote") : t("tr.browserNone", { lang: nativeName(written) }),
    hasApi ? el("button", { class: "btn-t", text: t("tr.browserGo"), onclick: () => browserTranslate(written, S.lang, status) }) : null);
  const own = opt(t("tr.own"), t("tr.ownNote"),
    el("p", {}, el("code", { text: mcpUrl() }), " ", el("q", { text: prompt })),
    el("div", { class: "row tight wrap" },
      el("button", { class: "ghost", text: t("imp.copyPrompt"), onclick: () => copy(prompt, status, t("agent.copied")) }),
      el("button", { class: "ghost", text: t("imp.how"), onclick: () => openAssistant("", { example: true }) })));
  return el("div", { class: "tr-bar", role: "note" },
    el("p", {}, el("b", { text: t("tr.written", { lang: nativeName(written) }) }), " ", t("tr.choose", { lang: nativeName(S.lang) })),
    el("div", { class: "tr-opts" }, site, browser, own),
    status);
}

// The site's model, only on request; then the translation is shown.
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

function renderStory(id, r) {
  const st = r.story;
  S.trActive = !!(r.shown && r.written && r.shown !== r.written);
  S.current = { id, title: st.title || "", dek: st.dek || "" };
  const archived = !!r.archived;
  const recStatus = el("span", { class: "note", "aria-live": "polite" });
  const happened = pointList(st.happened, (x) => [hl(x, x.text), " ", refChips(st, x.refs)], "fact");
  const confirmed = pointList(st.confirmed, (x) => [hl(x, x.text), " ", refChips(st, x.refs)], "fact");
  const scroll = window.scrollY;

  const body = el("article", { id: "story", class: highlightOn() ? "hl-on" : null, lang: st.lang || r.written || null },
    el("p", { class: "back" }, nav("/", ico("back"), t("nav.front"))),
    kicker(Object.assign({}, st, { kind: r.kind })),
    el("h1", { text: st.title }),
    st.dek ? el("p", { class: "dek", text: st.dek }) : null,
    trBar(id, r),
    archived ? el("p", { class: "warn" }, t("story.archived"), " ", recoverButton(id, recStatus), " ", recStatus) : null,
    st.notes && st.notes.thin ? el("p", { class: "warn", text: t("story.thin") }) : null,
    agentBox(id, st),
    legend(),
    improveBanner(id, st, archived),
    sentimentBlock(id, st),
    st.question && (st.caseAgainst || []).length ? scale(st) : null,
    happened || confirmed ? el("div", { class: "two" },
      happened ? el("div", { class: "box fact" }, el("h3", {}, factTag(), " ", t("story.happened")), happened) : null,
      confirmed ? el("div", { class: "box fact" }, el("h3", {}, factTag(), " ", t("story.confirmed")), confirmed) : null) : null,
    (st.disputed || []).length ? section(t("story.disputed"), st.disputed.map((d) =>
      el("div", { class: "dispute" }, el("p", { class: "claim" }, hl(d, d.text)),
        el("ul", {}, (d.claims || []).map((c) => el("li", { class: apClass(c) || null }, who(c.by), " ", apTag(c), " ", hl(c, c.says), " ", refChips(st, c.refs))))))) : null,
    (st.perspectives || []).length ? section(t("story.perspectives"), el("div", { class: "persp" }, st.perspectives.map((p) =>
      el("div", { class: apClass(p) || null }, who(p.who), el("span", {}, apTag(p), " ", hl(p, p.view), " ", refChips(st, p.refs)))))) : null,
    languageBlock(id, st),
    crossBlock(st),
    triangulationBlock(id, st),
    provenanceBlock(id, st),
    temporalBlock(id, st),
    mediaBlock(id, st),
    (st.blindSpots || []).length ? section(t("story.blind"), pointList(st.blindSpots, (b) =>
      [el("b", { text: b.side + ": " }), b.omits, " ", refChips(st, b.refs)])) : null,
    coverageBlock(st),
    (st.unknowns || []).length ? section(t("story.unknowns"), pointList(st.unknowns, (u) => [hl(u, u.text), " ", refChips(st, u.refs)])) : null,
    st.why && st.why.text ? section(t("story.why"), el("p", {}, st.why.text, " ", refChips(st, st.why.refs))) : null,
    sourcesBlock(st),
    askBlock(id, st),
    analysesBlock(id, archived),
    commentsBlock(id, archived),
    el("p", { class: "note" }, r.keptUntil ? t("story.kept", { when: date(r.keptUntil) }) : "", " ",
      st.models ? t("story.models", { m: st.models.analysis }) : ""));
  const same = $("story") && $("story").dataset.id === id;
  body.dataset.id = id;
  setMain(body);
  if (same) window.scrollTo(0, scroll);
}

// ── sentiment: how the story's points and its coverage read ────────────────────

// Every labelled point of a story, wherever it sits.
function labelledPoints(st) {
  const out = [];
  const add = (x) => { if (x && (kindOf(x) || toneOf(x) !== null)) out.push(x); };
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
  const kinds = Object.fromEntries(KINDS.map((k) => [k, pts.filter((x) => x.kind === k).length]));
  const cell = (k) => el("div", { class: "kcell" }, el("b", { class: "hl k-" + k, text: String(kinds[k]) }), el("span", { class: "note", text: t("hl." + k + "s") }));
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
    pts.length ? el("div", { class: "kcells" }, KINDS.map(cell)) : null,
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
    AN_CACHE.p = api("GET", "/api/stories/" + encodeURIComponent(id) + "/analyses").then((r) => r.analyses || []).catch(() => []);
  }
  return AN_CACHE.p;
}

function improveBanner(id, st, archived) {
  if (archived) return null;
  const status = el("span", { class: "note", "aria-live": "polite" });
  return el("section", { class: "improve", id: "improve" },
    el("h2", {}, ico("agent"), " ", t("imp.title")),
    el("p", { text: t("imp.text") }),
    el("ol", { class: "imp-steps" },
      el("li", {}, t("imp.step1"), " ", el("code", { text: mcpUrl() }), " ",
        el("button", { class: "ghost", text: t("agent.copyMcp"), onclick: () => copy(mcpUrl(), status, t("agent.mcpCopied")) })),
      el("li", {}, t("imp.step2"), " ", el("q", { text: improvePrompt(id, "provenance") }), " ",
        el("button", { class: "ghost", text: t("imp.copyPrompt"), onclick: () => copy(improvePrompt(id, "provenance"), status, t("agent.copied")) })),
      el("li", {}, t("imp.step3"), " ", el("code", { text: "improve_story" }))),
    el("div", { class: "row" },
      el("button", { class: "go", text: t("imp.example"), onclick: () => openAssistant("", { example: true }) }),
      el("button", { class: "btn-t", text: t("imp.withOurs"), onclick: () => openAssistant(t("imp.oursStarter", { title: st.title })) }),
      status),
    ((st.signals || {}).limits || []).includes("noModel") ? el("p", { class: "note", text: t("lim.noModel") }) : null);
}

function improveFoot(id, section) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  const list = el("div", { class: "imp-list" });
  storyAnalyses(id).then((all) => {
    const mine = all.filter((a) => a.section === section);
    if (!mine.length) return;
    list.append(el("details", { class: "imp-readers", open: mine.length <= 2 ? true : null },
      el("summary", { text: t("imp.readers", { n: mine.length }) }), mine.map((a) => analysis(a, () => storyAnalyses(id, true)))));
  });
  return el("div", { class: "imp-foot" },
    list,
    el("p", {}, el("b", { text: t("imp.foot") }), " ", t("imp.footHow"), " ",
      el("code", { text: "improve_story · section: " + section }), " ",
      el("button", { class: "ghost", text: t("imp.copyPrompt"), onclick: () => copy(improvePrompt(id, section), status, t("agent.copied")) }),
      " ", el("button", { class: "ghost", text: t("imp.how"), onclick: () => openAssistant("", { example: true }) }), status));
}

// ── readers' analyses, made with their own AI models ───────────────────────────

const AN_KINDS = ["factcheck", "research", "sentiment", "analysis", "correction"];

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
    try { list = (await api("GET", "/api/stories/" + encodeURIComponent(id) + "/analyses")).analyses || []; AN_CACHE.id = id; AN_CACHE.p = Promise.resolve(list); }
    catch (e) { failed = why(e); }
    clear(box);
    if (failed) box.append(el("p", { class: "note", text: failed }));
    if (!list.length && !failed) box.append(el("p", { class: "note", text: t("an.none") }));
    for (const a of list) box.append(analysis(a, load));
    if (!archived) box.append(S.me.signedIn ? analysisForm(id, load) : el("p", {}, el("span", { class: "note" }, t("an.signin"), " ", nav("/settings", t("member.how")))));
  };
  load();
  return sec;
}

function analysis(a, reload) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  const kind = AN_KINDS.includes(a.kind) ? a.kind : "analysis";
  const links = (a.links || []).filter((l) => l && l.url);
  return el("article", { class: "an an-" + kind },
    el("div", { class: "cm-head" },
      el("span", { class: "tag an-kind", text: t("an.kind." + kind) }),
      a.section && SECTION_KEYS.includes(a.section) ? el("a", { class: "an-sec", href: "#sig-" + a.section, text: t("sec." + a.section) }) : null,
      memberPic(a.author, 24), el("b", { text: t("an.by", { handle: a.author }) }),
      el("span", { class: "note", text: [date(a.created, true), a.model ? t("an.model", { m: a.model }) : t("an.noModel"),
        a.lang && a.lang !== S.lang ? nativeName(a.lang) : ""].filter(Boolean).join(" · ") })),
    el("h3", { lang: a.lang || null, text: a.title }),
    el("div", { class: "an-body", lang: a.lang || null }, a.body.split(/\n{2,}/).map((p) => el("p", { text: p }))),
    links.length ? el("ol", { class: "an-links" }, links.map((l) => el("li", {}, ext(l.url, l.title || l.url)))) : null,
    a.yours ? el("div", { class: "row" }, el("button", { class: "ghost", text: t("cm.delete"), onclick: async () => {
      if (!confirm(t("an.confirmDelete"))) return;
      try { await api("DELETE", "/api/analyses/" + a.id); await reload(); } catch (e) { status.textContent = why(e); }
    } }), status) : null);
}

function analysisForm(id, reload) {
  const kind = el("select", { "aria-label": t("an.kindL") }, AN_KINDS.map((k) => el("option", { value: k, text: t("an.kind." + k) })));
  const sect = el("select", { "aria-label": t("an.sectionL") }, el("option", { value: "", text: t("an.wholeStory") }),
    SECTION_KEYS.map((k) => el("option", { value: k, text: t("sec." + k) })));
  const title = el("input", { type: "text", maxlength: "200", placeholder: t("an.titleL"), "aria-label": t("an.titleL") });
  const body = el("textarea", { maxlength: "12000", rows: "6", placeholder: t("an.bodyL"), "aria-label": t("an.bodyL") });
  const links = el("textarea", { rows: "2", placeholder: t("an.linksL"), "aria-label": t("an.linksL") });
  const model = el("input", { type: "text", maxlength: "80", placeholder: t("an.modelL"), "aria-label": t("an.modelL") });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const btn = el("button", { class: "btn-t", text: t("an.post") });
  return el("details", { class: "an-write" }, el("summary", { text: t("an.write") }),
    el("form", { class: "cform", onsubmit: async (ev) => {
      ev.preventDefault();
      if (!title.value.trim() || !body.value.trim()) { status.textContent = t("an.need"); return; }
      btn.disabled = true;
      const ls = links.value.split(/\s+/).map((u) => u.trim()).filter((u) => /^https?:\/\//.test(u)).map((url) => ({ url }));
      try {
        await api("POST", "/api/stories/" + encodeURIComponent(id) + "/analyses",
          { kind: kind.value, section: sect.value, title: title.value.trim(), body: body.value.trim(), links: ls, model: model.value.trim(), lang: S.lang });
        await reload();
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
  return section(t("story.sourcesTitle"), el("ol", { class: "srcs" }, refs.map((r) => {
    const tt = shownTitle(r);
    const tags = [country(r.country), t("type." + (r.type || "news")),
      r.state ? t("src.state") : "", r.origin ? t("src.origin") : "",
      r.reader ? t("src.reader") : "", r.lang ? nativeName(r.lang) : ""].filter(Boolean);
    return el("li", {},
      el("div", { class: "src-h" }, namePic(r.outlet || r.site, "outlet", 20), el("b", { text: r.outlet || r.site }),
        el("span", { class: "note", text: tags.join(" · ") }), r.rival ? el("span", { class: "rd", text: t("src.rival") }) : null, toneTag(r.tone)),
      el("div", { lang: r.lang || null }, ext(r.url, tt.main)),
      tt.sub ? el("div", { class: "note", text: tt.sub }) : null);
  })));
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
    clear(out).append(el("p", { class: "note", text: t("ask.thinking") }));
    try {
      const r = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/ask", { question: q, lang: S.lang });
      const a = r.answer || {};
      clear(out).append(el("p", { class: "ans" }, a.answer, " ", refChips(st, a.refs)),
        a.unsure ? el("p", { class: "warn", text: t("ask.unsure") }) : null,
        el("p", { class: "note", text: r.paidBy === "allowance" ? t("ask.allowance") : t("ask.credit") }));
      loadMe();
    } catch (e) { clear(out).append(el("p", { class: "warn" }, why(e), " ", fundsLink(e))); }
    btn.disabled = false;
  } }, input, btn);
  return el("section", { class: "ask blk panel" }, el("h2", { text: t("ask.title") }), el("p", { class: "note", text: t("ask.intro") }), form, out);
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
async function copy(text, status, done) {
  try { await navigator.clipboard.writeText(text); status.textContent = done; }
  catch (_) { status.textContent = t("agent.copyFailed"); }
}

// Every story can be taken to the reader's own assistant: the share sheet (Apple
// Intelligence, Gemini, any app), a ready prompt, a plain-text version any tool
// can read, the MCP address, or the site's own assistant.
function agentBox(id, st) {
  const status = el("span", { class: "note", "aria-live": "polite" });
  const share = navigator.share
    ? el("button", { class: "btn-t", text: t("agent.share"), onclick: async () => {
        try { await navigator.share({ title: st.title, text: agentPrompt(id, st), url: storyLink(id) }); } catch (_) {}
      } })
    : null;
  return el("details", { class: "agentbox" },
    el("summary", {}, ico("agent"), el("span", { class: "sum-t", text: t("agent.title") }),
      el("span", { class: "sum-h" }, t("agent.hint"), ico("more"))),
    el("p", { class: "note", text: t("agent.intro") }),
    el("div", { class: "row" },
      share,
      el("button", { class: "btn-t", text: t("agent.copyPrompt"), onclick: () => copy(agentPrompt(id, st), status, t("agent.copied")) }),
      el("a", { class: "btnlink btn-t", href: plainLink(id), target: "_blank", rel: "noopener" }, t("agent.plain")),
      el("button", { class: "btn-t", text: t("agent.copyMcp"), onclick: () => copy(S.cfg.mcp || location.origin + "/mcp", status, t("agent.mcpCopied")) }),
      el("button", { class: "go", text: t("agent.ask"), onclick: () => openAssistant(t("agent.starter", { title: st.title })) }),
      status),
    el("p", { class: "note", text: t("agent.network", { url: location.origin + "/agent/altera_news" }) }));
}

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

function openDiscuss(seed) {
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
  m.append(el("div", { class: "prog" }, label, el("div", { class: "bar" }, bar)));
  $("discS").textContent = "";
  try {
    // The story is written in the reader's site language.
    const r = await api("POST", "/api/discuss", Object.assign({ lang: S.lang }, seed));
    if (r.story) { $("discP").hidden = true; return go("/story/" + encodeURIComponent(r.story)); }
    $("discS").textContent = r.paidBy === "credit" ? t("disc.credit") : t("disc.allowance");
    // This poll survives page changes, so a reader can keep reading meanwhile.
    busy(true);
    const id = setInterval(async () => {
      try {
        const j = await api("GET", "/api/jobs/" + encodeURIComponent(r.job));
        bar.style.width = (STEPS[j.step] || 8) + "%";
        label.textContent = t("step." + (STEPS[j.step] ? j.step : "start"));
        if (j.status === "done" && j.story) {
          clearInterval(id); busy(false);
          bar.style.width = "100%";
          label.textContent = t("disc.ready");
          $("discM").append(el("p", {}, nav("/story/" + encodeURIComponent(j.story), t("story.read"))));
          loadMe();
          if (!location.pathname.startsWith("/story/")) { $("discP").hidden = true; go("/story/" + encodeURIComponent(j.story)); }
        } else if (j.status !== "running") {
          clearInterval(id); busy(false);
          label.textContent = why({ code: j.error || "failed" });
        }
      } catch (_) {}
    }, 3000);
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
    it.summary ? el("p", { class: "note", text: it.summary }) : null,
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
  const c = S.cfg;
  const status = el("p", { class: "note", "aria-live": "polite" });

  const langBox = section(t("set.lang"), el("p", { class: "note", text: t("set.langIntro") }), langSelect());

  const acct = section(t("set.member"),
    el("p", { class: "price", text: t("set.price", { month: money(c.plans.month.micros), year: money(c.plans.year.micros) }) }),
    el("ul", { class: "points" },
      el("li", { text: t("set.inc.read") }),
      el("li", { text: t("set.inc.comment") }),
      el("li", { text: t("set.inc.discuss", { n: c.allowance.discuss }) }),
      el("li", { text: t("set.inc.ask", { n: c.allowance.ask }) }),
      el("li", { text: t("set.inc.keep") }),
      el("li", { text: t("set.inc.credit") })));
  if (!c.billing.enabled) acct.append(el("p", { class: "warn", text: t("set.billingOff") }));
  else if (!S.me.signedIn) acct.append(signIn(status));
  else acct.append(memberPanel(status));
  acct.append(status);

  const row = (k, v) => [el("dt", { text: t(k) }), el("dd", { text: v })];
  const models = section(t("set.models"),
    el("p", { class: "note", text: t("set.modelsIntro") }),
    el("dl", { class: "kv" },
      row("set.m.analysis", c.models.analysis),
      row("set.m.plan", c.models.plan),
      row("set.m.translate", c.models.translate),
      row("set.m.house", c.house ? t("set.on") : t("set.off")),
      row("set.m.search", (c.search || []).join(", ") || "—"),
      row("set.m.trends", (c.trendSources || []).join(", ")),
      row("set.m.edition", c.edition.enabled ? t("set.every", { n: Math.max(1, Math.round(c.edition.everyMinutes / 60)) }) : t("set.off")),
      row("set.m.retention", t("set.keep", { days: c.retention.days, grace: c.retention.graceDays })),
      c.stats ? row("set.m.stats", t("set.stats", { stories: c.stats.stories ?? 0, comments: c.stats.comments ?? 0, members: c.stats.members ?? 0 })) : null),
    el("p", { class: "note", text: t("set.modelsHow") }));

  const mcp = section(t("set.mcp"),
    el("p", { class: "note", text: t("set.mcpIntro") }),
    el("dl", { class: "kv" }, row("set.mcpUrl", c.mcp || location.origin + "/mcp")),
    el("p", { class: "note", text: t("set.mcpAuth") }));

  setMain(el("div", { class: "secthd" }, el("h2", { text: t("set.title") })), langBox, acct, models, mcp,
    S.me.signedIn ? adminBox() : null);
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

// ── administration: news sources for everyone ─────────────────────────────────

async function adminPage() {
  renderTopics("");
  setMain(el("p", { class: "empty", text: t("loading") }));
  let d;
  try { d = await api("GET", "/api/admin"); }
  catch (e) { return setMain(el("p", { class: "warn", text: why(e) })); }
  if (!d.admin) {
    return setMain(el("div", { class: "secthd" }, el("h2", { text: t("adm.title") })),
      el("p", { class: "note" }, t(d.signedIn ? "adm.notAdmin" : "member.signin"), " ", nav("/settings", t("adm.toSettings"))));
  }
  const status = el("p", { class: "note", "aria-live": "polite" });
  const cur = d.settings;
  // Chosen sources first, in their order, then the others.
  let order = cur.backends.concat(d.known.filter((b) => !cur.backends.includes(b)));
  const on = new Set(cur.backends);
  const tbody = el("tbody");
  const drawRows = () => {
    clear(tbody);
    order.forEach((b, i) => {
      const st = d.stats[b] || {};
      const cb = el("input", { type: "checkbox", "aria-label": b, checked: on.has(b) ? true : null,
        onchange: (ev) => { if (ev.target.checked) on.add(b); else on.delete(b); } });
      const move = (k) => () => { const j = i + k; if (j < 0 || j >= order.length) return; [order[i], order[j]] = [order[j], order[i]]; drawRows(); };
      const state = !st.configured ? t("adm.noKey")
        : st.restingSecs ? t("adm.resting", { n: Math.ceil(st.restingSecs / 60) }) : t("adm.ready");
      tbody.append(el("tr", { class: st.configured ? null : "dim" },
        el("td", {}, cb),
        el("td", {}, el("strong", { text: b }), el("div", { class: "note", text: t("adm.b." + b) })),
        el("td", { text: state, title: st.restingAfter || st.lastError || null }),
        el("td", { class: "num", text: String(st.calls || 0) }),
        el("td", { class: "num", text: String(st.found || 0) }),
        el("td", { class: "num", text: String(st.errors || 0), title: st.lastError || null }),
        el("td", { class: "num", text: st.calls ? String(st.avgMs) : "—" }),
        el("td", { class: "nowrap" },
          el("button", { class: "ghost", "aria-label": t("adm.up"), text: "↑", disabled: i === 0 ? true : null, onclick: move(-1) }),
          el("button", { class: "ghost", "aria-label": t("adm.down"), text: "↓", disabled: i === order.length - 1 ? true : null, onclick: move(1) }))));
    });
  };
  drawRows();
  const th = (k) => el("th", { text: t(k) });
  const table = el("div", { class: "scroll" }, el("table", { class: "tbl" },
    el("thead", {}, el("tr", {}, th("adm.on"), th("adm.source"), th("adm.state"), th("adm.calls"), th("adm.found"), th("adm.errors"), th("adm.ms"), th("adm.order"))), tbody));

  const modes = ["first", "merge", "agree"].map((m) => el("label", { class: "opt" },
    el("input", { type: "radio", name: "mode", value: m, checked: cur.mode === m ? true : null }), " ",
    el("strong", { text: t("adm.mode." + m) }), el("span", { class: "note", text: " " + t("adm.modeHow." + m) })));
  const langs = el("input", { type: "text", value: cur.langs.join(", "), "aria-label": t("adm.langs"), maxlength: "60" });
  const saved = d.saved && d.saved.by ? el("p", { class: "note", text: t("adm.saved", { who: d.saved.by, when: date(d.saved.at, true) }) })
    : el("p", { class: "note", text: t("adm.fromServer") });

  const save = el("button", { class: "go", text: t("adm.save"), onclick: async () => {
    const mode = (modes.map((l) => l.querySelector("input")).find((x) => x.checked) || {}).value || "first";
    const body = { backends: order.filter((b) => on.has(b)), mode, langs: langs.value.split(/[\s,]+/).filter(Boolean) };
    save.disabled = true;
    try { await api("PUT", "/api/admin/search", body); status.textContent = t("adm.done"); await adminPage(); }
    catch (e) { status.textContent = why(e); save.disabled = false; }
  } });
  const reset = el("button", { class: "ghost", text: t("adm.reset"), onclick: async () => {
    if (!confirm(t("adm.resetConfirm", { list: d.defaults.backends.join(", ") }))) return;
    try { await api("DELETE", "/api/admin/search"); await adminPage(); } catch (e) { status.textContent = why(e); }
  } });

  const sources = section(t("adm.sources"),
    el("p", { class: "note", text: t("adm.sourcesIntro") }), table,
    el("h3", { class: "sub", text: t("adm.combine") }), el("div", { class: "opts" }, modes),
    el("h3", { class: "sub", text: t("adm.langs") }), el("p", { class: "note", text: t("adm.langsIntro") }), langs,
    el("div", { class: "row" }, save, reset), saved, status);

  const edition = section(t("ed.title"), editionProgress(true, null),
    el("p", { class: "note" }, t("ed.cmd"), " ", el("code", { text: "kubectl exec -n news deploy/news -- /usr/local/bin/altera-news edition" })));
  setMain(el("div", { class: "secthd" }, el("h2", { text: t("adm.title") })),
    el("p", { class: "note" }, t("adm.running"), " ", ...versionLine()),
    edition, sources, d.newsdata && d.newsdata.settings ? newsdataBox(d.newsdata) : null, d.fetch ? fetchBox(d.fetch) : null, compareBox(), adminsBox(d));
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
      out.replaceChildren(
        tr ? el("p", { class: "note", text: tr }) : null,
        r.translationError ? el("p", { class: "warn", text: t("adm.cmpNoTr") }) : null,
        el("p", { class: "note", text: t("adm.cmpHow") }),
        el("div", { class: "scroll" }, el("table", { class: "tbl" }, el("thead", {}, head), el("tbody", {}, rows))),
        errs.length ? el("details", {}, el("summary", { text: t("adm.cmpErrors", { n: errs.length }) }), el("ul", { class: "points small" }, errs.map((e) => el("li", { text: e })))) : null);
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
  return el("div", {},
    el("p", { text: t("set.signinIntro") }),
    el("button", { class: "go", text: t("set.connect"), onclick: () => connect(status) }),
    el("details", {}, el("summary", { text: t("set.paste") }),
      el("form", { class: "row", onsubmit: async (ev) => {
        ev.preventDefault();
        const v = input.value.trim();
        input.value = "";
        await login(v, status);
      } }, input, el("button", { text: t("set.signinGo") }))));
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

function memberPanel(status) {
  const me = S.me;
  const m = me.member;
  const dl = el("dl", { class: "kv" },
    el("dt", { text: t("set.handle") }), el("dd", {}, memberPic(me.handle, 40), " ", me.handle),
    el("dt", { text: t("set.balance") }), el("dd", {}, money(me.balanceMicros), " · ", ext(me.topup, t("acct.topup"))),
    el("dt", { text: t("set.status") }), el("dd", { text: !m ? t("set.notMember")
      : m.active ? t("set.activeUntil", { when: date(m.paidUntil), plan: t("set.plan." + m.plan) }) : t("set.ended", { when: date(m.paidUntil) }) }),
    m && m.active ? [el("dt", { text: t("set.used") }), el("dd", { text: t("set.usage", {
      d: me.usage.discuss, dn: me.allowance.discuss, a: me.usage.ask, an: me.allowance.ask, when: date(me.usage.resets) }) })] : null);
  const plans = el("div", { class: "row" });
  for (const plan of ["month", "year"]) {
    const price = money(S.cfg.plans[plan].micros);
    plans.append(el("button", { class: plan === "year" ? "go" : null, text: t("set.buy." + plan, { price }), onclick: async (ev) => {
      if (!confirm(t("set.confirmBuy", { price, plan: t("set.plan." + plan) }))) return;
      ev.target.disabled = true;
      try {
        const r = await api("POST", "/api/subscribe", { plan });
        await settingsPage();
        $("main").prepend(el("p", { class: "ok", text: t("set.bought", { when: date(r.paidUntil) }) }));
      } catch (e) { status.replaceChildren(why(e), " ", fundsLink(e) || ""); ev.target.disabled = false; }
    } }));
  }
  const box = el("div", {}, dl, el("h3", { class: "sub", text: m && m.active ? t("set.extend") : t("set.join") }), plans);
  if (m) {
    const cb = el("input", { type: "checkbox", id: "auto", checked: m.autoRenew ? true : null, onchange: async (ev) => {
      try {
        await api("POST", "/api/subscribe/auto", { on: ev.target.checked });
        status.textContent = ev.target.checked ? t("set.autoOn") : t("set.autoOff");
      } catch (e) { status.textContent = why(e); ev.target.checked = !ev.target.checked; }
    } });
    box.append(el("p", {}, el("label", { for: "auto" }, cb, " ", t("set.auto"))));
  }
  box.append(el("p", { class: "note", text: t("set.creditHow") }),
    el("button", { class: "ghost", text: t("set.signout"), onclick: async () => { await api("POST", "/api/logout"); await settingsPage(); } }));
  return box;
}

// ── router ─────────────────────────────────────────────────────────────────────

function go(path) { history.pushState(null, "", path); route(); }

function route() {
  stopTimers();
  S.current = null;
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
  if (!open) b.focus();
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
  ownAiExample(!!(opts && opts.example));
  devTraceInView();
  $("assistantX").focus();
  const status = $("assistant-status");
  if (!status.textContent) status.textContent = t("assist.connecting");
  try {
    const { AssistantMount } = await import("/agent/site.js");
    const engine = await AssistantMount.start();
    if (engine && prefill) AssistantMount.prefill(prefill);
  } catch (e) {
    $("assistant-status").textContent = t("assist.failed");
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
    box.open = true;
    box.scrollIntoView({ block: "start" });
  }
}

async function boot() {
  try { S.cfg = await api("GET", "/api/config"); }
  catch (_) { $("main").textContent = "The news service is not reachable right now. Please try again in a minute."; return; }
  S.en = await loadDict("en");
  await setLang(initialLang(), false);
  $("langTop").replaceChildren(langSelect());
  $("disc").hidden = false;
  $("disc").addEventListener("click", () => openDiscuss());
  $("discX").addEventListener("click", () => { $("discP").hidden = true; });
  $("discF").addEventListener("submit", findDiscuss);
  $("topicsMore").addEventListener("click", () => $("topics").scrollBy({ left: 200, behavior: "smooth" }));
  $("topics").addEventListener("scroll", topicsMore, { passive: true });
  window.addEventListener("resize", topicsMore);
  $("askBtn").hidden = false;
  $("askBtn").addEventListener("click", () => ($("assistant").hidden ? openAssistant("") : setAssistant(false)));
  $("assistantX").addEventListener("click", () => setAssistant(false));
  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && !$("assistant").hidden && !document.querySelector("dialog[open]") && !document.querySelector(".lk-pop")) setAssistant(false);
  });
  await Promise.all([loadTrends(), loadMe()]);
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
