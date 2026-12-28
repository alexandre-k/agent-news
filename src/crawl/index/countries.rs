//! Country catalog, Google News edition parameters, and round-robin origin selection.

use super::{name_of_code, outlets::origins};
use std::sync::OnceLock;

const COUNTRIES: &str = include_str!("../../../data/countries.tsv");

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

pub(super) fn countries() -> &'static Vec<Country> {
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
    if !ORIGIN_RR_INIT.swap(true, std::sync::atomic::Ordering::SeqCst)
        && let Ok(Some((v, _))) = db.kv_get("origin_rr").await
        && let Some(idx) = v["pos"].as_u64()
    {
        ORIGIN_RR_POS.store((idx as usize) % list.len(), std::sync::atomic::Ordering::SeqCst);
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

