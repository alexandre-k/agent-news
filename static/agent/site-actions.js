// Altera News' operations, as actions the agent runtime can call.
// agent-manifest.json loads this module through "actions.module". Only the names in
// "actions.agentTools" become model tools, called website_<name>.
//
// Every action wraps the site's own JSON API through AlteraApi, the same calls the
// page makes, so the assistant and the reader's own clicks follow one set of rules.
// The page (app.js) keeps what is on screen in window.AlteraPage.
import { AlteraApi, LANGS, TOPICS, VERDICTS } from "./altera-api.js";

/** The page object app.js exposes, or a stand-in when the page has not set it. */
function page() {
  return (typeof window !== "undefined" && window.AlteraPage) || {
    view: { path: "/", kind: "front" }, lang: "en", member: false, go: null, selection: () => "",
  };
}

const ID_RE = /^[A-Za-z0-9._-]{1,120}$/;
const URL_RE = /^https?:\/\/[^\s]+$/i;

/**
 * Refuse malformed ids and links before calling the site, with the field to fix.
 *
 * :param fn: The AlteraApi call.
 * :return: The checked action body.
 */
function checked(fn) {
  return async (args) => {
    for (const k of ["id"]) {
      if (args[k] !== undefined && (!ID_RE.test(args[k]) || /^\.+$/.test(args[k]))) return { ok: false, reason: "That is not a story id.", field: k };
    }
    if (args.url !== undefined && !URL_RE.test(args.url)) return { ok: false, reason: "Give a link that starts with http:// or https://.", field: "url" };
    if (args.job !== undefined && !/^[A-Za-z0-9_-]{4,80}$/.test(args.job)) return { ok: false, reason: "That is not a job id.", field: "job" };
    const out = await fn(args);
    return plainLinks(out) && out && typeof out === "object" && !Array.isArray(out) ? { ...out, linksLeftOut: LINKS_LEFT_OUT } : out;
  };
}

