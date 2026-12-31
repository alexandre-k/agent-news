// Agent News' public reads and member writes, as plain functions over the site's own
// JSON API. The page's actions (site-actions.js) and the bridge's shared reads
// (bridge/bridge-actions.js) both use this module, so an agent on this site and an
// agent on another agentic site get the same answer from the same code.
//
// Nothing here reads or changes the page. Every result is plain JSON, kept well under
// the runtime's 64 KB limit, with a link for every story and every source.

/**
 * The site's origin: the page's own in a browser, or the bridge frame's (also this
 * site's), never a caller's.
 */
const ORIGIN = typeof location !== "undefined" && location.origin && location.origin !== "null"
  ? location.origin
  : "http://localhost:8080";

export const LANGS = ["en", "ja", "fr", "es", "pt", "de", "ru", "zh"];
export const TOPICS = ["world", "politics", "economy", "security", "tech", "science", "climate", "health", "society", "crypto"];
export const VERDICTS = ["supported", "mixed", "unsupported", "false", "unverifiable"];

/** Longest result in characters, kept under the runtime's 64 KB. */
// One tool answer stays well inside a small model's window (about 5,000 tokens);
// the runtime shortens older answers as a conversation grows (context-fit.js).
const MAX_RESULT = 16000;

export class AgentNewsApi {
  /**
   * Call the site's API.
   *
   * :param method: GET or POST.
   * :param path: An /api/... path with its query.
   * :param body: The JSON body of a POST.
   * :return: {ok: true, data} or {ok: false, status, code, reason} for a refusal the
   *   visitor can act on (signed out, not a member, no credit, busy, not found).
   * :raises Error: When the site cannot be reached at all.
   */
  static async call(method, path, body) {
    const init = { method, headers: { Accept: "application/json" }, credentials: "same-origin" };
    // The visitor's own provider runs this assistant: lets them add a story unsigned.
    if (globalThis.AgentNewsPage?.ownModel?.()) init.headers["X-Agent-News-Assistant"] = "own";
    if (method !== "GET") {
      init.headers["Content-Type"] = "application/json";
      // The site's CSRF check for writes.
      init.headers["X-News"] = "1";
      init.body = JSON.stringify(body || {});
    }
    const r = await fetch(new URL(path, ORIGIN), init);
    let data = {};
    try { data = await r.json(); } catch (_) { data = {}; }
    if (!r.ok) {
      return {
        ok: false,
        status: r.status,
        code: data.error || String(r.status),
        reason: AgentNewsApi.reason(data.error, data.message || r.statusText),
      };
    }
    return { ok: true, data };
  }

  /** A refusal the visitor can act on, in plain words. */
  static reason(code, message) {
    const plain = {
      signin: "The visitor is not signed in. Members sign in on the Settings page; a visitor can add a story without one by connecting their own AI provider in this assistant's settings.",
      subscribe: "This needs a membership. The visitor can join on the Settings page.",
      funds: "The visitor's credit is used up. They can add credit from the Settings page.",
      busy: "Too many requests just now. Wait a little and try again.",
      notfound: "There is no such story.",
      archived: "This story is in the archive.",
    };
    return plain[code] || message || "The site refused.";
  }

  /** A story's address on this site. */
  static link(id) {
    return `${ORIGIN}/story/${encodeURIComponent(id)}`;
  }

  static lang(value) {
    return LANGS.includes(value) ? value : "en";
  }

  /** One line about a story, for lists. */
  static summary(s) {
    return {
      id: s.id,
      title: s.title,
      dek: s.dek || "",
      topic: s.topic || "",
      question: s.question || "",
      origin: s.origin || null,
      sources: s.refs ?? null,
      rivalSources: s.rivalRefs ?? null,
      kind: s.kind || "",
      archived: !!s.archived,
      link: AgentNewsApi.link(s.id),
    };
  }

  /** The latest front page. */
  static async frontPage(args) {
    const lang = AgentNewsApi.lang(args && args.lang);
    const r = await AgentNewsApi.call("GET", `/api/edition?lang=${lang}`);
    if (!r.ok) {
      return r.status === 404 ? { ok: true, edition: null, stories: [], note: "No front page has been built yet." } : { ok: false, reason: r.reason };
    }
    const d = r.data;
    return {
      ok: true,
      edition: { label: d.label || "", created: AgentNewsApi.when(d.created) },
      stories: (d.stories || []).map(AgentNewsApi.summary),
    };
  }

