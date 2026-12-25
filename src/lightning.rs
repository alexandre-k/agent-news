//! Donations by agents over Bitcoin Lightning, through the site's own BTCPay Server:
//! asked, never required.
//!
//! Two ways in, for any agent with a Lightning wallet:
//!
//! - **The `donate` tool** gives an invoice (BOLT11) for the suggested amount, or for
//!   any other the agent names. Every Lightning wallet can pay one.
//! - **The "Payment" scheme** (https://paymentauth.org, also called MPP), with its
//!   Lightning method and its MCP transport. An agent that says it can pay this way
//!   (`Accept-Payment: lightning/charge`, or `experimental.payment` when it connects)
//!   is asked with a JSON-RPC error -32042 that holds an invoice, at most once in ten
//!   minutes. It pays and sends the proof with the call, or calls again without paying
//!   and is answered.
//!
//! The proof is the invoice's preimage: Lightning hands it to the payer when the money
//! has arrived, so checking it needs nobody else. A proof that is wrong, late or used
//! never refuses the call: it is answered, and the reply says why the proof didn't count.
//! A donation buys nothing. Callers who signed in, and the site's own page, aren't asked.
//!
//! Off until BTCPAY_URL, BTCPAY_STORE_ID and BTCPAY_API_KEY are all set. The key needs
//! two permissions on that one store, to create and to view invoices: with it, nobody
//! can move money out.

use axum::http::HeaderMap;
use base64::Engine;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

const CREDENTIAL: &str = "org.paymentauth/credential";
const RECEIPT: &str = "org.paymentauth/receipt";
pub const SUGGESTED: i64 = 100;
/// The most one donation can be, in satoshis: a slip of the keyboard, not a limit on
/// kindness.
const MAX_SATS: u64 = 1_000_000;
/// How long an invoice can be paid, in minutes.
const MINUTES: i64 = 10;
/// How long one caller is left in peace after it was asked.
const ASKED: i64 = 600;
/// How long an agent that said on connecting that it can pay is remembered.
const SAID: i64 = 3600;
/// Invoices made in ten minutes: for one address, and in all.
const PER_ADDRESS: u32 = 10;
const IN_ALL: u32 = 200;
/// How long a BTCPay Server that did not answer is left alone.
const REST: i64 = 60;

#[derive(Clone, Default)]
pub struct Settings {
    pub url: Option<String>,
    pub store: Option<String>,
    pub key: Option<String>,
    pub sats: i64,
}

/// Never the key.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BTCPay {:?}, store {:?}, key {}, {} sats", self.url, self.store, if self.key.is_some() { "set" } else { "unset" }, self.sats)
    }
}

pub struct Lightning {
    /// `https://btcpay.example/api/v1/stores/<store>`
    store: String,
    key: String,
    pub sats: u64,
    /// This site's host, named in every challenge.
    realm: String,
    http: reqwest::Client,
    secret: ring::hmac::Key,
    /// Challenges sent and not paid yet, by id.
    open: Mutex<HashMap<String, Open>>,
    asked: Mutex<HashMap<String, i64>>,
    said: Mutex<HashMap<String, i64>>,
    /// Invoices made since `.0`: by address, with "" for all.
    made: Mutex<(i64, HashMap<String, u32>)>,
    down_until: AtomicI64,
}

struct Open {
    challenge: Value,
    hash: [u8; 32],
    ends: i64,
}

struct Invoice {
    bolt11: String,
    hash: [u8; 32],
    network: &'static str,
    ends: i64,
}

/// Why there is no invoice, and whether BTCPay itself is what failed.
struct NoInvoice {
    why: String,
    down: bool,
}

impl From<&str> for NoInvoice {
    fn from(why: &str) -> Self {
        NoInvoice { why: why.into(), down: false }
    }
}

/// What a BOLT11 invoice says of itself.
#[derive(Debug, PartialEq)]
struct Bolt11 {
    network: &'static str,
    /// Thousandths of a satoshi; None when the payer chooses.
    msat: Option<u64>,
    hash: [u8; 32],
}

/// bech32's checksum over the prefix and the data: 1 when it is right.
fn checksum(hrp: &str, words: impl Iterator<Item = u8>) -> u32 {
    let hrp = || hrp.bytes();
    hrp().map(|b| b >> 5).chain([0]).chain(hrp().map(|b| b & 31)).chain(words).fold(1u32, |c, v| {
        let top = c >> 25;
        [0x3b6a57b2u32, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3]
            .iter()
            .enumerate()
            .fold(((c & 0x1ff_ffff) << 5) ^ u32::from(v), |c, (i, g)| if (top >> i) & 1 == 1 { c ^ g } else { c })
    })
}

