//! The local news index: headlines and publisher summaries from about 1,500
//! outlets in 175 countries (the outlet-origins crate), read from their RSS or Atom feeds
//! every INDEX_INTERVAL_MIN minutes and kept INDEX_KEEP_DAYS days in Postgres,
//! searched with Postgres text search. It answers when GDELT or the paid APIs do
//! not, and it is where most non-English coverage comes from.
//!
//! Only what a feed itself publishes is stored: the title, the link and the
//! publisher's own short summary. Article text is never kept here.
//!
//! With CCNEWS_FILES_PER_DAY above 0, Common Crawl's CC-NEWS archive (news pages
//! crawled worldwide, about 1 GB per file) adds the title and description of
//! every page it holds, for outlets that have no feed.

use crate::http::App;
use crate::crawl::feeds;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

const LOCK: i64 = 724_118_103;
const CC_LOCK: i64 = 724_118_104;
const COUNTRIES: &str = include_str!("../../data/countries.tsv");
/// Where feeds usually live when the home page names none.
const COMMON_FEEDS: &[&str] = &["/feed", "/rss", "/rss.xml", "/feed.xml", "/index.xml", "/atom.xml", "/feeds/all.rss", "/rss/index.xml"];

#[derive(Debug, Clone, Default, PartialEq)]
pub struct NewsItem {
    pub url: String,
    pub source: String,
    pub country: String,
    pub lang: String,
    pub title: String,
    pub summary: String,
    pub published: i64,
    pub seen: i64,
    pub via: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outlet {
    pub country: String,
    pub lang: String,
    pub name: String,
    pub home: String,
    pub feed: Option<String>,
}

impl Outlet {
    /// An outlet of the outlet-origins list; None for a site that is only known by
    /// its domain, which has no home page to read a feed from.
    fn from_origins(o: &outlet_origins::Outlet) -> Option<Outlet> {
        Some(Outlet {
            country: o.country.as_deref().map(name_of_code).or_else(|| o.scope.clone()).unwrap_or_default(),
            lang: o.language.clone().unwrap_or_default(),
            name: o.name.clone(),
            home: o.home.clone()?,
            feed: None,
        })
    }
}

/// The name the site uses for a country code of the outlet-origins lists.
pub fn name_of_code(code: &str) -> String {
    if code == "EU" {
        return crate::crawl::rivals::canon(code);
    }
    countries().iter().find(|c| c.iso2 == code).map(|c| c.name.clone()).unwrap_or_default()
}

/// Read an outlets list: a copy of outlet-origins' data/outlets.tsv, or lines of
/// country name, language, name, home page and, when the home page names none, the
/// feed address. Returns the outlets and the lines that could not be read.
pub fn parse_outlets(text: &str) -> (Vec<Outlet>, Vec<String>) {
    if text.starts_with("domain\t") {
        return match outlet_origins::Origins::parse(text) {
            Ok(o) => (o.outlets().iter().filter_map(Outlet::from_origins).collect(), vec![]),
            Err(problems) => (vec![], problems),
        };
    }
    let mut out = vec![];
    let mut problems = vec![];
    let mut seen = std::collections::HashSet::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('\t').map(str::trim).collect();
        if f.len() < 4 || !f[3].starts_with("http") {
            problems.push(format!("line {}: needs country, language, name and home page", i + 1));
            continue;
        }
        if !seen.insert(f[3].to_string()) {
            problems.push(format!("line {}: {} is listed twice", i + 1, f[3]));
            continue;
        }
        out.push(Outlet {
            country: crate::crawl::rivals::canon(f[0]),
            lang: f[1].to_ascii_lowercase(),
            name: f[2].to_string(),
            home: f[3].to_string(),
            feed: f.get(4).filter(|u| u.starts_with("http")).map(|u| u.to_string()),
        });
    }
    (out, problems)
}

/// The outlets list: OUTLETS_FILE when set and readable, else the built-in one.
pub fn outlets() -> Vec<Outlet> {
    own_outlets().unwrap_or_else(|| outlet_origins::outlets().iter().filter_map(Outlet::from_origins).collect())
}

/// The outlets in OUTLETS_FILE, when it is set and has any.
fn own_outlets() -> Option<Vec<Outlet>> {
    if let Some(p) = std::env::var("OUTLETS_FILE").ok().filter(|p| !p.trim().is_empty()) {
        match std::fs::read_to_string(&p) {
            Ok(t) => {
                let (o, problems) = parse_outlets(&t);
                for e in problems.iter().take(20) {
                    tracing::warn!("index: {p}: {e}");
                }
                if !o.is_empty() {
                    return Some(o);
                }
            }
            Err(e) => tracing::warn!("index: {p}: {e}, using the built-in list"),
        }
    }
    None
}

/// The lookup by host: the built-in one, or one over OUTLETS_FILE and the sites
/// outlet-origins knows by their domain alone.
fn origins() -> &'static outlet_origins::Origins {
    static OWN: OnceLock<Option<outlet_origins::Origins>> = OnceLock::new();
    OWN.get_or_init(|| {
        let own = own_outlets()?.into_iter().map(|o| {
            let code = country(&o.country).map(|c| c.iso2.clone());
            outlet_origins::Outlet {
                domain: crate::crawl::search::domain(&o.home),
                name: o.name,
                scope: code.is_none().then_some(o.country),
                country: code,
                language: Some(o.lang),
                home: Some(o.home),
                notes: None,
            }
        });
        let known = outlet_origins::outlets().iter().filter(|o| o.home.is_none()).cloned();
        Some(outlet_origins::Origins::new(known.chain(own)))
    })
    .as_ref()
    .unwrap_or_else(|| outlet_origins::origins())
}

// ── countries ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Country {
    pub name: String,
    pub iso2: String,
    /// Main language first.
    pub langs: Vec<String>,
    /// Google News editions, "JP:ja".
    pub editions: Vec<String>,
}

fn countries() -> &'static Vec<Country> {
    static C: OnceLock<Vec<Country>> = OnceLock::new();
    C.get_or_init(|| {
        COUNTRIES
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let list = |i: usize| f.get(i).map(|v| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default();
                Some(Country { name: f.first()?.to_string(), iso2: f.get(1)?.to_string(), langs: list(2), editions: list(3) })
            })
            .collect()
    })
}

