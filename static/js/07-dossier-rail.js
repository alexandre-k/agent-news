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

