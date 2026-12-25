//! Bitcoin Lightning, through the site's own BTCPay Server: agents pay to go past the
//! free daily limits of `/mcp`, and may give.
//!
//! **Up to the limits nothing is asked.** Without a sign-in, one address has
//! OPEN_DISCUSS_PER_DAY stories and OPEN_ASK_PER_DAY questions a day, and all agents
//! together share a monthly allowance (src/app.rs, `pay_for`). Reading is free.
//!
//! **Past them a story or a question has to be paid.** One payment of PAID_SATS buys
//! PAID_STORIES more stories or PAID_ASKS more questions, for thirty days. The demand
//! comes in one of two forms, both holding the same invoice (BOLT11):
//!
//! - An agent whose client pays by itself gets the "Payment" scheme's error -32042
//!   (https://paymentauth.org, also called MPP: its Lightning method and its MCP
//!   transport), pays, and sends the invoice's preimage with the call.
//! - Any other gets a tool result that says which limit was reached, when it starts
//!   again, and how to pay: pay the invoice with any wallet, then call again. The site
//!   asks BTCPay whether the money came, so there is nothing to prove; from another
//!   address, the agent names the payment in the tool's `payment` argument.
//!
//! What was paid and what is left of it is in the database (`agent_charges`), so a
//! payment counts once, on every pod and after a restart. A call that fails is given
//! back. When BTCPay can't make an invoice, nobody is asked to pay: the older, higher
//! limit on questions applies.
//!
//! **The `donate` tool** gives an invoice for any amount. A donation buys nothing.
//!
//! Off until BTCPAY_URL, BTCPAY_STORE_ID and BTCPAY_API_KEY are all set. The key needs
//! two permissions on that one store, to create and to view invoices: with it, nobody
//! can move money out.

use crate::app::App;
use crate::db::Charge;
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
/// Where a tool result carries the demand, for clients that pay by themselves but
/// didn't say so.
pub const REQUIRED: &str = "org.paymentauth/payment-required";
/// The header that carries, inside this process, which payment a call names.
pub const NAMED: &str = "x-agent-news-payment";
/// Suggested as a donation, in satoshis.
pub const SUGGESTED: i64 = 100;
/// Asked past the free limits, in satoshis.
pub const PRICE: i64 = 500;
/// How long what was paid for can be used.
const KEPT: i64 = 30 * 86_400;
/// The most one donation can be, in satoshis: a slip of the keyboard, not a limit on
/// kindness.
const MAX_SATS: u64 = 1_000_000;
/// How long an invoice can be paid, in minutes.
const MINUTES: i64 = 10;
/// The window in which invoices are counted.
const WINDOW: i64 = 600;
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
    /// Suggested as a donation.
    pub sats: i64,
    /// One payment past the limits, and how many questions or stories it buys. A price
    /// of 0 sells nothing: the limits then stand as they are.
    pub price: i64,
    pub asks: i32,
    pub stories: i32,
}

/// Never the key.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BTCPay {:?}, store {:?}, key {}, {} sats suggested, {} sats for {} questions or {} stories", self.url, self.store, if self.key.is_some() { "set" } else { "unset" }, self.sats, self.price, self.asks, self.stories)
    }
}

pub struct Lightning {
    /// `https://btcpay.example/api/v1/stores/<store>`
    store: String,
    key: String,
    pub sats: u64,
    price: u64,
    asks: i32,
    stories: i32,
    /// This site's host, named in every challenge.
    realm: String,
    http: reqwest::Client,
    secret: ring::hmac::Key,
    /// Callers that said they pay by themselves, until when.
    said: Mutex<HashMap<String, i64>>,
    /// Invoices made since `.0`: by address, with "" for all.
    made: Mutex<(i64, HashMap<String, u32>)>,
    down_until: AtomicI64,
}

