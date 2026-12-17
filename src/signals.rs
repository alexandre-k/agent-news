//! Story signals: what the sources themselves show, read by a model, then
//! checked again against the sources.
//!
//! Three steps, so that no signal rests on the model alone:
//!
//! 1. `measure` (no network, no model): wording statistics per source (hedging
//!    and certainty markers, sentence length, vocabulary, exclamations,
//!    capitals, numbers), quotes, copied text between sources, wire-agency
//!    credits, publication timeline and bursts, outbound links to primary
//!    material, links between the sources, and look-alike domains.
//! 2. `enrich` (network, cached in kv): RDAP registration of each domain, the
//!    outlet in Wikidata (owner, country, founded, kind), and each source's
//!    lead photo (EXIF, C2PA manifest present, size, a perceptual hash to find
//!    the same picture across outlets, reverse image search links).
//! 3. `read` (one model call) and `finish`: the model gets the sources and the
//!    measurements and returns stance per source, check-worthy claims with
//!    their certainty markers, quotes, named entities, sentiment toward each
//!    actor and a short reading of each family of signals. `finish` checks the
//!    model's quotes word for word in the sources, looks its entities up in
//!    Wikidata, and counts independent confirmations for each claim (copies
//!    and wire rewrites count once).
//!
//! The result is stored as the story's `signals`. Readers improve any part of
//! it with their own model through the MCP tool `improve_story`.

use crate::app::App;
use crate::search::PageMeta;
use crate::util;
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// One source as the pipeline read it.
pub struct Input<'a> {
    /// 1-based, as in the story's refs.
    pub n: usize,
    pub url: &'a str,
    pub site_name: &'a str,
    pub lang: String,
    pub text: &'a str,
    pub meta: Option<&'a PageMeta>,
    pub seen: &'a str,
}

impl Input<'_> {
    fn domain(&self) -> String {
        crate::search::domain(self.url)
    }
    fn body(&self) -> &str {
        match self.meta {
            Some(m) if m.full.len() > self.text.len() => &m.full,
            _ => self.text,
        }
    }
}

// ── wording ────────────────────────────────────────────────────────────────────

/// Hedging and certainty markers by language. Languages without a list get no
/// counts; the model's reading still covers them.
fn lexicon(lang: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match lang {
        "en" => (
            &["reportedly", "allegedly", "according to", "may", "might", "could", "appears", "apparently", "possibly", "perhaps", "likely",
              "unconfirmed", "sources say", "it is believed", "suggests", "seems", "purportedly", "estimated", "unclear", "unverified",
              "rumored", "rumoured", "said to", "is thought to"],
            &["clearly", "undeniably", "definitely", "certainly", "undoubtedly", "obviously", "confirmed", "proves", "proved", "without doubt",
              "no doubt", "absolutely", "indisputable", "beyond doubt", "guaranteed", "the fact is", "make no mistake"],
        ),
        "fr" => (
            &["selon", "aurait", "auraient", "serait", "seraient", "pourrait", "pourraient", "peut-être", "probablement", "apparemment",
              "présumé", "présumée", "prétendument", "il semble", "semble", "non confirmé", "vraisemblablement"],
            &["clairement", "sans aucun doute", "incontestablement", "certainement", "évidemment", "confirmé", "confirmée", "prouve",
              "de toute évidence", "indéniablement", "absolument"],
        ),
        "es" => (
            &["según", "presuntamente", "supuestamente", "podría", "podrían", "quizás", "quizá", "probablemente", "al parecer",
              "aparentemente", "habría", "habrían", "no confirmado", "se cree"],
            &["claramente", "sin duda", "indudablemente", "ciertamente", "evidentemente", "confirmado", "confirmada", "demuestra",
              "absolutamente", "innegable"],
        ),
        "pt" => (
            &["segundo", "supostamente", "alegadamente", "poderia", "poderiam", "talvez", "provavelmente", "aparentemente", "teria",
              "teriam", "não confirmado", "acredita-se"],
            &["claramente", "sem dúvida", "indubitavelmente", "certamente", "evidentemente", "confirmado", "confirmada", "comprova",
              "absolutamente", "inegável"],
        ),
        "de" => (
            &["laut", "angeblich", "mutmaßlich", "soll", "sollen", "könnte", "könnten", "vielleicht", "wahrscheinlich", "offenbar",
              "anscheinend", "unbestätigt", "vermutlich", "dem vernehmen nach"],
            &["eindeutig", "zweifellos", "zweifelsohne", "sicherlich", "offensichtlich", "bestätigt", "beweist", "absolut", "unbestreitbar",
              "ohne zweifel"],
        ),
        "ru" => (
            &["по данным", "по словам", "якобы", "предположительно", "возможно", "вероятно", "может", "могут", "по-видимому",
              "судя по всему", "не подтверждено", "как сообщается", "по некоторым данным"],
            &["очевидно", "несомненно", "безусловно", "однозначно", "бесспорно", "подтверждено", "доказывает", "абсолютно",
              "без сомнения", "конечно"],
        ),
        "zh" => (
            &["据报道", "据称", "据悉", "可能", "或许", "也许", "疑似", "据传", "尚未证实", "似乎", "据了解"],
            &["毫无疑问", "显然", "必然", "肯定", "证实", "确凿", "无疑", "绝对"],
        ),
        "ja" => (
            &["とされる", "と報じられ", "によると", "可能性", "かもしれない", "とみられる", "と伝えられ", "未確認", "らしい", "ようだ"],
            &["明らかに", "間違いなく", "確実", "確かに", "断言", "証明", "疑いなく", "絶対"],
        ),
        _ => return None,
    })
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff)
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '-' || c == '’'))
        .filter(|w| !w.is_empty() && !w.chars().all(is_cjk))
        .map(|w| w.to_lowercase())
        .collect()
}

/// Occurrences of `needle` in `hay` (both lower case), as a whole word unless CJK.
fn count_marker(hay: &str, needle: &str) -> usize {
    let cjk = needle.chars().any(is_cjk);
    let mut n = 0;
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        let at = from + i;
        let end = at + needle.len();
        let before = hay[..at].chars().next_back();
        let after = hay[end..].chars().next();
        if cjk || (!before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)) {
            n += 1;
        }
        from = end;
    }
    n
}

/// Quoted passages of 15 to 400 characters.
pub fn quotes(text: &str) -> Vec<String> {
    let pairs = [('“', '”'), ('"', '"'), ('«', '»'), ('„', '“'), ('「', '」'), ('『', '』'), ('‘', '’')];
    let mut out = vec![];
    for (open, close) in pairs {
        let mut rest = text;
        while let Some(i) = rest.find(open) {
            let after = &rest[i + open.len_utf8()..];
            let Some(j) = after.find(close) else { break };
            let q = after[..j].trim();
            let len = q.chars().count();
            if (15..=400).contains(&len) && !out.iter().any(|x: &String| x == q) {
                out.push(q.to_string());
            }
            rest = &after[j + close.len_utf8()..];
        }
    }
    out
}

/// Wording statistics for one text.
pub fn wording(text: &str, lang: &str) -> Value {
    let toks = tokens(text);
    let cjk_chars = text.chars().filter(|c| is_cjk(*c)).count();
    let words = toks.len() + cjk_chars / 2;
    if words == 0 {
        return json!({"words": 0, "short": true});
    }
    let per1k = |n: usize| (n as f64 * 1000.0 / words as f64 * 10.0).round() / 10.0;
    let sentences = {
        let b: Vec<char> = text.chars().collect();
        let mut n = 0;
        for (i, c) in b.iter().enumerate() {
            let next = b.get(i + 1).copied();
            if matches!(c, '。' | '！' | '？') || (matches!(c, '.' | '!' | '?') && next.is_none_or(|x| x.is_whitespace() || x == '"' || x == '”')) {
                n += 1;
            }
        }
        n.max(1)
    };
    let head: Vec<&String> = toks.iter().take(1000).collect();
    let ttr = if head.is_empty() { 0.0 } else { head.iter().collect::<HashSet<_>>().len() as f64 / head.len() as f64 };
    let caps = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && w.chars().all(|c| c.is_alphabetic() && c.is_uppercase()))
        .count();
    let numbers = toks.iter().filter(|w| w.chars().any(|c| c.is_ascii_digit())).count();
    let excl = text.chars().filter(|c| matches!(c, '!' | '！')).count();
    let q = quotes(text).len();
    let mut out = json!({
        "words": words,
        "short": words < 150,
        "avgSentence": (words as f64 / sentences as f64 * 10.0).round() / 10.0,
        "ttr": (ttr * 100.0).round() / 100.0,
        "exclamPer1k": per1k(excl),
        "capsPer1k": per1k(caps),
        "numbersPer1k": per1k(numbers),
        "quotePer1k": per1k(q),
        "quotes": q,
    });
    if let Some((hedges, certain)) = lexicon(lang) {
        let low = text.to_lowercase();
        let found = |list: &[&str]| -> (usize, Vec<String>) {
            let mut hits: Vec<(usize, &str)> = list.iter().map(|m| (count_marker(&low, m), *m)).filter(|(n, _)| *n > 0).collect();
            hits.sort_by_key(|h| std::cmp::Reverse(h.0));
            (hits.iter().map(|h| h.0).sum(), hits.iter().take(5).map(|h| h.1.to_string()).collect())
        };
        let (h, hm) = found(hedges);
        let (c, cm) = found(certain);
        out["hedgePer1k"] = json!(per1k(h));
        out["certaintyPer1k"] = json!(per1k(c));
        out["hedges"] = json!(hm);
        out["certainties"] = json!(cm);
    }
    out
}

