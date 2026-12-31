//! The editor's reading of an essay before it is printed.
//!
//! The site's models vary a lot from one answer to the next, so the program measures what an
//! essay lacks (it is much shorter than its articles allow, its headings are labels, it says
//! one point twice, it ends on a stock phrase, it copies an article's sentences, it leaves
//! out a first-hand source that was read) and sends it back once, with the list. The better
//! of the two is printed. A sentence that is still a source's own then stands in quotation
//! marks. Nothing here says whether a claim is true: it is about the writing, and what the
//! text rests on.

use crate::editorial::figures::sentences;
use serde_json::{Value, json};
use std::collections::HashSet;

/// An article the essay is written from, in the order of its number.
pub struct Article {
    pub site: String,
    /// Its headline and what was read of it.
    pub text: String,
    pub read: bool,
    /// A company's, a ministry's, a court's or a laboratory's own words.
    pub first_hand: bool,
}

/// An essay shorter than this explains little, when the articles hold twice as much.
const MIN_WORDS: usize = 600;

/// This many words in a row that stand in an article are the article's, not the essay's.
/// The writer is told twelve at most.
const COPIED: usize = 13;

/// Phrases that close or fill a text without saying anything.
const STOCK: &[&str] = &[
    "time will tell", "remains to be seen", "weeks will reveal", "weeks will show", "days will reveal", "days will show", "months will reveal", "months will show",
    "the world is watching", "world watches", "raises important questions", "raises serious questions", "delicate balance", "complex web", "a stark reminder",
    "sent shockwaves", "marks a significant", "marks a pivotal", "at a crossroads", "only the future",
];

/// Words that say nothing about a sentence's subject.
const COMMON: &[&str] = &[
    "that", "this", "with", "from", "have", "would", "which", "their", "they", "been", "were", "about", "because", "could", "than", "then", "there", "these", "those",
    "when", "what", "where", "while", "will", "more", "most", "only", "other", "also", "into", "over", "some", "such", "said", "says", "does", "even", "whether",
];

const CALENDAR: &[&str] = &[
    "January", "February", "March", "April", "June", "July", "August", "September", "October", "November", "December", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday",
    "Saturday", "Sunday",
];