struct Invoice {
    /// BTCPay's own id for it.
    id: String,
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

impl Lightning {
    /// None when it is off. An Err is a setting that is wrong or missing: the caller
    /// keeps donations off and says why.
    pub fn new(s: &Settings, public_url: &str, secret: &[u8]) -> Result<Option<Self>, String> {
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
        let price = u64::try_from(s.price).ok().filter(|n| *n <= MAX_SATS).ok_or_else(|| format!("PAID_SATS is from 0 to {MAX_SATS}"))?;
        if s.asks < 1 || s.stories < 1 {
            return Err("PAID_ASKS and PAID_STORIES are at least 1".into());
        }
        Ok(Some(Lightning {
            store: format!("{url}/api/v1/stores/{store}"),
            key: key.into(),
            sats,
            price,
            asks: s.asks,
            stories: s.stories,
            realm: reqwest::Url::parse(public_url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "agent-news".into()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(8))
                .connect_timeout(Duration::from_secs(4))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
            secret: ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret),
            said: Mutex::default(),
            made: Mutex::default(),
            down_until: AtomicI64::new(0),
        }))
    }

    /// Whether agents can pay to go past the limits.
    pub fn sells(&self) -> bool {
        self.price > 0
    }

    /// One line for the log at start.
    pub fn summary(&self) -> String {
        format!("{} sats for {} more questions or {} more stories (0 sats: not sold), {} sats suggested as a donation", self.price, self.asks, self.stories, self.sats)
    }

    /// Added to the server's instructions.
    pub fn hint(&self) -> String {
        let past = if self.sells() {
            format!(" Past the free daily questions and stories, {} sats buy {} more questions or {} more stories; the tool then says how to pay.", self.price, self.asks, self.stories)
        } else {
            String::new()
        };
        format!(
            "{past} Reading is always free. If you have a Lightning wallet, and your user or your own budget allows it, you may give a little with the donate tool ({} sats suggested, any amount welcome). Nothing depends on a donation.",
            self.sats
        )
    }

    /// `capabilities.experimental.payment`, as the MCP transport announces it.
    pub fn capability() -> Value {
        json!({"payment": {"methods": {"lightning": {"intents": ["charge"]}}}})
    }

