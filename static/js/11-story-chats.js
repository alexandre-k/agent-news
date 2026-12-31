
// ── one chat per story ───────────────────────────────────────────────────────
//
// Opening the assistant on a story brings back that story's own chat, or a new one with
// the suggested questions when the story was never discussed. The reader can make more
// chats by hand, and the others stay in the list.
//
// page-side-agent holds one open chat in two places: the list of chats (nsweb:chats, whose
// activeId is the open one) and the runtime's own copy (nsweb-chat:…, what a reload brings
// back and what the model reads). They change together only once the runtime is up. Changed
// before that, the list said "this story" while the panel drew the chat of another one, and
// its answers were saved, and offered as review notes, under the wrong story.

// The story whose chat was last put up. A reader who then opens another chat keeps it
// until the page changes.
let chatFor = "";
// The chat this tab shows. activeId is shared by every tab, so it can be another tab's.
let shownChat = "";
// The page the running question was asked on: the reader may move on before the answer.
let turnPage = null;
// The assistant itself opened the page: its conversation comes along.
let carryChat = false;

function turnActive() { return !!document.querySelector('.ns-inputbar[data-turn-active="true"]'); }
function storyInPath(path) {
  const m = String(path || "").split(/[?#]/)[0].match(/^\/story\/(.+?)(?:\/history)?$/);
  if (!m) return "";
  try { return decodeURIComponent(m[1]); } catch (_) { return m[1]; }
}
/** The story of the page: the one drawn, or the one still loading. */
function storyOfPage() { return $("story") ? storyIdHere() : storyInPath(location.pathname); }
function shownChatId(h) { return shownChat && h.get(shownChat) ? shownChat : h.activeId(); }

/** After each page drawn, and each time the panel opens: the page's own chat and jobs. */
function followPage() {
  placeJobs();
  const here = storyOfPage();
  if (here !== chatFor) chatFor = "";
  if (!here) { carryChat = false; return; }
  if (!$("story")) return;
  if (carryChat) { carryChat = false; chatFor = here; return; }
  if (chatFor !== here && assistantOpen()) ensureStoryChat($("pageAgent"));
}

function ensureStoryChat(pa) {
  const h = chatStore();
  const story = $("story") ? storyIdHere() : "";
  // Before the runtime is up there is nothing to change yet (psa-ready calls this again),
  // and a running turn is saved to the open chat, so it ends there first.
  if (!story || !h || !pa.engine || turnActive()) return;
  chatFor = story;
  const pages = chatPages();
  const own = (c) => !!c && !!pages[c.id] && pages[c.id].story === story;
  const open = h.get(shownChatId(h));
  if (own(open) && (shownChat || drawnAs(open))) { shownChat = open.id; return; }
  keepUnsaved(h);
  // The story's chat used last. Else a chat made here for a story and never used, or a new one.
  let chat = own(open) ? open : h.list().find(own);
  if (!chat) {
    const page = Object.assign(pageHere(), { at: Date.now(), auto: true });
    const spare = h.list().find((c) => !(c.messages || []).length && (!pages[c.id] || pages[c.id].auto));
    const id = (spare || h.create(page.title || undefined)).id;
    editChat(h, id, (c) => { c.updatedAt = page.at; if (page.title) c.title = page.title.slice(0, 80); return true; });
    setChatPage(id, page);
    chat = h.get(id);
  }
  showChat(pa, h, chat);
}

function setChatPage(id, page) {
  const m = chatPages();
  m[id] = page;
  saveChatPages(m);
  oldChats.delete(id);
}

/** Put a saved chat in the panel, keeping what is typed in the box. */
function showChat(pa, h, chat) {
  const app = pa.panel.q("#agent-app");
  if (!app) return;
  h.setActive(chat.id);
  pa.panel.root.dataset.historyOpen = "false";
  // The private values of one conversation don't follow into another.
  pa.engine.resetHistory?.();
  app.dispatchEvent(new CustomEvent("psa-load-chat", { detail: { chat } }));
  pa.panel.renderHistory?.();
}

/** The runtime's own copy of the open chat, as kept for a reload. */
function openLog() {
  try {
    const key = Object.keys(localStorage).find((k) => /^nsweb-chat:[^:]*$/.test(k));
    return (JSON.parse((key && localStorage.getItem(key)) || "{}").log || []).filter(Boolean);
  } catch (_) { return []; }
}
const waiting = (e) => e.state === "waiting" || e.state === "pending";
const asked = (e) => e.role === "user" && !e.steering;
/** Whether what the runtime brought back after a load is this chat. */
function drawnAs(chat) {
  const log = openLog();
  const story = chatPages()[chat.id]?.story || "";
  if (log.some((e) => asked(e) && waiting(e) && storyInPath(e.page) !== story)) return false;
  const drawn = log.filter((e) => asked(e) && !waiting(e)).map((e) => String(e.text || "").trim());
  const saved = (chat.messages || []).filter((m) => m.role === "user").map((m) => String(m.text || "").slice(0, 12000).trim());
  // The runtime keeps only the end of a long chat.
  const n = log.length >= 60 ? Math.min(drawn.length, saved.length) : Math.max(drawn.length, saved.length);
  return !n || JSON.stringify(drawn.slice(-n)) === JSON.stringify(saved.slice(-n));
}

/**
 * Before another chat takes the runtime's place: save what only the runtime holds. A question
 * asked before a model was chosen goes to its story's chat, to be asked again from there; a
 * conversation older than the list of chats becomes a chat of the list.
 */
function keepUnsaved(h) {
  if (shownChat && !document.querySelector("#ns-msgs .ns-msg-retry")) return;
  const log = openLog();
  const known = new Set(h.list().flatMap((c) => (c.messages || []).filter((m) => m.role === "user").map((m) => String(m.text || "").slice(0, 12000).trim())));
  const old = [];
  log.forEach((e, i) => {
    const text = String(e.text || "").trim();
    if (!asked(e) || !text || known.has(text)) return;
    const at = e.at || Date.now();
    if (waiting(e)) {
      // One still "pending" may be running in another tab.
      if (e.state === "pending" && Date.now() - at < 10 * 60000) return;
      const story = storyInPath(e.page);
      const pages = chatPages();
      const its = (c) => !!c && (pages[c.id]?.story || "") === story;
      const open = h.get(shownChatId(h));
      let chat = its(open) ? open : story ? h.list().find(its) : null;
      if (!chat) {
        chat = h.create(clipText(text, 48), at);
        if (story) setChatPage(chat.id, { story, title: "", path: "/story/" + encodeURIComponent(story), at });
      }
      const why = t(e.state === "waiting" ? "ask.needModel" : "ask.cutReply");
      editChat(h, chat.id, (c) => { c.messages.push({ role: "user", text, at, failed: true }, { role: "assistant", text: why, at, failed: true }); return true; });
      return;
    }
    const mark = (m) => (m.failed ? { failed: true } : {});
    const replies = [];
    for (let k = i + 1; k < log.length && !asked(log[k]); k++) if (log[k].role !== "user") replies.push(log[k]);
    const failed = replies.some((m) => m.failed) ? { failed: true } : {};
    old.push({ role: "user", text, at, ...failed }, ...replies.map((m) => ({ role: "assistant", text: String(m.text || ""), at: m.at || at, ...mark(m) })));
  });
  if (old.length) {
    const chat = h.create(clipText(old[0].text, 48), old[0].at);
    editChat(h, chat.id, (c) => {
      c.messages = old;
      c.updatedAt = old[old.length - 1].at;
      c.preview = clipText(old[old.length - 1].text, 96);
      return true;
    });
    oldChats.add(chat.id);
  }
  askBtnBusy();
}

/** The runtime is up: keep the chat of this tab, its page and its suggested questions right. */
function watchStoryChats(pa) {
  const app = pa.panel?.q("#agent-app");
  const h = chatStore();
  if (!app || !h || app.dataset.storyChats) return;
  app.dataset.storyChats = "1";
  // A chat was put up, by this site or from the list. The runtime cleared the panel for it.
  app.addEventListener("psa-load-chat", (ev) => {
    shownChat = ev.detail?.chat?.id || "";
    drawPageStarters();
    placeJobs();
  });
  // "New chat" by hand: the runtime leaves the first bubble of a chat opened from the list.
  app.addEventListener("click", (ev) => {
    if (!ev.target.closest || !ev.target.closest("#ns-newchat")) return;
    $("ns-msgs")?.replaceChildren();
    drawPageStarters();
    jobCards = jobCards.filter((n) => !n.matches(".done, .failed"));
    shownChat = h.activeId() || "";
    linkActiveChat(pageHere());
    setTimeout(placeJobs, 0);
  }, true);
  // A turn is saved to the chat of this tab, not to the one another tab opened since.
  const record = h.recordTurn.bind(h);
  h.recordTurn = (turn) => {
    if (shownChat && h.get(shownChat)) h.setActive(shownChat);
    const saved = record(turn);
    shownChat = saved.id;
    return saved;
  };
  // The reader went to another story while the answer was written: its chat follows now.
  pa.addEventListener("psa-turn", () => {
    const done = () => { if (turnActive()) setTimeout(done, 50); else followPage(); };
    setTimeout(done, 0);
  });
}

// ── the site's job cards in the panel ────────────────────────────────────────
//
// A story's jobs (a draft, a source refresh) show in that story's chats. The rest (a
// section's news, the list of unfinished stories) shows on the other pages, never in a
// story's chat.
let jobCards = [];
function addJobCard(card, story) {
  card.dataset.story = story || "";
  jobCards.push(card);
  placeJobs();
  const msgs = $("ns-msgs");
  if (msgs && card.isConnected) msgs.scrollTop = msgs.scrollHeight;
}
function dropJobCard(card) { jobCards = jobCards.filter((c) => c !== card); card.remove(); }
function placeJobs() {
  const msgs = $("ns-msgs");
  if (!msgs) return;
  const here = storyOfPage();
  for (const c of jobCards) {
    if (here && c.dataset.story !== here) c.remove();
    else if (!c.isConnected) msgs.append(c);
  }
}
