//! Building one story: plan → find coverage (including rival-country press) →
//! read it → weigh it in two passes → keep only links that were really found.
//!
//! 1. plan (fast model): neutral headline, topic, where the story comes from,
//!    search words, who the parties are.
//! 2. gather (no model): GDELT / SearXNG / Brave: general coverage, then the same
//!    search restricted to each rival country's outlets (rivals.rs), then blogs,
//!    official pages and forums; deduplicated, at most 3 per site.
//! 3. read (no model): first ~1,600 characters of each page, never stored.
//! 4. weigh A (big model): what happened, what is confirmed (by independent or
//!    opposing sources), what is disputed and by whom, each party's view, open
//!    questions, the debate motion.
//! 5. weigh B (big model): the strongest case for and against the motion, each
//!    point paired with its strongest rebuttal; the rival press cross-check; what
//!    each side leaves out.
//!    Both passes also label each point: its sentiment (`tone`, -2 hostile to 2
//!    approving, read from its wording) and its kind (`kind`: "fact" when it reads
//!    as a plain, checkable statement of what happened, "claim" when it is one
//!    party's assertion, "opinion" for judgements and predictions). The page
//!    highlights text by these labels. They say how a point reads, not whether it
//!    is true: no claim is fact-checked here, which would cost a model pass per
//!    story. Readers check claims with their own models over MCP (`add_analysis`).
//!    Every label follows the site's one method (rhetoric.rs `METHOD`): evidence
//!    weighed the Bayesian way (`weight`, enforced against what a point cites),
//!    sentiment, and rhetorical devices after Schopenhauer.
//! 6. normalise: every point carries `refs` (numbers into `refs[]`), and every ref
//!    is a search hit or the reader's link, so every link on the page is real.
//!
//! Two model passes after the plan, because llm-gateway caps a reply at 4,096 tokens.
//! Stories keep headlines, links and summaries in our own words, never article text.

use crate::http::App;
use crate::llm::{LlmErr, Payer};
use crate::crawl::rivals;
use crate::crawl::search::{self, Hit, Query};
use crate::editorial::signals;
use crate::util;
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const TOPICS: &[&str] = &[
    "world", "politics", "economy", "security", "tech", "science", "climate", "health", "society", "crypto",
];

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Seed {
    pub title: String,
    pub url: Option<String>,
    pub query: String,
    pub topic: String,
    pub trend: String,
    /// Extra context (trend signals, the snippet that suggested the story).
    pub context: String,
    /// The language to write the story in (a site language code).
    pub lang: String,
    /// Preferred origin country (from round-robin or candidate), if any.
    #[serde(default)]
    pub origin_country: String,
}

pub type Progress<'a> = &'a (dyn Fn(&str) + Send + Sync);

#[derive(Debug)]
pub enum BuildErr {
    Llm(LlmErr),
    NoSources,
    /// The story was built but could not be saved.
    Save(String),
    /// A retry of the countries that failed found nothing new: no model was asked.
    NothingNew(String),
}

impl std::fmt::Display for BuildErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildErr::Llm(e) => write!(f, "{e}"),
            BuildErr::NoSources => write!(f, "no coverage found for this story"),
            BuildErr::Save(e) => write!(f, "could not save the story: {e}"),
            BuildErr::NothingNew(e) => write!(f, "{e}"),
        }
    }
}

impl From<LlmErr> for BuildErr {
    fn from(e: LlmErr) -> Self {
        BuildErr::Llm(e)
    }
}

/// GDELT language names and html lang codes → our codes.
pub fn lang_code(s: &str) -> String {
    let k = s.trim().to_lowercase();
    let k = k.split(['-', '_']).next().unwrap_or("");
    match k {
        "english" | "en" => "en",
        "japanese" | "ja" | "jp" => "ja",
        "french" | "fr" => "fr",
        "spanish" | "es" => "es",
        "portuguese" | "pt" => "pt",
        "german" | "de" => "de",
        "russian" | "ru" => "ru",
        "chinese" | "zh" | "cn" => "zh",
        "persian" | "farsi" | "fa" => "fa",
        "arabic" | "ar" => "ar",
        "korean" | "ko" => "ko",
        "hebrew" | "he" | "iw" => "he",
        "turkish" | "tr" => "tr",
        "hindi" | "hi" => "hi",
        "ukrainian" | "uk" => "uk",
        "italian" | "it" => "it",
        "urdu" | "ur" => "ur",
        "" => "",
        other => return other.chars().take(3).collect(),
    }
    .to_string()
}

const PLAN_SYS: &str = "You are the desk editor of a strictly balanced news service. \
Given a story lead, return JSON only: {\"headline\": neutral English headline (no loaded words), \
\"topic\": one of world|politics|economy|security|tech|science|climate|health|society|crypto, \
\"origin\": {\"country\": the country whose government, companies or press the story is mainly from (English name, or \"global\")}, \
\"query\": 3 to 6 English keywords that find coverage of this exact story in a news index (names, places, the event; no dates, no quotes), \
\"web\": up to 3 web searches for primary material: official statements, company advisories, research papers, expert blogs, forum threads, \
\"parties\": up to 5 actors whose side must be heard, \
\"lens\": how to research it: \"geopolitical\" when governments, countries or their press would see it differently \
(conflict, diplomacy, elections, sanctions, trade, national policy), otherwise \"case\" (a technology, a science result, a company, \
a market, health, a local matter: where it is read the same in every country and the sides are not nations), \
\"angles\": for a \"case\" story, 3 to 5 perspectives this very case needs heard (for example the researchers, the company, \
independent experts, critics, users or practitioners), each {\"who\": a short name, \"query\": 3 to 6 keywords that find their own \
coverage or writing, \"web\": one web search for their own material (papers, advisories, docs, blogs, forums, mailing lists), \
\"lang\": the code of the language their material is mostly in, usually \"en\"}; [] for a geopolitical story, \
\"extraRivals\": for a geopolitical story, up to 2 more countries whose press would see this very differently (English names), or []";

/// The plan prompt, asking for the keywords in each search language too.
fn plan_sys(langs: &[String]) -> String {
    let other: Vec<&str> = langs.iter().map(String::as_str).filter(|l| *l != "en").collect();
    if other.is_empty() {
        return format!("{PLAN_SYS}}}.");
    }
    format!(
        "{PLAN_SYS}, \
\"queries\": an object with the same keywords as the local press would write them, one entry per language code: {} \
(names in their usual local spelling and script; for zh use simplified Chinese; for hi use Devanagari)}}.",
        other.join(", ")
    )
}

/// Whether the plan researches the story case by case (perspectives) rather than
/// by country (rival presses).
fn by_case(plan: &Value) -> bool {
    plan["lens"].as_str().is_some_and(|l| l.eq_ignore_ascii_case("case")) && !angles_of(plan).is_empty()
}

/// The plan's perspectives for a case-by-case story: (who, news keywords, web search, language).
fn angles_of(plan: &Value) -> Vec<(String, String, String, String)> {
    plan["angles"].as_array().into_iter().flatten().take(5).filter_map(|a| {
        let who = util::clip(s(&a["who"]).trim(), 60);
        let q = util::clip(s(&a["query"]).trim(), 160);
        if who.is_empty() || q.is_empty() {
            return None;
        }
        let lang = lang_code(&s(&a["lang"]));
        Some((who, q, util::clip(s(&a["web"]).trim(), 200), if lang.is_empty() { "en".into() } else { lang }))
    }).collect()
}

/// The plan: the model reads the lead and the coverage found first, and says how
/// to research the story (by country or case by case), its origin, parties and keywords.
async fn make_plan(app: &App, seed: &Seed, srcs: &[Src], payer: &Payer, ck: &Ck<'_>) -> Result<Value, BuildErr> {
    let cfg = &app.cfg;
    ck.doing(json!({"what": "model", "pass": "plan", "model": app.llm.route(&cfg.model_fast), "sources": srcs.len()}));
    let found: String = srcs.iter().take(14).map(|s| format!("- {} ({})\n", s.hit.title, s.hit.domain())).collect();
    let lead = format!(
        "Lead: {}\nLink: {}\nContext: {}\nHeadlines found so far:\n{found}",
        seed.title,
        seed.url.as_deref().unwrap_or("none"),
        util::clip(&seed.context, 1_500)
    );
    let plan = app.llm.json(payer, &cfg.model_fast, &plan_sys(&app.search.langs()), &lead, 1_600).await?;
    tracing::info!("plan: lens {} ({} perspectives) for {}", s(&plan["lens"]), angles_of(&plan).len(), util::clip(&seed.title, 80));
    Ok(plan)
}

/// Each perspective's own coverage and material: its news, in its language, and
/// one web search; a few from each, so every perspective is heard.
async fn search_angles(app: &App, angles: &[(String, String, String, String)]) -> (Vec<Bucket>, HashMap<String, String>, Vec<String>) {
    let runs = angles.iter().map(|(who, q, web, lang)| async move {
        let nq = Query { q: q.clone(), country: None, span: "1m".into(), lang: (lang != "en").then(|| lang.clone()), native: (lang != "en").then(|| q.clone()) };
        let ((news, e1), (webs, e2)) = futures_util::join!(app.search.news(&nq, 5), async {
            if web.is_empty() { (vec![], vec![]) } else { app.search.web(web, 4).await }
        });
        (who, news, webs, e1.into_iter().chain(e2).map(|e| format!("{who}: {e}")).collect::<Vec<_>>())
    });
    let mut buckets = vec![];
    let mut from = HashMap::new();
    let mut errors = vec![];
    for (who, news, webs, e) in futures_util::future::join_all(runs).await {
        for h in news.iter().chain(webs.iter()) {
            from.entry(h.url.clone()).or_insert_with(|| who.clone());
        }
        // Their own material first (papers, advisories, forums), then the press about them.
        buckets.push((webs, false, 2));
        buckets.push((news, false, 1));
        errors.extend(e);
    }
    (buckets, from, errors)
}

/// Keywords for one language from the plan, when the plan gave some.
fn native(plan: &Value, lang: &str) -> Option<String> {
    plan["queries"][lang].as_str().map(str::trim).filter(|q| !q.is_empty() && lang != "en").map(str::to_string)
}

