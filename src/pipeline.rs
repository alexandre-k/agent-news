//! Building one story: plan → find coverage (including rival-country press) →
//! read it → weigh it in two passes → check its claims → keep only links that
//! were really found.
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
//! 6. truth check (big model): the main factual claims, those of the source under
//!    review first (the reader's link or the feed article), each given a verdict.
//!    The frame of reference: only the numbered sources count; agreement across
//!    rival blocs is the strongest evidence, one bloc or one government's state
//!    media counts as one voice, primary material beats commentary. Members then
//!    agree or disagree with each verdict, in public.
//! 7. normalise: every point carries `refs` (numbers into `refs[]`), and every ref
//!    is a search hit or the reader's link, so every link on the page is real.
//!
//! Three model passes because llm-gateway caps a reply at 4,096 tokens.
//! Stories keep headlines, links and summaries in our own words, never article text.

use crate::app::App;
use crate::llm::{LlmErr, Payer};
use crate::rivals;
use crate::search::{self, Hit, Query};
use crate::util;
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub const TOPICS: &[&str] = &[
    "world", "politics", "economy", "security", "tech", "science", "climate", "health", "society", "crypto",
];

#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub title: String,
    pub url: Option<String>,
    pub query: String,
    pub topic: String,
    pub trend: String,
    /// Extra context (trend signals, the snippet that suggested the story).
    pub context: String,
}

pub type Progress<'a> = &'a (dyn Fn(&str) + Send + Sync);

#[derive(Debug)]
pub enum BuildErr {
    Llm(LlmErr),
    NoSources,
}

impl std::fmt::Display for BuildErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BuildErr::Llm(e) => write!(f, "{e}"),
            BuildErr::NoSources => write!(f, "no coverage found for this story"),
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
\"extraRivals\": up to 2 more countries whose press would see this very differently (English names), or []";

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

/// Keywords for one language from the plan, when the plan gave some.
fn native(plan: &Value, lang: &str) -> Option<String> {
    plan["queries"][lang].as_str().map(str::trim).filter(|q| !q.is_empty() && lang != "en").map(str::to_string)
}

const WEIGH_A_SYS: &str = "You are an adversarial, scrupulously balanced news analyst preparing a debate brief. \
You get numbered sources from outlets in several countries, including countries rival to where the story comes from. \
Rules: write in English and in your own words; never copy more than 12 words from a source; \
every point cites the numbers of the sources it rests on in \"refs\"; a point from your own background knowledge gets \"refs\": [] and must be general context only; \
\"confirmed\" means reported consistently by sources that do not share a side (different countries or opposing camps), otherwise it is \"disputed\"; \
state-owned outlets speak for their government: say so in \"by\"; \
never invent sources, numbers or quotes. \
\"appeal\" says how a point persuades, as its side puts it: \"reason\" when it rests on evidence, data, documents or logic; \
\"emotion\" when it rests on fear, anger, pride, pity, outrage, hope, disgust, loyalty or loaded words, imagery and anecdotes; \
\"both\" when it does both. When it is emotion or both, name the main emotion in \"emotion\" (one word), else \"\". \
Judge the persuasion, not whether it is true. Return JSON only.";

const WEIGH_A_SHAPE: &str = r#"{
 "title": "neutral headline",
 "dek": "one-sentence summary",
 "question": "the debatable motion at the heart of the story, as a yes/no question",
 "sources": [{"n": 1, "outlet": "outlet name", "type": "news|official|blog|social|forum|research", "state": false, "titleEn": "English title if the original is not English, else \"\""}],
 "happened": [{"text": "", "refs": [1]}],
 "confirmed": [{"text": "", "refs": [1, 4]}],
 "disputed": [{"text": "the contested claim", "claims": [{"by": "who", "says": "their version", "refs": [2], "appeal": "reason|emotion|both", "emotion": ""}]}],
 "perspectives": [{"who": "party", "view": "their position", "refs": [3], "appeal": "reason|emotion|both", "emotion": ""}],
 "unknowns": [{"text": "what nobody has established yet", "refs": []}],
 "why": {"text": "why this matters, for whom", "refs": []}
}"#;

