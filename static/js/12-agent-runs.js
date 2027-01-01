// ── every run of an agent, step by step ──────────────────────────────────────
//
// The Agent Log's list of all that the agents did, newest first: each run of the site's own
// agents (GET /api/agent-runs, src/editorial/runs.rs), and between them the calls the reader
// made (09-agent-pill.js). A run opens into its steps, each with its time to the second, why it
// ended as it did, and the same as JSON to copy. An administrator also gets what went to the
// model, what came back, the errors as they were, and the way to the run's log lines in Grafana.
(function () {
  const PAGE = 40, FIRST = 12;
  // An address such as /agent-log#run-1a2b… opens that run.
  const wanted = () => /^#run-[0-9a-f]+$/.test(location.hash) ? location.hash.slice(1) : "";
  const known = (k) => { const v = t(k); return v === k ? "" : v; };
  const P = () => globalThis.ANAgentPill;
  /** Who ran: two of the runs are the same agent's, a story and the front page. */
  const nameOf = (raw) => P().siteName(raw || "") + (raw === "builds" || raw === "edition" ? " · " + t("run.m." + raw) : "");
  const pretty = (x) => JSON.stringify(x, null, 2);

  /** Why a run ended as it did, in a reader's words. */
  const reason = (code) => code ? known("run.e." + code) || t("run.e.other") : "";
  function outcome(r) {
    if (r.result === "working") return t("run.s.working");
    if (r.result === "cut") return t("run.e.cut");
    if (r.result === "failed") return r.reason === "check" && r.why ? t("run.k.unusable", { why: r.why }) : reason(r.reason || "other");
    return t("run.r." + r.result);
  }
  const badge = (r) => P().badge(r.result === "working" ? "working" : r.result === "failed" ? "failed" : r.result === "cut" ? "stopped" : "done");

  // ── a run's steps ──
  const stage = (s) => (known("step." + s) || known("ed.step." + s) || s).replace(/…$/, "");
  const link = (u) => ext(u, u.replace(/^https?:\/\//, "").slice(0, 80));
  /** What a step was, and the lines under it. */
  function told(s) {
    const why = s.reason ? reason(s.reason) : "", again = s.again ? t("run.k.again") : "";
    switch (s.kind) {
      case "story": return [s.noteTitle ? t("run.k.note", { title: s.noteTitle }) : t("run.k.story")];
      case "read": return [t("run.k.read", { n: s.sources || 0, notes: s.notes || 0 })];
      case "slot": return [t("run.k.slot", { time: P().span(s.ms) })];
      case "model": return [t("run.k.asked", { model: s.model }), why || (s.finish === "length" ? t("run.k.short") : ""),
        s.ok ? t("run.k.size", { sent: s.sent || 0, got: s.got || 0 }) + (s.tokensOut ? " · " + t("run.k.tokens", { in: s.tokensIn, out: s.tokensOut }) : "") : ""];
      // Why it couldn't be used comes first: that is what the reader looks for.
      case "check": return why ? [why, s.why, again] : [s.why ? t("run.k.unusable", { why: s.why }) : t("run.k.check"), again];
      case "links": return [t("run.k.links", { n: s.checked || 0 }), (s.dropped || []).length ? t("run.k.dropped", { n: s.dropped.length }) : "", ...(s.dropped || []).map((d) => [link(d.url), " " + d.why])];
      case "decision": return [t(s.merged ? "run.r.merged" : "run.r.declined"), s.why];
      case "note": return [t("run.k.published", { title: s.noteTitle || "" })];
      case "stage": return [stage(s.stage) + (s.detail && s.detail.title ? ": " + s.detail.title : "")];
      case "asked": return [t("run.k.byReader")];
      case "papers": return [t("run.k.papers", { n: s.found || 0 }) + (s.query ? " “" + s.query + "”" : "")];
      case "factchecks": return [t("run.k.factchecks", { n: s.found || 0 })];
      case "log": return [t("run.k.log", { n: s.entries || 0 })];
      case "problem": return [t("run.k.problem")];
      case "repair": return [t("run.k.repair")];
      case "agent": return [t("run.k.agent", { name: nameOf(s.childAgent) }), nav("/agent-log#" + s.child, t("run.steps"))];
      default: return [s.kind];
    }
  }
  /** A long text, closed until it is asked for. */
  const long = (k, text) => text ? el("details", { class: "run-raw" }, el("summary", { text: t(k) }), el("pre", { text })) : null;
  function stepRow(s) {
    const [head, ...more] = told(s);
    return P().stepRow({ at: s.at, ok: s.ok, ms: s.kind === "model" ? s.ms : 0 }, head,
      more.filter((x) => x && x.length !== 0).map((x) => el("p", { class: "note" }, x)),
      s.error ? el("p", { class: "run-err", text: s.error }) : null,
      long("run.k.system", s.system), long("run.k.prompt", s.prompt), long("run.k.answer", s.answer));
  }

  // ── the list ──
  const site = new Map(); // id → the run as last read, with its steps once it was opened
  const rows = new Map(); // id → {node, was}
  let box = null, more = false, admin = false, grafana = "", days = 14, shown = FIRST, agents = [];
  let only = { show: "all", agent: "", story: "" }, asked = 0, timer = 0, pinned = "";

  const query = (o) => Object.entries(o).filter(([, v]) => v).map(([k, v]) => k + "=" + encodeURIComponent(v)).join("&");
  const filter = () => ({ agent: only.agent, story: only.story, result: only.show === "failed" ? "failed" : "" });
  const fits = (r) => (!only.agent || r.agent === only.agent) && (!only.story || r.story === only.story) && (only.show !== "failed" || r.result === "failed");
  const newest = (a, b) => b.at - a.at || (a.id < b.id ? 1 : -1);
  const siteRuns = () => only.show === "mine" ? [] : [...site.values()].filter((r) => fits(r) && r.id !== pinned).sort(newest);
  /** The reader's own calls that belong among the runs read so far. */
  function mine(oldest) {
    if (only.agent) return [];
    return P().calls().filter((r) => (!only.story || (r.story && r.story.id === only.story)) && (only.show !== "failed" || r.state === "failed") && r.at >= oldest);
  }
  /** Site runs and own calls in one order: {at, id, site} or {at, id, call}. */
  function all() {
    const xs = siteRuns(), oldest = more && xs.length ? xs[xs.length - 1].at : 0;
    return [...xs.map((r) => ({ at: r.at, id: r.id, site: r })), ...mine(oldest).map((r) => ({ at: r.at, id: r.id, call: r }))].sort(newest);
  }

  async function fetchPage(before) {
    const turn = ++asked;
    const d = await api("GET", "/api/agent-runs?" + query({ limit: PAGE, before, ...filter() }));
    if (turn !== asked) return false;
    admin = !!d.admin; grafana = d.grafana || ""; days = d.keptDays || days;
    // The first page again only adds to a list that goes further back.
    if (before || !site.size) more = !!d.more;
    for (const r of d.runs || []) take(r);
    return true;
  }
  /** Keep a run as it now is, and the steps it was read with before. */
  function take(r) {
    const old = site.get(r.id);
    site.set(r.id, { ...(old && old.steps ? { steps: old.steps, stale: old.stale || old.result !== r.result } : {}), ...r });
  }
  async function readSteps(id) {
    const r = await api("GET", "/api/agent-runs/" + encodeURIComponent(id));
    site.set(id, { ...r, stale: false });
    draw();
    return r;
  }

  const address = (id) => location.origin + "/agent-log#" + id;
  /** A run's log lines in Grafana, from just before it started. */
  const inGrafana = (r) => grafana + "?" + query({ "var-run": r.id, from: r.at - 60000, to: r.ms == null ? "now" : r.at + r.ms + 60000 });

  function body(r) {
    const status = el("span", { class: "note", "aria-live": "polite" });
    const share = async (what, done) => { try { await copy(await what(), status, done); } catch (e) { status.textContent = why(e); } };
    return el("div", { class: "run-body" },
      r.story || r.title ? el("p", {}, P().storyLink({ id: r.story, title: r.title })) : null,
      r.why && r.result !== "failed" ? el("p", { text: r.why }) : null,
      r.error ? el("pre", { class: "run-error", text: r.error }) : null,
      !r.steps ? el("p", { class: "note", text: t("loading") }) : r.steps.length ? el("ol", { class: "run-steps" }, r.steps.map(stepRow)) : el("p", { class: "note", text: t("run.noSteps") }),
      el("div", { class: "row tight wrap" },
        el("button", { type: "button", class: "btn-t", "data-icon": "copy", text: t("run.copyJson"), onclick: () => share(async () => pretty(await readSteps(r.id)), t("run.copied")) }),
        el("button", { type: "button", class: "btn-t", "data-icon": "link", text: t("run.copyLink"), onclick: () => share(async () => address(r.id), t("run.copied")) }),
        grafana ? ext(inGrafana(r), t("run.grafana")) : null, status));
  }
  function fill(node, r) {
    const isOpen = node.open || node.getAttribute("open") !== null;
    // What was opened inside stays open when the run moves on, and the summary keeps the focus.
    const opened = new Set([...node.querySelectorAll(".run-raw")].map((d, i) => d.open ? i : -1));
    let head = node.querySelector("summary");
    if (!head) node.append(head = el("summary"));
    for (const x of [...node.children]) if (x !== head) x.remove();
    head.replaceChildren(...[P().face(P().mapAgent(r.agent), r.result === "working" ? "on" : ""),
        el("span", { class: "run-title" }, el("b", { text: nameOf(r.agent) }), el("span", { class: "run-why", text: outcome(r) }), r.title ? el("span", { class: "note", text: r.title }) : null),
        el("span", { class: "run-end" }, badge(r), el("span", { class: "ag-time", text: P().stamp(r.at) }), r.result === "working" ? P().clock(r.at) : r.ms == null ? null : el("span", { class: "ag-time", text: P().span(r.ms) }))]);
    if (isOpen) node.append(body(r));
    [...node.querySelectorAll(".run-raw")].forEach((d, i) => { if (opened.has(i)) d.open = true; });
  }
  function row(r) {
    let x = rows.get(r.id);
    if (!x) {
      const node = el("details", { class: "run-card site-run", id: r.id });
      node.addEventListener("toggle", () => {
        const now = site.get(r.id);
        fill(node, now);
        if (node.open && (!now.steps || now.stale)) readSteps(r.id).catch((e) => { const p = node.querySelector(".run-body .note"); if (p) p.textContent = why(e); });
      });
      rows.set(r.id, x = { node, was: "" });
    }
    const is = JSON.stringify([r, S.lang, grafana, document.documentElement.getAttribute("data-theme")]);
    if (is !== x.was) { x.was = is; fill(x.node, r); }
    return x.node;
  }
  const ownRows = new Map();
  function ownRow(r) {
    // A card that left the page is no longer followed (09-agent-pill.js): it gets a new one.
    if (!ownRows.get(r.id)?.isConnected) ownRows.set(r.id, P().card(r, "log", false));
    return ownRows.get(r.id);
  }

  function filters() {
    const chip = (k) => el("button", { type: "button", class: "fchip", "data-noicon": "", "aria-pressed": String(only.show === k), text: t("run.f." + k), onclick: () => pick({ show: k }) });
    const choice = el("select", { class: "lang", "aria-label": t("run.f.agent"), onchange: (e) => pick({ agent: e.target.value }) },
      el("option", { value: "", text: t("run.f.anyAgent") }), agents.map((a) => el("option", { value: a, selected: only.agent === a, text: nameOf(a) })));
    return el("div", { class: "chips-f run-filters" }, chip("all"), chip("failed"), chip("mine"), choice,
      only.story ? el("button", { type: "button", class: "fchip", "data-noicon": "", "aria-pressed": "true", text: t("run.f.story"), onclick: () => pick({ story: "" }) }) : null);
  }
  function pick(o) {
    only = { ...only, ...o };
    shown = FIRST;
    site.clear();
    more = false;
    pinned = "";
    draw();
    load();
  }

  function draw() {
    if (!box) return;
    const list = box.querySelector(".run-list"), foot = box.querySelector(".run-foot"), top = box.querySelector(".run-top");
    const xs = all(), pin = pinned && site.get(pinned);
    const nodes = [...(pin ? [row(pin)] : []), ...xs.slice(0, shown).map((x) => x.site ? row(x.site) : ownRow(x.call))];
    if (!nodes.length) nodes.push(el("p", { class: "note", text: t(box.dataset.state === "loading" && only.show !== "mine" ? "loading" : only.show === "mine" ? "run.mineNone" : "run.none") }));
    const same = nodes.length === list.children.length && nodes.every((n, i) => n === list.children[i]);
    if (!same) list.replaceChildren(...nodes);
    const at = JSON.stringify([only, admin, grafana, days, S.lang, agents]);
    if (top.dataset.is !== at) {
      top.dataset.is = at;
      top.replaceChildren(el("p", { class: "note", text: only.show === "mine" ? t("run.mineNote") : t("run.allNote", { n: days }) + (admin ? " " + t("run.adminNote") : "") }), filters());
    }
    const rest = xs.length > shown || (more && only.show !== "mine");
    const is = JSON.stringify([rest, xs.length > 0, only.show, S.lang]);
    if (foot.dataset.is === is) return;
    foot.dataset.is = is;
    const status = el("span", { class: "note", "aria-live": "polite" });
    foot.replaceChildren(...[
      rest ? el("button", { type: "button", class: "btn-t", "data-icon": "eye", text: t("run.more"), onclick: () => older(status) }) : null,
      xs.length ? el("button", { type: "button", class: "btn-t", "data-icon": "copy", text: t("run.copyAll"), onclick: () => copyShown(status) }) : null,
      only.show === "mine" && xs.length ? el("button", { type: "button", class: "btn-t", "data-icon": "trash", text: t("run.forget"), onclick: () => { P().forget(); ownRows.clear(); draw(); } }) : null,
      status].filter(Boolean));
  }
  async function older(status) {
    shown += FIRST;
    const xs = siteRuns();
    try { if (more && xs.length < shown) await fetchPage(xs.length ? xs[xs.length - 1].at : 0); }
    catch (e) { status.textContent = why(e); }
    draw();
  }
  /** Every run shown, with its steps, newest first. */
  async function copyShown(status) {
    const xs = all().slice(0, shown), ids = xs.filter((x) => x.site).map((x) => x.id), full = new Map();
    try {
      for (let before = 0; full.size < ids.length;) {
        const d = await api("GET", "/api/agent-runs?" + query({ steps: 1, limit: 50, before, ...filter() }));
        for (const r of d.runs || []) if (ids.includes(r.id)) full.set(r.id, r);
        if (!d.more || !d.runs.length) break;
        before = d.runs[d.runs.length - 1].at;
        if (before < xs[xs.length - 1].at) break;
      }
      await copy(pretty(xs.map((x) => x.call ? { ...x.call, kind: "your call" } : full.get(x.id) || x.site)), status, t("run.copiedN", { n: xs.length }));
    } catch (e) { status.textContent = why(e); }
  }

  /** Read the newest runs, and those that are open and still going. */
  async function load() {
    clearTimeout(timer);
    if (!box || (box.dataset.state && !box.isConnected)) return;
    if (only.show !== "mine" && document.visibilityState !== "hidden") {
      if (!site.size) box.dataset.state = "loading";
      try {
        await fetchPage(0);
        for (const r of [...site.values()]) {
          const x = rows.get(r.id);
          if (x && x.node.open && x.node.isConnected && (r.stale || r.result === "working")) await readSteps(r.id);
        }
        box.dataset.state = "ready";
      } catch (e) {
        box.dataset.state = "failed";
        if (!site.size) box.querySelector(".run-list").replaceChildren(el("p", { class: "note", text: why(e) }));
        if (!site.size) { timer = setTimeout(load, 15000); return; }
      }
    } else box.dataset.state = box.dataset.state || "ready";
    draw();
    timer = setTimeout(load, [...site.values()].some((r) => r.result === "working") ? 5000 : 20000);
  }
  /** Open the run that the address names, wherever it is in the list. */
  async function openWanted() {
    const id = wanted();
    if (!id || !box) return;
    try {
      if (!site.has(id)) { site.set(id, { ...await api("GET", "/api/agent-runs/" + id) }); pinned = id; }
      else if (!all().slice(0, shown).some((x) => x.id === id)) pinned = id;
      draw();
      const x = rows.get(id);
      x.node.open = true;
      x.node.scrollIntoView({ block: "start" });
    } catch (_) {
      box.querySelector(".run-top").append(el("p", { class: "run-err", text: t("run.gone", { n: days }) }));
    }
  }

  /**
   * The Agent Log's part with every run. The router draws it anew each time.
   * :param names: The site's agents, as GET /api/agents names them.
   */
  function section(names) {
    clearTimeout(timer);
    agents = [...names.map((n) => "newsroom:" + n), "reviewer", "builds", "edition"];
    only = { show: location.hash === "#calls" ? "mine" : "all", agent: "", story: new URLSearchParams(location.search).get("story") || "" };
    site.clear(); rows.clear(); ownRows.clear();
    shown = FIRST; more = false; pinned = "";
    box = el("section", { class: "ag", id: "everyRun", "aria-label": t("run.every") },
      el("h2", { class: "rail-h3", text: t("run.every") }), el("div", { class: "run-top" }), el("div", { class: "run-list" }), el("div", { class: "row tight wrap run-foot" }));
    draw();
    setTimeout(async () => { await load(); await openWanted(); }, 0);
    return box;
  }
  window.addEventListener("an-agents", () => { if (box && box.isConnected && box.dataset.state === "ready") load(); });
  window.addEventListener("hashchange", () => { if (box && box.isConnected) openWanted(); });

  globalThis.ANAgentRuns = { section, reason, load };
})();
