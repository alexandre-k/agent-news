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

use crate::storage::Db;
use crate::crawl::search::PageMeta;
use crate::util;
use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};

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
        crate::crawl::search::domain(self.url)
    }
    fn body(&self) -> &str {
        match self.meta {
            Some(m) if m.full.len() > self.text.len() => &m.full,
            _ => self.text,
        }
    }
}


pub use news_forensics::{
    Groups, dhash, exif_fields, norm, parse_time, registrable, reverse_links, verify_quote,
};

pub fn measure(inputs: &[Input<'_>], now: i64) -> Value {
    let mapped: Vec<news_forensics::SourceInput<'_>> = inputs.iter().map(|s| news_forensics::SourceInput {
        n: s.n,
        url: s.url,
        site_name: s.site_name,
        lang: &s.lang,
        text: s.text,
        full: s.meta.map(|m| m.full.as_str()).unwrap_or(""),
        author: s.meta.map(|m| m.author.as_str()).unwrap_or(""),
        published: s.meta.map(|m| m.published.as_str()).unwrap_or(""),
        modified: s.meta.map(|m| m.modified.as_str()).unwrap_or(""),
        links: s.meta.map(|m| m.links.as_slice()).unwrap_or(&[]),
        video: s.meta.map(|m| m.video.as_str()).unwrap_or(""),
        has_meta: s.meta.is_some(),
        seen: s.seen,
    }).collect();
    news_forensics::measure(&mapped, now)
}

// ── step 2: enrich (network, cached) ───────────────────────────────────────────

const DAY: i64 = 86_400;

async fn cached<F, Fut>(db: &Db, key: &str, ttl: i64, f: F) -> Option<Value>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Option<Value>>,
{
    let now = crate::now();
    if let Ok(Some((v, at))) = db.kv_get(key).await
        && now - at < ttl
    {
        return Some(v).filter(|v| !v.is_null());
    }
    let v = f().await;
    // Misses are remembered for a day, so a registry without RDAP is not asked again and again.
    let _ = db.kv_set(key, v.as_ref().unwrap_or(&Value::Null), if v.is_some() { now } else { now - ttl + DAY }).await;
    v
}