const WEIGH_A_SYS: &str = "You are an adversarial, scrupulously balanced news analyst preparing a debate brief. \
You get numbered sources from outlets in several countries, including countries rival to where the story comes from. \
Rules: write in English and in your own words; outside \"quotes\", never copy more than 12 words from a source; \
every point cites the numbers of the sources it rests on in \"refs\"; a point from your own background knowledge gets \"refs\": [] and must be general context only; \
\"confirmed\" means reported consistently by sources that do not share a side (different countries or opposing camps), otherwise it is \"disputed\"; \
state-owned outlets speak for their government: say so in \"by\"; \
never invent sources, numbers or quotes. \
Label every point with \"weight\", \"tone\", \"kind\", \"appeal\" (with \"emotion\") and \"device\" by the method below. \
\"quotes\" gives up to 2 passages that the point rests on, copied word for word from the cited sources in their own language (8 to 30 words each, no translation), \
as [{\"ref\": n, \"text\": \"...\", \"gloss\": \"...\"}], where \"gloss\" is a literal translation of that passage into the language you write in, \
given only when the source is in another language; [] when no passage fits. Prefer passages from sources in other languages and from rival countries. Return JSON only.";

const WEIGH_A_SHAPE: &str = r#"{
 "title": "neutral headline",
 "dek": "one-sentence summary",
 "question": "the debatable motion at the heart of the story, as a yes/no question",
 "sources": [{"n": 1, "outlet": "outlet name", "type": "news|official|blog|social|forum|research", "state": false}],
 "happened": [{"text": "", "refs": [1], "weight": "high|prior|null", "tone": 0, "kind": "fact|claim|opinion", "device": "", "quotes": [{"ref": 1, "text": "the source's own words, in its language"}]}],
 "confirmed": [{"text": "", "refs": [1, 4], "weight": "high", "tone": 0, "kind": "fact"}],
 "disputed": [{"text": "the contested claim", "tone": 0, "kind": "claim", "claims": [{"by": "who", "says": "their version", "refs": [2], "weight": "prior", "appeal": "reason|emotion|both", "emotion": "", "tone": -1, "kind": "claim", "device": "loaded_words", "quotes": [{"ref": 2, "text": "their words as printed"}]}]}],
 "perspectives": [{"who": "party", "view": "their position", "refs": [3], "weight": "prior", "appeal": "reason|emotion|both", "emotion": "", "tone": 1, "kind": "opinion", "device": "", "quotes": []}],
 "unknowns": [{"text": "what nobody has established yet", "refs": [], "tone": 0, "kind": "fact"}],
 "why": {"text": "why this matters, for whom", "refs": []}
}"#;

const WEIGH_B_SYS: &str = "You are moderating a debate between rival camps about a news story, using only the numbered sources. \
Make the strongest honest case on each side, then the strongest rebuttal to each point, so a reader sees where each argument breaks. \
Then cross-check: for each source from a rival or non-aligned country, say whether it agrees with, differs from, or contradicts the origin country's account, and how. \
Rules: English, your own words, outside \"quotes\" at most 12 words quoted from any source; every point cites source numbers in \"refs\"; \
a point that rests on no source gets \"refs\": []; label state-owned outlets as the government's position; never invent facts. \
\"framing\" has one entry for every numbered source. Its \"tone\" is the article's own sentiment, read from its wording and emphasis, \
toward the story's central actor or development (named in \"toward\"): -2 hostile or alarmed, -1 critical or worried, 0 neutral or matter-of-fact, \
1 sympathetic or hopeful, 2 approving or celebratory. Tone is not truth: a calm article can be wrong and an angry one right. \
\"appeal\" and \"emotion\" of a framing entry follow the method below. \
Label every argument and rebuttal with \"weight\", \"tone\", \"kind\", \"appeal\" (with \"emotion\") and \"device\" by the method below. \
\"quotes\" gives up to 2 passages that the point rests on, copied word for word from the cited sources in their own language (8 to 30 words each, no translation), \
as [{\"ref\": n, \"text\": \"...\", \"gloss\": \"...\"}], where \"gloss\" is a literal translation of that passage into the language you write in, \
given only when the source is in another language; [] when no passage fits. Prefer passages from sources in other languages and from rival countries. Return JSON only.";

const WEIGH_B_SHAPE: &str = r#"{
 "caseFor": [{"text": "argument for the motion", "by": "who argues it", "refs": [1], "weight": "prior", "appeal": "reason|emotion|both", "emotion": "", "tone": 1, "kind": "claim", "device": "", "quotes": [{"ref": 1, "text": "the source's own words"}], "rebuttal": {"text": "strongest reply", "by": "who", "refs": [5], "weight": "high", "appeal": "reason", "emotion": "", "tone": -1, "kind": "fact", "device": "", "quotes": []}}],
 "caseAgainst": [{"text": "argument against", "by": "", "refs": [], "weight": "null", "appeal": "emotion", "emotion": "fear", "tone": -2, "kind": "opinion", "rebuttal": {"text": "", "by": "", "refs": [], "appeal": "both", "emotion": "anger", "tone": 0, "kind": "claim"}}],
 "crossCheck": [{"ref": 5, "stance": "agrees|differs|contradicts", "says": "what this outlet reports or claims differently"}],
 "crossVerdict": "one paragraph: what survives the cross-check, what does not",
 "blindSpots": [{"side": "which camp or outlet group", "omits": "what it leaves out", "refs": [2]}],
 "framing": [{"ref": 3, "angle": "how this outlet frames the story", "tone": 0, "toward": "who or what that tone is about", "appeal": "reason|emotion|both", "emotion": ""}]
}"#;

const NARRATIVE_SYS: &str = "You are a wire-service reporter writing a clear, detailed, strictly objective news report from the numbered sources only. \
Tell the full story in chronological, cohesive prose so a reader understands exactly what the story is about without having to piece together bullet points. \
Include concrete, verifiable details from the sources: exact dates, locations, named actors, numbers, thresholds, legal or institutional mechanisms, official actions, and relevant prior events. \
Retain ONLY objective, source-backed elements: attribute every position or statement to the named party or document, avoid editorializing, loaded adjectives, speculation (e.g. 'could signal', 'raises concerns'), and unattributed claims. \
Write in English in your own words (outside \"quotes\", never copy more than 12 words from any source). \
Every paragraph must cite the numbers of the sources it rests on in \"refs\". Never invent facts, numbers, or quotes. \
\"quotes\" gives up to 2 short verbatim passages from the cited sources in their own language (8 to 30 words each) with \"gloss\" in English when the source is in another language, or [] when none fits. Return JSON only.";

const NARRATIVE_SHAPE: &str = r#"{
 "narrative": [
  {"heading": "short factual subheading (optional for opening lead)", "text": "a cohesive 3-5 sentence paragraph detailing concrete facts, timeline, actors, figures, and attributed actions", "refs": [1, 2], "quotes": [{"ref": 1, "text": "verbatim passage", "gloss": ""}]}
 ]
}"#;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct Src {
    hit: Hit,
    excerpt: String,
    /// Dates, byline, picture, links and longer text, when the page was read.
    page: Option<search::PageMeta>,
    site_name: String,
    rival: bool,
    origin: bool,
    from_reader: bool,
    /// Its page was asked for already (read or not): a resumed build does not ask again.
    #[serde(default)]
    tried: bool,
    /// For a story researched case by case: the perspective whose search found it.
    #[serde(default)]
    angle: String,
}

/// One bucket of search results: (hits, every hit counts as rival press, how many to take
/// per round). Country searches set false: a hit is rival by its own outlet's country.
type Bucket = (Vec<Hit>, bool, usize);

/// Add sources from the buckets, taking a few from each in turn so every camp is
/// represented before any gets more, up to `max` in all; no repeats, at most
/// three from one site.
fn pick(picked: &mut Vec<Src>, buckets: &[Bucket], rivals: &[String], max: usize) {
    let mut seen_url: HashSet<String> = picked.iter().map(|s| s.hit.url.clone()).collect();
    let mut per_site: HashMap<String, usize> = HashMap::new();
    for s in picked.iter() {
        *per_site.entry(s.hit.domain()).or_default() += 1;
    }
    let mut idx = vec![0usize; buckets.len()];
    loop {
        let mut progressed = false;
        for (b, (hits, is_rival, take)) in buckets.iter().enumerate() {
            let mut took = 0;
            while idx[b] < hits.len() && took < *take && picked.len() < max {
                let h = &hits[idx[b]];
                idx[b] += 1;
                let site = h.domain();
                if site.is_empty() || search::is_shortener(&site) || !seen_url.insert(h.url.clone()) || per_site.get(&site).copied().unwrap_or(0) >= 3 {
                    continue;
                }
                *per_site.entry(site).or_default() += 1;
                let country = rivals::canon(&h.country);
                picked.push(Src {
                    hit: h.clone(),
                    excerpt: h.snippet.clone(),
                    page: None,
                    site_name: String::new(),
                    rival: *is_rival || (!country.is_empty() && rivals.contains(&country)),
                    origin: false,
                    from_reader: false,
                    tried: false,
                    angle: String::new(),
                });
                took += 1;
                progressed = true;
            }
        }
        if !progressed || picked.len() >= max {
            break;
        }
    }
}

/// How each country's search went, kept in the build (state.countries): "ok" with
/// how many it found, "none" (it answered, with nothing), or "failed" (every
/// backend failed for it). A failed country is searched again by the next stage
/// that searches, and by a later retry of the story's countries.
fn note_country(state: &mut Value, c: &str, hits: usize, errors: &[String]) {
    if !state["countries"].is_object() {
        state["countries"] = json!({});
    }
    let status = if hits > 0 { "ok" } else if errors.is_empty() { "none" } else { "failed" };
    state["countries"][c] = json!({"status": status, "hits": hits, "error": errors.first().map(|e| util::clip(e, 200)), "at": crate::now()});
}

/// Countries whose last search failed.
fn failed_countries(state: &Value) -> Vec<String> {
    let mut v: Vec<String> = state["countries"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, o)| o["status"] == "failed")
        .map(|(c, _)| c.clone())
        .collect();
    v.sort();
    v
}

/// Search each country's own press (in its language, with the plan's keywords
/// in that language when there is a plan), noting how each went.
async fn search_countries(app: &App, query: &str, countries: &[String], plan: Option<&Value>, per: usize, state: &mut Value) -> (Vec<Bucket>, Vec<String>) {
    let runs = countries.iter().map(|c| {
        let lang = crate::crawl::index::country(c).and_then(|ct| ct.langs.first().cloned());
        let q = Query {
            q: query.to_string(),
            country: Some(c.clone()),
            span: "1w".into(),
            native: lang.as_deref().and_then(|l| plan.and_then(|p| native(p, l))),
            lang,
        };
        async move { (c, app.search.news(&q, per).await) }
    });
    let mut buckets = vec![];
    let mut errors = vec![];
    for (c, (h, e)) in futures_util::future::join_all(runs).await {
        note_country(state, c, h.len(), &e);
        errors.extend(e.into_iter().map(|x| format!("{c}: {x}")));
        // Not marked rival as a bucket: a country's search returns outlets from anywhere,
        // so pick() counts a source as rival only by the outlet's own country.
        buckets.push((h, false, 2));
    }
    (buckets, errors)
}

