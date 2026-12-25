//! Who is calling: agents that sign their requests (Web Bot Auth).
//!
//! An agent may prove which service it belongs to by signing each request with
//! HTTP Message Signatures (RFC 9421), as the IETF webbotauth working group's
//! draft-ietf-webbotauth-httpsig-protocol describes: `Signature-Input` carries the
//! tag `web-bot-auth`, and `Signature-Agent` names the https address where the
//! agent publishes its public keys. This file checks such a signature.
//!
//! Nobody has to sign. A request without a signature is answered as before, and so
//! is one whose signature fails: it is an anonymous call, and the reply says why it
//! was not recognised. Only [`Identity::Verified`] names an agent, and only
//! [`check`] makes one, after the signature matched a key the agent publishes. It
//! proves control of that address, not that the agent is honest or well known, and
//! nothing on the site is granted for it.
//!
//! Ed25519 only, the algorithm agents use in practice. OAuth (src/oauth.rs) is the
//! other way to say who you are: it names an account here, this names a service.
//!
//! WEB_BOT_AUTH=off stops reading signatures.

use crate::app::App;
use axum::http::HeaderMap;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use serde_json::{Value, json};
use sfv::{BareItem, Dictionary, FieldType, InnerList, Item, List, ListEntry, Parser};
use sha2::{Digest, Sha256, Sha512};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::Mutex;
use std::time::Duration;

const TAG: &str = "web-bot-auth";
const WELL_KNOWN: &str = "/.well-known/http-message-signatures-directory";
const WELL_KNOWN_TYPE: &str = "application/http-message-signatures-directory+json";
/// The longest a signature may be good for (the draft's own advice): one that never
/// ends is a password anyone who sees it can use.
const MAX_LIFE: i64 = 86_400;
/// How far an agent's clock may run ahead of ours.
const SKEW: i64 = 60;
/// A key directory is read again after an hour, or after five minutes when it could
/// not be read or did not list the key asked for (a new key).
const FRESH: i64 = 3_600;
const RETRY: i64 = 300;
/// Known keys still count this long when their directory can't be reached.
const STALE: i64 = 86_400;
const MAX_DIRECTORY: usize = 64 * 1024;
const MAX_KEYS: usize = 50;
const MAX_CACHED: usize = 500;
const MAX_HEADER: usize = 8 * 1024;

/// What a request's signature says about its sender.
#[derive(Debug, Clone, PartialEq)]
pub enum Identity {
    /// No signature for this purpose: most callers.
    None,
    /// The signature matches a key that this address publishes.
    Verified { agent: String },
    /// The signature is wrong: malformed, out of date, or not by that agent's key.
    Invalid(String),
    /// It could not be checked, which says nothing against the sender.
    Unverified(String),
}

use Identity::{Invalid, Unverified, Verified};

impl Identity {
    pub fn label(&self) -> &'static str {
        match self {
            Identity::None => "none",
            Verified { .. } => "verified",
            Invalid(_) => "invalid",
            Unverified(_) => "unverified",
        }
    }

    /// The agent's address, only when it was proven.
    pub fn agent(&self) -> Option<&str> {
        match self {
            Verified { agent } => Some(agent),
            _ => None,
        }
    }

    /// For the reply's `_meta`; nothing when no signature came.
    pub fn meta(&self) -> Option<Value> {
        match self {
            Identity::None => None,
            Verified { agent } => Some(json!({"status": "verified", "agent": agent})),
            Invalid(why) | Unverified(why) => Some(json!({"status": self.label(), "why": why})),
        }
    }
}

/// The request as it was signed. `authority` and `scheme` are this site's own public
/// address, never the `Host` header, so a signature made for another site fails.
pub struct Signed<'a> {
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
    pub method: &'a str,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub public_url: &'a str,
}

/// A parsed signature, before its key is known.
#[derive(Debug)]
struct Claim {
    base: String,
    signature: Vec<u8>,
    keyid: String,
    created: i64,
    expires: i64,
    nonce: Option<String>,
    /// The address in Signature-Agent, as sent.
    agent: String,
}

