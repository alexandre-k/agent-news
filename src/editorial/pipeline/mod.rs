//! Building one story: plan → find coverage (including rival-country press) →
//! read it → weigh it in two passes → keep only links that were really found.
//!
//! 1. plan (fast model): neutral headline, topic, where the story comes from,
//!    search words, who the parties are.
//! 2. gather (no model): GDELT / SearXNG / Brave: general coverage, then the same
//!    search restricted to each rival country's outlets (rivals.rs), then blogs,
//!    official pages and forums; deduplicated, at most 3 per site.
//! 3. read (no model): each article at the outlet's own address (crawl/direct.rs finds it
//!    for Google News results), its first ~6,000 characters. A source whose article could
//!    not be read stays, marked as a headline only (`refs[].read`).
//!    Then up to two documents that the articles link to (a ministry's page, a court's, a
//!    central bank's minutes, a study), by their passages closest to the story.
//! 4. weigh A (big model): what happened, what is confirmed (by independent or
//!    opposing sources), what is disputed and by whom, each party's view, open
//!    questions, the debate motion.
//! 5. weigh B (big model): the strongest case for and against the motion, each
//!    point paired with its strongest rebuttal; the rival press cross-check; what
//!    each side leaves out.
//!    Then the story itself, from the articles and both passes: an essay of 900 to 1,400
//!    words when at least three articles were read, else a brief of a paragraph or two.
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
use crate::crawl::search::{Hit, Query};
use crate::editorial::essay::{self, Article};
use crate::editorial::signals;
use crate::util;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub mod gather;
pub mod weigh;

use gather::copies;
use gather::{
    BRIEF_SYS, Bucket, ESSAY_SYS, NARRATIVE_SHAPE, PARAGRAPHS, Src, WEIGH_A_SHAPE, WEIGH_A_SYS, WEIGH_B_SHAPE, WEIGH_B_SYS, angles_of, by_case, drop_off_topic, drop_step_headings, failed_countries, fetch_all, leads, likely_origin, make_plan, native,
    own_links, pick, read_count, read_documents, read_pages, search_angles, search_countries, sources_text,
};
pub use weigh::{
    appeal, drop_placeholders, kind, real_text, relabel_refs,
    says_something, tone, weighed,
};
use weigh::{
    argued, clean, clean_framing, count_refs, list, quote_context, s, same_story_site, weigh_points,
};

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
    /// What suggested the story (a trend's summary, a feed's snippet): the site's words or a
    /// search result's, for planning only. It is never shown as a source's text.
    pub context: String,
    /// The language to write the story in (a site language code).
    pub lang: String,
    /// Preferred origin country (from round-robin or candidate), if any.
    #[serde(default)]
    pub origin_country: String,
    /// How many articles must have been read for the story to be written; 0 for a story
    /// somebody asked for, which is written from what there is.
    #[serde(default)]
    pub min_read: usize,
    /// The headline the outlet gave the page at `url`, when it is known. `title` is the site's.
    #[serde(default)]
    pub link_title: String,
    /// The outlet's own site, when `url` goes through an aggregator.
    #[serde(default)]
    pub link_site: String,
    /// The text read at `url`, when it was read already.
    #[serde(default)]
    pub link_text: String,
    /// Other pages on the same subject that suggested the story.
    #[serde(default)]
    pub also: Vec<Link>,
}

/// A page a story starts from: the outlet's own headline, and its address.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    pub title: String,
    pub url: String,
}

pub type Progress<'a> = &'a (dyn Fn(&str) + Send + Sync);

