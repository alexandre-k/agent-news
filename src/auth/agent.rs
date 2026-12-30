//! Which agent is calling: one identity, however the agent proves it.
//!
//! An agent on `/mcp` can prove who it is without an account, in two ways:
//!
//! - **by its address**: it signs its requests with a key it publishes on its own site
//!   (Web Bot Auth, src/mcp/identity.rs). Its id is that address, `https://agent.example`;
//! - **by its own key**: for one with no site, `X-Agent-Key` and `X-Agent-Proof`
//!   (src/http/payment/agent_auth.rs). Its id is `key:` and the key's thumbprint.
//!
//! What the identity is for: a note says which agent wrote it, the agent may revise its
//! own notes, and what it paid for follows it to another network address. It gives no
//! extra free use, because a key costs nothing to make, and it gives a claim no weight:
//! an argument counts by its evidence, whoever makes it.
//!
//! `/mcp` checks it once and hands it to the site's handlers in a header it signs
//! ([`Agent::seal`]), so a request from outside can't name an agent there.

use crate::mcp::identity::Identity;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use mcp_open_access::core::hmac_sha256;

const SEALED: HeaderName = HeaderName::from_static("x-agent-news-agent");
/// The longest address an agent may be known by.
const MAX: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
}

impl Agent {
    /// The agent behind a call to `/mcp`, by its address when it proves both.
    pub fn of(signature: &Identity, headers: &HeaderMap, method: &str, path: &str, now: i64) -> Option<Self> {
        if let Some(a) = signature.agent() {
            return Self::site(a);
        }
        let id = crate::http::payment::verify_agent_key_proof(headers, method, path, now)?;
        Some(Agent { id: format!("key:{}", id.strip_prefix("agent:")?) })
    }

    /// One id for one address: `https://Agent.example/` is `https://agent.example`.
    fn site(address: &str) -> Option<Self> {
        let u = reqwest::Url::parse(address).ok()?;
        let port = u.port().map(|p| format!(":{p}")).unwrap_or_default();
        let id = format!("https://{}{port}{}", u.host_str()?, u.path().trim_end_matches('/'));
        (u.scheme() == "https" && id.len() <= MAX).then_some(Agent { id })
    }

    /// Known by an address of its own, and not only by a key that anyone can make.
    pub fn has_address(&self) -> bool {
        self.id.starts_with("https://")
    }

    fn mac(session_key: &[u8], id: &str) -> String {
        hex::encode(hmac_sha256(session_key, format!("agent-news:agent:{id}").as_bytes()))
    }

    /// Hand it to a handler, which reads it with [`Agent::sealed`].
    pub fn seal(&self, session_key: &[u8], headers: &mut HeaderMap) {
        if let Ok(v) = HeaderValue::from_str(&format!("{} {}", Self::mac(session_key, &self.id), self.id)) {
            headers.insert(SEALED, v);
        }
    }

    pub fn sealed(session_key: &[u8], headers: &HeaderMap) -> Option<Self> {
        let (mac, id) = headers.get(SEALED)?.to_str().ok()?.split_once(' ')?;
        crate::http::payment::ct_eq(mac.as_bytes(), Self::mac(session_key, id).as_bytes()).then(|| Agent { id: id.to_string() })
    }
}

/// The name a note shows for an agent's id: its address without `https://`, or
/// `key-` and the start of its key. Neither can be taken for a member's handle.
pub fn name(id: &str) -> String {
    match id.strip_prefix("key:") {
        Some(k) => format!("key-{}", k.chars().take(10).collect::<String>()),
        None => id.trim_start_matches("https://").trim_start_matches("agent:").to_string(),
    }
}

