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
//! The invoices, the proofs and the BTCPay client are the mcp-open-access crate's. This
//! file gives it the site's settings, prices and database, and says it all in the
//! site's words.
//!
//! **The `donate` tool** gives an invoice for any amount. A donation buys nothing.
//!
//! Off until BTCPAY_URL, BTCPAY_STORE_ID and BTCPAY_API_KEY are all set. The key needs
//! two permissions on that one store, to create and to view invoices: with it, nobody
//! can move money out.

use crate::storage::Db;
use axum::http::HeaderMap;
use mcp_open_access::BoxFuture;
use mcp_open_access::payment::{BtcPay, BtcPayError, Call, Charge, Gate, NoBill, Offer, Past, RECEIPT, Redeemed, Store, rfc3339};
pub use mcp_open_access::payment::{REQUIRED, credential, error};
use serde_json::{Value, json};

/// The header that carries, inside this process, which payment a call names.
pub const NAMED: &str = "x-agent-news-payment";
/// Suggested as a donation, in satoshis.
pub const SUGGESTED: i64 = 100;
/// Asked past the free limits, in satoshis.
pub const PRICE: i64 = 500;
/// The most one donation can be, in satoshis: a slip of the keyboard, not a limit on
/// kindness.
const MAX_SATS: u64 = 1_000_000;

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
/// "1 more story", "10 more questions".
fn more(n: u32, one: &str, many: &str) -> String {
    if n == 1 { format!("1 more {one}") } else { format!("{n} more {many}") }
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "BTCPay {:?}, store {:?}, key {}, {} sats suggested, {} sats for {} questions or {} stories", self.url, self.store, if self.key.is_some() { "set" } else { "unset" }, self.sats, self.price, self.asks, self.stories)
    }
}

/// The tool that a kind of charge (`agent_charges.kind`) pays for, and back.
fn tool(kind: &str) -> &'static str {
    if kind == "discuss" { "discuss_story" } else { "ask_story" }
}
fn kind(tool: &str) -> &'static str {
    if tool == "discuss_story" { "discuss" } else { "ask" }
}

/// What was asked and paid, in the database (agent_charges).
struct Charges(Db);

impl Store for Charges {
    fn add<'a>(&'a self, c: &'a Charge, now: i64) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.charge_add(c, kind(&c.item), now))
    }
    fn get<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, Result<Option<Charge>, String>> {
        Box::pin(async move { Ok(self.0.charge(hash).await?.map(named)) })
    }
    fn unpaid<'a>(&'a self, caller: &'a str, item: &'a str) -> BoxFuture<'a, Result<Vec<Charge>, String>> {
        Box::pin(async move { Ok(self.0.charges_open(caller, kind(item)).await?.into_iter().map(named).collect()) })
    }
    fn paid<'a>(&'a self, hash: &'a str, now: i64, until: i64) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(self.0.charge_paid(hash, now, until))
    }
    fn take<'a>(&'a self, caller: &'a str, item: &'a str, named: Option<&'a str>, now: i64) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move { Ok(self.0.charge_use(caller, kind(item), named, now).await?.map(|(hash, _)| hash)) })
    }
    fn give_back<'a>(&'a self, hash: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(self.0.charge_give_back(hash))
    }
}

/// A charge of the database, whose item is its kind, with its tool's name.
fn named(mut c: Charge) -> Charge {
    c.item = tool(&c.item).into();
    c
}

pub struct Lightning {
    gate: Gate,
    pub sats: u64,
    price: u64,
    asks: u32,
    stories: u32,
}