/// Read the pages of srcs[from..] not asked for yet (four at a time), saying which
/// one as it goes and saving what was read every few pages (state.partial), so a
/// build cut off in the middle goes on from the next page, without searching again.
async fn read_pages(app: &App, srcs: &mut [Src], from: usize, ck: &mut Ck<'_>, stage: &str) {
    let jobs: Vec<(usize, String, bool)> = srcs
        .iter()
        .enumerate()
        .skip(from)
        .filter(|(_, s)| !s.tried)
        .map(|(i, s)| (i, s.hit.url.clone(), s.from_reader && s.excerpt.len() > 400))
        .collect();
    let total = jobs.len();
    if total == 0 {
        return;
    }
    let search = app.search.clone();
    let mut pages = stream::iter(jobs)
        .map(move |(i, url, skip)| {
            let search = search.clone();
            async move {
                let p = if skip { None } else { crate::crawl::polite::why("read a source", search.page(&url, 1_600)).await.ok() };
                (i, url, p)
            }
        })
        .buffer_unordered(4);
    let mut n = 0;
    while let Some((i, url, p)) = pages.next().await {
        n += 1;
        ck.doing(json!({"what": "read", "n": n, "of": total, "site": search::domain(&url)}));
        srcs[i].tried = true;
        if let Some(p) = p {
            let s = &mut srcs[i];
            if !p.text.is_empty() {
                s.excerpt = p.text;
            }
            if s.hit.title.is_empty() {
                s.hit.title = p.title;
            }
            if s.hit.lang.is_empty() {
                s.hit.lang = p.lang;
            }
            s.site_name = p.site;
            let mut meta = p.meta;
            // Kept in the build's record: enough for the wording and link checks.
            meta.full = util::clip(&meta.full, 16_000);
            meta.links.truncate(100);
            s.page = Some(meta);
        }
        if n % 3 == 0 && n < total {
            ck.partial(stage, srcs).await;
        }
    }
}

/// The country most of the sources come from, before any model has looked.
fn likely_origin(srcs: &[Src]) -> String {
    let mut n: HashMap<String, usize> = HashMap::new();
    for s in srcs {
        let c = rivals::canon(&s.hit.country);
        if !c.is_empty() {
            *n.entry(c).or_default() += 1;
        }
    }
    let mut v: Vec<(String, usize)> = n.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().next().map(|x| x.0).unwrap_or_default()
}

/// The stages of a build, in order. The first two only search and read, and are
/// saved before any model is asked; each model pass is saved as it ends.
/// `plan` is the first model call; `more` then only searches and reads what the
/// plan showed is missing, so a failed search never asks the model again.
pub const STAGES: &[&str] = &["articles", "rivals", "plan", "more", "weigh", "debate", "signals"];

fn stage_no(stage: &str) -> usize {
    STAGES.iter().position(|s| *s == stage).map(|i| i + 1).unwrap_or(0)
}

/// A build's record (table builds): what each finished stage produced, and
/// what it is doing now. Without an id, the same build runs in memory only.
struct Ck<'a> {
    app: &'a App,
    id: Option<String>,
    done: usize,
    state: Value,
}

impl<'a> Ck<'a> {
    async fn load(app: &'a App, id: Option<&str>) -> Ck<'a> {
        let row = match id {
            Some(id) => app.db.build(id).await.ok().flatten(),
            None => None,
        };
        let (done, state) = match row {
            Some(r) if r.state.is_object() => (stage_no(&r.stage), r.state),
            _ => (0, json!({})),
        };
        if done > 0 {
            tracing::info!("build {}: resuming after stage {} ({})", id.unwrap_or(""), done, STAGES[done - 1]);
        }
        Ck { app, id: id.map(str::to_string), done, state }
    }

    fn has(&self, stage: &str) -> bool {
        self.done >= stage_no(stage)
    }

    /// Run `stage`, and those after it, again.
    fn redo(&mut self, stage: &str) {
        self.done = self.done.min(stage_no(stage).saturating_sub(1));
    }

    /// The sources of a stage in progress, kept so a resumed build goes on from them.
    fn resumed(&self, stage: &str) -> Option<Vec<Src>> {
        let p = &self.state["partial"];
        (p["stage"] == stage).then(|| from_state(&p["srcs"]))
    }

    /// Keep a stage's sources as they are read, without marking the stage done.
    async fn partial(&mut self, stage: &str, srcs: &[Src]) {
        self.state["partial"] = json!({"stage": stage, "srcs": srcs});
        let last = if self.done > 0 { STAGES[self.done - 1] } else { "" };
        if let Some(id) = &self.id
            && let Err(e) = self.app.db.build_stage(id, last, &self.state, crate::now()).await
        {
            tracing::error!("build {id}: could not keep the sources read so far: {e}");
        }
    }

    async fn save(&mut self, stage: &str) {
        if let Some(o) = self.state.as_object_mut() {
            o.remove("partial");
        }
        self.done = stage_no(stage);
        if let Some(id) = &self.id
            && let Err(e) = self.app.db.build_stage(id, stage, &self.state, crate::now()).await
        {
            tracing::error!("build {id}: could not save stage {stage}: {e}");
        } else if let Some(id) = &self.id {
            tracing::info!(build = %id, stage, "build {id}: stage '{stage}' done and saved");
        }
    }

    /// What it is doing now, in a few words of data for the page to phrase.
    fn doing(&self, mut what: Value) {
        let Some(id) = self.id.clone() else { return };
        what["stage"] = json!(STAGES.get(self.done).copied().unwrap_or("signals"));
        what["at"] = json!(crate::now());
        let db = self.app.db.clone();
        tokio::spawn(async move {
            let _ = db.build_doing(&id, &what, crate::now()).await;
        });
    }
}

/// Keeps a running build's record fresh, so one cut off (a restart) shows as stopped.
struct Beat(Option<tokio::task::JoinHandle<()>>);

impl Beat {
    fn start(app: &App, id: Option<&str>) -> Beat {
        let Some(id) = id.map(str::to_string) else { return Beat(None) };
        let db = app.db.clone();
        Beat(Some(tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                let _ = db.build_beat(&id, crate::now()).await;
            }
        })))
    }
}

impl Drop for Beat {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            h.abort();
        }
    }
}

fn from_state<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// Fetch pages four at a time; (key, url, skip) in, (key, page) out.
async fn fetch_all(search: &search::Search, jobs: Vec<(usize, String, bool)>, chars: usize) -> Vec<(usize, Option<search::Page>)> {
    let search = search.clone();
    stream::iter(jobs)
        .map(move |(i, url, skip)| {
            let search = search.clone();
            async move {
                if skip {
                    return (i, None);
                }
                (i, crate::crawl::polite::why("read a source", search.page(&url, chars)).await.ok())
            }
        })
        .buffer_unordered(4)
        .collect()
        .await
}

fn sources_text(srcs: &[Src]) -> String {
    let mut out = String::new();
    for (i, s) in srcs.iter().enumerate() {
        let role = if s.from_reader {
            " | the reader's link (source under review)".to_string()
        } else if s.rival {
            " | rival or non-aligned press".to_string()
        } else if !s.angle.is_empty() {
            format!(" | found for the perspective: {}", s.angle)
        } else {
            String::new()
        };
        out.push_str(&format!(
            "[{}] site: {} | country: {} | bloc: {} | language: {}{} | title: {}\n{}\n\n",
            i + 1,
            s.hit.domain(),
            if s.hit.country.is_empty() { "unknown" } else { &s.hit.country },
            if s.hit.country.is_empty() { "unknown".to_string() } else { rivals::bloc(&rivals::canon(&s.hit.country)).to_string() },
            if s.hit.lang.is_empty() { "unknown" } else { &s.hit.lang },
            role,
            s.hit.title,
            util::clip(&s.excerpt, 1_600),
        ));
    }
    out
}

/// Add to every quote (any "quotes" list, at any depth) the words before and
/// after it in its source and the source's language. A quote not found word for
/// word keeps no context: it is shown alone.
fn quote_context(v: &mut Value, texts: &[String], refs: &[Value]) {
    match v {
        Value::Array(xs) => xs.iter_mut().for_each(|x| quote_context(x, texts, refs)),
        Value::Object(o) => {
            if let Some(Value::Array(qs)) = o.get_mut("quotes") {
                for q in qs.iter_mut() {
                    let Some(n) = q["ref"].as_u64().map(|n| n as usize).filter(|n| *n >= 1 && *n <= texts.len()) else { continue };
                    q["lang"] = refs.get(n - 1).map(|r| r["lang"].clone()).unwrap_or(Value::Null);
                    if let Some((before, after)) = around(&texts[n - 1], q["text"].as_str().unwrap_or(""), 160) {
                        q["before"] = json!(before);
                        q["after"] = json!(after);
                    }
                }
            }
            for (k, x) in o.iter_mut() {
                if k != "quotes" {
                    quote_context(x, texts, refs);
                }
            }
        }
        _ => {}
    }
}

/// The text around `quote` in `text`: up to `room` characters on each side, cut
/// at a word. None when the quote is not in the text as printed.
fn around(text: &str, quote: &str, room: usize) -> Option<(String, String)> {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let q = squeeze(quote);
    if q.chars().count() < 8 {
        return None;
    }
    // Spacing differs between a page and a quote: both are matched with single spaces.
    let t = squeeze(text);
    let at = t.find(&q)?;
    let (before_all, after_all) = (&t[..at], &t[at + q.len()..]);
    let chars: Vec<char> = before_all.chars().collect();
    let start = chars.len().saturating_sub(room);
    let mut before: String = chars[start..].iter().collect();
    if start > 0 {
        before = before.split_once(' ').map(|(_, r)| r.to_string()).unwrap_or(before);
    }
    let mut after: String = after_all.chars().take(room).collect();
    if after_all.chars().count() > room {
        after = after.rsplit_once(' ').map(|(l, _)| l.to_string()).unwrap_or(after);
    }
    Some((before, after))
}

