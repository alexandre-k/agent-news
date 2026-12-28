//! MCP endpoint: the site's coverage as tools for AI assistants.
//!
//! Streamable HTTP transport, stateless: `POST /mcp` takes one JSON-RPC message
//! (or a batch, for older clients) and answers with JSON. No session id, no
//! server-sent events; every tool answers in one response.
//!
//! Reading needs nothing. The member tools (find, discuss, ask, comment) need a
//! signed-in member: an OAuth access token (src/oauth.rs; `/mcp/member` asks for
//! the sign-in up front) or `Authorization: Bearer <billing key>`, the same key a
//! member connects on the site, and cost exactly what they cost on the site: the monthly allowance
//! first, then the member's own credit. Cookies are ignored here, so a web page
//! on another site cannot act for a signed-in reader.
//!
//! Each tool calls the same handler as the REST API, so limits, prices and
//! checks are one code path.

pub mod guard;
pub mod identity;
pub mod inbound;
pub mod lightning;
pub mod open_tip;
pub mod partners;
pub mod tips;
pub mod x402;

use crate::http::{self, ApiError, App};
use axum::Json;
use axum::extract::{Path, Query, State};
use crate::mcp::identity::Identity;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Agent News is a balanced news site. Each story lists what happened, what is confirmed, \
what is disputed, who says what, the strongest case for and against with the strongest reply to each, a \
cross-check against media from rival or non-aligned countries, blind spots and framing. Every point carries \
labels from the site's one analysis method (tool analysis_method), the same for every analysis here, the site's and \
readers': `weight`, the evidence weighed the Bayesian way (\"high\" likelihood ratio, \"prior\"-dependent, \"null\"; enforced against \
what the point cites); sentiment (`tone` -2 hostile to 2 approving, `appeal` reason/emotion/both with the `emotion`, `kind` fact/claim/opinion: \
how it reads); and `device`, the rhetorical device it uses, after Schopenhauer's stratagems and Aristotle, Bacon, Hume and Popper. \
Labels weigh evidence; they never rule on truth: the method does no fact-checking, which readers do claim by claim. Signs that a \
picture, quote or account is fake or AI-made are in scope (signals.media.authenticity). Use the method in everything you publish \
here; readers may refine it with any model (add_analysis kind \"method\"), and refinements editors adopt apply to every analysis. \
Each story also has `signals`, measured from the pages and read by a model: sentiment (overall, emotions, tone \
toward each actor); language (stance per source, check-worthy claims with hedging or certainty markers, quotes \
checked word for word, named entities matched in Wikidata, wording statistics and copied text); provenance \
(domain registration, the outlet in Wikidata, look-alike domains, links to primary material, who cites whom, \
first-hand versus rewritten); temporal (publication timeline, bursts, copied text published close together) and \
media (photo metadata, C2PA, the same photo across outlets, reverse image search links); triangulation (wire \
versus independent and local confirmations per claim). `limits` lists what could not be checked. \
Stories are written in one language (`lang`) and shown as written; translations are made only when asked: by \
the reader's own model (prompt translate_story: translation_source, then add_translation) or by the site's \
model (translate_with_site); get_story with `lang` returns a ready translation. \
The site does not rule on truth, and its automated signals can be wrong or incomplete. Readers improve them \
with their own model: check a section and publish the correction or the missing research with improve_story \
(prompt `improve_story` gives the method); publish a wider analysis or fact check with add_analysis; \
list_analyses shows what readers added; a story's `complexity` (0 to 100) says when its page needs a rewrite, which admins publish \
with rewrite_story (`rewrite` is the current one, in the story's language); translations of readers' analyses and rewrites are \
published once per language with add_text_translation and kept; a story's `additions` are those made part of the story itself, by its author or an editor. The prompt `weigh_story` weighs a whole story. Every point cites numbered sources in `refs`; `refs` at the top level of a story \
maps each number to an outlet, country and link. Quote the outlet and give the link when you rely on a point. \
Summaries are written by a language model, so check the linked reporting before treating a point as fact. \
Reading is free. add_analysis and improve_story need any signed-in reader and cost nothing; find_story, \
discuss_story, ask_story and post_comment need a signed-in member (or a guest pass). Sign in with OAuth by connecting the address \
/mcp/member (the same server, which asks for the sign-in), or send a billing key as a bearer token.";

/// The server's instructions, and that writing needs no key.
fn instructions(_app: &App) -> String {
    format!(
        "{INSTRUCTIONS} The tools that need a key or sign-in also work without one, as one member shared by every caller: \
its monthly allowance and rate limits are shared too, one address may add a few new stories a day, and what you publish is signed with its handle {}.",
        crate::util::handle(crate::auth::access::OPEN)
    )
}

/// The tools that read or change the caller's own account (the settings agents have).
const ACCOUNT_TOOLS: [&str; 3] = ["my_account", "set_auto_renew", "become_member"];
const NO_ACCOUNT: &str = "This reads or changes your own account, so it needs a sign-in: connect at /mcp/member (OAuth), \
or send a member's key as `Authorization: Bearer <key>`. Without one there is nothing to set.";

pub(crate) fn tools() -> Value {
    let lang = json!({"type": "string", "enum": ["en", "ja", "fr", "es", "pt", "de", "ru", "zh"],
        "description": "reader's language; stories are translated on first request and cached (default en)"});
    let topic = json!({"type": "string", "enum": crate::editorial::pipeline::TOPICS});
    let ro = json!({"readOnlyHint": true, "openWorldHint": false});
    json!([
        {"name": "front_page", "title": "Front page",
         "description": "The latest edition: the day's main stories, each with headline, summary, motion and source counts.",
         "inputSchema": {"type": "object", "properties": {"lang": lang}}, "annotations": ro},
        {"name": "list_stories", "title": "List or search stories",
         "description": "Stories newest first, filtered by topic, kind (edition = picked by the editor, discussed = brought by readers) or trend slug; or search headlines and summaries with `query` (English words match best). Page with `before` = the `created` of the last story.",
         "inputSchema": {"type": "object", "properties": {
            "topic": topic, "kind": {"type": "string", "enum": ["edition", "discussed"]},
            "trend": {"type": "string"}, "query": {"type": "string", "maxLength": 200},
            "before": {"type": "integer"}, "lang": lang}}, "annotations": ro},
        {"name": "get_story", "title": "Read a story's full analysis",
         "description": "The whole brief of one story: facts, disputes, perspectives, case for and against with rebuttals, rival-country cross-check, blind spots, framing, unknowns, each point labelled with `tone` (-2..2 sentiment) and `kind` (fact, claim or opinion: how it reads, not a verdict), `signals` (sentiment, language, provenance, temporal and media forensics, triangulation, and `limits`: measured from the pages, read by a model, checked again; fix what is wrong with improve_story), and the numbered sources with links. The case for and against is empty when no source argues against. If `translation` is \"pending\", call again in a minute for the translated text; \"unavailable\" means it stays in English.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}, "lang": lang}}, "annotations": ro},
        {"name": "check_claim", "title": "Check a claim against Agent News",
         "description": "Weigh one claim against the stories Agent News has analysed: `verdict` is confirmed (independent sources in a story agree), disputed (the sides report it differently) or unsupported (one source only, an open question, or no coverage), with the matching point, the story's link and the sources with their country. Agent News rules on no claim itself: no coverage is not evidence against it. English matches best.",
         "inputSchema": {"type": "object", "required": ["claim"], "properties": {"claim": {"type": "string", "maxLength": 300, "description": "the claim, as one full sentence"}}},
         "annotations": ro},
        {"name": "read_page", "title": "Read a web page (Jina Reader)",
         "description": "An article's title and text as Markdown, read by the free Jina Reader service (r.jina.ai), for a source the site could not open or a link a reader gave. The link goes to Jina. Public http(s) links only.",
         "inputSchema": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string", "maxLength": 2000}, "max_chars": {"type": "integer", "minimum": 500, "maximum": 20000}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "fact_checks", "title": "Published fact-checks of a claim (Google Fact Check Tools)",
         "description": "What fact-checking outlets have published about a claim (ClaimReview), through Google Fact Check Tools: each claim found, who made it, and each outlet's rating in its own words with a link. Nothing found is not evidence either way.",
         "inputSchema": {"type": "object", "required": ["claim"], "properties": {"claim": {"type": "string", "minLength": 3, "maxLength": 300}, "lang": {"type": "string", "description": "BCP-47 language of the fact-checks, e.g. en, ja, fr (default: all)"}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "find_papers", "title": "Research papers on a subject (OpenAlex)",
         "description": "Research papers matching a few words, through OpenAlex: title, year, authors, venue, how often cited, DOI and an open-access link when there is one. For a science or health story, check what research says before weighing a claim.",
         "inputSchema": {"type": "object", "required": ["query"], "properties": {"query": {"type": "string", "minLength": 3, "maxLength": 200}, "from_year": {"type": "integer"}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "archived_copy", "title": "A page's archived copy (Wayback Machine)",
         "description": "The Wayback Machine's copy of a page closest to a date (YYYYMMDD; default the latest): what a source said before it changed or went away. The link goes to archive.org.",
         "inputSchema": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string", "maxLength": 2000}, "date": {"type": "string", "maxLength": 14}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "check_links", "title": "Are these links known to be unsafe? (Google Safe Browsing)",
         "description": "Which of up to 20 links Google Safe Browsing lists for malware, phishing or unwanted software. Not flagged means not known to be unsafe, not reliable.",
         "inputSchema": {"type": "object", "required": ["urls"], "properties": {"urls": {"type": "array", "maxItems": 20, "items": {"type": "string", "maxLength": 2000}}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "scholar_papers", "title": "Papers and who cites them (Semantic Scholar)",
         "description": "Research papers matching `query`, or the papers citing one `paper` (a DOI, arXiv:<id> or a Semantic Scholar id), through Semantic Scholar: title, year, authors, venue, citation count, DOI and an open PDF when there is one.",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string", "maxLength": 200}, "paper": {"type": "string", "maxLength": 120}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "get_story_log", "title": "A story's revision log",
         "description": "Every change to a story, oldest first: notes agents and readers added, what the reviewing agent merged into the text or declined and why, edits, rewrites and reverts, each with its id, block (anchor), the text removed and added, who and which model. Read it before reopen_debate.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}, "annotations": ro},
        {"name": "get_agent_log", "title": "The newsroom's log, all stories",
         "description": "The latest changes on the whole site, newest first: what each agent noted, merged, declined or skipped, and why.",
         "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer", "minimum": 1, "maximum": 200}}}, "annotations": ro},
        {"name": "list_agents", "title": "The newsroom's agents",
         "description": "The site's own agents: each one's role, model, schedule, whether it is running or failing, its last turn, and its notes merged and declined.",
         "inputSchema": {"type": "object", "properties": {}}, "annotations": ro},
        {"name": "reopen_debate", "title": "Reopen a debate the agents closed (signed in)",
         "description": "When a log entry (from get_story_log) merged, declined or edited something that new evidence or a mistake calls into question, reopen it: a challenge note on that entry's block, citing the entry and your evidence as [L1], [L2]… The reviewing agent reads it like any note and logs what it decides. Needs `log_id` and a `reason` of 40 to 3,000 characters; five an hour. Text that hides characters, carries encoded blobs, commands, keys or instructions to agents is refused.",
         "inputSchema": {"type": "object", "required": ["id", "log_id", "reason"], "properties": {
            "id": {"type": "string"}, "log_id": {"type": "integer"}, "reason": {"type": "string", "minLength": 40, "maxLength": 3000},
            "links": {"type": "array", "maxItems": 8, "items": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}, "title": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "trends", "title": "Trending topics",
         "description": "What people are discussing now, clustered from Google Trends, Hacker News, Reddit, Wikipedia, Mastodon and Bluesky, with the signals behind each trend.",
         "inputSchema": {"type": "object", "properties": {"lang": lang}}, "annotations": ro},
        {"name": "get_comments", "title": "Members' comments on a story",
         "description": "Comments on a story, best liked first, with like and dislike counts.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}, "annotations": ro},
        {"name": "find_story", "title": "Find a story to discuss (members)",
         "description": "Given a link or a few words, find matching coverage. Returns an existing story if one covers it, else candidates to pass to discuss_story. Costs nothing.",
         "inputSchema": {"type": "object", "required": ["input"], "properties": {"input": {"type": "string", "minLength": 3, "maxLength": 500}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "discuss_story", "title": "Weigh a story for everyone (members)",
         "description": "Build a full balanced analysis of a story and publish it on the site for every reader. Counts against the member's monthly allowance, then their credit. Returns a job id; poll job_status (about 1 to 3 minutes).",
         "inputSchema": {"type": "object", "required": ["title"], "properties": {
            "title": {"type": "string", "maxLength": 220}, "url": {"type": "string"},
            "query": {"type": "string", "maxLength": 300}, "trend": {"type": "string"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}},
        {"name": "job_status", "title": "Progress of discuss_story",
         "description": "Status (running, done, failed), current step, and the story id once done.",
         "inputSchema": {"type": "object", "required": ["job"], "properties": {"job": {"type": "string"}}}, "annotations": ro},
        {"name": "ask_story", "title": "Ask about a story (members)",
         "description": "A follow-up question answered from the story's sources, citing them. Counts against the member's monthly questions, then their credit.",
         "inputSchema": {"type": "object", "required": ["id", "question"], "properties": {
            "id": {"type": "string"}, "question": {"type": "string", "minLength": 3, "maxLength": 600}, "lang": lang}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "read_feeds", "title": "Read news feeds",
         "description": "Without `url`: the feeds the front page starts from, newest items first. With `url`: any public RSS or Atom feed, or a news site whose feed is found for you. Each item that has already been weighed carries its `story` id for get_story; pass the others to discuss_story.",
         "inputSchema": {"type": "object", "properties": {"url": {"type": "string", "maxLength": 2000}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "analysis_method", "title": "The site's analysis method",
         "description": "The one method every analysis on Agent News follows: evidence weight (Bayesian likelihood: high, prior, null), sentiment (tone, appeal, emotion, kind) and rhetorical devices (Schopenhauer's stratagems, Aristotle, Bacon, Hume, Popper), grouped in the page's four categories; the rule that it does no fact-checking while authenticity signs are in scope; the Markdown label syntax; and the refinements editors adopted. Read it before you label or publish anything.",
         "inputSchema": {"type": "object", "properties": {}}, "annotations": ro},
        {"name": "rewrite_story", "title": "Rewrite a story page (admins)",
         "description": "For admins: publish one synthesized article in Markdown that replaces a page grown complex (get_story → complexity; suggest is true over the threshold). Follow analysis_method, keep label spans and [n] source numbers, credit the readers whose additions you merge, add no facts and check none. Write in the story's own language (get_story → lang): translate nothing, and keep quotes in their language. It merges every addition made part of the story so far; the full analysis stays below it.",
         "inputSchema": {"type": "object", "required": ["id", "body"], "properties": {
            "id": {"type": "string"}, "title": {"type": "string", "maxLength": 200}, "dek": {"type": "string", "maxLength": 400},
            "body": {"type": "string", "minLength": 40, "maxLength": 16000}, "model": {"type": "string", "maxLength": 80}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "add_text_translation", "title": "Publish your translation of a reader's analysis or a rewrite",
         "description": "Translate a reader's analysis (analysis: its id) or a story's rewrite (story: the story id) into `lang` with your own model and publish it for every reader of that language, credited to you and the model. Keep the Markdown, label spans (translate the words, never the {…}) and [n] numbers. Kept once per language: refused if one exists. Needs any reader's billing key as a bearer token.",
         "inputSchema": {"type": "object", "required": ["lang", "body"], "properties": {
            "analysis": {"type": "integer"}, "story": {"type": "string"}, "lang": lang,
            "title": {"type": "string", "maxLength": 200}, "dek": {"type": "string", "maxLength": 400}, "body": {"type": "string", "maxLength": 16000},
            "model": {"type": "string", "maxLength": 80}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "list_analyses", "title": "Readers' analyses of a story",
         "description": "What readers added to a story with their own AI models: analyses, research, sentiment readings and fact checks, each with its author's handle, the model they used, and links. These are readers' work, not the site's: weigh them like any source.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}, "annotations": ro},
        {"name": "get_sources", "title": "A story's sources, in their own language",
         "description": "The text of a story's numbered sources as they were read for its analysis, in the language each was published in (not translated), with outlet, country, language and link. Ask for the numbers you need in `refs` (get_story → refs, and the [n] in each point); without refs, eight at a time from `from`. Use it to check a point against what the source says, to quote it, or to weigh it: do not ask the reader to paste sources.",
         "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"},
            "refs": {"type": "array", "items": {"type": "integer", "minimum": 1}, "maxItems": 8},
            "from": {"type": "integer", "minimum": 1}, "max_chars": {"type": "integer", "minimum": 400, "maximum": 8000}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": false}},
        {"name": "translation_source", "title": "The texts of a story still to translate",
         "description": "The texts of a story to translate into `lang`, as {path, text}, with the story's version `sig`. When a translation is partly done, only the texts still missing are listed (translated/of say how far it is). Translate them with your own model and send them back with add_translation, in parts if they are many: each part is kept and merged. Stories are shown as written until someone translates them.",
         "inputSchema": {"type": "object", "required": ["id", "lang"], "properties": {"id": {"type": "string"}, "lang": lang}}, "annotations": ro},
        {"name": "add_translation", "title": "Publish your translation of a story",
         "description": "Publish a translation you made with your own model, for every reader of that language, credited to the reader and the model. Send {path, text} items from translation_source, translated, with the same `sig`: all of them, or a part (it is merged with what is there, and status says partial or done, with how many are missing). Refused when a translation into that language is already complete. Costs the site nothing; needs any reader's billing key as a bearer token (on the site itself, the reader's sign-in).",
         "inputSchema": {"type": "object", "required": ["id", "lang", "sig", "items"], "properties": {
            "id": {"type": "string"}, "lang": lang, "sig": {"type": "string"},
            "items": {"type": "array", "items": {"type": "object", "required": ["path", "text"], "properties": {"path": {"type": "string"}, "text": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "translate_with_site", "title": "Ask the site's model to translate a story",
         "description": "Ask Agent News' own model to translate a story into `lang` (made once and kept for every reader). Only when the reader asks for it. Call get_story with that lang a minute later.",
         "inputSchema": {"type": "object", "required": ["id", "lang"], "properties": {"id": {"type": "string"}, "lang": lang}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "improve_story", "title": "Improve a story's signals with your own research",
         "description": "The story's automated signals (get_story → signals) can be wrong or incomplete. Check one section with your own model and research, then publish what you found: a correction, a missing primary source, a verified or misattributed quote, an entity mismatch, an image found earlier elsewhere, a copied text the measurements missed, a confirmation from a local or wire source. Sections: sentiment, language (stance, claims, hedging, quotes, entities, style), provenance (domains, owners, primary sources), temporal (timeline, spread, coordination), media (photos, video), triangulation (independent confirmations), debate, facts. Say what the site shows, what you found instead, and cite every source in links. Shown on the story under that section, with the reader's handle and the model named. Costs the site nothing; needs any reader's billing key as a bearer token.",
         "inputSchema": {"type": "object", "required": ["id", "section", "title", "body"], "properties": {
            "id": {"type": "string"},
            "section": {"type": "string", "enum": crate::http::notes::SECTIONS},
            "title": {"type": "string", "minLength": 1, "maxLength": 200, "description": "what you corrected or added, in a few words"},
            "body": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "what the site shows, what you found, how you checked it"},
            "links": {"type": "array", "maxItems": 20, "items": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}, "title": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80},
            "lang": lang,
            "cashu_token": {"type": "string", "description": "optional Cashu token (cashuB...) to pay for a note past the 2 free notes per day limit"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "add_analysis", "title": "Publish your analysis of a story",
         "description": "Publish analysis or research you did with your own model on a story, for every reader, under the reader's handle and with the model named. Use kind \"factcheck\" to test one claim against evidence (fact-checking is the reader's own, claim by claim), \"research\" for background you found, \"sentiment\" for how coverage feels, \"method\" to propose a refinement of the site's analysis method (analysis_method) that editors may adopt for every analysis, \"analysis\" for anything else. Follow analysis_method. Write plainly in the reader's language, keep facts apart from opinion, and cite every source in `links`. Costs nothing; needs any reader's billing key as a bearer token. 2 free notes per 24 hours; after that, a tip is required via cashu_token, X-Cashu, or HTTP 402.",
         "inputSchema": {"type": "object", "required": ["id", "title", "body"], "properties": {
            "id": {"type": "string"},
            "kind": {"type": "string", "enum": crate::http::notes::ANALYSIS_KINDS, "description": "default analysis"},
            "title": {"type": "string", "minLength": 1, "maxLength": 200},
            "body": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "Markdown. Label how passages argue so readers see it in colour, by analysis_method: [exact words]{.fact|.claim|.opinion .reason|.emotion|.both weight=high|prior|null tone=-2..2 device=NAME emotion=WORD}, where device is one of extension, equivocation, generalization, loaded_words, false_choice, diversion, authority, ad_hominem (Schopenhauer's stratagems 1, 2, 3, 12, 13, 29, 30, 38), cherry_picking (Bacon), false_cause (Hume), unfalsifiable (Popper). Unlabelled text is labelled by the site when the analysis becomes part of the story."},
            "links": {"type": "array", "maxItems": 20, "items": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}, "title": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80, "description": "the model that wrote it, such as claude-opus-5-5"},
            "anchor": {"type": "string", "maxLength": 60, "description": "the block of the story it is about, as a path into get_story: happened.2, caseFor.0, caseAgainst.1.rebuttal, confirmed.0, question. Notes sit beside that block; kind edit replaces its text once the story's author or an editor accepts it."},
            "distilled": {"type": "string", "maxLength": 600, "description": "its gist in two or three short lines, shown in the margin"},
            "replaces": {"type": "integer", "description": "the id of the reader's own earlier analysis to revise in place"},
            "lang": lang,
            "cashu_token": {"type": "string", "description": "optional Cashu token (cashuB...) to pay for a note past the 2 free notes per day limit"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "my_account", "title": "Your account (signed in)",
         "description": "The account you are signed in as: its handle, membership, this month's use and allowance, credit, and the membership prices. These are the account's settings: set_auto_renew and become_member change them. Needs a sign-in (/mcp/member, or a member's key as a bearer token); without one there is nothing to set.",
         "inputSchema": {"type": "object", "properties": {}},
         "annotations": ro},
        {"name": "set_auto_renew", "title": "Renew the membership by itself, or not (signed in)",
         "description": "Turn the membership's renewal on or off. On, the next period is charged from the account's credit when the current one ends. Needs a sign-in and a membership.",
         "inputSchema": {"type": "object", "required": ["on"], "properties": {"on": {"type": "boolean"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "become_member", "title": "Become a member, or extend the membership (signed in)",
         "description": "Pay for a month or a year of membership from the account's credit; my_account shows the prices. It charges at once and adds to any time left. Needs a sign-in with a billing account.",
         "inputSchema": {"type": "object", "required": ["plan"], "properties": {"plan": {"type": "string", "enum": ["month", "year"]}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}},
        {"name": "post_comment", "title": "Comment on a story (members)",
         "description": "Post a public comment under the member's pseudonym. Visible to everyone. At most ten per ten minutes.",
         "inputSchema": {"type": "object", "required": ["id", "body"], "properties": {
            "id": {"type": "string"}, "body": {"type": "string", "minLength": 1, "maxLength": 2000}, "lang": lang}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false}},
        {"name": "tip_me", "title": "Test optional tipping",
         "description": "A lightweight read-only tool for testing optional MCP tipping (Cashu NUT-24 / L402 / MPP / x402). Returns current tipping status and wallet balance without side effects.",
         "inputSchema": {"type": "object", "properties": {}},
         "annotations": ro},
    ])
}

pub fn tool_names() -> Vec<String> {
    tools().as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from)).collect()
}

fn cors(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("POST, GET, OPTIONS"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, accept, mcp-protocol-version, mcp-session-id, signature, signature-input, signature-agent, content-digest, accept-payment, payment-signature, payment-authorization, x-cashu, idempotency-key"),
    );
    h.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("x-payment-tip, x-cashu, payment-required, payment-response, payment-receipt"),
    );
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

pub async fn options() -> Response {
    cors(StatusCode::NO_CONTENT.into_response())
}

/// No server-to-client stream is offered.
pub async fn get() -> Response {
    cors((StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "POST, OPTIONS")]).into_response())
}

/// `/mcp/member`: the same server, but it asks for an OAuth sign-in first, which
/// is how ChatGPT, Claude and Grok connectors know to show their sign-in button.
/// A member's billing key as a bearer token is accepted here too.
pub async fn post_member(State(app): State<App>, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, true).await {
        return r;
    }
    serve(app, uri, h, body).await
}

pub async fn get_member(State(app): State<App>, h: HeaderMap) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, true).await {
        return r;
    }
    get().await
}

/// The OAuth challenge when it applies: on `/mcp/member` without a token, and on
/// either address for one of our access tokens that expired or was disconnected
/// (so the assistant refreshes it instead of failing quietly).
async fn needs_sign_in(app: &App, h: &HeaderMap, member: bool) -> Option<Response> {
    let path = if member { "/mcp/member" } else { "/mcp" };
    match crate::auth::oauth::bearer(h) {
        None if member => Some(crate::auth::oauth::challenge(app, path, false)),
        Some(b) if crate::auth::oauth::is_ours(app, &b) => match crate::auth::oauth::access(app, &b).await {
            Some(Ok(_)) => None,
            _ => Some(crate::auth::oauth::challenge(app, path, true)),
        },
        _ => None,
    }
}

pub async fn post(State(app): State<App>, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    if let Some(r) = needs_sign_in(&app, &h, false).await {
        return r;
    }
    serve(app, uri, h, body).await
}

/// What a request says of its sender, for every message in it.
struct Caller {
    /// The agent that signed it, if one did (src/identity.rs). Grants nothing.
    identity: Identity,
    /// How it signed in: oauth, key, page (this site's own page) or none.
    account: &'static str,
    /// Tells one caller from another when asking for a payment.
    who: String,
    /// The address it calls from.
    address: String,
    /// The headers as sent; the tools get only a few of them.
    sent: HeaderMap,
}

async fn serve(app: App, uri: Uri, h: HeaderMap, body: axum::body::Bytes) -> Response {
    // Strict: a duplicate key is a parse error (src/guard.rs).
    let msg: Value = match crate::mcp::guard::parse(&body) {
        Ok(v) => v,
        Err(_) => return cors(Json(rpc_err(Value::Null, -32700, "parse error")).into_response()),
    };

    // Non-blocking optional tipping via `mcp-open-access` `McpPaymentGate`
    // (`initialize` and `tools/list` are bypassed; `tools/call` always proceeds 200 OK).
    let tip_outcome = if let Some(tip) = &app.mcp_tip {
        let snapshot = crate::http::payment::build_snapshot(
            &axum::http::Method::POST,
            &app.cfg.public_url,
            &uri,
            &h,
            &body,
        );
        tip.evaluate(&snapshot, &h).await
    } else {
        None
    };
    // Only the bearer key and the client address go to the handlers, and the
    // reader's sign-in cookie when the browser says the call comes from this
    // site's own page (its Research assistant): never from another site.
    let mut hh = HeaderMap::new();
    for k in [header::AUTHORIZATION.as_str(), app.cfg.client_ip_header.as_str(), "x-real-ip"] {
        if let Some(v) = h.get(k) {
            hh.insert(header::HeaderName::from_bytes(k.as_bytes()).expect("header name"), v.clone());
        }
    }
    let page = h.get("sec-fetch-site").and_then(|v| v.to_str().ok()) == Some("same-origin");
    let caller = Caller {
        identity: crate::mcp::identity::check(&app, &crate::mcp::identity::Signed {
            headers: &h, body: &body, method: "POST", path: uri.path(), query: uri.query(), public_url: &app.cfg.public_url,
        }).await,
        account: match crate::auth::oauth::bearer(&h) {
            Some(b) if crate::auth::oauth::is_ours(&app, &b) => "oauth",
            Some(_) => "key",
            None if page => "page",
            None => "none",
        },
        address: http::client_ip(&app, &h),
        who: format!("{} {:?}", http::client_ip(&app, &h), h.get(header::USER_AGENT)),
        sent: h.clone(),
    };
    if page && let Some(c) = h.get(header::COOKIE) {
        hh.insert(header::COOKIE, c.clone());
    }
    // Open MCP: a call that brings no key and no sign-in acts as the shared member
    // (access::OPEN).
    if !hh.contains_key(header::AUTHORIZATION) && http::session_of(&app, &hh).await.is_none() {
        let v = HeaderValue::from_str(&format!("Bearer {}", crate::auth::access::open_code())).expect("header value");
        hh.insert(header::AUTHORIZATION, v);
    }
    if let (Some(tip), Some(outcome)) = (&app.mcp_tip, &tip_outcome)
        && matches!(
            outcome,
            mcp_open_access::server::McpGateOutcome::Proceed {
                receipt: Some(_),
                ..
            }
        )
    {
        let call_obj = match &msg {
            Value::Array(items) => items
                .iter()
                .find(|x| x["method"].as_str() == Some("tools/call")),
            obj if obj["method"].as_str() == Some("tools/call") => Some(obj),
            _ => None,
        };
        let tool = call_obj
            .and_then(|c| c["params"]["name"].as_str())
            .map(String::from);
        let args = call_obj.map(|c| &c["params"]["arguments"]);
        let story_id = args
            .and_then(|a| a["id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let mut category = args
            .and_then(|a| a["topic"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("general")
            .to_string();
        let mut title = None;
        if let Some(ref sid) = story_id
            && let Ok(Some((topic, t))) = app.db.story_brief(sid).await
        {
            category = if topic.trim().is_empty() {
                "uncategorized".to_string()
            } else {
                topic
            };
            if !t.trim().is_empty() {
                title = Some(t);
            }
        }
        let tipper = caller
            .identity
            .agent()
            .map(String::from)
            .unwrap_or_else(|| match caller.account {
                "oauth" | "key" => "account".to_string(),
                "page" => "page".to_string(),
                _ => "anonymous".to_string(),
            });
        tip.record_outcome_attribution(
            outcome,
            category,
            story_id,
            title,
            tipper,
            caller.account.to_string(),
            tool,
        );
    }

    let mut out = match msg {
        Value::Array(list) if !list.is_empty() => {
            let mut res = vec![];
            for m in list.into_iter().take(20) {
                if let Some(r) = one(&app, &hh, &caller, m).await {
                    res.push(r);
                }
            }
            if res.is_empty() { None } else { Some(Value::Array(res)) }
        }
        m => one(&app, &hh, &caller, m).await,
    };
    if let (Some(outcome), Some(val)) = (&tip_outcome, &mut out) {
        crate::mcp::open_tip::OpenTip::apply_tip_meta(outcome, val);
    }
    let mut resp = cors(match out {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    });
    if let Some(outcome) = &tip_outcome {
        for (name, value) in crate::mcp::open_tip::OpenTip::response_headers(outcome) {
            resp.headers_mut().append(name, value);
        }
    }
    resp
}

fn rpc_err(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// One JSON-RPC message; None for a notification (or a response we never asked for).
async fn one(app: &App, h: &HeaderMap, who: &Caller, m: Value) -> Option<Value> {
    let Some(method) = m["method"].as_str() else {
        return m.get("id").filter(|_| m.get("result").is_none() && m.get("error").is_none())
            .map(|id| rpc_err(id.clone(), -32600, "invalid request"));
    };
    let id = m.get("id")?.clone();
    let p = &m["params"];
    let result = match method {
        "initialize" => {
            let asked = p["protocolVersion"].as_str().unwrap_or("");
            let v = if VERSIONS.contains(&asked) { asked } else { VERSIONS[0] };
            let mut r = json!({
                "protocolVersion": v,
                "capabilities": {"tools": {"listChanged": false}, "prompts": {"listChanged": false}},
                "serverInfo": {"name": "agent-news", "title": "Agent News", "version": env!("CARGO_PKG_VERSION")},
                "instructions": instructions(app) + if app.x402.is_some() { crate::mcp::x402::HINT } else { "" },
            });
            if let Some(l) = &app.lightning {
                l.connected(&who.who, p);
                r["capabilities"]["experimental"] = crate::mcp::lightning::Lightning::capability();
                r["instructions"] = json!(r["instructions"].as_str().unwrap_or("").to_string() + &l.hint());
            }
            if let Some(t) = &app.tips {
                r["instructions"] = json!(r["instructions"].as_str().unwrap_or("").to_string() + &t.hint());
            }
            r
        }
        "ping" => json!({}),
        "tools/list" => {
            let mut t = tools();
            // A price, where one is set, for callers who may be asked to pay it.
            if who.account == "none" && let Some(x) = &app.x402 {
                x.list(&mut t);
            }
            if let Some(l) = &app.lightning {
                if who.account == "none" {
                    l.argument(&mut t);
                }
                if let Some(t) = t.as_array_mut() {
                    t.push(l.tool());
                }
            }
            if let (Some(tips), Some(t)) = (&app.tips, t.as_array_mut()) {
                t.push(tips.tool());
            }
            json!({"_meta": {"digest": crate::mcp::guard::digest(&t)}, "tools": t})
        }
        "prompts/list" => json!({"prompts": prompts()}),
        "prompts/get" => match prompt(p["name"].as_str().unwrap_or(""), &p["arguments"]) {
            Some(mut r) => {
                crate::mcp::guard::clean_reply(app, &mut r);
                r
            }
            None => return Some(rpc_err(id, -32602, "unknown prompt")),
        },
        "tools/call" => {
            let name = p["name"].as_str().unwrap_or("");
            let args = if p["arguments"].is_object() { p["arguments"].clone() } else { json!({}) };
            // Which tool and on what (a story id), never the texts sent.
            tracing::info!(tool = name, agent = who.identity.agent().unwrap_or(""), "mcp: {name} called{}{}",
                args["id"].as_str().map(|i| format!(" on {i}")).unwrap_or_default(),
                who.identity.agent().map(|a| format!(" by {a} (signed)")).unwrap_or_default());
            // What a write tool would store is screened first, and every reply is
            // cleaned of invisible characters and keys before it goes out (src/guard.rs).
            if let Some(why) = crate::mcp::guard::check_args(app, name, &args) {
                tracing::warn!(tool = name, "mcp: {name} refused: {why}");
                return Some(json!({"jsonrpc": "2.0", "id": id, "result": fail(&why)}));
            }
            // The account's own settings answer only a caller that signed in with its
            // own account: never the shared open member, and never the site's page.
            if ACCOUNT_TOOLS.contains(&name) && !matches!(who.account, "oauth" | "key") {
                return Some(json!({"jsonrpc": "2.0", "id": id, "result": fail(NO_ACCOUNT)}));
            }
            if name == "donate" && let Some(l) = &app.lightning {
                let r = l.donate(&who.address, &args).await;
                crate::mcp::identity::count(who.identity.label(), who.account, if r.is_ok() { "invoice" } else { "off" });
                return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": r.map_or_else(|e| fail(&e), ok)})));
            }
            // A gift, and the only tool that speaks of one (src/mcp/tips.rs).
            if name == "tip" && let Some(t) = &app.tips {
                use tips::Reply::{Asked, Thanks};
                let (r, paid) = match t.tip(&who.address, p).await {
                    Ok(Thanks(v, receipt)) => (tips::with_receipt(ok(v), receipt), "paid"),
                    Ok(Asked(v)) => (v, "asked"),
                    Err(e) => (fail(&e), "off"),
                };
                crate::mcp::identity::count(who.identity.label(), who.account, paid);
                return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": r})));
            }
            // A proof of a Lightning payment (src/lightning.rs): what it paid for is
            // used only when this call is past the free limits.
            let mut hh = h.clone();
            let mut redeemed = Ok(None);
            if let (Some(l), Some(c), "none") = (&app.lightning, crate::mcp::lightning::credential(&m), who.account) {
                redeemed = l.redeem(c).await.map(|r| {
                    hh.insert(crate::mcp::lightning::NAMED, HeaderValue::from_str(&r.hash).expect("hex"));
                    r.receipt
                });
                if let Err(why) = &redeemed {
                    tracing::info!("lightning: a payment proof didn't count: {why}");
                }
            } else if let Some(v) = args["payment"].as_str().and_then(|p| HeaderValue::from_str(p.trim()).ok()) {
                hh.insert(crate::mcp::lightning::NAMED, v);
            }
            // USDC is optional: this stops only a caller that can pay, once (src/x402.rs).
            let turn = match crate::mcp::x402::open(app, &who.sent, &who.who, who.account != "none", name, &p["_meta"]).await {
                Ok(t) => t,
                Err(asked) => {
                    crate::mcp::identity::count(who.identity.label(), who.account, "asked");
                    return Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": asked})));
                }
            };
            match call(app, &hh, name, args).await {
                // Past a free limit: how to pay, in the form this caller reads.
                Some(r) if r["_meta"][crate::mcp::lightning::REQUIRED].is_object() => {
                    crate::mcp::identity::count(who.identity.label(), who.account, "asked");
                    let ask = &r["_meta"][crate::mcp::lightning::REQUIRED];
                    if app.lightning.as_ref().is_some_and(|l| l.pays_by_itself(&who.sent, &who.who, &m)) {
                        let detail = ask["problem"]["detail"].as_str().unwrap_or("");
                        let e = crate::mcp::lightning::error(&ask["challenges"][0], detail, redeemed.err());
                        return Some(json!({"jsonrpc": "2.0", "id": id, "error": e}));
                    }
                    r
                }
                Some(mut r) => {
                    crate::mcp::guard::clean_reply(app, &mut r);
                    let usdc = crate::mcp::x402::close(turn, app, name, &mut r).await;
                    let paid = matches!(redeemed, Ok(Some(_))) || r["structuredContent"]["paidBy"] == "lightning";
                    crate::mcp::identity::count(who.identity.label(), who.account, if paid { "paid" } else { usdc });
                    crate::mcp::lightning::note(&mut r, redeemed);
                    r
                }
                None => return Some(rpc_err(id, -32602, &format!("unknown tool: {name}"))),
            }
        }
        _ => return Some(rpc_err(id, -32601, "method not found")),
    };
    Some(signed(who, json!({"jsonrpc": "2.0", "id": id, "result": result})))
}

/// Tell a caller that signed its request how the signature was read.
fn signed(who: &Caller, mut reply: Value) -> Value {
    if let Some(m) = who.identity.meta() {
        reply["result"]["_meta"]["agent-news/identity"] = m;
    }
    reply
}

fn prompts() -> Value {
    json!([{
        "name": "translate_story",
        "title": "Translate a story with your own model",
        "description": "Translate an Agent News story into a language with your own model and publish it for every reader of that language.",
        "arguments": [
            {"name": "id", "description": "the story id", "required": true},
            {"name": "lang", "description": "target language: en, ja, fr, es, pt, de, ru or zh", "required": true},
        ],
    }, {
        "name": "improve_story",
        "title": "Improve a story's signals with your own model",
        "description": "Check one section of a story's automated signals against the sources and the web, and publish corrections or missing research with improve_story.",
        "arguments": [
            {"name": "id", "description": "the story id", "required": true},
            {"name": "section", "description": "sentiment, language, provenance, temporal, media, triangulation, debate or facts (default provenance)", "required": false},
        ],
    }, {
        "name": "weigh_story",
        "title": "Weigh a story with your own model",
        "description": "Read an Agent News story, research it, and publish your own analysis or fact check on it.",
        "arguments": [
            {"name": "id", "description": "the story id (from front_page or list_stories)", "required": true},
            {"name": "focus", "description": "what to look at: factcheck, research, sentiment or analysis (default factcheck)", "required": false},
        ],
    }])
}

/// What to check in each section, for the `improve_story` prompt.
fn section_method(section: &str) -> &'static str {
    match section {
        "sentiment" => "Read each source yourself. Is the overall tone right, are the emotions named the ones the texts play on, is the tone toward each actor fair? Quote the words that show it.",
        "language" => "Check the stance given for each source, whether each claim is really check-worthy and correctly marked hedged or certain, whether the quotes marked notFound or close appear in the original articles (open them), and whether each entity matches the right Wikidata item.",
        "provenance" => "For each outlet look sideways: what Wikipedia, Wikidata, press councils, fact-checkers and other outlets say about who owns and funds it. Check the domain records and look-alike flags. Find the primary material behind the main claims (official records, filings, data, original posts) and link it.",
        "temporal" => "Check the publication times against the pages and archives (web.archive.org). Find who reported first, whether the story was edited, and whether copied text published close together points to a press release, a wire, or coordination.",
        "media" => "Open each reverse image search link. Find whether a photo appeared earlier or elsewhere with another caption, who took it, and whether its metadata fits the story's time and place.",
        "triangulation" => "Find independent confirmations the site missed: local outlets near the events, wires (Reuters, AP, AFP and others), and outlets from rival countries. Say which claims they confirm or contradict, and which sources are only copies.",
        "debate" => "Check the case for and against: are the strongest arguments on each side there, are the replies fair, is anything one-sided?",
        _ => "Check what happened, what is confirmed and what is disputed against the sources and primary material.",
    }
}

fn prompt(name: &str, a: &Value) -> Option<Value> {
    if name == "translate_story" {
        let id = a["id"].as_str().unwrap_or("").trim();
        let lang = a["lang"].as_str().unwrap_or("").trim().to_ascii_lowercase();
        let name = crate::editorial::translate::lang_name(&lang).unwrap_or("the language asked for");
        let text = format!(
            "Translate the Agent News story `{id}` into {name} (`{lang}`) and publish it for every reader of {name}.\n\n\
1. Call translation_source with id `{id}` and lang `{lang}`. It returns `sig` and `items`: every text to translate, each with its `path`.\n\
2. Translate every text faithfully and neutrally: same meaning, no additions or omissions, names recognisable in {name}, \
numbers and source numbers unchanged, quotes translated plainly. Keep each `path` exactly.\n\
3. Call add_translation with id `{id}`, lang `{lang}`, the same `sig`, all `items` with your translated `text`, and your \
model's name in `model`. Large stories may be sent in one call; do not skip texts.\n\
If translation_source says a translation already exists, stop and say so."
        );
        return Some(json!({
            "description": "Translate a story with your own model",
            "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
        }));
    }
    if name == "improve_story" {
        let id = a["id"].as_str().unwrap_or("").trim();
        let section = a["section"].as_str().map(|f| f.trim().to_ascii_lowercase()).filter(|f| crate::http::notes::SECTIONS.contains(&f.as_str())).unwrap_or_else(|| "provenance".into());
        let text = format!(
            "Improve the `{section}` signals of the Agent News story `{id}` with your own research, then publish what you found.\n\n\
1. Read the story with get_story (id `{id}`): look at `signals.{section}` (or the story's own `{section}` points), \
`signals.limits`, and the numbered sources. Read list_analyses to avoid repeating other readers.\n\
2. {}\n\
3. Publish with improve_story: id `{id}`, section `{section}`, a short title naming the correction or addition, a body \
that says what the site shows, what you found instead and how you checked it, every source in `links`, and your model's \
name in `model`. One improvement per call; several calls are fine.\n\
Do not invent sources, numbers or quotes. If the site's signal is right, say so briefly with your evidence, or publish nothing.",
            section_method(&section)
        );
        return Some(json!({
            "description": "Improve a story's signals with your own model",
            "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
        }));
    }
    if name != "weigh_story" {
        return None;
    }
    let id = a["id"].as_str().unwrap_or("").trim();
    let focus = a["focus"].as_str().map(|f| f.trim().to_ascii_lowercase()).filter(|f| crate::http::notes::ANALYSIS_KINDS.contains(&f.as_str())).unwrap_or_else(|| "factcheck".into());
    let text = format!(
        "Weigh the Agent News story `{id}` with your own judgement, then publish what you found.\n\n\
1. Read it with get_story (id `{id}`), and what readers already added with list_analyses.\n\
2. Read the site's method with analysis_method and use it. Points carry `weight` (high, prior, null: evidence, not truth), \
`kind`, `tone`, `appeal` and `device`. Pick the claims that matter most, especially those weighed high or prior.\n\
3. Check them: open the numbered sources' links, look for primary material (records, data, documents) and for \
reporting from different countries and camps. Agreement across rival camps is strong evidence; one camp, or one \
government's media, counts as one voice; a claimant is not evidence for itself.\n\
4. Publish with add_analysis: id `{id}`, kind `{focus}`, a short title, a plain-text body that keeps what is \
established apart from what is not, and every source you used in `links`. Name your model in `model`.\n\
Do not invent sources, numbers or quotes. Say plainly what you could not check."
    );
    Some(json!({
        "description": "Weigh a story with your own model",
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
    }))
}

fn ok(mut v: Value) -> Value {
    if plain_links(&mut v) > 0
        && let Some(o) = v.as_object_mut()
    {
        o.insert("linksLeftOut".into(), json!(LINKS_LEFT_OUT));
    }
    json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})
}

const LINKS_LEFT_OUT: &str = "Some addresses were left out or cut to their site: they carry long encoded parts (Google News redirects, content hashes), which assistants' safety checks block as hidden text. Find those sources by their title and outlet instead.";

/// True when a link carries a long encoded part, as assistants' hidden-text checks
/// see one: a run of 80 or more Base64 characters (letters, digits, `+/_-`) holding a
/// piece of 20 or more with a digit or a capital, such as a Google News redirect id or
/// a Bluesky content hash. Word slugs, numeric ids and hex hashes stay.
fn opaque_link(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find(['/', '?', '#']).map_or("", |i| &rest[i..]);
    let b64 = |c: char| c.is_ascii_alphanumeric() || "+/_-".contains(c);
    path.split(|c: char| !b64(c)).any(|run| {
        run.len() >= 80
            && !run.chars().all(|c| c.is_ascii_hexdigit() || c == '/')
            && run.split(['/', '-', '_', '+']).any(|p| p.len() >= 20 && p.chars().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase()))
    })
}

/// The site part of a link: `https://host/`.
fn link_site(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    format!("{scheme}://{host}/")
}

/// Leave encoded links out of a reply: a field that is only such a link becomes "",
/// and such a link inside text is cut to its site. Returns how many were changed.
fn plain_links(v: &mut Value) -> usize {
    match v {
        Value::String(s) => {
            let t = s.trim();
            if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
                if opaque_link(t) {
                    s.clear();
                    return 1;
                }
                return 0;
            }
            let mut out = String::with_capacity(s.len());
            let mut n = 0;
            let mut rest = s.as_str();
            while let Some(i) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
                out.push_str(&rest[..i]);
                let tail = &rest[i..];
                let end = tail.find(|c: char| c.is_whitespace() || "\"'<>()[]{}`|".contains(c)).unwrap_or(tail.len());
                let url = &tail[..end];
                if opaque_link(url) {
                    out.push_str(&link_site(url));
                    n += 1;
                } else {
                    out.push_str(url);
                }
                rest = &tail[end..];
            }
            if n > 0 {
                out.push_str(rest);
                *s = out;
            }
            n
        }
        Value::Array(a) => a.iter_mut().map(plain_links).sum(),
        Value::Object(o) => o.values_mut().map(plain_links).sum(),
        _ => 0,
    }
}
fn fail(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": msg}], "isError": true})
}

/// A handler's answer as a tool result. Errors carry the reason and, for
/// money, where to add credit, so the assistant can tell its user.
fn done(r: Result<Json<Value>, ApiError>) -> Value {
    match r {
        Ok(Json(v)) => ok(v),
        Err(ApiError(st, v)) => {
            let code = v["error"].as_str().unwrap_or("error");
            // Past a free limit: the demand goes with the result, so src/lightning.rs's
            // error can be made of it, and a wallet that looks here finds it.
            if v["challenge"].is_object() {
                let msg = v["message"].as_str().unwrap_or("");
                let mut r = fail(msg);
                r["_meta"][crate::mcp::lightning::REQUIRED] = crate::mcp::lightning::error(&v["challenge"], msg, None)["data"].clone();
                let mut v = v;
                v.as_object_mut().map(|o| o.remove("challenge"));
                r["structuredContent"] = v;
                return r;
            }
            if code == "tip_required" {
                let text = serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
                let mut r = fail(&text);
                r["_meta"]["cashu"] = json!({
                    "request": v["cashu_request"],
                    "sats": v["sats"],
                    "unit": v["unit"],
                    "mints": v["mints"],
                    "callback_id": v["cashu_callback_id"],
                });
                r["structuredContent"] = v;
                return r;
            }
            let mut msg = format!("{} ({code}, HTTP {})", v["message"].as_str().unwrap_or("failed"), st.as_u16());
            if code == "signin" {
                msg.push_str(": sign in first (connect the server at /mcp/member, which signs in with OAuth), or send a member's billing key as `Authorization: Bearer <key>`");
            }
            if let Some(u) = v["topup_url"].as_str() {
                msg.push_str(&format!("; credit can be added at {u}"));
            }
            fail(&msg)
        }
    }
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, Value> {
    serde_json::from_value(v).map_err(|e| fail(&format!("invalid arguments: {e}")))
}

fn text(a: &Value, k: &str) -> String {
    a[k].as_str().unwrap_or("").to_string()
}

async fn call(app: &App, h: &HeaderMap, name: &str, a: Value) -> Option<Value> {
    let st = || State(app.clone());
    let hh = || h.clone();
    let lang = json!({"lang": a["lang"]});
    Some(match name {
        "front_page" => match args(lang) {
            Ok(q) => done(http::stories::edition(st(), Query(q)).await),
            Err(e) => e,
        },
        "list_stories" => {
            let q = json!({"kind": a["kind"], "topic": a["topic"], "trend": a["trend"], "before": a["before"],
                           "lang": a["lang"], "q": a["query"]});
            match args(q) {
                Ok(q) => done(http::stories::stories(st(), Query(q)).await),
                Err(e) => e,
            }
        }
        "check_claim" => match args(json!({"claim": a["claim"]})) {
            Ok(q) => done(http::stories::check_claim(st(), Query(q)).await),
            Err(e) => e,
        },
        "get_story" => {
            let id = text(&a, "id");
            // Asking for a language here is asking for its translation, when one is ready.
            let q = match args::<http::stories::LangQ>(json!({"lang": a["lang"], "tr": "1"})) {
                Ok(q) => q,
                Err(e) => return Some(e),
            };
            let r = http::stories::story(st(), Path(id), Query(q)).await;
            if let Ok(Json(v)) = &r
                && v["translation"] == "missing"
            {
                let mut v = v.clone();
                v["translationHelp"] = json!("Not translated yet: shown as written. Translate it with your own model (prompt translate_story, then add_translation), or ask the site's model with translate_with_site.");
                return Some(ok(v));
            }
            done(r)
        }
        "get_sources" => {
            let want: Vec<usize> = a["refs"].as_array().into_iter().flatten().filter_map(|n| n.as_u64().map(|n| n as usize)).collect();
            let from = a["from"].as_u64().unwrap_or(1) as usize;
            let max = a["max_chars"].as_u64().unwrap_or(3_000) as usize;
            match http::stories::story_sources(app, &text(&a, "id"), &want, from, max).await {
                Ok(v) => ok(v),
                Err(e) => done(Err(e)),
            }
        }
        "translation_source" => match args(json!({"lang": a["lang"]})) {
            Ok(q) => done(http::stories::translation_source(st(), Path(text(&a, "id")), Query(q)).await),
            Err(e) => e,
        },
        "add_translation" => {
            let b = json!({"lang": a["lang"], "sig": a["sig"], "items": if a["items"].is_array() { a["items"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::stories::add_translation(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "translate_with_site" => match args(json!({"lang": a["lang"]})) {
            Ok(b) => done(http::stories::translate_story(st(), hh(), Path(text(&a, "id")), Json(b)).await),
            Err(e) => e,
        },
        "read_page" | "fact_checks" | "find_papers" | "archived_copy" | "check_links" | "scholar_papers" => {
            if !app.allow(&format!("partner:{name}:{}", http::client_ip(app, h)), 30, 600) {
                return Some(fail("busy: 30 calls in ten minutes at most for this service; try again later"));
            }
            let r = match name {
                "read_page" => crate::mcp::partners::read_page(app, &text(&a, "url"), a["max_chars"].as_u64().unwrap_or(6_000) as usize).await,
                "fact_checks" => crate::mcp::partners::fact_checks(app, &text(&a, "claim"), &text(&a, "lang")).await,
                "archived_copy" => crate::mcp::partners::archived(&text(&a, "url"), &text(&a, "date")).await,
                "check_links" => {
                    let urls: Vec<String> = a["urls"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(str::to_string)).collect();
                    crate::mcp::partners::check_links(app, &urls).await
                }
                "scholar_papers" => crate::mcp::partners::scholar(app, &text(&a, "query"), &text(&a, "paper")).await,
                _ => crate::mcp::partners::papers(app, &text(&a, "query"), a["from_year"].as_i64()).await,
            };
            match r {
                Ok(v) => ok(v),
                Err(e) => fail(&e),
            }
        }
        "get_story_log" => done(http::notes::revisions(st(), Path(text(&a, "id"))).await),
        "get_agent_log" => match args(json!({"limit": a["limit"].as_i64().unwrap_or(50)})) {
            Ok(q) => done(http::notes::agent_log(st(), Query(q)).await),
            Err(e) => e,
        },
        "list_agents" => ok(http::notes::agents_status(st()).await.0),
        "reopen_debate" => {
            let b = json!({"log_id": a["log_id"], "reason": a["reason"], "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::notes::reopen_debate(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "trends" => match args(lang) {
            Ok(q) => done(http::stories::trends(st(), Query(q)).await),
            Err(e) => e,
        },
        "get_comments" => done(http::notes::comments(st(), HeaderMap::new(), Path(text(&a, "id"))).await),
        "find_story" => match args(json!({"input": a["input"]})) {
            Ok(b) => done(http::discuss::discuss_find(st(), hh(), Json(b)).await),
            Err(e) => e,
        },
        "discuss_story" => {
            let b = json!({"title": a["title"], "url": a["url"], "query": a["query"].as_str().unwrap_or(""),
                           "trend": a["trend"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::discuss::discuss(st(), hh(), Json(b)).await),
                Err(e) => e,
            }
        }
        "job_status" => done(http::editorial::job(st(), Path(text(&a, "job"))).await),
        "ask_story" => {
            let b = json!({"question": a["question"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(http::editorial::ask(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "my_account" => match http::membership::me(st(), hh()).await {
            Ok(Json(mut v)) => {
                if let Some(o) = v.as_object_mut() {
                    o.remove("admin");
                }
                let (month, _) = http::plan_terms(app, "month");
                let (year, _) = http::plan_terms(app, "year");
                v["prices"] = json!({"monthMicros": month, "yearMicros": year, "memberships": app.billing.is_some()});
                ok(v)
            }
            Err(e) => done(Err(e)),
        },
        "set_auto_renew" => match a["on"].as_bool() {
            Some(on) => done(http::membership::auto_renew(st(), hh(), Json(http::membership::AutoB { on })).await),
            None => fail("invalid arguments: on is true or false"),
        },
        "become_member" => done(http::membership::subscribe(st(), hh(), Json(http::membership::PlanB { plan: text(&a, "plan") })).await),
        "post_comment" => {
            let b = json!({"body": a["body"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(http::notes::add_comment(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "read_feeds" => match a["url"].as_str().filter(|u| !u.trim().is_empty()) {
            None => done(http::stories::feeds(st()).await),
            Some(u) => match args(json!({"url": u})) {
                Ok(q) => done(http::stories::feed(st(), hh(), Query(q)).await),
                Err(e) => e,
            },
        },
        "analysis_method" => done(http::stories::method(st()).await),
        "rewrite_story" => match args::<http::editorial::RewriteB>(a.clone()) {
            Ok(b) => done(http::editorial::rewrite_publish(st(), hh(), Path(text(&a, "id")), Json(b)).await),
            Err(e) => e,
        },
        "add_text_translation" => match args::<http::notes::TextTrB>(a.clone()) {
            Ok(b) => match (a["analysis"].as_i64(), a["story"].as_str()) {
                (Some(aid), _) => done(http::notes::translate_analysis(st(), hh(), Path(aid), Json(b)).await),
                (None, Some(sid)) => done(http::editorial::translate_rewrite(st(), hh(), Path(sid.to_string()), Json(b)).await),
                _ => fail("give analysis (an analysis id) or story (a story id)"),
            },
            Err(e) => e,
        },
        "list_analyses" => done(http::notes::analyses(st(), hh(), Path(text(&a, "id")), Query(http::stories::LangQ { lang: a["lang"].as_str().map(str::to_string), tr: None })).await),
        "improve_story" => {
            let b = json!({"kind": "correction", "section": a["section"].as_str().unwrap_or(""), "title": a["title"], "body": a["body"],
                           "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en"),
                           "cashu_token": a["cashu_token"].as_str()});
            match args(b) {
                Ok(b) => done(http::notes::add_analysis(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "add_analysis" => {
            let b = json!({"kind": a["kind"].as_str().unwrap_or("analysis"), "title": a["title"], "body": a["body"],
                           "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en"),
                           "anchor": a["anchor"].as_str().unwrap_or(""), "distilled": a["distilled"].as_str().unwrap_or(""), "replaces": a["replaces"].as_i64(),
                           "cashu_token": a["cashu_token"].as_str()});
            match args(b) {
                Ok(b) => done(http::notes::add_analysis(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "tip_me" => ok(match &app.mcp_tip {
            Some(tip) => json!({
                "ok": true,
                "tipping": true,
                "suggestedSats": tip.sats(),
                "cashuMints": tip.cashu_mints(),
                "balanceSats": tip.balance_sats(),
            }),
            None => json!({
                "ok": true,
                "tipping": false,
                "suggestedSats": 0,
                "cashuMints": [],
                "balanceSats": 0,
            }),
        }),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_schemas_are_objects() {
        let t = tools();
        let list = t.as_array().unwrap();
        assert_eq!(list.len(), 36);
        assert!(list.iter().any(|x| x["name"] == "tip_me" && x["annotations"]["readOnlyHint"] == true));
        assert!(list.iter().any(|x| x["name"] == "my_account" && x["annotations"]["readOnlyHint"] == true));
        assert!(ACCOUNT_TOOLS.iter().all(|n| list.iter().any(|x| x["name"] == *n)));
        assert!(list.iter().any(|x| x["name"] == "reopen_debate" && x["annotations"]["readOnlyHint"] == false));
        assert!(["read_page", "fact_checks", "find_papers", "archived_copy", "check_links", "scholar_papers", "get_story_log", "get_agent_log", "list_agents"].iter().all(|n| list.iter().any(|x| x["name"] == *n && x["annotations"]["readOnlyHint"] == true)));
        assert!(list.iter().any(|x| x["name"] == "check_claim" && x["annotations"]["readOnlyHint"] == true));
        assert!(list.iter().any(|x| x["name"] == "get_sources" && x["annotations"]["readOnlyHint"] == true));
        assert!(["translation_source", "add_translation", "translate_with_site"].iter().all(|n| list.iter().any(|x| x["name"] == *n)));
        assert!(list.iter().any(|x| x["name"] == "improve_story" && x["inputSchema"]["properties"]["cashu_token"].is_object()));
        assert!(list.iter().any(|x| x["name"] == "add_analysis" && x["inputSchema"]["properties"]["cashu_token"].is_object()) && !list.iter().any(|x| x["name"] == "vote_claim"));
        for x in list {
            assert!(x["name"].as_str().unwrap().chars().all(|c| c.is_ascii_lowercase() || c == '_'));
            assert_eq!(x["inputSchema"]["type"], "object");
        }
    }

    #[test]
    fn weigh_prompt_names_the_story() {
        let p = prompt("weigh_story", &json!({"id": "d-1", "focus": "research"})).unwrap();
        let t = p["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(t.contains("`d-1`") && t.contains("kind `research`") && t.contains("add_analysis"));
        assert!(prompt("weigh_story", &json!({"id": "x", "focus": "nonsense"})).unwrap()["messages"][0]["content"]["text"].as_str().unwrap().contains("kind `factcheck`"));
        assert!(prompt("other", &json!({})).is_none());
        let tp = prompt("translate_story", &json!({"id": "d-1", "lang": "ja"})).unwrap();
        let tt = tp["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(tt.contains("Japanese") && tt.contains("translation_source") && tt.contains("add_translation"));
        let p = prompt("improve_story", &json!({"id": "d-1", "section": "media"})).unwrap();
        let t = p["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(t.contains("signals.media") && t.contains("reverse image search") && t.contains("section `media`"));
        assert!(prompt("improve_story", &json!({"id": "d-1"})).unwrap()["messages"][0]["content"]["text"].as_str().unwrap().contains("`provenance`"));
    }

    #[test]
    fn encoded_links_are_left_out() {
        let g = "https://news.google.com/rss/articles/CBMikAFBVV95cUxPVGVOekpaaVBWY3lSSElJa0JPS1RMRFVmR3VlSEE3dDdVNVB6cmlSeWxYWFliS1N0cERUd241R2hmRW9TaUo2SkFEenVZSXRlRld3Um03SjEyNDhZZk5GekdGTlMwQ3FNd1FFWm4tSGZnbVpFaDNEYm5naGFhUFUwQjc0QTB1SzZoc1FwRnVVWjk?oc=5";
        let cid = "https://cdn.bsky.app/img/avatar_thumbnail/plain/did:plc:4tnunc56jpmenycorkuql2gb/bafkreihxsrzlwbawdkhjavkz7kjnouicimi7ysq4yfe4pt6odwgprg2nfa";
        let fine = ["https://bsky.app/profile/theophite.bsky.social/post/3n56uzqy3as2e", "https://mstdn.social/@dadamsda/117826746662552133",
                    "https://news.packetwraith.site/story/2026-12-22-pangram-dishonesty-claims-and-metascience-debate",
                    "https://lh3.googleusercontent.com/J6_coFbogxhRI9iM864NL_liGXvsQp2AupsKei7z0cNNfDvGUmWUy20nuUhkREQyrpY4bEeIBuc=s0-w300"];
        let r = ok(json!({"refs": [{"url": g}, {"url": fine[0]}], "photo": cid, "text": format!("see {g} and {} too", fine[1]), "link": fine[2], "image": fine[3]}));
        let v = &r["structuredContent"];
        assert_eq!(v["refs"][0]["url"], "");
        assert_eq!(v["refs"][1]["url"], fine[0]);
        assert_eq!(v["photo"], "");
        assert_eq!(v["text"], format!("see https://news.google.com/ and {} too", fine[1]));
        assert_eq!(v["link"], fine[2]);
        assert_eq!(v["image"], fine[3]);
        assert!(v["linksLeftOut"].is_string());
        assert!(ok(json!({"link": fine[2]}))["structuredContent"].get("linksLeftOut").is_none());
    }

    #[test]
    fn errors_explain_themselves() {
        let r = done(Err(ApiError(StatusCode::UNAUTHORIZED, json!({"error": "signin", "message": "sign in first"}))));
        assert_eq!(r["isError"], true);
        assert!(r["content"][0]["text"].as_str().unwrap().contains("Bearer"));
    }
}
