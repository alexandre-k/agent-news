//! Minimal zero-dependency-download Nostr NIP-17 / NIP-44 v2 DM forwarder for Cashu tokens.
//!
//! Uses only crates already present in `Cargo.lock`: `bech32`, `secp256k1`, `sha2`, `ring`,
//! `chacha20`, `tokio-rustls`, and `webpki-roots`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use ring::hkdf;
use ring::hmac;
use secp256k1::{Keypair, Message, PublicKey, Secp256k1, SecretKey, XOnlyPublicKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

pub const DEFAULT_NOSTR_RELAYS: &[&str] = &[
    "wss://relay.minibits.cash",
    "wss://relay.damus.io",
    "wss://nos.lol",
];

/// Mask a Nostr recipient identifier for logs (never logs `nsec`).
pub fn mask_nostr_recipient(s: &str) -> String {
    let t = s.trim();
    if let Some((local, domain)) = t.split_once('@') {
        let first = local.chars().next().unwrap_or('*');
        return format!("{first}***@{domain}");
    }
    if t.len() <= 14 {
        return "[redacted]".into();
    }
    format!("{}…{}", &t[..8], &t[t.len() - 4..])
}

/// Decode a `npub1...` bech32 string or 64-char hex pubkey into 32 x-only bytes.
pub fn decode_pubkey(input: &str) -> Result<[u8; 32], String> {
    let s = input.trim();
    if s.starts_with("npub1") {
        let (hrp, data) = bech32::decode(s).map_err(|e| format!("invalid npub: {e}"))?;
        if hrp.as_str() != "npub" {
            return Err("bech32 prefix must be npub".into());
        }
        return data
            .try_into()
            .map_err(|_| "npub must decode to 32 bytes".to_string());
    }
    let bytes = hex::decode(s).map_err(|e| format!("invalid nostr pubkey hex: {e}"))?;
    bytes
        .try_into()
        .map_err(|_| "nostr pubkey hex must be 32 bytes".to_string())
}

/// Decode a `nsec1...` bech32 string or 64-char hex secret key.
pub fn decode_nsec(input: &str) -> Result<SecretKey, String> {
    let s = input.trim();
    let bytes = if s.starts_with("nsec1") {
        let (hrp, data) = bech32::decode(s).map_err(|e| format!("invalid nsec: {e}"))?;
        if hrp.as_str() != "nsec" {
            return Err("bech32 prefix must be nsec".into());
        }
        data
    } else {
        hex::decode(s).map_err(|e| format!("invalid nostr secret hex: {e}"))?
    };
    SecretKey::from_slice(&bytes).map_err(|e| format!("invalid secp256k1 secret key: {e}"))
}

/// Resolve an `npub1...`, hex pubkey, or NIP-05 `name@domain` address to a 32-byte x-only pubkey.
pub async fn resolve_recipient(input: &str, http: &reqwest::Client) -> Result<[u8; 32], String> {
    let s = input.trim();
    if let Some((local, domain)) = s.split_once('@') {
        let domain_lc = domain.trim().to_ascii_lowercase();
        let local_lc = local.trim().to_ascii_lowercase();
        if domain_lc.is_empty() || local_lc.is_empty() {
            return Err("invalid NIP-05 address".into());
        }
        let url = reqwest::Url::parse_with_params(
            &format!("https://{domain_lc}/.well-known/nostr.json"),
            &[("name", local_lc.as_str())],
        )
        .map_err(|e| format!("invalid NIP-05 URL: {e}"))?;
        let resp = crate::qlog::send("nostr", "nip05", http.get(url))
            .await
            .map_err(|e| format!("NIP-05 lookup failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("NIP-05 HTTP {}", resp.status()));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|e| format!("NIP-05 json: {e}"))?;
        let pk_hex = body["names"][&local_lc]
            .as_str()
            .ok_or_else(|| format!("NIP-05 {local_lc}@{domain_lc} missing pubkey"))?;
        return decode_pubkey(pk_hex);
    }
    decode_pubkey(s)
}

fn random_secret_key() -> Result<SecretKey, String> {
    loop {
        let mut buf = [0u8; 32];
        getrandom::getrandom(&mut buf).map_err(|e| format!("rng: {e}"))?;
        if let Ok(sk) = SecretKey::from_slice(&buf) {
            return Ok(sk);
        }
    }
}

/// Compute NIP-44 v2 conversation key: `HKDF-Extract(salt="nip44-v2", ikm=ecdh_x)`.
fn nip44_conversation_key(sk: &SecretKey, recipient_xonly: &[u8; 32]) -> Result<[u8; 32], String> {
    let mut compressed = [0u8; 33];
    compressed[0] = 0x02;
    compressed[1..].copy_from_slice(recipient_xonly);
    let pk = PublicKey::from_slice(&compressed).map_err(|e| format!("invalid recipient pk: {e}"))?;
    let shared = secp256k1::ecdh::shared_secret_point(&pk, sk);
    let ikm = &shared[..32];
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"nip44-v2");
    let prk = salt.extract(ikm);
    let mut key = [0u8; 32];
    prk.expand(&[], MyKeyLen(32))
        .map_err(|_| "hkdf extract failed".to_string())?
        .fill(&mut key)
        .map_err(|_| "hkdf fill failed".to_string())?;
    Ok(key)
}

struct MyKeyLen(usize);
impl hkdf::KeyType for MyKeyLen {
    fn len(&self) -> usize {
        self.0
    }
}

type Nip44Keys = ([u8; 32], [u8; 12], [u8; 32]);

fn nip44_message_keys(conv_key: &[u8; 32], nonce: &[u8; 32]) -> Result<Nip44Keys, String> {
    let prk = hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, conv_key);
    let info = [nonce.as_slice()];
    let mut okm = [0u8; 76];
    prk.expand(&info, MyKeyLen(76))
        .map_err(|_| "nip44 hkdf expand failed".to_string())?
        .fill(&mut okm)
        .map_err(|_| "nip44 hkdf fill failed".to_string())?;
    let mut chacha_key = [0u8; 32];
    let mut chacha_nonce = [0u8; 12];
    let mut hmac_key = [0u8; 32];
    chacha_key.copy_from_slice(&okm[0..32]);
    chacha_nonce.copy_from_slice(&okm[32..44]);
    hmac_key.copy_from_slice(&okm[44..76]);
    Ok((chacha_key, chacha_nonce, hmac_key))
}

fn nip44_calc_padded_len(unpadded_len: usize) -> usize {
    if unpadded_len <= 32 {
        return 32;
    }
    let next_power = 1usize << (usize::BITS - (unpadded_len - 1).leading_zeros());
    let chunk = if next_power <= 256 { 32 } else { next_power / 8 };
    chunk * ((unpadded_len - 1) / chunk + 1)
}

fn nip44_pad(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    if plaintext.is_empty() || plaintext.len() > 65535 {
        return Err("NIP-44 plaintext length out of range".into());
    }
    let padded_len = nip44_calc_padded_len(plaintext.len());
    let mut out = Vec::with_capacity(2 + padded_len);
    out.extend_from_slice(&(plaintext.len() as u16).to_be_bytes());
    out.extend_from_slice(plaintext);
    out.resize(2 + padded_len, 0);
    Ok(out)
}

#[cfg(test)]
fn nip44_unpad(padded: &[u8]) -> Result<Vec<u8>, String> {
    if padded.len() < 2 {
        return Err("NIP-44 payload too short".into());
    }
    let len = u16::from_be_bytes([padded[0], padded[1]]) as usize;
    if len == 0 || 2 + len > padded.len() || padded.len() != 2 + nip44_calc_padded_len(len) {
        return Err("NIP-44 invalid padding".into());
    }
    Ok(padded[2..2 + len].to_vec())
}

/// Encrypt `plaintext` with NIP-44 v2.
pub fn nip44_encrypt(sender_sk: &SecretKey, recipient_xonly: &[u8; 32], plaintext: &str) -> Result<String, String> {
    let mut nonce = [0u8; 32];
    getrandom::getrandom(&mut nonce).map_err(|e| format!("rng: {e}"))?;
    nip44_encrypt_with_nonce(sender_sk, recipient_xonly, plaintext, &nonce)
}

fn nip44_encrypt_with_nonce(
    sender_sk: &SecretKey,
    recipient_xonly: &[u8; 32],
    plaintext: &str,
    nonce: &[u8; 32],
) -> Result<String, String> {
    let conv_key = nip44_conversation_key(sender_sk, recipient_xonly)?;
    let (chacha_key, chacha_nonce, hmac_key) = nip44_message_keys(&conv_key, nonce)?;
    let mut buf = nip44_pad(plaintext.as_bytes())?;
    chacha20_xor(&chacha_key, &chacha_nonce, 0, &mut buf);
    let mac_key = hmac::Key::new(hmac::HMAC_SHA256, &hmac_key);
    let mut mac_ctx = hmac::Context::with_key(&mac_key);
    mac_ctx.update(nonce);
    mac_ctx.update(&buf);
    let mac = mac_ctx.sign();
    let mut payload = Vec::with_capacity(1 + 32 + buf.len() + 32);
    payload.push(2u8);
    payload.extend_from_slice(nonce);
    payload.extend_from_slice(&buf);
    payload.extend_from_slice(mac.as_ref());
    Ok(B64.encode(payload))
}

#[cfg(test)]
pub fn nip44_decrypt(receiver_sk: &SecretKey, sender_xonly: &[u8; 32], encoded: &str) -> Result<String, String> {
    let raw = B64.decode(encoded.trim()).map_err(|e| format!("nip44 b64: {e}"))?;
    if raw.len() < 99 || raw[0] != 2 {
        return Err("invalid nip44 payload".into());
    }
    let nonce: [u8; 32] = raw[1..33].try_into().unwrap();
    let ct = &raw[33..raw.len() - 32];
    let mac_in = &raw[raw.len() - 32..];
    let conv_key = nip44_conversation_key(receiver_sk, sender_xonly)?;
    let (chacha_key, chacha_nonce, hmac_key) = nip44_message_keys(&conv_key, &nonce)?;
    let mac_key = hmac::Key::new(hmac::HMAC_SHA256, &hmac_key);
    let mut mac_ctx = hmac::Context::with_key(&mac_key);
    mac_ctx.update(&nonce);
    mac_ctx.update(ct);
    let expected = mac_ctx.sign();
    if expected.as_ref() != mac_in {
        return Err("nip44 mac mismatch".into());
    }
    let mut buf = ct.to_vec();
    chacha20_xor(&chacha_key, &chacha_nonce, 0, &mut buf);
    let plain = nip44_unpad(&buf)?;
    String::from_utf8(plain).map_err(|e| format!("nip44 utf8: {e}"))
}

/// Minimal RFC 8439 ChaCha20 XOR stream cipher (counter starts at `initial_counter`).
fn chacha20_xor(key: &[u8; 32], nonce: &[u8; 12], initial_counter: u32, data: &mut [u8]) {
    #[inline]
    fn qr(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        s[a] = s[a].wrapping_add(s[b]); s[d] ^= s[a]; s[d] = s[d].rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]); s[b] ^= s[c]; s[b] = s[b].rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]); s[d] ^= s[a]; s[d] = s[d].rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]); s[b] ^= s[c]; s[b] = s[b].rotate_left(7);
    }
    let mut state = [0u32; 16];
    state[0] = 0x6170_7865; state[1] = 0x3320_646e; state[2] = 0x7962_2d32; state[3] = 0x6b20_6574;
    for i in 0..8 {
        state[4 + i] = u32::from_le_bytes(key[i * 4..i * 4 + 4].try_into().unwrap());
    }
    state[12] = initial_counter;
    for i in 0..3 {
        state[13 + i] = u32::from_le_bytes(nonce[i * 4..i * 4 + 4].try_into().unwrap());
    }
    for (idx, chunk) in data.chunks_mut(64).enumerate() {
        let mut w = state;
        w[12] = initial_counter.wrapping_add(idx as u32);
        for _ in 0..10 {
            qr(&mut w, 0, 4, 8, 12); qr(&mut w, 1, 5, 9, 13); qr(&mut w, 2, 6, 10, 14); qr(&mut w, 3, 7, 11, 15);
            qr(&mut w, 0, 5, 10, 15); qr(&mut w, 1, 6, 11, 12); qr(&mut w, 2, 7, 8, 13); qr(&mut w, 3, 4, 9, 14);
        }
        let mut ks = [0u8; 64];
        for i in 0..16 {
            let v = w[i].wrapping_add(state[i]);
            let v = if i == 12 { w[12].wrapping_add(initial_counter.wrapping_add(idx as u32)) } else { v };
            ks[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        for (b, k) in chunk.iter_mut().zip(ks.iter()) {
            *b ^= *k;
        }
    }
}

fn event_id_and_hash(pubkey_hex: &str, created_at: i64, kind: u64, tags: &Value, content: &str) -> [u8; 32] {
    let serialized = serde_json::to_string(&json!([0, pubkey_hex, created_at, kind, tags, content]))
        .unwrap_or_default();
    let mut h = Sha256::new();
    h.update(serialized.as_bytes());
    h.finalize().into()
}

/// Build and BIP-340-sign a Nostr event.
pub fn sign_event(sk: &SecretKey, kind: u64, tags: Value, content: String, created_at: i64) -> Result<Value, String> {
    let secp = Secp256k1::new();
    let kp = Keypair::from_secret_key(&secp, sk);
    let (xonly, _) = XOnlyPublicKey::from_keypair(&kp);
    let pubkey_hex = hex::encode(xonly.serialize());
    let id_bytes = event_id_and_hash(&pubkey_hex, created_at, kind, &tags, &content);
    let msg = Message::from_digest_slice(&id_bytes).map_err(|e| format!("nostr msg: {e}"))?;
    let sig = secp.sign_schnorr_no_aux_rand(&msg, &kp);
    Ok(json!({
        "id": hex::encode(id_bytes),
        "pubkey": pubkey_hex,
        "created_at": created_at,
        "kind": kind,
        "tags": tags,
        "content": content,
        "sig": hex::encode(sig.serialize()),
    }))
}

/// Build a NIP-17 gift-wrapped direct message (`kind 14` → `kind 13` seal → `kind 1059` wrap).
pub fn build_nip17_gift_wrap(
    sender_sk: &SecretKey,
    recipient_xonly: &[u8; 32],
    message: &str,
    now: i64,
) -> Result<Value, String> {
    let secp = Secp256k1::new();
    let sender_kp = Keypair::from_secret_key(&secp, sender_sk);
    let (sender_xonly, _) = XOnlyPublicKey::from_keypair(&sender_kp);
    let sender_hex = hex::encode(sender_xonly.serialize());
    let recipient_hex = hex::encode(recipient_xonly);

    // Kind 14 unsigned rumor
    let rumor_tags = json!([["p", recipient_hex]]);
    let rumor_id = event_id_and_hash(&sender_hex, now, 14, &rumor_tags, message);
    let rumor = json!({
        "id": hex::encode(rumor_id),
        "pubkey": sender_hex,
        "created_at": now,
        "kind": 14,
        "tags": rumor_tags,
        "content": message,
    });
    let rumor_json = serde_json::to_string(&rumor).map_err(|e| format!("rumor json: {e}"))?;

    // Kind 13 seal signed by sender
    let seal_content = nip44_encrypt(sender_sk, recipient_xonly, &rumor_json)?;
    let seal = sign_event(sender_sk, 13, json!([]), seal_content, now)?;
    let seal_json = serde_json::to_string(&seal).map_err(|e| format!("seal json: {e}"))?;

    // Kind 1059 gift wrap signed by ephemeral key
    let wrap_sk = random_secret_key()?;
    let wrap_content = nip44_encrypt(&wrap_sk, recipient_xonly, &seal_json)?;
    sign_event(&wrap_sk, 1059, json!([["p", recipient_hex]]), wrap_content, now)
}

/// Publish a Nostr event JSON object to a `wss://` relay via minimal RFC 6455 WebSocket.
pub async fn publish_event_wss(relay_url: &str, event: &Value) -> Result<String, String> {
    let url = reqwest::Url::parse(relay_url.trim()).map_err(|e| format!("invalid relay url: {e}"))?;
    if url.scheme() != "wss" {
        return Err("nostr relay URL must use wss://".into());
    }
    let host = url.host_str().ok_or_else(|| "nostr relay missing host".to_string())?.to_string();
    let port = url.port().unwrap_or(443);
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let path = if path.is_empty() { "/".to_string() } else { path };

    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("tls versions: {e}"))?
        .with_root_certificates(root_store)
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(tls_cfg));
    let server_name = rustls::pki_types::ServerName::try_from(host.clone())
        .map_err(|e| format!("invalid relay host: {e}"))?;

    let io = tokio::time::timeout(Duration::from_secs(5), async {
        let tcp = TcpStream::connect((host.as_str(), port))
            .await
            .map_err(|e| format!("relay connect: {e}"))?;
        let mut tls = connector
            .connect(server_name, tcp)
            .await
            .map_err(|e| format!("relay tls: {e}"))?;

        let mut ws_key_bytes = [0u8; 16];
        getrandom::getrandom(&mut ws_key_bytes).map_err(|e| format!("rng: {e}"))?;
        let ws_key = B64.encode(ws_key_bytes);
        let req = format!(
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {ws_key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        tls.write_all(req.as_bytes()).await.map_err(|e| format!("ws handshake write: {e}"))?;
        tls.flush().await.map_err(|e| format!("ws handshake flush: {e}"))?;

        let mut reader = BufReader::new(tls);
        let mut status_line = String::new();
        reader.read_line(&mut status_line).await.map_err(|e| format!("ws status read: {e}"))?;
        if !status_line.contains(" 101 ") {
            return Err(format!("relay handshake rejected: {}", status_line.trim()));
        }
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).await.map_err(|e| format!("ws header read: {e}"))?;
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
        }

        let payload = serde_json::to_vec(&json!(["EVENT", event]))
            .map_err(|e| format!("ws event json: {e}"))?;
        write_ws_text_frame(reader.get_mut(), &payload).await?;

        let event_id = event["id"].as_str().unwrap_or("").to_string();
        for _ in 0..8 {
            let msg = read_ws_text_frame(&mut reader).await?;
            if let Ok(arr) = serde_json::from_str::<Value>(&msg)
                && arr[0].as_str() == Some("OK")
            {
                if arr[2].as_bool() == Some(true) {
                    return Ok(event_id);
                }
                return Err(format!("relay rejected event: {}", arr[3].as_str().unwrap_or("unknown")));
            }
        }
        Err("relay did not acknowledge EVENT".into())
    })
    .await
    .map_err(|_| "relay timeout".to_string())??;

    Ok(io)
}