/// A country by any name rivals::canon understands, or by its ISO code.
pub fn country(name: &str) -> Option<&'static Country> {
    let c = crate::crawl::rivals::canon(name);
    countries().iter().find(|x| x.name == c || x.iso2.eq_ignore_ascii_case(name.trim()))
}

/// "united states" → "United States", for display and for Wikipedia titles.
pub fn title_case(name: &str) -> String {
    name.split(' ')
        .enumerate()
        .map(|(i, w)| {
            if i > 0 && matches!(w, "of" | "the" | "and") {
                return w.to_string();
            }
            w.split('-')
                .map(|p| {
                    let mut c = p.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The Google News edition for a language when no country is asked for.
pub fn edition_for_lang(lang: &str) -> Option<String> {
    let fixed = match lang {
        "en" => Some("US:en"),
        "es" => Some("MX:es-419"),
        "pt" => Some("BR:pt-419"),
        "ar" => Some("EG:ar"),
        "zh" => Some("TW:zh-Hant"),
        "fr" => Some("FR:fr"),
        "de" => Some("DE:de"),
        "hi" => Some("IN:hi"),
        _ => None,
    };
    if let Some(f) = fixed {
        return Some(f.to_string());
    }
    countries().iter().flat_map(|c| c.editions.iter()).find(|e| edition_lang(e) == lang).cloned()
}

/// All Google News editions for a language across countries (default first).
pub fn editions_for_lang(lang: &str) -> Vec<String> {
    let mut out = vec![];
    if let Some(first) = edition_for_lang(lang) {
        out.push(first);
    }
    for c in countries() {
        for e in &c.editions {
            if edition_lang(e) == lang && !out.contains(e) {
                out.push(e.clone());
            }
        }
    }
    out
}

/// Country name for a Google News edition ("GB:en" → "united kingdom").
pub fn country_of_edition(ceid: &str) -> String {
    let iso = ceid.split(':').next().unwrap_or("");
    countries()
        .iter()
        .find(|c| c.iso2.eq_ignore_ascii_case(iso))
        .map(|c| c.name.clone())
        .unwrap_or_default()
}

/// Globally interleaved list of origin countries that have Google News editions,
/// so round-robin selection alternates regions rather than clustering in one area.
pub fn origin_countries() -> Vec<&'static str> {
    const PREFERRED: &[&str] = &[
        "united kingdom", "japan", "brazil", "france", "india", "germany",
        "south africa", "canada", "south korea", "mexico", "italy", "australia",
        "nigeria", "spain", "indonesia", "poland", "argentina", "netherlands",
        "egypt", "sweden", "singapore", "turkey", "united states", "kenya",
        "colombia", "switzerland", "vietnam", "ireland", "philippines", "belgium",
        "israel", "new zealand", "chile", "austria", "pakistan", "norway",
        "peru", "portugal", "thailand", "greece", "taiwan", "malaysia",
        "czech republic", "ukraine", "united arab emirates", "romania", "saudi arabia",
    ];
    let mut out: Vec<&'static str> = PREFERRED
        .iter()
        .copied()
        .filter(|name| countries().iter().any(|c| c.name == *name && !c.editions.is_empty()))
        .collect();
    for c in countries() {
        if !c.editions.is_empty() && !out.contains(&c.name.as_str()) {
            out.push(c.name.as_str());
        }
    }
    out
}

static ORIGIN_RR_POS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static ORIGIN_RR_INIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Advance and persist the round-robin origin-country cursor, returning `count` countries.
pub async fn next_origin_countries(db: &crate::storage::Db, count: usize) -> Vec<String> {
    let list = origin_countries();
    if list.is_empty() || count == 0 {
        return vec![];
    }
    if !ORIGIN_RR_INIT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        if let Ok(Some((v, _))) = db.kv_get("origin_rr").await {
            if let Some(idx) = v["pos"].as_u64() {
                ORIGIN_RR_POS.store((idx as usize) % list.len(), std::sync::atomic::Ordering::SeqCst);
            }
        }
    }
    let take = count.min(list.len());
    let start = ORIGIN_RR_POS.fetch_add(take, std::sync::atomic::Ordering::SeqCst);
    let next_pos = (start + take) % list.len();
    let _ = db.kv_set("origin_rr", &serde_json::json!({"pos": next_pos}), crate::now()).await;
    (0..take).map(|i| list[(start + i) % list.len()].to_string()).collect()
}

/// Pick the next Google News edition for `lang` in round-robin order.
pub async fn next_edition_for_lang(db: &crate::storage::Db, lang: &str) -> Option<String> {
    let eds = editions_for_lang(lang);
    if eds.is_empty() {
        return None;
    }
    if eds.len() == 1 {
        return Some(eds[0].clone());
    }
    let key = format!("edition_rr_{lang}");
    let idx = db
        .kv_get(&key)
        .await
        .ok()
        .flatten()
        .and_then(|(v, _)| v["pos"].as_u64())
        .unwrap_or(0) as usize;
    let chosen = eds[idx % eds.len()].clone();
    let _ = db.kv_set(&key, &serde_json::json!({"pos": (idx + 1) % eds.len()}), crate::now()).await;
    Some(chosen)
}

/// "BR:pt-419" → "pt".
pub fn edition_lang(ceid: &str) -> String {
    ceid.split(':').nth(1).unwrap_or("").split('-').next().unwrap_or("").to_string()
}

/// Google News's (hl, gl, ceid) for an edition.
pub fn edition_params(ceid: &str) -> (String, String, String) {
    let (gl, l) = ceid.split_once(':').unwrap_or(("US", "en"));
    let hl = match l {
        "zh-Hans" => "zh-CN".to_string(),
        "zh-Hant" if gl == "HK" => "zh-HK".to_string(),
        "zh-Hant" => "zh-TW".to_string(),
        "pt-419" => "pt-BR".to_string(),
        "pt-150" => "pt-PT".to_string(),
        "es-419" => "es-419".to_string(),
        other => format!("{other}-{gl}"),
    };
    (hl, gl.to_string(), ceid.to_string())
}

/// Country of a site: the one the outlet list gives, else the one its ending names
/// (".jp" → japan). A region ("africa") for an outlet listed under one.
pub fn country_of_host(host: &str) -> String {
    let o = origins();
    match o.country_of(host) {
        Some(c) => name_of_code(c),
        None => o.scope_of(host).filter(|s| *s != "global").unwrap_or_default().to_string(),
    }
}

// ── dates ───────────────────────────────────────────────────────────────────

use crate::util::{civil_from_days, days_from_civil};

fn num(s: &str) -> Option<i64> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn offset_secs(z: &str) -> Option<i64> {
    let z = z.trim();
    match z.to_ascii_uppercase().as_str() {
        "" | "Z" | "GMT" | "UT" | "UTC" => return Some(0),
        "EST" => return Some(-5 * 3600),
        "EDT" | "CST" => return Some(if z.eq_ignore_ascii_case("EDT") { -4 } else { -6 } * 3600),
        "CDT" => return Some(-5 * 3600),
        "MST" => return Some(-7 * 3600),
        "MDT" => return Some(-6 * 3600),
        "PST" => return Some(-8 * 3600),
        "PDT" => return Some(-7 * 3600),
        "JST" => return Some(9 * 3600),
        "CET" => return Some(3600),
        "CEST" => return Some(2 * 3600),
        _ => {}
    }
    let sign = match z.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return Some(0),
    };
    let digits: String = z[1..].chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() < 2 {
        return None;
    }
    let h = num(&digits[..2])?;
    let m = if digits.len() >= 4 { num(&digits[2..4])? } else { 0 };
    Some(sign * (h * 3600 + m * 60))
}

fn hms(t: &str) -> Option<i64> {
    let p: Vec<&str> = t.split(':').collect();
    let h = num(p.first()?)?;
    let m = num(p.get(1)?)?;
    let s = p.get(2).map(|s| s.split('.').next().unwrap_or("0")).and_then(num).unwrap_or(0);
    (h < 24 && m < 60 && s < 61).then_some(h * 3600 + m * 60 + s)
}

/// Unix seconds from an RSS (RFC 2822) or Atom (RFC 3339) date; None when unreadable.
pub fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() >= 10 && s.as_bytes()[4] == b'-' && s.as_bytes()[7] == b'-' {
        let (y, m, d) = (num(&s[..4])?, num(&s[5..7])?, num(&s[8..10])?);
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        let rest = s[10..].trim_start_matches(['T', 't', ' ']);
        let mut secs = 0;
        let mut off = 0;
        if !rest.is_empty() {
            let cut = rest.find(['Z', 'z', '+', '-']).unwrap_or(rest.len());
            secs = hms(&rest[..cut])?;
            off = offset_secs(&rest[cut..])?;
        }
        return Some(days_from_civil(y, m, d) * 86_400 + secs - off);
    }
    // RFC 2822: [Day,] DD Mon YYYY HH:MM[:SS] [zone]
    let s = s.split_once(',').map(|(_, r)| r).unwrap_or(s);
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() < 4 {
        return None;
    }
    let d = num(p[0])?;
    let mon = p[1].to_ascii_lowercase();
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"]
        .iter()
        .position(|x| mon.starts_with(x))? as i64
        + 1;
    let mut y = num(p[2])?;
    if y < 100 {
        y += 2000;
    }
    let secs = hms(p[3])?;
    let off = p.get(4).map(|z| offset_secs(z).unwrap_or(0)).unwrap_or(0);
    if !(1..=31).contains(&d) {
        return None;
    }
    Some(days_from_civil(y, m, d) * 86_400 + secs - off)
}

// ── queries ─────────────────────────────────────────────────────────────────

/// Scripts written without spaces between words: word search cannot split them.
pub fn unspaced(t: &str) -> bool {
    t.chars().any(|c| {
        matches!(c as u32,
            0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
            | 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF)
    })
}

/// A query as AND of OR groups: `a b` is two groups, `(a OR b OR "c d")` one group
/// of three, `a OR b` one group. Words are lower-cased and stripped of punctuation.
pub fn parse_query(q: &str) -> Vec<Vec<String>> {
    let mut groups: Vec<Vec<String>> = vec![];
    let mut paren: Option<Vec<String>> = None;
    let mut or_next = false;
    let mut chars = q.chars().peekable();
    let push = |term: String, groups: &mut Vec<Vec<String>>, paren: &mut Option<Vec<String>>, or_next: &mut bool| {
        let t: String = term
            .chars()
            .map(|c| if c.is_alphanumeric() || unspaced(&c.to_string()) { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if t.is_empty() || (t.chars().count() < 2 && t.is_ascii()) {
            return;
        }
        if let Some(p) = paren.as_mut() {
            p.push(t);
        } else if *or_next && !groups.is_empty() {
            groups.last_mut().unwrap().push(t);
        } else {
            groups.push(vec![t]);
        }
        *or_next = false;
    };
    while let Some(c) = chars.next() {
        match c {
            '(' => paren = Some(vec![]),
            ')' => {
                if let Some(p) = paren.take().filter(|p| !p.is_empty()) {
                    if or_next && !groups.is_empty() {
                        groups.last_mut().unwrap().extend(p);
                    } else {
                        groups.push(p);
                    }
                    or_next = false;
                }
            }
            '"' => {
                let mut t = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    t.push(c);
                }
                push(t, &mut groups, &mut paren, &mut or_next);
            }
            c if c.is_whitespace() => {}
            c => {
                let mut t = c.to_string();
                while let Some(&n) = chars.peek() {
                    if n.is_whitespace() || n == '(' || n == ')' || n == '"' {
                        break;
                    }
                    t.push(n);
                    chars.next();
                }
                if t == "OR" || t == "|" {
                    or_next = true;
                } else {
                    push(t, &mut groups, &mut paren, &mut or_next);
                }
            }
        }
    }
    if let Some(p) = paren.filter(|p| !p.is_empty()) {
        groups.push(p);
    }
    groups.truncate(8);
    groups
}

/// tsquery text for one term: words joined as a phrase, the last one as a prefix
/// when it is long enough to be a stem ("tariffs" also finds "tariff…").
fn ts_term(t: &str) -> String {
    let words: Vec<String> = t.split_whitespace().map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>()).filter(|w| !w.is_empty()).collect();
    let n = words.len();
    words
        .into_iter()
        .enumerate()
        .map(|(i, w)| if i + 1 == n && w.chars().count() >= 5 { format!("{w}:*") } else { w })
        .collect::<Vec<_>>()
        .join(" <-> ")
}

pub type Params = Vec<Box<dyn tokio_postgres::types::ToSql + Sync + Send>>;

/// SQL that finds items matching the first `need` groups, ranked by text match
/// and recency, with optional country and language filters.
pub fn sql_for(groups: &[Vec<String>], need: usize, country: &str, lang: &str, since: i64, now: i64, limit: i64) -> (String, Params) {
    let mut p: Params = vec![Box::new(since)];
    let mut conds = vec!["published >= $1".to_string()];
    for g in groups.iter().take(need) {
        let mut parts = vec![];
        let ts: Vec<String> = g.iter().filter(|t| !unspaced(t)).map(|t| ts_term(t)).filter(|t| !t.is_empty()).collect();
        if !ts.is_empty() {
            p.push(Box::new(ts.iter().map(|t| format!("({t})")).collect::<Vec<_>>().join(" | ")));
            parts.push(format!("tsv @@ to_tsquery('simple', ${})", p.len()));
        }
        for t in g.iter().filter(|t| unspaced(t)) {
            p.push(Box::new(format!("%{}%", t.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))));
            parts.push(format!("(title || ' ' || summary) ILIKE ${}", p.len()));
        }
        if !parts.is_empty() {
            conds.push(format!("({})", parts.join(" OR ")));
        }
    }
    if !country.is_empty() {
        p.push(Box::new(country.to_string()));
        conds.push(format!("country = ${}", p.len()));
    }
    if !lang.is_empty() {
        p.push(Box::new(lang.to_string()));
        conds.push(format!("lang = ${}", p.len()));
    }
    let all: Vec<String> = groups.iter().flatten().filter(|t| !unspaced(t)).map(|t| ts_term(t)).filter(|t| !t.is_empty()).map(|t| format!("({t})")).collect();
    let rank = if all.is_empty() {
        "1.0".to_string()
    } else {
        p.push(Box::new(all.join(" | ")));
        format!("(0.1 + ts_rank(tsv, to_tsquery('simple', ${})))", p.len())
    };
    p.push(Box::new(now));
    let now_i = p.len();
    p.push(Box::new(limit));
    let sql = format!(
        "SELECT url, source, country, lang, title, summary, published, seen, via FROM news_items WHERE {}
         ORDER BY {rank} / (1.0 + GREATEST(${now_i} - published, 0) / 86400.0) DESC LIMIT ${}",
        conds.join(" AND "),
        p.len()
    );
    (sql, p)
}