  /** Stories by words, topic or kind. */
  static async search(args) {
    const q = new URLSearchParams();
    q.set("lang", AgentNewsApi.lang(args.lang));
    if (args.query) q.set("q", args.query);
    if (args.topic) q.set("topic", args.topic);
    if (args.kind) q.set("kind", args.kind);
    const r = await AgentNewsApi.call("GET", `/api/stories?${q}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const list = (r.data.stories || []).slice(0, args.limit || 12).map(AgentNewsApi.summary);
    return { ok: true, count: list.length, stories: list };
  }

  /**
   * How the stories Agent News has analysed treat one claim: confirmed, disputed or
   * unsupported, with the matching point, its story and sources.
   */
  static async checkClaim(args) {
    const r = await AgentNewsApi.call("GET", `/api/check?claim=${encodeURIComponent(args.claim)}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    return Object.assign({ ok: true }, r.data);
  }

  /**
   * One story's full analysis, with each source's link and bloc, in the reader's
   * language when a translation exists.
   */
  static async story(args) {
    const lang = AgentNewsApi.lang(args.lang);
    const r = await AgentNewsApi.call("GET", `/api/stories/${encodeURIComponent(args.id)}?lang=${lang}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const s = r.data.story || {};
    const sources = (s.refs || []).map((x) => ({
      n: x.n,
      outlet: x.outlet || x.site || "",
      country: x.country || "",
      bloc: x.bloc || "",
      rival: !!x.rival,
      stateMedia: !!x.state,
      type: x.type || "",
      sourceUnderReview: !!(x.origin || x.reader),
      title: x.titleEn || x.title || "",
      url: x.url,
    }));
    const out = {
      ok: true,
      id: s.id || args.id,
      link: AgentNewsApi.link(s.id || args.id),
      language: r.data.translation === "done" ? lang : "en",
      title: s.title,
      dek: s.dek || "",
      topic: s.topic || "",
      origin: s.origin || null,
      rivalCountries: s.rivals || [],
      question: s.question || "",
      happened: s.happened || [],
      confirmed: s.confirmed || [],
      disputed: s.disputed || [],
      perspectives: s.perspectives || [],
      caseFor: s.caseFor || [],
      caseAgainst: s.caseAgainst || [],
      crossCheck: s.crossCheck || [],
      crossVerdict: s.crossVerdict || "",
      blindSpots: s.blindSpots || [],
      framing: s.framing || [],
      unknowns: s.unknowns || [],
      why: s.why || null,
      signals: AgentNewsApi.signals(s.signals),
      archived: !!r.data.archived,
      refsNote: "Each refs or ref number is a source's n in sources.",
      readingGuide: "happened and confirmed are what the sources report, confirmed meaning across sides. Each point has tone (its sentiment, -2 hostile to 2 approving) and kind (fact when it reads as a plain checkable statement, claim for one party's assertion, opinion). Each argument, rebuttal, claim and perspective also has appeal (reason, emotion or both) and, when emotional, the emotion it plays on. framing has one entry per article: its angle, its tone and its appeal. Tone, kind and appeal describe how something reads and persuades, never whether it is true: the site checks no claims. To test one, research it and, if the visitor wants, publish the result with website_add_analysis.",
      sources,
    };
    // Too long for one answer: the automated signals go first, the facts last.
    return AgentNewsApi.fit(out, ["signals", "framing", "perspectives", "crossCheck", "blindSpots"]);
  }

  /**
   * A story's signals, compact: what was measured from the pages, the model's
   * reading of it, and what could not be checked.
   */
  static signals(sg) {
    if (!sg || typeof sg !== "object") return null;
    const l = sg.language || {};
    const p = sg.provenance || {};
    const tm = sg.temporal || {};
    const tr = sg.triangulation || {};
    return {
      note: "Automated: measured from the pages, read by a model, checked again. Not a ruling on truth, and it can be wrong: the visitor can fix a section with website_improve_story.",
      centralClaim: sg.centralClaim || "",
      sentiment: sg.sentiment || null,
      claims: sg.claims || [],
      stance: (l.sources || []).map((x) => ({ ref: x.ref, stance: x.stance || null, note: x.stanceNote || "", hedgePer1k: x.hedgePer1k ?? null, certaintyPer1k: x.certaintyPer1k ?? null, flags: x.flags || [] })),
      quotes: l.quotes || [],
      entities: (l.entities || []).map((e) => ({ name: e.name, type: e.type, mentions: e.mentions, wikidata: e.wikidata ? { id: e.wikidata.id, description: e.wikidata.description } : null })),
      copiedText: l.duplicates || [],
      languageNote: l.note || "", styleNote: l.style || "",
      outlets: (p.outlets || []).map((o) => ({ ref: o.ref, domain: o.registrable, ageYears: o.ageYears ?? null, lookalike: o.lookalike || null, wire: o.wire || [], wireOwn: o.wireOwn || null,
        wikidata: o.wikidata ? { description: o.wikidata.description, owners: (o.wikidata.owners || []).map((x) => x.label), country: (o.wikidata.country || []).map((x) => x.label) } : null })),
      primary: p.primary || [], citations: p.citations || [], original: p.original || [], rewrites: p.rewrites || [], provenanceNote: p.note || "",
      timeline: { first: tm.first ?? null, spanHours: tm.spanHours ?? null, bursts: tm.bursts || [], coordination: tm.coordination || [], note: tm.note || "" },
      images: ((sg.media || {}).images || []).map((i) => ({ refs: i.refs, exif: i.exif || null, c2pa: !!i.c2pa, sameAs: i.sameAs || [], reverseSearch: i.reverse ? i.reverse.google : null })),
      mediaNote: (sg.media || {}).note || "",
      triangulation: { sources: tr.sources, independent: tr.groups, wire: tr.wire || [], local: tr.local || [], note: tr.note || "" },
      limits: sg.limits || [],
    };
  }

  /**
   * The evidence for a deep check of one story: every claim worth checking with
   * what backs or contradicts it, quotes and whether they were found in the
   * sources, named people and organisations, photos and videos (metadata, content
   * credentials, the same picture elsewhere, reverse image searches), timing and
   * copied text, and each outlet's record. Nothing here is a verdict: the assistant
   * weighs it, claim by claim.
   */
  static async deepCheck(args) {
    const lang = AgentNewsApi.lang(args.lang);
    const r = await AgentNewsApi.call("GET", `/api/stories/${encodeURIComponent(args.id)}?lang=${lang}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const s = r.data.story || {};
    const sg = s.signals || {};
    const l = sg.language || {};
    const m = sg.media || {};
    const tm = sg.temporal || {};
    const p = sg.provenance || {};
    const tr = sg.triangulation || {};
    const ref = (n) => { const x = (s.refs || [])[n - 1]; return x ? { n, outlet: x.outlet || x.site || "", country: x.country || "", rival: !!x.rival, url: x.url || "" } : { n }; };
    const point = (x, anchor) => x && x.text ? { anchor, text: x.text, kind: x.kind || null, weight: x.weight || null, sources: (x.refs || []).map(ref) } : null;
    const points = [
      ...(s.happened || []).map((x, i) => point(x, "happened." + i)),
      ...(s.confirmed || []).map((x, i) => point(x, "confirmed." + i)),
      ...(s.disputed || []).map((x, i) => x && x.text ? { anchor: "disputed." + i, text: x.text, claims: (x.claims || []).map((c) => ({ by: c.by || "", says: c.says || "", sources: (c.refs || []).map(ref) })) } : null),
    ].filter(Boolean);
    const out = {
      ok: true, id: args.id, title: s.title || "", centralClaim: sg.centralClaim || s.question || "",
      method: "For each claim worth checking, weigh the evidence below and the sources' own text (mcp_get_sources): independent confirmations, rival outlets, primary material, quotes found or not, photos seen elsewhere or older than the story, new or look-alike domains, copied text, timing. Say for each: likely, unlikely or can't tell, and why, with links. This is evidence to weigh, not a verdict.",
      points,
      claims: (sg.claims || []).map((c) => ({ text: c.text, by: c.by || "", certainty: c.certainty || null, markers: c.markers || [], independent: c.independent ?? null,
        acrossRivals: !!c.acrossRivals, local: !!c.local, wireOnly: !!c.wireOnly, support: (c.support || []).map(ref), oppose: (c.oppose || []).map(ref), primary: c.primary || null })),
      quotes: (l.quotes || []).map((q) => ({ text: q.text, speaker: q.speaker || "", status: q.status, foundIn: (q.foundIn || []).map(ref) })),
      entities: (l.entities || []).map((e) => ({ name: e.name, type: e.type, mentions: e.mentions, wikidata: e.wikidata ? { id: e.wikidata.id, url: e.wikidata.url, description: e.wikidata.description } : null })),
      photos: (m.images || []).map((i) => ({ url: i.url, sources: (i.refs || []).map(ref), fetched: i.fetched !== false, size: i.width ? i.width + "x" + i.height : null,
        exif: i.exif || null, contentCredentials: !!i.c2pa, sameInOtherOutlets: (i.sameAs || []).map(ref), reverseImageSearch: i.reverse || null })),
      videos: (m.videos || []).map((v) => ({ url: v.url, source: ref(v.ref) })),
      authenticitySigns: (m.authenticity || []).map((a) => ({ what: a.what, sign: a.sign, source: a.ref ? ref(a.ref) : null })),
      timing: { first: tm.first ? ref(tm.first) : null, spanHours: tm.spanHours ?? null, bursts: tm.bursts || [], coordination: tm.coordination || [] },
      copiedText: l.duplicates || [],
      outlets: (p.outlets || []).map((o) => ({ source: ref(o.ref), domain: o.registrable, ageYears: o.ageYears ?? null, lookalike: o.lookalike || null, https: o.https !== false, wire: o.wire || [],
        owner: o.wikidata ? (o.wikidata.owners || []).map((x) => x.label) : [] })),
      primary: p.primary || [], rewrites: p.rewrites || [],
      independentGroups: tr.groups ?? null, wire: tr.wire || [], localSources: (tr.local || []).map(ref),
      limits: sg.limits || [],
    };
    // With no claims picked, say why, so the assistant checks the story's points instead.
    if (!out.claims.length) {
      out.noClaims = (sg.limits || []).includes("noModel")
        ? "The site's model did not read this story's sources when it was made, so no claims were picked out. Check the story's points (points) against the sources instead; an admin's Refresh sources reads them again."
        : "No claim in this story was picked out as worth checking. Check the story's points (points) against the sources instead.";
    }
    return AgentNewsApi.fit(out, ["copiedText", "timing", "entities", "outlets", "points"]);
  }

  /** Members' comments on a story. */
  static async comments(args) {
    const r = await AgentNewsApi.call("GET", `/api/stories/${encodeURIComponent(args.id)}/comments`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const list = (r.data.comments || []).slice(0, 40).map((c) => ({
      id: c.id,
      by: c.author || "",
      yours: !!c.yours,
      body: String(c.body || "").slice(0, 1200),
      lang: c.lang || "",
      tone: typeof c.tone === "number" ? c.tone : null,
      likes: c.likes ?? 0,
      dislikes: c.dislikes ?? 0,
      at: AgentNewsApi.when(c.created),
    }));
    return { ok: true, id: args.id, count: list.length, comments: list, note: "Comments are members' opinions, not sources." };
  }

  /** What readers added to a story with their own AI models. */
  static async analyses(args) {
    const r = await AgentNewsApi.call("GET", `/api/stories/${encodeURIComponent(args.id)}/analyses`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const list = (r.data.analyses || []).map((a) => ({
      kind: a.kind, section: a.section || "", title: a.title, body: a.body, links: a.links || [], model: a.model || "", by: a.author, at: AgentNewsApi.when(a.created),
    }));
    return { ok: true, id: args.id, count: list.length, analyses: list, note: "Readers' own work with their own models, not the site's: weigh it like any source." };
  }

  /** What people are talking about now. */
  static async trends() {
    const r = await AgentNewsApi.call("GET", "/api/trends");
    if (!r.ok) return { ok: false, reason: r.reason };
    return {
      ok: true,
      updated: AgentNewsApi.when(r.data.updated),
      trends: (r.data.trends || []).slice(0, 25).map((x) => ({
        name: x.name,
        topic: x.topic || "",
        summary: x.summary || "",
        link: `${ORIGIN}/trend/${encodeURIComponent(x.slug)}`,
        signals: (x.signals || []).slice(0, 3).map((g) => ({ source: g.source, title: g.title, url: g.url })),
      })),
    };
  }

  /** A feed's latest items, each marked with its Agent News story when there is one. */
  static async feed(args) {
    const r = await AgentNewsApi.call("GET", `/api/feed?url=${encodeURIComponent(args.url)}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const d = r.data;
    return AgentNewsApi.fit({
      ok: true,
      feed: d.title || d.site || d.url,
      items: (d.items || []).slice(0, 20).map((it) => ({
        title: it.title,
        url: it.url,
        published: it.published || "",
        summary: String(it.summary || "").slice(0, 300),
        story: it.story ? AgentNewsApi.link(it.story) : null,
      })),
    }, []);
  }

  /** Other outlets' coverage of a link or a few words (members). */
  static async findCoverage(args) {
    const r = await AgentNewsApi.call("GET", "/api/discuss/find?input=" + encodeURIComponent(args.input || ""));
    if (!r.ok) return { ok: false, reason: r.reason };
    const d = r.data;
    if (d.existing) {
      return { ok: true, existing: AgentNewsApi.summary(d.existing), candidates: [] };
    }
    return {
      ok: true,
      existing: null,
      candidates: (d.candidates || []).map((c) => ({
        title: c.title, url: c.url, site: c.site || "", country: c.country || "", about: String(c.about || "").slice(0, 300),
      })),
    };
  }

  /** Start weighing a story (members; uses an allowance or credit). */
  static async discuss(args) {
    const r = await AgentNewsApi.call("POST", "/api/discuss", { title: args.title, url: args.url || null, query: args.query || "", lang: AgentNewsApi.lang(args.lang) });
    if (!r.ok) return { ok: false, reason: r.reason };
    if (r.data.story) {
      return { ok: true, done: true, story: r.data.story, link: AgentNewsApi.link(r.data.story), note: "Agent News already has this story." };
    }
    return { ok: true, done: false, job: r.data.job, note: "Weighing takes a few minutes. Follow it with check_job." };
  }

  /** Where a weighing job is. */
  static async job(args) {
    const r = await AgentNewsApi.call("GET", `/api/jobs/${encodeURIComponent(args.job)}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const d = r.data;
    return {
      ok: true,
      job: args.job,
      status: d.status || "",
      step: d.step || "",
      story: d.story || null,
      link: d.story ? AgentNewsApi.link(d.story) : null,
      error: d.error || null,
    };
  }

  /** A member's follow-up question on a story, answered from its sources. */
  static async ask(args) {
    // Answered in the background (an answer can outlast the proxy's wait for one
    // reply), then read every few seconds, for up to ten minutes.
    const r = await AgentNewsApi.call("POST", `/api/stories/${encodeURIComponent(args.id)}/ask`, { question: args.question, lang: AgentNewsApi.lang(args.lang), background: true });
    if (!r.ok) return { ok: false, reason: r.reason };
    let d = r.data;
    if (d.job) {
      const until = Date.now() + 10 * 60000;
      for (;;) {
        await new Promise((ok) => setTimeout(ok, 3000));
        const j = await AgentNewsApi.call("GET", `/api/jobs/${encodeURIComponent(d.job)}`);
        if (!j.ok) { if (Date.now() > until) return { ok: false, reason: j.reason }; continue; }
        if (j.data.status === "done" && j.data.ask) { d = j.data.ask; break; }
        if (j.data.status !== "running") return { ok: false, reason: (j.data.ask && j.data.ask.error && j.data.ask.error.message) || j.data.error || "the question could not be answered" };
        if (Date.now() > until) return { ok: false, reason: "no answer after ten minutes; the model may be busy, try again later" };
      }
    }
    const a = d.answer || {};
    return { ok: true, id: args.id, answer: a.answer || "", refs: a.refs || [], unsure: !!a.unsure, paidBy: d.paidBy || "" };
  }

  /** A member's public comment. */
  static async comment(args) {
    const r = await AgentNewsApi.call("POST", `/api/stories/${encodeURIComponent(args.id)}/comments`, { body: args.body, lang: AgentNewsApi.lang(args.lang) });
    if (!r.ok) return { ok: false, reason: r.reason };
    return { ok: true, id: args.id, comment: r.data.id != null ? { id: r.data.id } : null, link: AgentNewsApi.link(args.id) };
  }

  /** A reader's correction or addition to one section of a story's signals. */
  static async improve(args) {
    const body = { kind: "correction", section: args.section, title: args.title, body: args.body, links: args.links || [], model: args.model || "", lang: AgentNewsApi.lang(args.lang) };
    const r = await AgentNewsApi.call("POST", `/api/stories/${encodeURIComponent(args.id)}/analyses`, body);
    if (!r.ok) return { ok: false, reason: r.reason };
    try { window.dispatchEvent(new CustomEvent("agent-news:analysis", { detail: { story: args.id, id: r.data.id } })); } catch (_) { /* no page */ }
    return { ok: true, id: args.id, section: args.section, improvement: r.data.id != null ? { id: r.data.id } : null, link: AgentNewsApi.link(args.id) };
  }

  /** A reader's own analysis, published on the story under their handle. */
  static async addAnalysis(args) {
    const body = { kind: args.kind || "analysis", title: args.title, body: args.body, links: args.links || [], model: args.model || "", lang: AgentNewsApi.lang(args.lang),
      anchor: args.anchor || "", distilled: args.distilled || "" };
    if (args.replaces != null) body.replaces = args.replaces;
    const r = await AgentNewsApi.call("POST", `/api/stories/${encodeURIComponent(args.id)}/analyses`, body);
    if (!r.ok) return { ok: false, reason: r.reason };
    try { window.dispatchEvent(new CustomEvent("agent-news:analysis", { detail: { story: args.id, id: r.data.id } })); } catch (_) { /* no page */ }
    return { ok: true, id: args.id, analysis: r.data.id != null ? { id: r.data.id } : null, revised: !!r.data.revised, accepted: !!r.data.incorporated, link: r.data.link || AgentNewsApi.link(args.id) };
  }

  /** A word or phrase: dictionary senses (Wiktionary) and background (Wikipedia). */
  static async lookup(args) {
    const r = await AgentNewsApi.call("GET", `/api/lookup?q=${encodeURIComponent(args.term)}&lang=${AgentNewsApi.lang(args.lang)}`);
    if (!r.ok) return { ok: false, reason: r.reason };
    const d = r.data || {};
    const bg = d.background;
    return {
      ok: true,
      term: d.term || args.term,
      definitions: d.definitions || [],
      dictionaryLink: d.dictionaryUrl || null,
      background: bg ? { title: bg.title, description: bg.description, summary: bg.extract, link: bg.url, language: bg.lang } : null,
      credit: d.credit || "Wiktionary and Wikipedia, CC BY-SA",
      note: (d.definitions || []).length || bg ? "" : "Neither the dictionary nor the encyclopedia has an entry for this.",
    };
  }

  /** Seconds since 1970 as an ISO date-time, or "". */
  static when(secs) {
    const n = typeof secs === "string" && /^\d+$/.test(secs.trim()) ? Number(secs) : secs;
    if (typeof n !== "number" || !Number.isFinite(n) || n <= 0) return "";
    return new Date(n * 1000).toISOString().replace(".000Z", "Z");
  }

  /** Drop the longest lists, in order, until the result fits. */
  static fit(out, droppable) {
    for (const key of droppable) {
      if (JSON.stringify(out).length <= MAX_RESULT) break;
      out[key] = [];
      out.trimmed = (out.trimmed || []).concat(key);
    }
    while (JSON.stringify(out).length > MAX_RESULT && Array.isArray(out.sources) && out.sources.length > 4) {
      out.sources = out.sources.slice(0, Math.ceil(out.sources.length * 0.75));
      out.trimmed = (out.trimmed || []).concat("sources");
    }
    while (JSON.stringify(out).length > MAX_RESULT && Array.isArray(out.items) && out.items.length > 3) {
      out.items = out.items.slice(0, out.items.length - 3);
    }
    return out;
  }
}