async fn write_ws_text_frame<W: AsyncWriteExt + Unpin>(w: &mut W, payload: &[u8]) -> Result<(), String> {
    let mut mask = [0u8; 4];
    getrandom::getrandom(&mut mask).map_err(|e| format!("rng: {e}"))?;
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x81); // FIN + text frame
    let len = payload.len();
    if len < 126 {
        frame.push(0x80 | (len as u8));
    } else if len <= u16::MAX as usize {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        frame.push(0x80 | 127);
        frame.extend_from_slice(&(len as u64).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    w.write_all(&frame).await.map_err(|e| format!("ws write: {e}"))?;
    w.flush().await.map_err(|e| format!("ws flush: {e}"))
}

async fn read_ws_text_frame<R: AsyncReadExt + Unpin>(r: &mut R) -> Result<String, String> {
    let mut hdr = [0u8; 2];
    r.read_exact(&mut hdr).await.map_err(|e| format!("ws read hdr: {e}"))?;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7f) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        r.read_exact(&mut ext).await.map_err(|e| format!("ws read len16: {e}"))?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        r.read_exact(&mut ext).await.map_err(|e| format!("ws read len64: {e}"))?;
        len = u64::from_be_bytes(ext) as usize;
    }
    if len > 256 * 1024 {
        return Err("ws frame too large".into());
    }
    let mut mask = [0u8; 4];
    if masked {
        r.read_exact(&mut mask).await.map_err(|e| format!("ws read mask: {e}"))?;
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await.map_err(|e| format!("ws read body: {e}"))?;
    if masked {
        for (i, b) in buf.iter_mut().enumerate() {
            *b ^= mask[i % 4];
        }
    }
    String::from_utf8(buf).map_err(|e| format!("ws utf8: {e}"))
}