/// "1d" / "2w" / "12h" → seconds (GDELT timespan style); default one week.
pub fn span_secs(span: &str) -> i64 {
    let s = span.trim();
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()));
    let n: i64 = n.parse().unwrap_or(1);
    match unit.trim().to_ascii_lowercase().as_str() {
        "h" | "hour" | "hours" => n * 3_600,
        "d" | "day" | "days" => n * 86_400,
        "w" | "week" | "weeks" => n * 7 * 86_400,
        "m" | "month" | "months" => n * 30 * 86_400,
        "min" => n * 60,
        _ => 7 * 86_400,
    }
}

/// Search the index: every group first, then only the first two (the planner
/// puts the strongest words first), as GDELT's fallback does.
pub async fn search(db: &crate::storage::Db, q: &str, country: &str, lang: &str, span: &str, n: usize) -> Result<Vec<NewsItem>, String> {
    let groups = parse_query(q);
    if groups.is_empty() {
        return Ok(vec![]);
    }
    let now = crate::now();
    let since = now - span_secs(span);
    let country = if country.is_empty() { String::new() } else { crate::crawl::rivals::canon(country) };
    let (sql, p) = sql_for(&groups, groups.len(), &country, lang, since, now, n as i64);
    let hits = db.search_items(&sql, &p).await?;
    if !hits.is_empty() || groups.len() <= 2 {
        return Ok(hits);
    }
    let (sql, p) = sql_for(&groups, 2, &country, lang, since, now, n as i64);
    db.search_items(&sql, &p).await
}