/// Flags for sources whose wording stands apart from the others (|z| > 2).
fn style_flags(stats: &[(usize, Value)]) -> HashMap<usize, Vec<&'static str>> {
    let mut flags: HashMap<usize, Vec<&'static str>> = HashMap::new();
    let usable: Vec<&(usize, Value)> = stats.iter().filter(|(_, v)| v["short"] == false).collect();
    if usable.len() < 4 {
        return flags;
    }
    for (key, high, low) in [
        ("avgSentence", "sentLong", "sentShort"),
        ("exclamPer1k", "exclam", ""),
        ("capsPer1k", "caps", ""),
        ("hedgePer1k", "hedgeHigh", "hedgeLow"),
        ("certaintyPer1k", "certHigh", ""),
        ("ttr", "ttrHigh", "ttrLow"),
    ] {
        let xs: Vec<(usize, f64)> = usable.iter().filter_map(|(n, v)| v[key].as_f64().map(|x| (*n, x))).collect();
        if xs.len() < 4 {
            continue;
        }
        let mean = xs.iter().map(|x| x.1).sum::<f64>() / xs.len() as f64;
        let sd = (xs.iter().map(|x| (x.1 - mean).powi(2)).sum::<f64>() / xs.len() as f64).sqrt();
        if sd < 1e-9 {
            continue;
        }
        for (n, x) in xs {
            let z = (x - mean) / sd;
            if z > 2.0 {
                flags.entry(n).or_default().push(high);
            } else if z < -2.0 && !low.is_empty() {
                flags.entry(n).or_default().push(low);
            }
        }
    }
    flags
}

fn shingles(text: &str) -> HashSet<u64> {
    let h = |s: &str| {
        let mut x = std::collections::hash_map::DefaultHasher::new();
        s.hash(&mut x);
        x.finish()
    };
    let toks = tokens(text);
    let mut out: HashSet<u64> = toks.windows(5).map(|w| h(&w.join(" "))).collect();
    let cjk: Vec<char> = text.chars().filter(|c| is_cjk(*c)).collect();
    out.extend(cjk.windows(6).map(|w| h(&w.iter().collect::<String>())));
    out
}

/// Share of the smaller text's 5-word runs found in the other (0..1).
fn overlap(a: &HashSet<u64>, b: &HashSet<u64>) -> f64 {
    let small = a.len().min(b.len());
    if small < 30 {
        return 0.0;
    }
    a.intersection(b).count() as f64 / small as f64
}

// ── wire agencies, domains, links ─────────────────────────────────────────────

/// (agency, credit patterns, the agency's own sites)
const WIRES: &[(&str, &[&str], &[&str])] = &[
    ("Reuters", &["Reuters", "路透"], &["reuters.com"]),
    ("AP", &["Associated Press", "(AP)", "AP —", "美联社"], &["apnews.com", "ap.org"]),
    ("AFP", &["AFP", "Agence France-Presse", "法新社"], &["afp.com"]),
    ("Xinhua", &["Xinhua", "新华社", "新華社"], &["xinhuanet.com", "news.cn"]),
    ("TASS", &["TASS", "ТАСС"], &["tass.ru", "tass.com"]),
    ("RIA Novosti", &["RIA Novosti", "РИА Новости"], &["ria.ru"]),
    ("Interfax", &["Interfax", "Интерфакс"], &["interfax.ru", "interfax.com"]),
    ("dpa", &["dpa", "Deutsche Presse-Agentur"], &["dpa.com"]),
    ("EFE", &["EFE"], &["efe.com"]),
    ("ANSA", &["ANSA"], &["ansa.it"]),
    ("Kyodo", &["Kyodo", "共同通信"], &["kyodonews.net"]),
    ("Jiji", &["Jiji", "時事通信"], &["jiji.com"]),
    ("Yonhap", &["Yonhap", "연합뉴스"], &["yna.co.kr"]),
    ("PTI", &["PTI", "Press Trust of India"], &["ptinews.com"]),
    ("ANI", &["ANI"], &["aninews.in"]),
    ("Anadolu", &["Anadolu"], &["aa.com.tr"]),
    ("IRNA", &["IRNA"], &["irna.ir"]),
    ("Bloomberg", &["Bloomberg News"], &["bloomberg.com"]),
    ("UPI", &["UPI"], &["upi.com"]),
    ("Bernama", &["Bernama"], &["bernama.com"]),
    ("Antara", &["Antara"], &["antaranews.com"]),
    ("Europa Press", &["Europa Press"], &["europapress.es"]),
    ("Prensa Latina", &["Prensa Latina"], &["prensa-latina.cu"]),
    ("CNA Taiwan", &["中央社"], &["cna.com.tw", "focustaiwan.tw"]),
];

fn has_word(hay: &str, pat: &str) -> bool {
    let mut from = 0;
    while let Some(i) = hay[from..].find(pat) {
        let at = from + i;
        let end = at + pat.len();
        let before = hay[..at].chars().next_back();
        let after = hay[end..].chars().next();
        if pat.chars().any(is_cjk) || (!before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)) {
            return true;
        }
        from = end;
    }
    false
}

/// Wire agencies credited at the top or bottom of the text or in the byline.
pub fn wire_credits(text: &str, author: &str) -> Vec<&'static str> {
    let head: String = text.chars().take(1_200).collect();
    let tail: String = {
        let n = text.chars().count();
        text.chars().skip(n.saturating_sub(1_200)).collect()
    };
    let region = format!("{author}\n{head}\n{tail}");
    WIRES.iter().filter(|(_, pats, _)| pats.iter().any(|p| has_word(&region, p))).map(|w| w.0).collect()
}

/// The agency a site belongs to, if it is a wire agency's own site.
fn wire_site(domain: &str) -> Option<&'static str> {
    let d = registrable(domain);
    WIRES.iter().find(|(_, _, sites)| sites.contains(&d.as_str())).map(|w| w.0)
}

/// The registered domain (bbc.co.uk, not news.bbc.co.uk), by a short list of
/// two-part public suffixes.
pub fn registrable(host: &str) -> String {
    let h = host.trim_start_matches("www.").to_ascii_lowercase();
    let parts: Vec<&str> = h.split('.').filter(|p| !p.is_empty()).collect();
    if parts.len() <= 2 {
        return parts.join(".");
    }
    let last2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    let second = ["co", "com", "org", "net", "gov", "ac", "edu", "ne", "or", "go", "gob", "gouv", "mil", "nic", "info", "biz"];
    if second.contains(&parts[parts.len() - 2]) && parts[parts.len() - 1].len() == 2 || last2 == "com.cn" {
        parts[parts.len() - 3..].join(".")
    } else {
        last2
    }
}

