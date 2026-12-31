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