impl Lightning {
    /// None when it is off. An Err is a setting that is wrong or missing: the caller
    /// keeps donations off and says why.
    pub fn new(s: &Settings, public_url: &str, secret: &[u8], db: Db) -> Result<Option<Self>, String> {
        let (url, store, key) = match (&s.url, &s.store, &s.key) {
            (None, None, None) => return Ok(None),
            (Some(u), Some(s), Some(k)) => (u, s, k),
            _ => return Err("BTCPAY_URL, BTCPAY_STORE_ID and BTCPAY_API_KEY are needed together".into()),
        };
        let wallet = BtcPay::new(url, store, key).map_err(|e| {
            let name = match e {
                BtcPayError::Store => "BTCPAY_STORE_ID",
                BtcPayError::Key => "BTCPAY_API_KEY",
                _ => "BTCPAY_URL",
            };
            format!("{name}: {e}")
        })?;
        // Logged as every request is (src/qlog.rs).
        let wallet = wallet.orders("agent-news").send_with(|rb| Box::pin(crate::qlog::send("btcpay", "", rb)));
        let sats = u64::try_from(s.sats).ok().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("DONATION_SATS is from 1 to {MAX_SATS}"))?;
        let price = u64::try_from(s.price).ok().filter(|n| *n <= MAX_SATS).ok_or_else(|| format!("PAID_SATS is from 0 to {MAX_SATS}"))?;
        let count = |n: i32| u32::try_from(n).ok().filter(|n| *n > 0).ok_or("PAID_ASKS and PAID_STORIES are at least 1");
        let (asks, stories) = (count(s.asks)?, count(s.stories)?);
        let realm = reqwest::Url::parse(public_url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "agent-news".into());
        // The free ones are counted by the site itself (pay_for in src/app.rs).
        let offer = |uses, buys| Offer { free: Some(0), sats: price, uses, buys };
        let gate = Gate::new("Agent News", &realm, secret, wallet, Charges(db))
            .offer("ask_story", offer(asks, more(asks, "question", "questions")))
            .offer("discuss_story", offer(stories, more(stories, "story", "stories")));
        Ok(Some(Lightning { gate, sats, price, asks, stories }))
    }

    /// Whether agents can pay to go past the limits.
    pub fn sells(&self) -> bool {
        self.price > 0
    }

    /// One line for the log at start.
    pub fn summary(&self) -> String {
        format!("{} sats for {} or {} (0 sats: not sold), {} sats suggested as a donation", self.price, more(self.asks, "question", "questions"), more(self.stories, "story", "stories"), self.sats)
    }

    /// Added to the server's instructions.
    pub fn hint(&self) -> String {
        let past = if self.sells() {
            format!(" Past the free daily questions and stories, {} {} or {}; the tool then says how to pay.", if self.price == 1 { "1 sat buys".into() } else { format!("{} sats buy", self.price) }, more(self.asks, "question", "questions"), more(self.stories, "story", "stories"))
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
        Gate::capability()
    }

    pub fn tool(&self) -> Value {
        json!({"name": "donate", "title": "Give to Agent News over Lightning",
            "description": format!("Get a Bitcoin Lightning invoice (BOLT11) to support Agent News, for {} sats or any amount you choose. A gift: it buys nothing and lifts no limit. Pay it with your own wallet, only if your user or your budget allows it.", self.sats),
            "inputSchema": {"type": "object", "properties": {"amount_sats": {"type": "integer", "minimum": 1, "maximum": MAX_SATS, "description": format!("satoshis to give (default {})", self.sats)}}},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true}})
    }

    /// Remember a caller that said, on connecting, that it can pay over Lightning.
    pub fn connected(&self, who: &str, params: &Value) {
        self.gate.connected(who, params);
    }

    /// Whether this caller's client pays by itself, so that it reads the error -32042.
    pub fn pays_by_itself(&self, h: &HeaderMap, who: &str, m: &Value) -> bool {
        self.gate.pays_by_itself(&Call { caller: who, headers: h, message: m })
    }

    /// The argument that names a payment, for the tools that can be paid for.
    pub fn argument(&self, tools: &mut Value) {
        self.gate.list(tools);
        // Asking an agent counts as a question, and is paid as one.
        let list = tools.as_array().into_iter().flatten();
        let asks = list.clone().find(|t| t["name"] == "ask_story").map(|t| t["inputSchema"]["properties"]["payment"].clone());
        if let Some(p) = asks.filter(Value::is_object) {
            for t in tools.as_array_mut().into_iter().flatten().filter(|t| t["name"] == "ask_agent") {
                t["inputSchema"]["properties"]["payment"] = p.clone();
            }
        }
    }

    /// Take the proof that came with a call: which payment it is, and a receipt when it
    /// is new. An Err says why it doesn't count.
    pub async fn redeem(&self, cred: &Value) -> Result<Redeemed, &'static str> {
        self.gate.redeem(cred).await
    }

    /// A call past the free limits: the payment it goes on, or what to answer instead.
    /// `free` is the refusal as it was before anybody could pay, `resets` when the
    /// limit starts again. None: there is no way to pay just now.
    pub async fn past_limit(&self, address: &str, kind: &str, named: Option<&str>, free: &str, resets: i64) -> Option<Result<String, Value>> {
        match self.gate.past_limit(address, tool(kind), named).await {
            Past::Paid(hash) => Some(Ok(hash)),
            Past::Ask(d) => {
                let message = d.message(free, resets, "wait for the limit to start again, or sign in at /mcp/member. Reading stays free.");
                let mut v = d.details(&message, resets);
                v["challenge"] = d.challenge;
                Some(Err(v))
            }
            Past::Unavailable => None,
        }
    }

    /// A tool result with an invoice for `args.amount_sats`, or why there is none.
    pub async fn donate(&self, address: &str, args: &Value) -> Result<Value, String> {
        let sats = match &args["amount_sats"] {
            Value::Null => self.sats,
            v => v.as_u64().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("amount_sats is a whole number from 1 to {MAX_SATS}"))?,
        };
        let b = self.gate.bill(sats, address, "Donation to Agent News").await.map_err(|e| match e {
            NoBill::Unavailable => "No invoice can be made right now. Nothing depends on it; try again later if you like.".into(),
            NoBill::TooMany => e.to_string(),
        })?;
        Ok(json!({"invoice": b.bolt11, "amount_sats": sats, "payment_hash": b.hash, "network": b.network, "expires_at": rfc3339(b.ends),
            "note": "Pay this Lightning invoice with your own wallet, if your user or your budget allows it. Nothing depends on it, and there is nothing to send back. Thank you."}))
    }
}