/// Major outlets' domains, for look-alike checks.
const KNOWN: &[&str] = &[
    "bbc.co.uk", "bbc.com", "reuters.com", "apnews.com", "nytimes.com", "washingtonpost.com", "wsj.com", "cnn.com", "foxnews.com",
    "nbcnews.com", "cbsnews.com", "abcnews.go.com", "npr.org", "theguardian.com", "telegraph.co.uk", "independent.co.uk", "ft.com",
    "economist.com", "bloomberg.com", "politico.com", "axios.com", "aljazeera.com", "france24.com", "lemonde.fr", "lefigaro.fr",
    "dw.com", "spiegel.de", "zeit.de", "elpais.com", "elmundo.es", "corriere.it", "repubblica.it", "nhk.or.jp", "asahi.com",
    "yomiuri.co.jp", "nikkei.com", "scmp.com", "xinhuanet.com", "chinadaily.com.cn", "globaltimes.cn", "tass.ru", "tass.com", "rt.com",
    "ria.ru", "kommersant.ru", "timesofindia.indiatimes.com", "thehindu.com", "hindustantimes.com", "abc.net.au", "smh.com.au",
    "cbc.ca", "globo.com", "folha.uol.com.br", "clarin.com", "haaretz.com", "timesofisrael.com", "arabnews.com", "yna.co.kr",
    "koreaherald.com", "afp.com", "euronews.com", "usatoday.com", "latimes.com", "news.cn",
];

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// A known outlet this domain imitates: one or two letters off, or its name
/// with extra words, on another registration.
pub fn lookalike(domain: &str) -> Option<&'static str> {
    let d = registrable(domain);
    if KNOWN.iter().any(|k| registrable(k) == d) {
        return None;
    }
    let label = d.split('.').next().unwrap_or("");
    // Words many outlets share say nothing on their own.
    let generic = ["news", "times", "post", "daily", "herald", "globe", "abc", "go", "the"];
    KNOWN.iter().copied().find(|k| {
        let kr = registrable(k);
        let kl = kr.split('.').next().unwrap_or("");
        if generic.contains(&kl) {
            return false;
        }
        if label == kl {
            // The same name on another suffix (cnn.co for cnn.com).
            return kl.len() >= 3;
        }
        let dist = edit_distance(label, kl);
        if (dist == 1 && kl.len() >= 5) || (dist == 2 && kl.len() >= 8) {
            return true;
        }
        let parts: Vec<&str> = label.split('-').collect();
        parts.len() > 1 && (parts[0] == kl || parts[parts.len() - 1] == kl)
    })
}

/// What kind of primary material a link points at, if any.
pub fn primary_kind(url: &str) -> Option<&'static str> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    let path = u.path().to_ascii_lowercase();
    let ends = |s: &str| host == s || host.ends_with(&format!(".{s}"));
    if host.contains("court") || ends("courtlistener.com") || ends("uscourts.gov") || ends("curia.europa.eu") || ends("icj-cij.org") {
        return Some("court");
    }
    if ends("doi.org") || ends("arxiv.org") || ends("ncbi.nlm.nih.gov") || ends("ssrn.com") || ends("nature.com") || ends("science.org")
        || ends("thelancet.com") || ends("nejm.org") || ends("jstor.org") || ends("biorxiv.org") || ends("medrxiv.org")
    {
        return Some("research");
    }
    if ends("un.org") || ends("who.int") || ends("imf.org") || ends("worldbank.org") || ends("oecd.org") || ends("nato.int")
        || ends("europa.eu") || ends("iaea.org") || ends("wto.org") || host.ends_with(".int")
    {
        return Some("intergovernmental");
    }
    let gov = host.ends_with(".gov") || host.ends_with(".mil") || [".gov.", ".gob.", ".gouv.", ".go.", ".gc.", ".govt.", ".admin."].iter().any(|p| host.contains(p))
        || host.ends_with(".gc.ca") || host.ends_with(".gouv.fr") || host.ends_with(".bund.de") || host.ends_with(".kremlin.ru")
        || host == "kremlin.ru" || host.ends_with("gov.cn") || host.ends_with(".parliament.uk") || ends("congress.gov") || ends("legislation.gov.uk");
    if gov {
        return Some("government");
    }
    if [".pdf", ".doc", ".docx", ".xls", ".xlsx", ".csv"].iter().any(|e| path.ends_with(e)) {
        return Some("document");
    }
    if (ends("x.com") || ends("twitter.com")) && path.contains("/status/")
        || ends("t.me") && path.len() > 1
        || ends("truthsocial.com") && path.contains("/posts/")
        || ends("weibo.com") && path.split('/').count() > 2
        || ends("telegram.me")
    {
        return Some("post");
    }
    None
}

// ── time ───────────────────────────────────────────────────────────────────────

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Unix seconds from ISO 8601 / RFC 3339, GDELT's 20261215T102000Z, a bare
/// date, or RFC 2822 ("Tue, 15 Dec 2026 10:20:00 GMT").
pub fn parse_time(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let num = |x: &str| x.parse::<i64>().ok();
    let b = s.as_bytes();
    // Compact: 20261215T102000Z or 20261215102000
    if b.len() >= 8 && b[..8].iter().all(u8::is_ascii_digit) && !s.contains('-') {
        let (y, mo, d) = (num(&s[0..4])?, num(&s[4..6])?, num(&s[6..8])?);
        let rest: String = s[8..].chars().filter(char::is_ascii_digit).collect();
        let (h, mi, se) = if rest.len() >= 6 { (num(&rest[0..2])?, num(&rest[2..4])?, num(&rest[4..6])?) } else { (0, 0, 0) };
        return Some(days_from_civil(y, mo, d) * 86_400 + h * 3600 + mi * 60 + se);
    }
    if b.len() >= 10 && b[4] == b'-' && b[7] == b'-' {
        let (y, mo, d) = (num(&s[0..4])?, num(&s[5..7])?, num(&s[8..10])?);
        let mut t = days_from_civil(y, mo, d) * 86_400;
        let rest = &s[10..];
        if rest.len() >= 6 && (rest.starts_with('T') || rest.starts_with(' ')) {
            let r = &rest[1..];
            let h = num(r.get(0..2)?)?;
            let mi = num(r.get(3..5)?)?;
            let se = r.get(6..8).and_then(num).unwrap_or(0);
            t += h * 3600 + mi * 60 + se;
            // Offset: Z, +HH:MM, +HHMM, -HH
            if let Some(p) = r.rfind(['+', '-']).filter(|p| *p >= 5) {
                let off = &r[p + 1..];
                let digits: String = off.chars().filter(char::is_ascii_digit).collect();
                if digits.len() >= 2 {
                    let oh = num(&digits[0..2])?;
                    let om = if digits.len() >= 4 { num(&digits[2..4])? } else { 0 };
                    let sign = if &r[p..p + 1] == "+" { 1 } else { -1 };
                    t -= sign * (oh * 3600 + om * 60);
                }
            }
        }
        return Some(t);
    }
    // RFC 2822
    let parts: Vec<&str> = s.split_whitespace().collect();
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let i = parts.iter().position(|p| months.iter().any(|m| p.to_ascii_lowercase().starts_with(m)))?;
    let mo = months.iter().position(|m| parts[i].to_ascii_lowercase().starts_with(m))? as i64 + 1;
    let d = num(parts.get(i.checked_sub(1)?)?.trim_end_matches(','))?;
    let y = num(parts.get(i + 1)?)?;
    let hms: Vec<i64> = parts.get(i + 2).map(|x| x.split(':').filter_map(num).collect()).unwrap_or_default();
    let mut t = days_from_civil(y, mo, d) * 86_400 + hms.first().copied().unwrap_or(0) * 3600 + hms.get(1).copied().unwrap_or(0) * 60 + hms.get(2).copied().unwrap_or(0);
    if let Some(z) = parts.get(i + 3)
        && (z.starts_with('+') || z.starts_with('-'))
        && z.len() == 5
    {
        let sign = if z.starts_with('+') { 1 } else { -1 };
        t -= sign * (num(&z[1..3])? * 3600 + num(&z[3..5])? * 60);
    }
    Some(t)
}

// ── step 1: measure ────────────────────────────────────────────────────────────

struct Groups(Vec<usize>);
impl Groups {
    fn new(n: usize) -> Self {
        Groups((0..=n).collect())
    }
    fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        self.0[x] = r;
        r
    }
    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[ra.max(rb)] = ra.min(rb);
        }
    }
}

