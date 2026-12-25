//! Whose press to check a story against. The mapping is deterministic so the
//! cross-check never depends on a model's mood: the planner names where the story
//! comes from, the outlet-origins crate scores how tense each country pair is on
//! geopolitics, economy, society and culture, the story's topic picks which score
//! counts most, and one or two outlets from outside countries are added as a third view.
//!
//! State-owned outlets on either side are labelled as the government's position
//! (the `state` flag on a source), not treated as independent confirmation.

/// Canonical lower-case country name ("united states", "china", …) from loose input.
pub fn canon(c: &str) -> String {
    let k = c.trim().to_lowercase();
    let k = k.trim_start_matches("the ");
    match k {
        "us" | "usa" | "u.s." | "u.s.a." | "america" | "united states of america" | "unitedstates" => "united states",
        "uk" | "u.k." | "gb" | "britain" | "great britain" | "england" | "unitedkingdom" => "united kingdom",
        "prc" | "people's republic of china" | "mainland china" => "china",
        "russian federation" => "russia",
        "islamic republic of iran" => "iran",
        "korea" | "republic of korea" | "southkorea" => "south korea",
        "dprk" | "northkorea" => "north korea",
        "uae" | "unitedarabemirates" => "united arab emirates",
        "türkiye" | "turkiye" => "turkey",
        "saudi" | "saudiarabia" | "ksa" => "saudi arabia",
        "eu" | "european union" | "europe" => "europe",
        other => other,
    }
    .to_string()
}

const EU: &[&str] = &[
    "france", "germany", "italy", "spain", "netherlands", "belgium", "poland", "sweden",
    "austria", "ireland", "portugal", "denmark", "finland", "greece", "czech republic",
    "romania", "hungary", "europe", "switzerland", "norway",
];
const WEST: &[&str] = &["united states", "united kingdom", "canada", "australia", "new zealand"];

/// Countries added after the rivals as an outside look.
const THIRD_VIEW: &[&str] = &["qatar", "india", "singapore", "turkey", "brazil", "south africa", "switzerland"];
/// Used when the origin is unknown or has no pairs at all.
const FALLBACK: &[&str] = &["united states", "china", "russia", "qatar", "india"];

#[derive(Clone, Debug, PartialEq)]
pub struct Pair {
    pub a: String,
    pub b: String,
    /// geopolitics, economy, society, culture; 0 to 3 each.
    pub scores: [u8; 4],
    pub reviewed: String,
    pub why: String,
}

#[derive(Clone, Debug, Default)]
pub struct Relations {
    pub pairs: Vec<Pair>,
    pub third_view: Vec<String>,
    /// Lines that could not be read, as "line N: reason".
    pub problems: Vec<String>,
}

impl From<&outlet_origins::Tension> for Pair {
    fn from(t: &outlet_origins::Tension) -> Pair {
        Pair {
            a: crate::crawl::index::name_of_code(&t.country_a),
            b: crate::crawl::index::name_of_code(&t.country_b),
            scores: [t.geopolitics, t.economy, t.society, t.culture],
            reviewed: t.reviewed.clone(),
            why: t.why.clone(),
        }
    }
}

impl Relations {
    /// The scores of outlet-origins; RELATIONS_FILE replaces them at run time.
    fn builtin() -> Relations {
        Relations::from_tensions(outlet_origins::tensions())
    }

    fn from_tensions(t: &[outlet_origins::Tension]) -> Relations {
        Relations { pairs: t.iter().map(Pair::from).collect(), third_view: THIRD_VIEW.iter().map(|c| c.to_string()).collect(), problems: vec![] }
    }