const WEIGH_B_SYS: &str = "You are moderating a debate between rival camps about a news story, using only the numbered sources. \
Make the strongest honest case on each side, then the strongest rebuttal to each point, so a reader sees where each argument breaks. \
Then cross-check: for each source from a rival or non-aligned country, say whether it agrees with, differs from, or contradicts the origin country's account, and how. \
Rules: English, your own words, at most 12 words quoted from any source; every point cites source numbers in \"refs\"; \
a point that rests on no source gets \"refs\": []; label state-owned outlets as the government's position; never invent facts. \
\"framing\" has one entry for every numbered source. Its \"tone\" is the article's own sentiment, read from its wording and emphasis, \
toward the story's central actor or development (named in \"toward\"): -2 hostile or alarmed, -1 critical or worried, 0 neutral or matter-of-fact, \
1 sympathetic or hopeful, 2 approving or celebratory. Tone is not truth: a calm article can be wrong and an angry one right. \
\"appeal\" says how a point persuades, as its side puts it: \"reason\" when it rests on evidence, data, documents or logic; \
\"emotion\" when it rests on fear, anger, pride, pity, outrage, hope, disgust, loyalty or loaded words, imagery and anecdotes; \
\"both\" when it does both. When it is emotion or both, name the main emotion in \"emotion\" (one word), else \"\". \
Judge the persuasion, not whether it is true. Return JSON only.";

const WEIGH_B_SHAPE: &str = r#"{
 "caseFor": [{"text": "argument for the motion", "by": "who argues it", "refs": [1], "appeal": "reason|emotion|both", "emotion": "", "rebuttal": {"text": "strongest reply", "by": "who", "refs": [5], "appeal": "reason", "emotion": ""}}],
 "caseAgainst": [{"text": "argument against", "by": "", "refs": [], "appeal": "emotion", "emotion": "fear", "rebuttal": {"text": "", "by": "", "refs": [], "appeal": "both", "emotion": "anger"}}],
 "crossCheck": [{"ref": 5, "stance": "agrees|differs|contradicts", "says": "what this outlet reports or claims differently"}],
 "crossVerdict": "one paragraph: what survives the cross-check, what does not",
 "blindSpots": [{"side": "which camp or outlet group", "omits": "what it leaves out", "refs": [2]}],
 "framing": [{"ref": 3, "angle": "how this outlet frames the story", "tone": 0, "toward": "who or what that tone is about", "appeal": "reason|emotion|both", "emotion": ""}]
}"#;

const TRUTH_SYS: &str = "You are a fact-checker who tests a story's claims against rival camps, to tell readers what holds up. \
Frame of reference: evidence counts only from the numbered sources, each labelled with its country and geopolitical bloc. \
List the 4 to 8 most consequential checkable factual claims: first those made by the source under review (marked \"the reader's link\") \
when there is one, then the main factual claims of the other camps. Opinions, predictions and value judgements are not claims: leave them out. \
Verdicts: \"supported\" when sources from different blocs, or primary material, confirm it; \"mixed\" when it is partly confirmed, \
or confirmed only within one camp; \"unsupported\" when nothing beyond the claimant backs it; \"false\" when sources from different blocs, \
or primary material, contradict it; \"unverifiable\" when these sources cannot settle it. \
Weighing: agreement between outlets of rival blocs is the strongest evidence; outlets of one bloc, or state media of one government, \
count as a single voice; primary material (official records, data, research, documents) beats commentary; a claimant never counts as \
evidence for its own claim; judge each claim on this evidence, never on an outlet's reputation alone, in either direction. \
Rules: English, your own words, at most 12 words quoted; \"refs\" are sources that support the claim, \"against\" those that contradict it; \
never invent sources, numbers or quotes. Return JSON only.";

const TRUTH_SHAPE: &str = r#"{
 "truthCheck": [{"claim": "the claim, stated neutrally", "by": "who makes it", "verdict": "supported|mixed|unsupported|false|unverifiable", "why": "the reason, in one or two sentences", "refs": [2, 5], "against": [3]}],
 "reliability": {"score": 0, "verdict": "one sentence: how far the source under review (or, without one, the main account) holds up"},
 "insight": "one paragraph: what a careful reader can take as established from all of this, and what stays open"
}"#;

pub const VERDICTS: &[&str] = &["supported", "mixed", "unsupported", "false", "unverifiable"];

