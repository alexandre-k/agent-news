//! Whose press to check a story against. The mapping is deterministic so the
//! cross-check never depends on a model's mood: the planner names where the story
//! comes from, this table names its geopolitical rivals, and one or two outlets
//! from non-aligned countries are added as a third view.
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

/// Rival countries first, then non-aligned ones; at most `n`, never the origin.
pub fn rivals(origin: &str, topic: &str, n: usize) -> Vec<String> {
    let o = canon(origin);
    let mut v: Vec<&str> = match o.as_str() {
        "united states" => vec!["china", "iran", "russia", "qatar", "india"],
        "united kingdom" | "canada" | "australia" | "new zealand" => vec!["china", "russia", "iran", "qatar", "india"],
        "china" | "hong kong" => vec!["japan", "taiwan", "united states", "india", "singapore"],
        "taiwan" => vec!["china", "japan", "singapore"],
        "russia" => vec!["ukraine", "united states", "united kingdom", "india", "turkey"],
        "ukraine" => vec!["russia", "poland", "turkey", "india"],
        "japan" => vec!["china", "south korea", "russia", "india"],
        "south korea" => vec!["japan", "china", "russia", "singapore"],
        "north korea" => vec!["south korea", "japan", "china"],
        "israel" => vec!["iran", "turkey", "qatar", "india"],
        "palestine" | "lebanon" | "syria" => vec!["israel", "united states", "qatar", "turkey"],
        "iran" => vec!["israel", "united states", "saudi arabia", "india", "turkey"],
        "saudi arabia" | "united arab emirates" | "bahrain" => vec!["iran", "qatar", "turkey", "india"],
        "qatar" => vec!["saudi arabia", "united arab emirates", "israel", "india"],
        "turkey" => vec!["greece", "israel", "russia", "qatar"],
        "india" => vec!["pakistan", "china", "bangladesh", "united states"],
        "pakistan" => vec!["india", "afghanistan", "china"],
        "brazil" | "argentina" | "mexico" | "venezuela" | "colombia" => vec!["united states", "argentina", "brazil", "china", "spain"],
        "south africa" | "nigeria" | "kenya" | "egypt" | "ethiopia" => vec!["france", "united kingdom", "russia", "china", "qatar"],
        x if EU.contains(&x) => vec!["russia", "china", "turkey", "qatar", "india"],
        _ => vec!["united states", "china", "russia", "qatar", "india"],
    };
    // Tech and crypto: the story's own company and its critics matter more than
    // geography, but outlets from the two big tech blocs still disagree usefully.
    if matches!(topic, "tech" | "crypto") && !WEST.contains(&o.as_str()) && !EU.contains(&o.as_str()) {
        v.insert(0, "united states");
    }
    let mut out: Vec<String> = vec![];
    for c in v {
        let c = c.to_string();
        if c != o && !out.contains(&c) {
            out.push(c);
        }
        if out.len() >= n {
            break;
        }
    }
    out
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
        let us = rivals("USA", "world", 3);
        assert_eq!(&us[..2], &["china", "iran"]);
        assert_eq!(rivals("France", "politics", 1), vec!["russia"]);
        assert_eq!(rivals("PRC", "economy", 1), vec!["japan"]);
        assert!(!rivals("Japan", "world", 5).contains(&"japan".to_string()));
        assert_eq!(rivals("", "crypto", 2), vec!["united states", "china"]);
        assert_eq!(bloc("Iran"), "rival");
        assert_eq!(bloc("Qatar"), "nonaligned");
        assert_eq!(bloc("US"), "west");
    }
}
