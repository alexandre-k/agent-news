//! Small helpers: dates without a date library, slugs, signatures.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// (year, month, day) of a unix time (UTC), Howard Hinnant's civil_from_days.
pub fn ymd(t: i64) -> (i64, u32, u32) {
    let z = t.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn day(t: i64) -> String {
    let (y, m, d) = ymd(t);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Allowance period: the calendar month (UTC).
pub fn period(t: i64) -> String {
    let (y, m, _) = ymd(t);
    format!("{y:04}-{m:02}")
}

/// Unix time of the first second of the next month (UTC).
pub fn next_month(t: i64) -> i64 {
    let (y, m, _) = ymd(t);
    let (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    days_from_civil(y, m, 1) * 86_400
}

/// The Unix time at the end of a UTC day written YYYY-MM-DD, or None.
pub fn end_of_day(day: &str) -> Option<i64> {
    let mut p = day.trim().splitn(3, '-');
    let y: i64 = p.next()?.parse().ok()?;
    let m: u32 = p.next()?.parse().ok()?;
    let d: u32 = p.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(2000..=2100).contains(&y) {
        return None;
    }
    Some((days_from_civil(y, m, d) + 1) * 86_400 - 1)
}

fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = m as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// ASCII slug of a headline (non-Latin headlines fall back to a hash).
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.len() < 4 { hash(s)[..10].to_string() } else { out }
}

/// The release in Cargo.toml.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The commit this binary was built from, or "dev".
pub const COMMIT: &str = env!("ALTERA_COMMIT");

/// "0.1.0 (5aed4c0)": what the site, the CLI and the logs show.
pub fn version() -> String {
    format!("{VERSION} ({})", short_commit())
}

pub fn short_commit() -> &'static str {
    if COMMIT.len() > 7 { &COMMIT[..7] } else { COMMIT }
}

pub fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Short signature of a story's content: translations are tied to it.
pub fn sig(v: &Value) -> String {
    hash(&v.to_string())[..16].to_string()
}

/// Public handle of a member: a short, stable tag of their pseudonymous subject.
/// A newsroom agent (subject `agent:<name>`) signs with its name.
pub fn handle(subject: &str) -> String {
    if let Some(name) = subject.strip_prefix("agent:") {
        return name.to_string();
    }
    // The open MCP member (MCP_OPEN_UNTIL) signs as "open-demo": never a hex handle.
    if subject == crate::access::OPEN {
        return "open-demo".to_string();
    }
    if subject == crate::access::VISITORS {
        return "visitor-agent".to_string();
    }
    hash(&format!("handle:{subject}"))[..6].to_string()
}

/// Key that identifies "the same story" for a reader request: its link without
/// tracking parameters, or the headline's words.
pub fn story_key(url: Option<&str>, title: &str) -> String {
    if let Some(u) = url
        && let Ok(mut p) = reqwest::Url::parse(u)
    {
        p.set_fragment(None);
        let keep: Vec<(String, String)> = p
            .query_pairs()
            .filter(|(k, _)| !k.starts_with("utm_") && !["fbclid", "gclid", "ref", "smid"].contains(&k.as_ref()))
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if keep.is_empty() {
            p.set_query(None);
        } else {
            p.query_pairs_mut().clear().extend_pairs(keep);
        }
        let host = p.host_str().unwrap_or("").trim_start_matches("www.").to_string();
        return hash(&format!("u:{host}{}{}", p.path().trim_end_matches('/'), p.query().map(|q| format!("?{q}")).unwrap_or_default()))[..24].to_string();
    }
    let mut words: Vec<String> = title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 2)
        .map(String::from)
        .collect();
    words.sort();
    words.dedup();
    hash(&format!("t:{}", words.join(" ")))[..24].to_string()
}

/// The same JSON without NUL characters, which Postgres cannot keep in jsonb.
pub fn no_nul(v: &serde_json::Value) -> std::borrow::Cow<'_, serde_json::Value> {
    fn has(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::String(s) => s.contains('\0'),
            serde_json::Value::Array(a) => a.iter().any(has),
            serde_json::Value::Object(o) => o.iter().any(|(k, v)| k.contains('\0') || has(v)),
            _ => false,
        }
    }
    fn clean(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => s.retain(|c| c != '\0'),
            serde_json::Value::Array(a) => a.iter_mut().for_each(clean),
            serde_json::Value::Object(o) => {
                let bad: Vec<String> = o.keys().filter(|k| k.contains('\0')).cloned().collect();
                for k in bad {
                    if let Some(x) = o.remove(&k) {
                        o.insert(k.replace('\0', ""), x);
                    }
                }
                o.values_mut().for_each(clean);
            }
            _ => {}
        }
    }
    if !has(v) {
        return std::borrow::Cow::Borrowed(v);
    }
    let mut c = v.clone();
    clean(&mut c);
    std::borrow::Cow::Owned(c)
}

pub fn clip(s: &str, n: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut out: String = s.chars().take(n).collect();
    out.push('…');
    out
}

/// A code for a person to type: 12 letters and digits without look-alikes,
/// shown in groups of four (ABCD-EFGH-JKMN). Compare with `code_norm`.
pub fn new_code() -> String {
    const SET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut b = [0u8; 12];
    getrandom::getrandom(&mut b).expect("random");
    let c: String = b.iter().map(|x| SET[(*x as usize) % SET.len()] as char).collect();
    format!("{}-{}-{}", &c[0..4], &c[4..8], &c[8..12])
}

/// A typed code as stored: capitals, without spaces or dashes.
pub fn code_norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn end_of_day_is_the_last_second_of_that_day() {
        assert_eq!(super::end_of_day("2027-01-12"), Some(1_799_798_399));
        assert_eq!(super::day(super::end_of_day("2027-01-12").unwrap()), "2027-01-12");
        for bad in ["", "2027-13-01", "2027-01", "soon", "1999-01-01"] {
            assert_eq!(super::end_of_day(bad), None, "{bad}");
        }
    }

    #[test]
    fn no_nul_cleans_strings_and_keys() {
        let v = serde_json::json!({"a\u{0000}": ["x\u{0000}y", 1], "b": "ok"});
        let c = super::no_nul(&v);
        assert_eq!(*c, serde_json::json!({"a": ["xy", 1], "b": "ok"}));
        let ok = serde_json::json!({"b": "ok"});
        assert!(matches!(super::no_nul(&ok), std::borrow::Cow::Borrowed(_)));
    }

    use super::*;

    #[test]
    fn dates() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_797_292_800), "2026-12-15");
        assert_eq!(period(1_797_292_800), "2026-12");
        assert_eq!(day(next_month(1_797_292_800)), "2027-01-01");
        assert_eq!(day(next_month(951_782_400)), "2000-03-01"); // 2000-02-29
        assert_eq!(day(951_782_400), "2000-02-29");
    }

    #[test]
    fn slugs_and_keys() {
        assert_eq!(slug("Ledger: a wallet flaw, explained!"), "ledger-a-wallet-flaw-explained");
        assert_eq!(slug("日本銀行").len(), 10);
        assert_eq!(
            story_key(Some("https://www.bbc.co.uk/news/x?utm_source=a#top"), ""),
            story_key(Some("https://bbc.co.uk/news/x/"), "")
        );
        assert_eq!(story_key(None, "Fed holds rates"), story_key(None, "rates: Fed holds"));
        assert_eq!(handle("abc").len(), 6);
    }
}