const LINKS_LEFT_OUT = "Some addresses were left out or cut to their site: they carry long encoded parts (Google News redirects, content hashes), which assistants' safety checks block as hidden text. Find those sources by their title and outlet instead.";
const URL_IN_TEXT = /https?:\/\/[^\s"'<>()[\]{}`|\\]+/g;

/**
 * True when a link carries a long encoded part, as Agent Customs' encoded-text rule sees
 * one: a run of 80 or more Base64 characters holding a piece of 20 or more with a digit
 * or a capital (a Google News redirect id, a Bluesky content hash). The site's MCP server
 * (src/mcp.rs, opaque_link) applies the same rule. Word slugs, numeric ids and hex stay.
 */
function opaqueLink(url) {
  const m = /^https?:\/\/[^/?#]*(.*)$/i.exec(url);
  return (m ? m[1] : "").split(/[^A-Za-z0-9+/_-]/).some((run) => run.length >= 80
    && !/^[0-9a-f/]+$/i.test(run)
    && run.split(/[/_+-]/).some((p) => p.length >= 20 && /[0-9A-Z]/.test(p)));
}

/**
 * Leave encoded links out of an action's reply, in place: a field that is only such a
 * link becomes "", and such a link inside text is cut to its site.
 *
 * :return: How many links were changed.
 */
function plainLinks(v) {
  let n = 0;
  const fix = (s) => {
    const t = s.trim();
    if (/^https?:\/\/\S+$/i.test(t)) return opaqueLink(t) ? (n++, "") : s;
    return s.replace(URL_IN_TEXT, (u) => (opaqueLink(u) ? (n++, u.replace(/^(https?:\/\/[^/?#]*).*$/i, "$1/")) : u));
  };
  const walk = (x) => {
    if (Array.isArray(x)) x.forEach((e, i) => { if (typeof e === "string") x[i] = fix(e); else walk(e); });
    else if (x && typeof x === "object") for (const k of Object.keys(x)) { if (typeof x[k] === "string") x[k] = fix(x[k]); else walk(x[k]); }
  };
  walk(v);
  return n;
}

const ID = { type: "string", minLength: 1, maxLength: 120, description: "A story id: the part after /story/ in a link, or an id from a story list. Letters, digits, dots, dashes and underscores." };
const LANG = { type: "string", enum: LANGS, description: "The reader's language code. Use the one website_get_current_view gives." };

class SiteActions {
  /**
   * Register every site action with the runtime.
   *
   * :param actions: The runtime registry facade with a register(definition) method.
   */
  static registerActions(actions) {
    for (const def of SiteActions.definitions()) {
      actions.register(def);
    }
  }

  /** All action definitions, in the order the model sees them. */
  static definitions() {
    return [
      {
        name: "get_current_view",
        description: "Read what the visitor is looking at now: the page, the story id and title when it is a story, the text they have highlighted, their language and whether they are a signed-in member. Call it first in a turn that says this, here, the story or the word, because the visitor moves around the site while you talk.",
        effect: "read",
        inputSchema: { type: "object", properties: {}, additionalProperties: false },
        execute: SiteActions.currentView,
      },
      {
        name: "get_front_page",
        description: "Read the latest front page: its stories with ids, one-line summaries, debated questions, origin country and how many sources from rival countries each has.",
        effect: "read",
        inputSchema: { type: "object", properties: { lang: LANG }, additionalProperties: false },
        execute: checked((args) => AlteraApi.frontPage(args)),
      },
      {
        name: "search_stories",
        description: "Find Altera News stories by words, by topic, or reader-discussed ones (kind discussed). Returns ids and links; read one with website_get_story.",
        effect: "read",
        inputSchema: {
          type: "object",
          additionalProperties: false,
          properties: {
            query: { type: "string", maxLength: 200, description: "Words to look for in titles and summaries." },
            topic: { type: "string", enum: TOPICS },
            kind: { type: "string", enum: ["edition", "discussed"] },
            limit: { type: "integer", minimum: 1, maximum: 30 },
            lang: LANG,
          },
        },
        execute: checked((args) => AlteraApi.search(args)),
      },
      {
        name: "check_claim",
        description: "Check one claim against the stories Altera News has analysed. verdict is confirmed (independent sources in a story agree), disputed (the sides report it differently) or unsupported (one source only, an open question, or no coverage), with the matching point, the story's link and its sources. Altera News rules on no claim itself, and no coverage is not evidence against a claim.",
        effect: "read",
        inputSchema: {
          type: "object",
          required: ["claim"],
          additionalProperties: false,
          properties: { claim: { type: "string", minLength: 3, maxLength: 300, description: "The claim, as one full sentence." } },
        },
        execute: checked((args) => AlteraApi.checkClaim(args)),
      },
      {
        name: "get_story",
        description: "Read one story's whole analysis: facts (happened, confirmed), what is disputed and by whom, the debated question with the case for and against and the reply to each point, how each article covers it (tone and appeal to reason or emotion), the cross-check against rival countries' media, blind spots and unknowns. Its `signals` hold sentiment, stance and claims with hedging markers, quotes checked in the sources, entities in Wikidata, domain and owner records, primary links, timeline and copied text, photo data with reverse image search links, independent confirmations, and `limits`; they are automated, so check them and offer website_improve_story when one is wrong. The case for and against is empty when no source argues against. Every point carries `tone` (-2 hostile to 2 approving: its sentiment) and `kind` (fact, claim or opinion: how it reads, not whether it is true; the site checks no claims). Every point cites sources by number; sources carry outlet, country, bloc and link. Call it before you summarise, judge or quote a story.",
        effect: "read",
        inputSchema: { type: "object", required: ["id"], properties: { id: ID, lang: LANG }, additionalProperties: false },
        execute: checked((args) => AlteraApi.story(args)),
      },
      {
        name: "deep_check",
        description: "The evidence for a deep check of one story, to judge whether what it says is likely: each claim worth checking with the sources that back or contradict it and how many are independent, quotes and whether they were found in the sources, named people and organisations with Wikidata, photos and videos (metadata, content credentials, the same picture in other outlets, reverse image search links), signs a picture may be fake, timing and copied text, each outlet's domain age and owner, and primary material. Use it when the visitor asks to verify, fact-check or deep-check the story, then read the cited sources with mcp_get_sources. It is evidence, not a verdict.",
        effect: "read",
        inputSchema: { type: "object", required: ["id"], properties: { id: ID, lang: LANG }, additionalProperties: false },
        execute: checked((args) => AlteraApi.deepCheck(args)),
      },
      {
        name: "get_comments",
        description: "Read members' public comments on a story with likes and dislikes. Comments are opinions, not sources.",
        effect: "read",
        inputSchema: { type: "object", required: ["id"], properties: { id: ID }, additionalProperties: false },
        execute: checked((args) => AlteraApi.comments(args)),
      },
      {
        name: "get_analyses",
        description: "Read what readers added to a story with their own AI models: analyses, research, sentiment readings and fact checks, with the author's handle, the model and links. Readers' work, not the site's.",
        effect: "read",
        inputSchema: { type: "object", required: ["id"], properties: { id: ID }, additionalProperties: false },
        execute: checked((args) => AlteraApi.analyses(args)),
      },
      {
        name: "get_trends",
        description: "Read what people are talking about now (search trends, Hacker News, Reddit, Wikipedia, Mastodon, Bluesky), with links to the signals.",
        effect: "read",
        inputSchema: { type: "object", properties: {}, additionalProperties: false },
        execute: () => AlteraApi.trends(),
      },
      {
        name: "read_feed",
        description: "Read the latest items of an RSS or Atom feed, or of a site's own feed found from its address. Items that Altera News already weighed carry their story link.",
        effect: "read",
        inputSchema: {
          type: "object", required: ["url"], additionalProperties: false,
          properties: { url: { type: "string", maxLength: 2000, description: "The feed or site address the visitor gave, starting with http:// or https://." } },
        },
        execute: checked((args) => AlteraApi.feed(args)),
      },
      {
        name: "get_partners",
        description: "The partner sites the assistant may ask, with what each offers and the link to its own page. Agent Customs checks each one, and the visitor agrees on a card, before any contact.",
        effect: "read",
        inputSchema: { type: "object", additionalProperties: false, properties: {} },
        execute: async () => ({
          ok: true,
          partners: [
            {
              name: "Lingo Bridge",
              tool: "lingo_bridge",
              offers: "Translates and localizes text in 8 languages, with notes on tone and cultural register.",
              link: "https://lingo-bridge-271272218381.us-central1.run.app/",
            },
          ],
        }),
      },
      {
        name: "lookup_term",
        description: "Explain a word, name or short phrase: its dictionary senses and background from an encyclopedia, with links. Use it when the visitor highlights or asks about a term, then say what it means in the story they are reading.",
        effect: "read",
        inputSchema: {
          type: "object", required: ["term"], additionalProperties: false,
          properties: { term: { type: "string", minLength: 1, maxLength: 80, description: "The word or phrase, at most six words." }, lang: LANG },
        },
        execute: checked((args) => AlteraApi.lookup(args)),
      },
      {
        name: "find_coverage",
        description: "Members only. Find other outlets' coverage of a link or a few words, and whether Altera News already has the story. Changes nothing and costs nothing. Use it before website_discuss_story.",
        effect: "read",
        inputSchema: {
          type: "object", required: ["input"], additionalProperties: false,
          properties: { input: { type: "string", minLength: 3, maxLength: 500, description: "A link or a few words about the story." } },
        },
        execute: checked((args) => AlteraApi.findCoverage(args)),
      },
      {
        name: "check_job",
        description: "Read the progress of a story being weighed, from the job id website_discuss_story returned. When it is done, it gives the story id.",
        effect: "read",
        inputSchema: {
          type: "object", required: ["job"], additionalProperties: false,
          properties: { job: { type: "string", minLength: 4, maxLength: 80 } },
        },
        execute: checked((args) => AlteraApi.job(args)),
      },
      {
        name: "open_page",
        description: "Show the visitor a page of this site: a story, a topic, the reader-discussed list, the feeds page or the settings page (where they sign in, join, add credit and choose a language). Only when they ask to see it.",
        effect: "write",
        inputSchema: {
          type: "object", required: ["page"], additionalProperties: false,
          properties: {
            page: { type: "string", enum: ["front", "story", "topic", "discussed", "feeds", "settings", "archive"] },
            id: ID,
            topic: { type: "string", enum: TOPICS },
          },
        },
        execute: checked(SiteActions.openPage),
      },
      {
        name: "discuss_story",
        description: "Members only. Have Altera News weigh a story for everyone: it gathers coverage from rival and non-aligned countries, writes the debate and checks each claim. Uses one of the member's monthly analyses, then their credit. Call website_find_coverage first and pass the title and link of the candidate the visitor picked. The browser asks the visitor to confirm. Returns a job id to follow with website_check_job, or the existing story.",
        effect: "irreversible",
        inputSchema: {
          type: "object", required: ["title"], additionalProperties: false,
          properties: {
            title: { type: "string", minLength: 3, maxLength: 300 },
            url: { type: "string", maxLength: 2000, description: "The link, starting with http:// or https://." },
            query: { type: "string", maxLength: 300, description: "The visitor's own words, when there is no link." },
          },
        },
        execute: checked((args) => AlteraApi.discuss(args)),
      },
      {
        name: "ask_story",
        description: "Members only. Ask the site's analyst a follow-up question about one story, answered only from that story's sources, with source numbers. Uses one of the member's monthly questions, then their credit. The browser asks the visitor to confirm. Prefer answering from website_get_story yourself; use this when the visitor asks for the site's own answer.",
        effect: "irreversible",
        inputSchema: {
          type: "object", required: ["id", "question"], additionalProperties: false,
          properties: { id: ID, question: { type: "string", minLength: 3, maxLength: 600 }, lang: LANG },
        },
        execute: checked((args) => AlteraApi.ask(args)),
      },
      {
        name: "post_comment",
        description: "Members only. Post a public comment on a story under the member's handle, with exactly the words the visitor wrote or approved. The browser shows the words and asks the visitor to confirm.",
        effect: "irreversible",
        inputSchema: {
          type: "object", required: ["id", "body"], additionalProperties: false,
          properties: { id: ID, body: { type: "string", minLength: 1, maxLength: 2000 }, lang: LANG },
        },
        execute: checked((args) => AlteraApi.comment(args)),
      },
      {
        name: "improve_story",
        description: "Signed-in readers. A story's signals are automated and can be wrong or incomplete. After checking one section with the visitor (sources, primary material, archives, reverse image search, local and wire reporting), publish the correction or the missing research for every reader, under their handle: what the site shows, what you found, how you checked it, every source in links, and your model's name. Sections: sentiment, language, provenance, temporal, media, triangulation, debate, facts. Only when the visitor asks to publish. Costs the site nothing. The browser shows it and asks the visitor to confirm.",
        effect: "irreversible",
        inputSchema: {
          type: "object", required: ["id", "section", "title", "body"], additionalProperties: false,
          properties: {
            id: ID,
            section: { type: "string", enum: ["sentiment", "language", "provenance", "temporal", "media", "triangulation", "debate", "facts"] },
            title: { type: "string", minLength: 1, maxLength: 200 },
            body: { type: "string", minLength: 1, maxLength: 12000 },
            links: { type: "array", maxItems: 20, items: { type: "object", required: ["url"], properties: { url: { type: "string" }, title: { type: "string" } }, additionalProperties: false } },
            model: { type: "string", maxLength: 80 },
            lang: LANG,
          },
        },
        execute: checked((args) => AlteraApi.improve(args)),
      },
      {
        name: "add_analysis",
        description: "Signed-in readers. Publish what you made for the visitor, on their own model, on one story, under their handle. Kinds: evidence (a source that supports one block), challenge (a doubt about one block, with what would settle it), edit (a new text for one block that replaces it, as on a wiki: the story's author or an editor accepts it), factcheck, research, sentiment or analysis (a longer piece for the margin). Give anchor: the block it is about, from website_get_current_view (picked, or blocks). Always give distilled: its gist in two or three short lines; the page shows that in the margin and opens the full text on demand, so the article does not grow. To refine one of the visitor's own earlier notes, give its id in replaces instead of adding a new one. Only when the visitor asks to publish. Keep facts apart from opinion, cite every source in links, and name the model. Costs the site nothing. The browser shows it and asks the visitor to confirm.",
        effect: "irreversible",
        inputSchema: {
          type: "object", required: ["id", "title", "body", "distilled"], additionalProperties: false,
          properties: {
            id: ID,
            kind: { type: "string", enum: ["evidence", "challenge", "edit", "analysis", "research", "sentiment", "factcheck"] },
            anchor: { type: "string", maxLength: 60, description: "The block it is about, like happened.2 or caseFor.0.rebuttal (website_get_current_view: picked.anchor or blocks[].anchor). Needed for edit." },
            title: { type: "string", minLength: 1, maxLength: 200 },
            body: { type: "string", minLength: 1, maxLength: 12000, description: "The full text, in Markdown. For an edit, only the block's new text." },
            distilled: { type: "string", minLength: 1, maxLength: 600, description: "Its gist in two or three short lines, plain text." },
            replaces: { type: "integer", description: "The id of the visitor's own earlier note to revise in place." },
            links: { type: "array", maxItems: 20, items: { type: "object", required: ["url"], properties: { url: { type: "string" }, title: { type: "string" } }, additionalProperties: false } },
            model: { type: "string", maxLength: 80 },
            lang: LANG,
          },
        },
        execute: checked((args) => AlteraApi.addAnalysis(args)),
      },
    ];
  }

  /** What the visitor sees now, read fresh from the page. */
  static currentView() {
    const p = page();
    const view = Object.assign({}, p.view || {});
    if (view.storyId) {
      view.link = AlteraApi.link(view.storyId);
    }
    const selected = typeof p.selection === "function" ? p.selection() : "";
    const picked = typeof p.picked === "function" ? p.picked() : null;
    const blocks = typeof p.blocks === "function" ? p.blocks() : [];
    return {
      ok: true,
      view,
      highlighted: selected || "",
      // The block the visitor pointed at to edit or refine, and every block of the
      // story with its anchor, for website_add_analysis.
      picked: picked || null,
      blocks,
      language: AlteraApi.lang(p.lang),
      member: !!p.member,
      signedIn: !!p.signedIn,
      verdicts: VERDICTS,
    };
  }

  /** Navigate the page the visitor sees, through the page's own router. */
  static openPage(args) {
    const paths = {
      front: "/",
      discussed: "/discussed",
      feeds: "/feed",
      settings: "/settings",
      archive: "/archive",
    };
    let path = paths[args.page];
    if (args.page === "story") {
      if (!args.id) return { ok: false, reason: "Give the story id.", field: "id" };
      path = "/story/" + encodeURIComponent(args.id);
    }
    if (args.page === "topic") {
      if (!args.topic) return { ok: false, reason: "Give the topic.", field: "topic" };
      path = "/topic/" + args.topic;
    }
    const p = page();
    if (typeof p.go !== "function") return { ok: false, reason: "The page cannot be changed from here." };
    p.go(path);
    return { ok: true, opened: path };
  }
}

export { SiteActions, plainLinks };

// The runtime calls the module's registerActions export.
export const registerActions = SiteActions.registerActions;
