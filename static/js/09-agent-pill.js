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
