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

