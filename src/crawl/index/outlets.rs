//! Outlet list from `outlet-origins` and TSV parsing.

use super::{countries::countries, country};
use std::sync::OnceLock;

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
pub(super) fn origins() -> &'static outlet_origins::Origins {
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

