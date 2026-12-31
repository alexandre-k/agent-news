//! The figures the site writes are ones its sources print.
//!
//! This is faithful quoting, not fact-checking: it never asks whether a figure is true,
//! only whether an article that was read prints it. A source may be wrong, and the analysis
//! then weighs that source (rhetoric.rs). But a number no source printed was made up by the
//! model that wrote the text, so nothing can be weighed behind it, and its sentence goes,
//! as a quote that isn't in its source goes (`rhetoric::verify_quotes`).
//!
//! The comparison is generous, because a wrong "not printed" costs a good sentence: any
//! source counts, not only the one cited; `1,5`, `1.5` and `1.50` are one number; `600 MW`
//! prints `0.6 GW`; `1.2 million` prints `1,200,000`; `15万` prints `150,000`. Small counts
//! (up to twelve), days of a month, the current year and digits inside a name (G20, F-35)
//! are not checked, since sources write those in words or leave them out.

use serde_json::Value;
use std::collections::HashSet;

/// A number in a text: how it can be read, and what its scale word makes of it.
struct Figure {
    values: Vec<f64>,
    scale: f64,
    /// A day, a small count, a source number, part of a name: not a figure to look for.
    plain: bool,
}

/// The digit a character stands for, in the scripts the sources use.
fn digit(c: char) -> Option<u32> {
    c.to_digit(10).or_else(|| [0x0660, 0x06F0, 0x0966, 0xFF10].iter().find_map(|z| (c as u32).checked_sub(*z).filter(|d| *d < 10)))
}

fn is_sep(c: char) -> bool {
    matches!(c, '.' | ',' | '\'' | '’' | '\u{a0}' | '\u{202f}' | '\u{2009}' | '٫' | '٬')
}

/// The ways to read a number's digits: `1,500` is fifteen hundred or one and a half.
fn read(token: &str) -> Vec<f64> {
    let parts: Vec<&str> = token.split(is_sep).collect();
    let seps: Vec<char> = token.chars().filter(|c| is_sep(*c)).collect();
    let num = |s: String| s.parse::<f64>().ok();
    let Some(last) = parts.last().copied() else { return vec![] };
    if seps.is_empty() {
        return num(token.to_string()).into_iter().collect();
    }
    let mut out = vec![];
    let grouped = parts[0].len() <= 3 && parts[1..].iter().all(|p| p.len() == 3 || p.len() == 2 && parts.len() > 2);
    if grouped && seps.iter().all(|c| *c == seps[0]) && last.len() == 3 {
        out.extend(num(parts.concat()));
    }
    if seps.len() == 1 || seps[seps.len() - 1] != seps[0] {
        out.extend(num(format!("{}.{last}", parts[..parts.len() - 1].concat())));
    }
    if out.is_empty() {
        // A date or a version: each part on its own.
        out.extend(parts.iter().filter_map(|p| num(p.to_string())));
    }
    out
}

/// What a word after a number multiplies it by, in the languages of the sources.
fn scale(rest: &str) -> f64 {
    let r = rest.trim_start_matches([' ', '\u{a0}', '\u{202f}', '-']).to_lowercase();
    let is = |words: &[&str]| words.iter().any(|w| r.starts_with(w));
    let word: String = r.chars().take_while(|c| c.is_alphabetic()).collect();
    if is(&["trillion", "billón", "billones", "трлн", "триллион", "兆"]) {
        1e12
    } else if is(&["billion", "milliard", "miliard", "bilh", "млрд", "миллиард"]) || word == "bn" {
        1e9
    } else if is(&["億", "亿", "억"]) {
        1e8
    } else if is(&["crore", "करोड़"]) {
        1e7
    } else if is(&["million", "millón", "milh", "milion", "млн", "миллион", "مليون"]) || word == "m" || word == "mn" {
        1e6
    } else if is(&["lakh", "लाख"]) {
        1e5
    } else if is(&["万", "萬", "만"]) {
        1e4
    } else if is(&["thousand", "tausend", "тыс", "千"]) || word == "k" || word == "mil" || word == "mille" {
        1e3
    } else {
        1.0
    }
}

const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

fn is_month(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase();
    w.len() >= 3 && MONTHS.iter().any(|m| w.starts_with(m)) && w.len() <= 9
}

