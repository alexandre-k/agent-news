// agent-run.js: what the agents did for one question, as a record the page can show.
//
// The runtime's trace (page-side-agent runtime/trace.js) reports every agent, tool,
// model and partner call of a turn, with the span that started it. AgentRun follows one
// turn and keeps one row per agent that really started: who asked it, what it is doing
// now, what it did, its reply to the agent that asked, how long it took and why it
// failed. A partner site is one row, whatever agents it runs inside. An agent that never
// started gets no row, so the page can't suggest that it took part.
//
// Beside the rows, `steps` has everything in the order it happened, each step with its time:
// an agent started or ended, a model was asked, a tool was used with what, and what came back.
//
// The record is plain JSON (AgentRun#record), kept in this browser by the page
// (static/js/09-agent-pill.js). It holds no keys, and of what a tool was given and gave back,
// and of a helper's reply, only the start.

const REMOTE = new Set(["remote network", "linked network"]);
const clip = (s, n) => { const t = String(s ?? "").replace(/\s+/g, " ").trim(); return t.length > n ? t.slice(0, n - 1) + "…" : t; };

/** Steps kept of one turn. */
const STEPS = 80;

/** A text with anything like a key masked. */
const masked = (s) => String(s ?? "")
  .replace(/\b(Bearer|Basic)\s+\S+/gi, "$1 [hidden]")
  .replace(/\b(sk|pk|rk|bk|ghp|gho)[-_][A-Za-z0-9_-]{6,}/g, "[hidden]")
  .replace(/([?&](?:key|api_key|apikey|token|access_token|sig|signature)=)[^&\s]+/gi, "$1[hidden]")
  .replace(/("(?:key|api_?key|token|access_token|password|secret|authorization)"\s*:\s*")[^"]+/gi, "$1[hidden]");

