// ── router ─────────────────────────────────────────────────────────────────────

function go(path) { history.pushState(null, "", path); route(); }

function route() {
  stopTimers();
  S.current = null;
  S.story = null;
  pageMeta("", "");
  let p = location.pathname;
  try { p = decodeURIComponent(p); } catch (_) {}
  let m;
  renderNav();
  if ((m = p.match(/^\/story\/(.+)\/history$/))) return historyPage(m[1]);
  if ((m = p.match(/^\/story\/(.+)$/))) return storyPage(m[1]);
  if (p === "/agent-log") return agentLogPage();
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
window.AgentNewsPage = {
  ownModel,
  get view() { return pageView(); },
  // During a turn it is the assistant that opens the page.
  go: (path) => { carryChat = turnActive(); go(path); },
  get lang() { return S.lang; },
  get member() { return isMember(); },
  get signedIn() { return !!S.me.signedIn; },
  get handle() { return S.me.handle || ""; },
  get story() { return S.current; },
  selection: () => (typeof selectedTerm === "function" ? selectedTerm() || "" : ""),
  picked: () => pickedBlock(),
  blocks: () => storyBlocks(),
};

// What the assistant's front agent reads about the page at every turn, so a new
// chat about "this story" knows the story even when a small model skips
// website_get_current_view. The runtime adds engine.visitorNote() to the front
// agent's instructions each turn (page-side-agent runner.js).
function clipText(s, n) { s = String(s || "").replace(/\s+/g, " ").trim(); return s.length > n ? s.slice(0, n - 1) + "…" : s; }
function pageNote() {
  const v = pageView();
  const out = ["What the visitor sees right now, read from the page this turn. \"This story\", \"this page\", \"here\" and \"it\" mean what is listed here:"];
  out.push("- Page: " + v.kind + " (" + v.path + ")");
  const st = v.kind === "story" && S.story && S.current ? S.story : null;
  if (st) {
    out.push("- Story id: " + S.current.id + " (pass it as id to website_get_story and the other story tools)");
    out.push("- Title: " + clipText(st.title, 200));
    if (st.dek) out.push("- Summary: " + clipText(st.dek, 500));
    if (st.question) out.push("- Central question: " + clipText(st.question, 300));
    const pts = ((st.narrative && st.narrative.length ? st.narrative : st.happened) || []).filter((x) => x && x.text).slice(0, 6).map((x) => "  · " + clipText(mdPlain(x.text), 240));
    if (pts.length) out.push("- What happened, as the story says (read the whole story with website_get_story):", ...pts);
    const tab = document.querySelector(".art-tab[aria-selected=true]");
    if (tab) out.push("- Article tab open: " + tab.textContent.replace(/\d+$/, "").trim());
    out.push("- Never ask the visitor to paste or name the story: it is the one above.");
  }
  const blk = pickedBlock();
  if (blk && blk.blocks.length) {
    out.push("- The visitor pointed at " + (blk.blocks.length === 1 ? "this block" : "these blocks") + " (to " + blk.kind + "); pass its anchor to website_add_analysis:",
      ...blk.blocks.map((b) => "  · anchor " + b.anchor + " (" + b.label + "): “" + clipText(b.text, 600) + "”"));
  }
  if (localStorage.getItem("autoDistill") === "off") out.push("- The visitor turned off auto-distill: in distilled, give the first two sentences of their text as written, unchanged.");
  const sel = typeof selectedPassage === "function" ? selectedPassage() : "";
  if (sel) out.push("- Words the visitor highlighted: “" + clipText(sel, 1500) + "”");
  out.push("- Visitor's language: " + S.lang + (S.me && S.me.signedIn ? "; signed in" + (isMember() ? " as a member" : "") : "; not signed in"));
  return out.join("\n");
}
function withPageNote(engine) {
  if (!engine || engine._pageNote || typeof engine.visitorNote !== "function") return;
  const base = engine.visitorNote.bind(engine);
  engine.visitorNote = () => [base(), pageNote(), globalThis.ANAskAgent?.note()].filter(Boolean).join("\n\n");
  // page-side-agent sends a message with no @mention straight to the model, with no
  // instructions, tools or note (its ui.js passes agents: [], engine.runTurn's
  // "direct LLM mode"): such a turn never sees the page. On this site every message
  // goes to the site's own front agent, which reads this note and has the site's tools,
  // or to the agent it names with @ (13-ask-an-agent.js).
  if (typeof engine.runTurn === "function") {
    const run = engine.runTurn.bind(engine);
    engine.runTurn = async (text, opts = {}) => {
      turnPage = pageHere();
      const before = [...(engine.history || [])];
      const from = engine.trace?.events?.length || 0;
      const q = opts.interaction ? null : globalThis.ANAskAgent?.named(text);
      const result = q ? await globalThis.ANAskAgent.ask(engine, run, q, opts)
        : await run(text, Array.isArray(opts.agents) && !opts.agents.length ? { ...opts, agents: undefined } : opts);
      const maxSteps = engine.topFrontSpec?.()?.max_steps || 12;
      const problem = unfinished(result, engine.trace?.events?.slice(from) || [], maxSteps);
      if (!problem) return result;
      forgetLastTurn(engine, before);
      throw new Error(t(problem));
    };
  }
  engine._pageNote = true;
}

function assistantPanel() { return document.querySelector(".psa-panel"); }
function assistantOpen() { const p = assistantPanel(); return !!(p && !p.hidden); }
function setAssistant(open) {
  const pa = $("pageAgent");
  if (!pa) return;
  if (open) pa.open(); else pa.close();
}

function askLabels() {
  return {
    title: t("assist.title"),
    subtitle: t("ask.sub"),
    close: t("assist.close"),
    beside: t("ask.beside"),
    settings: t("ask.settings"),
    settingsNote: t("ask.choose"),
    done: t("ask.done"),
    resize: t("assist.resize"),
    resizeV: t("ask.resizeV"),
    dragV: t("ask.dragV"),
    dragH: t("ask.dragH"),
    advanced: t("ask.advanced"),
    instructions: t("ask.instructions"),
    clearAll: t("ask.clearAll"),
    clearAllConfirm: t("ask.clearAllConfirm"),
    cleared: t("ask.cleared"),
    devWhy: t("ask.devWhy"),
    privacy: t("assist.privacy"),
    connecting: t("assist.connecting"),
    failed: t("assist.failed"),
    working: t("ask.working"),
    needModel: t("ask.needModel"),
    modelErr: t("ask.modelErr"),
    ready: S.current && $("story") ? t("ask.readyStory") : t("ask.ready"),
    placeholder: t("ask.placeholder"),
    // page-side-agent 0.5 reads the running turn's status and steps from these too.
    ...Object.fromEntries(TURN_WORD_KEYS.map((k) => [k, t("turn." + k)])),
  };
}
// The words of page-side-agent's status line and step list (its TURN_WORDS), in the
// language files as turn.<key>.
const TURN_WORD_KEYS = ["turnPreparing", "turnStarted", "steeringReceived", "steeringApplied", "agentWorking", "agentDone", "agentFailed", "toolAsking", "toolContacting", "toolChecking", "toolRunning", "toolStillWorking", "toolDone", "toolFailed", "stepFailedNow", "stepSkippedNow", "stepAgent", "stepAsking", "stepContacting", "stepChecking", "stepRunning", "stepLoadSite", "stepLoadPeer", "stepPeerAnswering", "stepModel", "stepCall", "stepConsent", "stepUnreachable", "stepNotMade", "someAgent", "someService", "somePartner", "someModel", "stateRunning", "stateDone", "stateFailed", "stateSkipped", "stoppedAtEnd", "stepsRunning", "stepsDone", "stepsDoneFailed", "stepsEarlier", "alreadySent", "stillStarting"];

function askStartersList() {
  const onStory = !!(S.current && $("story"));
  const title = (S.current && S.current.title) || "";
  const qs = (onStory ? ["ask.q.summary", "ask.q.confirmed", "ask.q.rivals", "ask.q.fake", "ask.q.improve"] : ["ask.q.today", "ask.q.differ", "ask.q.how"]).concat(["ask.q.discuss", "ask.q.ownAi"]);
  return qs.map((q) => {
    if (q === "ask.q.ownAi") return { label: t(q), run: (panel) => { ownAiExample(true); panel.settings(true, $("ownAi")?.querySelector("summary") || null); } };
    if (q === "ask.q.discuss") return { label: t(q), run: () => openDiscuss() };
    if (q === "ask.q.improve") return { label: t(q), prompt: t("imp.oursStarter", { title }) };
    return { label: t(q), prompt: t(q) };
  });
}

let drawStartersFn = null;
function syncPageAgent() {
  const pa = $("pageAgent");
  if (!pa || !customElements.get("page-side-agent")) return;
  const labels = askLabels();
  pa.setAttribute("name", t("assist.title"));
  pa.setAttribute("subtitle", t("ask.sub"));
  if (!pa.engine) {
    pa.welcome = pageWelcome();
    pa.starters = askStartersList();
    pa.labels = labels;
  } else if (pa.panel) {
    Object.assign(pa.panel.labels, labels);
    drawPageStarters();
    pa.panel.status();
    followPage();
  }
  builtinCard();
}
function pageWelcome() { return t(S.current && $("story") ? "ask.welcomeStory" : "ask.welcome"); }
/** The welcome and the suggested questions of the page open now, at the top of the chat. */
function drawPageStarters() {
  const panel = $("pageAgent")?.panel;
  if (panel && drawStartersFn) drawStartersFn(panel, pageWelcome(), askStartersList());
}

// The AI accounts in Assistant settings, after Otari and OpenRouter:
// - PacketWraith Account, the credits account at account.packetwraith.site (it registered
//   this site as "news" in homelab-gitops apps/billing APPS_JSON). Its Connect window posts
//   the key from that exact origin.
// - "Use my own model": a server the visitor names, such as llama-server or llama-swap on
//   their own computer. The browser calls it directly; this site's server never does. A
//   secure page reaches plain http only on this computer (localhost), so a server elsewhere
//   needs an https address and a key.
const ACCOUNT_URL = "https://account.packetwraith.site";
const LOCAL_LLAMA_URL = "http://127.0.0.1:9931/v1";
function siteProviders(clp) {
  return Object.assign({}, clp, {
    packetwraithPay: (opts) => Object.assign(clp.packetwraithPay({ ...opts, wallet: ACCOUNT_URL }), { name: "PacketWraith Account" }),
    localLlama: () => clp.ownServer({ id: "local-llama", name: "Local llama server", placeholder: LOCAL_LLAMA_URL }),
  });
}

let pageAgentReady = null;
function ensurePageAgent() {
  if (pageAgentReady) return pageAgentReady;
  pageAgentReady = (async () => {
    try {
      const [{ definePageSideAgent }, { drawStarters }, { AssistantMount }, { AgentRun }] = await Promise.all([
        import("/agent/page-side-agent/element.js"),
        import("/agent/page-side-agent/mount.js"),
        import("/agent/site.js"),
        import("/agent/agent-run.js").catch(() => ({})), // without it the assistant still answers
      ]);
      drawStartersFn = drawStarters;
      // page-side-agent 0.3 takes connect-llm-provider as its AI provider; 0.2 has no
      // adapter to import and draws the same panel by itself, with the wallet below.
      // Ready before the element upgrades, so a sign-in return still opens the panel.
      repairSavedErrors(localStorage);
      let provider = null;
      try {
        const [{ connectLlmProvider }, clp] = await Promise.all([
          import("/agent/page-side-agent/providers/connect-llm-provider.js"),
          import("/agent/connect-llm-provider/index.js"),
        ]);
        provider = connectLlmProvider(siteProviders(clp), { wallet: { app: "news" }, ownProviders: ["localLlama"] });
      } catch {}
      definePageSideAgent();
      const pa = $("pageAgent");
      if (!pa) return null;
      // Delete any pre-upgrade own properties just in case, then set via prototype setters
      // before connectedCallback's microtask calls _build().
      for (const k of ["labels", "welcome", "starters"]) {
        if (Object.prototype.hasOwnProperty.call(pa, k)) delete pa[k];
      }
      pa.greeting = AssistantMount.GREETING;
      pa.dialogs = AssistantMount.DIALOGS;
      pa.reviewDetails = AssistantMount.reviewDetails;
      pa.provenance = false; // the card under each question says it (09-agent-pill.js)
      if (provider) pa.provider = provider;
      else pa.wallet = { app: "news" };
      pa.onTurn = (d) => {
        ANAgentPill.turned(d);
        ANAskAgent.turned();
        const randHex = (n) => {
          const a = new Uint8Array(n);
          if (globalThis.crypto && crypto.getRandomValues) crypto.getRandomValues(a);
          return Array.from(a, (b) => b.toString(16).padStart(2, "0")).join("");
        };
        const active = globalThis.__anActiveTrace || {};
        const traceId = d?.traceId || active.traceId || randHex(16);
        const rootSpanId = d?.rootSpanId || active.spanId || randHex(8);
        const traceparent = `00-${traceId}-${rootSpanId}-01`;
        const badge = (assistantPanel()?.querySelector(".ns-llmbadge")?.textContent) || "";
        const payload = Object.assign({}, d, {
          page: location.pathname + location.search,
          model: badge.trim(),
          traceId,
          rootSpanId,
          traceparent,
        });
        const body = JSON.stringify(payload);
        fetch("/api/agent/log", {
          method: "POST",
          headers: { "content-type": "application/json", traceparent },
          body,
          keepalive: body.length < 60000,
        }).catch(() => {});
        globalThis.__anActiveTrace = { traceId, spanId: randHex(8), traceparent: `00-${traceId}-${randHex(8)}-01` };
      };
      pa.addEventListener("psa-ready", (ev) => {
        S.engine = ev.detail?.engine || null;
        withPageNote(S.engine);
        watchChats(pa);
        watchStoryChats(pa);
        ensureStoryChat(pa);
        ANAgentPill.follow(S.engine, AgentRun);
        ANAgentPill.place();
        syncPageAgent();
        siteModelCard();
        translateModelCard();
        resumeJobs();
        publishButtons();
        askBtnBusy();
      });
      pa.addEventListener("psa-open", () => {
        document.body.classList.add("an-assistant-open");
        followPage();
        ANAgentPill.place();
        const b = $("askBtn");
        if (b) b.setAttribute("aria-expanded", "true");
      });
      pa.addEventListener("psa-close", () => {
        document.body.classList.remove("an-assistant-open");
        ANAgentPill.place();
        const b = $("askBtn");
        if (b) b.setAttribute("aria-expanded", "false");
      });
      syncPageAgent();
      // Wait a microtask so connectedCallback constructs the SidePanel instance.
      await new Promise((r) => queueMicrotask(r));
      return pa;
    } catch (e) {
      console.error("Assistant setup failed", e);
      pageAgentReady = null;
      return null;
    }
  })();
  return pageAgentReady;
}

// Admins: the model chosen in the Research assistant for every model call of the
// site (analysis, plan, translation, rewrites), through the site's own gateway
// and key; or back to the configured models. Every server follows in a minute.
function assistantModel() {
  return ((S.engine && S.engine.modelOverride) || "").trim();
}
// Translate connect-llm-provider's own words from the "byok.*" keys of the language files.
function builtinCard() {
  const panel = document.getElementById("ns-byok");
  if (panel && S.en) {
    const words = {};
    for (const k of Object.keys(S.en)) if (k.startsWith("byok.")) words[k.slice(5)] = t(k);
    panel.strings = words;
  }
}

// Reader-side override: choose a specific model used only when translating
// stories and text in this browser (stored in localStorage).
const TR_MODEL_KEY = "anTranslateModel";
function translateModelOverride() {
  try { return (localStorage.getItem(TR_MODEL_KEY) || "").trim(); } catch (_) { return ""; }
}
function translateModelCard() {
  const box = $("askTranslateModel");
  if (!box) return;
  const saved = translateModelOverride();
  const main = assistantModel();
  const input = el("input", { type: "text", value: saved, maxlength: 120, autocomplete: "off", placeholder: t("trm.placeholder"), "aria-label": t("trm.title") });
  const status = el("span", { class: "note", "aria-live": "polite" });
  const save = (val) => {
    const clean = String(val || "").trim();
    try {
      if (clean) localStorage.setItem(TR_MODEL_KEY, clean);
      else localStorage.removeItem(TR_MODEL_KEY);
    } catch (_) {}
    translateModelCard();
  };
  const onSubmit = (e) => {
    e.preventDefault();
    const clean = input.value.trim();
    if (clean && !/^[A-Za-z0-9/._:@-]+$/.test(clean)) {
      status.textContent = t("trm.bad");
      return;
    }
    save(clean);
  };
  const form = el("form", { class: "row tight wrap", onsubmit: onSubmit },
    input,
    el("button", { type: "submit", class: "go", "data-icon": "check", text: t("trm.save") }),
    saved ? el("button", { type: "button", class: "ghost", "data-icon": "undo", text: t("trm.reset"), onclick: () => save("") }) : null,
    status);
  box.replaceChildren(...[
    el("p", {}, el("b", { text: t("trm.title") })),
    el("p", { class: "note", text: saved ? t("trm.now", { m: saved }) : t("trm.same", { m: main || t("trm.default") }) }),
    form,
    el("p", { class: "note", text: t("trm.note") }),
  ].filter(Boolean));
}

function siteModelCard() {
  const box = $("askSiteModel");
  if (!box) return;
  if (!S.me.admin) { box.hidden = true; return; }
  box.hidden = false;
  const m = S.cfg.models || {};
  const chosen = assistantModel();
  const status = el("span", { class: "note", "aria-live": "polite" });
  const save = async (method, body) => {
    status.textContent = "";
    try {
      const r = await api(method, "/api/admin/model", body);
      S.cfg.models = r.models;
      status.textContent = t("sm.saved");
      siteModelCard();
    } catch (e) { status.textContent = why(e); }
  };
  // Following: the site moves to the assistant's model as soon as it changes.
  if (m.follow && chosen && chosen !== m.site && !siteModelCard.busy) {
    siteModelCard.busy = true;
    save("PUT", { model: chosen, follow: true }).finally(() => { siteModelCard.busy = false; });
  }
  const follow = el("input", { type: "checkbox", checked: m.follow ? "" : null, disabled: !chosen && !m.follow ? "" : null,
    onchange: (e) => e.target.checked ? save("PUT", { model: chosen || m.site, follow: true }) : save("PUT", { model: m.site || chosen, follow: false }) });
  // replaceChildren writes a null argument as the text "null", so leave those out.
  box.replaceChildren(...[
    el("p", {}, el("b", { text: t("sm.title") })),
    el("p", { class: "note", text: m.site ? t("sm.now", { m: m.site }) : t("sm.configured", { a: m.analysis || "?", p: m.plan || "?", t: m.translate || "?" }) }),
    m.refused ? el("p", { class: "warn", text: t("sm.refused", { m: m.refused }) }) : null,
    el("label", { class: "ask-check" }, follow, " ", el("span", { text: t("sm.follow") })),
    el("div", { class: "row tight wrap" },
      chosen && chosen !== m.site && !m.follow ? el("button", { type: "button", class: "go", "data-icon": "check", text: t("sm.use", { m: chosen }), onclick: () => save("PUT", { model: chosen, follow: false }) }) : null,
      !chosen && !m.site ? el("span", { class: "note", text: t("sm.pick") }) : null,
      m.site ? el("button", { type: "button", class: "ghost", "data-icon": "undo", text: t("sm.reset"), onclick: () => save("DELETE") }) : null,
      status),
    el("p", { class: "note", text: t("sm.note") })].filter(Boolean));
}

// The site's long jobs (a draft, a source refresh, a section fetch) are kept in
// this browser while they run and for a day after, so a reload finds them again
// in the Research panel: running ones are followed on, finished ones show how
// they ended. "New chat" forgets them.
const JOBS_KEY = "siteJobs";
function jobsSaved() {
  try { return JSON.parse(localStorage.getItem(JOBS_KEY) || "[]").filter((j) => Date.now() - j.started < 86400000); } catch (_) { return []; }
}
function jobKeep(j) {
  const xs = jobsSaved().filter((x) => x.key !== j.key);
  xs.push(j);
  try { localStorage.setItem(JOBS_KEY, JSON.stringify(xs.slice(-12))); } catch (_) {}
  askBtnBusy();
}
function askBtnBusy() {
  const b = $("askBtn");
  if (b) b.classList.toggle("has-job", jobsSaved().some((j) => j.state === "running" && Date.now() - j.started < 30 * 60000) || chatUnanswered());
}
// A question kept in the Research chat that has no answer yet (asked before a
// model was set up, or cut off by a reload): the Research button says so.
function chatUnanswered() {
  try {
    return Object.keys(localStorage).some((k) => /^nsweb-chat:[^:]*$/.test(k) &&
      (JSON.parse(localStorage.getItem(k) || "{}").log || []).some((e) => e.role === "user" && !e.steering && (e.state === "waiting" || e.state === "pending")));
  } catch (_) { return false; }
}
let jobsResumed = false;
function resumeJobs() {
  if (jobsResumed || !$("ns-msgs")) return;
  jobsResumed = true;
  $("ns-newchat") && $("ns-newchat").addEventListener("click", () => {
    try { localStorage.setItem(JOBS_KEY, JSON.stringify(jobsSaved().filter((j) => j.state === "running"))); } catch (_) {}
    askBtnBusy();
  });
  openBuilds();
  for (const j of jobsSaved()) {
    if (j.state !== "running") { addJobCard(jobDoneCard(j), j.kind === "topic" ? "" : j.id); continue; }
    if (Date.now() - j.started > 30 * 60000) { jobKeep(Object.assign(j, { state: "failed", text: t("job.lost") })); addJobCard(jobDoneCard(j), j.kind === "topic" ? "" : j.id); continue; }
    if (j.kind === "draft") siteJobInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "refresh") refreshInPanel(j.id, { title: j.title }, j);
    else if (j.kind === "topic") fetchSection(j.topic, () => { if (location.pathname === "/topic/" + j.topic) route(); }, j);
  }
}
// Story builds that failed or were cut off: the reader's own, or every one for
// an admin, each resumable from its first unfinished stage.
// Not in a story's chat (11-story-chats.js): they are about other stories.
async function openBuilds() {
  if (!S.me.signedIn && !S.me.admin) return;
  let r;
  try { r = await api("GET", "/api/builds"); } catch (_) { return; }
  const followed = new Set(jobsSaved().map((j) => j.job).filter(Boolean));
  const list = (r.open || []).filter((b) => !followed.has(b.id)).slice(0, 5);
  if (!list.length) return;
  addJobCard(el("div", { class: "ns-msg bot site-job failed" },
    el("p", { class: "job-h" }, el("b", { text: t("bs.open", { n: list.length }) })),
    list.map((b) => el("div", { class: "bs-open" },
      el("p", {}, el("b", { text: b.title || b.id }), " ", el("span", { class: "note", text: t("bs.kind." + b.kind) + " · " + date(b.updated, true) })),
      buildView(b),
      el("button", { type: "button", class: "go", "data-icon": "refresh", text: t("bs.resume"), onclick: (ev) => {
        ev.target.closest(".bs-open").remove();
        followJob({ title: t("bs.resumed"), sub: b.title, start: () => resumeBuild(b.id), stepText: stepName, keep: { key: "build:" + b.id, kind: "build", id: b.story || "" },
          finish: (j) => j.status === "done" && j.story
            ? ["done", t("bs.done"), [el("button", { type: "button", class: "ghost", "data-icon": "eye", text: t("rf.show"), onclick: () => storyPage(j.story) })]]
            : ["failed", t("rf.failed", { why: j.error || "" })] });
      } })))), "");
}