/// Keep well-formed truth-check items only, with refs pointing at real sources.
fn clean_truth(t: &Value, n: usize) -> (Value, Value, String) {
    let claims: Vec<Value> = t["truthCheck"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let claim = util::clip(&s(&c["claim"]), 400);
            let verdict = s(&c["verdict"]).to_lowercase();
            if claim.is_empty() || !VERDICTS.contains(&verdict.as_str()) {
                return None;
            }
            Some(json!({
                "claim": claim,
                "by": util::clip(&s(&c["by"]), 120),
                "verdict": verdict,
                "why": util::clip(&s(&c["why"]), 600),
                "refs": clean_refs(&c["refs"], n),
                "against": clean_refs(&c["against"], n),
            }))
        })
        .take(8)
        .collect();
    let score = t["reliability"]["score"].as_f64().or_else(|| t["reliability"]["score"].as_str().and_then(|x| x.parse().ok()));
    let rel = match (score, s(&t["reliability"]["verdict"])) {
        (Some(sc), v) if !claims.is_empty() => json!({"score": sc.clamp(0.0, 100.0).round() as i64, "verdict": util::clip(&v, 400)}),
        _ => Value::Null,
    };
    (json!(claims), rel, util::clip(&s(&t["insight"]), 1_200))
}

#[derive(Debug, Clone)]
struct Src {
    hit: Hit,
    excerpt: String,
    rival: bool,
    origin: bool,
    from_reader: bool,
}