fn figures(text: &str) -> Vec<Figure> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        if digit(chars[i]).is_none() {
            i += 1;
            continue;
        }
        let start = i;
        let mut token = String::new();
        while i < chars.len() {
            if let Some(d) = digit(chars[i]) {
                token.push(char::from_digit(d, 10).unwrap_or('0'));
            } else if is_sep(chars[i]) && chars.get(i + 1).copied().and_then(digit).is_some() {
                token.push(chars[i]);
            } else {
                break;
            }
            i += 1;
        }
        // "1 500": groups of three set apart by plain spaces.
        let mut spaced = token.clone();
        let mut j = i;
        while token.len() <= 3 && chars.get(j) == Some(&' ') && (1..=3).all(|k| chars.get(j + k).copied().and_then(digit).is_some()) && chars.get(j + 4).copied().and_then(digit).is_none() {
            spaced.extend((1..=3).filter_map(|k| chars.get(j + k).copied().and_then(digit)).filter_map(|d| char::from_digit(d, 10)));
            j += 4;
        }
        if spaced != token && chars.get(j).copied().is_some_and(is_sep) && chars.get(j + 1).copied().and_then(digit).is_some() {
            spaced.push('.');
            j += 1;
            while let Some(d) = chars.get(j).copied().and_then(digit) {
                spaced.extend(char::from_digit(d, 10));
                j += 1;
            }
        }
        let mut values = read(&token);
        if spaced != token {
            values.extend(spaced.parse::<f64>().ok());
        }
        let rest: String = chars[j..].iter().take(14).collect();
        let before: String = chars[..start].iter().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect();
        let prev = before.chars().last();
        // Chinese and Japanese put a number straight after a word: only cased letters make a name.
        let named = prev.is_some_and(|c| c.is_lowercase() || c.is_uppercase())
            || prev == Some('-') && before.chars().rev().nth(1).is_some_and(char::is_alphabetic);
        let cited = prev == Some('[') && rest.starts_with(']');
        let day = values.iter().all(|v| (1.0..=31.0).contains(v) && v.fract() == 0.0)
            && (is_month(before.trim_end().rsplit(' ').next().unwrap_or(""))
                || is_month(rest.trim_start_matches(|c: char| !c.is_alphabetic() || c == ' ').split(|c: char| !c.is_alphabetic()).next().unwrap_or(""))
                || rest.starts_with(['日', '月']));
        let scale = scale(&rest);
        let few = scale == 1.0 && !rest.starts_with('%') && values.iter().all(|v| *v <= 12.0 && v.fract() == 0.0) && !token.contains('.');
        out.push(Figure { values, scale, plain: named || cited || day || few });
        i = i.max(start + 1);
    }
    out
}

/// A value as a key: the same for 4, 4.0 and 4.00.
fn key(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Every figure the sources print.
pub struct Printed {
    keys: HashSet<String>,
    year: i64,
}

impl Printed {
    pub fn new<'a>(texts: impl IntoIterator<Item = &'a str>, year: i64) -> Printed {
        let mut keys = HashSet::new();
        for f in texts.into_iter().flat_map(figures) {
            for v in f.values {
                keys.insert(key(v));
                keys.insert(key(v * f.scale));
            }
        }
        Printed { keys, year }
    }

    fn has(&self, f: &Figure) -> bool {
        f.plain
            || f.values.is_empty()
            || f.values.iter().any(|v| {
                (f.scale == 1.0 && *v == self.year as f64)
                    || self.keys.contains(&key(v * f.scale))
                    || (f.scale != 1.0 && self.keys.contains(&key(*v)))
                    // 0.6 GW and 600 MW, 1.2 tonnes and 1,200 kg.
                    || self.keys.contains(&key(v * 1_000.0))
                    || self.keys.contains(&key(v / 1_000.0))
            })
    }

    /// Whether every figure of a text is printed in a source.
    pub fn covers(&self, text: &str) -> bool {
        figures(text).iter().all(|f| self.has(f))
    }

    /// The text without the sentences that hold a figure no source prints, and how many went.
    pub fn keep(&self, text: &str) -> (String, usize) {
        if self.covers(text) {
            return (text.to_string(), 0);
        }
        let all = sentences(text);
        let kept: Vec<&str> = all.iter().copied().filter(|s| self.covers(s)).collect();
        (kept.concat().trim().to_string(), all.len() - kept.len())
    }
}

/// Short forms that a name or a number follows.
const TITLES: &[&str] = &[
    "Mr", "Mrs", "Ms", "Dr", "St", "Gen", "Gov", "Sen", "Rep", "Lt", "Col", "Capt", "Sgt", "Prof", "No", "vs", "Jan", "Feb", "Aug", "Sep", "Sept", "Oct", "Nov", "Dec",
];

/// A text's sentences, each with the space after it, so that joined they give the text
/// back. An abbreviation ("U.S.", "Gen.") doesn't end one.
pub(crate) fn sentences(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut from = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let ends = match c {
            '。' | '！' | '？' => true,
            '.' | '!' | '?' => {
                let word = text[from..i].rsplit(char::is_whitespace).next().unwrap_or("");
                let short = TITLES.contains(&word) || word.chars().count() == 1 && word.chars().all(char::is_uppercase);
                chars.peek().is_some_and(|(_, n)| n.is_whitespace()) && !(c == '.' && (short || word.contains('.')))
            }
            _ => false,
        };
        if ends {
            let mut end = i + c.len_utf8();
            while let Some((j, n)) = chars.peek().copied().filter(|(_, n)| n.is_whitespace()) {
                end = j + n.len_utf8();
                chars.next();
            }
            out.push(&text[from..end]);
            from = end;
        }
    }
    if from < text.len() {
        out.push(&text[from..]);
    }
    out
}

/// The fields that hold the site's own words. Quotes are the source's, and are left alone.
const OWN_WORDS: &[&str] = &["text", "says", "view", "dek", "crossVerdict", "omits", "angle"];