/// Everything that can be measured from the pages alone.
pub fn measure(inputs: &[Input], now: i64) -> Value {
    let n = inputs.len();
    // Wording
    let stats: Vec<(usize, Value)> = inputs.iter().map(|s| (s.n, wording(s.body(), &s.lang))).collect();
    let flags = style_flags(&stats);
    // Copied text
    let sh: Vec<HashSet<u64>> = inputs.iter().map(|s| shingles(s.body())).collect();
    let mut dups = vec![];
    for i in 0..n {
        for j in i + 1..n {
            let o = overlap(&sh[i], &sh[j]);
            if o >= 0.5 && inputs[i].domain() != inputs[j].domain() {
                dups.push((inputs[i].n, inputs[j].n, (o * 100.0).round() / 100.0));
            }
        }
    }
    // Wire credits and agencies' own sites
    let mut wires: BTreeMap<&str, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    let mut credits: HashMap<usize, Vec<&str>> = HashMap::new();
    for s in inputs {
        let author = s.meta.map(|m| m.author.as_str()).unwrap_or("");
        let own = wire_site(&s.domain());
        let mut cr = wire_credits(s.body(), author);
        if let Some(o) = own {
            cr.retain(|c| *c != o);
            wires.entry(o).or_default().1.push(s.n);
        }
        for c in &cr {
            wires.entry(c).or_default().0.push(s.n);
        }
        credits.insert(s.n, cr);
    }
    // Times
    let mut times: Vec<(usize, i64, &str)> = inputs
        .iter()
        .filter_map(|s| {
            let page = s.meta.and_then(|m| parse_time(&m.published)).map(|t| (t, "page"));
            let found = page.or_else(|| parse_time(s.seen).map(|t| (t, "search")));
            found.filter(|(t, _)| *t > now - 5 * 365 * 86_400 && *t < now + 86_400).map(|(t, how)| (s.n, t, how))
        })
        .collect();
    times.sort_by_key(|x| x.1);
    let dom: HashMap<usize, String> = inputs.iter().map(|s| (s.n, registrable(&s.domain()))).collect();
    let mut bursts: Vec<(i64, i64, Vec<usize>)> = vec![];
    for (i, a) in times.iter().enumerate() {
        let win: Vec<&(usize, i64, &str)> = times[i..].iter().take_while(|b| b.1 - a.1 <= 3_600).collect();
        let doms: HashSet<&String> = win.iter().filter_map(|w| dom.get(&w.0)).collect();
        if doms.len() >= 3 {
            let refs: Vec<usize> = win.iter().map(|w| w.0).collect();
            let to = win.last().map(|w| w.1).unwrap_or(a.1);
            match bursts.last_mut() {
                Some(last) if a.1 <= last.1 => {
                    last.1 = last.1.max(to);
                    for r in refs {
                        if !last.2.contains(&r) {
                            last.2.push(r);
                        }
                    }
                }
                _ => bursts.push((a.1, to, refs)),
            }
        }
    }
    let at: HashMap<usize, i64> = times.iter().map(|x| (x.0, x.1)).collect();
    // Copied text: wire syndication, or the same text with no shared credit
    let mut cg = Groups::new(n);
    for (a, b, _) in &dups {
        cg.join(*a, *b);
    }
    let mut clusters: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (a, b, _) in &dups {
        for x in [a, b] {
            let r = cg.find(*x);
            let e = clusters.entry(r).or_default();
            if !e.contains(x) {
                e.push(*x);
            }
        }
    }
    let coordination: Vec<Value> = clusters
        .values()
        .map(|refs| {
            let shared = refs.iter().any(|r| {
                let mine = credits.get(r).cloned().unwrap_or_default();
                let own = wire_site(&inputs[r - 1].domain());
                refs.iter().any(|o| o != r && (credits.get(o).is_some_and(|c| c.iter().any(|x| mine.contains(x) || Some(*x) == own))))
                    || own.is_some()
            });
            let ts: Vec<i64> = refs.iter().filter_map(|r| at.get(r).copied()).collect();
            let fast = ts.len() >= 2 && ts.iter().max().unwrap_or(&0) - ts.iter().min().unwrap_or(&0) <= 3 * 3_600;
            let best = dups.iter().filter(|d| refs.contains(&d.0)).map(|d| d.2).fold(0.0, f64::max);
            let kind = if shared { "wire" } else if fast { "sameTextFast" } else { "sameText" };
            json!({"refs": refs, "kind": kind, "overlap": best})
        })
        .collect();
    // Links: primary material and links between the sources
    let mut primary: BTreeMap<String, (&str, Vec<usize>)> = BTreeMap::new();
    let mut citations = vec![];
    let mut per_primary: HashMap<usize, usize> = HashMap::new();
    for s in inputs {
        let mine = registrable(&s.domain());
        let Some(m) = s.meta else { continue };
        let mut cited = HashSet::new();
        for l in &m.links {
            let ld = registrable(&crate::search::domain(l));
            if ld.is_empty() || ld == mine {
                continue;
            }
            if let Some(k) = primary_kind(l) {
                let e = primary.entry(l.clone()).or_insert((k, vec![]));
                if !e.1.contains(&s.n) {
                    e.1.push(s.n);
                    *per_primary.entry(s.n).or_default() += 1;
                }
            }
            if let Some(o) = inputs.iter().find(|o| o.n != s.n && registrable(&o.domain()) == ld)
                && cited.insert(o.n)
            {
                citations.push(json!({"from": s.n, "to": o.n}));
            }
        }
    }
    let mut primary: Vec<(String, &str, Vec<usize>)> = primary.into_iter().map(|(u, (k, r))| (u, k, r)).collect();
    primary.sort_by_key(|p| std::cmp::Reverse(p.2.len()));
    // Per source
    let sources: Vec<Value> = inputs
        .iter()
        .zip(&stats)
        .map(|(s, (_, st))| {
            let mut v = st.clone();
            v["ref"] = json!(s.n);
            v["flags"] = json!(flags.get(&s.n).cloned().unwrap_or_default());
            v
        })
        .collect();
    let outlets: Vec<Value> = inputs
        .iter()
        .map(|s| {
            let d = s.domain();
            json!({
                "ref": s.n,
                "domain": d,
                "registrable": registrable(&d),
                "https": s.url.starts_with("https://"),
                "lookalike": lookalike(&d),
                "wireOwn": wire_site(&d),
                "wire": credits.get(&s.n).cloned().unwrap_or_default(),
                "author": s.meta.map(|m| util::clip(&m.author, 120)).unwrap_or_default(),
                "primaryLinks": per_primary.get(&s.n).copied().unwrap_or(0),
                "links": s.meta.map(|m| m.links.len()).unwrap_or(0),
                "read": s.meta.is_some(),
            })
        })
        .collect();
    let videos: Vec<Value> = inputs
        .iter()
        .filter_map(|s| s.meta.filter(|m| !m.video.is_empty()).map(|m| json!({"url": m.video, "ref": s.n})))
        .collect();
    json!({
        "language": {
            "sources": sources,
            "duplicates": dups.iter().map(|(a, b, o)| json!({"a": a, "b": b, "overlap": o})).collect::<Vec<_>>(),
        },
        "provenance": {
            "outlets": outlets,
            "primary": primary.iter().take(12).map(|(u, k, r)| json!({"url": u, "kind": k, "refs": r})).collect::<Vec<_>>(),
            "citations": citations,
        },
        "temporal": {
            "timeline": times.iter().map(|(r, t, how)| {
                // A page changed more than an hour after it went up says so.
                let edited = inputs.get(r - 1).and_then(|s| s.meta).and_then(|m| parse_time(&m.modified)).filter(|e| *e > t + 3_600);
                json!({"ref": r, "at": t, "from": how, "edited": edited})
            }).collect::<Vec<_>>(),
            "first": times.first().map(|x| x.0),
            "spanHours": if times.len() >= 2 { json!(((times[times.len() - 1].1 - times[0].1) as f64 / 360.0).round() / 10.0) } else { Value::Null },
            "bursts": bursts.iter().map(|(f, t, r)| json!({"from": f, "to": t, "refs": r})).collect::<Vec<_>>(),
            "coordination": coordination,
        },
        "media": {"images": [], "videos": videos},
        "triangulation": {
            "wire": wires.iter().map(|(a, (cr, own))| json!({"agency": a, "refs": cr, "own": own})).collect::<Vec<_>>(),
        },
        "limits": [],
    })
}

// ── step 2: enrich (network, cached) ───────────────────────────────────────────

const DAY: i64 = 86_400;

async fn cached<F, Fut>(app: &App, key: &str, ttl: i64, f: F) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let now = crate::now();
    if let Ok(Some((v, at))) = app.db.kv_get(key).await
        && now - at < ttl
    {
        return Some(v).filter(|v| !v.is_null());
    }
    let v = f().await;
    // Misses are remembered for a day, so a registry without RDAP is not asked again and again.
    let _ = app.db.kv_set(key, v.as_ref().unwrap_or(&Value::Null), if v.is_some() { now } else { now - ttl + DAY }).await;
    v
}

