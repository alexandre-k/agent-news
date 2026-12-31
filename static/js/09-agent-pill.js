// Active Agent status pill: shows which Roman editorial agent is currently running.
// Built strictly with el() (no innerHTML), CSP-safe via /brand/agent-<id>-<theme>.svg.
(function () {
  const AGENT_MAP = {
    agent_desk: "delegatus",
    delegatus: "delegatus",
    skeptic: "contrarius",
    contrarius: "contrarius",
    fact_checker: "nuancius",
    triangulation: "nuancius",
    nuancius: "nuancius",
    science_desk: "pendatus",
    pendatus: "pendatus",
    edition: "lastminutus",
    builds: "lastminutus",
    lastminutus: "lastminutus",
    reviewer: "rejectus",
    review: "rejectus",
    rejectus: "rejectus",
    newsroom: "insomnius",
    insomnius: "insomnius",
  };
  const ALL = ["delegatus", "contrarius", "nuancius", "pendatus", "lastminutus", "rejectus", "insomnius"];
  const mapAgent = (raw) => {
    const k = String(raw || "").toLowerCase();
    if (k.startsWith("newsroom:")) return "insomnius";
    return AGENT_MAP[k] || "delegatus";
  };
  const isDarkTheme = () => {
    const dt = document.documentElement.getAttribute("data-theme");
    if (dt === "light") return false;
    if (dt === "dark") return true;
    return true; // default Agent News theme is dark
  };
  const avatarSrc = (id) => `/brand/agent-${ALL.includes(id) ? id : "insomnius"}-${isDarkTheme() ? "dark" : "light"}.svg`;
  const tr = (k, fb) => {
    try {
      const v = typeof t === "function" ? t(k) : "";
      return v && v !== k ? v : fb;
    } catch {
      return fb;
    }
  };
  const ROLE_FALLBACK = {
    delegatus: "Front desk orchestrator",
    contrarius: "Debate opponent",
    nuancius: "Triangulation desk",
    pendatus: "Science & research desk",
    lastminutus: "Front-page & story builder",
    rejectus: "Copy editor & reviewer",
    insomnius: "Overnight newsroom agent",
  };

  let active = null; // { id, status, startedAt }
  let serverActive = null; // { id, status }
  let recent = []; // [{ id, secs }]
  let open = false;
  let tickTimer = null;
  let pollTimer = null;
  let root = null;
  let btn = null;
  let pop = null;

  function current() {
    if (active) return { id: active.id, status: active.status, startedAt: active.startedAt, live: true };
    if (serverActive) return { id: serverActive.id, status: serverActive.status, startedAt: null, live: true };
    return { id: "insomnius", status: tr("pill.idle", "Idle"), startedAt: null, live: false };
  }

  function elapsedText(startedAt) {
    if (!startedAt) return "";
    const s = Math.max(0, Math.floor((Date.now() - startedAt) / 1000));
    return `${s}s`;
  }

  function roleLabel(id) {
    return tr(`pill.role.${id}`, ROLE_FALLBACK[id] || id);
  }

  function render() {
    if (!root || !btn || !pop) return;
    const cur = current();
    btn.classList.toggle("is-active", cur.live);
    btn.setAttribute("aria-expanded", open ? "true" : "false");
    btn.setAttribute("aria-label", `${tr("pill.label", "Active agent")}: ${cur.id}`);
    const secs = elapsedText(cur.startedAt);
    // replaceChildren writes a null argument as the text "null", so leave those out.
    btn.replaceChildren(...[
      el("img", { class: "agent-pill-ava", src: avatarSrc(cur.id), alt: cur.id, width: "22", height: "22" }),
      el("span", { class: "agent-pill-name" }, cur.id),
      cur.live ? el("span", { class: "agent-pill-dot", "aria-hidden": "true" }) : null,
      secs ? el("span", { class: "agent-pill-time" }, secs) : null,
    ].filter(Boolean));
    pop.hidden = !open;
    if (open) {
      const items = [
        el(
          "div",
          { class: "agent-pill-head" },
          el("img", { class: "agent-pill-ava-lg", src: avatarSrc(cur.id), alt: cur.id, width: "44", height: "44" }),
          el(
            "div",
            { class: "agent-pill-meta" },
            el("div", { class: "agent-pill-title" }, cur.id, secs ? el("span", { class: "agent-pill-time" }, ` · ${secs}`) : null),
            el("div", { class: "agent-pill-role" }, roleLabel(cur.id)),
            el("div", { class: "agent-pill-status" }, cur.status || roleLabel(cur.id)),
          ),
        ),
      ];
      if (recent.length) {
        items.push(
          el(
            "div",
            { class: "agent-pill-recent" },
            el("div", { class: "agent-pill-sub" }, tr("pill.recent", "Recent")),
            ...recent.map((r) =>
              el(
                "div",
                { class: "agent-pill-row" },
                el("img", { class: "agent-pill-ava-sm", src: avatarSrc(r.id), alt: r.id, width: "16", height: "16" }),
                el("span", {}, r.id),
                r.secs != null ? el("span", { class: "agent-pill-time" }, `${r.secs}s`) : null,
              ),
            ),
          ),
        );
      }
      items.push(
        el(
          "a",
          {
            class: "agent-pill-link",
            href: "/agent-log",
            onclick: (e) => {
              if (typeof go === "function") {
                e.preventDefault();
                open = false;
                render();
                go("/agent-log");
              }
            },
          },
          tr("pill.log", "Agent Log"),
        ),
      );
      pop.replaceChildren(...items);
    }
  }

  function startTick() {
    if (tickTimer) return;
    tickTimer = setInterval(() => {
      if (!active) {
        clearInterval(tickTimer);
        tickTimer = null;
        return;
      }
      render();
    }, 1000);
  }

  function start(raw, status) {
    const id = mapAgent(raw);
    if (active && active.id !== id) {
      recent.unshift({ id: active.id, secs: Math.max(1, Math.round((Date.now() - active.startedAt) / 1000)) });
      recent = recent.slice(0, 4);
    }
    active = { id, status: status || roleLabel(id), startedAt: Date.now() };
    startTick();
    render();
  }

  function end(raw) {
    if (!active) return;
    const id = raw ? mapAgent(raw) : active.id;
    recent.unshift({ id, secs: Math.max(1, Math.round((Date.now() - active.startedAt) / 1000)) });
    recent = recent.slice(0, 4);
    active = null;
    if (tickTimer) {
      clearInterval(tickTimer);
      tickTimer = null;
    }
    render();
  }

  async function pollServer() {
    if (document.visibilityState === "hidden" || active) return;
    try {
      const r = await fetch("/api/agents", { credentials: "same-origin", headers: { Accept: "application/json" } });
      if (!r.ok) return;
      const d = await r.json();
      const running = (d.agents || []).find((a) => a && a.running);
      if (running) {
        serverActive = { id: "insomnius", status: running.role || roleLabel("insomnius") };
      } else {
        serverActive = null;
      }
      render();
    } catch {}
  }

  function mount() {
    if (root || !document.body || typeof el !== "function") return;
    btn = el("button", {
      type: "button",
      class: "agent-pill-btn",
      "aria-expanded": "false",
      onclick: (e) => {
        e.stopPropagation();
        open = !open;
        render();
      },
    });
    pop = el("div", { class: "agent-pill-pop", role: "dialog", "aria-label": tr("pill.label", "Active agent"), hidden: true });
    root = el("div", { class: "agent-pill", id: "agentPill" }, pop, btn);
    document.body.appendChild(root);
    document.addEventListener("click", (e) => {
      if (open && root && !root.contains(e.target)) {
        open = false;
        render();
      }
    });
    document.addEventListener("keydown", (e) => {
      if (open && e.key === "Escape") {
        open = false;
        render();
      }
    });
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "visible") pollServer();
    });
    render();
    pollServer();
    pollTimer = setInterval(pollServer, 30_000);
  }

  globalThis.ANAgentPill = { start, end, refresh: pollServer, mapAgent };
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mount);
  } else {
    mount();
  }
})();