function jobDoneCard(j) {
  const open = j.kind === "topic" ? "/topic/" + j.topic : "/story/" + j.id;
  return el("div", { class: "ns-msg bot site-job " + (j.state === "done" ? "done" : "failed"), "data-restored": "true" },
    el("p", { class: "job-h" }, el("b", { text: j.head || "" }), " ", el("span", { class: "note", text: j.title || "" })),
    el("p", { class: "job-row" }, el("span", { class: "job-phase", text: j.text || "" }), el("span", { class: "job-clock", text: " · " + date(j.started / 1000, true) })),
    el("div", { class: "row tight wrap" }, el("a", { class: "btn ghost", href: open, "data-icon": "eye", text: t("rf.show") })));
}

// A job the site's model runs for an admin (a rewrite draft), followed in the
// Research panel: what it is doing, its thinking, then the article as it is written.
async function siteJobInPanel(id, st, resume) {
  await openAssistant("");
  let msgs = null;
  for (let i = 0; i < 50 && !(msgs = $("ns-msgs")); i++) await new Promise((r) => setTimeout(r, 200));
  const phase = el("span", { class: "job-phase" });
  const clock = el("span", { class: "job-clock" });
  const think = el("p", { class: "job-think" });
  const article = el("div", { class: "job-article md" });
  const actions = el("div", { class: "row tight wrap" });
  const box = el("div", { class: "ns-msg bot site-job", role: "status", "aria-live": "polite" },
    el("p", { class: "job-h" }, el("b", { text: t("job.title") }), " ", el("span", { class: "note", text: (resume && resume.title) || st.title || (S.current && S.current.title) || "" })),
    el("p", { class: "job-row" }, el("i", { class: "job-spin", "aria-hidden": "true" }), phase, clock), think, article, actions);
  addJobCard(box, id);
  const t0 = resume ? resume.started : Date.now();
  const saved = { key: "draft:" + id, kind: "draft", id, title: (resume && resume.title) || st.title || "", head: t("job.title"), started: t0, state: "running" };
  let last = null, painted = "";
  const show = (d) => {
    last = d;
    box.dataset.debug = JSON.stringify({ question: t("cx.site"), job: Object.assign({}, d, { text: (d.text || "").slice(-2000) }) });
    const n = d.attempt > 1 ? " (" + t("job.attempt", { n: d.attempt }) + ")" : "";
    phase.textContent = d.status === "done" ? t("job.done", { n: (d.body || "").length })
      : d.status === "failed" ? t("cx.failed", { why: d.why || "" })
      : d.phase === "writing" ? t("job.writing", { n: d.chars || 0 }) + n
      : d.phase === "thinking" ? t("job.thinking") + n : t("job.waiting");
    box.classList.toggle("done", d.status === "done");
    box.classList.toggle("failed", d.status === "failed");
    think.textContent = d.phase === "thinking" && d.thinking ? "“" + d.thinking.replace(/\s+/g, " ").slice(-320) + "”" : "";
    const text = d.status === "done" ? d.body : d.text || "";
    if (text && text !== painted) { painted = text; article.replaceChildren(...md(text.replace(/^…/, ""))); }
    if (msgs && box.isConnected) msgs.scrollTop = msgs.scrollHeight;
  };
  const tick = setInterval(() => { clock.textContent = " · " + Math.round((Date.now() - t0) / 1000) + " s"; }, 1000);
  show({ status: "pending", phase: "waiting" });
  if (!resume) {
    try { await api("POST", "/api/stories/" + encodeURIComponent(id) + "/rewrite"); }
    catch (e) { clearInterval(tick); show({ status: "failed", why: e.code === "nohouse" ? t("cx.noModel") : why(e) }); return; }
  }
  jobKeep(saved);
  const stop = every(1200, async () => {
    try {
      const d = await api("GET", "/api/stories/" + encodeURIComponent(id) + "/rewrite");
      show(d);
      if (d.status === "done" || d.status === "failed" || Date.now() - t0 > 15 * 60 * 1000) {
        stop(); clearInterval(tick);
        jobKeep(Object.assign(saved, { state: d.status === "done" ? "done" : "failed", text: phase.textContent }));
        if (d.status === "done") {
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "edit", text: t("job.open"), onclick: () => { setAssistant(window.matchMedia("(max-width:720px)").matches ? false : !assistantOpen()); rewriteEditor(id, st, d); } }));
          if ($("story") && $("story").dataset.id === id) rewriteEditor(id, st, d);
        } else {
          actions.replaceChildren(el("button", { type: "button", class: "ghost", "data-icon": "refresh", text: t("job.retry"), onclick: () => { dropJobCard(box); siteJobInPanel(id, st); } }));
        }
      }
    } catch (_) {}
  });
  return last;
}

