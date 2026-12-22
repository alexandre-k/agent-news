// Mounts the Altera News assistant in the page's drawer (#assistant in index.html).
// app.js imports this module the first time the visitor opens the assistant, then calls
// AssistantMount.start(). Before each irreversible action it shows its own confirmation
// dialog, with the action's details in plain words.
//
// Adapted from the agentify-website skill's template (Apache-2.0).

/**
 * Partner networks whose job is translating, so their replies come back in the language
 * asked for: Agent Customs lets those replies be in a language other than English.
 */
const TRANSLATION_PARTNERS = new Set([
  "https://lingo-bridge-271272218381.us-central1.run.app/lingo_bridge",
]);

/** The page object app.js exposes. */
function page() {
  return (typeof window !== "undefined" && window.AlteraPage) || { member: false, signedIn: false, story: null, handle: "" };
}

export class AssistantMount {
  /** The first chat message once the assistant can answer. */
  static GREETING = "I can read any story with you: what is fact and what appeals to emotion, how rival countries report it, and which points read as fact or opinion. Ask about this page, a word you highlighted, or any news link.";

  /** The confirmation dialog's words for each irreversible action. */
  static DIALOGS = {
    discuss_story: {
      title: "Weigh this story for everyone?",
      sentence: "Altera News will gather coverage from rival and non-aligned countries, write the debate and label each point. The story becomes public.",
      confirm: "Weigh the story",
      decline: "Don't weigh it",
    },
    ask_story: {
      title: "Ask the site's analyst?",
      sentence: "The analyst answers from this story's sources only.",
      confirm: "Ask the analyst",
      decline: "Don't ask",
    },
    post_comment: {
      title: "Post this comment?",
      sentence: "It will be public under your member handle. You can delete it later.",
      confirm: "Post the comment",
      decline: "Don't post",
    },
    improve_story: {
      title: "Publish this improvement?",
      sentence: "It will be public under the section you improved, with your handle and the model named. You can delete it later.",
      confirm: "Publish it",
      decline: "Don't publish",
    },
    add_analysis: {
      title: "Publish this analysis?",
      sentence: "It will be public on the story under your handle, with the model named. You can delete it later.",
      confirm: "Publish it",
      decline: "Don't publish",
    },
  };

  /** Members-only actions, refused before any dialog when the visitor is not one. */
  static MEMBERS = ["discuss_story", "ask_story", "post_comment"];

  /** Actions for any signed-in reader: they cost the site nothing. */
  static SIGNED_IN = ["add_analysis", "improve_story"];

  /**
   * Boot the runtime in the drawer and report the result in the status line.
   *
   * :return: The runtime engine, or null when boot failed.
   */
  static async start() {
    if (AssistantMount.booting) {
      return AssistantMount.booting;
    }
    AssistantMount.booting = AssistantMount.boot();
    return AssistantMount.booting;
  }

  /**
   * Put Agent Customs (customs/, pinned) in front of every partner call: it checks a
   * partner's files before contact and guards each request and reply. Its signed recall
   * list (read from its author's server) and its AI double-check (on the visitor's key)
   * stay off. If the guard cannot load, partner calls are refused rather than unguarded.
   *
   * :param engine: The booted runtime engine.
   */
  static async guard(engine) {
    try {
      const { installCustomsGuard } = await import("./customs/guard.js");
      const { installLocks } = await import("./customs/locks.js");
      const guard = installCustomsGuard(engine, { recalls: false, semanticJudge: false, locks: false });
      AssistantMount.installLocks(engine, guard, installLocks);
    } catch (e) {
      console.error("Agent Customs could not load, so partner sites are off:", e);
      engine.resolveRemote = async () => {
        throw new Error("Partner sites are off: their safety check could not load.");
      };
    }
  }

