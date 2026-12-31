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