// An assistant reply as the Markdown it was written in, read back from its bubble:
// the bubble's text (innerText) loses tables, bold, headings and lists, which is
// how published analyses came out flat. Only the reply itself: not its time, its
// buttons or "How this answer was made".
const MD_SKIP = ".ns-msg-meta, .ns-provenance, .pub-row, button, time, script, style, [aria-hidden=true]";
function domToMd(root) {
  const esc = (s) => s.replace(/\|/g, "\\|");
  const inline = (n) => {
    if (n.nodeType === 3) return n.nodeValue.replace(/\s+/g, " ");
    if (n.nodeType !== 1 || n.matches(MD_SKIP)) return "";
    const inner = () => [...n.childNodes].map(inline).join("");
    switch (n.tagName) {
      case "STRONG": case "B": { const x = inner().trim(); return x ? "**" + x + "**" : ""; }
      case "EM": case "I": { const x = inner().trim(); return x ? "*" + x + "*" : ""; }
      case "DEL": case "S": { const x = inner().trim(); return x ? "~~" + x + "~~" : ""; }
      case "CODE": return "`" + n.textContent + "`";
      case "BR": return "\n";
      case "A": { const h = n.getAttribute("href") || ""; const x = inner().trim(); return /^https?:\/\//.test(h) && x ? "[" + x + "](" + h + ")" : x; }
      default: return inner();
    }
  };
  const blocks = (n, depth) => {
    const out = [];
    for (const c of n.childNodes) {
      if (c.nodeType === 3) { if (c.nodeValue.trim()) out.push(c.nodeValue.trim()); continue; }
      if (c.nodeType !== 1 || c.matches(MD_SKIP)) continue;
      const tag = c.tagName;
      if (/^H[1-6]$/.test(tag)) out.push("#".repeat(Math.min(6, Number(tag[1]))) + " " + inline(c).trim());
      else if (tag === "P") { const x = inline(c).trim(); if (x) out.push(x); }
      else if (tag === "UL" || tag === "OL") out.push(list(c, depth));
      else if (tag === "BLOCKQUOTE") out.push(blocks(c, depth).split("\n").map((l) => "> " + l).join("\n"));
      else if (tag === "PRE") out.push("```\n" + c.textContent.replace(/\n$/, "") + "\n```");
      else if (tag === "HR") out.push("---");
      else if (tag === "TABLE") out.push(table(c));
      else { const x = blocks(c, depth); if (x) out.push(x); }
    }
    return out.filter(Boolean).join("\n\n");
  };
  const list = (n, depth) => {
    const ordered = n.tagName === "OL";
    let k = Number(n.getAttribute("start")) || 1;
    return [...n.children].filter((li) => li.tagName === "LI").map((li) => {
      const own = [...li.childNodes].filter((c) => !(c.nodeType === 1 && (c.tagName === "UL" || c.tagName === "OL"))).map((c) => c.nodeType === 1 && c.tagName === "P" ? inline(c) : inline(c)).join(" ").replace(/\s+/g, " ").trim();
      const subs = [...li.children].filter((c) => c.tagName === "UL" || c.tagName === "OL").map((c) => list(c, depth + 1));
      return "  ".repeat(depth) + (ordered ? (k++) + ". " : "- ") + own + (subs.length ? "\n" + subs.join("\n") : "");
    }).join("\n");
  };
  const table = (n) => {
    const rows = [...n.querySelectorAll("tr")].map((tr) => [...tr.children].filter((c) => c.tagName === "TD" || c.tagName === "TH").map((c) => esc(inline(c).replace(/\s+/g, " ").trim())));
    if (!rows.length) return "";
    const w = Math.max(...rows.map((r) => r.length));
    const line = (r) => "| " + Array.from({ length: w }, (_, i) => r[i] || "").join(" | ") + " |";
    return [line(rows[0]), "|" + " --- |".repeat(w), ...rows.slice(1).map(line)].join("\n");
  };
  return blocks(root, 0).replace(/\n{3,}/g, "\n\n").trim();
}

// Small models often write the analysis but never call the tool that posts it. Under
// each finished assistant reply on a story page, a button sends the reply as a review
// note on this story, as the reader's own: the desk agent then reads it and merges it
// into the article or keeps it beside it, as for any note. A reply that failed gets
// "Try again" in its place (10-failed-replies.js).
const NOTE_MAX = 24000;
function noteFromReply(text) {
  const clean = text.replace(/\r/g, "").trim();
  const lines = clean.split("\n");
  const heading = lines.find((l) => /^#{1,3}\s/.test(l));
  const first = (heading || lines.find((l) => l.replace(/[#>*\-\s\d.|]+/, "").trim().length > 3) || t("an.write"))
    .replace(/^[#>*\-\s\d.]+/, "").replace(/[*_`]/g, "").trim();
  // A link at the end of a sentence keeps no trailing full stop or comma.
  const urls = (clean.match(/https?:\/\/[^\s)\]>"'|]+/g) || []).map((u) => u.replace(/[.,;:!?]+$/, ""));
  // The bottom line, where the answer has one, is the note's gist.
  const bottom = clean.split(/\n{2,}/).find((p) => /^\**\s*(bottom line|verdict|in short|conclusion)\b/i.test(p.replace(/^#+\s*/, "")));
  const gist = (bottom || "").replace(/^[#*\s]*(bottom line|verdict|in short|conclusion)\s*:?\**\s*:?\s*/i, "").replace(/[*_`]/g, "").trim();
  const kind = /deep.?check|fact.?check|verif|likely|unlikely|can.t tell/i.test(clean.slice(0, 600) + gist) ? "factcheck" : "analysis";
  return { kind, title: first.slice(0, 200), body: clean.slice(0, NOTE_MAX), cut: clean.length > NOTE_MAX,
    links: [...new Set(urls)].slice(0, 20).map((url) => ({ url })), distilled: gist.slice(0, 600) };
}
// Each chat belongs to the page it began on: its story, or the front page and the day.
// page-side-agent keeps the chats (nsweb:chats); this site keeps, apart, which page
// each one began on (nsweb:chatPages), names the chat after it, and sends a chat's
// review note only to its own story. Chats from before this list have no page, so
// they get no button rather than a guess.
const CHAT_PAGES = "nsweb:chatPages";
const oldChats = new Set();
function chatPages() {
  try { return JSON.parse(localStorage.getItem(CHAT_PAGES) || "{}") || {}; } catch (_) { return {}; }
}
function saveChatPages(m) {
  const keep = Object.entries(m).sort((a, b) => (b[1].at || 0) - (a[1].at || 0)).slice(0, 300);
  try { localStorage.setItem(CHAT_PAGES, JSON.stringify(Object.fromEntries(keep))); } catch (_) {}
}
function chatStore() { return $("pageAgent")?.panel?.history || null; }
function pageHere() {
  const path = location.pathname;
  const id = storyIdHere();
  if (id && $("story")) return { story: id, title: (S.current && S.current.title) || "", path };
  const day = new Date().toLocaleDateString(S.lang || "en", { month: "short", day: "numeric" });
  if (path === "/") return { title: t("chat.front", { day }), path };
  const name = (document.title || "").replace(/\s*·\s*Agent News$/, "").replace(/^Agent News(:.*)?$/, "").trim();
  return { title: name ? t("chat.page", { name, day }) : t("chat.front", { day }), path };
}
/** The page the open chat began on, saving it (and naming the chat) on its first turn. */
function linkActiveChat(page) {
  const h = chatStore();
  const id = h && shownChatId(h);
  if (!id || oldChats.has(id)) return null;
  const m = chatPages();
  if (m[id]) return m[id];
  const chat = h.get(id);
  if (chat && chat.messages && chat.messages.length > 2) { oldChats.add(id); return null; }
  const p = Object.assign({}, page || turnPage || pageHere(), { at: Date.now() });
  m[id] = p;
  saveChatPages(m);
  if (p.title && h.rename(id, p.title)) $("pageAgent")?.panel?.renderHistory?.();
  return p;
}
function activeChatPage() {
  const h = chatStore();
  const id = h && shownChatId(h);
  if (!id) return null;
  return chatPages()[id] || null;
}
function watchChats(pa) {
  const app = assistantPanel()?.querySelector("#agent-app");
  // A chat reopened from the list: one with no saved page is from before, so it stays unlinked.
  if (app && !app.dataset.chatWatch) {
    app.dataset.chatWatch = "1";
    app.addEventListener("psa-load-chat", (ev) => {
      const id = ev.detail?.chat?.id;
      if (id && !chatPages()[id] && (ev.detail.chat.messages || []).length) oldChats.add(id);
      setTimeout(refreshPubRows, 0);
    });
  }
  const h = chatStore();
  keepFailures(h);
  const id = h && h.activeId();
  const c = id && h.get(id);
  if (c && (c.messages || []).length && !chatPages()[id]) oldChats.add(id);
  if (!pa.dataset.chatWatch) {
    pa.dataset.chatWatch = "1";
    pa.addEventListener("psa-turn", () => setTimeout(linkActiveChat, 0));
  }
}

const SENT_NOTES = "nsweb:sentNotes";
function sentNotesMap() {
  try { return JSON.parse(localStorage.getItem(SENT_NOTES) || "{}") || {}; } catch (_) { return {}; }
}
function noteHash(s) {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 16777619); }
  return (h >>> 0).toString(36);
}
function noteSentKey(storyId, text) {
  const n = noteFromReply(text);
  return (storyId || "") + ":" + noteHash(n.title + "\n" + n.body);
}
function isNoteSent(key) { return !!sentNotesMap()[key]; }
function markNoteSent(key) {
  const m = sentNotesMap();
  m[key] = Date.now();
  const keep = Object.entries(m).sort((a, b) => (b[1] || 0) - (a[1] || 0)).slice(0, 500);
  try { localStorage.setItem(SENT_NOTES, JSON.stringify(Object.fromEntries(keep))); } catch (_) {}
}

function storyIdHere() {
  const s = $("story");
  return (s && s.dataset.id) || (S.current && S.current.id) || "";
}
async function sendAsNote(text, row, storyId) {
  const id = storyId || "";
  const status = row.querySelector(".note");
  const btn = row.querySelector("button");
  if (!id) { status.textContent = t("an.sendNoStory"); return; }
  const sentKey = noteSentKey(id, text);
  if (isNoteSent(sentKey)) { btn.textContent = t("an.sent"); btn.disabled = true; return; }
  if (!S.me.signedIn && !S.cfg.visitorNotes) { status.replaceChildren(t("an.signin"), " ", byAgent()); return; }
  const n = noteFromReply(text);
  btn.disabled = true;
  status.textContent = t("an.sending");
  const payload = { kind: n.kind, section: "", title: n.title, body: n.body, links: n.links, distilled: n.distilled, model: (assistantModel() || "").slice(0, 80), lang: S.lang };
  const submitNote = async (hdrs) => {
    const res = await api("POST", "/api/stories/" + encodeURIComponent(id) + "/analyses", payload, hdrs);
    AN_CACHE.id = null;
    markNoteSent(sentKey);
    btn.textContent = t("an.sent");
    btn.disabled = true;
    status.textContent = t(n.cut ? "an.sentCut" : "an.sentNote", { n: NOTE_MAX.toLocaleString() });
    if (S.current && S.current.id === id) loadNotes(id, S.current).catch(() => {});
    if (res && res.id && $("note-" + res.id)) { railTab("notes"); }
  };
  try {
    await submitNote();
  } catch (e) {
    if (e && e.status === 402) status.replaceChildren(tipBoxFor402(e, submitNote));
    else status.textContent = why(e);
    btn.disabled = false;
  }
}
/** After another chat is opened: drop the buttons drawn for the last one. */
function refreshPubRows() {
  const msgs = $("ns-msgs");
  if (!msgs) return;
  msgs.querySelectorAll(".pub-row").forEach((r) => r.remove());
  msgs.querySelectorAll(".ns-msg[data-pub]").forEach((m) => { delete m.dataset.pub; });
  if (reconsider) reconsider();
}
let publishHooked = false;
let reconsider = null;
function publishButtons() {
  if (publishHooked) return;
  const msgs = $("ns-msgs");
  if (!msgs) return;
  publishHooked = true;
  const consider = (m) => {
    const next = m.nextElementSibling;
    if (m.dataset.pub || (next && next.classList.contains("pub-row"))) return;
    if (m.classList && m.classList.contains("ns-error")) { m.dataset.pub = "1"; retryRow(m); return; }
    if (!isAnswer(m)) return;
    const text = domToMd(m) || m.innerText || "";
    if (text.length < 300) return;
    // The story this chat began on, never the page open now.
    const p = linkActiveChat() || activeChatPage();
    if (!p || !p.story) return;
    m.dataset.pub = "1";
    const row = el("div", { class: "pub-row" });
    const here = storyIdHere() === p.story;
    const sent = isNoteSent(noteSentKey(p.story, text));
    const btn = el("button", { type: "button", class: "btn-t", "data-icon": "check", text: sent ? t("an.sent") : t("an.fromChat"),
      disabled: sent || null, onclick: () => sendAsNote(domToMd(m) || text, row, p.story) });
    const noteEl = sent
      ? el("span", { class: "note", "aria-live": "polite", text: t("an.sentNote", { n: NOTE_MAX.toLocaleString() }) })
      : el("span", { class: "note", "aria-live": "polite" }, here ? t("an.fromChatNote") : t("an.fromChatOther"), " ", t("an.noteFor"), " ",
          nav("/story/" + encodeURIComponent(p.story), p.title || t("an.thatStory")));
    row.append(btn, noteEl);
    m.after(row);
  };
  reconsider = () => msgs.querySelectorAll(".ns-msg").forEach(consider);
  new MutationObserver((list) => {
    for (const r of list) {
      const m = r.target.nodeType === 1 ? r.target.closest(".ns-msg") : r.target.parentElement && r.target.parentElement.closest(".ns-msg");
      if (m) consider(m);
      for (const n of r.addedNodes) if (n.nodeType === 1 && n.classList.contains("ns-msg")) consider(n);
    }
  }).observe(msgs, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ["class"] });
  reconsider();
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

// Open the assistant and send `prompt` at once, as a starter does.
async function askAssistant(prompt) {
  const engine = await openAssistant(prompt);
  const input = $("ns-input"), send = $("ns-send");
  if (!engine || !input || !send) return false;
  input.value = prompt;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  send.click();
  return true;
}

function syncStickyOffsets() {
  const mast = document.querySelector(".mast");
  const dosTabs = document.querySelector(".dos-tabs");
  const root = document.documentElement.style;
  if (mast) root.setProperty("--mast-h", Math.floor(mast.getBoundingClientRect().height) + "px");
  if (dosTabs && dosTabs.offsetParent !== null) {
    root.setProperty("--dos-tabs-h", Math.floor(dosTabs.getBoundingClientRect().height) + "px");
  } else {
    root.setProperty("--dos-tabs-h", "0px");
  }
}

async function openAssistant(prefill, opts) {
  const pa = await ensurePageAgent();
  if (!pa) return null;
  const example = !!(opts && opts.example);
  ownAiExample(example);
  const engine = await pa.open(prefill || "");
  if (engine) { S.engine = engine; withPageNote(engine); }
  if (example && pa.panel) pa.panel.settings(true, $("ownAi")?.querySelector("summary") || null);
  return engine;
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
  const cli = `claude mcp add --transport http agent-news ${url}`;
  const conf = JSON.stringify({ mcpServers: { "agent-news": { type: "http", url } } }, null, 2);
  const ask = t("ex.ask", { id });
  const call = JSON.stringify({ name: "improve_story", arguments: {
    id, section: "provenance", title: t("ex.callTitle"), body: t("ex.callBody"),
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
  // Everything the first view needs is asked for at once, not one after another.
  const guess = initialLang();
  if (guess !== "en") loadDict(guess);
  const meP = api("GET", "/api/me").catch(() => ({ signedIn: false }));
  // The front page's edition too, in the language the reader most likely reads.
  if (location.pathname === "/") S.edPre = { lang: guess, p: api("GET", "/api/edition?lang=" + guess).catch(() => null) };
  const [cfg, en] = await Promise.all([api("GET", "/api/config").catch(() => null), loadDict("en")]);
  if (!cfg) { $("main").textContent = "The news service is not reachable right now. Please try again in a minute."; return; }
  S.cfg = cfg;
  // Without English, labels would show as their keys ("nav.front"): ask once more.
  S.en = Object.keys(en).length ? en : await loadDict("en");
  await setLang(guess, false);
  $("langTop").replaceChildren(langSelect(true));
  $("discX").addEventListener("click", () => { $("discP").hidden = true; });
  $("topicsMore").addEventListener("click", () => $("topics").scrollBy({ left: 200, behavior: "smooth" }));
  $("topics").addEventListener("scroll", topicsMore, { passive: true });
  window.addEventListener("resize", () => { topicsMore(); syncStickyOffsets(); });
  requestAnimationFrame(syncStickyOffsets);
  $("discF").addEventListener("submit", findDiscuss);
  $("askBtn").hidden = false;
  iconizing();
  ANAgentPill.mount();
  selectionBar();
  askBtnBusy();
  const q = new URLSearchParams(location.search);
  if (q.has("state") && (q.has("code") || q.has("error"))) {
    if (q.get("state").startsWith("bcp.")) { await openAssistant(""); return; }
    // Back in this tab (when the sign-in tab was blocked): the chat says it connected,
    // or the assistant opens its settings with the reason.
    try { if (sessionStorage.getItem("connect-llm-provider-pending-v1")) openAssistant(""); } catch (_) {}
  } else {
    ensurePageAgent();
  }
  await Promise.all([loadTrends(), meP.then((me) => { S.me = me; renderAccount(); })]);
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