    /// Read a list of pairs: a copy of outlet-origins' data/country_tensions.tsv, or
    /// lines of two country names, the four scores, the review date and why, with an
    /// optional "third-view" line of countries to add after the rivals.
    pub fn parse(text: &str) -> Relations {
        if text.starts_with("country_a\t") {
            return match outlet_origins::parse_tensions(text) {
                Ok(t) => Relations::from_tensions(&t),
                Err(problems) => Relations { problems, ..Relations::default() },
            };
        }
        let mut r = Relations::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim_end_matches('\r');
            if line.trim().is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split('\t').map(str::trim).collect();
            if f[0] == "third-view" {
                r.third_view = f.get(1).unwrap_or(&"").split(',').map(canon).filter(|c| !c.is_empty()).collect();
                continue;
            }
            if f.len() < 6 {
                r.problems.push(format!("line {}: needs two countries and four scores", i + 1));
                continue;
            }
            let mut scores = [0u8; 4];
            let mut ok = true;
            for (k, s) in f[2..6].iter().enumerate() {
                match s.parse::<u8>() {
                    Ok(v) if v <= 3 => scores[k] = v,
                    _ => ok = false,
                }
            }
            let (a, b) = (canon(f[0]), canon(f[1]));
            if !ok || a.is_empty() || b.is_empty() || a == b {
                r.problems.push(format!("line {}: scores must be 0 to 3 and the countries different", i + 1));
                continue;
            }
            r.pairs.push(Pair {
                a,
                b,
                scores,
                reviewed: f.get(6).unwrap_or(&"").to_string(),
                why: f.get(7).unwrap_or(&"").to_string(),
            });
        }
        if r.third_view.is_empty() {
            r.third_view = ["qatar", "india", "singapore", "turkey", "brazil"].map(String::from).to_vec();
        }
        r
    }

    /// Countries for `origin`, strongest tension for this topic first.
    pub fn rivals(&self, origin: &str, topic: &str, n: usize) -> Vec<String> {
        let o = canon(origin);
        let w = weights(topic);
        let mut ranked: Vec<(f32, usize, &str)> = vec![];
        for (i, p) in self.pairs.iter().enumerate() {
            let other = if p.a == o { &p.b } else if p.b == o { &p.a } else { continue };
            let score: f32 = p.scores.iter().zip(w).map(|(s, w)| *s as f32 * w).sum();
            if score >= 3.0 {
                ranked.push((score, i, other));
            }
        }
        ranked.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        let mut v: Vec<&str> = ranked.iter().map(|r| r.2).collect();
        if o.is_empty() || !self.pairs.iter().any(|p| p.a == o || p.b == o) {
            v.extend(FALLBACK);
        }
        v.extend(self.third_view.iter().map(String::as_str));
        // Tech and crypto: the story's own company and its critics matter more than
        // geography, but outlets from the two big tech blocs still disagree usefully.
        if matches!(topic, "tech" | "crypto") && !WEST.contains(&o.as_str()) && !EU.contains(&o.as_str()) {
            v.insert(0, "united states");
        }
        let mut out: Vec<String> = vec![];
        for c in v {
            if out.len() >= n {
                break;
            }
            if c != o && !out.iter().any(|x| x == c) {
                out.push(c.to_string());
            }
        }
        out
    }

    /// Oldest reviewed date first: what to look at when updating the file.
    pub fn stale(&self, before: &str) -> Vec<&Pair> {
        let mut v: Vec<&Pair> = self.pairs.iter().filter(|p| p.reviewed.as_str() < before).collect();
        v.sort_by(|x, y| x.reviewed.cmp(&y.reviewed));
        v
    }
}

/// How much each dimension counts for a topic: geopolitics, economy, society, culture.
fn weights(topic: &str) -> [f32; 4] {
    match topic {
        "world" | "politics" | "security" => [3.0, 1.0, 0.5, 0.5],
        "economy" | "tech" | "crypto" | "climate" => [1.0, 3.0, 0.5, 0.5],
        "society" => [1.0, 0.5, 3.0, 2.0],
        "health" | "science" => [0.5, 1.0, 3.0, 1.0],
        _ => [2.0, 2.0, 1.0, 1.0],
    }
}

struct Loaded {
    rel: std::sync::Arc<Relations>,
    source: String,
    mtime: Option<std::time::SystemTime>,
    checked: std::time::Instant,
}

static LOADED: std::sync::RwLock<Option<Loaded>> = std::sync::RwLock::new(None);

fn load(path: Option<&str>) -> (Relations, String, Option<std::time::SystemTime>) {
    if let Some(p) = path {
        let mtime = std::fs::metadata(p).and_then(|m| m.modified()).ok();
        match std::fs::read_to_string(p) {
            Ok(t) => {
                let r = Relations::parse(&t);
                if !r.pairs.is_empty() {
                    for e in &r.problems {
                        tracing::warn!("relations: {p}: {e}");
                    }
                    return (r, p.to_string(), mtime);
                }
                tracing::warn!("relations: {p} has no readable pairs, using the built-in list");
            }
            Err(e) => tracing::warn!("relations: {p}: {e}, using the built-in list"),
        }
        return (Relations::builtin(), "built-in".into(), mtime);
    }
    (Relations::builtin(), "built-in".into(), None)
}

