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

