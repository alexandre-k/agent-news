// Site-specific copy and confirmation rules passed to <page-side-agent> by app.js.
// Before each irreversible action the element shows its confirmation dialog using
// DIALOGS and reviewDetails().
//
// Adapted from the agentify-website skill's template (Apache-2.0).

import { PROVENANCE } from "./provenance.js";

/** The page object app.js exposes. */
function page() {
  return (typeof window !== "undefined" && window.AgentNewsPage) || { member: false, signedIn: false, story: null, handle: "" };
}

export class AssistantMount {
  /** The first chat message once the assistant can answer. */
  static GREETING = "I can read any story with you: what is fact and what appeals to emotion, how rival countries report it, and which points read as fact or opinion. Ask about this page, a word you highlighted, or any news link.";

  /** Readable agent and tool labels for "How this answer was made". */
  static PROVENANCE = PROVENANCE;

  /** The confirmation dialog's words for each irreversible action. */
  static DIALOGS = {
    discuss_story: {
      title: "Weigh this story for everyone?",
      sentence: "Agent News will gather coverage from rival and non-aligned countries, write the debate and label each point. The story becomes public.",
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
}
