//! Where the arguments of a story leave a reader: both cases added up the Bayesian way.
//!
//! A reader starts from their own belief in a yes to the story's question. Each argument moves
//! the odds by steps, and a step doubles or halves them:
//!
//! - two steps for an argument with weight `high`, one for `prior`, none for `null`
//!   (rhetoric.rs);
//! - half of that when the reply to it is at least as strong;
//! - none when another argument of the same side already rests on the same source (voices.rs),
//!   or when only a headline was read.
//!
//! What has the weight `prior` counts only as much as one trusts who says it. So there is no
//! single result but three: for a reader who trusts the sources of both sides, only those of the
//! case for, or only those of the case against. How far they lie apart says how much is
//! evidence, and how much is trust.
//!
//! Nothing here is asked of a model, and nothing says whether the answer is yes.

use crate::editorial::pipeline::real_text;
use crate::editorial::voices;
use serde_json::{Value, json};
use std::collections::HashSet;

/// Steps for a weight, or None when there is none.
fn steps(point: &Value) -> Option<f64> {
    match point["weight"].as_str()? {
        "high" => Some(2.0),
        "prior" => Some(1.0),
        _ => Some(0.0),
    }
}

fn nums(point: &Value) -> Vec<usize> {
    point["refs"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| n as usize).collect()
}

fn says(point: &Value) -> bool {
    point["text"].as_str().is_some_and(real_text)
}

/// The arguments of one side, each with the steps it moves the odds toward that side for a
/// reader who trusts both sides, only this one, or only the other one.
fn side(data: &Value, key: &str, all: &std::collections::HashMap<usize, usize>) -> Vec<(usize, [f64; 3], Vec<&'static str>)> {
    let mut args: Vec<(usize, &Value, f64)> =
        data[key].as_array().into_iter().flatten().enumerate().filter(|(_, a)| says(a)).filter_map(|(i, a)| Some((i, a, steps(a)?))).collect();
    // The strongest argument of a source is the one that counts.
    args.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut heard: HashSet<usize> = HashSet::new();
    let mut out = vec![];
    for (i, a, full) in args {
        let who: HashSet<usize> = nums(a).iter().filter_map(|n| all.get(n).copied()).collect();
        let reply = if says(&a["rebuttal"]) { steps(&a["rebuttal"]).unwrap_or(0.0) } else { 0.0 };
        let (moves, why) = if full == 0.0 {
            ([0.0; 3], vec!["bare"])
        } else if who.is_empty() {
            ([0.0; 3], vec!["headline"])
        } else if who.is_subset(&heard) {
            ([0.0; 3], vec!["same"])
        } else {
            let half = |yes: bool| if yes { full / 2.0 } else { full };
            let backed = full > 1.0;
            let answered = reply >= full;
            // Who trusts this side alone minds only a reply that needs no trust.
            let mine = half(answered && reply > 1.0);
            let theirs = if backed { half(answered) } else { 0.0 };
            let mut why = vec![if backed { "backed" } else { "trust" }];
            if answered {
                why.push("answered");
            }
            ([half(answered), mine, theirs], why)
        };
        heard.extend(who);
        out.push((i, moves, why));
    }
    out.sort_by_key(|x| x.0);
    out
}

