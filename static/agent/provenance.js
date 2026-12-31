// provenance.js: "How this answer was made", under each of the assistant's replies.
//
// The runtime's trace bus (runtime/trace.js) records every agent, tool, model and
// partner call of a turn. This turns one turn's events into a short list a reader can
// follow: which of Agent News' agents worked on it, what each read or did on this site,
// which partner site answered, and which model wrote it. It shows no tool arguments, keys or partner text beyond the request the
// visitor already saw on the consent card.

/** Readable names for this site's agents. */
const AGENTS = {
  agent_desk: "Desk",
  skeptic: "Skeptic",
  fact_checker: "Triangulation desk",
  science_desk: "Science desk",
};

/** Readable names for this site's tools, by the name the agents call. */
const TOOLS = {
  website_get_current_view: "the page you are on",
  website_get_front_page: "the front page",
  website_search_stories: "story search",
  website_check_claim: "the claim check",
  website_get_story: "a story's analysis",
  website_deep_check: "a story's evidence check",
  website_get_comments: "readers' comments",
  website_get_analyses: "readers' analyses",
  website_get_trends: "trends",
  website_read_feed: "a news feed",
  website_find_coverage: "other outlets' coverage",
  website_check_job: "a story being weighed",
  website_lookup_term: "a dictionary and encyclopedia",
  website_get_partners: "the partner list",
  website_open_page: "opened a page",
  website_discuss_story: "weighed a new story",
  website_ask_story: "asked about a story",
  website_post_comment: "posted a comment",
  website_add_analysis: "published an analysis",
  website_improve_story: "published a correction",
  mcp_get_sources: "the sources' own text",
  mcp_analysis_method: "the analysis method",
  mcp_get_comments: "readers' notes and corrections",
  mcp_fact_checks: "claim reviews for triangulation",
  mcp_find_papers: "research papers (OpenAlex)",
  mcp_scholar_papers: "research papers (Semantic Scholar)",
  mcp_read_page: "a cited web page",
  mcp_archived_copy: "an archived copy",
  mcp_check_links: "cited link checks",
  mcp_get_story_log: "a story's build log",
  mcp_get_agent_log: "an agent's activity log",
  mcp_list_agents: "the agents on this site",
  mcp_translation_source: "a story's translation text",
  mcp_add_translation: "published a story translation",
  mcp_add_text_translation: "published a note translation",
  mcp_translate_with_site: "translated with the site's model",
  mcp_rewrite_story: "rewrote a story from its sources",
  render_cruse: null,
};

/** Configuration passed to <page-side-agent>.provenance. */
export const PROVENANCE = { siteName: "Agent News", agents: AGENTS, tools: TOOLS };

export class TurnProvenance {
  /**
   * One turn's work, from the trace events between its run's start and end.
   *
   * :param events: Trace events (runtime/trace.js), oldest first.
   * :param options.siteHost: This site's host, to tell its agents from partners'.
   * :return: {agents, reads, acts, partners, models, failed}.
   */
  static summarize(events, { siteHost = "" } = {}) {
    const ends = events.filter((e) => e.phase === "end");
    const agents = [];
    const reads = [];
    const acts = [];
    const models = new Map();
    const partners = new Map();
    let failed = 0;
    const add = (list, v) => { if (v && !list.includes(v)) list.push(v); };
    for (const e of events) {
      if (e.phase === "start" && e.kind === "agent" && (!siteHost || e.origin === siteHost)) {
        add(agents, AGENTS[e.agent] || e.agent);
      }
    }
    for (const e of ends) {
      if (e.status === "error" && ["tool", "remote_call", "mcp_call", "model_call"].includes(e.kind)) failed += 1;
      if (e.kind === "tool" && (!siteHost || e.origin === siteHost)) {
        if (e.toolKind === "remote network" || e.toolKind === "linked network" || e.toolKind === "agent") continue;
        const label = Object.prototype.hasOwnProperty.call(TOOLS, e.tool) ? TOOLS[e.tool] : TurnProvenance.plain(e.tool);
        if (!label) continue;
        const writes = /^(opened|weighed|asked|posted|published|translated|rewrote)/.test(label);
        add(writes ? acts : reads, label);
      } else if (e.kind === "model_call" && !e.mock && e.model) {
        const k = `${e.model}|${e.routerHost || ""}`;
        models.set(k, { model: e.model, router: e.routerHost || "", calls: (models.get(k)?.calls || 0) + 1 });
      } else if (e.kind === "remote_call" && e.peerOrigin) {
        const p = partners.get(e.peerOrigin) || { host: e.peerOrigin, name: TurnProvenance.brandName(e.brand) || e.network || e.peerOrigin, request: "", answered: false, error: "" };
        p.request = String(e.requestPayload?.user_message?.text || "").slice(0, 140);
        p.answered = e.status !== "error";
        p.error = e.status === "error" ? TurnProvenance.short(e.error) : "";
        partners.set(e.peerOrigin, p);
      }
    }
    // A partner that was refused before it ran shows up as a failed tool call only.
    for (const e of ends) {
      if (e.kind !== "tool" || (e.toolKind !== "remote network" && e.toolKind !== "linked network")) continue;
      const preview = String(e.resultPreview || "");
      const refused = /^The user declined|^Skipped|^Error from/.test(preview);
      if (!refused) continue;
      const host = TurnProvenance.hostIn(preview) || e.tool;
      if (![...partners.values()].some((p) => p.host === host)) {
        partners.set(host, { host, name: host, request: "", answered: false, error: TurnProvenance.short(preview) });
      }
    }
    return { agents, reads, acts, partners: [...partners.values()], models: [...models.values()], failed };
  }