/// The current table. With RELATIONS_FILE set (a ConfigMap mount), the file is
/// looked at again at most once a minute and reread when it changed, so an edit
/// in git reaches the running server without a restart.
pub fn current() -> (std::sync::Arc<Relations>, String) {
    let path = std::env::var("RELATIONS_FILE").ok().filter(|p| !p.trim().is_empty());
    if let Ok(g) = LOADED.read()
        && let Some(l) = g.as_ref()
        && (path.is_none() || l.checked.elapsed() < std::time::Duration::from_secs(60))
    {
        return (l.rel.clone(), l.source.clone());
    }
    let mut g = LOADED.write().unwrap_or_else(|e| e.into_inner());
    if let Some(l) = g.as_mut() {
        let mtime = path.as_deref().and_then(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        if mtime == l.mtime {
            l.checked = std::time::Instant::now();
            return (l.rel.clone(), l.source.clone());
        }
    }
    let (rel, source, mtime) = load(path.as_deref());
    let rel = std::sync::Arc::new(rel);
    *g = Some(Loaded { rel: rel.clone(), source: source.clone(), mtime, checked: std::time::Instant::now() });
    (rel, source)
}

/// Where the table came from and how fresh it is, for /api/config and `relations`.
pub fn summary() -> serde_json::Value {
    let (rel, source) = current();
    let (y, m, d) = crate::util::civil_from_days(crate::now().div_euclid(86_400) - 365);
    let year_ago = format!("{y:04}-{m:02}-{d:02}");
    serde_json::json!({
        "source": source,
        "pairs": rel.pairs.len(),
        "problems": rel.problems,
        "oldestReview": rel.pairs.iter().map(|p| p.reviewed.as_str()).min(),
        "reviewedOverAYearAgo": rel.stale(&year_ago).len(),
    })
}

/// Rival countries first, then outside views; at most `n`, never the origin.
pub fn rivals(origin: &str, topic: &str, n: usize) -> Vec<String> {
    current().0.rivals(origin, topic, n)
}

/// Bloc label for display: which camp a country's press usually sits in.
pub fn bloc(country: &str) -> &'static str {
    let c = canon(country);
    match c.as_str() {
        x if WEST.contains(&x) || EU.contains(&x) || x == "japan" || x == "south korea" || x == "taiwan" || x == "israel" || x == "ukraine" => "west",
        "china" | "hong kong" | "russia" | "iran" | "north korea" | "belarus" | "syria" | "venezuela" => "rival",
        "" | "global" | "international" => "global",
        _ => "nonaligned",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_examples() {
        let r = Relations::builtin();
        let us = r.rivals("USA", "world", 3);
        assert_eq!(&us[..2], &["china", "iran"]);
        assert_eq!(r.rivals("France", "politics", 1), vec!["russia"]);
        assert_eq!(r.rivals("PRC", "economy", 1), vec!["united states"]);
        assert!(r.rivals("PRC", "world", 2).contains(&"japan".to_string()));
        assert!(!r.rivals("Japan", "world", 5).contains(&"japan".to_string()));
        assert_eq!(r.rivals("", "crypto", 2), vec!["united states", "china"]);
        assert_eq!(bloc("Iran"), "rival");
        assert_eq!(bloc("Qatar"), "nonaligned");
        assert_eq!(bloc("US"), "west");
    }

    #[test]
    fn builtin_file_reads_cleanly() {
        let r = Relations::builtin();
        assert!(r.problems.is_empty(), "{:?}", r.problems);
        assert!(r.pairs.len() > 100);
        assert!(r.pairs.iter().all(|p| p.reviewed.len() == 10));
        assert_eq!(r.third_view[0], "qatar");
        assert!(r.pairs.iter().all(|p| !p.a.is_empty() && !p.b.is_empty()), "a code countries.tsv does not have");
        assert_eq!(Relations::parse(outlet_origins::TENSIONS_TSV).pairs, r.pairs);
    }

    #[test]
    fn topic_picks_the_dimension() {
        let r = Relations::parse("a\tb\t3\t0\t0\t0\t2026-01-01\na\tc\t0\t3\t0\t0\t2026-01-01\na\td\t0\t0\t3\t3\t2025-01-01\nthird-view\te\n");
        assert_eq!(r.rivals("a", "politics", 1), vec!["b"]);
        assert_eq!(r.rivals("a", "economy", 1), vec!["c"]);
        assert_eq!(r.rivals("a", "society", 1), vec!["d"]);
        // Pairs work both ways, the origin never appears, the third view fills up.
        assert_eq!(r.rivals("b", "world", 3), vec!["a", "e"]);
        assert_eq!(r.stale("2026-01-01").len(), 1);
    }

    #[test]
    fn bad_lines_are_reported_not_fatal() {
        let r = Relations::parse("a\tb\t9\t0\t0\t0\nx\ty\t1\t1\n us \tChina\t2\t2\t2\t2\n");
        assert_eq!(r.problems.len(), 2);
        assert_eq!(r.pairs.len(), 1);
        assert_eq!(r.pairs[0].a, "united states");
    }
}