async fn gather(app: &App, plan: &Value, seed: &Seed, rivals: &[String], progress: Progress<'_>) -> (Vec<Src>, Vec<String>) {
    let max = app.cfg.max_sources.max(4);
    let query = plan["query"].as_str().filter(|q| !q.trim().is_empty()).unwrap_or(&seed.query).to_string();
    let query = if query.trim().is_empty() { seed.title.clone() } else { query };
    let span = "1w".to_string();
    let mut errors = vec![];
    // (hits, from a rival country, how many to take per round)
    let mut buckets: Vec<(Vec<Hit>, bool, usize)> = vec![];

    progress("search");
    let (general, e) = app.search.news(&Query { q: query.clone(), country: None, span: span.clone(), ..Default::default() }, 12).await;
    errors.extend(e);
    buckets.push((general, false, 3));
    progress("rivals");
    let rival_runs = rivals.iter().map(|c| {
        let lang = crate::index::country(c).and_then(|ct| ct.langs.first().cloned());
        let q = Query {
            q: query.clone(),
            country: Some(c.clone()),
            span: span.clone(),
            native: lang.as_deref().and_then(|l| native(plan, l)),
            lang,
        };
        async move { (c, app.search.news(&q, 5).await) }
    });
    let mut covered: HashSet<String> = HashSet::new();
    for (c, (h, e)) in futures_util::future::join_all(rival_runs).await {
        errors.extend(e.into_iter().map(|x| format!("{c}: {x}")));
        if !h.is_empty()
            && let Some(l) = crate::index::country(c).and_then(|ct| ct.langs.first())
        {
            covered.insert(l.clone());
        }
        buckets.push((h, true, 2));
    }
    // Every search language that no rival country already brought: one or two
    // sources each, so a story is read in more than English.
    let all_langs = app.search.langs();
    let langs: Vec<&String> = all_langs.iter().filter(|l| l.as_str() != "en" && !covered.contains(*l)).collect();
    let mut lang_buckets = vec![];
    if !langs.is_empty() {
        progress("languages");
        let runs = langs.iter().map(|l| {
            let q = Query { q: query.clone(), country: None, span: span.clone(), lang: Some((*l).clone()), native: native(plan, l) };
            async move { (*l, app.search.news(&q, 4).await) }
        });
        for (l, (h, e)) in futures_util::future::join_all(runs).await {
            errors.extend(e.into_iter().map(|x| format!("{l}: {x}")));
            lang_buckets.push((h, false, 1));
        }
    }
    for q in plan["web"].as_array().into_iter().flatten().filter_map(|q| q.as_str()).take(3) {
        progress("web");
        let (h, e) = app.search.web(q, 5).await;
        errors.extend(e);
        buckets.push((h, false, 3));
    }
    // After the primary material, so a small MAX_SOURCES still keeps it.
    buckets.extend(lang_buckets);

    // Interleave buckets so every camp is represented before any gets a 4th source.
    let mut seen_url = HashSet::new();
    let mut per_site: HashMap<String, usize> = HashMap::new();
    let mut picked: Vec<Src> = vec![];
    if let Some(u) = &seed.url {
        seen_url.insert(u.clone());
        per_site.insert(search::domain(u), 1);
        picked.push(Src {
            hit: Hit { title: seed.title.clone(), url: u.clone(), backend: "reader".into(), ..Default::default() },
            excerpt: seed.context.clone(),
            rival: false,
            origin: true,
            from_reader: true,
        });
    }
    let mut idx = vec![0usize; buckets.len()];
    loop {
        let mut progressed = false;
        for (b, (hits, is_rival, take)) in buckets.iter().enumerate() {
            let take = *take;
            let mut took = 0;
            while idx[b] < hits.len() && took < take && picked.len() < max {
                let h = &hits[idx[b]];
                idx[b] += 1;
                let site = h.domain();
                if site.is_empty() || !seen_url.insert(h.url.clone()) || per_site.get(&site).copied().unwrap_or(0) >= 3 {
                    continue;
                }
                *per_site.entry(site).or_default() += 1;
                let country = rivals::canon(&h.country);
                picked.push(Src {
                    hit: h.clone(),
                    excerpt: h.snippet.clone(),
                    rival: *is_rival || (!country.is_empty() && rivals.contains(&country)),
                    origin: false,
                    from_reader: false,
                });
                took += 1;
                progressed = true;
            }
        }
        if !progressed || picked.len() >= max {
            break;
        }
    }

    // Read the pages (bounded, concurrent). Text is used for this analysis only.
    progress("read");
    let chars = 1_600;
    let jobs: Vec<(usize, String, bool)> = picked
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.hit.url.clone(), s.from_reader && s.excerpt.len() > 400))
        .collect();
    let fetched: Vec<(usize, Option<search::Page>)> = fetch_all(&app.search, jobs, chars).await;
    for (i, p) in fetched {
        if let Some(p) = p {
            let s = &mut picked[i];
            if !p.text.is_empty() {
                s.excerpt = p.text;
            }
            if s.hit.title.is_empty() {
                s.hit.title = p.title;
            }
            if s.hit.lang.is_empty() {
                s.hit.lang = p.lang;
            }
        }
    }
    (picked, errors)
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
                (i, crate::polite::why("read a source", search.page(&url, chars)).await.ok())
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
            " | the reader's link (source under review)"
        } else if s.rival {
            " | rival or non-aligned press"
        } else {
            ""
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

fn list(v: &Value, max: usize) -> Value {
    json!(v.as_array().cloned().unwrap_or_default().into_iter().take(max).collect::<Vec<_>>())
}

pub async fn build(app: &App, seed: &Seed, payer: &Payer, progress: Progress<'_>) -> Result<Value, BuildErr> {
    let cfg = &app.cfg;
    // 1. plan
    progress("plan");
    let lead = format!(
        "Lead: {}\nLink: {}\nContext: {}",
        seed.title,
        seed.url.as_deref().unwrap_or("none"),
        util::clip(&seed.context, 1_500)
    );
    let plan = app.llm.json(payer, &cfg.model_fast, &plan_sys(&app.search.langs()), &lead, 1_000).await?;
    let topic = s(&plan["topic"]).to_lowercase();
    let topic = if TOPICS.contains(&topic.as_str()) {
        topic
    } else if TOPICS.contains(&seed.topic.as_str()) {
        seed.topic.clone()
    } else {
        "world".into()
    };
    let origin = s(&plan["origin"]["country"]);
    let mut rival_list = rivals::rivals(&origin, &topic, 3);
    for c in plan["extraRivals"].as_array().into_iter().flatten().filter_map(|c| c.as_str()).take(2) {
        let c = rivals::canon(c);
        if !c.is_empty() && c != rivals::canon(&origin) && !rival_list.contains(&c) {
            rival_list.push(c);
        }
    }

    // 2–3. gather and read
    let (srcs, errors) = gather(app, &plan, seed, &rival_list, progress).await;
    if srcs.is_empty() {
        return Err(BuildErr::NoSources);
    }
    let n = srcs.len();
    let text = sources_text(&srcs);
    let headline = {
        let h = s(&plan["headline"]);
        if h.is_empty() { seed.title.clone() } else { h }
    };
    let parties = plan["parties"].to_string();
    let frame = format!(
        "Story: {headline}\nComes mainly from: {}\nRival / non-aligned countries checked: {}\nParties: {parties}\n\nSources:\n{text}",
        if origin.is_empty() { "unclear" } else { &origin },
        rival_list.join(", "),
    );

    // 4. weigh A
    progress("weigh");
    let a = app
        .llm
        .json(
            payer,
            &cfg.model_analysis,
            WEIGH_A_SYS,
            &format!("{frame}\nReturn JSON with this shape (3 to 6 items per list where the sources allow):\n{WEIGH_A_SHAPE}"),
            3_600,
        )
        .await?;
    let a = clean(&a, n);
    let question = {
        let q = s(&a["question"]);
        if q.is_empty() { format!("Is the main account of \"{headline}\" right?") } else { q }
    };

    // 5. weigh B
    progress("debate");
    let b = app
        .llm
        .json(
            payer,
            &cfg.model_analysis,
            WEIGH_B_SYS,
            &format!(
                "{frame}\nMotion: {question}\nWhat happened (from the first pass): {}\nReturn JSON with this shape (2 to 4 arguments per side):\n{WEIGH_B_SHAPE}",
                a["happened"]
            ),
            4_800,
        )
        .await?;
    let b = clean(&b, n);

    // 6. truth check: claim by claim, cross-bloc corroboration first. A failure
    // here leaves the rest of the story intact.
    progress("truth");
    let reader = srcs.iter().position(|x| x.from_reader).map(|i| format!("Source under review: [{}]\n", i + 1)).unwrap_or_default();
    let t = match app
        .llm
        .json(
            payer,
            &cfg.model_analysis,
            TRUTH_SYS,
            &format!(
                "{frame}{reader}Confirmed so far: {}\nDisputed so far: {}\nCross-check verdict: {}\nReturn JSON with this shape:\n{TRUTH_SHAPE}",
                a["confirmed"], a["disputed"], b["crossVerdict"]
            ),
            2_400,
        )
        .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("truth check failed: {e}");
            Value::Null
        }
    };
    let (truth, reliability, insight) = clean_truth(&t, n);

    // 7. normalise refs: facts from search, labels from the model.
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
    let rival_found = refs.iter().filter(|r| r["rival"] == true).count();
    let now = crate::now();
    let title = {
        let t = s(&a["title"]);
        if t.is_empty() { headline.clone() } else { util::clip(&t, 200) }
    };
    Ok(json!({
        "v": 2,
        "title": title,
        "dek": util::clip(&s(&a["dek"]), 400),
        "topic": topic,
        "trend": seed.trend,
        "question": question,
        "origin": {"country": origin_c, "bloc": rivals::bloc(&origin_c)},
        "rivals": rival_list,
        "parties": list(&plan["parties"], 5),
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
        "truthCheck": truth,
        "reliability": reliability,
        "insight": insight,
        "refs": refs,
        "notes": {
            "thin": n < 4,
            "noRivals": rival_found == 0,
            "searchErrors": errors.len(),
            "backends": app.search.configured(),
        },
        "models": {"analysis": cfg.model_analysis, "plan": cfg.model_fast},
        "seed": {"title": seed.title, "url": seed.url},
        "built": now,
        "day": util::day(now),
    }))
}