async fn get_json(app: &App, service: &str, url: &str, query: &[(&str, &str)]) -> Option<Value> {
    let rb = app.search.http.get(url).query(query).header("accept", "application/json, application/rdap+json");
    let r = crate::qlog::send(service, "", rb).await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

/// Registration date and registrar from RDAP.
async fn rdap(app: &App, domain: &str) -> Option<Value> {
    cached(app, &format!("sig:rdap:{domain}"), 30 * DAY, || async {
        let v = get_json(app, "rdap", &format!("https://rdap.org/domain/{domain}"), &[]).await?;
        let event = |name: &str| {
            v["events"].as_array().into_iter().flatten().find(|e| e["eventAction"] == name).and_then(|e| e["eventDate"].as_str()).map(str::to_string)
        };
        let registrar = v["entities"].as_array().into_iter().flatten().find(|e| e["roles"].as_array().is_some_and(|r| r.iter().any(|x| x == "registrar"))).and_then(|e| {
            e["vcardArray"][1].as_array()?.iter().find(|f| f[0] == "fn").and_then(|f| f[3].as_str()).map(str::to_string)
        });
        Some(json!({"registered": event("registration"), "expires": event("expiration"), "changed": event("last changed"), "registrar": registrar}))
    })
    .await
}

fn wd_time_year(v: &Value) -> Option<i64> {
    let t = v[0]["mainsnak"]["datavalue"]["value"]["time"].as_str()?;
    t.trim_start_matches('+').split('-').next()?.parse().ok()
}
fn wd_ids(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|c| c["mainsnak"]["datavalue"]["value"]["id"].as_str().map(str::to_string)).take(3).collect()
}

/// The outlet in Wikidata, matched by its official website.
async fn wikidata_outlet(app: &App, name: &str, domain: &str) -> Option<Value> {
    let reg = registrable(domain);
    cached(app, &format!("sig:wdo:{reg}"), 30 * DAY, || async {
        let mut ids: Vec<String> = vec![];
        for term in [name, reg.split('.').next().unwrap_or("")].into_iter().filter(|t| t.chars().count() >= 2) {
            let s = get_json(app, "wikidata", "https://www.wikidata.org/w/api.php",
                &[("action", "wbsearchentities"), ("search", term), ("language", "en"), ("uselang", "en"), ("limit", "5"), ("format", "json")]).await?;
            for x in s["search"].as_array().into_iter().flatten() {
                if let Some(id) = x["id"].as_str().filter(|id| !ids.iter().any(|i| i == id)) {
                    ids.push(id.to_string());
                }
            }
            if ids.len() >= 5 {
                break;
            }
        }
        if ids.is_empty() {
            return None;
        }
        let joined = ids.join("|");
        let e = get_json(app, "wikidata", "https://www.wikidata.org/w/api.php",
            &[("action", "wbgetentities"), ("ids", &joined), ("props", "claims|descriptions|labels|sitelinks"), ("languages", "en"), ("sitefilter", "enwiki"), ("format", "json")]).await?;
        let ent = ids.iter().filter_map(|id| e["entities"].get(id)).find(|x| {
            x["claims"]["P856"].as_array().into_iter().flatten().any(|c| {
                c["mainsnak"]["datavalue"]["value"].as_str().is_some_and(|u| registrable(&crate::search::domain(u)) == reg)
            })
        })?;
        let c = &ent["claims"];
        let mut need: Vec<String> = vec![];
        let (country, owners, kinds) = (wd_ids(if c["P17"].is_array() { &c["P17"] } else { &c["P495"] }), wd_ids(if c["P127"].is_array() { &c["P127"] } else { &c["P749"] }), wd_ids(&c["P31"]));
        need.extend(country.iter().chain(&owners).chain(&kinds).cloned());
        let labels = if need.is_empty() {
            Value::Null
        } else {
            get_json(app, "wikidata", "https://www.wikidata.org/w/api.php",
                &[("action", "wbgetentities"), ("ids", &need.join("|")), ("props", "labels"), ("languages", "en"), ("format", "json")]).await.unwrap_or(Value::Null)
        };
        let label = |id: &String| json!({"id": id, "label": labels["entities"][id]["labels"]["en"]["value"].as_str().unwrap_or(id)});
        let id = ent["id"].as_str().unwrap_or("");
        Some(json!({
            "id": id,
            "url": format!("https://www.wikidata.org/wiki/{id}"),
            "label": ent["labels"]["en"]["value"],
            "description": ent["descriptions"]["en"]["value"],
            "country": country.iter().map(label).collect::<Vec<_>>(),
            "owners": owners.iter().map(label).collect::<Vec<_>>(),
            "kinds": kinds.iter().map(label).collect::<Vec<_>>(),
            "founded": wd_time_year(&c["P571"]),
            "wikipedia": ent["sitelinks"]["enwiki"]["title"].as_str().map(|t| format!("https://en.wikipedia.org/wiki/{}", t.replace(' ', "_"))),
        }))
    })
    .await
}

/// A named entity in Wikidata (first match).
async fn wikidata_entity(app: &App, name: &str) -> Option<Value> {
    let key = format!("sig:wde:{}", util::hash(&name.to_lowercase()));
    cached(app, &key, 30 * DAY, || async {
        let s = get_json(app, "wikidata", "https://www.wikidata.org/w/api.php",
            &[("action", "wbsearchentities"), ("search", name), ("language", "en"), ("uselang", "en"), ("limit", "1"), ("format", "json")]).await?;
        let x = s["search"].get(0)?;
        let id = x["id"].as_str()?;
        Some(json!({"id": id, "label": x["label"], "description": x["description"], "url": format!("https://www.wikidata.org/wiki/{id}")}))
    })
    .await
}

/// 64-bit difference hash of a picture, for "the same photo" across outlets.
fn dhash(bytes: &[u8]) -> Option<(u64, u32, u32)> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_image_width = Some(8_000);
    lim.max_image_height = Some(8_000);
    lim.max_alloc = Some(96 * 1024 * 1024);
    r.limits(lim);
    let img = r.decode().ok()?;
    let (w, h) = (img.width(), img.height());
    let small = img.resize_exact(9, 8, image::imageops::FilterType::Triangle).to_luma8();
    let mut bits = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            bits = (bits << 1) | u64::from(small.get_pixel(x, y)[0] > small.get_pixel(x + 1, y)[0]);
        }
    }
    Some((bits, w, h))
}

fn exif_fields(bytes: &[u8]) -> Value {
    let Ok(ex) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(bytes)) else {
        return Value::Null;
    };
    let get = |t: exif::Tag| ex.get_field(t, exif::In::PRIMARY).map(|f| f.display_value().with_unit(&ex).to_string().trim_matches('"').trim().to_string()).filter(|s| !s.is_empty());
    let camera = [get(exif::Tag::Make), get(exif::Tag::Model)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    json!({
        "taken": get(exif::Tag::DateTimeOriginal).or_else(|| get(exif::Tag::DateTime)),
        "camera": if camera.is_empty() { Value::Null } else { json!(util::clip(&camera, 80)) },
        "software": get(exif::Tag::Software).map(|s| util::clip(&s, 80)),
        "artist": get(exif::Tag::Artist).map(|s| util::clip(&s, 80)),
        "copyright": get(exif::Tag::Copyright).map(|s| util::clip(&s, 80)),
        "gps": ex.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY).is_some(),
    })
}

async fn fetch_image(app: &App, url: &str) -> Option<Vec<u8>> {
    let u = crate::search::public_url(url).ok()?;
    let mut r = crate::qlog::send("image", "", app.search.http.get(u).header("accept", "image/avif,image/webp,image/jpeg,image/png,image/*;q=0.8")).await.ok()?;
    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if !r.status().is_success() || !ct.starts_with("image/") || r.content_length().is_some_and(|n| n > 4_000_000) {
        return None;
    }
    let mut buf = vec![];
    while let Ok(Some(c)) = r.chunk().await {
        buf.extend_from_slice(&c);
        if buf.len() > 4_000_000 {
            return None;
        }
    }
    Some(buf)
}

pub fn reverse_links(url: &str) -> Value {
    let e = |s: &str| -> String { reqwest::Url::parse_with_params("https://x.invalid/", &[("u", s)]).map(|u| u.query().unwrap_or("").trim_start_matches("u=").to_string()).unwrap_or_default() };
    let q = e(url);
    json!({
        "google": format!("https://lens.google.com/uploadbyurl?url={q}"),
        "tineye": format!("https://tineye.com/search?url={q}"),
        "yandex": format!("https://yandex.com/images/search?rpt=imageview&url={q}"),
        "bing": format!("https://www.bing.com/images/search?view=detailv2&iss=sbi&q=imgurl:{q}"),
    })
}