// ── reading the feeds ───────────────────────────────────────────────────────

fn to_items(o: &Outlet, f: &feeds::Feed, now: i64, keep: i64) -> Vec<NewsItem> {
    f.items
        .iter()
        .filter_map(|i| {
            let published = parse_date(&i.published).unwrap_or(now).min(now);
            (published >= now - keep).then(|| NewsItem {
                url: i.url.clone(),
                source: o.name.clone(),
                country: o.country.clone(),
                lang: o.lang.clone(),
                title: i.title.clone(),
                summary: i.summary.clone(),
                published,
                seen: now,
                via: "rss".into(),
            })
        })
        .collect()
}

async fn try_feed(app: &App, url: &str) -> Option<(String, feeds::Feed)> {
    let (fin, body) = app.search.get_capped(url, 3_000_000).await.ok()?;
    let f = feeds::parse(&body);
    (!f.items.is_empty()).then_some((fin, f))
}

/// The outlet's feed and its items: the known feed first, else what the home page
/// names, else the usual addresses.
async fn read_outlet(app: &App, o: &Outlet, cached: Option<&str>) -> Result<(String, feeds::Feed), String> {
    if let Some(u) = o.feed.as_deref().or(cached)
        && let Some(r) = try_feed(app, u).await
    {
        return Ok(r);
    }
    let (fin, body) = app.search.get_capped(&o.home, 2_000_000).await?;
    let f = feeds::parse(&body);
    if !f.items.is_empty() {
        return Ok((fin, f));
    }
    if let Some(found) = feeds::discover(&body, &fin)
        && let Some(r) = try_feed(app, &found).await
    {
        return Ok(r);
    }
    let base = reqwest::Url::parse(&fin).map_err(|e| e.to_string())?;
    let prefix = base.path().trim_end_matches('/').to_string();
    for p in COMMON_FEEDS {
        // A home page under a path (bbc.com/persian) keeps it: /persian/rss.xml.
        for cand in [format!("{prefix}{p}"), p.to_string()] {
            if let Ok(u) = base.join(&cand)
                && let Some(r) = try_feed(app, u.as_str()).await
            {
                return Ok(r);
            }
            if prefix.is_empty() {
                break;
            }
        }
    }
    Err("no feed found on the home page or at the usual addresses".into())
}

fn jitter(s: &str) -> i64 {
    s.bytes().fold(0i64, |a, b| (a * 31 + b as i64) % 600)
}

/// Read every outlet that is due. Returns counts; `left` are outlets that failed
/// while the internet line refused connections: still due, and not blamed.
pub async fn run_pass(app: &App) -> Result<Value, String> {
    let Some(lock) = app.db.try_lock(LOCK).await? else {
        return Err("another index pass is running".into());
    };
    let r = run_pass_locked(app, outlets()).await;
    crate::storage::Db::unlock(lock, LOCK).await;
    r
}