fn header(h: &HeaderMap, name: &str) -> Result<Option<String>, Identity> {
    let mut out: Vec<&str> = vec![];
    for v in h.get_all(name) {
        out.push(v.to_str().map_err(|_| Invalid(format!("{name} is not plain text")))?.trim());
    }
    if out.is_empty() {
        return Ok(None);
    }
    let v = out.join(", ");
    if v.len() > MAX_HEADER { Err(Invalid(format!("{name} is too long"))) } else { Ok(Some(v)) }
}

fn dictionary(h: &HeaderMap, name: &str) -> Result<Option<Dictionary>, Identity> {
    let Some(v) = header(h, name)? else { return Ok(None) };
    Parser::new(&v).parse::<Dictionary>().map(Some).map_err(|_| Invalid(format!("{name} is not a structured field (RFC 9651)")))
}

fn string(v: Option<&BareItem>) -> Option<String> {
    match v {
        Some(BareItem::String(s)) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn integer(v: Option<&BareItem>) -> Option<i64> {
    match v {
        Some(BareItem::Integer(n)) => Some((*n).into()),
        _ => None,
    }
}

/// One entry in its canonical form (RFC 9651, section 4.1).
fn canonical(e: ListEntry) -> String {
    let l: List = vec![e];
    l.serialize().unwrap_or_default()
}

/// Read the signature meant for this purpose; None when there is none.
fn claim(r: &Signed) -> Result<Option<Claim>, Identity> {
    let Some(inputs) = dictionary(r.headers, "signature-input")? else { return Ok(None) };
    let Some((label, input)) = inputs.iter().find_map(|(k, v)| match v {
        ListEntry::InnerList(l) if string(l.params.get("tag")).as_deref() == Some(TAG) => Some((k.as_str().to_string(), l.clone())),
        _ => None,
    }) else {
        return Ok(None);
    };
    let p = &input.params;
    let need = |k: &str| Invalid(format!("the signature has no {k}"));
    let created = integer(p.get("created")).ok_or_else(|| need("created"))?;
    let expires = integer(p.get("expires")).ok_or_else(|| need("expires"))?;
    let keyid = string(p.get("keyid")).ok_or_else(|| need("keyid"))?;
    if let Some(a) = p.get("alg")
        && string(Some(a)).as_deref() != Some("ed25519")
    {
        return Err(Unverified("only ed25519 signatures are checked here".into()));
    }
    let signature = match dictionary(r.headers, "signature")?.as_ref().and_then(|d| d.get(label.as_str())) {
        Some(ListEntry::Item(Item { bare_item: BareItem::ByteSequence(b), .. })) => b.clone(),
        _ => return Err(Invalid(format!("Signature has no value for {label}"))),
    };
    // A dictionary, one address for each signature. The older form, one quoted
    // address for all, is still sent by agents of 2025 and still read.
    let raw = header(r.headers, "signature-agent")?.ok_or_else(|| Invalid("Signature-Agent is missing".into()))?;
    let legacy = raw.starts_with('"');
    let agent = if legacy {
        Parser::new(&raw).parse::<Item>().ok().filter(|i| i.params.is_empty()).and_then(|i| string(Some(&i.bare_item)))
    } else {
        match dictionary(r.headers, "signature-agent")?.as_ref().and_then(|d| d.get(label.as_str())) {
            Some(ListEntry::Item(i)) if i.params.is_empty() => string(Some(&i.bare_item)),
            _ => None,
        }
    }
    .ok_or_else(|| Invalid(format!("Signature-Agent has no address for {label}")))?;
    let base = base(r, &input, &label, legacy)?;
    Ok(Some(Claim { base, signature, keyid, created, expires, nonce: string(p.get("nonce")), agent }))
}

/// The text that was signed (RFC 9421, section 2.5), rebuilt from this request. It
/// must cover this site's address, or the signature could have been made for another
/// site, and the agent's own, or that could have been swapped.
fn base(r: &Signed, input: &InnerList, label: &str, legacy: bool) -> Result<String, Identity> {
    let site = reqwest::Url::parse(r.public_url).map_err(|_| Unverified("this site's address is not set".into()))?;
    let origin = site.origin().ascii_serialization();
    let authority = origin.split_once("://").map_or("", |(_, a)| a).to_string();
    let (mut out, mut seen, mut here, mut named) = (String::new(), vec![], false, false);
    for item in &input.items {
        let name = string(Some(&item.bare_item)).ok_or_else(|| Invalid("a signed part has no name".into()))?;
        let key = string(item.params.get("key"));
        if item.params.len() > usize::from(key.is_some()) {
            return Err(Unverified(format!("how {name} was signed is not supported here")));
        }
        let id = canonical(ListEntry::Item(item.clone()));
        if seen.contains(&id) {
            return Err(Invalid(format!("{name} is signed twice")));
        }
        let query = r.query.map(|q| format!("?{q}"));
        let value = match (name.as_str(), &key) {
            ("@method", None) => r.method.to_string(),
            ("@authority", None) => authority.clone(),
            ("@scheme", None) => site.scheme().to_string(),
            ("@path", None) => r.path.to_string(),
            ("@query", None) => query.unwrap_or_else(|| "?".into()),
            ("@target-uri", None) => format!("{origin}{}{}", r.path, query.unwrap_or_default()),
            (n, _) if n.starts_with('@') => return Err(Unverified(format!("signing {n} is not supported here"))),
            (n, None) => header(r.headers, n)?.ok_or_else(|| Invalid(format!("{n} is signed but was not sent")))?,
            (n, Some(k)) => {
                let d = dictionary(r.headers, n)?;
                canonical(d.as_ref().and_then(|d| d.get(k.as_str())).ok_or_else(|| Invalid(format!("{n} is signed but was not sent")))?.clone())
            }
        };
        match name.as_str() {
            "@authority" | "@target-uri" => here = true,
            "signature-agent" if (legacy && key.is_none()) || key.as_deref() == Some(label) => named = true,
            "content-digest" => digest_matches(r)?,
            _ => {}
        }
        let _ = writeln!(out, "{id}: {value}");
        seen.push(id);
    }
    if !here {
        return Err(Invalid("the signature does not cover this site's address (@authority or @target-uri)".into()));
    }
    if !named {
        return Err(Invalid("the signature does not cover Signature-Agent".into()));
    }
    let _ = write!(out, "\"@signature-params\": {}", canonical(ListEntry::InnerList(input.clone())));
    Ok(out)
}

/// A signed Content-Digest (RFC 9530) must be the digest of the body that came.
fn digest_matches(r: &Signed) -> Result<(), Identity> {
    let d = dictionary(r.headers, "content-digest")?.unwrap_or_default();
    let bytes = |k: &str| match d.get(k) {
        Some(ListEntry::Item(Item { bare_item: BareItem::ByteSequence(b), .. })) => Some(b.clone()),
        _ => None,
    };
    let ok = match (bytes("sha-256"), bytes("sha-512")) {
        (Some(b), _) => b == Sha256::digest(r.body).as_slice(),
        (_, Some(b)) => b == Sha512::digest(r.body).as_slice(),
        _ => return Err(Unverified("Content-Digest has neither sha-256 nor sha-512".into())),
    };
    if ok { Ok(()) } else { Err(Invalid("Content-Digest does not match the body".into())) }
}

fn in_time(c: &Claim, now: i64) -> Result<(), Identity> {
    if c.created > now + SKEW {
        Err(Invalid("the signature is dated in the future".into()))
    } else if c.expires <= now {
        Err(Invalid("the signature has expired".into()))
    } else if c.expires - c.created > MAX_LIFE {
        Err(Invalid("the signature is good for more than a day: sign each request".into()))
    } else {
        Ok(())
    }
}

/// Where an agent's keys are, and the name it is known by here: a bare site stands
/// for its well-known directory, any other address for itself without its query.
fn directory_of(agent: &str) -> Result<(String, String), Identity> {
    let bad = |why: &str| Invalid(format!("Signature-Agent: {why}"));
    let mut u = crate::search::public_url(agent).map_err(|_| bad("not a public https address"))?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() {
        return Err(bad("not a public https address"));
    }
    u.set_fragment(None);
    if matches!(u.path(), "" | "/") {
        u.set_path(WELL_KNOWN);
    }
    let fetch = u.to_string();
    u.set_query(None);
    let name = if u.path() == WELL_KNOWN { u.origin().ascii_serialization() } else { u.to_string() };
    Ok((fetch, name))
}

type Keys = HashMap<String, Vec<u8>>;

/// The Ed25519 keys of a JWK Set, by RFC 7638 thumbprint. The thumbprint is worked
/// out here, never taken from `kid`, so a key can't claim another's name.
fn keys(set: &Value) -> Keys {
    let list = set["keys"].as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter()
        .take(MAX_KEYS)
        .filter(|k| k["kty"] == "OKP" && k["crv"] == "Ed25519")
        .filter_map(|k| {
            let x = k["x"].as_str()?;
            let key = B64.decode(x).ok().filter(|b| b.len() == 32)?;
            let print = Sha256::digest(format!("{{\"crv\":\"Ed25519\",\"kty\":\"OKP\",\"x\":\"{x}\"}}"));
            Some((B64.encode(print), key))
        })
        .collect()
}

#[derive(Default)]
struct Entry {
    keys: Keys,
    /// When the directory was last read, and last tried.
    read: i64,
    tried: i64,
}

/// Agents' key directories, kept in memory.
pub struct Directories {
    http: reqwest::Client,
    seen: Mutex<HashMap<String, Entry>>,
}

impl Directories {
    /// `client`: one that refuses private addresses (search::client), since the
    /// caller chooses the address. No redirect is followed, as the draft asks.
    pub fn new(client: reqwest::ClientBuilder) -> Result<Self, String> {
        let http = client.redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).build().map_err(|e| e.to_string())?;
        Ok(Directories { http, seen: Mutex::default() })
    }

    async fn read(&self, url: &str) -> Result<Keys, String> {
        let mut r = crate::qlog::send_streamed("agent-keys", "", self.http.get(url)).await.map_err(|e| e.to_string())?;
        if r.status() != reqwest::StatusCode::OK {
            return Err(format!("HTTP {}", r.status().as_u16()));
        }
        let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        if r.url().path() == WELL_KNOWN && !kind.starts_with(WELL_KNOWN_TYPE) {
            return Err("not a key directory".into());
        }
        let mut b: Vec<u8> = vec![];
        while let Some(c) = r.chunk().await.map_err(|e| e.to_string())? {
            if b.len() + c.len() > MAX_DIRECTORY {
                return Err("too large".into());
            }
            b.extend_from_slice(&c);
        }
        let set: Value = serde_json::from_slice(&b).map_err(|_| "not JSON")?;
        if set["keys"].is_array() { Ok(keys(&set)) } else { Err("not a JWK Set".into()) }
    }

    /// The key as last read, and whether the directory is due another look.
    fn known(&self, url: &str, keyid: &str, now: i64) -> (Option<Vec<u8>>, bool) {
        let m = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let Some(e) = m.get(url) else { return (None, true) };
        let key = e.keys.get(keyid).filter(|_| now - e.read < STALE).cloned();
        let wait = if key.is_some() && e.read == e.tried { FRESH } else { RETRY };
        (key, now - e.tried >= wait)
    }

    fn keep(&self, url: &str, read: Option<Keys>, now: i64) {
        let mut m = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        if m.len() >= MAX_CACHED
            && !m.contains_key(url)
            && let Some(oldest) = m.iter().min_by_key(|(_, e)| e.tried).map(|(k, _)| k.clone())
        {
            m.remove(&oldest);
        }
        let e = m.entry(url.to_string()).or_default();
        e.tried = now;
        // A directory that could not be read says nothing: what it last said stays.
        if let Some(k) = read {
            e.keys = k;
            e.read = now;
        }
    }

    /// The agent's key with this id. `may_fetch` is asked before going to the network.
    async fn key(&self, url: &str, keyid: &str, now: i64, may_fetch: impl FnOnce() -> bool) -> Result<Vec<u8>, Identity> {
        let (key, due) = self.known(url, keyid, now);
        if due && may_fetch() {
            match self.read(url).await {
                Ok(k) => {
                    let found = k.get(keyid).cloned();
                    self.keep(url, Some(k), now);
                    return found.ok_or_else(|| Invalid("the agent's directory does not list this key".into()));
                }
                Err(e) => {
                    tracing::info!("agent keys: {url}: {e}");
                    self.keep(url, None, now);
                }
            }
        }
        key.ok_or_else(|| Unverified("the agent's key directory could not be read, or did not list this key a moment ago: try again in five minutes".into()))
    }
}

fn verify(c: &Claim, key: &[u8]) -> Result<(), Identity> {
    ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(c.base.as_bytes(), &c.signature)
        .map_err(|_| Invalid("the signature does not match the request".into()))
}

/// Who signed this request. Never an error: a failed check is an anonymous caller.
pub async fn check(app: &App, r: &Signed<'_>) -> Identity {
    if !app.cfg.web_bot_auth {
        return Identity::None;
    }
    let id = proven(app, r).await.unwrap_or_else(|failed| failed);
    if let Invalid(why) | Unverified(why) = &id {
        tracing::info!("agent signature {}: {why}", id.label());
    }
    id
}

async fn proven(app: &App, r: &Signed<'_>) -> Result<Identity, Identity> {
    let Some(c) = claim(r)? else { return Ok(Identity::None) };
    let now = crate::now();
    in_time(&c, now)?;
    let (url, name) = directory_of(&c.agent)?;
    let ip = crate::app::client_ip(app, r.headers);
    let key = app
        .agent_keys
        .key(&url, &c.keyid, now, || app.allow(&format!("agent-keys:{ip}"), 10, 600) && app.allow("agent-keys", 60, 60))
        .await?;
    verify(&c, &key)?;
    // A nonce is good once. (Without one, a copy of the request passes until it expires.)
    if let Some(n) = &c.nonce
        && !app.first_use(&crate::util::hash(&format!("agent\0{name}\0{}\0{n}", c.keyid)), c.expires)
    {
        return Err(Invalid("this signature was already used".into()));
    }
    Ok(Verified { agent: name })
}

// ── counts, for /metrics ────────────────────────────────────────────────────────

static CALLS: Mutex<BTreeMap<[&'static str; 3], u64>> = Mutex::new(BTreeMap::new());

/// One tool call: its signature, its sign-in and its payment, by kind and never by name.
pub fn count(signature: &'static str, account: &'static str, payment: &'static str) {
    *CALLS.lock().unwrap_or_else(|e| e.into_inner()).entry([signature, account, payment]).or_default() += 1;
}

/// Prometheus text: how many tool calls came signed, signed in or paid.
pub fn metrics() -> String {
    let mut o = String::from("# HELP mcp_tool_calls_total Tool calls over MCP, by the caller's signature, sign-in and payment.\n# TYPE mcp_tool_calls_total counter\n");
    for ([s, a, p], n) in CALLS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        let _ = writeln!(o, "mcp_tool_calls_total{{signature=\"{s}\",account=\"{a}\",payment=\"{p}\"}} {n}");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn headers(list: &[(&str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in list {
            h.append(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
        }
        h
    }

    fn signed<'a>(h: &'a HeaderMap, body: &'a [u8], public_url: &'a str) -> Signed<'a> {
        Signed { headers: h, body, method: "POST", path: "/mcp", query: None, public_url }
    }

    /// The draft's own example (draft-ietf-webbotauth-httpsig-protocol-01, E.2.1 and E.2.3).
    const KID: &str = "poqkLGiymh_W0uP6PZFw-dvez3QJT5SolqXBCW38r0U";
    const INPUT: &str = r#"sig2=("@authority" "signature-agent";key="sig2");created=1735689600;keyid="poqkLGiymh_W0uP6PZFw-dvez3QJT5SolqXBCW38r0U";alg="ed25519";expires=4889289600;nonce="n9p433xm+NJ3ph3upfBIGmsuwHw387YV7Q/F+6BSpGCVjYCqQw6rznNA8PVVLySrAWsv0hQtFioQb6E1YsauiA==";tag="web-bot-auth""#;
    const SIG: &str = "sig2=:CGokAoY/FrPpyuzTe1Fb2kLTAH9Idw6qSFd1+D77r1firsMRCxeuLu5e6O+ek3zQgDMAzjiXtLVfqE00xnABCQ==:";

    #[test]
    fn the_drafts_own_example_verifies() {
        let set = json!({"keys": [{"kty": "OKP", "crv": "Ed25519", "kid": "not-to-be-trusted", "x": "JrQLj5P_89iXES9-vFgrIy29clF9CC_oPPsw3c5D0bs", "use": "sig"}]});
        let k = keys(&set);
        assert!(k.contains_key(KID) && !k.contains_key("not-to-be-trusted"), "the thumbprint names the key");
        let h = headers(&[("signature-agent", r#"sig2="https://signature-agent.test""#), ("signature-input", INPUT), ("signature", SIG)]);
        let c = claim(&signed(&h, b"", "https://example.com")).unwrap().unwrap();
        assert_eq!(c.agent, "https://signature-agent.test");
        assert_eq!(verify(&c, &k[KID]), Ok(()));
        // The same signature sent to another site, or for another agent, is nothing.
        let c = claim(&signed(&h, b"", "https://news.example")).unwrap().unwrap();
        assert!(matches!(verify(&c, &k[KID]), Err(Invalid(_))));
        let h = headers(&[("signature-agent", r#"sig2="https://someone-else.test""#), ("signature-input", INPUT), ("signature", SIG)]);
        let c = claim(&signed(&h, b"", "https://example.com")).unwrap().unwrap();
        assert!(matches!(verify(&c, &k[KID]), Err(Invalid(_))));
        // It lasts a hundred years, which is refused here.
        assert!(matches!(in_time(&c, 1_800_000_000), Err(Invalid(_))));
    }

    #[test]
    fn a_claim_must_cover_what_matters() {
        let agent = ("signature-agent", r#"a="https://agent.example""#);
        let try_input = |input: &str, more: &[(&str, &str)]| {
            let mut l = vec![agent, ("signature-input", input), ("signature", "a=:AAAA:")];
            l.extend_from_slice(more);
            claim(&signed(&headers(&l), b"{}", "https://news.example")).map(|c| c.map(|c| c.base))
        };
        let tail = r#";created=1;expires=2;keyid="k";tag="web-bot-auth""#;
        let full = format!(r#"a=("@method" "@authority" "@path" "@query" "@target-uri" "signature-agent";key="a"){tail}"#);
        assert_eq!(try_input(&full, &[]).unwrap().unwrap(), format!("\"@method\": POST\n\"@authority\": news.example\n\"@path\": /mcp\n\"@query\": ?\n\
\"@target-uri\": https://news.example/mcp\n\"signature-agent\";key=\"a\": \"https://agent.example\"\n\"@signature-params\": {}", &full[2..]));
        let invalid = |i: String, more: &[(&str, &str)]| matches!(try_input(&i, more), Err(Invalid(_)));
        assert!(invalid(format!(r#"a=("signature-agent";key="a"){tail}"#), &[]), "no site");
        assert!(invalid(format!(r#"a=("@authority"){tail}"#), &[]), "no agent");
        assert!(invalid(format!(r#"a=("@authority" "@authority" "signature-agent";key="a"){tail}"#), &[]), "twice");
        assert!(invalid(format!(r#"a=("@authority" "x-gone" "signature-agent";key="a"){tail}"#), &[]), "a header that never came");
        assert!(invalid(r#"a=("@authority" "signature-agent";key="a");created=1;keyid="k";tag="web-bot-auth""#.into(), &[]), "never expires");
        assert!(invalid("a=((".into(), &[]), "not a structured field");
        // Other algorithms and parts are not wrong, only not checked here.
        let odd = |i: &str| matches!(try_input(i, &[]), Err(Unverified(_)));
        assert!(odd(&format!(r#"a=("@authority" "signature-agent";key="a"){tail};alg="rsa-pss-sha512""#)));
        assert!(odd(&format!(r#"a=("@authority";req "signature-agent";key="a"){tail}"#)));
        // A signature for some other purpose is no claim at all, and neither is none.
        assert_eq!(try_input(r#"a=("@authority");created=1;expires=2;keyid="k";tag="other""#, &[]), Ok(None));
        assert!(claim(&signed(&headers(&[]), b"", "https://news.example")).unwrap().is_none());
        // The body, when its digest is signed.
        let dig = format!(r#"a=("@authority" "content-digest" "signature-agent";key="a"){tail}"#);
        let of = |b: &[u8]| format!("sha-256=:{}:", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(b)));
        assert!(try_input(&dig, &[("content-digest", &of(b"{}"))]).is_ok());
        assert!(invalid(dig, &[("content-digest", &of(b"{\"other\":1}"))]));
        // The older form of Signature-Agent.
        let h = headers(&[("signature-agent", r#""https://agent.example""#), ("signature-input", &format!(r#"a=("@authority" "signature-agent"){tail}"#)), ("signature", "a=:AAAA:")]);
        assert_eq!(claim(&signed(&h, b"", "https://news.example")).unwrap().unwrap().agent, "https://agent.example");
    }

    #[test]
    fn times_and_addresses() {
        let c = |created, expires| Claim { base: String::new(), signature: vec![], keyid: String::new(), created, expires, nonce: None, agent: String::new() };
        assert!(in_time(&c(1_000, 1_300), 1_100).is_ok());
        assert!(in_time(&c(1_000, 1_300), 1_300).is_err(), "expired");
        assert!(in_time(&c(2_000, 2_300), 1_100).is_err(), "future");
        assert!(in_time(&c(1_000, 1_000 + MAX_LIFE + 1), 1_100).is_err(), "too long");
        assert_eq!(directory_of("https://agent.example").unwrap(), (format!("https://agent.example{WELL_KNOWN}"), "https://agent.example".into()));
        assert_eq!(directory_of("https://host.example/me/keys.json?v=2").unwrap(), ("https://host.example/me/keys.json?v=2".into(), "https://host.example/me/keys.json".into()),
            "a page on a shared site is not that site");
        for bad in ["http://agent.example", "https://localhost", "https://127.0.0.1/", "https://10.0.0.8/", "https://billing.svc.cluster.local/", "https://a:b@agent.example", "ftp://agent.example", "agent.example"] {
            assert!(directory_of(bad).is_err(), "{bad}");
        }
    }

    /// Directories read over HTTP, from a local stand-in (the real client refuses it).
    #[tokio::test]
    async fn directories_are_read_with_care() {
        use axum::{Router, response::Redirect, routing::get};
        let good = r#"{"keys":[{"kty":"OKP","crv":"Ed25519","x":"JrQLj5P_89iXES9-vFgrIy29clF9CC_oPPsw3c5D0bs"}]}"#;
        let r = Router::new()
            .route(WELL_KNOWN, get(move || async move { ([("content-type", WELL_KNOWN_TYPE)], good) }))
            .route("/moved", get(|| async { Redirect::temporary(WELL_KNOWN) }))
            .route("/big", get(|| async { "x".repeat(MAX_DIRECTORY + 1) }))
            .route("/page", get(|| async { "<html>" }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
        let d = Directories::new(reqwest::Client::builder().no_proxy()).unwrap();
        let ok = format!("{base}{WELL_KNOWN}");
        assert!(d.read(&ok).await.unwrap().contains_key(KID));
        for bad in ["/moved", "/big", "/page", "/none"] {
            assert!(d.read(&format!("{base}{bad}")).await.is_err(), "{bad}");
        }
        assert!(d.key(&ok, KID, 1_000, || true).await.is_ok());
        // Now known: no need to ask the network, until it is an hour old.
        assert!(d.key(&ok, KID, 1_100, || panic!("asked")).await.is_ok());
        assert!(d.key(&ok, KID, 1_000 + FRESH, || false).await.is_ok(), "still counts when it can't be read");
        assert!(matches!(d.key(&ok, KID, 1_000 + STALE, || false).await, Err(Unverified(_))));
        // A key it doesn't list is invalid, and not asked for again at once.
        assert!(matches!(d.key(&ok, "other", 1_000 + RETRY, || true).await, Err(Invalid(_))));
        assert!(matches!(d.key(&ok, "other", 1_010 + RETRY, || panic!("asked")).await, Err(Unverified(_))));
        // The real client reaches no private address, whatever name leads there.
        let real = Directories::new(crate::search::client(&std::sync::Arc::new(crate::line::Line::new(1.0)))).unwrap();
        assert!(real.read(&ok.replace("127.0.0.1", "localhost")).await.is_err());
    }

    /// Over the real router: signed, badly signed and unsigned calls are all answered,
    /// and only the first is named.
    #[tokio::test]
    async fn every_call_is_answered_and_only_a_good_signature_is_named() {
        let cfg = crate::config::for_tests();
        let db = crate::db::Db::connect(&cfg.database_url, 1).await.unwrap();
        let app = App::new(cfg, db).unwrap();
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let x = B64.encode(pair.public_key().as_ref());
        let k = keys(&json!({"keys": [{"kty": "OKP", "crv": "Ed25519", "x": x}]}));
        let kid = k.keys().next().unwrap().clone();
        app.agent_keys.keep(&format!("https://agent.example{WELL_KNOWN}"), Some(k), crate::now());
        app.agent_keys.keep(&format!("https://down.example{WELL_KNOWN}"), None, crate::now());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::app::router(app)).await.unwrap() });
        let c = reqwest::Client::builder().no_proxy().build().unwrap();
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_agents"}}"#;
        let send = |h: HeaderMap| {
            let r = c.post(&url).header("content-type", "application/json").headers(h).body(body);
            async move { r.send().await.unwrap().json::<Value>().await.unwrap() }
        };
        // What an agent does: name its parts, sign them, send all three headers.
        let sign = |agent: &str, nonce: &str| {
            let input = format!(r#"("@authority" "signature-agent";key="s");created={};expires={};keyid="{kid}";nonce="{nonce}";tag="web-bot-auth""#, crate::now(), crate::now() + 60);
            let base = format!("\"@authority\": news.example\n\"signature-agent\";key=\"s\": \"{agent}\"\n\"@signature-params\": {input}");
            let sig = base64::engine::general_purpose::STANDARD.encode(pair.sign(base.as_bytes()));
            headers(&[("signature-agent", &format!("s=\"{agent}\"")), ("signature-input", &format!("s={input}")), ("signature", &format!("s=:{sig}:"))])
        };
        let id = |v: &Value| v["result"]["_meta"]["agent-news/identity"].clone();
        let answered = |v: &Value| v["result"]["isError"] == false && v["result"]["structuredContent"]["agents"].is_array();
        let good = sign("https://agent.example", "n1");
        let v = send(good.clone()).await;
        assert!(answered(&v), "{v}");
        assert_eq!(id(&v), json!({"status": "verified", "agent": "https://agent.example"}));
        // Replayed, forged, not checkable, unreadable: answered, and never named.
        let mut forged = sign("https://agent.example", "n2");
        forged.insert("signature-agent", r#"s="https://down.example""#.parse().unwrap());
        let mut cut = sign("https://agent.example", "n3");
        cut.insert("signature", "s=:AAAA:".parse().unwrap());
        let mut junk = good.clone();
        junk.insert("signature-input", "((".parse().unwrap());
        for (h, status) in [(good, "invalid"), (cut, "invalid"), (junk, "invalid"), (sign("https://down.example", "n4"), "unverified"), (forged, "unverified")] {
            let v = send(h).await;
            assert!(answered(&v), "{v}");
            assert_eq!(id(&v)["status"], status, "{v}");
            assert!(id(&v)["agent"].is_null() && id(&v)["why"].is_string(), "{v}");
        }
        let v = send(HeaderMap::new()).await;
        assert!(answered(&v) && v["result"]["_meta"].is_null(), "{v}");
        assert!(metrics().contains("signature=\"verified\",account=\"none\",payment=\"off\""));
    }
}