const ASK_SYS: &str = "You answer a reader's question about one news story. Use the story brief and the numbered sources; \
cite source numbers in \"refs\"; if the sources do not settle it, say so plainly and set \"unsure\": true; \
present each side fairly; your own words, at most 12 words quoted. Answer in the reader's language. \
Return JSON only: {\"answer\": \"2 to 6 sentences\", \"refs\": [1], \"unsure\": false}";

pub async fn ask(app: &App, story: &Value, question: &str, lang_name: &str, payer: &Payer) -> Result<Value, BuildErr> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn truth_check_is_cleaned() {
        let t = json!({
            "truthCheck": [
                {"claim": " A happened ", "by": "Site X", "verdict": "Supported", "why": "two blocs agree", "refs": [1, 9, "2"], "against": [3]},
                {"claim": "", "verdict": "false"},
                {"claim": "B", "verdict": "probably"},
            ],
            "reliability": {"score": "140", "verdict": "holds up"},
            "insight": "A is established."
        });
        let (c, r, i) = clean_truth(&t, 3);
        assert_eq!(c.as_array().unwrap().len(), 1);
        assert_eq!(c[0]["claim"], "A happened");
        assert_eq!(c[0]["verdict"], "supported");
        assert_eq!(c[0]["refs"], json!([1, 2]));
        assert_eq!(c[0]["against"], json!([3]));
        assert_eq!(r["score"], 100);
        assert_eq!(i, "A is established.");
        let (c, r, _) = clean_truth(&Value::Null, 3);
        assert!(c.as_array().unwrap().is_empty());
        assert!(r.is_null());
    }

    #[test]
    fn ref_counting() {
        let mut m = HashMap::new();
        count_refs(&json!({"a": [{"refs": [1, 2]}, {"refs": [2]}], "b": {"refs": [2]}}), &mut m);
        assert_eq!(m[&2], 3);
        assert_eq!(m[&1], 1);
    }
}