/// Keep only integer refs that point at a real source (1-based in, 1-based out).
fn clean_refs(v: &Value, n: usize) -> Value {
    let mut out: Vec<u64> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.trim_matches(['[', ']']).parse().ok())))
        .filter(|&x| x >= 1 && (x as usize) <= n)
        .collect();
    let mut seen = HashSet::new();
    out.retain(|x| seen.insert(*x));
    json!(out)
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}

/// Recursively clean every "refs"/"ref" in a model answer.
fn clean(v: &Value, n: usize) -> Value {
    match v {
        Value::Object(m) => {
            let mut o = serde_json::Map::new();
            for (k, x) in m {
                let x = match k.as_str() {
                    "refs" => clean_refs(x, n),
                    "ref" => {
                        let r = x.as_u64().unwrap_or(0);
                        if r >= 1 && (r as usize) <= n { json!(r) } else { Value::Null }
                    }
                    "appeal" => appeal(x),
                    "emotion" => json!(util::clip(&s(x).to_lowercase(), 24)),
                    "tone" => json!(tone(x)),
                    "kind" => kind(x),
                    "device" => crate::editorial::rhetoric::device(x),
                    "weight" => crate::editorial::rhetoric::weight(x),
                    "quotes" => crate::editorial::rhetoric::clean_quotes(x, n),
                    _ => clean(x, n),
                };
                o.insert(k.clone(), x);
            }
            Value::Object(o)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| clean(x, n)).collect()),
        Value::String(t) => Value::String(t.trim().to_string()),
        other => other.clone(),
    }
}

/// How a point reads: "fact", "claim" or "opinion"; null when unclear.
pub fn kind(v: &Value) -> Value {
    match s(v).to_ascii_lowercase().as_str() {
        "fact" | "factual" | "facts" => json!("fact"),
        "claim" | "assertion" | "allegation" => json!("claim"),
        "opinion" | "judgement" | "judgment" | "prediction" | "interpretation" => json!("opinion"),
        _ => Value::Null,
    }
}

/// How a point persuades: "reason", "emotion" or "both"; null when unclear.
pub fn appeal(v: &Value) -> Value {
    match s(v).to_ascii_lowercase().as_str() {
        "reason" | "logos" | "logic" | "evidence" | "rational" => json!("reason"),
        "emotion" | "pathos" | "emotional" => json!("emotion"),
        "both" | "mixed" => json!("both"),
        _ => Value::Null,
    }
}

/// Sentiment of one article, -2 (hostile) to 2 (approving); None when the model gave none.
pub fn tone(v: &Value) -> Option<i64> {
    let t = match v {
        Value::Number(n) => n.as_f64()?,
        Value::String(x) => match x.trim().to_ascii_lowercase().as_str() {
            "hostile" | "alarmed" | "very negative" => -2.0,
            "critical" | "worried" | "negative" => -1.0,
            "neutral" | "matter-of-fact" => 0.0,
            "sympathetic" | "hopeful" | "positive" => 1.0,
            "approving" | "celebratory" | "very positive" => 2.0,
            other => other.parse().ok()?,
        },
        _ => return None,
    };
    t.is_finite().then(|| (t.round() as i64).clamp(-2, 2))
}

/// "How it's being covered": at most one entry per real source, each with a tone.
fn clean_framing(v: &Value, n: usize) -> Value {
    let mut seen = HashSet::new();
    let out: Vec<Value> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let r = f["ref"].as_u64().filter(|&r| r >= 1 && (r as usize) <= n)?;
            let angle = util::clip(&s(&f["angle"]), 400);
            if angle.is_empty() || !seen.insert(r) {
                return None;
            }
            let ap = appeal(&f["appeal"]);
            let emo = if ap == "reason" { String::new() } else { util::clip(&s(&f["emotion"]).to_lowercase(), 24) };
            Some(json!({"ref": r, "angle": angle, "tone": tone(&f["tone"]), "toward": util::clip(&s(&f["toward"]), 80), "appeal": ap, "emotion": emo}))
        })
        .take(24)
        .collect();
    json!(out)
}

/// The outlet's site of the hit that reports the same headline (its first six
/// words match), when the search knew it.
fn same_story_site(title: &str, hits: &[Hit]) -> String {
    let key = |t: &str| -> String {
        let t = t.rsplit_once(" - ").map(|x| x.0).unwrap_or(t).to_lowercase();
        t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(6).collect::<Vec<_>>().join(" ")
    };
    let k = key(title);
    if k.split(' ').count() < 3 {
        return String::new();
    }
    hits.iter().find(|h| !h.site.is_empty() && key(&h.title) == k).map(|h| h.site.clone()).unwrap_or_default()
}

/// Text with at least one letter or digit: "...", "—" or "" is a placeholder.
/// The example values of the JSON shapes the model is shown ("argument against", "one
/// paragraph: what survives the cross-check, what does not"), lower case. A small model
/// sometimes copies them back as if they were its answer.
fn placeholders() -> &'static std::collections::HashSet<String> {
    static P: std::sync::OnceLock<std::collections::HashSet<String>> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let mut out = std::collections::HashSet::new();
        fn walk(v: &Value, out: &mut std::collections::HashSet<String>) {
            match v {
                Value::String(t) if t.contains(' ') || t.contains('|') => {
                    out.insert(t.trim().to_lowercase());
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                Value::Object(m) => m.values().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        for shape in [WEIGH_A_SHAPE, WEIGH_B_SHAPE, signals::READ_SHAPE] {
            if let Ok(v) = serde_json::from_str::<Value>(shape) {
                walk(&v, &mut out);
            }
        }
        out
    })
}

/// Whether a text is one of the shapes' example values, alone or leading the text
/// ("argument for the motion; SpaceX said …").
pub fn is_placeholder(t: &str) -> bool {
    let t = t.trim().to_lowercase();
    if t.is_empty() {
        return false;
    }
    placeholders().iter().any(|p| t == *p || t.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with([';', ':', '.', ','])))
}

/// Take the shapes' example values out of a model's answer: a list item whose main
/// text is one goes, any other field that holds one is emptied. Returns how many it took
/// out, so a build can tell an answer that was only the template.
pub fn drop_placeholders(v: &mut Value) -> usize {
    const MAIN: &[&str] = &["text", "says", "view", "angle", "omits", "stance"];
    let mut n = 0;
    match v {
        Value::Array(items) => {
            let before = items.len();
            items.retain(|x| !MAIN.iter().any(|k| x[*k].as_str().is_some_and(is_placeholder)));
            n += before - items.len();
            for x in items.iter_mut() {
                n += drop_placeholders(x);
            }
        }
        Value::Object(m) => {
            for (_, x) in m.iter_mut() {
                match x {
                    Value::String(t) if is_placeholder(t) => {
                        t.clear();
                        n += 1;
                    }
                    Value::Object(o) if MAIN.iter().any(|k| o.get(*k).and_then(Value::as_str).is_some_and(is_placeholder)) => {
                        // A rebuttal that is only the template.
                        *x = Value::Null;
                        n += 1;
                    }
                    _ => n += drop_placeholders(x),
                }
            }
        }
        _ => {}
    }
    n
}

pub fn real_text(t: &str) -> bool {
    t.chars().any(char::is_alphanumeric)
}

/// Whether an analysis gives a reader anything: a point in what happened, what is
/// confirmed or disputed, a perspective, or a case for or against.
/// The first pass, as it is kept: refs checked, placeholders dropped.
fn weigh_points(v: &Value, n: usize) -> Value {
    let mut a = clean(v, n);
    drop_placeholders(&mut a);
    a
}

/// Whether the first pass says anything: one real point on what happened, what is
/// confirmed or disputed, or who says what.
pub fn weighed(a: &Value) -> bool {
    says_something(a, &Value::Null)
}

pub fn says_something(a: &Value, b: &Value) -> bool {
    let has = |v: &Value, k: &str| v[k].as_array().is_some_and(|x| x.iter().any(|p| real_text(&s(&p["text"])) || real_text(&s(p))));
    ["happened", "confirmed", "disputed", "perspectives"].iter().any(|k| has(a, k)) || ["caseFor", "caseAgainst"].iter().any(|k| has(b, k))
}

fn list(v: &Value, max: usize) -> Value {
    json!(v.as_array().cloned().unwrap_or_default().into_iter().take(max).collect::<Vec<_>>())
}