fn bolt11(s: &str) -> Option<Bolt11> {
    const CHARSET: &str = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    let s = s.to_ascii_lowercase();
    let (hrp, data) = s.rsplit_once('1')?;
    let words: Vec<u8> = data.chars().map(|c| CHARSET.find(c).map(|i| i as u8)).collect::<Option<_>>()?;
    if checksum(hrp, words.iter().copied()) != 1 {
        return None;
    }
    let hrp = hrp.strip_prefix("ln")?;
    // The longer names first: "tbs" starts with "tb".
    let (network, amount) = [("bcrt", "regtest"), ("tbs", "signet"), ("tb", "testnet"), ("bc", "mainnet")].iter().find_map(|(p, n)| hrp.strip_prefix(p).map(|a| (*n, a)))?;
    let msat = if amount.is_empty() {
        None
    } else {
        // Bitcoin, with m, u, n or p for thousandths, millionths and so on.
        let unit = amount.trim_end_matches(|c: char| !c.is_ascii_digit());
        let n: u64 = unit.parse().ok()?;
        Some(match &amount[unit.len()..] {
            "" => n.checked_mul(100_000_000_000)?,
            "m" => n.checked_mul(100_000_000)?,
            "u" => n.checked_mul(100_000)?,
            "n" => n.checked_mul(100)?,
            "p" if n.is_multiple_of(10) => n / 10,
            _ => return None,
        })
    };
    // Seven words of time, then tagged fields; at the end a signature (104) and the checksum (6).
    let mut f = words.get(7..words.len().checked_sub(110)?)?;
    while let [tag, a, b, rest @ ..] = f {
        let (field, next) = rest.split_at_checked(usize::from(*a) * 32 + usize::from(*b))?;
        if *tag == 1 && field.len() == 52 {
            let mut hash = [0u8; 32];
            for (i, bit) in field.iter().flat_map(|w| (0..5).rev().map(move |k| (w >> k) & 1)).take(256).enumerate() {
                hash[i / 8] |= bit << (7 - i % 8);
            }
            return Some(Bolt11 { network, msat, hash });
        }
        f = next;
    }
    None
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How one call is paid.
#[derive(Debug)]
pub enum Turn {
    /// Not by Lightning, so src/x402.rs may ask.
    None,
    /// It could pay but was asked a moment ago: not to be asked again, in any money.
    Spared,
    Paid(Value),
    Failed(&'static str),
}

impl Turn {
    /// Put the outcome in the reply's `_meta`; the label for the count, if there is one.
    pub fn close(self, reply: &mut Value) -> Option<&'static str> {
        match self {
            Turn::None => None,
            Turn::Spared => Some("free"),
            Turn::Paid(receipt) => {
                reply["_meta"][RECEIPT] = receipt;
                Some("paid")
            }
            Turn::Failed(why) => {
                reply["_meta"]["agent-news/payment"] = json!({"status": "failed", "reason": why, "note": "The payment proof didn't count, so the call was answered without it."});
                Some("failed")
            }
        }
    }
}

impl Lightning {
    /// None when it is off. An Err is a setting that is wrong or missing: the caller
    /// keeps donations off and says why.
    pub fn new(s: &Settings, public_url: &str) -> Result<Option<Self>, String> {
        let (url, store, key) = match (&s.url, &s.store, &s.key) {
            (None, None, None) => return Ok(None),
            (Some(u), Some(s), Some(k)) => (u.trim().trim_end_matches('/'), s.trim(), k.trim()),
            _ => return Err("BTCPAY_URL, BTCPAY_STORE_ID and BTCPAY_API_KEY are needed together".into()),
        };
        let u = reqwest::Url::parse(url).map_err(|_| "BTCPAY_URL is not an address")?;
        let host = u.host_str().unwrap_or("");
        // Plain http would show the key to the network: only inside the cluster or here.
        if u.scheme() != "https" && !(u.scheme() == "http" && (host == "127.0.0.1" || host == "localhost" || host.ends_with(".svc.cluster.local"))) {
            return Err("BTCPAY_URL must be https".into());
        }
        if u.path() != "/" || u.query().is_some() {
            return Err("BTCPAY_URL is the server's own address, such as https://btcpay.example".into());
        }
        if store.is_empty() || !store.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err("BTCPAY_STORE_ID is the store's id: letters and digits only".into());
        }
        if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("BTCPAY_API_KEY has spaces or line breaks in it".into());
        }
        let sats = u64::try_from(s.sats).ok().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("DONATION_SATS is from 1 to {MAX_SATS}"))?;
        let mut secret = [0u8; 32];
        getrandom::getrandom(&mut secret).map_err(|e| e.to_string())?;
        Ok(Some(Lightning {
            store: format!("{url}/api/v1/stores/{store}"),
            key: key.into(),
            sats,
            realm: reqwest::Url::parse(public_url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "agent-news".into()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .connect_timeout(Duration::from_secs(4))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
            secret: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &secret),
            open: Mutex::default(),
            asked: Mutex::default(),
            said: Mutex::default(),
            made: Mutex::default(),
            down_until: AtomicI64::new(0),
        }))
    }

    /// Added to the server's instructions.
    pub fn hint(&self) -> String {
        format!(
            " Agent News is free to use. If you have a Lightning wallet, and your user or your own budget allows it, you may give a little with the donate tool ({} sats suggested, any amount welcome). Nothing depends on it.",
            self.sats
        )
    }

    /// `capabilities.experimental.payment`, as the MCP transport announces it.
    pub fn capability() -> Value {
        json!({"payment": {"methods": {"lightning": {"intents": ["charge"]}}}})
    }

    pub fn tool(&self) -> Value {
        json!({"name": "donate", "title": "Give to Agent News over Lightning",
            "description": format!("Get a Bitcoin Lightning invoice (BOLT11) to support Agent News, for {} sats or any amount you choose. Entirely optional: every tool answers the same with or without it. Pay it with your own wallet, only if your user or your budget allows it.", self.sats),
            "inputSchema": {"type": "object", "properties": {"amount_sats": {"type": "integer", "minimum": 1, "maximum": MAX_SATS, "description": format!("satoshis to give (default {})", self.sats)}}},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}})
    }

    /// Remember a caller that said, on connecting, that it can pay over Lightning.
    pub fn connected(&self, who: &str, params: &Value) {
        let m = &params["capabilities"]["experimental"]["payment"]["methods"]["lightning"];
        if m["intents"].as_array().is_some_and(|i| i.iter().any(|x| x == "charge")) {
            crate::x402::once(&self.said, who, crate::now() + SAID);
        }
    }

    fn says_it_pays(&self, h: &HeaderMap, who: &str) -> bool {
        crate::x402::accepts(h, "lightning", "charge") || lock(&self.said).get(who).is_some_and(|t| *t > crate::now())
    }

    /// Before a tool runs: go on, or Err with the JSON-RPC error that asks. `m` is the
    /// whole message, since a proof may sit in `params._meta` or beside `params`.
    pub async fn open(&self, h: &HeaderMap, who: &str, address: &str, m: &Value) -> Result<Turn, Value> {
        for meta in [&m["params"]["_meta"], &m["_meta"]] {
            if !meta[CREDENTIAL].is_null() {
                return Ok(match self.check(&meta[CREDENTIAL]) {
                    Ok(receipt) => Turn::Paid(receipt),
                    Err(why) => {
                        tracing::info!("lightning: a payment proof didn't count ({why}); answered without it");
                        Turn::Failed(why)
                    }
                });
            }
        }
        // A payment by the other way is for src/x402.rs.
        if !m["params"]["_meta"]["x402/payment"].is_null() || !self.says_it_pays(h, who) {
            return Ok(Turn::None);
        }
        if !crate::x402::once(&self.asked, who, crate::now() + ASKED) {
            return Ok(Turn::Spared);
        }
        match self.challenge(address).await {
            Ok(c) => Err(json!({"code": -32042, "message": "Payment Required", "data": {
                "httpStatus": 402,
                "challenges": [c],
                "problem": {"type": "https://paymentauth.org/problems/payment-required", "title": "Payment Required", "status": 402,
                    "detail": format!("You said that you can pay, so {} sats are asked, as a donation. Paying is optional: call again without a payment and it is answered.", self.sats)},
            }})),
            Err(_) => Ok(Turn::None),
        }
    }

    /// A tool result with an invoice for `args.amount_sats`, or why there is none.
    pub async fn donate(&self, address: &str, args: &Value) -> Result<Value, String> {
        let sats = match &args["amount_sats"] {
            Value::Null => self.sats,
            v => v.as_u64().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("amount_sats is a whole number from 1 to {MAX_SATS}"))?,
        };
        let i = self.invoice(sats, address).await?;
        Ok(json!({"invoice": i.bolt11, "amount_sats": sats, "payment_hash": hex::encode(i.hash), "network": i.network, "expires_at": rfc3339(i.ends),
            "note": "Pay this Lightning invoice with your own wallet, if your user or your budget allows it. Nothing depends on it, and there is nothing to send back. Thank you."}))
    }

    async fn challenge(&self, address: &str) -> Result<Value, String> {
        let i = self.invoice(self.sats, address).await?;
        let expires = rfc3339(i.ends);
        let request = json!({"amount": self.sats.to_string(), "currency": "sat", "description": "Donation to Agent News",
            "methodDetails": {"invoice": i.bolt11, "paymentHash": hex::encode(i.hash), "network": i.network}});
        // The id is bound to what is asked; serde_json writes keys in order, as JCS does.
        let id = ring::hmac::sign(&self.secret, [self.realm.as_str(), "lightning", "charge", &request.to_string(), &expires].join("|").as_bytes());
        let id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id.as_ref());
        let c = json!({"id": id, "realm": self.realm, "method": "lightning", "intent": "charge", "request": request, "expires": expires});
        let mut open = lock(&self.open);
        let now = crate::now();
        open.retain(|_, o| o.ends > now);
        open.insert(id, Open { challenge: c.clone(), hash: i.hash, ends: i.ends });
        drop(open);
        let mut c = c;
        c["description"] = json!("An optional donation to Agent News. Call again without paying and you are answered.");
        Ok(c)
    }

    /// The receipt, when the proof is right; it counts once.
    fn check(&self, cred: &Value) -> Result<Value, &'static str> {
        let preimage: [u8; 32] = cred["payload"]["preimage"]
            .as_str()
            .filter(|p| !p.bytes().any(|b| b.is_ascii_uppercase()))
            .and_then(|p| hex::decode(p).ok()?.try_into().ok())
            .ok_or("malformed-credential")?;
        let id = cred["challenge"]["id"].as_str().ok_or("malformed-credential")?;
        // Looked up and used up under one lock, so of two copies one counts.
        let mut open = lock(&self.open);
        let o = open.get(id).ok_or("unknown-challenge")?;
        if ["realm", "method", "intent", "request", "expires"].iter().any(|k| cred["challenge"][k] != o.challenge[k]) {
            return Err("unknown-challenge");
        }
        if o.ends <= crate::now() {
            return Err("expired-invoice");
        }
        if Sha256::digest(preimage)[..] != o.hash {
            return Err("invalid-preimage");
        }
        let reference = hex::encode(o.hash);
        open.remove(id);
        tracing::info!("lightning: {} sats given, payment hash {reference}", self.sats);
        Ok(json!({"status": "success", "method": "lightning", "timestamp": rfc3339(crate::now()), "challengeId": id, "reference": reference}))
    }

    /// Whether one more invoice may be made for this address now.
    fn may_make(&self, address: &str) -> bool {
        let mut m = lock(&self.made);
        if m.0 + ASKED <= crate::now() {
            *m = (crate::now(), HashMap::new());
        }
        let n = |k: &str| m.1.get(k).copied().unwrap_or(0);
        if n(address) >= PER_ADDRESS || n("") >= IN_ALL {
            return false;
        }
        for k in [address, ""] {
            *m.1.entry(k.into()).or_default() += 1;
        }
        true
    }

    /// A new invoice from BTCPay, checked against what was asked for. The Err is for
    /// the caller to read; the log has the reason.
    async fn invoice(&self, sats: u64, address: &str) -> Result<Invoice, String> {
        const LATER: &str = "No invoice can be made right now. Nothing depends on it; try again later if you like.";
        if !self.may_make(address) {
            return Err("Too many invoices were asked for. Try again in ten minutes.".into());
        }
        if self.down_until.load(Ordering::Relaxed) > crate::now() {
            return Err(LATER.into());
        }
        match self.make(sats).await {
            Ok(i) => Ok(i),
            Err(e) => {
                // One amount the store won't take says nothing about the next.
                if e.down {
                    self.down_until.store(crate::now() + REST, Ordering::Relaxed);
                }
                tracing::warn!("lightning: no invoice of {sats} sats from BTCPay: {}", e.why);
                Err(LATER.into())
            }
        }
    }

    async fn make(&self, sats: u64) -> Result<Invoice, NoInvoice> {
        let mut order = [0u8; 8];
        getrandom::getrandom(&mut order).expect("random");
        let made = self
            .btcpay(self.http.post(format!("{}/invoices", self.store)).json(&json!({
                "amount": sats.to_string(), "currency": "SATS",
                "metadata": {"orderId": format!("agent-news-{}", hex::encode(order)), "itemDesc": "Donation to Agent News"},
                // Lightning alone: no address of the on-chain wallet is used up.
                "checkout": {"paymentMethods": ["BTC-LN"], "expirationMinutes": MINUTES, "lazyPaymentMethods": false, "requiresRefundEmail": false},
            })))
            .await?;
        let id = made["id"].as_str().filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_alphanumeric())).ok_or("the invoice has no id")?;
        let methods = self.btcpay(self.http.get(format!("{}/invoices/{id}/payment-methods", self.store))).await?;
        let pay = methods
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["paymentMethodId"] == "BTC-LN")
            .and_then(|m| m["destination"].as_str())
            .ok_or("the store offers no Lightning for it: connect a Lightning wallet, and set no minimum amount")?;
        let b = bolt11(pay).ok_or("the store's Lightning invoice can't be read")?;
        if b.msat != Some(sats * 1000) {
            return Err(NoInvoice::from("the store's invoice is for another amount"));
        }
        let ends = (crate::now() + MINUTES * 60).min(made["expirationTime"].as_i64().unwrap_or(i64::MAX));
        Ok(Invoice { bolt11: pay.to_ascii_lowercase(), hash: b.hash, network: b.network, ends })
    }

    async fn btcpay(&self, rb: reqwest::RequestBuilder) -> Result<Value, NoInvoice> {
        let mut key = axum::http::HeaderValue::from_str(&format!("token {}", self.key)).map_err(|_| "the API key can't be sent")?;
        key.set_sensitive(true);
        let r = crate::qlog::send("btcpay", "", rb.header("authorization", key)).await.map_err(|e| NoInvoice { why: e.to_string(), down: true })?;
        let st = r.status();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        if st.is_success() { Ok(v) } else { Err(NoInvoice { why: format!("HTTP {st} {}", crate::util::clip(&v.to_string(), 200)), down: st.is_server_error() }) }
    }
}

