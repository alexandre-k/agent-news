//! Deterministic text, domain, timeline, and media forensics for news articles.
//!
//! Zero network calls, zero database, zero LLM.

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// One source as passed to deterministic forensics (`measure`).
pub struct SourceInput<'a> {
    /// 1-based reference index.
    pub n: usize,
    pub url: &'a str,
    pub site_name: &'a str,
    pub lang: &'a str,
    pub text: &'a str,
    pub full: &'a str,
    pub author: &'a str,
    pub published: &'a str,
    pub modified: &'a str,
    pub links: &'a [String],
    pub video: &'a str,
    pub has_meta: bool,
    pub seen: &'a str,
}

impl SourceInput<'_> {
    fn domain(&self) -> String {
        domain(self.url)
    }
    fn body(&self) -> &str {
        if self.full.len() > self.text.len() {
            self.full
        } else {
            self.text
        }
    }
}

fn domain(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_lowercase()))
        .unwrap_or_default()
}

fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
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

/// The agency whose report this page is: its own site, or an article signed by it, in the
/// byline or where the text starts ("KYIV (Reuters)"). Naming an agency further down ("the
/// minister told Reuters") does not make an article the agency's.
pub fn wire_report(domain: &str, text: &str, author: &str) -> Option<&'static str> {
    if let Some(own) = wire_site(domain) {
        return Some(own);
    }
    let start: String = text.chars().take(400).collect();
    let signed = |p: &str| {
        let p = p.trim_matches(['(', ')']).trim_end_matches(['—', ' ']);
        has_word(author, p) || [format!("({p})"), format!("（{p}）"), format!("({p}/"), format!("（{p}")].iter().any(|s| start.contains(s.as_str()))
    };
    WIRES.iter().find(|(_, pats, _)| pats.iter().any(|p| signed(p))).map(|w| w.0)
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

pub struct Groups(Vec<usize>);
impl Groups {
    pub fn new(n: usize) -> Self {
        Groups((0..=n).collect())
    }
    pub fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        self.0[x] = r;
        r
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.0[ra.max(rb)] = ra.min(rb);
        }
    }
}

/// Everything that can be measured from the pages alone.
pub fn measure(inputs: &[SourceInput<'_>], now: i64) -> Value {
    let n = inputs.len();
    // Wording
    let stats: Vec<(usize, Value)> = inputs.iter().map(|s| (s.n, wording(s.body(), s.lang))).collect();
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
        let author = s.author;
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
            let page = if s.has_meta { parse_time(s.published).map(|t| (t, "page")) } else { None };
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
        if !s.has_meta { continue; }
        let mut cited = HashSet::new();
        for l in s.links {
            let ld = registrable(&domain(l));
            if ld.is_empty() || ld == mine {
                continue;
            }
            if let Some(k) = primary_kind(l) {
                let e = primary.entry(l.to_string()).or_insert((k, vec![]));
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
                "author": clip(s.author, 120),
                "primaryLinks": per_primary.get(&s.n).copied().unwrap_or(0),
                "links": s.links.len(),
                "read": s.has_meta,
            })
        })
        .collect();
    let videos: Vec<Value> = inputs
        .iter()
        .filter(|s| s.has_meta && !s.video.is_empty())
        .map(|s| json!({"url": s.video, "ref": s.n}))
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
                let edited = inputs.get(r - 1).filter(|s| s.has_meta).and_then(|s| parse_time(s.modified)).filter(|e| *e > t + 3_600);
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



/// 64-bit difference hash of a picture, for "the same photo" across outlets.
pub fn dhash(bytes: &[u8]) -> Option<(u64, u32, u32)> {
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

pub fn exif_fields(bytes: &[u8]) -> Value {
    let Ok(ex) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(bytes)) else {
        return Value::Null;
    };
    let get = |t: exif::Tag| ex.get_field(t, exif::In::PRIMARY).map(|f| f.display_value().with_unit(&ex).to_string().trim_matches('"').trim().to_string()).filter(|s| !s.is_empty());
    let camera = [get(exif::Tag::Make), get(exif::Tag::Model)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    json!({
        "taken": get(exif::Tag::DateTimeOriginal).or_else(|| get(exif::Tag::DateTime)),
        "camera": if camera.is_empty() { Value::Null } else { json!(clip(&camera, 80)) },
        "software": get(exif::Tag::Software).map(|s| clip(&s, 80)),
        "artist": get(exif::Tag::Artist).map(|s| clip(&s, 80)),
        "copyright": get(exif::Tag::Copyright).map(|s| clip(&s, 80)),
        "gps": ex.get_field(exif::Tag::GPSLatitude, exif::In::PRIMARY).is_some(),
    })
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

/// Lower case, letters and digits only, single spaces: for matching quotes.
pub fn norm(t: &str) -> String {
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