/// Forward a `cashuB...` token via NIP-17 encrypted DM to `recipient` across `relays`.
pub async fn send_cashu_token_via_nostr(
    recipient: &str,
    relays: &[String],
    sender_nsec: Option<&str>,
    token: &str,
    now: i64,
    http: &reqwest::Client,
) -> Result<String, String> {
    let recipient_xonly = resolve_recipient(recipient, http).await?;
    let sender_sk = match sender_nsec.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => decode_nsec(raw)?,
        None => random_secret_key()?,
    };
    let event = build_nip17_gift_wrap(&sender_sk, &recipient_xonly, token, now)?;
    let mut last_err = String::from("no relays configured");
    for relay in relays {
        match publish_event_wss(relay, &event).await {
            Ok(id) => return Ok(id),
            Err(e) => {
                tracing::warn!(relay = %relay, "nostr forward failed: {e}");
                last_err = e;
            }
        }
    }
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pubkey_hex_and_npub_roundtrip() {
        let sk = SecretKey::from_slice(&[7u8; 32]).unwrap();
        let secp = Secp256k1::new();
        let (xonly, _) = XOnlyPublicKey::from_keypair(&Keypair::from_secret_key(&secp, &sk));
        let bytes = xonly.serialize();
        let hex_pk = hex::encode(bytes);
        assert_eq!(decode_pubkey(&hex_pk).unwrap(), bytes);
        let hrp = bech32::Hrp::parse("npub").unwrap();
        let npub = bech32::encode::<bech32::Bech32>(hrp, &bytes).unwrap();
        assert_eq!(decode_pubkey(&npub).unwrap(), bytes);
    }

    #[test]
    fn nip44_encrypt_decrypt_roundtrip_and_nip17_structure() {
        let sender_sk = SecretKey::from_slice(&[1u8; 32]).unwrap();
        let receiver_sk = SecretKey::from_slice(&[2u8; 32]).unwrap();
        let secp = Secp256k1::new();
        let (sender_x, _) = XOnlyPublicKey::from_keypair(&Keypair::from_secret_key(&secp, &sender_sk));
        let (receiver_x, _) = XOnlyPublicKey::from_keypair(&Keypair::from_secret_key(&secp, &receiver_sk));

        let msg = "cashuBo2Ft...";
        let enc = nip44_encrypt(&sender_sk, &receiver_x.serialize(), msg).unwrap();
        let dec = nip44_decrypt(&receiver_sk, &sender_x.serialize(), &enc).unwrap();
        assert_eq!(dec, msg);

        let wrap = build_nip17_gift_wrap(&sender_sk, &receiver_x.serialize(), msg, 1_700_000_000).unwrap();
        assert_eq!(wrap["kind"].as_u64(), Some(1059));
        assert_eq!(wrap["tags"][0][0].as_str(), Some("p"));
        assert_eq!(wrap["tags"][0][1].as_str(), Some(hex::encode(receiver_x.serialize()).as_str()));
        assert!(wrap["sig"].as_str().is_some_and(|s| s.len() == 128));
    }
}