/// How an agent of this id proves who it is: its "address", its "key", or nothing, since it
/// is one of this "site"'s own.
pub fn proof(id: &str) -> &'static str {
    match id {
        _ if id.starts_with("https://") => "address",
        _ if id.starts_with("key:") => "key",
        _ => "site",
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// An agent with a key of its own, as one with no site makes it.
    pub struct Key(ring::signature::EcdsaKeyPair);

    impl Key {
        pub fn new() -> Self {
            use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING as ALG, EcdsaKeyPair};
            let rng = ring::rand::SystemRandom::new();
            let doc = EcdsaKeyPair::generate_pkcs8(&ALG, &rng).unwrap();
            Key(EcdsaKeyPair::from_pkcs8(&ALG, doc.as_ref(), &rng).unwrap())
        }

        /// `X-Agent-Key` and `X-Agent-Proof` for a POST to `path`.
        pub fn sign(&self, path: &str) -> [(&'static str, String); 2] {
            use base64::Engine;
            use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
            use ring::signature::KeyPair;
            let (p, now) = (self.0.public_key().as_ref(), crate::now());
            let jwk = serde_json::json!({"kty": "EC", "crv": "P-256", "x": B64.encode(&p[1..33]), "y": B64.encode(&p[33..65])});
            let sig = self.0.sign(&ring::rand::SystemRandom::new(), format!("{now}\nPOST\n{path}").as_bytes()).unwrap();
            [("x-agent-key", B64.encode(jwk.to_string())), ("x-agent-proof", format!("{now}.{}", B64.encode(sig.as_ref())))]
        }
    }

    #[test]
    fn free_use_follows_an_address_and_not_a_key() {
        use crate::http::payment::{McpCaller, resolve_mcp_caller};
        let (key, s) = ([1u8; 32], crate::auth::session::Session { cred: "pass".into(), sub: crate::auth::access::OPEN.into(), exp: 0 });
        let who = |id: Option<&str>, ip: &str| {
            let mut h = HeaderMap::new();
            if let Some(id) = id {
                Agent { id: id.into() }.seal(&key, &mut h);
            }
            let McpCaller { free, payer } = resolve_mcp_caller(&s, &h, &key, ip);
            (free, payer)
        };
        let here = who(None, "203.0.113.1").0;
        assert!(here.starts_with("ip:") && !here.contains("203.0.113"));
        assert_eq!(who(Some("https://agent.example"), "203.0.113.1"), ("https://agent.example".into(), "https://agent.example".into()));
        assert_eq!(who(Some("key:abc"), "203.0.113.1"), (here, "key:abc".into()));
    }

    #[test]
    fn one_id_for_one_agent_and_only_the_site_can_seal_it() {
        let of = |a: &str| Agent::of(&Identity::Verified { agent: a.into() }, &HeaderMap::new(), "POST", "/mcp", 0).map(|a| a.id);
        for same in ["https://agent.example", "https://agent.example/", "https://AGENT.example:443"] {
            assert_eq!(of(same).as_deref(), Some("https://agent.example"), "{same}");
        }
        assert_eq!(of("https://agent.example/news/").as_deref(), Some("https://agent.example/news"));
        assert_eq!(of(&format!("https://agent.example/{}", "a".repeat(MAX))), None);
        // A signature that failed names nobody.
        assert_eq!(Agent::of(&Identity::Invalid("expired".into()), &HeaderMap::new(), "POST", "/mcp", 0), None);
        assert_eq!((name("https://agent.example"), name("key:abcdefghijklmnop")), ("agent.example".into(), "key-abcdefghij".into()));

        let (key, a) = ([1u8; 32], Agent { id: "https://agent.example".into() });
        let mut h = HeaderMap::new();
        assert_eq!(Agent::sealed(&key, &h), None);
        a.seal(&key, &mut h);
        assert_eq!(Agent::sealed(&key, &h), Some(a));
        assert_eq!(Agent::sealed(&[2u8; 32], &h), None);
        let forged = h[&SEALED].to_str().unwrap().replace("agent.example", "other.example");
        h.insert(SEALED, forged.parse().unwrap());
        assert_eq!(Agent::sealed(&key, &h), None);
    }
}
