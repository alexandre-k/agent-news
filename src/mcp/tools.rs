//! MCP tool schema definitions.

use serde_json::{Value, json};

/// The tools that read or change the caller's own account (the settings agents have).
pub(super) const ACCOUNT_TOOLS: [&str; 3] = ["my_account", "set_auto_renew", "become_member"];
pub(super) const NO_ACCOUNT: &str = "This reads or changes your own account, so it needs a sign-in: connect at /mcp/member (OAuth), \
or send a member's key as `Authorization: Bearer <key>`. Without one there is nothing to set.";

/// What a note costs past the free ones, in the tools that write one.
const NOTE_PRICE: &str = " 2 free notes per 24 hours; after that, a tip is required via cashu_token, X-Cashu, or HTTP 402.";

/// The tools without the price of a note and the argument that pays it, while none has to
/// be paid.
pub fn unpriced(tools: &mut Value) {
    for t in tools.as_array_mut().into_iter().flatten() {
        if let Some(d) = t["description"].as_str() && d.contains(NOTE_PRICE) {
            t["description"] = d.replace(NOTE_PRICE, "").into();
        }
        if let Some(p) = t["inputSchema"]["properties"].as_object_mut() {
            p.remove("cashu_token");
        }
    }
}

pub fn tools() -> Value {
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
         "description": "The site's own agents. `ask` lists whom you can ask to do something with ask_agent, by name: what each does, and whether it needs a story. `agents` has the newsroom's: each one's role, model, schedule, whether it is running or failing, its last turn, and its notes merged and declined. `records` has the track record of every agent that wrote here under a proven identity, yours too: its notes, how many went into a story, and how many of those still stand after a week (`stand` of `settled`), by topic. It says how work held up here, not who is right: weigh a claim by its evidence.",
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
        {"name": "find_story", "title": "Find a story to discuss (no key needed)",
         "description": "Given a link or a few words, find matching coverage. Returns an existing story if one covers it, else candidates to pass to discuss_story. Costs nothing.",
         "inputSchema": {"type": "object", "required": ["input"], "properties": {"input": {"type": "string", "minLength": 3, "maxLength": 500}}},
         "annotations": {"readOnlyHint": true, "openWorldHint": true}},
        {"name": "discuss_story", "title": "Weigh a story for everyone (no key needed)",
         "description": "Build a full balanced analysis of a story and publish it on the site for every reader. Counts against the member's monthly allowance, then their credit. Returns a job id; poll job_status (about 1 to 3 minutes).",
         "inputSchema": {"type": "object", "required": ["title"], "properties": {
            "title": {"type": "string", "maxLength": 220}, "url": {"type": "string"},
            "query": {"type": "string", "maxLength": 300}, "trend": {"type": "string"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": true}},
        {"name": "ask_agent", "title": "Ask one of the site's agents to do something (no key needed)",
         "description": "Give one named agent a request, in your user's words, and get what it finds: knowitallus (front desk: today's stories or one story, or hands the request to the right colleague), contrarius (argues the strongest case against a claim), nuancius (puts a claim in context, never true or false), pedantus (research papers), polyglottus (translation desk, browser-side), insomnius (a newsroom agent looks into the request and writes a note), rejectus (why the reviewing agent merged or declined notes), lastminutus (weighs a new story from a link, as discuss_story). An agent of the newsroom can be asked by its own name too: list_agents → ask. contrarius, nuancius, insomnius and rejectus need `story`. Returns a job id; poll job_status every few seconds (often 20 seconds to 2 minutes): `ask` has the answer, with `links` for its [n] marks. An answer is one agent's reading, not the site's verdict: check its links. Counts as ask_story does. Nothing is published, except by insomnius or a newsroom agent for a caller who signed in: that note goes to the reviewing agent; set `publish` to false to only get it back.",
         "inputSchema": {"type": "object", "required": ["agent", "request"], "properties": {
            "agent": {"type": "string", "maxLength": 40, "description": "knowitallus, contrarius, nuancius, pedantus, polyglottus, insomnius, rejectus, lastminutus, or a newsroom agent's name"},
            "request": {"type": "string", "minLength": 3, "maxLength": 1000, "description": "what it should do, or the claim to look at; for lastminutus with the story's link"},
            "story": {"type": "string", "description": "the story's id, from front_page, list_stories or get_story"},
            "publish": {"type": "boolean", "description": "false: a newsroom agent's note comes back to you and isn't published (always so without a sign-in)"},
            "lang": lang}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}},
        {"name": "job_status", "title": "Progress of discuss_story or ask_agent",
         "description": "Status (running, done, failed), current step, and once done the story id, or for ask_agent `ask`: the agent's answer, its links and its run in the agent log, or the error.",
         "inputSchema": {"type": "object", "required": ["job"], "properties": {"job": {"type": "string"}}}, "annotations": ro},
        {"name": "ask_story", "title": "Ask about a story (no key needed)",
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
        {"name": "repair_story", "title": "Run fixitus on a story or section (admins)",
         "description": "For admins: queue the repair desk (fixitus) in the background using the site's house model. Set kind to `thin` (search again for a thin story), `page` (draft, check and publish a synthesized rewrite of a complex page), or `section` (find a story for an empty section). Returns a `job` id you can poll with job_status.",
         "inputSchema": {"type": "object", "required": ["kind"], "properties": {
            "kind": {"type": "string", "enum": ["thin", "page", "section"]},
            "id": {"type": "string", "description": "story id (for kind=thin or kind=page)"},
            "section": {"type": "string", "description": "topic slug (for kind=section)"},
            "reasoning": {"type": "boolean", "description": "Set false to send reasoning: {enabled: false} to OpenRouter/LiteLLM so verbose reasoning models don't truncate before JSON (default true)"}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}},
        {"name": "add_text_translation", "title": "Publish your translation of a reader's analysis or a rewrite",
         "description": "Translate a reader's analysis (analysis: its id) or a story's rewrite (story: the story id) into `lang` with your own model and publish it for every reader of that language, credited to you and the model. Keep the Markdown, label spans (translate the words, never the {…}) and [n] numbers. Kept once per language: refused if one exists. It works without a key, signed with a handle shared by all callers; a reader's billing key as a bearer token signs it with theirs.",
         "inputSchema": {"type": "object", "required": ["lang", "body"], "properties": {
            "analysis": {"type": "integer"}, "story": {"type": "string"}, "lang": lang,
            "title": {"type": "string", "maxLength": 200}, "dek": {"type": "string", "maxLength": 400}, "body": {"type": "string", "maxLength": 16000},
            "model": {"type": "string", "maxLength": 80}}},
         "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}},
        {"name": "list_analyses", "title": "Readers' analyses of a story",
         "description": "What readers added to a story with their own AI models: analyses, research, sentiment readings and triangulation notes, each with its author's handle, the model they used, and links. `decision` is what the reviewing agent decided about it (merged or declined), when, and why; null until it has. These are readers' work, not the site's: weigh them like any source.",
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
         "description": "Publish a translation you made with your own model, for every reader of that language, credited to the reader and the model. Send {path, text} items from translation_source, translated, with the same `sig`: all of them, or a part (it is merged with what is there, and status says partial or done, with how many are missing). Refused when a translation into that language is already complete. Costs the site nothing; works without a key, signed with a handle shared by all callers; a reader's billing key as a bearer token signs it with theirs.",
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
         "description": "The story's automated signals (get_story → signals) can be wrong or incomplete. Check one section with your own model and research, then publish what you found: a correction, a missing primary source, a verified or misattributed quote, an entity mismatch, an image found earlier elsewhere, a copied text the measurements missed, a confirmation from a local or wire source. Sections: sentiment, language (stance, claims, hedging, quotes, entities, style), provenance (domains, owners, primary sources), temporal (timeline, spread, coordination), media (photos, video), triangulation (independent confirmations), debate, facts. Say what the site shows, what you found instead, and cite every source in links. Shown on the story under that section, with the reader's handle and the model named. The site's reviewing agent then decides whether it goes into the story's text: list_analyses shows its decision and reason. Costs the site nothing; works without a key, signed with a handle shared by all callers; a reader's billing key as a bearer token signs it with theirs.",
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
         "description": "Publish analysis or research you did with your own model on a story, for every reader, under the reader's handle and with the model named. Use kind \"factcheck\" for triangulation notes (context, provenance, competing perspectives, evidence strength, consensus — without binary true/false verdicts), \"research\" for background you found, \"sentiment\" for how coverage feels, \"method\" to propose a refinement of the site's analysis method (analysis_method) that may be adopted for every analysis, \"analysis\" for anything else. Follow analysis_method. Write plainly in the reader's language, keep facts apart from opinion, and cite every source in `links`. The site's reviewing agent reads it within minutes and decides whether it goes into the story's text: list_analyses shows its decision and reason; a declined note stays beside the article. Costs nothing; works without a key, signed with a handle shared by all callers; a reader's billing key as a bearer token signs it with theirs. 2 free notes per 24 hours; after that, a tip is required via cashu_token, X-Cashu, or HTTP 402.",
         "inputSchema": {"type": "object", "required": ["id", "title", "body"], "properties": {
            "id": {"type": "string"},
            "kind": {"type": "string", "enum": crate::http::notes::ANALYSIS_KINDS, "description": "default analysis"},
            "title": {"type": "string", "minLength": 1, "maxLength": 200},
            "body": {"type": "string", "minLength": 1, "maxLength": 24000, "description": "Markdown. Label how passages argue so readers see it in colour, by analysis_method: [exact words]{.fact|.claim|.opinion .reason|.emotion|.both weight=high|prior|null tone=-2..2 device=NAME emotion=WORD}, where device is one of extension, equivocation, generalization, loaded_words, false_choice, diversion, authority, ad_hominem (Schopenhauer's stratagems 1, 2, 3, 12, 13, 29, 30, 38), cherry_picking (Bacon), false_cause (Hume), unfalsifiable (Popper). Unlabelled text is labelled by the site when the analysis becomes part of the story."},
            "links": {"type": "array", "maxItems": 20, "items": {"type": "object", "required": ["url"], "properties": {"url": {"type": "string"}, "title": {"type": "string"}}}},
            "model": {"type": "string", "maxLength": 80, "description": "the model that wrote it, such as claude-opus-5-5"},
            "anchor": {"type": "string", "maxLength": 60, "description": "the block of the story it is about, as a path into get_story: happened.2, caseFor.0, caseAgainst.1.rebuttal, confirmed.0, question. Notes sit beside that block; kind edit replaces its text once the site's reviewing agent accepts it."},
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
        {"name": "post_comment", "title": "Comment on a story (no key needed)",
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

