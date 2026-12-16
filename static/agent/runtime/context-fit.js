// context-fit.js — keeps a conversation inside a model's context window.
//
// The runner sends the whole conversation on every step, tool results included. A
// few long results (a story, its sources) can pass a small model's window, and the
// provider then refuses the call (LiteLLM: ContextWindowExceededError). Here the
// conversation is shortened before a call when it is over budget, oldest material
// first; and a refusal for size teaches the model's limit, kept in this browser.

/** Characters per token, on the safe side for non-Latin scripts and JSON. */
export const CHARS_PER_TOKEN = 3;

/** What an old tool result is cut to, and the note that says so. */
const KEEP_OLD = 600;
const CUT_NOTE = "\n[…cut to save room in the model's context; call the tool again if you need the rest]";

const STORE = "nsweb-ctx:";

/** The request budget (tokens) known for a model, or the default. */
export function budgetFor(model, fallback = 24000) {
  try {
    const v = Number(globalThis.localStorage?.getItem(STORE + model));
    if (v > 1000) return v;
  } catch {}
  return fallback;
}

/** Remember a model's budget, learnt from a refusal. */
export function learnBudget(model, tokens) {
  try { globalThis.localStorage?.setItem(STORE + model, String(Math.round(tokens))); } catch {}
}

/**
 * Whether an error is a provider refusing a request for its size, and if so the
 * budget to use next: the window the provider names, or a share of what was sent.
 *
 * :return: null, or the number of tokens a request may use.
 */
export function contextLimitFrom(err) {
  const text = String((err && (err.body || "")) + " " + (err && err.message || ""));
  if (!/context|too long|maximum.*tokens|tokens.*exceed/i.test(text) || !/exceed|too long|maximum|ContextWindow/i.test(text)) return null;
  const sent = Number((text.match(/\((\d{3,7}) tokens\)/) || text.match(/request.{0,20}?(\d{3,7}) tokens/i) || [])[1]) || 0;
  const avail = Number((text.match(/(?:available context|context (?:size|length|window)|maximum context length)[^\d]{0,40}(\d{3,7})/i) || [])[1]) || 0;
  // Leave room for the answer: the window named is often the whole of it.
  if (avail && (!sent || avail < sent)) return Math.max(2000, Math.floor(avail * 0.7));
  if (sent) return Math.max(2000, Math.floor(sent * 0.6));
  return 8000;
}

function size(m) {
  return (m.content ? String(m.content).length : 0) + (m.tool_calls ? JSON.stringify(m.tool_calls).length : 0) + 16;
}

/**
 * Shorten messages in place until they fit in `budget` tokens with the tool
 * schemas: first the tool results of earlier steps, oldest first; then earlier
 * turns of the conversation (the history), oldest first; last, the newest tool
 * results, evenly. The system message and the current request are kept.
 *
 * :param messages: The conversation, system message first.
 * :param historyEnd: The index after the last message of earlier turns.
 * :return: Whether anything was shortened.
 */
export function fitMessages(messages, tools, budget, historyEnd = 1) {
  const limit = budget * CHARS_PER_TOKEN - JSON.stringify(tools || []).length;
  const total = () => messages.reduce((a, m) => a + size(m), 0);
  if (total() <= limit) return false;
  const lastStep = messages.map((m) => m.role).lastIndexOf("assistant");
  // 1. Tool results of earlier steps.
  for (let i = 0; i < messages.length && total() > limit; i++) {
    const m = messages[i];
    if (m.role === "tool" && i < lastStep && String(m.content).length > KEEP_OLD + CUT_NOTE.length) m.content = String(m.content).slice(0, KEEP_OLD) + CUT_NOTE;
  }
  // 2. Earlier turns, oldest first (they hold only words, no tool calls).
  let end = historyEnd;
  while (total() > limit && end > 1) { messages.splice(1, 1); end -= 1; }
  // 3. The newest tool results, each to an even share of what is left.
  if (total() > limit) {
    const newest = messages.filter((m, i) => m.role === "tool" && i > messages.map((x) => x.role).lastIndexOf("assistant"));
    if (newest.length) {
      const others = total() - newest.reduce((a, m) => a + size(m), 0);
      const share = Math.max(400, Math.floor((limit - others) / newest.length) - CUT_NOTE.length);
      for (const m of newest) if (String(m.content).length > share) m.content = String(m.content).slice(0, share) + CUT_NOTE;
    }
  }
  return true;
}
