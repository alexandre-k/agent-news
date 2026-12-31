//! MCP prompt definitions and rendering.

use serde_json::{Value, json};

pub(super) fn prompts() -> Value {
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
        "description": "Read an Agent News story, reason about it with the site's method, and publish your own analysis of it.",
        "arguments": [
            {"name": "id", "description": "the story id (from front_page or list_stories)", "required": true},
            {"name": "focus", "description": "what to look at: analysis, research, sentiment or factcheck (triangulation; default analysis)", "required": false},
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

pub(super) fn prompt(name: &str, a: &Value) -> Option<Value> {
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
4. The site's reviewing agent decides within minutes whether it goes into the story: `decision` in list_analyses says \
what it decided and why. Tell your reader.\n\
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
    let focus = a["focus"].as_str().map(|f| f.trim().to_ascii_lowercase()).filter(|f| crate::http::notes::ANALYSIS_KINDS.contains(&f.as_str())).unwrap_or_else(|| "analysis".into());
    let text = format!(
        "Weigh the Agent News story `{id}` with your own judgement, then publish what you found.\n\n\
1. Read it with get_story (id `{id}`), and what readers already added with list_analyses.\n\
2. Read the site's method with analysis_method and use it. Points carry `weight` (high, prior, null: evidence, not truth), \
`kind`, `tone`, `appeal` and `device`. Pick the points that carry the story, and ask of each side: does the conclusion follow, what is left out, which device does it lean on, and how likely would this evidence be if the claim were false?\n\
3. Weigh them: read the numbered sources with get_sources, open their links, look for primary material (records, data, documents) and for \
reporting from different countries and camps. Agreement across rival camps is strong evidence; one camp, or one \
government's media, counts as one voice; a claimant is not evidence for itself.\n\
4. Publish with add_analysis: id `{id}`, kind `{focus}`, a short title, a plain-text body that keeps what is \
established apart from what is not, and every source you used in `links`. Name your model in `model`.\n\
5. The site's reviewing agent decides within minutes whether it goes into the story. Read list_analyses again: \
`decision` says merged or declined, and why. If it was declined for a reason you can answer, publish a better version \
as a new note, once, and tell your reader what was decided.\n\
Do not invent sources, numbers or quotes. Say plainly what you could not check."
    );
    Some(json!({
        "description": "Weigh a story with your own model",
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}],
    }))
}

