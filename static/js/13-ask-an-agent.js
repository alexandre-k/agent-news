// ── ask one agent by name ─────────────────────────────────────────────────────
//
// "@" in the assistant's box opens a menu of the agents that can be asked, with their faces,
// and of the partner sites. A message that names one goes to that agent alone:
// - knowitallus, contrarius, nuancius, pedantus and polyglottus run in this browser, as they do when the front
//   desk calls them (static/agent/agent_news.hocon), on the reader's own model;
// - insomnius (and each agent of the newsroom, by its own name), rejectus and lastminutus work
//   on the site: POST /api/agents/{name}/ask, followed until it is done (src/http/ask_agent.rs).
// Several of the first at once go to knowitallus, who asks each of them.
//
// page-side-agent has an "@" menu of its own, of sites only. This one draws into the same box
// right after it, with the sites it found, and takes the keys while it is open.
(function () {
  const HERE = { knowitallus: "agent_desk", contrarius: "skeptic", nuancius: "fact_checker", pedantus: "science_desk", polyglottus: "translator" };
  const SITE = ["insomnius", "rejectus", "lastminutus"];
  // This site's own entry in page-side-agent's menu (its brand, as a handle): knowitallus here.
  const OWN = "agent-news-assistant";
  const HANDLE = /(^|[^\w@])@([a-z0-9][a-z0-9_-]*)/gi;

  let newsroom = []; // the newsroom's agents that are on, by their own names
  let asked = false, known = false, said = "", after = null;
  /** Everyone who can be asked: {name, module, face, does}. */
  function all() {
    const one = (name, module) => ({ name, module, face: name, does: t("at.do." + name) });
    return [...Object.entries(HERE).map(([n, m]) => one(n, m)), ...SITE.filter((n) => n !== "insomnius" || newsroom.length || !known).map((n) => one(n, n)),
      ...newsroom.map((a) => ({ name: a.name, module: a.module, face: "insomnius", does: "insomnius · " + t("at.do.insomnius") }))];
  }
  /** Learn once who works in the newsroom. */
  async function learn() {
    if (asked) return;
    asked = true;
    try {
      const r = await api("GET", "/api/agents");
      newsroom = (r.ask || []).filter((a) => String(a.module).startsWith("newsroom:"));
      known = true;
      sync(false);
    } catch (_) { asked = false; }
  }

  /** The agents a message names, in their order, and the message without the names; null when it names none. */
  function named(text) {
    const by = new Map(all().map((a) => [a.name.toLowerCase(), a])), who = [];
    const rest = String(text || "").replace(HANDLE, (m, before, h) => {
      const a = by.get(h.toLowerCase());
      if (!a) return m;
      if (!who.includes(a)) who.push(a);
      return before;
    }).replace(/[ \t]{2,}/g, " ").replace(/^[\s,:;]+/, "").trim();
    return who.length ? { who, text: rest } : null;
  }

  // ── the menu ──
  const MENU = "ns-mention-menu", OPT = "ns-mention-opt-";
  let sites = [], menu = null; // {start, end, items, i} while it is open
  const box = () => $(MENU), input = () => $("ns-input");
  const isOpen = () => !!(menu && box() && !box().hidden && box().dataset.at);
  function shut() {
    menu = null;
    sites = [];
    const b = box(), f = input();
    if (!b || !b.dataset.at) return;
    delete b.dataset.at;
    b.hidden = true;
    b.replaceChildren();
    if (f) { f.setAttribute("aria-expanded", "false"); f.removeAttribute("aria-activedescendant"); }
  }
  function draw() {
    const b = box(), f = input();
    b.dataset.at = "1";
    b.setAttribute("aria-label", t("at.menu"));
    b.replaceChildren(...menu.items.map((x, i) => {
      const o = el("button", { type: "button", id: OPT + i, class: "ns-mention-item at-item", role: "option", "aria-selected": String(i === menu.i), "data-noicon": "", "data-handle": x.name },
        ANAgentPill.face(x.face), el("span", { class: "at-what" }, el("b", { text: "@" + x.name }), el("span", { text: x.does })));
      o.addEventListener("mousedown", (e) => e.preventDefault()); // the box keeps the focus
      o.addEventListener("click", () => put(x));
      return o;
    }));
    b.hidden = false;
    f.setAttribute("aria-expanded", "true");
    f.setAttribute("aria-activedescendant", OPT + menu.i);
    b.children[menu.i]?.scrollIntoView?.({ block: "nearest" });
  }
  /**
   * Open, follow or shut the menu, by what stands before the cursor.
   *
   * :param fresh: page-side-agent has just drawn its own list for the same words: the sites it
   *   found are in the box, and ours goes in its place.
   */
  function sync(fresh = true) {
    const f = input(), b = box();
    if (!f || !b || document.activeElement !== f) return;
    const end = typeof f.selectionStart === "number" ? f.selectionStart : f.value.length;
    const m = /(?:^|[\s([{"'])@([a-z0-9_-]*)$/i.exec(f.value.slice(0, end));
    // While a turn runs, what is typed guides it: it can't go to somebody else.
    if (!m || turnActive()) return shut();
    learn();
    const q = m[1].toLowerCase();
    if (fresh) {
      const text = (o, c) => o.querySelector(c)?.textContent || "";
      sites = b.hidden ? [] : [...b.querySelectorAll(".ns-mention-item")].filter((o) => !o.classList.contains("at-item") && o.dataset.handle !== OWN)
        .map((o) => ({ name: o.dataset.handle, face: "", does: [text(o, ".ns-mention-label"), t("run.partner")].join(" · ") }));
    }
    const starts = all().filter((a) => a.name.toLowerCase().startsWith(q)), holds = all().filter((a) => !a.name.toLowerCase().startsWith(q) && a.name.toLowerCase().includes(q));
    const items = [...starts, ...holds, ...sites];
    if (!items.length) return shut();
    const was = menu && menu.items[menu.i];
    menu = { start: end - m[1].length - 1, end, items, i: Math.max(0, was && menu.q === q ? items.findIndex((x) => x.name === was.name) : 0), q };
    draw();
  }
  function put(x) {
    const f = input(), at = menu;
    if (!f || !at) return;
    const token = "@" + x.name + " ", before = f.value.slice(0, at.start);
    f.value = before + token + f.value.slice(at.end).replace(/^ /, "");
    shut();
    f.focus();
    try { f.setSelectionRange(before.length + token.length, before.length + token.length); } catch (_) { /* not a text box */ }
    // page-side-agent keeps the draft, and shuts its own menu.
    f.dispatchEvent(new Event("input", { bubbles: true }));
  }
  const inBox = (e) => e.target && e.target.id === "ns-input";
  function keys(e) {
    if (!inBox(e) || !isOpen()) return;
    const n = menu.items.length;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") menu.i = (menu.i + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
    else if ((e.key === "Enter" && !e.isComposing) || e.key === "Tab") { e.preventDefault(); e.stopImmediatePropagation(); return put(menu.items[menu.i]); }
    // Escape goes on to page-side-agent, whose own menu shuts with it, and no further.
    else { if (e.key === "Escape") setTimeout(shut, 0); return; }
    e.preventDefault();
    e.stopImmediatePropagation();
    draw();
  }
  function listen() {
    document.addEventListener("keydown", keys, true);
    for (const k of ["input", "click", "keyup"]) {
      document.addEventListener(k, (e) => {
        if (inBox(e)) { if (k !== "keyup" || !["ArrowDown", "ArrowUp", "Enter", "Tab", "Escape"].includes(e.key)) sync(); }
        else if (k === "click" && isOpen() && !box().contains(e.target)) shut();
      });
    }
  }

  // ── asking ──
  /** What the agent asked reads at this turn, after the page's own note (08-assistant-boot.js). */
  const note = () => said;
  const story = () => S.current && $("story") ? S.current.id : "";

  /** One turn of page-side-agent's engine with another of the network's agents in front. */
  async function inFront(engine, name, go) {
    // Without the network the turn fails by itself, in the engine's own words.
    if (!engine.top?.network) { try { await engine.loadTop(); } catch (_) { return go(); } }
    const net = engine.top.network;
    net.findFrontMan = () => name;
    try { return await go(); } finally { delete net.findFrontMan; }
  }

  /**
   * Run a turn that names agents.
   *
   * :param engine: page-side-agent's engine.
   * :param run: Its runTurn.
   * :param q: What `named` found.
   * :param opts: The turn's options; `agents` has the partner sites the message names.
   */
  async function ask(engine, run, q, opts) {
    const partners = Array.isArray(opts.agents) ? opts.agents : [];
    const onSite = q.who.filter((a) => !(a.name in HERE)), one = q.who.length + partners.length === 1 ? q.who[0] : null;
    after = null;
    if (!q.text) return reply(engine, opts, q, () => t("at.what", { name: q.who[0].name }));
    if (onSite.length) return one ? reply(engine, opts, q, (step) => onTheSite(one, q.text, step)) : reply(engine, opts, q, () => t("at.alone", { name: onSite[0].name }));
    const others = q.who.filter((a) => a.name !== "knowitallus");
    try {
      if (one && others.length) {
        said = `The visitor named you, @${one.name}, and talks to you directly in this chat. Your reply goes to them and not to the main assistant: write it for them, in their language, in short Markdown with links. ` +
          "\"This story\" is the story of the page. Read what you need with your tools first. When they ask for something that isn't your job, say so, and that @knowitallus, the front desk, can take it.";
        return await inFront(engine, one.module, () => run(q.text, { ...opts, agents: undefined }));
      }
      if (others.length) {
        said = "The visitor named these agents: " + others.map((a) => `@${a.name} (your tool ${a.module})`).join(", ") + ". Ask each of them, once, with what the visitor wants and the story's id, " +
          "and give each one's answer under its name, without weighing them for the visitor.";
      }
      return await run(q.text, { ...opts, agents: partners.length ? [{ host: location.host }, ...partners] : undefined });
    } finally { said = ""; }
  }

  /** A turn answered without a model here: `work` gives the text, and `step` runs a part of it as a step the reader sees. */
  async function reply(engine, opts, q, work) {
    const trace = engine.trace, origin = location.host, a = q.who[0];
    const run = trace.start("run", { origin, input: q.text, streamToken: opts._streamToken });
    const agent = trace.start("agent", { parent: run, origin, agent: a.module, network: "agent_news", invocation: "at-" + run });
    const step = async (tool, f) => {
      const s = trace.start("tool", { parent: agent, origin, tool, toolKind: "website" });
      try { const r = await f(); trace.end(s, { resultPreview: "" }); return r; } catch (e) { trace.fail(s, e); throw e; }
    };
    try {
      const text = await work(step);
      trace.end(agent, {});
      engine.history = [...(engine.history || []), { role: "user", content: `@${a.name} ${q.text}` }, { role: "assistant", content: text }].slice(-24);
      trace.end(run, { answerPreview: text.slice(0, 300) });
      return { text, turnId: run };
    } catch (e) {
      trace.fail(agent, e);
      trace.fail(run, e);
      throw e;
    }
  }

  const LONGEST = 15 * 60 * 1000, LOOK = 2000;
  /** An error of the site, in the reader's words. */
  function plain(e, name) {
    const own = { signin: "at.needModel", subscribe: "at.needModel", nostory: "at.needStory", nolink: "at.needLink", stopped: "at.stopped", length: "err.length" }[e.code];
    return new Error(own ? t(own, { name }) : String(why(e)));
  }
  /** Have an agent of the site do it, and wait for its answer. */
  async function onTheSite(a, request, step) {
    const here = story();
    if (a.name !== "lastminutus" && !here) throw plain({ code: "nostory" }, a.name);
    return step("website_ask_agent", async () => {
      let r;
      try { r = await api("POST", "/api/agents/" + encodeURIComponent(a.name) + "/ask", { request, story: here, lang: S.lang }); } catch (e) { throw plain(e, a.name); }
      if (a.name === "lastminutus") return weighing(r);
      for (const t0 = Date.now(); Date.now() - t0 < LONGEST;) {
        await new Promise((ok) => setTimeout(ok, LOOK));
        let j;
        try { j = await api("GET", "/api/jobs/" + encodeURIComponent(r.job)); } catch (_) { continue; } // the next look may get through
        if (j.status === "running") continue;
        if (!j.ask || j.ask.error) throw plain({ code: j.ask?.error?.error, message: j.ask?.error?.message || j.error, data: j.ask?.error }, a.name);
        return told(j.ask, a.name);
      }
      return t("at.slow", { name: a.name });
    });
  }
  const md = (s) => String(s || "").replace(/[[\]]/g, "").replace(/\s+/g, " ").trim();
  const link = (text, url) => /^https?:\/\/[^\s()<>]+$/.test(url || "") ? `[${md(text)}](${url})` : "";
  /** An agent's answer in Markdown: each mark it cites becomes the link behind it. */
  function told(v, name) {
    const by = new Map((v.links || []).map((l) => [l.mark, l]));
    const body = String(v.answer || "").replace(/\[([LPF]?\d{1,3}(?:\s*,\s*[LPF]?\d{1,3})*)\]/g, (_, ms) => {
      const xs = ms.split(",").map((m) => by.get(m.trim())).filter(Boolean).map((l) => link(l.title || l.mark, l.url)).filter(Boolean);
      return xs.length ? "(" + xs.join(", ") + ")" : "";
    }).replace(/ +([.,;])/g, "$1");
    const done = !v.note ? "" : v.note.published ? t("at.published") : t("at.draft");
    after = { note: done, run: v.run };
    if (v.nothing) return t("at.nothing", { name, why: body });
    return (v.note ? `**${md(v.note.title)}**\n\n` : "") + body;
  }
  /** lastminutus: the story is there already, or it is being written and has a card of its own. */
  function weighing(r) {
    const url = r.story ? location.origin + "/story/" + encodeURIComponent(r.story) : "";
    if (r.story) return t("at.exists", { story: link(r.title || r.story, url) || r.title });
    setTimeout(() => followJob({ title: t("at.weighing"), sub: r.title, start: async () => r.job, stepText: stepName, keep: { key: "build:" + r.job, kind: "build", id: "" },
      finish: (j) => j.status === "done" && j.story
        ? ["done", t("bs.done"), [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(j.story) })]]
        : ["failed", String(why({ code: j.error || "failed" }))] }), 0);
    return t("at.started", { title: r.title || "" });
  }

  /** The turn ended: under the answer, what became of it and the way to its steps. Not in the answer, which the reader may publish. */
  function turned() {
    const x = after;
    after = null;
    if (!x) return;
    setTimeout(() => {
      const m = [...document.querySelectorAll("#ns-msgs .ns-msg.bot")].filter(isAnswer).pop();
      if (m) m.after(el("p", { class: "note at-note" }, x.note ? x.note + " " : null, x.run ? nav("/agent-log#" + x.run, t("run.steps")) : null));
    }, 0);
  }

  listen();
  globalThis.ANAskAgent = { named, ask, note, turned, told, all, sync };
})();