/// Build a story in stages, keeping each in the build's record when `id` names
/// one (table builds): 1. the articles found and read, 2. those from rival
/// countries' press, then the model's passes: 3. plan (and fill the gaps it
/// finds), 4. weigh, 5. debate, 6. signals. A build resumes after the last
/// stage it saved.
pub async fn build_staged(app: &App, seed: &Seed, payer: &Payer, progress: Progress<'_>, id: Option<&str>) -> Result<Value, BuildErr> {
    let cfg = &app.cfg;
    let mut ck = Ck::load(app, id).await;
    let _beat = Beat::start(app, id);
    let max = cfg.max_sources.max(4);
    let query0 = if seed.query.trim().is_empty() { seed.title.clone() } else { seed.query.clone() };

    // 1. articles: the story's coverage, found and read; no model yet.
    if !ck.has("articles") {
        let mut picked = match ck.resumed("articles") {
            Some(p) => p,
            None => {
                progress("search");
                ck.doing(json!({"what": "search", "q": query0}));
                // Alternate origin countries round-robin so initial coverage is not US-only.
                let mut origin_countries: Vec<String> = vec![];
                let oc = seed.origin_country.trim();
                if !oc.is_empty() && crate::crawl::index::country(oc).is_some() {
                    origin_countries.push(rivals::canon(oc));
                }
                for c in crate::crawl::index::next_origin_countries(&app.db, 2).await {
                    if origin_countries.len() >= 2 {
                        break;
                    }
                    if !origin_countries.contains(&c) {
                        origin_countries.push(c);
                    }
                }
                let mut per_country: Vec<Vec<Hit>> = vec![];
                let mut errors: Vec<String> = vec![];
                for c in &origin_countries {
                    let (h, e) = app.search.news(&Query { q: query0.clone(), country: Some(c.clone()), span: "1w".into(), ..Default::default() }, 6).await;
                    errors.extend(e);
                    if !h.is_empty() {
                        per_country.push(h);
                    }
                }
                let mut country_hits: Vec<Hit> = vec![];
                let longest = per_country.iter().map(Vec::len).max().unwrap_or(0);
                for k in 0..longest {
                    for g in &per_country {
                        if let Some(h) = g.get(k) {
                            country_hits.push(h.clone());
                        }
                    }
                }
                let need = (max * 3 / 5).max(3);
                let needs_gn_site = seed.url.as_deref().is_some_and(|u| u.contains("://news.google.com/"));
                let general = if country_hits.len() < need || needs_gn_site {
                    let (g, ge) = app.search.news(&Query { q: query0.clone(), country: None, span: "1w".into(), ..Default::default() }, 8).await;
                    errors.extend(ge);
                    g
                } else {
                    vec![]
                };
                let mut picked: Vec<Src> = vec![];
                if let Some(u) = &seed.url {
                    // A Google News link hides the outlet: take it from the same story
                    // in the search results, so the source shows its real site.
                    let site = if needs_gn_site {
                        let s = same_story_site(&seed.title, &country_hits);
                        if s.is_empty() { same_story_site(&seed.title, &general) } else { s }
                    } else {
                        String::new()
                    };
                    picked.push(Src {
                        hit: Hit { title: seed.title.clone(), url: u.clone(), backend: "reader".into(), site, ..Default::default() },
                        excerpt: seed.context.clone(),
                        page: None,
                        site_name: String::new(),
                        rival: false,
                        origin: true,
                        from_reader: true,
                        tried: false,
                        angle: String::new(),
                    });
                }
                // Room is left for the rival countries' press.
                pick(&mut picked, &[(country_hits, false, 12), (general, false, 12)], &[], need);
                ck.state["errors"] = json!(errors);
                // Kept before reading: a cut-off read goes on from here, without searching again.
                ck.partial("articles", &picked).await;
                picked
            }
        };
        progress("read");
        read_pages(app, &mut picked, 0, &mut ck, "articles").await;
        ck.state["srcs"] = serde_json::to_value(&picked).unwrap_or_default();
        ck.save("articles").await;
    }
    let mut srcs: Vec<Src> = from_state(&ck.state["srcs"]);
    let mut errors: Vec<String> = from_state(&ck.state["errors"]);

    // 2. rivals: the plan first (the model reads the lead and the first coverage and
    // says how to research it), then, for a geopolitical story, the press of countries
    // rival to where it comes from; for any other story, the perspectives this case
    // needs heard (researchers, the company, critics…), each searched on its own.
    if !ck.has("rivals") {
        if !ck.state["plan"].is_object() {
            progress("plan");
            match make_plan(app, seed, &srcs, payer, &ck).await {
                Ok(plan) => ck.state["plan"] = plan,
                // A model that failed here doesn't stop the story: the rival press is
                // searched by country without the plan's keywords, and stage 3 asks
                // for the plan again. Payment and access errors still stop it.
                Err(BuildErr::Llm(LlmErr::Failed(e))) => {
                    tracing::warn!("plan for {} failed ({e}); searching the rival press without it", util::clip(&seed.title, 80));
                    errors.push(format!("plan: {e}"));
                    ck.state["errors"] = json!(errors);
                }
                Err(e) => return Err(e),
            }
        }
        let plan = ck.state["plan"].clone();
        let case = by_case(&plan);
        let origin = likely_origin(&srcs);
        let topic = if TOPICS.contains(&seed.topic.as_str()) { seed.topic.clone() } else { "world".into() };
        let rival_list = if case { vec![] } else { rivals::rivals(&origin, &topic, 3) };
        let from = if let Some(p) = ck.resumed("rivals") {
            let from = srcs.len();
            srcs = p;
            from
        } else if case {
            let angles = angles_of(&plan);
            progress("angles");
            ck.doing(json!({"what": "angles", "angles": angles.iter().map(|a| &a.0).collect::<Vec<_>>()}));
            let (buckets, from_angle, e) = search_angles(app, &angles).await;
            errors.extend(e);
            ck.state["errors"] = json!(errors);
            let from = srcs.len();
            pick(&mut srcs, &buckets, &[], max);
            for s in srcs[from..].iter_mut() {
                s.angle = from_angle.get(&s.hit.url).cloned().unwrap_or_default();
            }
            ck.partial("rivals", &srcs).await;
            from
        } else {
            progress("rivals");
            ck.doing(json!({"what": "rivals", "countries": rival_list, "origin": origin}));
            let (buckets, e) = search_countries(app, &query0, &rival_list, None, 5, &mut ck.state).await;
            errors.extend(e);
            ck.state["errors"] = json!(errors);
            let from = srcs.len();
            pick(&mut srcs, &buckets, &rival_list, max);
            ck.partial("rivals", &srcs).await;
            from
        };
        progress("read");
        read_pages(app, &mut srcs, from, &mut ck, "rivals").await;
        ck.state["srcs"] = serde_json::to_value(&srcs).unwrap_or_default();
        ck.state["origin"] = json!(origin);
        ck.state["rivals"] = json!(rival_list);
        ck.state["searched"] = json!(rival_list);
        ck.state["lens"] = json!(if case { "case" } else { "geopolitical" });
        ck.save("rivals").await;
    }
    if srcs.is_empty() {
        return Err(BuildErr::NoSources);
    }

    // 3. plan: the model reads the lead and what was found, and names the
    // origin, the parties and the keywords in each language. Saved at once.
    if !ck.has("plan") {
        // Made at stage 2 by builds since the lens was added; older ones make it here.
        let plan = if ck.state["plan"].is_object() {
            ck.state["plan"].clone()
        } else {
            progress("plan");
            make_plan(app, seed, &srcs, payer, &ck).await?
        };
        let topic = s(&plan["topic"]).to_lowercase();
        let topic = if TOPICS.contains(&topic.as_str()) {
            topic
        } else if TOPICS.contains(&seed.topic.as_str()) {
            seed.topic.clone()
        } else {
            "world".into()
        };
        let guessed = s(&ck.state["origin"]);
        let origin = {
            let o = s(&plan["origin"]["country"]);
            if o.is_empty() || o.eq_ignore_ascii_case("global") && !guessed.is_empty() { guessed.clone() } else { o }
        };
        // A story researched case by case has no rival countries: its sides are not nations.
        let case = ck.state["lens"] == "case";
        let mut rival_list = if case { vec![] } else { rivals::rivals(&origin, &topic, 3) };
        for c in plan["extraRivals"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).take(if case { 0 } else { 2 }) {
            let c = rivals::canon(c);
            if !c.is_empty() && c != rivals::canon(&origin) && !rival_list.contains(&c) {
                rival_list.push(c);
            }
        }
        ck.state["plan"] = plan;
        ck.state["topic"] = json!(topic);
        ck.state["origin"] = json!(origin);
        ck.state["rivals"] = json!(rival_list);
        ck.save("plan").await;
    }

    // 4. more: what the plan showed is missing, searched and read; no model.
    // Countries whose search failed are searched again here, so a resumed build
    // or a later retry (state.retry) fills only what is missing.
    if !ck.has("more") {
        let plan = ck.state["plan"].clone();
        let origin = s(&ck.state["origin"]);
        let rival_list: Vec<String> = from_state(&ck.state["rivals"]);
        let retry = ck.state["retry"] == true;
        let failed = failed_countries(&ck.state);
        let from0 = srcs.len();
        let from = if let Some(p) = ck.resumed("more") {
            let from = srcs.len();
            srcs = p;
            from
        } else {
            let mut searched: Vec<String> = from_state(&ck.state["searched"]);
            searched.retain(|c| !failed.contains(c));
            let query = plan["query"].as_str().filter(|q| !q.trim().is_empty()).map(str::to_string).unwrap_or(query0.clone());
            let mut new_rivals: Vec<String> = rival_list.iter().filter(|c| !searched.contains(c)).cloned().collect();
            for c in &failed {
                if !new_rivals.contains(c) {
                    new_rivals.push(c.clone());
                }
            }
            let have_langs: HashSet<String> = srcs.iter().map(|s| lang_code(&s.hit.lang)).filter(|l| !l.is_empty()).collect();
            let all_langs = app.search.langs();
            // A retry looks again only where it failed.
            // A case-by-case story was searched in its perspectives' own languages already.
            let case = ck.state["lens"] == "case";
            let langs: Vec<&String> = if retry || case { vec![] } else { all_langs.iter().filter(|l| l.as_str() != "en" && !have_langs.contains(*l)).collect() };
            let web: Vec<String> = if retry { vec![] } else { plan["web"].as_array().into_iter().flatten().filter_map(|q| q.as_str()).take(3).map(str::to_string).collect() };
            let mut buckets: Vec<Bucket> = vec![];
            if !new_rivals.is_empty() {
                progress("rivals");
                ck.doing(json!({"what": "rivals", "countries": new_rivals, "origin": origin}));
                let (b, e) = search_countries(app, &query, &new_rivals, Some(&plan), 5, &mut ck.state).await;
                buckets.extend(b);
                errors.extend(e);
                for c in &new_rivals {
                    if !searched.contains(c) {
                        searched.push(c.clone());
                    }
                }
                ck.state["searched"] = json!(searched);
            }
            if !langs.is_empty() {
                progress("languages");
                ck.doing(json!({"what": "languages", "langs": langs}));
                let runs = langs.iter().map(|l| {
                    let q = Query { q: query.clone(), country: None, span: "1w".into(), lang: Some((*l).clone()), native: native(&plan, l) };
                    async move { (*l, app.search.news(&q, 4).await) }
                });
                for (l, (h, e)) in futures_util::future::join_all(runs).await {
                    errors.extend(e.into_iter().map(|x| format!("{l}: {x}")));
                    buckets.push((h, false, 1));
                }
            }
            for q in &web {
                progress("web");
                ck.doing(json!({"what": "web", "q": q}));
                let (h, e) = app.search.web(q, 5).await;
                errors.extend(e);
                buckets.insert(0, (h, false, 3));
            }
            ck.state["errors"] = json!(errors);
            let from = srcs.len();
            // A retry may go past the usual number: it adds what was missing.
            let mut rival_names = rival_list.clone();
            rival_names.extend(failed.iter().filter(|c| !rival_list.contains(c)).cloned());
            pick(&mut srcs, &buckets, &rival_names, if retry { max + 6 } else { max });
            ck.partial("more", &srcs).await;
            from
        };
        if srcs.len() > from {
            progress("read");
            read_pages(app, &mut srcs, from, &mut ck, "more").await;
        }
        // Rival or not, by the countries the plan settled on. An outlet whose country
        // is not known is never counted as rival.
        for s in srcs.iter_mut() {
            let c = rivals::canon(&s.hit.country);
            if !s.from_reader {
                s.rival = !c.is_empty() && rival_list.contains(&c);
            }
        }
        if retry && srcs.len() <= from0 {
            let still = failed_countries(&ck.state);
            return Err(BuildErr::NothingNew(if still.is_empty() {
                "the countries were searched again, with no new coverage".into()
            } else {
                format!("still no answer for {}", still.join(", "))
            }));
        }
        if let Some(o) = ck.state.as_object_mut() {
            o.remove("retry");
        }
        ck.state["srcs"] = serde_json::to_value(&srcs).unwrap_or_default();
        ck.save("more").await;
    }
    let plan = ck.state["plan"].clone();
    let topic = s(&ck.state["topic"]);
    let origin = s(&ck.state["origin"]);
    let rival_list: Vec<String> = from_state(&ck.state["rivals"]);
    let n = srcs.len();
    let text = sources_text(&srcs);
    let headline = {
        let h = s(&plan["headline"]);
        if real_text(&h) { h } else { seed.title.clone() }
    };
    let parties = plan["parties"].to_string();
    let lang = if crate::editorial::translate::lang_name(&seed.lang).is_some() { seed.lang.clone() } else { cfg.site_lang.clone() };
    let lang_name = crate::editorial::translate::lang_name(&lang).unwrap_or("English");
    let case = ck.state["lens"] == "case";
    let angle_names: Vec<String> = angles_of(&plan).into_iter().map(|a| a.0).collect();
    // A story researched case by case: its sides are perspectives, not countries.
    let checked = if case {
        format!(
            "Researched case by case, not by country. Perspectives searched: {}. The sources' countries do not make sides here: \
judge independence by who the sources are (the parties themselves, independent researchers, critics, practitioners), and \
read \"rival\" below as a source from another perspective.",
            angle_names.join(", ")
        )
    } else {
        format!("Rival / non-aligned countries checked: {}", rival_list.join(", "))
    };
    let frame = format!(
        "Write every text field of your answer in {lang_name}, whatever the sources' languages: titles, points, \
arguments, notes. Keep JSON keys, source numbers and the fixed labels (fact, claim, opinion, reason, emotion, both, \
supports, opposes, hedged, certain and the like) exactly as shown. Quotes stay in the words printed.\n\
Story: {headline}\nComes mainly from: {}\n{checked}\nParties: {parties}\n\nSources:\n{text}",
        if origin.is_empty() { "unclear" } else { &origin },
    );

    // Signals: measured from the pages, then looked up, while the model weighs.
    let mode = cfg.signals.as_str();
    let inputs: Vec<signals::Input> = srcs
        .iter()
        .enumerate()
        .map(|(i, s)| signals::Input {
            n: i + 1,
            url: &s.hit.url,
            site_name: &s.site_name,
            lang: lang_code(&s.hit.lang),
            text: &s.excerpt,
            meta: s.page.as_ref(),
            seen: &s.hit.seen,
        })
        .collect();
    let mut measured = if ck.has("weigh") {
        ck.state["measured"].clone()
    } else if mode == "off" {
        Value::Null
    } else {
        signals::measure(&inputs, crate::now())
    };

    // 4. weigh: what happened, what is confirmed or disputed, who says what.
    let prompt_a = format!("{frame}\nReturn JSON with this shape (3 to 6 items per list where the sources allow):\n{WEIGH_A_SHAPE}");
    // One method for every analysis, with what editors adopted from readers.
    let method = crate::editorial::rhetoric::with_refinements(&app.db.method_refinements().await.unwrap_or_default());
    let sys_a = format!("{WEIGH_A_SYS}\n\n{method}");
    let sys_b = format!("{WEIGH_B_SYS}\n\n{method}");
    // A build saved before empty answers were refused may hold an empty first
    // pass: weigh again instead of failing the same way on every retry.
    if ck.has("weigh") && !weighed(&ck.state["a"]) {
        tracing::info!("build {}: the saved analysis is empty; weighing again", ck.id.as_deref().unwrap_or(""));
        ck.redo("weigh");
    }
    if !ck.has("weigh") {
        progress("weigh");
        ck.doing(json!({"what": "model", "pass": "weigh", "model": app.llm.route(&cfg.model_analysis), "sources": n}));
        // An answer without a single real point is no answer: ask again, then the
        // fallback models (an analysis cut off after its headline, or the shape
        // given back with empty strings, would end as "an empty analysis").
        let usable = move |v: &Value| weighed(&weigh_points(v, n));
        let weigh_a = app.llm.json_with(payer, &cfg.model_analysis, &sys_a, &prompt_a, 3_600, Some(&usable as &(dyn Fn(&Value) -> bool + Sync)));
        let look_up = async {
            if mode != "off" {
                crate::crawl::polite::why("story signals", signals::enrich(app, &inputs, &mut measured)).await;
            }
        };
        let (a, ()) = tokio::join!(weigh_a, look_up);
        let a = match a {
            Ok(a) => weigh_points(&a, n),
            Err(LlmErr::Failed(e)) if e.contains("nothing usable") => return Err(BuildErr::Llm(LlmErr::Failed(format!("the model returned an empty analysis: {e}")))),
            Err(e) => return Err(e.into()),
        };
        ck.state["a"] = a;
        ck.state["measured"] = measured.clone();
        ck.save("weigh").await;
    }
    let a = ck.state["a"].clone();
    let question = {
        let q = s(&a["question"]);
        if real_text(&q) { q } else { format!("Is the main account of \"{headline}\" right?") }
    };

    // 5. debate: the case for and against, and the model's reading of the signals.
    if !ck.has("debate") {
        let read = async {
            if mode != "full" {
                return None;
            }
            let user = format!("{frame}\nMeasurements taken from the pages:\n{}\nReturn JSON with this shape:\n{}", signals::brief(&measured), signals::READ_SHAPE);
            match app.llm.json(payer, &cfg.model_analysis, signals::READ_SYS, &user, 3_600).await {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::warn!("signals: the model's reading failed, keeping the measurements only: {e}");
                    None
                }
            }
        };
        let prompt_b = format!(
                    "{frame}\nMotion: {question}\nWhat happened (from the first pass): {}\nReturn JSON with this shape (2 to 4 arguments per side):\n{WEIGH_B_SHAPE}",
                    a["happened"]
        );
        let weigh_b = app
            .llm
            .json(
                payer,
                &cfg.model_analysis,
                &sys_b,
                &prompt_b,
                4_800,
            );
        let prompt_n = format!("{frame}\nWrite 4 to 6 cohesive, detailed objective paragraphs covering: (1) lead & core event, (2) chronological sequence & mechanics, (3) objective background & prior context, (4) formal actions/statements of named parties, and (5) verified scope & next concrete steps.\nReturn JSON with this shape:\n{NARRATIVE_SHAPE}");
        let report = async {
            match app.llm.json(payer, &cfg.model_analysis, NARRATIVE_SYS, &prompt_n, 4_200).await {
                Ok(v) => Some(v),
                Err(e) => {
                    tracing::warn!("narrative pass failed, falling back to happened points: {e}");
                    None
                }
            }
        };
        progress("debate");
        ck.doing(json!({"what": "model", "pass": "debate", "model": app.llm.route(&cfg.model_analysis), "sources": n}));
        let (b, read, report) = tokio::join!(weigh_b, read, report);
        let mut b = clean(&b?, n);
        drop_placeholders(&mut b);
        let mut report = report.map(|r| clean(&r, n)).unwrap_or(Value::Null);
        if report.is_object() {
            drop_placeholders(&mut report);
        }
        ck.state["b"] = b;
        ck.state["read"] = read.unwrap_or(Value::Null);
        ck.state["report"] = report;
        ck.save("debate").await;
    }
    let mut b = ck.state["b"].clone();
    let mut report = ck.state["report"].clone();
    let read = Some(ck.state["read"].clone()).filter(|v| !v.is_null());
    // The sources' own words, kept only when they are really in what was read.
    let mut a = a;
    let read_texts: Vec<String> = srcs.iter().map(|s| s.page.as_ref().filter(|m| m.full.len() > s.excerpt.len()).map(|m| m.full.clone()).unwrap_or_else(|| s.excerpt.clone())).collect();
    let (ka, da) = crate::editorial::rhetoric::verify_quotes(&mut a, &read_texts);
    let (kb, db) = crate::editorial::rhetoric::verify_quotes(&mut b, &read_texts);
    let (kr, dr) = crate::editorial::rhetoric::verify_quotes(&mut report, &read_texts);
    tracing::info!("story quotes: {} kept, {} dropped (not found in their source)", ka + kb + kr, da + db + dr);

    // 6. normalise refs: facts from search, labels from the model.
    let meta: HashMap<u64, &Value> = a["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["n"].as_u64().map(|k| (k, m)))
        .collect();
    let framing = clean_framing(&b["framing"], n);
    let tones: HashMap<u64, Value> = framing
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f["ref"].as_u64()?, f["tone"].clone())))
        .collect();
    let origin_c = rivals::canon(&origin);
    let refs: Vec<Value> = srcs
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let m = meta.get(&(i as u64 + 1)).copied().unwrap_or(&Value::Null);
            let country = if src.hit.country.is_empty() { String::new() } else { rivals::canon(&src.hit.country) };
            let ty = s(&m["type"]);
            let ty = if ["news", "official", "blog", "social", "forum", "research"].contains(&ty.as_str()) { ty } else { "news".into() };
            let outlet = {
                let o = s(&m["outlet"]);
                if o.is_empty() { src.hit.domain() } else { util::clip(&o, 60) }
            };
            json!({
                "n": i + 1,
                "outlet": outlet,
                "site": src.hit.domain(),
                "country": country,
                "bloc": rivals::bloc(&country),
                "rival": src.rival || (!country.is_empty() && rival_list.contains(&country)),
                "origin": src.origin || (!country.is_empty() && country == origin_c),
                "reader": src.from_reader,
                "angle": src.angle,
                "type": ty,
                "state": m["state"].as_bool().unwrap_or(false),
                "tone": tones.get(&(i as u64 + 1)).cloned().unwrap_or(Value::Null),
                "lang": lang_code(&src.hit.lang),
                "title": src.hit.title,
                "titleEn": s(&m["titleEn"]),
                "url": src.hit.url,
                "seen": src.hit.seen,
            })
        })
        .collect();
    // Evidence weights must agree with what each point cites (rhetoric.rs).
    crate::editorial::rhetoric::enforce_weights(&mut a, &refs);
    crate::editorial::rhetoric::enforce_weights(&mut b, &refs);
    // Each quote with the words around it in its source, and the source's language,
    // so a reader sees the passage where it was printed.
    let texts: Vec<String> = srcs
        .iter()
        .map(|s| s.page.as_ref().map(|p| p.full.clone()).filter(|f| f.chars().count() > s.excerpt.chars().count()).unwrap_or_else(|| s.excerpt.clone()))
        .collect();
    quote_context(&mut a, &texts, &refs);
    quote_context(&mut b, &texts, &refs);
    let rival_found = refs.iter().filter(|r| r["rival"] == true).count();
    let signals = if mode == "off" {
        Value::Null
    } else {
        progress("signals");
        ck.doing(json!({"what": "signals"}));
        let who: HashMap<usize, (bool, String, String)> = refs
            .iter()
            .filter_map(|r| Some((r["n"].as_u64()? as usize, (r["rival"] == true, s(&r["country"]), s(&r["bloc"])))))
            .collect();
        signals::finish(app, &inputs, measured, read, &cfg.model_analysis, &who, &origin_c).await
    };
    // A model that answers with placeholders ("...") gives an empty story: fail the
    // build so it is tried again, instead of publishing a page with nothing on it.
    if !says_something(&a, &b) {
        return Err(BuildErr::Llm(LlmErr::Failed("the model returned an empty analysis".into())));
    }
    let now = crate::now();
    let title = {
        let t = s(&a["title"]);
        if real_text(&t) { util::clip(&t, 200) } else { headline.clone() }
    };
    Ok(json!({
        "v": 2,
        "lang": lang,
        "title": title,
        "dek": util::clip(&s(&a["dek"]), 400),
        "topic": topic,
        "trend": seed.trend,
        "question": question,
        "origin": {"country": origin_c, "bloc": rivals::bloc(&origin_c)},
        "rivals": rival_list,
        "lens": if case { "case" } else { "geopolitical" },
        "angles": if case { json!(angle_names) } else { json!([]) },
        "parties": list(&plan["parties"], 5),
        "narrative": list(&report["narrative"], 8),
        "happened": list(&a["happened"], 8),
        "confirmed": list(&a["confirmed"], 8),
        "disputed": list(&a["disputed"], 6),
        "perspectives": list(&a["perspectives"], 6),
        "unknowns": list(&a["unknowns"], 6),
        "why": a["why"].clone(),
        "caseFor": list(&b["caseFor"], 5),
        "caseAgainst": list(&b["caseAgainst"], 5),
        "crossCheck": list(&b["crossCheck"], 10),
        "crossVerdict": s(&b["crossVerdict"]),
        "blindSpots": list(&b["blindSpots"], 6),
        "framing": framing,
        "refs": refs,
        "signals": signals,
        "notes": {
            "thin": n < 4,
            "noRivals": rival_found == 0,
            "searchErrors": errors.len(),
            "backends": app.search.configured(),
        },
        "models": {"analysis": app.llm.route(&cfg.model_analysis), "plan": app.llm.route(&cfg.model_fast)},
        "seed": {"title": seed.title, "url": seed.url},
        "built": now,
        "day": util::day(now),
    }))
}

