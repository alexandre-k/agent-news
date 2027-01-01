
// ── replies that failed ──────────────────────────────────────────────────────
//
// page-side-agent 0.5.0 saves a failed turn in its list of chats with the error as the
// assistant's answer (history.js recordTurn). Opened again from that list, a chat showed
// "HTTP 401 …" as an answer: with the review note button under it, and read by the model
// as its own words. The package already draws a saved message marked `failed` as an error
// and keeps it from the model; it only never sets the mark. So this site sets it: on each
// failed turn as it is saved, and once, before the assistant starts, on those saved before.

// The errors page-side-agent 0.5.0 writes (llm.js, provider-error.js, provider-http-error.js):
// the only way to tell them in chats saved before they were marked. An answer could quote
// one, so they count only at the very start of a message.
const ERROR_REPLY = /^(?:⚠️\s*)?(?:The AI provider(?: at \S+)? [^\n]{1,80}\(HTTP \d{3}\)\.|Couldn’t connect to the (?:local )?AI router |An AI provider key is required for |A model is required for |The agent turn ended without a result\.|[^\n]*\nHTTP \d{3}\n|(?:network error|Load failed|Failed to fetch)$)/;
function isErrorReply(text) { return ERROR_REPLY.test(String(text || "").trim()); }
/** An error in plain words: without the provider's raw reply, which follows its status on a line of its own. */
function plainError(text) {
  const all = String(text || "").trim();
  return all.replace(/^⚠️\s*/, "").replace(/\nHTTP \d{3}\n[^]*$/, "").trim() || all;
}

/** Mark the error at `i` in a saved chat, and the question it answers, as failed. */
function markFailed(messages, i) {
  const m = messages[i];
  if (!m || m.role === "user") return false;
  m.failed = true;
  m.text = plainError(m.text);
  if (messages[i - 1] && messages[i - 1].role === "user") messages[i - 1].failed = true;
  return true;
}

/** From now on, the chat list `h` (ChatHistoryStore) keeps a failed turn as failed. */
function keepFailures(h) {
  if (!h || h.keepsFailures) return;
  h.keepsFailures = true;
  const record = h.recordTurn.bind(h);
  h.recordTurn = (turn = {}) => {
    const failed = !!turn.error && !turn.reply;
    const saved = record(failed ? Object.assign({}, turn, { error: plainError(turn.error) }) : turn);
    if (failed) editChat(h, saved.id, (c) => markFailed(c.messages, c.messages.length - 1));
    return saved;
  };
}
function editChat(h, id, change) {
  const data = h._read();
  const chat = data.chats.find((c) => c.id === id);
  if (chat && change(chat)) h._write(data);
  return chat || null;
}

/** Mark the errors saved before this: in the list of chats, and in the open chat the runtime keeps for a reload. */
function repairSavedErrors(store) {
  const edit = (key, change) => {
    try {
      const data = JSON.parse(store.getItem(key) || "null");
      if (data && change(data)) store.setItem(key, JSON.stringify(data));
    } catch (_) {}
  };
  const errorAt = (m) => m && m.role !== "user" && !m.failed && isErrorReply(m.text);
  edit("nsweb:chats", (data) => {
    let n = 0;
    for (const c of data.chats || []) (c.messages || []).forEach((m, i) => { if (errorAt(m) && markFailed(c.messages, i)) n++; });
    return n;
  });
  let keys = [];
  try { keys = Object.keys(store).filter((k) => /^nsweb-chat:[^:]*$/.test(k)); } catch (_) {}
  for (const key of keys) edit(key, (data) => {
    let n = 0;
    (data.log || []).forEach((m, i) => { if (errorAt(m) && markFailed(data.log, i)) n++; });
    // What the model reads of the chat: neither the error nor the question it answered.
    const h = data.history || [];
    const kept = h.filter((m, i) => {
      const next = h[i + 1];
      return !(m.role === "assistant" ? isErrorReply(m.content) : next && next.role === "assistant" && isErrorReply(next.content));
    });
    if (kept.length < h.length) { data.history = kept; n++; }
    return n;
  });
}

/**
 * Why a turn that ended without an error still has no whole answer, as a key of the
 * language files, or "". The runtime takes both of these for a finished answer:
 * - a reply with nothing in it, and no form or private note either;
 * - a stream that closed before the model said why it stopped (finish_reason), or that
 *   says it stopped on an error. Read from the front agent's last model call.
 */