/// Take out of an analysis every sentence with a figure no source prints; a point left
/// with nothing to say goes. Returns how many sentences went.
pub fn keep_printed(v: &mut Value, printed: &Printed) -> usize {
    let mut gone = 0;
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match x {
                    Value::String(t) if OWN_WORDS.contains(&k.as_str()) => {
                        let (kept, n) = printed.keep(t);
                        if n > 0 {
                            *t = kept;
                            gone += n;
                        }
                    }
                    Value::Object(_) => {
                        let n = keep_printed(x, printed);
                        gone += n;
                        if n > 0 && emptied(x) {
                            *x = Value::Null;
                        }
                    }
                    Value::Array(_) if k != "quotes" && k != "refs" => gone += keep_printed(x, printed),
                    _ => {}
                }
            }
        }
        Value::Array(a) => a.retain_mut(|x| {
            let n = keep_printed(x, printed);
            gone += n;
            n == 0 || !emptied(x)
        }),
        _ => {}
    }
    gone
}

/// A point whose main text is gone.
fn emptied(v: &Value) -> bool {
    ["text", "says", "view", "omits", "angle"].iter().any(|k| v[*k].as_str().is_some_and(str::is_empty))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn printed(texts: &[&str]) -> Printed {
        Printed::new(texts.iter().copied(), 2026)
    }

    #[test]
    fn a_made_up_figure_takes_its_sentence_with_it() {
        let p = printed(&["Ukraine will add 600 MW of wind and about 2 GW of solar in 2026, up from 394 MW and 1.5 GW."]);
        let (t, n) = p.keep("Ukraine is on track for a record year. It will add roughly 2.7 GW of wind. Strikes have damaged an estimated 300 MW. Solar grows to 2 GW from 1.5 GW.");
        assert_eq!((t.as_str(), n), ("Ukraine is on track for a record year. Solar grows to 2 GW from 1.5 GW.", 2));
        assert!(p.covers("It adds 0.6 GW of wind."), "600 MW, in other units");
    }

    #[test]
    fn one_number_in_many_spellings() {
        let p = printed(&["Le prix a atteint 5 594,82 dollars, soit 1,5 % de plus. 12 Mrd", "人口は15万人、予算は3億円", "Убытки 1,2 млрд рублей; 1 500 человек", "Der Preis: 1.234.567 Euro", "سجلت ٤٥ حالة"]);
        for ok in ["$5,594.82", "1.5%", "1.50 percent", "150,000 people", "300 million yen", "1.2 billion rubles", "1,500 people", "1,234,567 euros", "45 cases"] {
            assert!(p.covers(ok), "{ok}");
        }
        for made_up in ["5,595", "2.5%", "160,000 people", "14%"] {
            assert!(!p.covers(made_up), "{made_up}");
        }
    }

    #[test]
    fn what_sources_say_in_words_is_not_looked_for() {
        let p = printed(&["Leaders met on Monday."]);
        for ok in ["The G20 leaders met on December 28, 2026 [3].", "Three of 12 ministers left.", "An F-35 flew over.", "On 28 December they met."] {
            assert!(p.covers(ok), "{ok}");
        }
        assert!(!p.covers("Production starts in 2027.") && !p.covers("Some 40 ministers left."));
    }

    #[test]
    fn abbreviations_do_not_cut_a_sentence() {
        assert_eq!(sentences("The U.S. Army said so. Gen. Lee agreed! Why? Yes"), ["The U.S. Army said so. ", "Gen. Lee agreed! ", "Why? ", "Yes"]);
        assert_eq!(sentences("It held $3.6bn as of Dec. 27, less than before. It sold none."), ["It held $3.6bn as of Dec. 27, less than before. ", "It sold none."]);
        assert_eq!(sentences("金利は4.5%。次は一月。"), ["金利は4.5%。", "次は一月。"]);
    }

    #[test]
    fn points_left_empty_go() {
        let p = printed(&["Gold fell 15 percent."]);
        let mut v = json!({
            "narrative": [{"text": "Gold fell 15 percent. It will rise 20 percent.", "refs": [1], "quotes": [{"ref": 1, "text": "99 bottles"}]}],
            "caseFor": [{"text": "It will rise 20 percent.", "refs": [1]}, {"text": "It fell.", "rebuttal": {"text": "By 77 percent."}}],
            "disputed": [{"text": "How far it fell", "claims": [{"by": "A", "says": "15 percent"}, {"by": "B", "says": "33 percent"}]}]
        });
        assert_eq!(keep_printed(&mut v, &p), 4);
        assert_eq!(v["narrative"][0]["text"], "Gold fell 15 percent.");
        assert_eq!(v["narrative"][0]["quotes"][0]["text"], "99 bottles", "a source's own words are checked elsewhere");
        assert_eq!(v["caseFor"].as_array().unwrap().len(), 1);
        assert!(v["caseFor"][0]["rebuttal"].is_null());
        assert_eq!(v["disputed"][0]["claims"].as_array().unwrap().len(), 1);
    }
}