  /** "website_foo_bar" as "foo bar". */
  static plain(name) {
    return String(name || "").replace(/^(website|mcp)_/, "").replace(/_/g, " ");
  }

  /** The name part of a brand such as "🌐 Lingo Bridge". */
  static brandName(brand) {
    return String(brand || "").replace(/^[^\p{L}\p{N}]+/u, "").trim();
  }

  static hostIn(text) {
    const m = /\bfrom ([a-z0-9.-]+\.[a-z]{2,})/i.exec(text);
    return m ? m[1] : "";
  }

  static short(text) {
    const s = String(text || "").split(/(?<=\.)\s/)[0];
    return s.length > 160 ? `${s.slice(0, 157)}…` : s;
  }

  /**
   * The summary as a closed <details> list.
   *
   * :param doc: The document.
   * :param s: A summary from summarize().
   * :param siteName: This site's name.
   * :return: The element, or null when the turn did nothing worth listing.
   */
  static render(doc, s, siteName = "Agent News") {
    if (!s.agents.length && !s.partners.length && !s.models.length) return null;
    const box = doc.createElement("details");
    box.className = "ns-provenance";
    const head = doc.createElement("summary");
    head.textContent = "How this answer was made";
    box.append(head);
    const list = doc.createElement("ul");
    const item = (strong, text) => {
      const li = doc.createElement("li");
      const b = doc.createElement("strong");
      b.textContent = strong;
      li.append(b, doc.createTextNode(` ${text}`));
      list.append(li);
    };
    if (s.agents.length) item(`${siteName}:`, `${s.agents.join(", then ")}${s.reads.length ? `, reading ${s.reads.join(", ")}` : ""}.`);
    if (s.acts.length) item("On this site:", `${s.acts.join(", ")}, after you confirmed.`);
    for (const p of s.partners) {
      const did = p.answered ? "answered" : `did not answer${p.error ? ` (${p.error})` : ""}`;
      item(`${p.name} (${p.host}):`, `${p.request ? `asked “${p.request}”, ` : ""}${did}.`);
    }
    for (const m of s.models) item("Model:", `${m.model}${m.router ? ` via ${m.router}` : ""}, ${m.calls} call${m.calls === 1 ? "" : "s"}.`);
    if (s.failed) item("Failed steps:", `${s.failed}. The answer says what it could not get.`);
    box.append(list);
    return box;
  }

  /**
   * Add the list under each reply: watch the trace for a run to end, then put the list
   * in the reply the chat adds next.
   *
   * :param engine: The booted engine.
   * :param trace: The runtime's TraceBus.
   * :param msgs: The chat's message list element.
   */
  static attach(engine, trace, msgs) {
    if (!trace || !msgs) return;
    let from = 0;
    trace.addEventListener("event", (ev) => {
      const e = ev.detail;
      if (e.kind !== "run") return;
      if (e.phase === "start") { from = trace.events.length - 1; return; }
      if (e.phase !== "end") return;
      const events = trace.events.slice(from);
      const summary = TurnProvenance.summarize(events, { siteHost: e.origin || location.host });
      const box = TurnProvenance.render(document, summary);
      if (!box) return;
      const place = () => {
        const last = [...msgs.querySelectorAll(".ns-msg.bot")].filter((m) => !m.classList.contains("ns-turn-status")).pop();
        if (last && !last.querySelector(".ns-provenance")) last.append(box);
      };
      // The reply is added right after the run ends.
      const seen = new MutationObserver(() => { seen.disconnect(); place(); });
      seen.observe(msgs, { childList: true });
      setTimeout(() => { seen.disconnect(); if (!box.isConnected) place(); }, 1500);
    });
  }
}