  /**
   * Agent Customs' runtime locks, installed as its guard installs them, with one change:
   * a translation partner's reply may be in a language other than English. Customs then
   * skips only its "not in English" rule for that partner; hidden characters, secrets,
   * takeover, leak and download-and-run orders (in twelve languages) still block a reply,
   * and requests to it are checked as before. The guard offers no option for this, so its
   * locks are off and these take their place; its pinned files stay unchanged.
   *
   * :param engine: The booted runtime engine.
   * :param guard: What installCustomsGuard returned (its pin store and reports).
   * :param installLocks: customs/locks.js's installLocks.
   */
  static installLocks(engine, guard, installLocks) {
    const inspected = (url) => guard.log.some((r) => r?.target?.url === url);
    const locks = installLocks(engine, {
      store: guard.store,
      isForeignPartner: (base, name) => TRANSLATION_PARTNERS.has(`${String(base).replace(/\/$/, "")}/${name || ""}`),
      // As the guard does: a tripped canary revokes the partners' pins.
      onCanaryTrip: (event) => {
        for (const url of event.partners || []) {
          const revoked = guard.store.delete(url);
          for (const r of guard.log) {
            if (r?.target?.url !== url) continue;
            r.guard.canaryTripped = true;
            if (revoked) r.guard.pinned = false;
          }
        }
      },
      // As the guard does: each block is shown to the visitor.
      notify: (event) => {
        const partners = (event.partners || []).filter(inspected);
        import("./customs/guard-notice.js")
          .then(({ showLockNotice }) => showLockNotice({ ...event, partners }))
          .catch(() => { /* a notice never changes a decision */ });
      },
    });
    guard.locks = locks;
    guard.canary = locks.canary;
  }

  /**
   * Put "How this answer was made" under each reply: which of Altera's agents worked
   * on it, what they read, which partner site answered and what Agent Customs decided
   * (provenance.js). A failure here never stops the chat.
   *
   * :param booted: What boot() returned: the engine and its trace bus.
   */
  static async provenance(booted) {
    try {
      const { TurnProvenance } = await import("./provenance.js");
      TurnProvenance.attach(booted.engine, booted.trace, document.querySelector("#ns-msgs"));
    } catch (e) {
      console.error("The answer's provenance list could not load:", e);
    }
  }

  static async boot() {
    const status = document.querySelector("#assistant-status");
    const siteBase = new URL("./", import.meta.url).href;
    try {
      const { boot } = await import("./runtime/index.js");
      const booted = await boot("#agent-app", {
        originUrl: siteBase,
        sandboxWorkerUrl: new URL("runtime/sandbox-worker.js", siteBase).href,
        // Packetwraith Pay registered this site as "news" (homelab-gitops apps/billing APPS_JSON).
        wallet: { app: "news" },
      });
      // The sign-in window of connect-llm-provider: it handed its code back and is closing.
      if (booted.relayed) return null;
      await AssistantMount.guard(booted.engine);
      await AssistantMount.provenance(booted);
      AssistantMount.engine = booted.engine;
      AssistantMount.defaultReview = booted.engine.onActionConfirm;
      booted.engine.onActionConfirm = AssistantMount.review;
      AssistantMount.defaultConsent = booted.engine.onConsent;
      booted.engine.onConsent = AssistantMount.consent;
      const needsKey = AssistantMount.needsKey(booted.engine);
      status.textContent = needsKey
        ? "Sign in as a member to use the site's model, or add your own AI provider key under AI model settings."
        : "Assistant connected to this page.";
      AssistantMount.greet();
      return booted.engine;
    } catch (error) {
      status.textContent = "The assistant could not load. You can still use the page directly.";
      console.error("Assistant startup failed", error);
      AssistantMount.booting = null;
      return null;
    }
  }

  /**
   * Tell whether the chat needs the visitor's key before it can answer.
   *
   * :param engine: The runtime's engine.
   * :return: True when the site uses a real model, does not pay for it, and has no key.
   */
  static needsKey(engine) {
    return !engine.mockLLM
      && !engine.publisherFundedLLM
      && (!engine.byokKey || engine.byokKey === "demo");
  }

  /** Replace the runtime's general first chat message with GREETING. */
  static greet() {
    const first = document.querySelector("#ns-msgs .ns-msg.bot");
    if (first) {
      first.textContent = AssistantMount.GREETING;
    }
  }