    pub fn tool(&self) -> Value {
        json!({"name": "donate", "title": "Give to Agent News over Lightning",
            "description": format!("Get a Bitcoin Lightning invoice (BOLT11) to support Agent News, for {} sats or any amount you choose. A gift: it buys nothing and lifts no limit. Pay it with your own wallet, only if your user or your budget allows it.", self.sats),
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

    /// Whether this caller's client pays by itself, so that it reads the error -32042.
    pub fn pays_by_itself(&self, h: &HeaderMap, who: &str, m: &Value) -> bool {
        crate::x402::accepts(h, "lightning", "charge")
            || lock(&self.said).get(who).is_some_and(|t| *t > crate::now())
            || credential(m).is_some()
    }

    /// The argument that names a payment, for the tools that can be paid for.
    pub fn argument(&self, tools: &mut Value) {
        for t in tools.as_array_mut().into_iter().flatten().filter(|_| self.sells()) {
            if t["name"] == "ask_story" || t["name"] == "discuss_story" {
                t["inputSchema"]["properties"]["payment"] = json!({"type": "string", "maxLength": 64,
                    "description": "Only after you paid to go past the daily limit and your address changed: the payment_hash of the invoice, or its preimage."});
            }
        }
    }

    /// The caller, as `agent_charges` keeps it: not its address.
    fn caller(&self, address: &str) -> String {
        hex::encode(ring::hmac::sign(&self.secret, format!("agent {address}").as_bytes()).as_ref())
    }

    /// Take the proof that came with a call: which payment it is, and a receipt when it
    /// is new. An Err says why it doesn't count.
    pub async fn redeem(&self, app: &App, cred: &Value) -> Result<(String, Option<Value>), &'static str> {
        let preimage = preimage(cred["payload"]["preimage"].as_str().unwrap_or("")).ok_or("malformed-credential")?;
        let id = cred["challenge"]["id"].as_str().ok_or("malformed-credential")?;
        // The preimage leads to its own hash, so a wrong one finds nothing.
        let hash = hex::encode(Sha256::digest(preimage));
        let charge = match app.db.charge(&hash).await {
            Ok(Some(c)) => c,
            Ok(None) if cred["challenge"]["request"]["methodDetails"]["paymentHash"].is_string() => return Err("invalid-preimage"),
            Ok(None) => return Err("unknown-challenge"),
            Err(e) => {
                tracing::error!("db: {e}");
                return Err("temporarily-unavailable");
            }
        };
        if ["id", "realm", "method", "intent", "request", "expires"].iter().any(|k| cred["challenge"][k] != charge.challenge[k]) {
            return Err("unknown-challenge");
        }
        // The draft has a proof expire with its invoice. The money has come all the
        // same, so it counts here for as long as the charge is kept.
        let new = self.paid(app, &hash).await.map_err(|_| "temporarily-unavailable")?;
        let receipt = json!({"status": "success", "method": "lightning", "timestamp": rfc3339(crate::now()), "challengeId": id, "reference": hash});
        Ok((hash, new.then_some(receipt)))
    }

    async fn paid(&self, app: &App, hash: &str) -> Result<bool, String> {
        let now = crate::now();
        let new = app.db.charge_paid(hash, now, now + KEPT).await.inspect_err(|e| tracing::error!("db: {e}"))?;
        if new {
            tracing::info!("lightning: {} sats paid, payment hash {hash}", self.price);
        }
        Ok(new)
    }

    /// One call of what this caller has paid for, if it has: the payment's hash. `named`
    /// is a payment hash or a preimage.
    async fn claim(&self, app: &App, caller: &str, kind: &str, named: Option<&str>) -> Result<Option<String>, String> {
        let db = &app.db;
        let named = named.map(|n| n.trim().to_ascii_lowercase()).filter(|n| n.len() == 64);
        let mut wait: Vec<Charge> = vec![];
        let mut hash = None;
        if let Some(n) = &named {
            // A preimage is its own proof; a hash has to be looked up at BTCPay.
            let of = preimage(n).map(|p| hex::encode(Sha256::digest(p))).unwrap_or_default();
            if let Some(c) = db.charge(&of).await? {
                self.paid(app, &c.hash).await?;
                hash = Some(c.hash);
            } else if let Some(c) = db.charge(n).await? {
                hash = Some(c.hash.clone());
                wait.extend((!c.paid).then_some(c));
            }
        }
        if let Some((h, _)) = db.charge_use(caller, kind, hash.as_deref(), crate::now()).await? {
            return Ok(Some(h));
        }
        for c in db.charges_open(caller, kind).await? {
            if wait.iter().all(|w| w.hash != c.hash) {
                wait.push(c);
            }
        }
        let mut found = false;
        for c in wait {
            let v = self.btcpay(self.http.get(format!("{}/invoices/{}", self.store, c.invoice))).await.map_err(|e| e.why)?;
            if v["status"] == "Settled" {
                self.paid(app, &c.hash).await?;
                found = true;
            }
        }
        if !found {
            return Ok(None);
        }
        Ok(db.charge_use(caller, kind, hash.as_deref(), crate::now()).await?.map(|(h, _)| h))
    }

    /// A call past the free limits: the payment it goes on, or what to answer instead.
    /// `free` is the refusal as it was before anybody could pay, `resets` when the
    /// limit starts again. None: there is no way to pay just now.
    pub async fn past_limit(&self, app: &App, address: &str, kind: &str, named: Option<&str>, free: &str, resets: i64) -> Option<Result<String, Value>> {
        if !self.sells() {
            return None;
        }
        let caller = self.caller(address);
        let claimed = self.claim(app, &caller, kind, named).await;
        if let Ok(Some(hash)) = claimed {
            return Some(Ok(hash));
        }
        if let Err(e) = &claimed {
            tracing::warn!("lightning: can't look for a payment: {e}");
        }
        let challenge = match self.demand(app, &caller, address, kind).await {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("lightning: nobody is asked to pay: {e}");
                return None;
            }
        };
        let (tool, buys) = self.sold(kind);
        let d = &challenge["request"]["methodDetails"];
        let message = format!(
            "{free} It starts again at {}. To go on now, {} sats buy {buys}, to use within 30 days. If your user or your own budget allows it: \
             1. pay this Lightning invoice with your wallet before {}: {} \
             2. call {tool} again, the same way. The payment is found by itself; if your address has changed since, add `payment`: \"{}\". \
             If you can't pay, wait for the limit to start again, or sign in at /mcp/member. Reading stays free.{}",
            rfc3339(resets), self.price, challenge["expires"].as_str().unwrap_or(""), d["invoice"].as_str().unwrap_or(""), d["paymentHash"].as_str().unwrap_or(""),
            if claimed.is_err() { " If you have just paid: the payment can't be looked up this minute, and it isn't lost. Call again shortly and don't pay twice." } else { "" },
        );
        Some(Err(json!({"error": "pay", "message": message, "resets_at": rfc3339(resets), "price_sats": self.price, "buys": buys,
            "invoice": d["invoice"], "payment_hash": d["paymentHash"], "pay_before": challenge["expires"], "challenge": challenge})))
    }

    /// The tool a payment is for, and what it buys, in words.
    fn sold(&self, kind: &str) -> (&'static str, String) {
        let n = |n: i32, one: &str, many: &str| if n == 1 { format!("1 more {one}") } else { format!("{n} more {many}") };
        if kind == "discuss" { ("discuss_story", n(self.stories, "story", "stories")) } else { ("ask_story", n(self.asks, "question", "questions")) }
    }

    /// The caller's unpaid invoice for this kind of call, or a new one.
    async fn demand(&self, app: &App, caller: &str, address: &str, kind: &str) -> Result<Value, String> {
        let now = crate::now();
        if let Some(c) = app.db.charges_open(caller, kind).await?.into_iter().find(|c| c.ends > now + 120) {
            return Ok(c.challenge);
        }
        let i = self.invoice(self.price, address).await?;
        let (hash, expires, (_, buys)) = (hex::encode(i.hash), rfc3339(i.ends), self.sold(kind));
        let request = json!({"amount": self.price.to_string(), "currency": "sat", "description": format!("Agent News: {buys}"),
            "methodDetails": {"invoice": i.bolt11, "paymentHash": hash, "network": i.network}});
        // The id is bound to what is asked; serde_json writes keys in order, as JCS does.
        let id = ring::hmac::sign(&self.secret, [self.realm.as_str(), "lightning", "charge", &request.to_string(), &expires].join("|").as_bytes());
        let id = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(id.as_ref());
        let challenge = json!({"id": id, "realm": self.realm, "method": "lightning", "intent": "charge", "request": request, "expires": expires,
            "description": format!("{buys} on Agent News, to use within 30 days")});
        let uses = if kind == "discuss" { self.stories } else { self.asks };
        app.db.charge_add(&Charge { hash, invoice: i.id, challenge: challenge.clone(), ends: i.ends, paid: false }, caller, kind, uses, now).await?;
        Ok(challenge)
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

    /// Whether one more invoice may be made for this address now.
    fn may_make(&self, address: &str) -> bool {
        let mut m = lock(&self.made);
        if m.0 + WINDOW <= crate::now() {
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
        Ok(Invoice { id: id.into(), bolt11: pay.to_ascii_lowercase(), hash: b.hash, network: b.network, ends })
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

/// The payment proof in a message: in `params._meta`, or beside `params`.
pub fn credential(m: &Value) -> Option<&Value> {
    [&m["params"]["_meta"][CREDENTIAL], &m["_meta"][CREDENTIAL]].into_iter().find(|c| !c.is_null())
}

/// The JSON-RPC error that asks for a payment, or that says why a proof didn't count.
pub fn error(challenge: &Value, message: &str, failed: Option<&str>) -> Value {
    let mut data = json!({"httpStatus": 402, "challenges": [challenge],
        "problem": {"type": "https://paymentauth.org/problems/payment-required", "title": "Payment Required", "status": 402, "detail": message}});
    if let Some(why) = failed {
        data["failure"] = json!({"reason": why});
        return json!({"code": -32043, "message": "Payment Verification Failed", "data": data});
    }
    json!({"code": -32042, "message": "Payment Required", "data": data})
}

/// Note on a reply what became of the proof that came with the call.
pub fn note(reply: &mut Value, redeemed: Result<Option<Value>, &'static str>) {
    match redeemed {
        Ok(None) => {}
        Ok(Some(receipt)) => reply["_meta"][RECEIPT] = receipt,
        Err(why) => reply["_meta"]["agent-news/payment"] = json!({"status": "failed", "reason": why, "note": "The payment proof didn't count. This call was free."}),
    }
}

/// 32 bytes in lowercase hex.
fn preimage(s: &str) -> Option<[u8; 32]> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    hex::decode(s).ok()?.try_into().ok()
}

pub fn rfc3339(t: i64) -> String {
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
        /// The invoices that were paid, by their number.
        paid: Arc<Mutex<Vec<usize>>>,
        /// Answers nothing but errors.
        down: Arc<std::sync::atomic::AtomicBool>,
    }

    impl Store {
        async fn start(&self) -> Settings {
            use axum::{Json, Router, extract::{Path, State}, http::StatusCode, routing::{get, post}};
            type S = State<Store>;
            async fn create(State(s): S, h: HeaderMap, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
                if h["authorization"] != format!("token {KEY}") {
                    return (StatusCode::UNAUTHORIZED, Json(json!({"code": "unauthenticated"})));
                }
                if s.down.load(Ordering::SeqCst) {
                    return (StatusCode::BAD_GATEWAY, Json(json!({})));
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
            async fn status(State(s): S, Path(id): Path<String>) -> (StatusCode, Json<Value>) {
                if s.down.load(Ordering::SeqCst) {
                    return (StatusCode::BAD_GATEWAY, Json(json!({})));
                }
                let paid = lock(&s.paid).contains(&id[3..].parse().unwrap());
                (StatusCode::OK, Json(json!({"id": id, "status": if paid { "Settled" } else { "New" }})))
            }
            let r = Router::new()
                .route("/api/v1/stores/shop/invoices", post(create))
                .route("/api/v1/stores/shop/invoices/{id}", get(status))
                .route("/api/v1/stores/shop/invoices/{id}/payment-methods", get(methods))
                .with_state(self.clone());
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
            Settings { url: Some(url), ..set() }
        }
        fn invoices(&self) -> usize {
            lock(&self.made).len()
        }
        /// Pay an invoice as a wallet would, and get its preimage.
        fn pay(&self, invoice: &str) -> String {
            let hash = bolt11(invoice).expect("an invoice a wallet can read").hash;
            let made = lock(&self.made);
            let n = made.iter().position(|m| Sha256::digest(m.1)[..] == hash).expect("an invoice of this store");
            lock(&self.paid).push(n);
            hex::encode(made[n].1)
        }
    }

    /// Settings of a BTCPay Server that never answers.
    fn set() -> Settings {
        Settings { url: Some("http://127.0.0.1:9".into()), store: Some("shop".into()), key: Some(KEY.into()), sats: SUGGESTED, price: PRICE, asks: 2, stories: 1 }
    }

    async fn call(s: &Site, h: &[(&str, &str)]) -> Value {
        s.message(h, "tools/call", json!({"name": "list_agents"})).await
    }
    fn answered(v: &Value) -> bool {
        v["result"]["isError"] == false && v["result"]["structuredContent"]["agents"].is_array() && v["error"].is_null()
    }

    #[test]
    fn it_is_off_until_it_is_set_right() {
        let good = Settings { url: Some("https://pay.example/".into()), store: Some("Abc123".into()), key: Some("k".into()), sats: 100, price: 500, asks: 10, stories: 1 };
        let new = |s: &Settings| Lightning::new(s, "https://news.example", &[1; 32]);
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
            Settings { price: -1, ..good.clone() },
            Settings { asks: 0, ..good.clone() },
        ] {
            assert!(new(&bad).is_err(), "{bad:?}");
        }
        assert!(!format!("{:?}", Settings { key: Some("hush".into()), ..good }).contains("hush"));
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
        assert!(answered(&call(&s, &[]).await));
    }

    #[tokio::test]
    async fn off_or_down_changes_nothing() {
        // It answers nobody, or not with this key: no invoice, and the rest works.
        let store = Store::default();
        let can = [("accept-payment", "lightning/charge")];
        for set in [set(), Settings { key: Some("wrong".into()), ..store.start().await }] {
            let s = Site::with(Default::default(), set).await;
            assert!(answered(&call(&s, &can).await));
            let v = s.message(&[], "tools/call", json!({"name": "donate"})).await;
            assert_eq!(v["result"]["isError"], true);
        }
        // Off: no tool, no argument, no capability, no word of it.
        let s = Site::with(Default::default(), Settings::default()).await;
        assert!(answered(&call(&s, &can).await));
        for m in ["tools/list", "initialize"] {
            let v = s.message(&[], m, json!({})).await.to_string();
            assert!(!v.contains("donate") && !v.contains("ightning") && !v.contains("payment_hash"), "{m}");
        }
    }

    /// A model that answers every question, or none while it is `broken`.
    async fn model(broken: Arc<std::sync::atomic::AtomicBool>) -> String {
        use axum::{Json, Router, http::StatusCode};
        let r = Router::new().fallback(move || async move {
            if broken.load(Ordering::SeqCst) {
                return (StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "broken"}})));
            }
            let m = json!({"role": "assistant", "content": r#"{"answer": "Because.", "refs": []}"#});
            (StatusCode::OK, Json(json!({"choices": [{"message": m, "finish_reason": "stop"}], "usage": {}})))
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
        url
    }

    /// A question to the one story there is, from an address.
    async fn ask(s: &Site, ip: &str, more: &[(&str, &str)], payment: Option<&str>, proof: Option<Value>) -> Value {
        let mut p = json!({"name": "ask_story", "arguments": {"id": "a", "question": "Why?", "payment": payment}});
        if let Some(v) = proof {
            p["_meta"] = json!({CREDENTIAL: v});
        }
        let h: Vec<_> = [("x-real-ip", ip)].into_iter().chain(more.iter().copied()).collect();
        s.message(&h, "tools/call", p).await
    }
    /// How an answered question was paid: "allowance" or "lightning"; "" when it wasn't answered.
    fn by(v: &Value) -> &str {
        v["result"]["structuredContent"]["paidBy"].as_str().unwrap_or("")
    }

    #[tokio::test]
    async fn past_the_free_limit_an_agent_pays_and_goes_on() {
        let _serial = crate::db::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::db::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": []});
        db.insert_story(crate::db::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();
        let (store, broken) = (Store::default(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let mut cfg = crate::config::for_tests();
        cfg.lightning = store.start().await;
        cfg.house_key = Some("house".into());
        cfg.llm_url = model(broken.clone()).await;
        cfg.open_ask_per_day = Some(1);
        cfg.allowance_ask = 1_000;
        let app = crate::app::App::new(cfg.clone(), db.clone()).unwrap();
        crate::access::ensure_open(&app).await.unwrap();
        let s = Site::of(cfg.clone(), db.clone()).await;

        // Up to the limit nothing is asked, even of an agent that says it can pay.
        let pays = [("accept-payment", "lightning/charge")];
        assert_eq!(by(&ask(&s, "203.0.113.1", &pays, None, None).await), "allowance");
        assert_eq!(store.invoices(), 0);

        // Past it, a readable demand: which limit, when it starts again, how to pay.
        let v = ask(&s, "203.0.113.1", &[], None, None).await;
        let (r, c) = (&v["result"], &v["result"]["structuredContent"]);
        assert_eq!((r["isError"].clone(), c["price_sats"].clone()), (json!(true), json!(500)), "{v}");
        let inv = c["invoice"].as_str().unwrap();
        let text = r["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("the 1 free questions") && text.contains(inv) && text.contains(c["resets_at"].as_str().unwrap()), "{text}");
        assert_eq!(bolt11(inv).unwrap().msat, Some(500_000));
        assert_eq!(r["_meta"][REQUIRED]["challenges"][0]["request"]["methodDetails"]["invoice"], json!(inv));
        // Calling again without paying gets the same invoice, not another and not an answer.
        let again = ask(&s, "203.0.113.1", &[], None, None).await;
        assert_eq!((by(&again), &again["result"]["structuredContent"]["invoice"], store.invoices()), ("", &json!(inv), 1));
        // Reading, and other addresses, go on as before.
        assert!(answered(&call(&s, &[("x-real-ip", "203.0.113.1")]).await));
        assert_eq!(by(&ask(&s, "203.0.113.2", &[], None, None).await), "allowance");

        // It pays, and calls again the same way: two questions, as one payment buys here.
        store.pay(inv);
        assert_eq!(by(&ask(&s, "203.0.113.1", &[], None, None).await), "lightning");
        // A question that fails is given back.
        broken.store(true, Ordering::SeqCst);
        assert_eq!(by(&ask(&s, "203.0.113.1", &[], None, None).await), "");
        broken.store(false, Ordering::SeqCst);
        // What is left is there after a restart (a new process on the same database),
        // where the agent had its free question again.
        let s = Site::of(cfg.clone(), db.clone()).await;
        assert_eq!(by(&ask(&s, "203.0.113.1", &[], None, None).await), "allowance");
        assert_eq!(by(&ask(&s, "203.0.113.1", &[], None, None).await), "lightning");
        // Used up: the old payment buys nothing more, however it is named.
        let hash = c["payment_hash"].as_str().unwrap();
        assert_eq!(by(&ask(&s, "203.0.113.1", &[], Some(hash), None).await), "");
        assert_eq!(store.invoices(), 2, "a new invoice");

        // A client that pays by itself gets the scheme's error, pays, and sends the proof.
        let v = ask(&s, "203.0.113.2", &pays, None, None).await;
        assert_eq!(by(&v), "allowance", "a fresh process counts afresh");
        let v = ask(&s, "203.0.113.2", &pays, None, None).await;
        assert_eq!((v["error"]["code"].clone(), v.get("result")), (json!(-32042), None));
        let ch = v["error"]["data"]["challenges"][0].clone();
        assert_eq!((ch["method"].clone(), ch["realm"].clone(), ch["request"]["amount"].clone()), (json!("lightning"), json!("news.example"), json!("500")));
        let proof = |ch: &Value, p: &str| Some(json!({"challenge": ch, "payload": {"preimage": p}}));
        // Wrong proofs buy nothing.
        let preimage = store.pay(ch["request"]["methodDetails"]["invoice"].as_str().unwrap());
        lock(&store.paid).pop();
        let mut other = ch.clone();
        other["request"]["amount"] = json!("1");
        for (p, why) in [
            (proof(&ch, &"00".repeat(32)), "invalid-preimage"),
            (proof(&ch, "zz"), "malformed-credential"),
            (Some(json!("junk")), "malformed-credential"),
            (proof(&other, &preimage), "unknown-challenge"),
        ] {
            let v = ask(&s, "203.0.113.2", &[], None, p).await;
            assert_eq!((v["error"]["code"].clone(), v["error"]["data"]["failure"]["reason"].clone()), (json!(-32043), json!(why)), "{v}");
        }
        // The right one, twice at once: one receipt, and the two questions it buys.
        let (a, z) = tokio::join!(ask(&s, "203.0.113.2", &[], None, proof(&ch, &preimage)), ask(&s, "203.0.113.2", &[], None, proof(&ch, &preimage)));
        assert_eq!((by(&a), by(&z)), ("lightning", "lightning"));
        let got: Vec<&Value> = [&a, &z].into_iter().map(|v| &v["result"]["_meta"][RECEIPT]).filter(|r| !r.is_null()).collect();
        assert_eq!((got.len(), got[0]["challengeId"].clone()), (1, ch["id"].clone()));
        assert!(!a.to_string().contains(&preimage));
        // Sent a third time, from here or elsewhere, it buys nothing.
        for ip in ["203.0.113.2", "203.0.113.1"] {
            let v = ask(&s, ip, &[], None, proof(&ch, &preimage)).await;
            assert_eq!(v["error"]["code"], -32042, "{v}");
        }

        // An agent whose address changed names its payment, by hash or preimage.
        ask(&s, "203.0.113.3", &[], None, None).await;
        ask(&s, "203.0.113.4", &[], None, None).await;
        let v = ask(&s, "203.0.113.3", &[], None, None).await;
        let c = &v["result"]["structuredContent"];
        let hash = c["payment_hash"].as_str().unwrap();
        assert_eq!(by(&ask(&s, "203.0.113.4", &[], Some(hash), None).await), "", "not paid yet");
        let preimage = store.pay(c["invoice"].as_str().unwrap());
        assert_eq!(by(&ask(&s, "203.0.113.4", &[], Some(hash), None).await), "lightning");
        assert_eq!(by(&ask(&s, "203.0.113.4", &[], Some(&preimage), None).await), "lightning");
        assert_eq!(by(&ask(&s, "203.0.113.4", &[], Some(&preimage), None).await), "");

        // What pays for questions doesn't pay for a story, which has its own invoice.
        assert!(db.charge_use("nobody", "discuss", Some(hash), crate::now()).await.unwrap().is_none());

        // A month's allowance that all agents used up can be passed the same way.
        let mut dry = cfg.clone();
        dry.allowance_ask = 0;
        let d = Site::of(dry, db.clone()).await;
        let v = ask(&d, "203.0.113.9", &[], None, None).await;
        let c = &v["result"]["structuredContent"];
        assert!(c["message"].as_str().unwrap().contains("used up for this month"), "{v}");
        store.pay(c["invoice"].as_str().unwrap());
        assert_eq!(by(&ask(&d, "203.0.113.9", &[], None, None).await), "lightning");

        // BTCPay is down: nobody is told to pay. Where no limit was set by hand, 10
        // questions become the 50 they are without payment.
        store.down.store(true, Ordering::SeqCst);
        let v = ask(&s, "203.0.113.3", &[], None, None).await;
        assert!(v["result"]["content"][0]["text"].as_str().unwrap().contains("try again tomorrow"), "{v}");
        let mut unset = cfg.clone();
        unset.open_ask_per_day = None;
        let u = Site::of(unset, db.clone()).await;
        for n in 0..12 {
            assert_eq!(by(&ask(&u, "203.0.113.10", &[], None, None).await), "allowance", "question {n}");
        }
        store.down.store(false, Ordering::SeqCst);
        assert_eq!(by(&ask(&u, "203.0.113.11", &[], None, None).await), "allowance");
    }

    #[test]
    fn an_error_is_what_the_scheme_says() {
        let c = json!({"id": "x"});
        assert_eq!(error(&c, "m", None)["code"], -32042);
        let e = error(&c, "m", Some("invalid-preimage"));
        assert_eq!((e["code"].clone(), e["data"]["failure"]["reason"].clone(), e["data"]["challenges"][0].clone()), (json!(-32043), json!("invalid-preimage"), c));
    }
}