function unfinished(result, events, maxSteps = 12) {
  const r = result || {};
  const ends = events.filter((e) => e.phase === "end");
  const front = new Set(ends.filter((e) => e.kind === "agent" && e.isTopFrontMan).map((e) => e.id));
  const calls = ends.filter((e) => e.kind === "model_call" && front.has(e.parent));
  const last = calls[calls.length - 1];
  if (!String(r.text || "").trim() && !r.presentation && !(r.privateData || []).length) {
    if (last && !last.mock && (calls.length >= maxSteps || last.finishReason === "tool_calls" || (last.toolCalls || []).length > 0)) {
      return "ask.stepLimit";
    }
    return "ask.emptyReply";
  }
  return last && !last.mock && (!last.finishReason || last.finishReason === "error") ? "ask.cutReply" : "";
}

/** Take the last turn out of what the model reads next: its answer, and the question(s) before it. */
function forgetLastTurn(engine, before) {
  const h = [...(engine.history || [])];
  h.pop();
  while (h.length && h[h.length - 1].role === "user" && !before.includes(h[h.length - 1])) h.pop();
  engine.history = h;
}

// Bubbles of the chat that are the assistant's but no answer: errors, the steps, a reply
// still being written, the visitor's private values, the site's own job cards.
const NO_ANSWER = ["ns-error", "ns-steps-msg", "ns-streaming", "ns-private-note", "site-job"];
/** Whether a bubble is a finished answer of the assistant. */
function isAnswer(m) {
  if (!m.classList || !m.classList.contains("bot") || m.dataset.welcome === "true" || m.dataset.greeting === "true") return false;
  if (NO_ANSWER.some((c) => m.classList.contains(c))) return false;
  // The runtime puts data-debug on an answer when its turn ended well, and data-restored on
  // those of a chat it opens again. The half of an answer whose turn then failed has neither,
  // nor has a warning about the settings.
  return !!m.dataset.debug || m.dataset.restored === "true";
}

/** A failed reply's question, and the bubbles of that turn (the question, its steps, what was written, the error). */
function failedTurn(m) {
  const nodes = [m];
  for (let n = m.previousElementSibling; n; n = n.previousElementSibling) {
    if (!n.classList.contains("ns-msg") || n.classList.contains("site-job") || n.dataset.welcome === "true") continue;
    if (n.classList.contains("user")) {
      nodes.push(n);
      if (n.classList.contains("ns-steering-message")) continue;
      const own = n.cloneNode(true);
      own.querySelectorAll(".ns-msg-meta, .ns-queue-tag").forEach((x) => x.remove());
      return { question: own.textContent.trim(), nodes };
    }
    if (isAnswer(n) || n.classList.contains("ns-error")) break;
    nodes.push(n);
  }
  return { question: "", nodes };
}

/** Under a failed reply: ask the same question again, or open the assistant's settings. */
function retryRow(m) {
  const { question } = failedTurn(m);
  const pa = $("pageAgent");
  const row = el("div", { class: "pub-row" },
    question ? el("button", { type: "button", class: "btn-t", "data-icon": "refresh", text: t("job.retry"), onclick: () => retryFailed(m) }) : null,
    el("button", { type: "button", class: "btn-t", "data-icon": "gear", text: t("ask.settings"), onclick: () => pa?.panel?.settings(true, $("ns-byok")) }));
  m.after(row);
}

/**
 * Ask a failed question again, in place of the failed try: it leaves the page, the saved
 * chat and what a reload brings back, and the question goes out as if just typed, with the
 * settings of now.
 */
function retryFailed(m) {
  const input = $("ns-input"), send = $("ns-send"), msgs = $("ns-msgs");
  const { question, nodes } = failedTurn(m);
  if (!question || !input || !send || !msgs || document.querySelector('.ns-inputbar[data-turn-active="true"]')) return false;
  const h = chatStore();
  const chat = h && shownChatId(h) ? editChat(h, shownChatId(h), (c) => dropFailed(c.messages, question)) : null;
  if (m.nextElementSibling && m.nextElementSibling.classList.contains("pub-row")) nodes.push(m.nextElementSibling);
  nodes.forEach((n) => n.remove());
  if (chat) {
    // The runtime's own copy of the chat changes only by loading one. It draws the chat
    // again, without the steps and sources under each answer, so put the page's own back.
    const kept = [...msgs.children];
    assistantPanel()?.querySelector("#agent-app")?.dispatchEvent(new CustomEvent("psa-load-chat", { detail: { chat } }));
    msgs.replaceChildren(...kept);
  }
  const draft = input.value;
  input.value = question;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  send.click();
  if (draft.trim()) input.value = draft;
  return true;
}
/** Take the last failed try of `question` out of a saved chat's messages. */
function dropFailed(messages, question) {
  for (let i = messages.length - 1; i >= 0; i--) {
    if (messages[i].role !== "user" || messages[i].text !== question || !messages[i].failed) continue;
    messages.splice(i, messages[i + 1] && messages[i + 1].failed && messages[i + 1].role !== "user" ? 2 : 1);
    return true;
  }
  return false;
}