  /**
   * Put a question in the chat box for the visitor to send or change. Nothing is sent.
   *
   * :param text: The question.
   */
  static prefill(text) {
    const input = document.querySelector("#ns-input");
    if (!input || !text) {
      return;
    }
    input.value = text;
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.focus();
  }

  /**
   * Ask the visitor to confirm actions before they run.
   *
   * :param items: The actions waiting for confirmation, each with action, origin, effect
   *   and arguments.
   * :return: True when the visitor confirms.
   * :raises Error: The site's reason, when its own check refuses the action, or when a
   *   chat form bundles one of this page's DIALOGS actions with other actions.
   */
  static async review(items) {
    let confirmed = false;
    const pageOrigin = new URL(document.URL).origin;
    if (items.length > 1) {
      for (const item of items) {
        if (item.origin === pageOrigin && Object.hasOwn(AssistantMount.DIALOGS, item.action)) {
          throw new Error(`Nothing ran. "${AssistantMount.DIALOGS[item.action].confirm}" needs its own confirmation, so ask the assistant to do that on its own.`);
        }
      }
    }
    const own = items.length === 1 && items[0].origin === pageOrigin;
    if (own && Object.hasOwn(AssistantMount.DIALOGS, items[0].action)) {
      const content = AssistantMount.dialogContent(items[0]);
      if (content.refusal) {
        throw new Error(content.refusal);
      }
      confirmed = await new Promise(AssistantMount.openDialog.bind(null, content));
    } else {
      confirmed = await AssistantMount.defaultReview(items);
    }
    AssistantMount.keepFocusInChat();
    return confirmed;
  }

  /**
   * Ask the visitor, with the runtime's consent card, whether to contact a partner site.
   *
   * :param info: What the card shows.
   * :return: The card's answer, unchanged: "allow", "always" or "decline".
   */
  static async consent(info) {
    const answer = AssistantMount.defaultConsent(info);
    AssistantMount.focusConsentCard();
    const decision = await answer;
    AssistantMount.keepFocusInChat();
    return decision;
  }

  /** Name the newest consent card after its title and focus it, for screen readers. */
  static focusConsentCard() {
    const cards = document.querySelectorAll("#ns-msgs .ns-consent");
    const card = cards[cards.length - 1];
    const title = card ? card.querySelector(".ns-consent-title") : null;
    if (!title) {
      return;
    }
    card.setAttribute("role", "group");
    card.setAttribute("aria-label", title.textContent);
    const active = document.activeElement;
    if (active && active !== document.body && !active.closest("#agent-app")) {
      return;
    }
    title.tabIndex = -1;
    title.focus();
  }

  /**
   * Work out what the dialog says for one action. Plain data, so tests can check it.
   *
   * :param item: An action waiting for confirmation.
   * :return: The title, sentence, button labels, details, exact call text and refusal.
   */
  static dialogContent(item) {
    let details = {};
    try {
      details = AssistantMount.reviewDetails(item.action, item.arguments) || {};
    } catch (error) {
      console.error("Could not add details to the confirmation dialog", error);
    }
    return {
      ...AssistantMount.DIALOGS[item.action],
      details: details,
      refusal: details.refusal,
      exact: `${item.action} on ${item.origin} (${item.effect})\n${JSON.stringify(item.arguments, null, 2)}`,
    };
  }