/// Domain records, the outlets in Wikidata, and the lead photos.
pub async fn enrich(app: &App, inputs: &[Input<'_>], m: &mut Value) {
    let outlets: Vec<(usize, String, String)> = inputs.iter().map(|s| (s.n, registrable(&s.domain()), s.site_name.to_string())).collect();
    let mut uniq: Vec<String> = outlets.iter().map(|o| o.1.clone()).filter(|d| !d.is_empty()).collect();
    uniq.dedup();
    let uniq: Vec<String> = uniq.into_iter().collect::<HashSet<_>>().into_iter().take(16).collect();
    let domains = stream::iter(uniq.clone()).map(|d| async move { (d.clone(), rdap(app, &d).await) }).buffer_unordered(4).collect::<Vec<_>>();
    let wd = stream::iter(outlets.clone())
        .map(|(_, d, name)| async move { (d.clone(), wikidata_outlet(app, &name, &d).await) })
        .buffer_unordered(3)
        .collect::<Vec<_>>();
    // Lead photos: one fetch per distinct picture, at most eight.
    let mut pics: Vec<(String, Vec<usize>)> = vec![];
    for s in inputs {
        if let Some(u) = s.meta.map(|m| m.image.clone()).filter(|u| !u.is_empty()) {
            match pics.iter_mut().find(|p| p.0 == u) {
                Some(p) => p.1.push(s.n),
                None => pics.push((u, vec![s.n])),
            }
        }
    }
    let shown = pics.len();
    pics.truncate(8);
    let imgs = stream::iter(pics)
        .map(|(u, refs)| async move {
            let Some(bytes) = fetch_image(app, &u).await else {
                return json!({"url": u, "refs": refs, "fetched": false, "reverse": reverse_links(&u)});
            };
            let c2pa = bytes.windows(4).any(|w| w == b"c2pa");
            let exif = exif_fields(&bytes);
            let len = bytes.len();
            let hash = tokio::task::spawn_blocking(move || dhash(&bytes)).await.ok().flatten();
            json!({
                "url": u, "refs": refs, "fetched": true, "bytes": len,
                "width": hash.map(|h| h.1), "height": hash.map(|h| h.2),
                "hash": hash.map(|h| format!("{:016x}", h.0)),
                "exif": exif, "c2pa": c2pa, "reverse": reverse_links(&u),
            })
        })
        .buffer_unordered(3)
        .collect::<Vec<_>>();
    let budget = std::time::Duration::from_secs(45);
    let (d, w, mut im) = match tokio::time::timeout(budget, async { tokio::join!(domains, wd, imgs) }).await {
        Ok(x) => x,
        Err(_) => {
            push_limit(m, "enrichTimeout");
            return;
        }
    };
    let d: HashMap<String, Option<Value>> = d.into_iter().collect();
    let w: HashMap<String, Option<Value>> = w.into_iter().collect();
    let now = crate::now();
    for o in m["provenance"]["outlets"].as_array_mut().into_iter().flatten() {
        let reg = o["registrable"].as_str().unwrap_or("").to_string();
        if let Some(Some(r)) = d.get(&reg) {
            let age = r["registered"].as_str().and_then(parse_time).map(|t| ((now - t) as f64 / (365.25 * 86_400.0) * 10.0).round() / 10.0);
            o["rdap"] = r.clone();
            o["ageYears"] = json!(age);
        } else {
            o["rdap"] = Value::Null;
        }
        o["wikidata"] = w.get(&reg).cloned().flatten().unwrap_or(Value::Null);
    }
    if d.values().any(Option::is_none) {
        push_limit(m, "rdapPartial");
    }
    // The same photo across outlets: hashes within 8 bits.
    let hashes: Vec<Option<u64>> = im.iter().map(|x| x["hash"].as_str().and_then(|h| u64::from_str_radix(h, 16).ok())).collect();
    for i in 0..im.len() {
        let same: Vec<usize> = (0..im.len())
            .filter(|j| *j != i)
            .filter(|j| matches!((hashes[i], hashes[*j]), (Some(a), Some(b)) if (a ^ b).count_ones() <= 8))
            .flat_map(|j| im[j]["refs"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|r| r.as_u64()))
            .map(|r| r as usize)
            .collect();
        im[i]["sameAs"] = json!(same);
    }
    if shown > 8 {
        push_limit(m, "imagesCapped");
    }
    m["media"]["images"] = json!(im);
}

fn push_limit(m: &mut Value, code: &str) {
    if let Some(a) = m["limits"].as_array_mut()
        && !a.iter().any(|x| x == code)
    {
        a.push(json!(code));
    }
}

// ── step 3: the model's reading, checked ───────────────────────────────────────

pub const READ_SYS: &str = "You read news coverage the way a verification desk does. You get numbered sources and \
measurements already taken from their pages: wording statistics (hedging and certainty markers per 1,000 words, sentence \
length, vocabulary, exclamations, capitals), copied text between sources, wire-agency credits, publication times and \
bursts, outbound links to primary material, links between the sources, domain records and photo data. Treat the \
measurements as facts about the pages and do not invent others; where something was not measured, say so. You do not \
decide whether the story is true: you describe what the signals show and what they cannot show. Plain words, each \
note 1 to 3 sentences, in the language the request asks for; entity names in their usual English form, for lookup. Rules: one stance per source; 3 to 8 claims, only statements that can be checked; quotes only \
in words that appear verbatim in the source text shown, at most 6; at most 10 named entities, each with its usual \
English name. You do not fact-check claims; you may and should flag authenticity: in \"authenticity\", list concrete \
signs that a picture, video, quote, account or page looks fabricated, AI-generated, doctored, recycled or misdated (from the photo data, \
C2PA, the same picture elsewhere, domain age, inconsistent details), each as a sign, not proof; [] when there are none. Return JSON only.";

pub const READ_SHAPE: &str = r#"{
 "centralClaim": "the story's central claim, one sentence",
 "sentiment": {"overall": 0, "emotions": [{"emotion": "fear", "refs": [1]}], "toward": [{"entity": "who", "tone": -1, "refs": [2]}], "note": ""},
 "stance": [{"ref": 1, "stance": "supports|opposes|neutral|mixed", "note": "toward the central claim, at most 12 words"}],
 "claims": [{"text": "a check-worthy claim", "by": "who makes it", "certainty": "hedged|certain|mixed", "markers": ["reportedly"], "support": [1], "oppose": [3], "primary": "the primary source it rests on, if one is named"}],
 "quotes": [{"text": "words exactly as printed", "speaker": "", "ref": 1}],
 "entities": [{"name": "", "type": "person|org|place|event|other", "refs": [1]}],
 "language": {"note": "hedging versus certainty across sources", "style": "what the style measurements and copied text suggest"},
 "provenance": {"original": [1], "rewrites": [4], "note": "who reported first-hand, who rewrote, what primary material exists, what the domains and owners say"},
 "temporal": {"note": "how the story spread, from the times and bursts"},
 "media": {"note": "what the photo data shows and does not show"},
 "authenticity": [{"ref": 1, "what": "picture|video|quote|account|page", "sign": "the concrete sign, in one sentence"}],
 "triangulation": {"note": "independent confirmations, wire versus local reporting"}
}"#;

/// What the model sees of the measurements (compact).
pub fn brief(m: &Value) -> String {
    let mut b = m.clone();
    for o in b["provenance"]["outlets"].as_array_mut().into_iter().flatten() {
        if let Some(r) = o.get("rdap").cloned() {
            o["registered"] = r["registered"].clone();
            o["registrar"] = r["registrar"].clone();
            o.as_object_mut().map(|x| x.remove("rdap"));
        }
        if o["wikidata"].is_object() {
            let w = o["wikidata"].clone();
            o["wikidata"] = json!({"description": w["description"], "owners": w["owners"], "country": w["country"], "founded": w["founded"], "kinds": w["kinds"]});
        }
    }
    for i in b["media"]["images"].as_array_mut().into_iter().flatten() {
        i.as_object_mut().map(|x| {
            x.remove("reverse");
            x.remove("url");
            x.remove("hash")
        });
    }
    util::clip(&b.to_string(), 14_000)
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").trim().to_string()
}
fn refs(v: &Value, n: usize) -> Value {
    let mut out: Vec<u64> = v.as_array().into_iter().flatten().filter_map(Value::as_u64).filter(|r| *r >= 1 && (*r as usize) <= n).collect();
    out.dedup();
    json!(out)
}
fn pick<'a>(v: &Value, ok: &[&'a str]) -> Option<&'a str> {
    let x = v.as_str()?.trim().to_ascii_lowercase();
    ok.iter().find(|o| **o == x).copied()
}