const ASK_SYS: &str = "You answer a reader's question about one news story. Use the story brief and the numbered sources; \
cite source numbers in \"refs\"; if the sources do not settle it, say so plainly and set \"unsure\": true; \
present each side fairly; your own words, at most 12 words quoted. Answer in the reader's language. \
Return JSON only: {\"answer\": \"2 to 6 sentences\", \"refs\": [1], \"unsure\": false}";

/// `step` is told "sources" while the sources are read again and "model" while the
/// model writes the answer.
pub async fn ask(app: &App, story: &Value, question: &str, lang_name: &str, payer: &Payer, step: &(dyn Fn(&str) + Send + Sync)) -> Result<Value, BuildErr> {
    step("sources");
    let refs = story["refs"].as_array().cloned().unwrap_or_default();
    // Re-read up to four sources the brief leans on most, for detail the brief lacks.
    let mut counts: HashMap<u64, usize> = HashMap::new();
    count_refs(story, &mut counts);
    let mut top: Vec<(u64, usize)> = counts.into_iter().collect();
    top.sort_by_key(|x| std::cmp::Reverse(x.1));
    let urls: Vec<(u64, String)> = top
        .iter()
        .take(4)
        .filter_map(|(n, _)| refs.get(*n as usize - 1).map(|r| (*n, s(&r["url"]))))
        .collect();
    let jobs: Vec<(usize, String, bool)> = urls.iter().map(|(n, u)| (*n as usize, u.clone(), false)).collect();
    let texts: Vec<(u64, String)> = fetch_all(&app.search, jobs, 1_200)
        .await
        .into_iter()
        .map(|(n, p)| (n as u64, p.map(|p| p.text).unwrap_or_default()))
        .collect();
    let mut src = String::new();
    for (i, r) in refs.iter().enumerate() {
        let n = i as u64 + 1;
        let extra = texts.iter().find(|(k, _)| *k == n).map(|(_, t)| t.as_str()).unwrap_or("");
        src.push_str(&format!("[{n}] {} ({}) {}\n{}\n", s(&r["outlet"]), s(&r["country"]), s(&r["title"]), extra));
    }
    let mut brief = story.clone();
    if let Some(o) = brief.as_object_mut() {
        for k in ["refs", "framing", "notes", "models", "seed"] {
            o.remove(k);
        }
    }
    let user = format!(
        "Reader's language: {lang_name}\nQuestion: {}\n\nStory brief:\n{}\n\nSources:\n{src}",
        util::clip(question, 600),
        util::clip(&brief.to_string(), 9_000)
    );
    step("model");
    let v = app.llm.json(payer, &app.cfg.model_analysis, ASK_SYS, &user, 1_200).await?;
    let v = clean(&v, refs.len());
    Ok(json!({"answer": s(&v["answer"]), "refs": v["refs"], "unsure": v["unsure"].as_bool().unwrap_or(false)}))
}

