//! Date parsing, query tokenization, and PostgreSQL full-text search over `news_items`.

use super::NewsItem;

// ── dates ───────────────────────────────────────────────────────────────────

use crate::util::days_from_civil;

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
pub(super) fn ts_term(t: &str) -> String {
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