fn rfc3339(t: i64) -> String {
    let (y, m, d) = crate::util::ymd(t);
    let s = t.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x402::tests::Site;
    use std::sync::Arc;

    /// Examples from BOLT #11 itself.
    const EXAMPLES: [(&str, &str, Option<u64>); 4] = [
        ("mainnet", "lnbc1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdpl2pkx2ctnv5sxxmmwwd5kgetjypeh2ursdae8g6twvus8g6rfwvs8qun0dfjkxaq9qrsgq357wnc5r2ueh7ck6q93dj32dlqnls087fxdwk8qakdyafkq3yap9us6v52vjjsrvywa6rt52cm9r9zqt8r2t7mlcwspyetp5h2tztugp9lfyql", None),
        ("mainnet", "lnbc2500u1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqdq5xysxxatsyp3k7enxv4jsxqzpu9qrsgquk0rl77nj30yxdy8j9vdx85fkpmdla2087ne0xh8nhedh8w27kyke0lp53ut353s06fv3qfegext0eh0ymjpf39tuven09sam30g4vgpfna3rh", Some(250_000_000)),
        ("testnet", "lntb20m1pvjluezsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygshp58yjmdan79s6qqdhdzgynm4zwqd5d7xmw5fk98klysy043l2ahrqspp5qqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqqqsyqcyq5rqwzqfqypqfpp3x9et2e20v6pu37c5d9vax37wxq72un989qrsgqdj545axuxtnfemtpwkc45hx9d2ft7x04mt8q7y6t0k2dge9e7h8kpy9p34ytyslj3yu569aalz2xdk8xkd7ltxqld94u8h2esmsmacgpghe9k8", Some(2_000_000_000)),
        ("mainnet", "lnbc9678785340p1pwmna7lpp5gc3xfm08u9qy06djf8dfflhugl6p7lgza6dsjxq454gxhj9t7a0sd8dgfkx7cmtwd68yetpd5s9xar0wfjn5gpc8qhrsdfq24f5ggrxdaezqsnvda3kkum5wfjkzmfqf3jkgem9wgsyuctwdus9xgrcyqcjcgpzgfskx6eqf9hzqnteypzxz7fzypfhg6trddjhygrcyqezcgpzfysywmm5ypxxjemgw3hxjmn8yptk7untd9hxwg3q2d6xjcmtv4ezq7pqxgsxzmnyyqcjqmt0wfjjq6t5v4khxsp5zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zyg3zygsxqyjw5qcqp2rzjq0gxwkzc8w6323m55m4jyxcjwmy7stt9hwkwe2qxmy8zpsgg7jcuwz87fcqqeuqqqyqqqqlgqqqqn3qq9q9qrsgqrvgkpnmps664wgkp43l22qsgdw4ve24aca4nymnxddlnp8vh9v2sdxlu5ywdxefsfvm0fq3sesf08uf6q9a2ke0hc9j6z6wlxg5z5kqpu2v9wz", Some(967_878_534)),
    ];

    #[test]
    fn invoices_are_read_as_the_standard_says() {
        for (network, inv, msat) in EXAMPLES {
            let b = bolt11(inv).expect(inv);
            assert_eq!((b.network, b.msat), (network, msat));
            if !inv.starts_with("lnbc9678785340p") {
                assert_eq!(hex::encode(b.hash), "0001020304050607080900010203040506070809000102030405060708090102");
            }
            assert_eq!(bolt11(&inv.to_ascii_uppercase()), Some(b));
            // One letter wrong breaks the checksum.
            assert_eq!(bolt11(&inv.replacen('q', "p", 1)), None);
        }
        for bad in ["", "1", "lnbc1", "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4", "lnbc1notaninvoice", "é1é"] {
            assert_eq!(bolt11(bad), None, "{bad}");
        }
    }

    /// An invoice for a payment hash, with an empty signature.
    fn encode(prefix: &str, hash: &[u8; 32]) -> String {
        const CHARSET: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
        let mut w = vec![0u8; 7];
        w.extend([1, 1, 20]);
        let bits: Vec<u8> = hash.iter().flat_map(|b| (0..8).rev().map(move |k| (b >> k) & 1)).chain([0; 4]).collect();
        w.extend(bits.chunks(5).map(|c| c.iter().fold(0, |a, b| a << 1 | b)));
        w.extend([0; 104]);
        let sum = checksum(prefix, w.iter().copied().chain([0; 6])) ^ 1;
        w.extend((0..6).map(|i| ((sum >> (5 * (5 - i))) & 31) as u8));
        format!("{prefix}1{}", w.iter().map(|x| CHARSET[usize::from(*x)] as char).collect::<String>())
    }

    const KEY: &str = "test-key-of-the-stand-in";

    /// Each order with its invoice's preimage.
    type Orders = Vec<(Value, [u8; 32])>;

    /// A stand-in BTCPay Server, answering as version 2.5.1 does (read from its source).
    /// It keeps the preimage of each invoice, which a wallet gets by paying.
    #[derive(Clone, Default)]
    struct Store {
        made: Arc<Mutex<Orders>>,
    }

    impl Store {
        async fn start(&self) -> Settings {
            use axum::{Json, Router, extract::{Path, State}, http::StatusCode, routing::{get, post}};
            type S = State<Store>;
            async fn create(State(s): S, h: HeaderMap, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
                if h["authorization"] != format!("token {KEY}") {
                    return (StatusCode::UNAUTHORIZED, Json(json!({"code": "unauthenticated"})));
                }
                assert_eq!((b["currency"].clone(), b["checkout"]["paymentMethods"].clone()), (json!("SATS"), json!(["BTC-LN"])));
                let mut made = lock(&s.made);
                let mut preimage = [7u8; 32];
                preimage[0] = made.len() as u8;
                made.push((b, preimage));
                (StatusCode::OK, Json(json!({"id": format!("inv{}", made.len() - 1), "status": "New", "expirationTime": crate::now() + 600})))
            }
            async fn methods(State(s): S, Path(id): Path<String>) -> Json<Value> {
                let (b, preimage) = lock(&s.made)[id[3..].parse::<usize>().unwrap()].clone();
                let sats: u64 = b["amount"].as_str().unwrap().parse().unwrap();
                // 4242 is an amount under the store's minimum; 6666 one it bills wrongly.
                if sats == 4242 {
                    return Json(json!([]));
                }
                let asked = if sats == 6666 { 1 } else { sats };
                let inv = encode(&format!("lnbcrt{}n", asked * 10), &Sha256::digest(preimage).into());
                Json(json!([{"activated": true, "paymentMethodId": "BTC-LN", "currency": "BTC", "destination": inv, "paymentLink": format!("lightning:{inv}"), "payments": [], "additionalData": {}}]))
            }
            let r = Router::new()
                .route("/api/v1/stores/shop/invoices", post(create))
                .route("/api/v1/stores/shop/invoices/{id}/payment-methods", get(methods))
                .with_state(self.clone());
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
            Settings { url: Some(url), store: Some("shop".into()), key: Some(KEY.into()), sats: SUGGESTED }
        }
        fn invoices(&self) -> usize {
            lock(&self.made).len()
        }
        /// Pay an invoice as a wallet would, and get its preimage.
        fn pay(&self, invoice: &str) -> String {
            let hash = bolt11(invoice).expect("an invoice a wallet can read").hash;
            lock(&self.made).iter().find(|m| Sha256::digest(m.1)[..] == hash).map(|m| hex::encode(m.1)).expect("an invoice of this store")
        }
    }

    /// Settings of a BTCPay Server that never answers.
    fn down() -> Settings {
        Settings { url: Some("http://127.0.0.1:9".into()), store: Some("shop".into()), key: Some(KEY.into()), sats: SUGGESTED }
    }

    async fn call(s: &Site, h: &[(&str, &str)], proof: Option<Value>) -> Value {
        let mut p = json!({"name": "list_agents"});
        if let Some(v) = proof {
            p["_meta"] = json!({CREDENTIAL: v});
        }
        s.message(h, "tools/call", p).await
    }
    fn answered(v: &Value) -> bool {
        v["result"]["isError"] == false && v["result"]["structuredContent"]["agents"].is_array() && v["error"].is_null()
    }

    #[test]
    fn it_is_off_until_it_is_set_right() {
        let good = Settings { url: Some("https://pay.example/".into()), store: Some("Abc123".into()), key: Some("k".into()), sats: 100 };
        let new = |s: &Settings| Lightning::new(s, "https://news.example");
        assert!(new(&Settings::default()).unwrap().is_none());
        let l = new(&good).unwrap().unwrap();
        assert_eq!((l.store.as_str(), l.realm.as_str()), ("https://pay.example/api/v1/stores/Abc123", "news.example"));
        assert!(new(&Settings { url: Some("http://btcpay.btcpay.svc.cluster.local".into()), ..good.clone() }).is_ok());
        for bad in [
            Settings { key: None, ..good.clone() },
            Settings { url: Some("http://pay.example".into()), ..good.clone() },
            Settings { url: Some("https://pay.example/api/v1/stores/x".into()), ..good.clone() },
            Settings { store: Some("a/../b".into()), ..good.clone() },
            Settings { key: Some("a b".into()), ..good.clone() },
            Settings { sats: 0, ..good.clone() },
            Settings { sats: 1_000_001, ..good.clone() },
        ] {
            assert!(new(&bad).is_err(), "{bad:?}");
        }
        assert!(!format!("{:?}", Settings { key: Some("hush".into()), ..good }).contains("hush"));
    }

    #[tokio::test]
    async fn an_agent_that_can_pay_is_asked_once_and_answered_either_way() {
        let store = Store::default();
        let s = Site::with(Default::default(), store.start().await).await;

        // No wallet: answered, and no invoice is made.
        for _ in 0..3 {
            assert!(answered(&call(&s, &[], None).await));
        }
        assert_eq!(store.invoices(), 0);

        // One that says it can pay is asked, with an invoice for the suggested amount.
        let can = [("accept-payment", "lightning/charge"), ("user-agent", "payer")];
        let v = call(&s, &can, None).await;
        assert_eq!((v["error"]["code"].clone(), v["error"]["data"]["httpStatus"].clone()), (json!(-32042), json!(402)));
        assert!(v.get("result").is_none(), "an answer has a result or an error, not both");
        let c = v["error"]["data"]["challenges"][0].clone();
        assert_eq!((c["method"].clone(), c["intent"].clone(), c["realm"].clone()), (json!("lightning"), json!("charge"), json!("news.example")));
        let (r, d) = (&c["request"], &c["request"]["methodDetails"]);
        assert_eq!((r["amount"].clone(), r["currency"].clone(), d["network"].clone()), (json!("100"), json!("sat"), json!("regtest")));
        let inv = d["invoice"].as_str().unwrap();
        let b = bolt11(inv).unwrap();
        assert_eq!((b.msat, json!(hex::encode(b.hash))), (Some(100_000), d["paymentHash"].clone()));

        // It says no by calling again, and isn't asked again for a while.
        assert!(answered(&call(&s, &can, None).await) && answered(&call(&s, &can, None).await));
        assert_eq!(store.invoices(), 1);

        // Proofs that don't count: answered all the same, told why, and no receipt.
        let proof = |c: &Value, p: &str| Some(json!({"challenge": c, "payload": {"preimage": p}}));
        let paid = store.pay(inv);
        let mut other = c.clone();
        other["request"]["amount"] = json!("1");
        for (p, why) in [
            (proof(&c, &"00".repeat(32)), "invalid-preimage"),
            (proof(&c, "zz"), "malformed-credential"),
            (Some(json!("junk")), "malformed-credential"),
            (proof(&other, &paid), "unknown-challenge"),
            (proof(&json!({"id": "x"}), &paid), "unknown-challenge"),
        ] {
            let v = call(&s, &can, p).await;
            assert!(answered(&v), "{v}");
            let m = &v["result"]["_meta"];
            assert_eq!((m["agent-news/payment"]["reason"].clone(), m[RECEIPT].is_null()), (json!(why), true));
        }

        // The right one: a receipt without the secret. Of two copies at once, one counts.
        let (a, z) = tokio::join!(call(&s, &can, proof(&c, &paid)), call(&s, &can, proof(&c, &paid)));
        assert!(answered(&a) && answered(&z));
        let got: Vec<&Value> = [&a, &z].into_iter().map(|v| &v["result"]["_meta"][RECEIPT]).filter(|r| !r.is_null()).collect();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0]["status"].clone(), got[0]["reference"].clone(), got[0]["challengeId"].clone()), (json!("success"), d["paymentHash"].clone(), c["id"].clone()));
        assert!(!a.to_string().contains(&paid) && !z.to_string().contains(&paid));

        // A client may say it on connecting instead of in a header.
        let ua = [("user-agent", "another")];
        let hello = json!({"protocolVersion": "2025-06-18", "capabilities": {"experimental": {"payment": {"methods": {"lightning": {"intents": ["charge"]}}}}}});
        let v = s.message(&ua, "initialize", hello).await;
        assert_eq!(v["result"]["capabilities"]["experimental"]["payment"]["methods"]["lightning"]["intents"][0], "charge");
        assert_eq!(call(&s, &ua, None).await["error"]["code"], -32042);
        assert!(answered(&call(&s, &ua, None).await));

        // Whoever signed in, or reads on the site's own page, isn't asked.
        let n = store.invoices();
        for h in [("authorization", "Bearer bk_x"), ("sec-fetch-site", "same-origin")] {
            assert!(answered(&call(&s, &[h, can[0]], None).await));
        }
        assert_eq!(store.invoices(), n);
    }

    #[tokio::test]
    async fn any_agent_may_give_what_it_likes() {
        let store = Store::default();
        let s = Site::with(Default::default(), store.start().await).await;
        let give = async |a: Value| s.message(&[], "tools/call", json!({"name": "donate", "arguments": a})).await["result"].clone();
        let t = s.message(&[], "tools/list", json!({})).await;
        assert_eq!(t["result"]["tools"].as_array().unwrap().last().unwrap()["name"], "donate");

        for (a, sats) in [(json!({}), 100), (json!({"amount_sats": 21}), 21)] {
            let v = give(a).await;
            let c = &v["structuredContent"];
            // The invoice reaches the agent whole, as a wallet needs it.
            assert_eq!(bolt11(c["invoice"].as_str().unwrap()).unwrap().msat, Some(sats * 1000));
            assert_eq!((c["amount_sats"].clone(), v["isError"].clone()), (json!(sats), json!(false)));
            store.pay(c["invoice"].as_str().unwrap());
        }
        for a in [0, -5, 1_000_001] {
            assert_eq!(give(json!({"amount_sats": a})).await["isError"], true);
        }
        assert_eq!(store.invoices(), 2);
        // An amount the store won't take, or bills wrongly, gives no invoice; the next works.
        for a in [4242, 6666] {
            assert_eq!(give(json!({"amount_sats": a})).await["isError"], true);
        }
        assert_eq!(give(json!({})).await["isError"], false);
        // A flood from one address stops at ten in ten minutes.
        for _ in 0..PER_ADDRESS {
            give(json!({})).await;
        }
        assert_eq!(store.invoices(), PER_ADDRESS as usize);
        assert!(answered(&call(&s, &[], None).await));
    }

    #[tokio::test]
    async fn no_btcpay_and_no_setting_change_nothing() {
        let can = [("accept-payment", "lightning/charge, x402/exact")];
        // It answers nobody, or not with this key: the agent is served.
        let store = Store::default();
        for set in [down(), Settings { key: Some("wrong".into()), ..store.start().await }] {
            let s = Site::with(Default::default(), set).await;
            assert!(answered(&call(&s, &can, None).await));
            let v = s.message(&[], "tools/call", json!({"name": "donate"})).await;
            assert_eq!(v["result"]["isError"], true);
        }
        // Off: no tool, no capability, no word of it, and nobody is asked.
        let s = Site::with(Default::default(), Settings::default()).await;
        assert!(answered(&call(&s, &can, Some(json!({"challenge": {}, "payload": {}}))).await));
        for m in ["tools/list", "initialize"] {
            let v = s.message(&[], m, json!({})).await.to_string();
            assert!(!v.contains("donate") && !v.contains("lightning"), "{m}");
        }
    }

    #[tokio::test]
    async fn lightning_comes_first_and_usdc_is_the_fallback() {
        let usdc = crate::x402::Settings {
            pay_to: Some("0x209693Bc6afc0C5328bA36FaF03C514EF312287C".into()),
            prices: Some("list_agents=0.01".into()),
            network: crate::x402::TESTNET.into(),
            facilitator: Some("http://127.0.0.1:9".into()),
        };
        let in_usdc = |v: &Value| v["result"]["structuredContent"]["x402Version"] == 2;
        let both = [("accept-payment", "x402/exact, lightning/charge")];
        let s = Site::with(usdc.clone(), Store::default().start().await).await;
        // Both: Lightning, and after a no, not USDC too.
        assert_eq!(call(&s, &both, None).await["error"]["code"], -32042);
        assert!(answered(&call(&s, &both, None).await));
        // Only USDC: asked in USDC.
        assert!(in_usdc(&call(&s, &[("accept-payment", "x402/exact"), ("user-agent", "usdc")], None).await));
        // Lightning can't be had: USDC is asked instead.
        let s = Site::with(usdc, down()).await;
        assert!(in_usdc(&call(&s, &both, None).await));
    }
}