fn count_refs(v: &Value, m: &mut HashMap<u64, usize>) {
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k == "refs" {
                    for r in x.as_array().into_iter().flatten().filter_map(|r| r.as_u64()) {
                        *m.entry(r).or_default() += 1;
                    }
                } else if k != "refs_all" {
                    count_refs(x, m);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| count_refs(x, m)),
        _ => {}
    }
}

/// One source whose label `relabel` would change: (n, site, old country, new country,
/// old rival, new rival).
pub type Relabel = (u64, String, String, String, bool, bool);

/// Recompute a built story's source labels with today's rules: a known outlet's own
/// country (data/outlets.tsv), else the country its address ends in, else unknown when
/// the old label is one of the story's rival countries and nothing else backs it (that
/// label came from the country that was searched, not from the outlet). Rival again only
/// for a known country in the story's rival list. Reader sources are left alone. Returns
/// what changed; the story's text, debate and cross-check are not touched.
pub fn relabel_refs(data: &mut Value) -> Vec<Relabel> {
    let rival_list: Vec<String> = data["rivals"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).map(rivals::canon).collect();
    let origin = rivals::canon(&s(&data["origin"]["country"]));
    let mut out = vec![];
    for r in data["refs"].as_array_mut().into_iter().flatten() {
        if r["reader"] == true {
            continue;
        }
        let raw = s(&r["site"]);
        let site = search::clean_site(&raw, &s(&r["url"]));
        let old = rivals::canon(&s(&r["country"]));
        let host = if search::is_shortener(&site) { String::new() } else { crate::crawl::index::country_of_host(&site) };
        let new = if !host.is_empty() {
            rivals::canon(&host)
        } else if rival_list.contains(&old) {
            String::new()
        } else {
            old.clone()
        };
        let old_rival = r["rival"] == true;
        let new_rival = !new.is_empty() && rival_list.contains(&new);
        if site != raw && !site.is_empty() {
            r["site"] = json!(site);
        }
        if new == old && new_rival == old_rival {
            continue;
        }
        out.push((r["n"].as_u64().unwrap_or(0), site, old, new.clone(), old_rival, new_rival));
        r["country"] = json!(new);
        r["bloc"] = json!(if new.is_empty() { "" } else { rivals::bloc(&new) });
        r["rival"] = json!(new_rival);
        r["origin"] = json!(!new.is_empty() && new == origin);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The weigh shape given back as it is, or cut off after the headline, is
    /// not an analysis; one real point is.
    #[test]
    fn an_empty_first_pass_is_not_weighed() {
        let shape: Value = serde_json::from_str(WEIGH_A_SHAPE).unwrap();
        assert!(!weighed(&weigh_points(&shape, 3)));
        assert!(!weighed(&weigh_points(&json!({"title": "T", "dek": "D", "question": "Q?"}), 3)));
        assert!(!weighed(&weigh_points(&json!({"happened": [{"text": "...", "refs": [1]}]}), 3)));
        assert!(weighed(&weigh_points(&json!({"happened": [{"text": "The vote passed.", "refs": [1]}]}), 3)));
    }

    #[test]
    fn relabel_fixes_countries_that_came_from_the_search() {
        let mut d = json!({"origin": {"country": "united states"}, "rivals": ["iran", "venezuela", "china"], "refs": [
            {"n": 1, "site": "pbs.org", "country": "iran", "rival": true},
            {"n": 2, "site": "infobae.com", "country": "venezuela", "rival": true},
            {"n": 3, "site": "8world.com", "country": "china", "rival": true},
            {"n": 4, "site": "irna.ir", "country": "iran", "rival": true},
            {"n": 5, "site": "informat.ro", "country": "china", "rival": true},
            {"n": 6, "site": "nytimes.com", "country": "united states", "rival": false, "origin": true},
            {"n": 7, "site": "blog.example", "country": "", "rival": false, "reader": true}
        ]});
        let ch = relabel_refs(&mut d);
        let got: Vec<(u64, &str, bool)> = ch.iter().map(|c| (c.0, c.3.as_str(), c.5)).collect();
        assert_eq!(got, [(1, "united states", false), (2, "argentina", false), (3, "singapore", false), (5, "romania", false)]);
        assert_eq!(d["refs"][0]["origin"], true);
        assert_eq!(d["refs"][2]["country"], "singapore");
        assert_eq!(d["refs"][3]["rival"], true, "an Iranian outlet stays rival");
        assert_eq!(d["refs"].as_array().unwrap().iter().filter(|r| r["rival"] == true).count(), 1);
        assert!(relabel_refs(&mut d).is_empty(), "a second run changes nothing");
    }

    #[test]
    fn relabel_fixes_glued_sites_listed_sources_and_shorteners() {
        let mut d = json!({"origin": {"country": "united states"}, "rivals": ["china", "iran", "russia"], "refs": [
            {"n": 1, "site": "chinanews.com.cnhttps", "url": "https://www.chinanews.com.cn/gj/1.shtml", "country": "", "rival": true},
            {"n": 2, "site": "m.sohu.com", "country": "china", "rival": true},
            {"n": 3, "site": "radiofarda.com", "country": "", "rival": false},
            {"n": 4, "site": "svoboda.org", "country": "russia", "rival": true},
            {"n": 5, "site": "t.co", "country": "china", "rival": true}
        ]});
        let ch = relabel_refs(&mut d);
        let got: Vec<(u64, &str, bool)> = ch.iter().map(|c| (c.0, c.3.as_str(), c.5)).collect();
        assert_eq!(got, [(1, "china", true), (3, "united states", false), (4, "united states", false), (5, "", false)]);
        assert_eq!(d["refs"][0]["site"], "chinanews.com.cn");
        assert_eq!(d["refs"][1]["rival"], true, "a Chinese site keeps its rival mark");
    }

    #[test]
    fn a_country_search_counts_only_that_countrys_outlets_as_rival() {
        let hit = |site: &str, country: &str| Hit { url: format!("https://{site}/a"), site: site.into(), country: country.into(), title: "t".into(), ..Default::default() };
        // What Iran's search returned: an American outlet, an Iranian one, one of no known country.
        let bucket: Bucket = (vec![hit("pbs.org", "United States"), hit("irna.ir", "Iran"), hit("someblog.com", "")], false, 5);
        let mut picked = vec![];
        pick(&mut picked, &[bucket], &["iran".to_string()], 10);
        let rival: Vec<(&str, bool)> = picked.iter().map(|s| (s.hit.site.as_str(), s.rival)).collect();
        assert_eq!(rival, [("pbs.org", false), ("irna.ir", true), ("someblog.com", false)]);
    }

    #[test]
    fn quotes_get_the_words_around_them() {
        let text = "Первая фраза.  В профильных каналах появились неподтвержденные сообщения об   атаках. Конец.";
        let (b, a) = around(text, "появились неподтвержденные сообщения об атаках.", 20).expect("found despite spacing");
        assert!(b.ends_with("каналах "), "{b}");
        assert_eq!(a.trim(), "Конец.");
        assert!(around(text, "words that are not in the text", 20).is_none());
        let mut v = json!({"happened": [{"text": "x", "quotes": [{"ref": 1, "text": "появились неподтвержденные сообщения"}]}]});
        quote_context(&mut v, &[text.to_string()], &[json!({"lang": "ru"})]);
        assert_eq!(v["happened"][0]["quotes"][0]["lang"], "ru");
        assert!(v["happened"][0]["quotes"][0]["before"].as_str().unwrap().contains("каналах"));
    }

    #[test]
    fn lens_and_angles_from_the_plan() {
        let plan = json!({"lens": "case", "angles": [
            {"who": "Cryptographers", "query": "quantum attack elliptic curve secp256k1", "web": "arXiv quantum ECDLP block time", "lang": "en"},
            {"who": "Bitcoin developers", "query": "SHRINCS bitcoin post-quantum signatures", "web": "bitcoin-dev mailing list SHRINCS"},
            {"who": "", "query": "nameless"},
            {"who": "日本の取引所", "query": "ビットコイン 量子", "lang": "Japanese"}]});
        assert!(by_case(&plan));
        let a = angles_of(&plan);
        assert_eq!(a.len(), 3, "an angle without a name is dropped");
        assert_eq!(a[1].3, "en", "no language: English");
        assert_eq!(a[2].3, "ja");
        assert!(!by_case(&json!({"lens": "geopolitical", "angles": plan["angles"]})));
        assert!(!by_case(&json!({"lens": "case", "angles": []})), "case without perspectives falls back to countries");
    }

    #[test]
    fn countries_noted_and_failed_ones_listed() {
        let mut st = json!({});
        note_country(&mut st, "cn", 3, &[]);
        note_country(&mut st, "ru", 0, &["gdelt: timed out".into()]);
        note_country(&mut st, "ir", 0, &[]);
        assert_eq!(st["countries"]["cn"]["status"], "ok");
        assert_eq!(st["countries"]["ir"]["status"], "none", "answered with nothing: not a failure");
        assert_eq!(failed_countries(&st), vec!["ru".to_string()]);
        // Searched again with success: no longer failed.
        note_country(&mut st, "ru", 2, &["one backend failed".into()]);
        assert!(failed_countries(&st).is_empty());
    }

    #[test]
    fn sources_saved_before_tried_existed_still_load() {
        let v = json!([{"hit": {"title": "t", "url": "https://a.example/x", "backend": "gdelt"}, "excerpt": "", "page": null, "site_name": "",
                         "rival": false, "origin": false, "from_reader": false}]);
        let srcs: Vec<Src> = from_state(&v);
        assert_eq!(srcs.len(), 1);
        assert!(!srcs[0].tried);
    }

    #[test]
    fn stages_put_every_search_before_the_analysis() {
        let at = |s: &str| stage_no(s);
        assert!(at("articles") < at("rivals") && at("rivals") < at("plan") && at("plan") < at("more") && at("more") < at("weigh"));
    }

    #[test]
    fn framing_gets_one_tone_per_source() {
        let v = json!([
            {"ref": 1, "angle": " alarmed ", "tone": -3, "toward": "the bank"},
            {"ref": 1, "angle": "again", "tone": 1},
            {"ref": 2, "angle": "upbeat", "tone": "hopeful"},
            {"ref": 3, "angle": "flat", "tone": 0.4},
            {"ref": 9, "angle": "no such source", "tone": 0},
            {"ref": 4, "angle": "", "tone": 0},
            {"ref": 5, "angle": "no tone"}
        ]);
        let f = clean_framing(&v, 5);
        let got: Vec<(u64, Value)> = f.as_array().unwrap().iter().map(|x| (x["ref"].as_u64().unwrap(), x["tone"].clone())).collect();
        assert_eq!(got, vec![(1, json!(-2)), (2, json!(1)), (3, json!(0)), (5, Value::Null)]);
        assert_eq!(f[0]["angle"], "alarmed");
        assert_eq!(appeal(&json!("Pathos")), json!("emotion"));
        assert_eq!(appeal(&json!("unsure")), Value::Null);
        assert!(!real_text("...") && !real_text(" — ") && real_text("G20 opens"));
        assert!(!says_something(&json!({"title": "...", "happened": []}), &json!({"caseFor": [{"text": "..."}]})));
        // The Starlink story of Dec 23 came back as the template itself.
        let mut b = json!({
            "caseFor": [{"text": "argument for the motion", "by": "who argues it", "rebuttal": {"text": "strongest reply", "by": "who"}}],
            "caseAgainst": [{"text": "argument against", "by": ""}, {"text": "Ukraine says the limit cut its drones off.", "by": "Kyiv", "rebuttal": {"text": "strongest reply"}}],
            "crossCheck": [{"ref": 5, "stance": "agrees|differs|contradicts", "says": "what this outlet reports or claims differently"}],
            "crossVerdict": "one paragraph: what survives the cross-check, what does not",
            "framing": [{"ref": 3, "angle": "how this outlet frames the story", "toward": "who or what that tone is about"}]
        });
        assert!(drop_placeholders(&mut b) >= 5);
        assert_eq!(b["caseFor"], json!([]));
        assert_eq!(b["caseAgainst"].as_array().unwrap().len(), 1);
        assert!(b["caseAgainst"][0]["rebuttal"].is_null());
        assert_eq!((b["crossVerdict"].as_str(), b["crossCheck"].as_array().unwrap().len(), b["framing"].as_array().unwrap().len()), (Some(""), 0, 0));
        assert!(is_placeholder("argument for the motion; SpaceX said the limit applied to Mini terminals."));
        assert!(!is_placeholder("Argument for the motion is strong here"));
        assert!(!says_something(&json!({"happened": []}), &json!({"caseFor": []})));
        assert!(says_something(&json!({"happened": [{"text": "Leaders met in Miami"}]}), &json!({})));
        let hits = vec![Hit { title: "US agencies hit by new AI hacking wave, data shows - Reuters".into(), site: "reuters.com".into(), ..Default::default() }];
        assert_eq!(same_story_site("US agencies hit by new AI hacking wave - Reuters", &hits), "reuters.com");
        assert_eq!(same_story_site("Something else entirely here", &hits), "");
        let c = clean(&json!({"caseFor": [{"text": "t", "appeal": "Emotion", "emotion": " Fear ", "rebuttal": {"appeal": "logic"}}]}), 3);
        assert_eq!(c["caseFor"][0]["appeal"], "emotion");
        assert_eq!(c["caseFor"][0]["emotion"], "fear");
        assert_eq!(c["caseFor"][0]["rebuttal"]["appeal"], "reason");
    }

    #[test]
    fn refs_are_cleaned() {
        let v = json!({"happened": [{"text": " a ", "refs": [1, "2", 9, 0, "[3]"]}], "crossCheck": [{"ref": 7}, {"ref": 2}]});
        let c = clean(&v, 3);
        assert_eq!(c["happened"][0]["refs"], json!([1, 2, 3]));
        assert_eq!(c["happened"][0]["text"], "a");
        assert_eq!(c["crossCheck"][0]["ref"], Value::Null);
        assert_eq!(c["crossCheck"][1]["ref"], 2);
    }

    #[test]
    fn languages() {
        assert_eq!(lang_code("Chinese"), "zh");
        assert_eq!(lang_code("pt-BR"), "pt");
        assert_eq!(lang_code("Persian"), "fa");
        assert_eq!(lang_code(""), "");
    }

    #[test]
    fn labels_are_cleaned() {
        let v = clean(&json!({"happened": [{"text": "x", "tone": "+3", "kind": "Factual"}, {"text": "y", "tone": -1.4, "kind": "rumour"}]}), 3);
        assert_eq!(v["happened"][0]["tone"], 2);
        assert_eq!(v["happened"][0]["kind"], "fact");
        assert_eq!(v["happened"][1]["tone"], -1);
        assert!(v["happened"][1]["kind"].is_null());
        assert!(tone(&json!("n/a")).is_none());
        assert_eq!(kind(&json!("prediction")), "opinion");
    }

    #[test]
    fn ref_counting() {
        let mut m = HashMap::new();
        count_refs(&json!({"a": [{"refs": [1, 2]}, {"refs": [2]}], "b": {"refs": [2]}}), &mut m);
        assert_eq!(m[&2], 3);
        assert_eq!(m[&1], 1);
    }
}