/// Remember one read and when the outlet is due again. Unsaved, it would be read
/// again on every pass, so a database error here is logged.
async fn save_result(app: &App, o: &Outlet, r: Result<(&str, usize), &str>, now: i64, wait: i64) {
    let (feed, n, error) = match r {
        Ok((f, n)) => (Some(f), n, String::new()),
        Err(e) => (None, 0, crate::util::clip(e, 200)),
    };
    if let Err(e) = app.db.outlet_result(&o.home, feed, &error, n as i32, now, now + wait + jitter(&o.home)).await {
        tracing::warn!("index: could not save when {} was read: {e}", o.home);
    }
}

/// An outlet that failed on its own waits twice as long each time in a row, up to a day.
async fn outlet_failed(app: &App, state: &HashMap<String, (Option<String>, i64, i32)>, o: &Outlet, error: &str, every: i64) {
    let fails = state.get(&o.home).map(|s| s.2).unwrap_or(0);
    save_result(app, o, Err(error), crate::now(), (every << (fails.clamp(0, 5) as u32)).min(86_400)).await;
}

async fn run_pass_locked(app: &App, outlets: Vec<Outlet>) -> Result<Value, String> {
    let now = crate::now();
    let keep = app.cfg.index_keep_days.max(1) * 86_400;
    let every = app.cfg.index_interval_min.max(5) as i64 * 60;
    let state = app.db.outlet_feeds().await?;
    let mut due: Vec<Outlet> = outlets
        .into_iter()
        .filter(|o| state.get(&o.home).is_none_or(|s| s.1 <= now))
        .collect();
    // The list goes country by country. Mixed, a country whose sites are all out of
    // reach from here does not look like a line that refuses everything.
    due.sort_by_key(|o| jitter(&o.home));
    let line = &app.search.polite.line;
    // Room for the reader's turns on the line, on top of the sites' own time.
    let limit = Duration::from_secs(150) + Duration::from_secs_f64(10.0 * app.cfg.index_concurrency as f64 / app.cfg.index_connects_per_sec);
    let total = due.len();
    let results = futures_util::stream::iter(due.into_iter().map(|o| {
        let cached = state.get(&o.home).filter(|s| s.2 < 2).and_then(|s| s.0.clone());
        async move {
            let label = format!("index: {} ({})", o.name, o.country);
            let r = crate::crawl::line::reader(async {
                line.ready().await;
                tokio::time::timeout(limit, crate::crawl::polite::why(label, read_outlet(app, &o, cached.as_deref()))).await
            })
            .await;
            (o, r.unwrap_or_else(|_| Err("timed out".into())))
        }
    }))
    .buffer_unordered(app.cfg.index_concurrency);
    let mut results = std::pin::pin!(results);
    let (mut ok, mut failed, mut left, mut new) = (0, 0, 0, 0u64);
    // Failures wait here until another site is reached (they were the outlets' own)
    // or the line turns out to refuse everyone (they were not).
    let mut unsure: Vec<(Outlet, String, u64)> = vec![];
    let mut outages = line.counts().1;
    while let Some((o, r)) = results.next().await {
        // A pass can take an hour: each outlet's next read counts from its own.
        let now = crate::now();
        match r {
            Ok((feed, f)) => {
                let items = to_items(&o, &f, now, keep);
                new += app.db.insert_items(&items).await.unwrap_or_else(|e| {
                    tracing::warn!("index: {}: {e}", o.home);
                    0
                });
                save_result(app, &o, Ok((&feed, items.len())), now, every).await;
                ok += 1;
            }
            Err(e) => unsure.push((o, e, line.counts().0)),
        }
        let (reached, n) = line.counts();
        if n != outages || line.refusing() {
            outages = n;
            left += unsure.len();
            unsure.clear();
        }
        for (o, e, _) in unsure.extract_if(.., |(_, _, at)| reached > *at) {
            outlet_failed(app, &state, &o, &e, every).await;
            failed += 1;
        }
    }
    for (o, e, _) in unsure {
        outlet_failed(app, &state, &o, &e, every).await;
        failed += 1;
    }
    let pruned = app.db.prune_items(now - keep).await.unwrap_or(0);
    Ok(json!({"due": total, "read": ok, "failed": failed, "left": left, "new": new, "pruned": pruned}))
}

/// The background reader, started by `serve`.
pub async fn run_loop(app: App) {
    tokio::time::sleep(Duration::from_secs(45)).await;
    loop {
        match run_pass(&app).await {
            Ok(v) if v["due"].as_u64().unwrap_or(0) > 0 => tracing::info!("index: {v}"),
            Ok(_) => {}
            Err(e) if e.contains("another index pass") => {}
            Err(e) => tracing::warn!("index: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(300)).await;
    }
}

// ── CC-NEWS ─────────────────────────────────────────────────────────────────

const CC_BASE: &str = "https://data.commoncrawl.org/";

/// A blocking reader over chunks a download task sends, for the gzip decoder.
struct ChanReader {
    rx: std::sync::mpsc::Receiver<Result<Vec<u8>, String>>,
    buf: Vec<u8>,
    pos: usize,
}

impl std::io::Read for ChanReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv() {
                Ok(Ok(b)) => {
                    self.buf = b;
                    self.pos = 0;
                }
                Ok(Err(e)) => return Err(std::io::Error::other(e)),
                Err(_) => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// One WARC response record: target URL, date, HTTP payload.
pub struct WarcRecord {
    pub url: String,
    pub date: String,
    pub payload: Vec<u8>,
}

/// Read the next `response` record from a WARC stream; None at the end.
pub fn next_record<R: std::io::BufRead>(r: &mut R) -> std::io::Result<Option<WarcRecord>> {
    loop {
        let mut line = String::new();
        // Skip blank lines between records.
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            if !line.trim().is_empty() {
                break;
            }
        }
        if !line.starts_with("WARC/") {
            continue;
        }
        let (mut len, mut kind, mut url, mut date) = (0usize, String::new(), String::new(), String::new());
        loop {
            line.clear();
            if r.read_line(&mut line)? == 0 {
                return Ok(None);
            }
            let l = line.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                let v = v.trim();
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.parse().unwrap_or(0),
                    "warc-type" => kind = v.to_string(),
                    "warc-target-uri" => url = v.trim_matches(['<', '>']).to_string(),
                    "warc-date" => date = v.to_string(),
                    _ => {}
                }
            }
        }
        let mut payload = vec![0u8; len.min(8_000_000)];
        r.read_exact(&mut payload)?;
        if len > payload.len() {
            std::io::copy(&mut std::io::Read::take(&mut *r, (len - payload.len()) as u64), &mut std::io::sink())?;
        }
        if kind == "response" {
            return Ok(Some(WarcRecord { url, date, payload }));
        }
    }
}

