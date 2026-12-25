//! Member cookie: AES-256-GCM over {credential, subject, exp}. Stateless, so the
//! server keeps no session table and never stores a member's credential; the
//! cookie is HttpOnly, Secure, SameSite=Lax and only the server can read it.

pub use mcp_open_access::oauth::{open_json, seal_json};
use serde::{Deserialize, Serialize};

pub const COOKIE: &str = "ns";

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Session {
    /// bk_ key or account number, forwarded to billing and llm-gateway.
    pub cred: String,
    /// billing's per-service pseudonym of the account.
    pub sub: String,
    pub exp: i64,
}

pub fn seal(key: &[u8], s: &Session) -> String {
    seal_json(key, s)
}

pub fn open(key: &[u8], token: &str, now: i64) -> Option<Session> {
    let s: Session = open_json(key, token)?;
    (s.exp > now).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

    #[test]
    fn roundtrip_and_tamper() {
        let k = [7u8; 32];
        let s = Session { cred: "bk_x".into(), sub: "abc".into(), exp: 100 };
        let t = seal(&k, &s);
        assert_eq!(open(&k, &t, 50), Some(s.clone()));
        assert_eq!(open(&k, &t, 100), None, "expired");
        assert_eq!(open(&[8u8; 32], &t, 50), None, "other key");
        let mut raw = B64.decode(&t).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 1;
        assert_eq!(open(&k, &B64.encode(raw), 50), None, "tampered");
        assert_ne!(seal(&k, &s), t, "fresh nonce each time");
    }

    #[test]
    fn wire_compatible_with_aes_gcm_crate() {
        use aes_gcm::aead::{Aead, KeyInit, OsRng};
        use aes_gcm::{AeadCore, Aes256Gcm, Key, Nonce};

        let k = [42u8; 32];
        let s = Session { cred: "bk_legacy".into(), sub: "sub_legacy".into(), exp: 999 };
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&k));

        // Legacy aes-gcm → mcp-open-access::oauth::open_json
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let pt = serde_json::to_vec(&s).unwrap();
        let mut legacy = nonce.to_vec();
        legacy.extend(cipher.encrypt(&nonce, pt.as_ref()).unwrap());
        assert_eq!(open(&k, &B64.encode(legacy), 500), Some(s.clone()));

        // mcp-open-access::oauth::seal_json → legacy aes-gcm
        let tok = seal(&k, &s);
        let raw = B64.decode(tok).unwrap();
        let (n, ct) = raw.split_at(12);
        let opened: Session = serde_json::from_slice(&cipher.decrypt(Nonce::from_slice(n), ct).unwrap()).unwrap();
        assert_eq!(opened, s);
    }
}