/** An error as a reader may see it: its first words, with anything like a key masked. */
export function plainError(e) {
  return clip(masked(String((e && e.message) || e || "").split(/\n|\s*\{\s*"/)[0]), 220);
}

/** What a tool was given, short. */
const given = (args) => {
  if (args == null) return "";
  try { const s = typeof args === "string" ? args : JSON.stringify(args); return s === "{}" ? "" : clip(masked(s), 240); } catch (_) { return ""; }
};

/** "🌐 Lingo Bridge" as "Lingo Bridge". */
const brandName = (b) => String((b && b.name) || b || "").replace(/^[^\p{L}\p{N}]+/u, "").trim();

export class AgentRun {
  /**
   * :param start: The turn's run event ({kind: "run", phase: "start"}).
   * :param about: {question, story: {id, title} or null, path}.
   */
  constructor(start, { question = "", story = null, path = "" } = {}) {
    this.root = start.id;
    this.site = start.origin || "";
    this.spans = new Map([[start.id, { row: -1 }]]);
    const at = start.wall || Date.now();
    this.record = { v: 1, id: "r" + at.toString(36) + "-" + start.id, q: clip(question || start.input, 300), story, path, at, ms: null,
      state: "working", error: "", agents: [], models: [], notes: [], steps: [] };
  }

  /** A step of the turn, for its span to fill in when it ends. Past STEPS it is not kept. */
  step(at, k, a, more) {
    const s = { at, k, a, ...more };
    if (this.record.steps.length < STEPS) this.record.steps.push(s);
    return s;
  }

  get done() { return this.record.state !== "working"; }

  row(id) { const s = this.spans.get(id); return s && s.row >= 0 ? this.record.agents[s.row] : null; }

  add(fields, at) {
    this.record.agents.push({ a: "", kind: "site", name: "", host: "", by: -1, state: "working", at, ms: null, now: "", did: [], said: "", error: "", ...fields });
    return this.record.agents.length - 1;
  }

  close(row, state, at, error = "") {
    if (!row || row.ms !== null) return;
    row.state = state;
    row.ms = Math.max(0, at - row.at);
    row.now = "";
    row.error = state === "done" ? "" : plainError(error) || row.error;
    this.step(at, "end", this.record.agents.indexOf(row), { state, ms: row.ms, ...(row.error ? { why: row.error } : {}) });
  }

  /**
   * Follow one trace event.
   *
   * :return: True when the record changed.
   */
  handle(ev) {
    if (this.done) return false;
    const at = ev.wall || Date.now();
    if (ev.id === this.root) return ev.phase === "end" ? this.finish(ev.status === "error" ? ev.error : "", at) : false;
    const parent = this.spans.get(ev.phase === "end" || ev.phase === "update" ? ev.id : ev.parent);
    if (!parent) return false;
    if (ev.phase === "start") return this.started(ev, parent, at);
    if (ev.phase === "end") return this.ended(ev, parent, at);
    return ev.phase === "note" ? this.noted(ev, parent, at) : false;
  }

  started(ev, parent, at) {
    const span = { row: parent.row, kind: ev.kind };
    this.spans.set(ev.id, span);
    const row = this.record.agents[parent.row];
    if (ev.kind === "agent") {
      if (row && row.kind === "partner") return false;
      span.row = this.add({ a: ev.agent, by: parent.row, inv: ev.invocation }, at);
      this.step(at, "start", span.row);
      return true;
    }
    if (ev.kind === "tool" && row?.kind !== "partner" && REMOTE.has(ev.toolKind)) {
      span.row = this.add({ a: ev.tool, kind: "partner", name: String(ev.tool || "").replace(/_/g, " "), by: parent.row, state: "asking" }, at);
      span.partner = true;
      this.step(at, "start", span.row);
      return true;
    }
    if (ev.kind === "tool" && ev.toolKind === "agent") { span.kind = "ask"; return false; }
    if (ev.kind === "remote_call" && row) {
      Object.assign(row, { host: ev.peerOrigin || row.host, name: brandName(ev.brand) || row.name, state: "working", asked: clip(ev.requestPayload?.user_message?.text, 140) });
      return true;
    }
    if (!row || row.kind === "partner") return false;
    if (ev.kind === "tool") { row.now = ev.tool || ""; span.step = this.step(at, "tool", parent.row, { t: ev.tool || "", in: given(ev.args) }); return true; }
    if (ev.kind === "model_call") { row.now = "model"; span.step = this.step(at, "model", parent.row, { m: ev.model || "" }); return true; }
    return false;
  }

  ended(ev, span, at) {
    const row = this.record.agents[span.row];
    const failed = ev.status === "error";
    if (span.step) {
      Object.assign(span.step, { ms: Math.max(0, at - span.step.at), ok: !failed }, failed ? { why: plainError(ev.error) } : {});
      if (ev.kind === "model_call" && ev.model) span.step.m = ev.model;
    }
    if (ev.kind === "model_call") {
      if (!failed && !ev.mock && ev.model) {
        const m = this.record.models.find((x) => x.m === ev.model && x.h === (ev.routerHost || ""));
        if (m) m.n += 1; else this.record.models.push({ m: ev.model, h: ev.routerHost || "", n: 1 });
      }
      if (row && row.now === "model") row.now = "";
      return true;
    }
    if (ev.kind === "agent") {
      if (!row || row.kind === "partner") return false;
      this.close(row, failed ? "failed" : "done", at, ev.error);
      return true;
    }
    if (ev.kind === "remote_call" && row) { row.said = clip(ev.responsePreview, 300); return true; }
    if (ev.kind !== "tool" || span.kind === "ask" || !row) return false;
    const preview = String(ev.resultPreview || "");
    if (span.partner) {
      // The runtime words these answers itself, for a partner that did not take part.
      const no = /^(The user|You) declined/.test(preview) || row.state === "declined" ? "declined" : /^Skipped /.test(preview) ? "skipped" : "";
      this.close(row, no || (failed ? "failed" : "done"), at, no === "skipped" ? preview : ev.error);
      return true;
    }
    if (row.kind === "partner") return false;
    const no = /"status":"cancelled"/.test(preview);
    const bad = failed || /"status":"unknown"/.test(preview) || /"ok":false/.test(preview);
    let d = row.did.find((x) => x.t === ev.tool);
    if (!d) row.did.push(d = { t: ev.tool, n: 0, failed: 0, declined: 0, why: "" });
    d.n += 1;
    if (no) d.declined += 1;
    else if (bad) { d.failed += 1; d.why = plainError(ev.error || /"(?:reason|error)":"([^"]+)/.exec(preview)?.[1]); }
    if (row.now === ev.tool) row.now = "";
    if (span.step) Object.assign(span.step, { ok: !bad && !no, out: clip(masked(preview), 240) }, no ? { no: true } : bad ? { why: d.why } : {});
    return true;
  }

  noted(ev, span, at) {
    const row = this.record.agents[span.row];
    if (ev.kind === "agent_result") {
      const r = this.record.agents.find((x) => x.inv && x.inv === ev.invocation);
      // The first agent's reply is the answer itself, which the chat shows.
      if (!r || r.by < 0) return false;
      r.said = clip(ev.text, 300);
      return true;
    }
    if (ev.kind === "consent" && row?.kind === "partner") {
      row.host = ev.peerOrigin || row.host;
      row.name = ev.peerLabel || row.name;
      row.state = ev.decision === "waiting" ? "asking" : ev.decision === "declined" ? "declined" : "working";
      return true;
    }
    if (ev.kind === "composition_limit" && ev.agent) {
      this.close(this.record.agents[this.add({ a: ev.agent, by: span.row }, at)], "skipped", at, ev.reason);
      return true;
    }
    return false;
  }

  /** The turn ended: nobody works on it any more. */
  finish(error = "", at = Date.now()) {
    const r = this.record;
    if (this.done) return false;
    for (const row of r.agents) this.close(row, error ? "stopped" : "done", at);
    for (const row of r.agents) delete row.inv;
    r.state = error ? "failed" : "done";
    r.error = error ? plainError(error) : "";
    r.ms = Math.max(0, at - r.at);
    return true;
  }
}