async fn get_json(http: &reqwest::Client, service: &str, url: &str, query: &[(&str, &str)]) -> Option<Value> {
    let rb = http.get(url).query(query).header("accept", "application/json, application/rdap+json");
    let r = crate::qlog::send(service, "", rb).await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

/// Registration date and registrar from RDAP.
async fn rdap(db: &Db, http: &reqwest::Client, domain: &str) -> Option<Value> {
    cached(db, &format!("sig:rdap:{domain}"), 30 * DAY, || async {
        let v = get_json(http, "rdap", &format!("https://rdap.org/domain/{domain}"), &[]).await?;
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
async fn wikidata_outlet(db: &Db, http: &reqwest::Client, name: &str, domain: &str) -> Option<Value> {
    let reg = registrable(domain);
    cached(db, &format!("sig:wdo:{reg}"), 30 * DAY, || async {
        let mut ids: Vec<String> = vec![];
        for term in [name, reg.split('.').next().unwrap_or("")].into_iter().filter(|t| t.chars().count() >= 2) {
            let s = get_json(http, "wikidata", "https://www.wikidata.org/w/api.php",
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
        let e = get_json(http, "wikidata", "https://www.wikidata.org/w/api.php",
            &[("action", "wbgetentities"), ("ids", &joined), ("props", "claims|descriptions|labels|sitelinks"), ("languages", "en"), ("sitefilter", "enwiki"), ("format", "json")]).await?;
        let ent = ids.iter().filter_map(|id| e["entities"].get(id)).find(|x| {
            x["claims"]["P856"].as_array().into_iter().flatten().any(|c| {
                c["mainsnak"]["datavalue"]["value"].as_str().is_some_and(|u| registrable(&crate::crawl::search::domain(u)) == reg)
            })
        })?;
        let c = &ent["claims"];
        let mut need: Vec<String> = vec![];
        let (country, owners, kinds) = (wd_ids(if c["P17"].is_array() { &c["P17"] } else { &c["P495"] }), wd_ids(if c["P127"].is_array() { &c["P127"] } else { &c["P749"] }), wd_ids(&c["P31"]));
        need.extend(country.iter().chain(&owners).chain(&kinds).cloned());
        let labels = if need.is_empty() {
            Value::Null
        } else {
            get_json(http, "wikidata", "https://www.wikidata.org/w/api.php",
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
async fn wikidata_entity(db: &Db, http: &reqwest::Client, name: &str) -> Option<Value> {
    let key = format!("sig:wde:{}", util::hash(&name.to_lowercase()));
    cached(db, &key, 30 * DAY, || async {
        let s = get_json(http, "wikidata", "https://www.wikidata.org/w/api.php",
            &[("action", "wbsearchentities"), ("search", name), ("language", "en"), ("uselang", "en"), ("limit", "1"), ("format", "json")]).await?;
        let x = s["search"].get(0)?;
        let id = x["id"].as_str()?;
        Some(json!({"id": id, "label": x["label"], "description": x["description"], "url": format!("https://www.wikidata.org/wiki/{id}")}))
    })
    .await
}


async fn fetch_image(http: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let u = crate::crawl::search::public_url(url).ok()?;
    let mut r = crate::qlog::send("image", "", http.get(u).header("accept", "image/avif,image/webp,image/jpeg,image/png,image/*;q=0.8")).await.ok()?;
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


pub struct SignalsDeps<'a> {
    pub db: &'a Db,
    pub http: &'a reqwest::Client,
}

/// Domain records, the outlets in Wikidata, and the lead photos.
pub async fn enrich(deps: &SignalsDeps<'_>, inputs: &[Input<'_>], m: &mut Value) {
    let (db, http) = (deps.db, deps.http);
    let outlets: Vec<(usize, String, String)> = inputs.iter().map(|s| (s.n, registrable(&s.domain()), s.site_name.to_string())).collect();
    let mut uniq: Vec<String> = outlets.iter().map(|o| o.1.clone()).filter(|d| !d.is_empty()).collect();
    uniq.dedup();
    let uniq: Vec<String> = uniq.into_iter().collect::<HashSet<_>>().into_iter().take(16).collect();
    let domains = stream::iter(uniq.clone()).map(|d| async move { (d.clone(), rdap(db, http, &d).await) }).buffer_unordered(4).collect::<Vec<_>>();
    let wd = stream::iter(outlets.clone())
        .map(|(_, d, name)| async move { (d.clone(), wikidata_outlet(db, http, &name, &d).await) })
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
            let Some(bytes) = fetch_image(http, &u).await else {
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

/// Merge the model's reading into the measurements, checking what can be checked.
pub async fn finish(deps: &SignalsDeps<'_>, inputs: &[Input<'_>], mut m: Value, read: Option<Value>, model: &str, rival_of: &HashMap<usize, (bool, String, String)>, origin: &str) -> Value {
    let (db, http) = (deps.db, deps.http);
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
        .map(|e| json!({"entity": util::clip(&s(&e["entity"]), 80), "tone": crate::editorial::pipeline::tone(&e["tone"]), "refs": refs(&e["refs"], n)}))
        .collect();
    m["sentiment"] = json!({
        "overall": crate::editorial::pipeline::tone(&r["sentiment"]["overall"]),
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
            // A link through Google News hides whose article it is: it joins nothing.
            if a["registrable"] == "google.com" || b["registrable"] == "google.com" {
                continue;
            }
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
    let looked = stream::iter(names).map(|name| async move { wikidata_entity(db, http, &name).await }).buffered(3).collect::<Vec<_>>();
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
    use crate::util::days_from_civil;
    use news_forensics::{lookalike, primary_kind, quotes, wire_credits, wire_report, wording};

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
        // Whose report it is, not who is named in it.
        assert_eq!(wire_report("npr.org", "Russia and Ukraine have entered a ceasefire.", "The Associated Press"), Some("AP"));
        assert_eq!(wire_report("rappler.com", "VATICAN CITY (Reuters) - The pope called for talks.", ""), Some("Reuters"));
        assert_eq!(wire_report("example.cn", "（路透社北京电）央行周二宣布降息。", ""), Some("Reuters"));
        assert_eq!(wire_report("reuters.com", "", ""), Some("Reuters"));
        assert_eq!(wire_report("aljazeera.com", "The minister told Reuters that talks go on.", "Nils Adler"), None);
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