/// Note on a reply what became of the proof that came with the call.
pub fn note(reply: &mut Value, redeemed: Result<Option<Value>, &'static str>) {
    match redeemed {
        Ok(None) => {}
        Ok(Some(receipt)) => reply["_meta"][RECEIPT] = receipt,
        Err(why) => reply["_meta"]["agent-news/payment"] = json!({"status": "failed", "reason": why, "note": "The payment proof didn't count. This call was free."}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcp_open_access::payment::{Bolt11, CREDENTIAL};
    use sha2::{Digest, Sha256};
    use crate::mcp::x402::tests::Site;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// bech32's checksum over the prefix and the data.
    fn checksum(hrp: &str, words: impl Iterator<Item = u8>) -> u32 {
        let hrp = || hrp.bytes();
        hrp().map(|b| b >> 5).chain([0]).chain(hrp().map(|b| b & 31)).chain(words).fold(1u32, |c, v| {
            let g = [0x3b6a57b2u32, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
            g.iter().enumerate().fold(((c & 0x1ff_ffff) << 5) ^ u32::from(v), |n, (i, g)| if (c >> 25 >> i) & 1 == 1 { n ^ g } else { n })
        })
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
            let hash = Bolt11::parse(invoice).expect("an invoice a wallet can read").hash;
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

    #[tokio::test]
    async fn it_is_off_until_it_is_set_right() {
        let good = Settings { url: Some("https://pay.example/".into()), store: Some("Abc123".into()), key: Some("k".into()), sats: 100, price: 500, asks: 10, stories: 1 };
        let db = crate::storage::Db::connect(&crate::config::for_tests().database_url, 1).await.unwrap();
        let new = |s: &Settings| Lightning::new(s, "https://news.example", &[1; 32], db.clone());
        assert!(new(&Settings::default()).unwrap().is_none());
        let l = new(&good).unwrap().unwrap();
        assert!(format!("{:?}", l.gate).contains("news.example"));
        // What agents read in llms.txt and the MCP instructions: "1 more story".
        assert!(l.hint().contains("500 sats buy 10 more questions or 1 more story;"), "{}", l.hint());
        assert!(l.summary().contains("10 more questions or 1 more story "));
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
            assert_eq!(Bolt11::parse(c["invoice"].as_str().unwrap()).unwrap().msat, Some(sats * 1000));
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
        for _ in 0..10 {
            give(json!({})).await;
        }
        assert_eq!(store.invoices(), 10);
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

    /// PAYMENT_TEST is off, as by default: with a store, a mint and a price set, nobody is
    /// asked for money, no page names a price, and only floods are stopped.
    #[tokio::test]
    async fn with_the_payment_test_off_all_is_free() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": [], "happened": [{"text": "x"}]});
        db.insert_story(crate::storage::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();
        let (store, broken) = (Store::default(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let mut cfg = crate::config::for_tests();
        assert!(!cfg.payment_test, "off by default");
        cfg.lightning = store.start().await;
        cfg.x402.pay_to = Some("0x209693Bc6afc0C5328bA36FaF03C514EF312287C".into());
        cfg.payment402.cashu_mints = vec!["https://mint.example".into()];
        cfg.house_key = Some("house".into());
        cfg.llm_url = model(broken).await;
        // The month's allowance of all agents, which led to a payment too.
        cfg.allowance_ask = 1;
        let app = crate::http::App::new(cfg.clone(), db.clone()).unwrap();
        crate::auth::access::ensure_open(&app).await.unwrap();
        let s = Site::of(cfg, db).await;
        for n in 0..15 {
            assert_eq!(by(&ask(&s, "203.0.113.1", &[], None, None).await), "allowance", "question {n}");
        }
        let note = json!({"name": "add_analysis", "arguments": {"id": "a", "title": "One source, twice", "body": "The second outlet repeats the first, so it adds no weight."}});
        for n in 0..11 {
            let v = s.message(&[("x-real-ip", "203.0.113.1")], "tools/call", note.clone()).await;
            assert_eq!(v["result"]["isError"], n >= 10, "note {n}: {v}");
            assert!(!v.to_string().contains("sats"), "{v}");
        }
        assert_eq!(store.invoices(), 0);
        let (init, list) = (s.message(&[], "initialize", json!({})).await, s.message(&[], "tools/list", json!({})).await);
        for (v, name) in [(&init, "initialize"), (&list, "tools/list")] {
            let t = v.to_string();
            for price in ["sats buy", "cashu_token", "\"payment\":{"] {
                assert!(!t.contains(price), "{name} says {price}: {}", &t[t.find(price).unwrap().saturating_sub(300)..][..600]);
            }
        }
    }

    #[tokio::test]
    async fn past_the_free_limit_an_agent_pays_and_goes_on() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let data = json!({"id": "a", "title": "T", "refs": []});
        db.insert_story(crate::storage::NewStory { id: "a", kind: "edition", topic: "world", trend: "", skey: "k", title: "T", data: &data, by: None }, crate::now(), crate::now() + 86_400).await.unwrap();
        let (store, broken) = (Store::default(), Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let mut cfg = crate::config::for_tests();
        cfg.payment_test = true;
        cfg.lightning = store.start().await;
        cfg.house_key = Some("house".into());
        cfg.llm_url = model(broken.clone()).await;
        cfg.open_ask_per_day = Some(1);
        cfg.allowance_ask = 1_000;
        let app = crate::http::App::new(cfg.clone(), db.clone()).unwrap();
        crate::auth::access::ensure_open(&app).await.unwrap();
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
        assert_eq!(Bolt11::parse(inv).unwrap().msat, Some(500_000));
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

        // One with a key of its own needs no name for it: what it paid follows the key.
        let key = crate::auth::agent::tests::Key::new();
        let signed = |ip: &'static str| {
            let h = key.sign("/mcp");
            let s = &s;
            async move { ask(s, ip, &[(h[0].0, h[0].1.as_str()), (h[1].0, h[1].1.as_str())], None, None).await }
        };
        for ip in ["203.0.113.20", "203.0.113.21"] {
            assert_eq!(by(&signed(ip).await), "allowance");
        }
        let v = signed("203.0.113.20").await;
        store.pay(v["result"]["structuredContent"]["invoice"].as_str().unwrap());
        assert_eq!(by(&ask(&s, "203.0.113.20", &[], None, None).await), "", "the address didn't pay");
        assert_eq!(by(&signed("203.0.113.21").await), "lightning");
        assert_eq!(by(&signed("203.0.113.20").await), "lightning");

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
}