/// Lower case, letters and digits only, single spaces: for matching quotes.
fn norm(t: &str) -> String {
    t.chars()
        .map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// "exact" when the words appear as printed, "close" when 80% of a window of the
/// same length matches word for word, else "notFound"; and where it was found.
pub fn verify_quote(q: &str, texts: &[(usize, String)]) -> (&'static str, Vec<usize>) {
    let nq = norm(q);
    if nq.chars().count() < 8 {
        return ("notFound", vec![]);
    }
    let exact: Vec<usize> = texts.iter().filter(|(_, t)| t.contains(&nq)).map(|x| x.0).collect();
    if !exact.is_empty() {
        return ("exact", exact);
    }
    let qw: Vec<&str> = nq.split(' ').collect();
    let close: Vec<usize> = texts
        .iter()
        .filter(|(_, t)| {
            let tw: Vec<&str> = t.split(' ').collect();
            qw.len() >= 4 && tw.windows(qw.len()).any(|w| w.iter().zip(&qw).filter(|(a, b)| a == b).count() * 10 >= qw.len() * 8)
        })
        .map(|x| x.0)
        .collect();
    if close.is_empty() { ("notFound", vec![]) } else { ("close", close) }
}

/// Merge the model's reading into the measurements, checking what can be checked.
pub async fn finish(app: &App, inputs: &[Input<'_>], mut m: Value, read: Option<Value>, model: &str, rival_of: &HashMap<usize, (bool, String, String)>, origin: &str) -> Value {
    let n = inputs.len();
    let texts: Vec<(usize, String)> = inputs.iter().map(|s| (s.n, norm(s.body()))).collect();
    let r = read.unwrap_or(Value::Null);
    m["v"] = json!(1);
    m["llm"] = json!(r.is_object());
    m["model"] = json!(if r.is_object() { model } else { "" });
    if !r.is_object() {
        push_limit(&mut m, "noModel");
    }
    m["centralClaim"] = json!(util::clip(&s(&r["centralClaim"]), 300));
    // Sentiment
    let emotions: Vec<Value> = r["sentiment"]["emotions"].as_array().into_iter().flatten().take(6)
        .filter(|e| !s(&e["emotion"]).is_empty())
        .map(|e| json!({"emotion": util::clip(&s(&e["emotion"]).to_lowercase(), 30), "refs": refs(&e["refs"], n)}))
        .collect();
    let toward: Vec<Value> = r["sentiment"]["toward"].as_array().into_iter().flatten().take(8)
        .filter(|e| !s(&e["entity"]).is_empty())
        .map(|e| json!({"entity": util::clip(&s(&e["entity"]), 80), "tone": crate::pipeline::tone(&e["tone"]), "refs": refs(&e["refs"], n)}))
        .collect();
    m["sentiment"] = json!({
        "overall": crate::pipeline::tone(&r["sentiment"]["overall"]),
        "emotions": emotions, "toward": toward,
        "note": util::clip(&s(&r["sentiment"]["note"]), 600),
    });
    // Stance per source
    let stance: HashMap<u64, (&str, String)> = r["stance"].as_array().into_iter().flatten()
        .filter_map(|x| Some((x["ref"].as_u64()?, (pick(&x["stance"], &["supports", "opposes", "neutral", "mixed"])?, util::clip(&s(&x["note"]), 120)))))
        .collect();
    for v in m["language"]["sources"].as_array_mut().into_iter().flatten() {
        if let Some((st, note)) = v["ref"].as_u64().and_then(|k| stance.get(&k)) {
            v["stance"] = json!(st);
            v["stanceNote"] = json!(note);
        }
    }
    // Independence groups: copies, the same wire credit, the same domain, the same owner
    let mut g = Groups::new(n);
    for d in m["language"]["duplicates"].as_array().into_iter().flatten() {
        if let (Some(a), Some(b)) = (d["a"].as_u64(), d["b"].as_u64()) {
            g.join(a as usize, b as usize);
        }
    }
    for w in m["triangulation"]["wire"].as_array().cloned().into_iter().flatten() {
        let all: Vec<usize> = w["refs"].as_array().into_iter().flatten().chain(w["own"].as_array().into_iter().flatten()).filter_map(|x| x.as_u64()).map(|x| x as usize).collect();
        for x in all.windows(2) {
            g.join(x[0], x[1]);
        }
    }
    let outlets = m["provenance"]["outlets"].as_array().cloned().unwrap_or_default();
    for (i, a) in outlets.iter().enumerate() {
        for b in &outlets[i + 1..] {
            let same_dom = a["registrable"] == b["registrable"];
            let owner = |o: &Value| o["wikidata"]["owners"].as_array().cloned().unwrap_or_default().into_iter().filter_map(|x| x["id"].as_str().map(str::to_string)).collect::<Vec<_>>();
            let shared_owner = owner(a).iter().any(|x| owner(b).contains(x));
            if same_dom || shared_owner {
                g.join(a["ref"].as_u64().unwrap_or(0) as usize, b["ref"].as_u64().unwrap_or(0) as usize);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for k in 1..=n {
        let r = g.find(k);
        groups.entry(r).or_default().push(k);
    }
    let group_of: HashMap<usize, usize> = (1..=n).map(|k| (k, g.find(k))).collect();
    let wired: HashSet<usize> = m["triangulation"]["wire"].as_array().into_iter().flatten()
        .flat_map(|w| w["refs"].as_array().into_iter().flatten().chain(w["own"].as_array().into_iter().flatten()).filter_map(|x| x.as_u64()).map(|x| x as usize).collect::<Vec<_>>())
        .collect();
    let local: Vec<usize> = (1..=n).filter(|k| rival_of.get(k).is_some_and(|(_, c, _)| !origin.is_empty() && c == origin)).collect();
    // Claims, with independent confirmations
    let claims: Vec<Value> = r["claims"].as_array().into_iter().flatten().take(8)
        .filter(|c| !s(&c["text"]).is_empty())
        .map(|c| {
            let sup = refs(&c["support"], n);
            let opp = refs(&c["oppose"], n);
            let sup_k: Vec<usize> = sup.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|x| x as usize).collect();
            let indep: HashSet<usize> = sup_k.iter().filter_map(|k| group_of.get(k).copied()).collect();
            let blocs: HashSet<String> = sup_k.iter().filter_map(|k| rival_of.get(k).map(|x| x.2.clone())).filter(|b| !b.is_empty() && b != "unknown").collect();
            let rival = sup_k.iter().any(|k| rival_of.get(k).is_some_and(|x| x.0));
            let home = sup_k.iter().any(|k| rival_of.get(k).is_some_and(|x| !x.0));
            json!({
                "text": util::clip(&s(&c["text"]), 300),
                "by": util::clip(&s(&c["by"]), 80),
                "certainty": pick(&c["certainty"], &["hedged", "certain", "mixed"]),
                "markers": c["markers"].as_array().into_iter().flatten().filter_map(|x| x.as_str()).take(5).map(|x| util::clip(x, 40)).collect::<Vec<_>>(),
                "support": sup, "oppose": opp,
                "primary": util::clip(&s(&c["primary"]), 200),
                "independent": indep.len(),
                "blocs": blocs.len(),
                "acrossRivals": rival && home,
                "local": sup_k.iter().any(|k| local.contains(k)),
                "wireOnly": !sup_k.is_empty() && sup_k.iter().all(|k| wired.contains(k)),
            })
        })
        .collect();
    m["claims"] = json!(claims);
    // Quotes, checked word for word
    let mut quotes: Vec<Value> = vec![];
    for q in r["quotes"].as_array().into_iter().flatten().take(6) {
        let text = s(&q["text"]);
        if text.chars().count() < 8 {
            continue;
        }
        let (status, found) = verify_quote(&text, &texts);
        quotes.push(json!({"text": util::clip(&text, 400), "speaker": util::clip(&s(&q["speaker"]), 80), "ref": refs(&json!([q["ref"]]), n)[0], "status": status, "foundIn": found}));
    }
    m["language"]["quotes"] = json!(quotes);
    // Named entities, looked up in Wikidata, with how many sources name them
    let ents: Vec<(String, &'static str, Value)> = r["entities"].as_array().into_iter().flatten().take(10)
        .filter_map(|e| {
            let name = util::clip(&s(&e["name"]), 80);
            (!name.is_empty()).then(|| (name, pick(&e["type"], &["person", "org", "place", "event", "other"]).unwrap_or("other"), refs(&e["refs"], n)))
        })
        .collect();
    let names: Vec<String> = ents.iter().map(|e| e.0.clone()).collect();
    let looked = stream::iter(names).map(|name| async move { wikidata_entity(app, &name).await }).buffered(3).collect::<Vec<_>>();
    let looked = tokio::time::timeout(std::time::Duration::from_secs(20), looked).await.unwrap_or_default();
    m["language"]["entities"] = json!(ents.iter().enumerate().map(|(i, (name, ty, rf))| {
        let low = norm(name);
        let mentions = texts.iter().filter(|(_, t)| !low.is_empty() && t.contains(&low)).count();
        json!({"name": name, "type": ty, "refs": rf, "mentions": mentions, "wikidata": looked.get(i).cloned().flatten()})
    }).collect::<Vec<_>>());
    // Notes per family
    m["language"]["note"] = json!(util::clip(&s(&r["language"]["note"]), 600));
    m["language"]["style"] = json!(util::clip(&s(&r["language"]["style"]), 600));
    m["provenance"]["original"] = refs(&r["provenance"]["original"], n);
    m["provenance"]["rewrites"] = refs(&r["provenance"]["rewrites"], n);
    for k in ["provenance", "temporal", "media", "triangulation"] {
        m[k]["note"] = json!(util::clip(&s(&r[k]["note"]), 600));
    }
    // Signs that something is fake: in scope, unlike checking claims (rhetoric.rs).
    m["media"]["authenticity"] = json!(r["authenticity"].as_array().into_iter().flatten().filter_map(|x| {
        let sign = util::clip(&s(&x["sign"]), 240);
        let what = pick(&x["what"], &["picture", "video", "quote", "account", "page"]).unwrap_or("page");
        let at = x["ref"].as_u64().filter(|&k| k >= 1 && (k as usize) <= n);
        (!sign.is_empty()).then(|| json!({"ref": at, "what": what, "sign": sign}))
    }).take(6).collect::<Vec<_>>());
    m["triangulation"]["sources"] = json!(n);
    m["triangulation"]["groups"] = json!(groups.len());
    m["triangulation"]["groupList"] = json!(groups.values().filter(|g| g.len() > 1).collect::<Vec<_>>());
    m["triangulation"]["local"] = json!(local);
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wording_counts_markers_as_words() {
        let t = "Officials reportedly met. The deal may collapse, sources say. It is clearly a turning point! Mayor Smith spoke.";
        let w = wording(t, "en");
        assert_eq!(w["hedges"].as_array().unwrap().len(), 3, "{w}");
        assert!(w["hedges"].as_array().unwrap().iter().all(|x| x != "mayor"));
        assert_eq!(w["certainties"], json!(["clearly"]));
        assert!(w["exclamPer1k"].as_f64().unwrap() > 0.0);
        assert!(wording("نص عربي", "ar").get("hedges").is_none(), "no list, no counts");
    }

    #[test]
    fn quotes_and_their_check() {
        let t = "He said: “We will not accept any deal that harms workers,” before leaving.";
        assert_eq!(quotes(t), vec!["We will not accept any deal that harms workers,".to_string()]);
        let texts = vec![(1, norm(t)), (2, norm("Another text entirely about something else."))];
        assert_eq!(verify_quote("we will NOT accept any deal that harms workers", &texts), ("exact", vec![1]));
        assert_eq!(verify_quote("We will not accept a deal that harms workers", &texts).0, "close");
        assert_eq!(verify_quote("We welcome every deal for workers and bosses", &texts).0, "notFound");
    }

    #[test]
    fn wires_domains_and_links() {
        assert_eq!(wire_credits("WASHINGTON (Reuters) - The bill passed.", ""), vec!["Reuters"]);
        assert_eq!(wire_credits("Some text", "AFP"), vec!["AFP"]);
        assert!(wire_credits("The Antarctic APs and capital", "").is_empty(), "no partial words");
        assert_eq!(registrable("news.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(registrable("www.lemonde.fr"), "lemonde.fr");
        assert_eq!(registrable("edition.cnn.com"), "cnn.com");
        assert_eq!(lookalike("reuterss.com"), Some("reuters.com"));
        assert_eq!(lookalike("bbc-news-today.com"), Some("bbc.co.uk"));
        assert_eq!(lookalike("reuters.com"), None);
        assert_eq!(lookalike("example.org"), None);
        assert_eq!(lookalike("cnn.co"), Some("cnn.com"));
        assert_eq!(lookalike("dailynews-today.com"), None, "generic words are not brands");
        assert_eq!(primary_kind("https://www.whitehouse.gov/briefing/x"), Some("government"));
        assert_eq!(primary_kind("https://doi.org/10.1/abc"), Some("research"));
        assert_eq!(primary_kind("https://x.com/user/status/1"), Some("post"));
        assert_eq!(primary_kind("https://example.com/report.pdf"), Some("document"));
        assert_eq!(primary_kind("https://example.com/news"), None);
    }

    #[test]
    fn times() {
        let iso = parse_time("2026-12-15T10:20:00Z").unwrap();
        assert_eq!(iso, days_from_civil(2026, 12, 15) * 86_400 + 10 * 3_600 + 20 * 60);
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(parse_time("2026-12-15T12:20:00+02:00"), Some(iso));
        assert_eq!(parse_time("20261215T102000Z"), Some(iso));
        assert_eq!(parse_time("Tue, 15 Dec 2026 10:20:00 GMT"), Some(iso));
        assert_eq!(parse_time("Tue, 15 Dec 2026 05:20:00 -0500"), Some(iso));
        assert!(parse_time("yesterday").is_none());
    }

    #[test]
    fn measure_finds_copies_bursts_and_wires() {
        let body = "The ministry said on Tuesday that the new rules would take effect next month after a long review by officials who examined the trade data from several regions and found gaps in reporting that had lasted for years across many sectors of the economy and that had led to complaints from exporters and importers alike, who argued for a simpler system.";
        let meta = |p: &str, links: Vec<&str>| PageMeta { published: p.into(), links: links.into_iter().map(String::from).collect(), full: String::new(), ..Default::default() };
        let m1 = meta("2026-12-15T10:00:00Z", vec!["https://www.gov.uk/rules.pdf", "https://b.example/story"]);
        let m2 = meta("2026-12-15T10:20:00Z", vec![]);
        let m3 = meta("2026-12-15T10:40:00Z", vec![]);
        let reuters = format!("LONDON (Reuters) - {body}");
        let inputs = vec![
            Input { n: 1, url: "https://a.example/x", site_name: "A", lang: "en".into(), text: &reuters, meta: Some(&m1), seen: "" },
            Input { n: 2, url: "https://b.example/story", site_name: "B", lang: "en".into(), text: body, meta: Some(&m2), seen: "" },
            Input { n: 3, url: "https://c.example/y", site_name: "C", lang: "en".into(), text: "A different text with other words entirely, about the ministry's rules.", meta: Some(&m3), seen: "" },
        ];
        let now = parse_time("2026-12-16T00:00:00Z").unwrap();
        let m = measure(&inputs, now);
        assert_eq!(m["language"]["duplicates"][0]["a"], 1);
        assert_eq!(m["language"]["duplicates"][0]["b"], 2);
        assert_eq!(m["temporal"]["first"], 1);
        assert_eq!(m["temporal"]["bursts"][0]["refs"], json!([1, 2, 3]));
        assert_eq!(m["temporal"]["coordination"][0]["kind"], "sameTextFast", "B copies A's text without a credit");
        assert_eq!(m["triangulation"]["wire"][0]["agency"], "Reuters");
        assert_eq!(m["provenance"]["primary"][0]["kind"], "government");
        assert_eq!(m["provenance"]["citations"], json!([{"from": 1, "to": 2}]));
    }

    #[test]
    fn reverse_links_are_encoded() {
        let r = reverse_links("https://x.example/a b.jpg?w=1&h=2");
        assert!(r["tineye"].as_str().unwrap().ends_with("url=https%3A%2F%2Fx.example%2Fa+b.jpg%3Fw%3D1%26h%3D2"));
    }
}
