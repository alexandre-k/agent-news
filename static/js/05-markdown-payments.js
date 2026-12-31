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