/// A news item from one crawled page: its title and description, nothing more.
pub fn item_from_record(rec: &WarcRecord, outlets_by_host: &HashMap<String, (String, String, String)>, now: i64) -> Option<NewsItem> {
    // The HTTP head is ASCII; the page after it is decoded in its own charset.
    let raw = &rec.payload[..];
    let cut = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, i + 4)).or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| (i, i + 2)))?;
    let head = String::from_utf8_lossy(&raw[..cut.0]).into_owned();
    let ct = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-type")).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
    let status_ok = head.lines().next().is_some_and(|l| l.contains(" 200"));
    let html = head.to_ascii_lowercase().contains("content-type: text/html");
    if !status_ok || !html {
        return None;
    }
    let body_s = crate::crawl::polite::decode(&raw[cut.1..], &ct);
    let body = body_s.as_str();
    let u = reqwest::Url::parse(&rec.url).ok()?;
    if u.path().len() < 12 {
        return None; // home and section pages
    }
    let page = crate::crawl::search::parse_page(&rec.url, body, 0);
    let title = page.title.trim().to_string();
    if title.chars().count() < 15 {
        return None;
    }
    let host = crate::crawl::search::domain(&rec.url);
    let (source, country, lang) = outlets_by_host.get(&host).cloned().unwrap_or_else(|| {
        let l = page.lang.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        (if page.site.is_empty() { host.clone() } else { page.site.clone() }, country_of_host(&host), l)
    });
    Some(NewsItem {
        url: rec.url.clone(),
        source,
        country,
        lang,
        title: crate::util::clip(&title, 220),
        summary: crate::util::clip(page.description.trim(), 400),
        published: parse_date(&rec.date).unwrap_or(now).min(now),
        seen: now,
        via: "ccnews".into(),
    })
}

/// CC-NEWS once a day, `CCNEWS_FILES_PER_DAY` files (about 1 GB each), started by `serve`.
pub async fn ccnews_loop(app: App) {
    tokio::time::sleep(Duration::from_secs(600)).await;
    loop {
        match ccnews_pass(&app, app.cfg.ccnews_files).await {
            Ok(v) => tracing::info!("ccnews: {v}"),
            Err(e) if e.contains("another CC-NEWS") => {}
            Err(e) => tracing::error!("ccnews: {e}"),
        }
        tokio::time::sleep(Duration::from_secs(86_400)).await;
    }
}

/// Import the newest CC-NEWS files not imported yet; at most `files` of them.
pub async fn ccnews_pass(app: &App, files: usize) -> Result<Value, String> {
    let Some(lock) = app.db.try_lock(CC_LOCK).await? else {
        return Err("another CC-NEWS import is running".into());
    };
    let r = ccnews_locked(app, files).await;
    crate::storage::Db::unlock(lock, CC_LOCK).await;
    r
}

async fn ccnews_paths(app: &App, now: i64) -> Result<Vec<String>, String> {
    let days = now.div_euclid(86_400);
    let mut out = vec![];
    // This month's list, and last month's in the first days of a month.
    for back in [0i64, 3] {
        let (y, m, _) = civil_from_days(days - back);
        let url = format!("{CC_BASE}crawl-data/CC-NEWS/{y}/{m:02}/warc.paths.gz");
        let Ok((_, gz)) = app.search.get_bytes(&url, 2_000_000).await else { continue };
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut flate2::read::MultiGzDecoder::new(&gz[..]), &mut s);
        for l in s.lines().filter(|l| l.ends_with(".warc.gz")) {
            if !out.iter().any(|x: &String| x == l) {
                out.push(l.to_string());
            }
        }
    }
    out.sort();
    Ok(out)
}