  /**
   * The readable details of one irreversible action, from what the page knows.
   *
   * :param action: The action name.
   * :param args: The action's arguments.
   * :return: Details by label, {refusal: reason}, or {}.
   */
  static reviewDetails(action, args) {
    const p = page();
    if (AssistantMount.MEMBERS.includes(action) && !p.member) {
      return {
        refusal: p.signedIn
          ? "This needs an active membership. The visitor can join on the Settings page."
          : "The visitor is not signed in. Members sign in on the Settings page.",
      };
    }
    if (AssistantMount.SIGNED_IN.includes(action) && !p.signedIn) {
      return { refusal: "The visitor is not signed in. Readers sign in on the Settings page." };
    }
    const story = p.story && args && p.story.id === args.id ? p.story : null;
    const storyLabel = story ? story.title : (args && args.id) || "";
    const cost = "One of your monthly allowance, then your credit";
    if (action === "discuss_story") {
      return { "Story": args.title, "Link": args.url || "None: found from your words", "Paid from": cost };
    }
    if (action === "ask_story") {
      return { "Story": storyLabel, "Question": args.question, "Paid from": cost };
    }
    if (action === "post_comment") {
      return { "Story": storyLabel, "Comment": args.body, "Shown as": p.handle ? `Member ${p.handle}` : "Your member handle" };
    }
    if (action === "improve_story") {
      const names = { sentiment: "Sentiment", language: "Language signals", provenance: "Sources and provenance", temporal: "Time and spread",
        media: "Photos and video", triangulation: "Cross-source triangulation", debate: "Case for and against", facts: "Facts" };
      return {
        "Story": storyLabel,
        "Section": names[args.section] || args.section,
        "Title": args.title,
        "Text": args.body,
        "Links": (args.links || []).map((l) => l.url).join("\n") || "None",
        "Model": args.model || "Not named",
        "Shown as": p.handle ? `Reader ${p.handle}` : "Your handle",
      };
    }
    if (action === "add_analysis") {
      const kinds = { analysis: "Analysis", research: "Research", sentiment: "Sentiment reading", factcheck: "Fact check" };
      const links = (args.links || []).map((l) => l.url).join("\n");
      return {
        "Story": storyLabel,
        "Kind": kinds[args.kind || "analysis"] || args.kind,
        "Title": args.title,
        "Text": args.body,
        "Links": links || "None",
        "Model": args.model || "Not named",
        "Shown as": p.handle ? `Reader ${p.handle}` : "Your handle",
      };
    }
    return {};
  }

  /**
   * Open the confirmation dialog.
   *
   * :param content: What the dialog says, from dialogContent().
   * :param resolve: Receives true when the visitor confirms, and false otherwise.
   */
  static openDialog(content, resolve) {
    const dialog = document.createElement("dialog");
    dialog.className = "assistant-review";
    dialog.setAttribute("aria-labelledby", "assistant-review-title");
    const heading = document.createElement("h2");
    heading.id = "assistant-review-title";
    heading.textContent = content.title;
    heading.tabIndex = -1;
    heading.autofocus = true;
    const sentence = document.createElement("p");
    sentence.textContent = content.sentence;
    dialog.append(heading, sentence);
    const exact = document.createElement("details");
    const exactLabel = document.createElement("summary");
    exactLabel.textContent = "Technical details";
    const exactText = document.createElement("pre");
    exactText.textContent = content.exact;
    exact.append(exactLabel, exactText);
    const entries = Object.entries(content.details).filter(([, v]) => v !== undefined && v !== "");
    if (entries.length) {
      const list = document.createElement("dl");
      for (const [label, value] of entries) {
        const term = document.createElement("dt");
        term.textContent = label;
        const description = document.createElement("dd");
        description.textContent = String(value);
        list.append(term, description);
      }
      dialog.append(list);
    } else {
      exact.open = true;
    }
    const confirmButton = document.createElement("button");
    confirmButton.textContent = content.confirm;
    confirmButton.addEventListener("click", dialog.close.bind(dialog, "confirm"));
    const declineButton = document.createElement("button");
    declineButton.className = "assistant-decline";
    declineButton.textContent = content.decline;
    declineButton.addEventListener("click", dialog.close.bind(dialog, "decline"));
    dialog.addEventListener("close", AssistantMount.finishDialog.bind(null, dialog, resolve));
    dialog.append(exact, confirmButton, declineButton);
    document.body.append(dialog);
    dialog.showModal();
  }

  static finishDialog(dialog, resolve) {
    dialog.remove();
    resolve(dialog.returnValue === "confirm");
  }

  static keepFocusInChat() {
    if (document.activeElement === document.body || document.activeElement === null) {
      document.querySelector("#ns-input")?.focus();
    }
  }
}