/// The scale of a story, or None when it has no question, or arguments for one side only.
/// `steps` lists each argument; `both`, `caseFor` and `caseAgainst` are the sums for the three
/// readers, above zero toward a yes.
pub fn of(data: &Value) -> Option<Value> {
    if !data["question"].as_str().is_some_and(real_text) {
        return None;
    }
    let refs = data["refs"].as_array().map_or(&[][..], Vec::as_slice);
    let every: Vec<usize> = (1..=refs.len()).filter(|n| refs[n - 1]["type"] != "reference").collect();
    let all = voices::voices(&every, refs);
    let (yes, no) = (side(data, "caseFor", &all), side(data, "caseAgainst", &all));
    if yes.is_empty() || no.is_empty() {
        return None;
    }
    let mut sums = [0.0; 3];
    let mut list = vec![];
    // [both, only this side, only the other]: in the order both, caseFor, caseAgainst.
    for (i, m, why) in &yes {
        (0..3).for_each(|k| sums[k] += m[k]);
        list.push(json!({"anchor": format!("caseFor.{i}"), "toward": "yes", "both": m[0], "caseFor": m[1], "caseAgainst": m[2], "why": why}));
    }
    for (i, m, why) in &no {
        let m = [m[0], m[2], m[1]];
        (0..3).for_each(|k| sums[k] -= m[k]);
        list.push(json!({"anchor": format!("caseAgainst.{i}"), "toward": "no", "both": m[0], "caseFor": m[1], "caseAgainst": m[2], "why": why}));
    }
    Some(json!({"steps": list, "both": sums[0], "caseFor": sums[1], "caseAgainst": sums[2]}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg(refs: &[u64], weight: &str, reply: Option<&str>) -> Value {
        let mut a = json!({"text": "A reason that someone gives.", "refs": refs, "weight": weight});
        if let Some(w) = reply {
            a["rebuttal"] = json!({"text": "What the others answer.", "refs": [1], "weight": w});
        }
        a
    }

    fn refs() -> Value {
        json!([
            {"site": "a.com", "title": "Cuban insiders leaked weapons intelligence"},
            {"site": "b.com", "title": "The president calls the claim ridiculous"},
            {"site": "c.com", "title": "Pope wants sincere talks after airstrikes", "agency": "Reuters"},
            {"site": "d.com", "title": "Vatican urges dialogue between both sides", "agency": "Reuters"},
            {"site": "e.com", "title": "Congress is told about the strike", "read": false},
            {"site": "en.wikipedia.org", "title": "2026 attack", "type": "reference"}
        ])
    }

    #[test]
    fn each_source_moves_a_side_once_and_a_reply_halves_it() {
        let v = of(&json!({
            "question": "Were the strikes justified?", "refs": refs(),
            "caseFor": [arg(&[1], "prior", Some("prior")), arg(&[1], "prior", None), arg(&[5], "prior", None), "by"],
            "caseAgainst": [arg(&[1, 2], "high", Some("prior")), arg(&[3], "prior", None), arg(&[4], "prior", Some("null")), arg(&[], "null", None)]
        }))
        .unwrap();
        let got: Vec<(&str, f64, f64, f64)> = v["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["anchor"].as_str().unwrap(), s["both"].as_f64().unwrap(), s["caseFor"].as_f64().unwrap(), s["caseAgainst"].as_f64().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("caseFor.0", 0.5, 1.0, 0.0),
                ("caseFor.1", 0.0, 0.0, 0.0),
                ("caseFor.2", 0.0, 0.0, 0.0),
                ("caseAgainst.0", 2.0, 2.0, 2.0),
                ("caseAgainst.1", 1.0, 0.0, 1.0),
                ("caseAgainst.2", 0.0, 0.0, 0.0),
                ("caseAgainst.3", 0.0, 0.0, 0.0)
            ]
        );
        assert_eq!((v["both"].as_f64(), v["caseFor"].as_f64(), v["caseAgainst"].as_f64()), (Some(-2.5), Some(-1.0), Some(-3.0)));
        let why: Vec<&str> = v["steps"].as_array().unwrap().iter().map(|s| s["why"][0].as_str().unwrap()).collect();
        assert_eq!(why, ["trust", "same", "headline", "backed", "trust", "same", "bare"], "two papers with one agency's report are one source");
        assert_eq!(v["steps"][0]["why"][1], "answered");
    }

    #[test]
    fn both_sides_are_treated_alike() {
        let (a, b) = (arg(&[1], "prior", None), arg(&[2], "high", Some("high")));
        let one = of(&json!({"question": "Will it hold?", "refs": refs(), "caseFor": [a.clone()], "caseAgainst": [b.clone()]})).unwrap();
        let two = of(&json!({"question": "Will it hold?", "refs": refs(), "caseFor": [b], "caseAgainst": [a]})).unwrap();
        let n = |v: &Value, k: &str| v[k].as_f64().unwrap();
        assert_eq!((n(&one, "both"), n(&one, "caseFor"), n(&one, "caseAgainst")), (0.0, 0.0, -1.0));
        assert_eq!((n(&two, "both"), n(&two, "caseFor"), n(&two, "caseAgainst")), (0.0, 1.0, 0.0));
    }

    #[test]
    fn one_side_alone_has_no_scale() {
        let a = arg(&[1], "prior", None);
        assert!(of(&json!({"question": "Will it hold?", "refs": refs(), "caseFor": [a.clone()], "caseAgainst": []})).is_none());
        assert!(of(&json!({"question": null, "refs": refs(), "caseFor": [a.clone()], "caseAgainst": [a.clone()]})).is_none());
        // A story from before the weights.
        assert!(of(&json!({"question": "Will it hold?", "refs": refs(), "caseFor": [{"text": "Yes, they say."}], "caseAgainst": [{"text": "No, they say."}]})).is_none());
    }
}