async fn ccnews_locked(app: &App, files: usize) -> Result<Value, String> {
    let now = crate::now();
    let done: Vec<String> = app
        .db
        .kv_get("ccnews_done")
        .await?
        .and_then(|(v, _)| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let paths = ccnews_paths(app, now).await?;
    if paths.is_empty() {
        return Err("could not read the CC-NEWS file list".into());
    }
    let todo: Vec<String> = paths.iter().rev().filter(|p| !done.contains(p)).take(files).cloned().collect();
    let by_host: HashMap<String, (String, String, String)> = outlets()
        .into_iter()
        .map(|o| (crate::crawl::search::domain(&o.home), (o.name, o.country, o.lang)))
        .collect();
    let keep = app.cfg.index_keep_days.max(1) * 86_400;
    let mut report = vec![];
    let mut done = done;
    for path in todo {
        let r = import_warc(app, &format!("{CC_BASE}{path}"), &by_host, now, keep).await;
        match &r {
            Ok(n) => report.push(json!({"file": path, "new": n})),
            Err(e) => report.push(json!({"file": path, "error": e})),
        }
        if r.is_ok() {
            done.push(path);
            let keep_from = done.len().saturating_sub(500);
            done.drain(..keep_from);
            app.db.kv_set("ccnews_done", &json!(done), now).await?;
        }
    }
    Ok(json!({"files": report}))
}

async fn import_warc(app: &App, url: &str, by_host: &HashMap<String, (String, String, String)>, now: i64, keep: i64) -> Result<u64, String> {
    let resp = app.search.get_stream(url, Duration::from_secs(3_600)).await?;
    let (tx, rx) = std::sync::mpsc::sync_channel::<Result<Vec<u8>, String>>(64);
    let (itx, mut irx) = tokio::sync::mpsc::channel::<Vec<NewsItem>>(4);
    let by_host = by_host.clone();
    let parser = tokio::task::spawn_blocking(move || {
        let reader = ChanReader { rx, buf: vec![], pos: 0 };
        let mut r = std::io::BufReader::with_capacity(1 << 16, flate2::read::MultiGzDecoder::new(reader));
        let mut batch = vec![];
        loop {
            match next_record(&mut r) {
                Ok(Some(rec)) => {
                    if let Some(it) = item_from_record(&rec, &by_host, now).filter(|i| i.published >= now - keep) {
                        batch.push(it);
                    }
                    if batch.len() >= 500 && itx.blocking_send(std::mem::take(&mut batch)).is_err() {
                        return Err("stopped".to_string());
                    }
                }
                Ok(None) => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        if !batch.is_empty() {
            let _ = itx.blocking_send(batch);
        }
        Ok(())
    });
    let download = async move {
        let mut s = resp.bytes_stream();
        while let Some(c) = s.next().await {
            let c = c.map_err(|e| crate::crawl::search::error_chain(&e));
            let stop = c.is_err();
            let tx2 = tx.clone();
            if tokio::task::spawn_blocking(move || tx2.send(c.map(|b| b.to_vec()))).await.map(|r| r.is_err()).unwrap_or(true) || stop {
                break;
            }
        }
    };
    let store = async {
        let mut n = 0u64;
        while let Some(batch) = irx.recv().await {
            n += app.db.insert_items(&batch).await?;
        }
        Ok::<u64, String>(n)
    };
    let (_, stored) = tokio::join!(download, store);
    parser.await.map_err(|e| e.to_string())??;
    stored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_sources_win_over_the_feed_list_and_the_ending() {
        assert_eq!(country_of_host("m.sohu.com"), "china");
        assert_eq!(country_of_host("news.tvb.com"), "hong kong");
        assert_eq!(country_of_host("svoboda.org"), "united states");
        assert_eq!(country_of_host("radiofarda.com"), "united states");
        assert_eq!(country_of_host("reuters.com"), "united kingdom");
        assert_eq!(country_of_host("8world.com"), "singapore");
        assert_eq!(country_of_host("t.co"), "");
        // An outlet listed under a region, and one listed as global.
        assert_eq!(country_of_host("techcabal.com"), "africa");
        assert_eq!(country_of_host("globalvoices.org"), "");
        for c in outlet_origins::outlets().iter().filter_map(|o| o.country.as_deref()) {
            assert!(!name_of_code(c).is_empty(), "{c} is not in countries.tsv");
        }
    }

    #[test]
    fn builtin_outlets_read_cleanly() {
        let (o, problems) = parse_outlets(outlet_origins::OUTLETS_TSV);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(o, outlets());
        assert!(o.len() >= 1_000, "{}", o.len());
        let langs: std::collections::HashSet<&str> = o.iter().map(|x| x.lang.as_str()).collect();
        for l in ["en", "fr", "ja", "zh", "pt", "ar", "hi", "es", "ta", "bn"] {
            assert!(langs.contains(l), "no outlet in {l}");
        }
        // Every outlet's country is one the country table knows, or a region.
        for x in &o {
            assert!(country(&x.country).is_some() || matches!(x.country.as_str(), "global" | "africa" | "latin america" | "pacific"), "{}", x.country);
        }
    }

    /// OUTLETS_FILE may still name countries in words, one outlet a line.
    #[test]
    fn own_list_with_country_names() {
        let (o, problems) = parse_outlets("# mine\nUSA\tEN\tMine\thttps://a.example/\thttps://a.example/feed\nchina\tzh\tNo home\n");
        assert_eq!(problems, ["line 3: needs country, language, name and home page"]);
        assert_eq!((o[0].country.as_str(), o[0].lang.as_str(), o[0].feed.as_deref()), ("united states", "en", Some("https://a.example/feed")));
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date("Tue, 15 Dec 2026 08:01:57 +0000"), Some(1_797_321_717));
        assert_eq!(parse_date("15 Dec 2026 17:01:57 +0900"), Some(1_797_321_717));
        assert_eq!(parse_date("Tue, 15 Dec 2026 03:01:57 EST"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15T08:01:57Z"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15T17:01:57.123+09:00"), Some(1_797_321_717));
        assert_eq!(parse_date("2026-12-15"), Some(1_797_292_800));
        assert_eq!(parse_date("yesterday"), None);
        assert_eq!(civil_from_days(1_797_292_800 / 86_400), (2026, 12, 15));
    }

    #[test]
    fn queries() {
        assert_eq!(parse_query("Ledger wallet flaw"), vec![vec!["ledger"], vec!["wallet"], vec!["flaw"]]);
        assert_eq!(
            parse_query("(inflation OR tariffs OR \"central bank\")"),
            vec![vec!["inflation", "tariffs", "central bank"]]
        );
        assert_eq!(parse_query("taproot OR segwit, wallet"), vec![vec!["taproot", "segwit"], vec!["wallet"]]);
        assert_eq!(parse_query("日本銀行 利上げ"), vec![vec!["日本銀行"], vec!["利上げ"]]);
        assert_eq!(ts_term("central bank"), "central <-> bank");
        assert_eq!(ts_term("tariffs"), "tariffs:*");
        let (sql, p) = sql_for(&parse_query("(tariffs OR 関税) wto"), 2, "japan", "ja", 0, 100, 5);
        assert!(sql.contains("ILIKE $3"), "{sql}");
        assert!(sql.contains("country = $5") && sql.contains("lang = $6"), "{sql}");
        assert_eq!(p.len(), 9);
        assert_eq!(span_secs("2w"), 14 * 86_400);
        assert_eq!(span_secs("1d"), 86_400);
    }

    #[test]
    fn countries_and_editions() {
        assert_eq!(country("USA").unwrap().iso2, "US");
        assert_eq!(country("jp").unwrap().name, "japan");
        assert_eq!(country("India").unwrap().langs[0], "hi");
        assert_eq!(edition_for_lang("ja").as_deref(), Some("JP:ja"));
        assert_eq!(edition_params("BR:pt-419"), ("pt-BR".into(), "BR".into(), "BR:pt-419".into()));
        assert_eq!(edition_params("JP:ja").0, "ja-JP");
        let en_eds = editions_for_lang("en");
        assert!(en_eds.contains(&"US:en".to_string()) && en_eds.contains(&"GB:en".to_string()) && en_eds.contains(&"IN:en".to_string()));
        assert_eq!(country_of_edition("GB:en"), "united kingdom");
        let rr = origin_countries();
        assert!(rr.len() > 20 && rr[0] != "united states");
        assert_eq!(country_of_host("www.asahi.co.jp"), "japan");
        assert_eq!(country_of_host("bbc.co.uk"), "united kingdom");
        // Known outlets by their own entry in the outlet list, whatever their ending.
        assert_eq!(country_of_host("www.pbs.org"), "united states");
        assert_eq!(country_of_host("thehill.com"), "united states");
        assert_eq!(country_of_host("bbc.com"), "united kingdom");
        assert_eq!(country_of_host("www.theguardian.com"), "united kingdom");
        assert_eq!(country_of_host("aljazeera.com"), "qatar");
        assert_eq!(country_of_host("www.france24.com"), "france");
        // The outlet at a host's root names it over one under a path.
        assert_eq!(country_of_host("www.infobae.com"), "argentina");
        // A country's own ending still counts; a generic two-letter one does not.
        assert_eq!(country_of_host("informat.ro"), "romania");
        assert_eq!(country_of_host("example.io"), "");
        assert_eq!(country_of_host("example.tv"), "");
        assert_eq!(country_of_host("eltiempo.com.co"), "colombia");
        assert_eq!(country_of_host("someblog.com"), "");
        assert_eq!(title_case("democratic republic of the congo"), "Democratic Republic of the Congo");
        assert_eq!(title_case("timor-leste"), "Timor-Leste");
    }

    /// The whole reader against a line that refuses every connection (what filled a
    /// DS-Lite line in Dec 2026): it stops within a few sites instead of racing
    /// through the list, blames no outlet, and reads them all once the line is back.
    #[tokio::test]
    async fn a_pass_on_a_line_that_refuses_everything() {
        use std::sync::atomic::Ordering;
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        // The same values as the other test that reads the environment (bots.rs).
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        }
        let cfg = crate::config::Config::from_env().expect("config");
        assert_eq!((cfg.index_connects_per_sec, cfg.index_concurrency), (1.0, 8));
        let mut app = App::new(cfg, db.clone()).expect("app");
        let line = std::sync::Arc::new(crate::crawl::line::tests::quick(200.0));
        let net = crate::crawl::line::tests::FakeLine::default();
        app.search.http = net.client(&line);
        app.search.polite = std::sync::Arc::new(crate::crawl::polite::Polite::new(line.clone()));
        let mut s = crate::crawl::polite::FetchSettings::default();
        let l = s.lanes.get_mut("sites").unwrap();
        (l.min_delay, l.max_delay) = (0.0, 0.0);
        app.search.polite.set_settings(s.clean());
        let port = crate::crawl::line::tests::site().await;
        let list: Vec<Outlet> = (0..60)
            .map(|i| {
                let home = format!("http://outlet{i}.example.com:{port}/");
                Outlet { country: "japan".into(), lang: "en".into(), name: format!("Outlet {i}"), feed: Some(format!("{home}feed")), home }
            })
            .collect();

        net.down.store(true, Ordering::SeqCst);
        let pass = tokio::spawn({
            let (app, list) = (app.clone(), list.clone());
            async move { run_pass_locked(&app, list).await.unwrap() }
        });
        tokio::time::sleep(Duration::from_millis(1_200)).await;
        let asked = net.asked.load(Ordering::SeqCst);
        assert!(!pass.is_finished(), "the pass waits for the line");
        assert!((8..=30).contains(&asked), "{asked} connections tried on a dead line");
        assert!(db.outlet_feeds().await.unwrap().is_empty(), "no outlet is blamed for the line");

        net.down.store(false, Ordering::SeqCst);
        let v = tokio::time::timeout(Duration::from_secs(20), pass).await.expect("goes on once the line is back").unwrap();
        assert_eq!(v["failed"], 0, "{v}");
        assert_eq!(v["read"].as_u64().unwrap() + v["left"].as_u64().unwrap(), 60, "{v}");
        // Those the outage cut off are still due, so the next pass reads them.
        let v = run_pass_locked(&app, list.clone()).await.unwrap();
        assert_eq!((v["failed"].as_u64(), v["left"].as_u64()), (Some(0), Some(0)), "{v}");
        let state = db.outlet_feeds().await.unwrap();
        assert!(state.len() == 60 && state.values().all(|s| s.2 == 0), "{state:?}");
        // What was read is remembered: nothing is due again right after.
        let asked = net.asked.load(Ordering::SeqCst);
        let v = run_pass_locked(&app, list).await.unwrap();
        assert_eq!((v["due"].as_u64(), net.asked.load(Ordering::SeqCst)), (Some(0), asked), "{v}");
    }

    /// Dead outlets on a working line are still counted as failed and wait longer.
    #[tokio::test]
    async fn dead_outlets_still_back_off() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        unsafe {
            std::env::set_var("SESSION_KEY", "11".repeat(32));
            std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        }
        let app = App::new(crate::config::Config::from_env().expect("config"), db.clone()).expect("app");
        // An internal name is refused before any request: a failure of its own.
        let dead = Outlet { country: "japan".into(), lang: "en".into(), name: "Dead".into(), home: "http://dead.internal/".into(), feed: None };
        let v = run_pass_locked(&app, vec![dead.clone()]).await.unwrap();
        assert_eq!((v["failed"].as_u64(), v["left"].as_u64()), (Some(1), Some(0)), "{v}");
        assert_eq!(db.outlet_feeds().await.unwrap()[&dead.home].2, 1);
    }

    #[test]
    fn warc_records() {
        let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html lang=\"fr\"><head><title>La banque centrale relève ses taux</title><meta name=\"description\" content=\"Une hausse attendue.\"></head><body>x</body></html>";
        let warc = format!(
            "WARC/1.0\r\nWARC-Type: request\r\nContent-Length: 3\r\n\r\nabc\r\n\r\nWARC/1.0\r\nWARC-Type: response\r\nWARC-Target-URI: https://www.lemonde.fr/economie/article/2026/12/15/taux.html\r\nWARC-Date: 2026-12-15T08:01:57Z\r\nContent-Length: {}\r\n\r\n{html}\r\n\r\n",
            html.len()
        );
        let mut r = std::io::BufReader::new(warc.as_bytes());
        let rec = next_record(&mut r).unwrap().unwrap();
        assert!(next_record(&mut r).unwrap().is_none());
        let it = item_from_record(&rec, &HashMap::new(), 1_797_400_000).unwrap();
        assert_eq!(it.title, "La banque centrale relève ses taux");
        assert_eq!(it.summary, "Une hausse attendue.");
        assert_eq!((it.country.as_str(), it.lang.as_str()), ("france", "fr"));
        assert_eq!(it.published, 1_797_321_717);
    }
}