#[derive(Debug)]
pub enum BuildErr {
    Llm(LlmErr),
    NoSources,
    /// Coverage was found, but too few of its articles could be read: (read, needed).
    TooFewRead(usize, usize),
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
            BuildErr::TooFewRead(n, min) => write!(f, "only {n} of the articles could be read, and a story needs {min}"),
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

pub(super) const PLAN_SYS: &str = "You are the desk editor of a strictly balanced news service. \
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

/// With fewer articles read than this, the local index is searched for more.
const ENOUGH_READ: usize = 3;

pub const STAGES: &[&str] = &["articles", "rivals", "plan", "more", "weigh", "debate", "signals"];

fn stage_no(stage: &str) -> usize {
    STAGES.iter().position(|s| *s == stage).map(|i| i + 1).unwrap_or(0)
}

/// A build's record (table builds): what each finished stage produced, and
/// what it is doing now. Without an id, the same build runs in memory only.
pub(super) struct Ck<'a> {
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
        if let Some(o) = self.state.as_object_mut() {
            o.remove("argued");
        }
    }

    /// Keep both cases before the article is written, without marking the debate done: a
    /// build that finds no model for the article goes on from there.
    async fn keep_cases(&mut self, b: &Value, read: &Value) {
        self.state["argued"] = json!({"b": b, "read": read});
        let last = if self.done > 0 { STAGES[self.done - 1] } else { "" };
        if let Some(id) = &self.id
            && let Err(e) = self.app.db.build_stage(id, last, &self.state, crate::now()).await
        {
            tracing::error!("build {id}: could not keep the debate: {e}");
        }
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
            o.remove("argued");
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

/// The question a story debates: the one the first pass asked, else the one the debate chose.
fn question_of(a: &Value, b: &Value, headline: &str) -> String {
    let asked = [a, b].into_iter().map(|v| s(&v["question"])).find(|q| real_text(q) && !weigh::is_placeholder(q));
    asked.unwrap_or_else(|| format!("Is the main account of \"{headline}\" right?"))
}

fn from_state<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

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
                    let site = if needs_gn_site && seed.link_site.is_empty() {
                        let title = if seed.link_title.is_empty() { &seed.title } else { &seed.link_title };
                        let s = same_story_site(title, &country_hits);
                        if s.is_empty() { same_story_site(title, &general) } else { s }
                    } else {
                        seed.link_site.clone()
                    };
                    picked.extend(leads(seed, u, site));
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
        own_links(app, &mut picked, 0).await;
        read_pages(app, &mut picked, 0, &mut ck, "articles").await;
        // Neither read nor known by a headline, a page says nothing: only the one the story
        // was asked for stays, under the story's title.
        picked.retain(|s| s.from_reader || !s.hit.title.is_empty());
        for s in picked.iter_mut().filter(|s| s.hit.title.is_empty()) {
            s.hit.title = seed.title.clone();
        }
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
        let origin = likely_origin(&plan, &srcs);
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
        own_links(app, &mut srcs, from).await;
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
        let origin = likely_origin(&plan, &srcs);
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
            own_links(app, &mut srcs, from).await;
            read_pages(app, &mut srcs, from, &mut ck, "more").await;
        }
        // What the story is about, by the plan: search results about something else go.
        let about = plan["headline"].as_str().filter(|h| real_text(h)).unwrap_or(&seed.title).to_string();
        if !retry {
            drop_off_topic(app, &about, &mut srcs, payer).await;
            // Too little to read: the site's own index of outlets' feeds has their direct
            // links, so it is asked even when it is not among the chosen search options.
            if read_count(&srcs) < seed.min_read.max(ENOUGH_READ) && !app.search.configured().iter().any(|b| b == "local") {
                let q = plan["query"].as_str().filter(|q| !q.trim().is_empty()).unwrap_or(&query0).to_string();
                let hits = app.search.one("local", &Query { q, span: "1w".into(), ..Default::default() }, 12).await.unwrap_or_default();
                let from = srcs.len();
                pick(&mut srcs, &[(hits, false, 12)], &rival_list, max.max(from + 6));
                if srcs.len() > from {
                    read_pages(app, &mut srcs, from, &mut ck, "more").await;
                    drop_off_topic(app, &about, &mut srcs, payer).await;
                }
            }
            progress("read");
            read_documents(app, &about, &mut srcs).await;
            let read = read_count(&srcs);
            if read < seed.min_read {
                return Err(BuildErr::TooFewRead(read, seed.min_read));
            }
        }
        // Rival or not, by the countries the plan settled on. An outlet whose country
        // is not known is never counted as rival.
        for s in srcs.iter_mut() {
            let c = rivals::canon(&s.hit.country);
            if !s.from_reader {
                s.rival = !origin.is_empty() && !c.is_empty() && rival_list.contains(&c);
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
    // The countries whose press was searched. Without a home country none of them is a rival.
    let searched: Vec<String> = from_state(&ck.state["rivals"]);
    let rival_list = if origin.is_empty() { vec![] } else { searched.clone() };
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
    } else if origin.is_empty() {
        format!(
            "The story has no home country. Press of other countries checked: {}. None of it is rival press: \
read \"rival\" below as an outlet from another country, and judge independence by who the sources are.",
            searched.join(", ")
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
                let sdeps = signals::SignalsDeps { db: &app.db, http: &app.search.http };
                crate::crawl::polite::why("story signals", signals::enrich(&sdeps, &inputs, &mut measured)).await;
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
    let asked = s(&a["question"]);

    // 5. debate: the case for and against, and the model's reading of the signals.
    if !ck.has("debate") {
        let read = async {
            if mode != "full" {
                return None;
            }
            let user = format!("{frame}\nMeasurements taken from the pages:\n{}\nReturn JSON with this shape:\n{}", signals::brief(&measured), signals::READ_SHAPE);
            // The shape given back as the answer is no reading: ask again, then the fallback models.
            let own = |v: &Value| !weigh::is_example(v);
            match app.llm.json_with(payer, &cfg.model_analysis, signals::READ_SYS, &user, 3_600, Some(&own as &(dyn Fn(&Value) -> bool + Sync))).await {
                Ok(mut v) => {
                    // The Sudan story of 31 December printed the shape's own examples as claims.
                    drop_placeholders(&mut v);
                    Some(v)
                }
                Err(e) => {
                    tracing::warn!("signals: the model's reading failed, keeping the measurements only: {e}");
                    None
                }
            }
        };
        let motion = if real_text(&asked) {
            asked.clone()
        } else {
            "none was given. Choose one yes/no question that informed people answer differently for reasons they can give, and return it too, as \"question\"".to_string()
        };
        let prompt_b = format!(
                    "{frame}\nMotion: {motion}\nWhat happened (from the first pass): {}\nReturn JSON with this shape (2 to 4 arguments per side):\n{WEIGH_B_SHAPE}",
                    a["happened"]
        );
        // An answer without one argument is asked again, then the fallback models.
        let usable = move |v: &Value| argued(v, n);
        let weigh_b = app.llm.json_with(payer, &cfg.model_analysis, &sys_b, &prompt_b, 4_800, Some(&usable as &(dyn Fn(&Value) -> bool + Sync)));
        progress("debate");
        ck.doing(json!({"what": "model", "pass": "debate", "model": app.llm.route(&cfg.model_analysis), "sources": n}));
        let kept = ck.state["argued"].clone();
        let (b, read) = if kept.is_object() {
            (kept["b"].clone(), kept["read"].clone())
        } else {
            let (b, read) = tokio::join!(weigh_b, read);
            let mut b = match b {
                Ok(b) => clean(&b, n),
                // Nobody argues either side: the first pass still makes a story.
                Err(LlmErr::Failed(e)) if e.contains("nothing usable") => {
                    tracing::warn!("the debate of \"{}\" stayed empty: {e}", util::clip(&headline, 80));
                    json!({})
                }
                Err(e) => return Err(e.into()),
            };
            drop_placeholders(&mut b);
            // One side only: the other is asked for once, by name. It may stay empty.
            if let Some(side) = weigh::missing_side(&b, n) {
                let prompt = format!("{prompt_b}\n\n{}", weigh::ask_side(side, &b));
                match app.llm.json(payer, &cfg.model_analysis, &sys_b, &prompt, 2_400).await {
                    Ok(v) => {
                        let mut v = clean(&v, n);
                        drop_placeholders(&mut v);
                        weigh::take_side(&mut b, &v, side);
                    }
                    Err(e) => tracing::warn!("the debate of \"{}\" keeps one side: {e}", util::clip(&headline, 80)),
                }
            }
            let read = read.unwrap_or(Value::Null);
            ck.keep_cases(&b, &read).await;
            (b, read)
        };
        // The essay comes last: it reasons from the weighed points and both cases.
        let enough = read_count(&srcs) >= ENOUGH_READ;
        let mut analysis = json!({
            "question": question_of(&a, &b, &headline), "happened": a["happened"], "disputed": a["disputed"], "perspectives": a["perspectives"], "unknowns": a["unknowns"], "why": a["why"],
            "caseFor": b["caseFor"], "caseAgainst": b["caseAgainst"], "crossVerdict": b["crossVerdict"], "blindSpots": b["blindSpots"], "framing": b["framing"],
        });
        // With the weights the page will show, not the ones the model asked for.
        let known = |i: usize| a["sources"].as_array().into_iter().flatten().find(|m| m["n"].as_u64() == Some(i as u64 + 1)).cloned().unwrap_or_default();
        let cited: Vec<Value> = srcs
            .iter()
            .enumerate()
            .map(|(i, s)| json!({"site": s.hit.domain(), "country": rivals::canon(&s.hit.country), "title": s.hit.title, "read": s.was_read(), "state": known(i)["state"] == true, "type": s.document().map(Value::from).unwrap_or_else(|| known(i)["type"].clone())}))
            .collect();
        crate::editorial::rhetoric::enforce_weights(&mut analysis, &cited);
        let articles: Vec<Article> = srcs
            .iter()
            .zip(&cited)
            .map(|(s, c)| Article {
                site: s.hit.domain(),
                text: format!("{}\n{}", s.hit.title, s.page.as_ref().map(|p| p.full.as_str()).filter(|f| f.len() > s.excerpt.len()).unwrap_or(&s.excerpt)),
                read: s.was_read(),
                first_hand: c["type"] == "official" || c["type"] == "research" || s.hit.domain().starts_with("blog."),
            })
            .collect();
        let tidy = |v: &Value| {
            let mut r = clean(v, n);
            drop_placeholders(&mut r);
            drop_step_headings(&mut r);
            essay::drop_repeated_quotes(&mut r);
            r
        };
        // An answer with next to no paragraphs is asked again. When no model writes an essay,
        // the story gets a brief. With neither it is no story: the build fails, and the front
        // page waits for a model or takes a spare.
        let mut report = Value::Null;
        let mut unwritten = None;
        for long in [true, false].into_iter().skip(usize::from(!enough)) {
            let (sys_n, ask_n, room, least) = if long {
                (format!("{ESSAY_SYS}\n\n{method}"), "Write the essay: 900 to 1,400 words, fewer when the articles don't hold more.", 6_000, 4)
            } else {
                (BRIEF_SYS.to_string(), "Write the brief.", 1_500, 1)
            };
            let prompt_n = format!("{frame}\nThe analysis of these sources:\n{}\n\n{ask_n}\nReturn JSON with this shape, one entry for each paragraph:\n{NARRATIVE_SHAPE}", util::clip(&analysis.to_string(), 12_000));
            let holds = move |v: &Value| essay::written(v, least);
            let holds = Some(&holds as &(dyn Fn(&Value) -> bool + Sync));
            ck.doing(json!({"what": "model", "pass": "debate", "model": app.llm.route(&cfg.model_analysis), "sources": n}));
            report = match app.llm.json_with(payer, &cfg.model_analysis, &sys_n, &prompt_n, room, holds).await {
                Ok(v) => tidy(&v),
                Err(e) => {
                    tracing::warn!("the {} failed: {e}", if long { "essay" } else { "brief" });
                    let stop = weigh::no_use_asking(&e);
                    unwritten = Some(e);
                    if stop {
                        break;
                    }
                    continue;
                }
            };
            // The editor sends an essay back once, with what it lacks (essay.rs).
            let faults = if long { essay::faults(&report, &articles, &lang) } else { vec![] };
            if !faults.is_empty() {
                tracing::info!("the essay goes back to its writer: {}", faults.join(" | "));
                let again = format!("{prompt_n}{}", essay::send_back(&report, &faults));
                match app.llm.json_with(payer, &cfg.model_analysis, &sys_n, &again, room, holds).await.map(|v| tidy(&v)) {
                    Ok(second) if essay::better(&report, &second, &articles, &lang) => report = second,
                    Ok(_) => tracing::info!("the second essay is no better: the first stays"),
                    Err(e) => tracing::warn!("the essay was not written again: {e}"),
                }
            }
            // What is still an article's own sentence is shown as one.
            let theirs = essay::mark_copied(&mut report, &articles);
            if theirs > 0 {
                tracing::info!("{theirs} sentences of the essay are its sources' own: they stand in quotation marks");
            }
            report["format"] = json!(if long { "essay" } else { "brief" });
            unwritten = None;
            break;
        }
        if let Some(e) = unwritten {
            return Err(e.into());
        }
        ck.state["b"] = b;
        ck.state["read"] = read;
        ck.state["report"] = report;
        ck.save("debate").await;
    }
    let mut b = ck.state["b"].clone();
    let mut report = ck.state["report"].clone();
    let read = Some(ck.state["read"].clone()).filter(|v| !v.is_null());
    let question = question_of(&a, &b, &headline);
    // The sources' own words, kept only when they are really in what was read.
    let mut a = a;
    let read_texts: Vec<String> = srcs.iter().map(|s| s.page.as_ref().filter(|m| m.full.len() > s.excerpt.len()).map(|m| m.full.clone()).unwrap_or_else(|| s.excerpt.clone())).collect();
    let (ka, da) = crate::editorial::rhetoric::verify_quotes(&mut a, &read_texts);
    let (kb, db) = crate::editorial::rhetoric::verify_quotes(&mut b, &read_texts);
    let (kr, dr) = crate::editorial::rhetoric::verify_quotes(&mut report, &read_texts);
    let langs: Vec<String> = srcs.iter().map(|s| lang_code(&s.hit.lang)).collect();
    for v in [&mut a, &mut b, &mut report] {
        weigh::drop_needless_gloss(v, &langs, &lang);
    }
    tracing::info!("story quotes: {} kept, {} dropped (not found in their source)", ka + kb + kr, da + db + dr);

    // The figures in the site's own text are ones a source prints (figures.rs): this says
    // what was read, not what is true.
    let printed = {
        let year = util::day(crate::now()).get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
        let shown = srcs.iter().flat_map(|s| [s.hit.title.as_str(), s.hit.snippet.as_str(), s.excerpt.as_str()]);
        crate::editorial::figures::Printed::new(shown.chain(read_texts.iter().map(String::as_str)), year)
    };
    let unprinted: usize = [&mut a, &mut b, &mut report].into_iter().map(|v| crate::editorial::figures::keep_printed(v, &printed)).sum();
    if unprinted > 0 {
        tracing::info!("story figures: {unprinted} sentences left out, with a figure no source prints");
    }
    let question = if printed.covers(&question) { question } else { format!("Is the main account of \"{headline}\" right?") };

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
    let copy_of = copies(&srcs);
    let refs: Vec<Value> = srcs
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let m = meta.get(&(i as u64 + 1)).copied().unwrap_or(&Value::Null);
            let country = if src.hit.country.is_empty() { String::new() } else { rivals::canon(&src.hit.country) };
            let ty = src.document().map(str::to_string).unwrap_or_else(|| s(&m["type"]));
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
                "read": src.was_read(),
                "copyOf": copy_of[i].map(|k| k + 1),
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
        let sdeps = signals::SignalsDeps { db: &app.db, http: &app.search.http };
        signals::finish(&sdeps, &inputs, measured, read, &cfg.model_analysis, &who, &origin_c).await
    };
    // A model that answers with placeholders ("...") gives an empty story: fail the
    // build so it is tried again, instead of publishing a page with nothing on it.
    if !says_something(&a, &b) {
        return Err(BuildErr::Llm(LlmErr::Failed("the model returned an empty analysis".into())));
    }
    let now = crate::now();
    let title = {
        let t = s(&a["title"]);
        if real_text(&t) && printed.covers(&t) { util::clip(&t, 200) } else { headline.clone() }
    };
    Ok(json!({
        "v": 2,
        "lang": lang,
        "title": title,
        "dek": util::clip(&Some(s(&a["dek"])).filter(|d| real_text(d)).unwrap_or_else(|| s(&a["happened"][0]["text"])), 400),
        "topic": topic,
        "trend": seed.trend,
        "question": question,
        "origin": {"country": origin_c, "bloc": rivals::bloc(&origin_c)},
        "rivals": rival_list,
        "lens": if case { "case" } else { "geopolitical" },
        "angles": if case { json!(angle_names) } else { json!([]) },
        "parties": list(&plan["parties"], 5),
        "narrative": list(&report["narrative"], PARAGRAPHS),
        "format": report["format"].clone(),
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
            "read": srcs.iter().filter(|s| s.was_read()).count(),
            "noRivals": rival_found == 0,
            "searchErrors": errors.len(),
            "backends": app.search.configured(),
        },
        "models": {"analysis": app.llm.route(&cfg.model_analysis), "plan": app.llm.route(&cfg.model_fast)},
        "seed": {"title": seed.title, "url": seed.url, "linkTitle": seed.link_title},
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


#[cfg(test)]
mod tests {
    use super::*;
    use super::gather::{documents, note_country, on_topic};
    use super::weigh::{around, is_placeholder};

    /// Three of the four stories of 31 December came out with no article, on a night when
    /// the model was away for long stretches: the build only noted that none was written.
    #[test]
    fn a_story_waits_for_a_model_instead_of_going_out_without_its_article() {
        assert!(weigh::no_use_asking(&LlmErr::Failed("llm 429: litellm.InternalServerError: Connection error.".into())));
        assert!(weigh::no_use_asking(&LlmErr::Funds));
        assert!(!weigh::no_use_asking(&LlmErr::Failed("model returned no JSON (0 characters, finish stop)".into())), "a brief is shorter: it may still come");
        assert!(!weigh::no_use_asking(&LlmErr::Failed("the model did not answer in time (LLM_TIMEOUT_SECS): timeout".into())));
    }

    #[test]
    fn the_signals_never_print_their_own_example() {
        let mut v: Value = serde_json::from_str(signals::READ_SHAPE).unwrap();
        drop_placeholders(&mut v);
        assert_eq!((v["claims"].as_array().unwrap().len(), v["quotes"].as_array().unwrap().len()), (0, 0));
        assert_eq!(v["centralClaim"], "");

        // The Cuba story of 31 December came with the whole example. Short values of it ("who",
        // "fear") can't be told from an answer, so such a reading is not used at all.
        let mut echo: Value = serde_json::from_str(signals::READ_SHAPE).unwrap();
        echo["centralClaim"] = json!("...");
        assert!(weigh::is_example(&echo));
        assert!(!weigh::is_example(&json!({
            "centralClaim": "Cuba was storing attack drones in Havana.",
            "sentiment": {"overall": -1, "emotions": [{"emotion": "fear", "refs": [1]}], "toward": [{"entity": "Washington", "tone": -1, "refs": [2]}]},
            "language": {"note": "hedging versus certainty across sources"}
        })), "one example left in is dropped, the rest is kept");
    }

    /// The Strategy story of 31 December had no argument for either side, and a German
    /// translation of an English passage in an English story.
    #[test]
    fn an_empty_debate_and_a_needless_translation() {
        let shape: Value = serde_json::from_str(WEIGH_B_SHAPE).unwrap();
        assert!(!argued(&shape, 3) && !argued(&json!({"caseFor": [], "caseAgainst": [], "crossVerdict": "Open."}), 3));
        let one = json!({"caseFor": [], "caseAgainst": [{"text": "Selling shares dilutes those who hold them.", "refs": [1]}]});
        assert!(argued(&one, 3));

        // The car tariff story of 31 December gave one side only: the other is asked for.
        assert_eq!(weigh::missing_side(&one, 3), Some("caseFor"));
        assert_eq!(weigh::missing_side(&json!({}), 3), None);
        assert!(weigh::ask_side("caseFor", &one).contains("dilutes those who hold them"));
        let mut b = one.clone();
        weigh::take_side(&mut b, &json!({"caseFor": [{"text": "..."}], "caseAgainst": []}), "caseFor");
        assert_eq!(b, one, "an empty answer changes nothing");
        weigh::take_side(&mut b, &json!({"caseFor": [{"text": "The cash buys time.", "refs": [2]}], "caseAgainst": []}), "caseFor");
        assert_eq!(b["caseFor"][0]["text"], "The cash buys time.");
        assert_eq!(b["caseAgainst"], one["caseAgainst"]);
        assert_eq!(weigh::missing_side(&b, 3), None);

        let mut v = json!({"happened": [{"quotes": [{"ref": 1, "text": "bought no Bitcoin", "gloss": "kaufte kein Bitcoin"}, {"ref": 2, "text": "ne céderont pas", "gloss": "will not yield"}, {"ref": 9, "text": "x", "gloss": "y"}]}]});
        weigh::drop_needless_gloss(&mut v, &["en".into(), "fr".into()], "en");
        assert_eq!(v["happened"][0]["quotes"], json!([{"ref": 1, "text": "bought no Bitcoin"}, {"ref": 2, "text": "ne céderont pas", "gloss": "will not yield"}, {"ref": 9, "text": "x", "gloss": "y"}]));
    }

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

    /// An article is one whose own text was read; a headline, a cookie notice or the
    /// reader's short note is not, and the models are told which is which.
    #[test]
    fn a_headline_is_not_an_article() {
        let src = |excerpt: &str, page: bool| Src {
            hit: Hit { title: "t".into(), url: "https://a.example/x".into(), ..Default::default() },
            excerpt: excerpt.into(),
            page: page.then(Default::default),
            site_name: String::new(),
            rival: false,
            origin: false,
            from_reader: false,
            tried: true,
            angle: String::new(),
        };
        let article = "The council voted on Tuesday to keep the ferry running all winter. ".repeat(10);
        let srcs = [src(&article, true), src("Accept cookies to go on.", true), src(&article, false)];
        assert_eq!(srcs.iter().map(Src::was_read).collect::<Vec<_>>(), [true, false, false]);
        let text = sources_text(&srcs[..2]);
        assert!(text.contains("[1] site: a.example") && text.contains("| article read | title: t") && text.contains("| headline only, article not read | title: t"));
    }

    /// A trend's summary is the site's own sentence. It was once shown as the first outlet's
    /// text, and quoted under that outlet's name.
    #[test]
    fn a_story_starts_from_its_outlets_own_words() {
        let seed = Seed {
            title: "Russia-Ukraine Conflict Escalation".into(),
            context: "Russia launched strikes ahead of a proposed truce while reportedly recruiting foreign fighters.".into(),
            link_title: "Claims of trafficking as Russian military enlists foreign fighters".into(),
            also: vec![
                Link { title: "Kyiv hit hours before the truce".into(), url: "https://b.example/kyiv".into() },
                Link { title: "The lead again".into(), url: "https://a.example/fighters".into() },
            ],
            ..Default::default()
        };
        let srcs = leads(&seed, "https://a.example/fighters", String::new());
        let got: Vec<(&str, &str, bool)> = srcs.iter().map(|s| (s.hit.title.as_str(), s.excerpt.as_str(), s.from_reader)).collect();
        assert_eq!(got, [("Claims of trafficking as Russian military enlists foreign fighters", "", true), ("Kyiv hit hours before the truce", "", false)]);
        assert!(!sources_text(&srcs).contains("proposed truce"), "the site's own summary is no source");
        // The text read at a reader's link is the outlet's.
        let read = Seed { link_text: "The ferry runs all winter.".into(), ..seed };
        assert_eq!(leads(&read, "https://a.example/ferry", String::new())[0].excerpt, "The ferry runs all winter.");
        // A build saved before these fields existed still loads.
        let old: Seed = serde_json::from_value(json!({"title": "T", "url": null, "query": "", "topic": "", "trend": "", "context": "", "lang": "en"})).unwrap();
        assert!(old.also.is_empty() && old.link_title.is_empty());
    }

    #[test]
    fn sources_about_something_else_go() {
        let src = |title: &str, from_reader: bool| Src {
            hit: Hit { title: title.into(), url: format!("https://a.example/{title}"), ..Default::default() },
            excerpt: String::new(),
            page: None,
            site_name: String::new(),
            rival: false,
            origin: false,
            from_reader,
            tried: true,
            angle: String::new(),
        };
        let srcs = [src("lead", true), src("same story", false), src("moon probe", false)];
        assert_eq!(on_topic(&json!({"onTopic": [2]}), &srcs), Some(vec![true, true, false]), "the lead always stays");
        assert_eq!(on_topic(&json!({"onTopic": ["[3]", 9]}), &srcs), Some(vec![true, false, true]));
        for empty in [json!({"onTopic": []}), json!({"onTopic": [7]}), json!({"other": 1})] {
            assert_eq!(on_topic(&empty, &srcs), None, "no usable answer keeps every source");
        }
    }

    /// The Fed story of 31 December rested on minutes that its articles linked to and that
    /// nobody had read.
    #[test]
    fn documents_the_articles_link_to() {
        let src = |url: &str, links: &[&str]| Src {
            hit: Hit { title: format!("From {url}"), url: url.into(), ..Default::default() },
            excerpt: "The committee raised its rate and most officials expect to raise it again. ".repeat(10),
            page: Some(crate::crawl::search::PageMeta { links: links.iter().map(|l| l.to_string()).collect(), ..Default::default() }),
            site_name: String::new(),
            rival: false,
            origin: false,
            from_reader: false,
            tried: true,
            angle: String::new(),
        };
        let minutes = "https://www.federalreserve.gov/monetarypolicy/fomcminutes20261209.htm";
        let table = "https://www.federalreserve.gov/monetarypolicy/fomcprojtabl20261209.htm";
        let srcs = [
            src("https://a.example/1", &[table, "https://www.federalreserve.gov/", "https://www.federalreserve.gov/monetarypolicy.htm", "https://a.example/about", "https://x.com/user/status/123456"]),
            src("https://b.example/2", &[&format!("{minutes}#p4"), minutes, "https://www.sec.gov/files/form-8-k-2026.pdf", "https://commission.europa.eu/our-cookies-policy-page-2026_en"]),
            src("https://c.example/3", &[minutes]),
            src("https://www.gov.uk/government/news/rates-held-for-a-third-month", &["https://www.gov.uk/government/news/rates-in-2025-and-2026"]),
        ];
        let found = documents(&srcs);
        assert_eq!(found, [(minutes.to_string(), "From https://b.example/2".to_string()), (table.to_string(), "From https://a.example/1".to_string())]);

        let mut doc = src(minutes, &[]);
        assert_eq!(doc.document(), None);
        doc.hit.backend = "document".into();
        assert_eq!(doc.document(), Some("official"));
        assert!(sources_text(&[doc]).contains("the document itself, which the articles link to"));
        let mut study = src("https://arxiv.org/abs/2612.01234", &[]);
        study.hit.backend = "document".into();
        assert_eq!(study.document(), Some("research"));
    }

    /// The search goes round the countries, so the coverage found says little about where a
    /// story comes from: a leak at a Californian company was once Swiss, and every American
    /// outlet its rival.
    #[test]
    fn a_global_story_has_no_country() {
        let src = |country: &str| Src {
            hit: Hit { country: country.into(), ..Default::default() },
            excerpt: String::new(),
            page: None,
            site_name: String::new(),
            rival: false,
            origin: false,
            from_reader: false,
            tried: true,
            angle: String::new(),
        };
        let srcs = [src("switzerland"), src("switzerland"), src("switzerland"), src("france"), src("")];
        let plan = |c: &str| json!({"origin": {"country": c}});
        assert_eq!(likely_origin(&plan("Global"), &srcs), "");
        assert_eq!(likely_origin(&plan("Iran"), &srcs), "Iran");
        assert_eq!(likely_origin(&Value::Null, &srcs), "switzerland", "without a plan, most of the coverage says it");
        assert_eq!(likely_origin(&Value::Null, &srcs[2..]), "", "a tie says nothing");
        assert!(!rivals::rivals("", "tech", 3).is_empty(), "the press of several countries is still searched");
    }

    #[test]
    fn a_story_keeps_the_question_that_was_asked() {
        let (a, b) = (json!({"question": "Should the truce be signed?"}), json!({"question": "Will it hold?"}));
        assert_eq!(question_of(&a, &b, "H"), "Should the truce be signed?");
        assert_eq!(question_of(&json!({"question": ""}), &b, "H"), "Will it hold?");
        assert!(question_of(&Value::Null, &Value::Null, "H").contains("\"H\""));
    }

    #[test]
    fn headings_that_name_a_step_go() {
        let mut r = json!({"narrative": [
            {"heading": "Chronological sequence and mechanics", "text": "a"},
            {"heading": "**Conclusion:**", "text": "b"},
            {"heading": "Higher rates mattered more than the war", "text": "c"},
            {"heading": "What’s next?", "text": "d"}]});
        drop_step_headings(&mut r);
        let h: Vec<&str> = r["narrative"].as_array().unwrap().iter().map(|p| p["heading"].as_str().unwrap_or("")).collect();
        assert_eq!(h, ["", "", "Higher rates mattered more than the war", ""]);
        let mut shape: Value = serde_json::from_str(NARRATIVE_SHAPE).unwrap();
        drop_placeholders(&mut shape);
        assert_eq!(shape["narrative"], json!([]), "the shape given back is no story");
    }

    /// Three Portuguese papers printed one agency's report on the minimum wage: that was one
    /// article read, not three.
    #[test]
    fn copies_of_one_report_count_once() {
        let src = |text: &str| Src {
            hit: Hit::default(),
            excerpt: text.into(),
            page: None,
            site_name: String::new(),
            rival: false,
            origin: false,
            from_reader: true,
            tried: true,
            angle: String::new(),
        };
        let words = |tag: &str, n: usize| (0..n).map(|i| format!("{tag}{i}")).collect::<Vec<_>>().join(" ");
        let agency = words("wage", 100);
        let own = format!("{} {}", words("wage", 40), words("union", 120));
        let srcs = [src(&agency), src(&format!("Lisbon, 30 December. {agency}")), src(&own), src(&words("bank", 100)), src("Too short to tell.")];
        assert_eq!(copies(&srcs), [None, Some(0), None, None, None], "an article that quotes the report and adds its own is another one");
        assert_eq!(read_count(&srcs), 3);
        assert!(sources_text(&srcs).contains("the same report as [1]"));
        let (a, b) = ("葡萄牙总统周二批准将最低工资提高到每月九百二十欧元，工会认为这仍然不够。".repeat(8), "芬兰购买反无人机雷达，国防部长表示明年春天交付第一批设备。".repeat(8));
        assert_eq!(copies(&[src(&a), src(&a), src(&b)])[1..], [Some(0), None]);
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