/// The paragraphs that hold text, with their place in the essay (from 1).
fn paragraphs(report: &Value) -> Vec<(usize, &str, &Value)> {
    let all = report["narrative"].as_array().into_iter().flatten().enumerate();
    all.filter_map(|(i, p)| p["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| (i + 1, t, p))).collect()
}

/// Whether an answer holds at least `least` paragraphs of text.
pub fn written(report: &Value, least: usize) -> bool {
    paragraphs(report).iter().filter(|(_, t, _)| super::pipeline::real_text(t) && !super::pipeline::weigh::is_placeholder(t)).count() >= least
}

/// Words, counting two characters for one in a script that writes without spaces.
fn words(text: &str) -> usize {
    let unspaced = |c: &char| matches!(*c as u32, 0x3040..=0x30FF | 0x3400..=0x9FFF);
    text.split_whitespace().filter(|w| !w.chars().any(|c| unspaced(&c))).count() + text.chars().filter(unspaced).count() / 2
}

fn length(report: &Value) -> usize {
    paragraphs(report).iter().map(|(_, t, _)| words(t)).sum()
}

fn refs(p: &Value) -> Vec<usize> {
    p["refs"].as_array().into_iter().flatten().filter_map(|r| r.as_u64()).map(|r| r as usize).collect()
}

/// The words a sentence is about.
fn subject(sentence: &str) -> HashSet<String> {
    let words = sentence.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4).map(str::to_lowercase);
    words.filter(|w| !COMMON.contains(&w.as_str())).collect()
}

/// Sentences that say again, in nearly the same words, what an earlier paragraph said.
fn repeated(paras: &[(usize, &str, &Value)]) -> Vec<(usize, usize, String)> {
    let mut before: Vec<(usize, HashSet<String>)> = vec![];
    let mut out = vec![];
    for (n, text, _) in paras {
        let here: Vec<(&str, HashSet<String>)> = sentences(text).into_iter().map(|s| (s.trim(), subject(s))).filter(|(_, w)| w.len() >= 6).collect();
        for (s, w) in &here {
            let same = before.iter().find(|(_, b)| w.intersection(b).count() * 10 >= w.len().min(b.len()) * 6);
            if let Some((m, _)) = same {
                out.push((*n, *m, crate::util::clip(s, 160)));
            }
        }
        before.extend(here.into_iter().map(|(_, w)| (*n, w)));
    }
    out
}

/// A text's words as they are compared between an essay and an article: "$13.6" is one.
fn tokens(text: &str) -> Vec<String> {
    text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// A text without what it quotes.
fn unquoted(text: &str) -> String {
    let mut inside = false;
    text.chars()
        .filter(|c| match c {
            '“' => {
                inside = true;
                false
            }
            '”' => {
                inside = false;
                false
            }
            '"' => {
                inside = !inside;
                false
            }
            _ => !inside,
        })
        .collect()
}

/// Every run of `COPIED` words in an article.
fn runs(text: &str) -> HashSet<String> {
    tokens(text).windows(COPIED).map(|w| w.join(" ")).collect()
}

/// The longest passage a paragraph copies from an article that was read, outside quotation
/// marks: the number of that article, and the words.
fn copied(text: &str, runs: &[HashSet<String>]) -> Option<(usize, String)> {
    let words = tokens(&unquoted(text));
    let mut longest: Option<(usize, usize, usize)> = None;
    for (k, held) in runs.iter().enumerate().filter(|(_, r)| !r.is_empty()) {
        let mut from = None;
        for (i, w) in words.windows(COPIED).enumerate() {
            if !held.contains(&w.join(" ")) {
                from = None;
                continue;
            }
            let start = *from.get_or_insert(i);
            let long = i + COPIED - start;
            if longest.is_none_or(|(_, _, l)| long > l) {
                longest = Some((k + 1, start, long));
            }
        }
    }
    longest.map(|(k, start, long)| (k, words[start..start + long].join(" ")))
}

fn runs_of(articles: &[Article]) -> Vec<HashSet<String>> {
    articles.iter().map(|a| if a.read { runs(&a.text) } else { HashSet::new() }).collect()
}

/// Puts in quotation marks each sentence that stands whole in an article the paragraph
/// lists: the writer was asked for its own words and gave the article's. Returns how many.
pub fn mark_copied(report: &mut Value, articles: &[Article]) -> usize {
    let held: Vec<String> = articles.iter().map(|a| if a.read { format!(" {} ", tokens(&a.text).join(" ")) } else { String::new() }).collect();
    let mut marked = 0;
    for p in report.get_mut("narrative").and_then(Value::as_array_mut).into_iter().flatten() {
        let cited = refs(p);
        let Some(text) = p["text"].as_str().map(str::to_string) else { continue };
        let mut out = String::new();
        let mut open = false;
        for s in sentences(&text) {
            let words = tokens(s);
            let theirs = words.len() >= COPIED && !s.contains(['"', '“', '”']) && {
                let words = format!(" {} ", words.join(" "));
                cited.iter().any(|k| held.get(k.wrapping_sub(1)).is_some_and(|h| h.contains(&words)))
            };
            if theirs != open {
                // Two copied sentences in a row are one quotation.
                match theirs {
                    true => out.push('“'),
                    false => {
                        let end = out.trim_end().len();
                        out.insert(end, '”');
                    }
                }
                open = theirs;
            }
            marked += usize::from(theirs);
            out.push_str(s);
        }
        if open {
            let end = out.trim_end().len();
            out.insert(end, '”');
        }
        if out != text {
            p["text"] = json!(out);
        }
    }
    marked
}

/// The names in a text: words with a capital that do not open a sentence.
fn names(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    for s in sentences(text) {
        for w in s.split_whitespace().skip(1) {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            let w = w.strip_suffix("'s").or_else(|| w.strip_suffix("’s")).unwrap_or(w);
            if w.chars().count() >= 4 && w.starts_with(char::is_uppercase) && w.chars().all(char::is_alphabetic) && !CALENDAR.contains(&w) && !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out
}

/// What an essay lacks, each as a note to the one who wrote it. `lang` is the essay's.
pub fn faults(report: &Value, articles: &[Article], lang: &str) -> Vec<String> {
    let paras = paragraphs(report);
    let mut out = vec![];

    let (long, held) = (length(report), articles.iter().filter(|a| a.read).map(|a| words(&a.text)).sum::<usize>());
    if long < MIN_WORDS && held >= 2 * MIN_WORDS {
        out.push(format!("It has {long} words, and the articles hold about {held}. Explain more: the causes, the interests, how it works, what each side's case rests on. No filler."));
    }

    let headings: Vec<&str> = report["narrative"].as_array().into_iter().flatten().filter_map(|p| p["heading"].as_str()).map(str::trim).filter(|h| !h.is_empty()).collect();
    let labels: Vec<&str> = headings.iter().copied().filter(|h| h.is_ascii() && h.split_whitespace().count() <= 3).collect();
    if headings.len() >= 3 && labels.len() * 2 > headings.len() {
        out.push(format!("Its headings are labels ({}). A heading says what its section says, in five to nine words, or is left out.", labels.join("; ")));
    }

    for (n, m, s) in repeated(&paras).into_iter().take(4) {
        out.push(format!("Paragraph {n} says again what paragraph {m} said: \"{s}\". Say each point once, where it does the most work, and use the room for something new."));
    }

    for (n, text, _) in &paras {
        let low = text.to_lowercase();
        if let Some(p) = STOCK.iter().find(|p| low.contains(*p)) {
            out.push(format!("Paragraph {n} fills space (\"{p}\"). Name the vote, the date, the figure or the decision to watch, and what each outcome would mean."));
        }
    }

    let runs = runs_of(articles);
    for (n, text, _) in &paras {
        if let Some((k, words)) = copied(text, &runs) {
            out.push(format!("Paragraph {n} copies [{k}] word for word: \"{}\". Say it in your own words and say what it means, or leave it to \"quotes\".", crate::util::clip(&words, 160)));
        }
    }

    let used: HashSet<usize> = paras.iter().flat_map(|(_, _, p)| refs(p)).collect();
    let mut unused_first_hand = false;
    for (i, a) in articles.iter().enumerate().filter(|(i, a)| a.read && a.first_hand && !used.contains(&(i + 1))) {
        unused_first_hand = true;
        out.push(format!("Source [{}] ({}) is first-hand, was read, and is never used. Start from what it says itself, then from what others say of it.", i + 1, a.site));
    }
    let read: Vec<usize> = articles.iter().enumerate().filter(|(_, a)| a.read).map(|(i, _)| i + 1).collect();
    let rests = read.iter().filter(|n| used.contains(*n)).count();
    if rests < read.len().min(3) && !unused_first_hand {
        out.push(format!("It rests on {rests} of the {} articles that were read. Use what the others add or see differently.", read.len()));
    }

    // German writes every noun with a capital: names cannot be told apart there.
    if lang != "de" {
        for (n, text, p) in &paras {
            let cited = refs(p);
            let holds = |k: usize, name: &str| articles.get(k.wrapping_sub(1)).is_some_and(|a| a.text.contains(name));
            let missing: Vec<&str> = names(text).into_iter().filter(|w| !cited.iter().any(|k| holds(*k, w))).filter(|w| read.iter().any(|k| holds(*k, w))).collect();
            if !cited.is_empty() && missing.len() >= 2 {
                let there: Vec<String> = read.iter().filter(|k| missing.iter().any(|w| holds(**k, w))).map(|k| format!("[{k}]")).collect();
                out.push(format!("Paragraph {n} speaks of {}, which the sources it lists do not mention. {} do. List what it rests on.", missing.join(", "), there.join(" ")));
            }
        }
    }
    out
}

/// What the writer is asked the second time: the draft, and what to change in it.
pub fn send_back(draft: &Value, faults: &[String]) -> String {
    format!(
        "\n\nYour draft:\n{}\n\nThe editor read it and sends it back:\n- {}\n\nWrite the whole essay again with these changes, in the same JSON shape. \
Keep what already works. Add nothing that the sources do not hold: where they hold no more, explain better what is there.",
        json!({"narrative": draft["narrative"]}),
        faults.join("\n- ")
    )
}

/// Whether the second version is the one to print: fewer faults, and not got by cutting.
pub fn better(draft: &Value, second: &Value, articles: &[Article], lang: &str) -> bool {
    faults(second, articles, lang).len() < faults(draft, articles, lang).len() && length(second) * 10 >= length(draft) * 8
}

/// Each passage of a source is quoted once: a quote that was shown already, whole or in
/// part, goes. Returns how many went.
pub fn drop_repeated_quotes(report: &mut Value) -> usize {
    let mut shown: Vec<(u64, String)> = vec![];
    let mut dropped = 0;
    for p in report.get_mut("narrative").and_then(Value::as_array_mut).into_iter().flatten() {
        let Some(quotes) = p.get_mut("quotes").and_then(Value::as_array_mut) else { continue };
        quotes.retain(|q| {
            let text = q["text"].as_str().unwrap_or("").to_lowercase();
            let key = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
            let from = q["ref"].as_u64().unwrap_or(0);
            let again = !key.is_empty() && shown.iter().any(|(r, s)| *r == from && (s.contains(&key) || key.contains(s.as_str())));
            if again {
                dropped += 1;
            } else if !key.is_empty() {
                shown.push((from, key));
            }
            !again
        });
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn article(site: &str, text: &str, first_hand: bool) -> Article {
        Article { site: site.into(), text: text.into(), read: true, first_hand }
    }

    fn para(heading: &str, text: &str, refs: &[u64]) -> Value {
        json!({"heading": heading, "text": text, "refs": refs, "quotes": []})
    }

    /// The Cuba story of 31 December: short, headed by labels, closed by a stock phrase, and
    /// with a section on Congress that cites an article about something else.
    #[test]
    fn a_shallow_essay_is_sent_back() {
        let articles = [
            article("a.example", &format!("Cuba strike {}", "word ".repeat(700)), false),
            article("b.example", &format!("Congress votes. Rand Paul objects. {}", "word ".repeat(700)), false),
            article("c.example", "Cuba and the harbour", false),
        ];
        let essay = json!({"narrative": [
            para("", "American aircraft struck a radar station near Havana before dawn.", &[1]),
            para("The Strike", "Planes flew from Florida.", &[1]),
            para("Global Voices", "Members of Congress split, and Rand Paul objected.", &[3]),
            para("Looking Ahead", "The next weeks will reveal the outcome.", &[1]),
        ]});
        let f = faults(&essay, &articles, "en");
        let has = |t: &str| f.iter().any(|x| x.contains(t));
        assert!(has("words, and the articles hold"), "{f:?}");
        assert!(has("headings are labels (The Strike; Global Voices; Looking Ahead)"), "{f:?}");
        assert!(has("Paragraph 4 fills space"), "{f:?}");
        assert!(has("Paragraph 3 speaks of Congress, Rand, Paul") && has("[2] do."), "{f:?}");
        assert!(has("rests on 2 of the 3"), "{f:?}");
        assert!(send_back(&essay, &f).contains("Global Voices"));
    }

    #[test]
    fn a_point_said_twice_and_a_source_left_out() {
        let articles = [article("blog.google", "The model weights", true), article("b.example", "Google said the code was copied", false)];
        let essay = json!({"narrative": [
            para("", "Google has not said whether the trained weights of the model were copied by the attackers.", &[2]),
            para("", "Source code explains how a program was built.", &[2]),
            para("", "Google has still not said whether attackers copied the trained weights of its model.", &[2]),
        ]});
        let f = faults(&essay, &articles, "en");
        assert!(f.iter().any(|x| x.contains("Paragraph 3 says again what paragraph 1 said")), "{f:?}");
        assert!(f.iter().any(|x| x.contains("Source [1] (blog.google) is first-hand")), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("words, and the articles hold")), "short articles make a short essay: {f:?}");
    }

    #[test]
    fn a_good_essay_is_printed_as_it_is() {
        let articles = [article("a.example", "Rates rose", false), article("b.example", "Banks lent less", false), article("c.example", "Homes sold slowly", false)];
        let essay = json!({"narrative": [
            para("", "Rates rose for the third time this year.", &[1]),
            para("Higher rates mattered more than the war", "Banks lent less because deposits cost them more.", &[2]),
            para("Sellers waited, and then they could not", "Homes sold slowly in the towns where wages fell.", &[3]),
        ]});
        assert!(faults(&essay, &articles, "en").is_empty());
        // The second version is printed only when it is better, and not by leaving things out.
        let weak = json!({"narrative": [para("", "Rates rose for the third time this year, and only time will tell what follows.", &[1, 2, 3])]});
        assert!(better(&weak, &essay, &articles, "en") && !better(&essay, &weak, &articles, "en"));
        assert!(!better(&weak, &json!({"narrative": [para("", "Rates rose.", &[1, 2, 3])]}), &articles, "en"));
    }

    /// The Strategy story of 31 December gave whole sentences of its source as its own.
    #[test]
    fn an_article_s_sentences_are_not_the_essay_s() {
        let theirs = "Strategy drew $13.6 million from its USD reserve to pay preferred dividends during the week.";
        let next = "The reserve stood at $3.64 billion as of Dec. 27, down from $3.66 billion a week before that date.";
        let articles = [article("a.example", &format!("Bitcoin fell. {theirs} {next} Nothing else moved."), false), article("b.example", "Critics object.", false)];
        let essay = |text: &str| json!({"narrative": [para("", text, &[1, 2])]});
        let copy = essay(&format!("Paying its shareholders costs money. {theirs} {next} That leaves room for years."));
        let f = faults(&copy, &articles, "en");
        assert!(f.iter().any(|x| x.contains("Paragraph 1 copies [1] word for word: \"strategy drew 13.6 million")), "{f:?}");
        let own = essay("Dividends on the preferred shares cost $13.6 million that week, paid out of a dollar reserve of $3.64 billion.");
        assert!(faults(&own, &articles, "en").is_empty());
        assert!(faults(&essay(&format!("It said: “{theirs}” Critics object.")), &articles, "en").is_empty(), "a quotation is no copy");

        let mut r = copy.clone();
        assert_eq!(mark_copied(&mut r, &articles), 2);
        assert_eq!(r["narrative"][0]["text"], format!("Paying its shareholders costs money. “{theirs} {next}” That leaves room for years."));
        assert_eq!(mark_copied(&mut r, &articles), 0, "once is enough");
        let mut r = own.clone();
        assert_eq!(mark_copied(&mut r, &articles), 0);
        assert_eq!(r, own);
        assert_eq!(mark_copied(&mut Value::Null, &articles), 0);
    }

    #[test]
    fn a_passage_is_quoted_once() {
        let mut r = json!({"narrative": [
            {"text": "a", "quotes": [{"ref": 1, "text": "We will not wait for them to strike first."}]},
            {"text": "b", "quotes": [{"ref": 1, "text": "will not wait for them to strike"}, {"ref": 2, "text": "Talks failed on Monday."}]},
        ]});
        assert_eq!(drop_repeated_quotes(&mut r), 1);
        assert_eq!(r["narrative"][1]["quotes"].as_array().unwrap().len(), 1);
        assert_eq!(drop_repeated_quotes(&mut Value::Null), 0);
    }

    #[test]
    fn an_answer_without_paragraphs_is_no_essay() {
        assert!(!written(&json!({"narrative": []}), 1) && !written(&Value::Null, 1));
        assert!(!written(&json!({"narrative": [{"text": "one paragraph"}, {"text": "..."}]}), 1));
        assert!(written(&json!({"narrative": [{"text": "Rates rose."}]}), 1));
    }

    #[test]
    fn words_in_scripts_without_spaces() {
        assert_eq!(words("four words are here"), 4);
        assert_eq!(words("日本銀行は金利"), 3);
    }
}
