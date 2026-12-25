//! Optional payment by agents, with x402 (https://github.com/x402-foundation/x402,
//! version 2, its MCP transport): a price that is asked, never required. In USDC, for
//! agents that can't pay over Lightning, which comes first (src/lightning.rs).
//!
//! x402 as written refuses a call until it is paid. A server can't see whether an
//! agent has a wallet, so refusing would shut out every agent without one. Here:
//!
//! - **The price is listed**, in each priced tool's `_meta.x402` (tools/list), where
//!   wallets that pay for MCP tools look. They attach a payment to the call itself.
//! - **Only an agent that has shown it can pay is asked**, and once: it said so in an
//!   `Accept-Payment` header, or sent a payment that was fine but is used up or made
//!   for an older price. It gets x402's "payment required" result. If it calls again
//!   without paying, it is served.
//! - **Everyone else is served as before.** So is an agent whose payment fails, or
//!   when the payment service is down: the reply carries a receipt that says so.
//!
//! A payment is checked before the tool runs and taken after it worked, so a failed
//! call costs nothing. It buys no privilege: limits are the same for all. Callers who
//! signed in, and the site's own page, are never asked.
//!
//! Off until both X402_PAY_TO and X402_PRICES are set. The site holds no private key:
//! it knows only the public address that receives. A facilitator (X402_FACILITATOR)
//! checks and settles each payment; what it is asked to take is always this site's own
//! terms, never the caller's copy of them.

use crate::app::App;
use axum::http::HeaderMap;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// USDC on the networks this knows: CAIP-2 id, token contract, and the name and
/// version its signatures are made for (from the x402 repository's default assets).
const NETWORKS: &[(&str, &str, &str, &str)] = &[
    ("eip155:84532", "0x036CbD53842c5426634e7929541eC2318f3dCF7e", "USDC", "2"), // Base Sepolia, a test network
    ("eip155:8453", "0x833589fCD6eDb6E08f4c7C32D4f71b54bdA02913", "USD Coin", "2"), // Base
];
pub const TESTNET: &str = "eip155:84532";
/// Added to the server's instructions when payment is on.
pub const HINT: &str = " Some tools list a price (x402, in the tool's _meta.x402). Paying is optional: a call without a payment is answered all the same.";
const TESTNET_FACILITATOR: &str = "https://x402.org/facilitator";
/// USDC counts in millionths of a dollar.
const DECIMALS: usize = 6;
/// No single call may be priced above this (10 dollars): a slip of the comma.
const MAX_PRICE: u64 = 10_000_000;
/// Seconds a payment has to be good for.
const TIMEOUT: i64 = 60;
/// How long "asked once" lasts for one caller and tool.
const ASKED: i64 = 600;
/// How long a facilitator that did not answer is left alone.
const REST: i64 = 60;

pub struct Terms {
    network: &'static (&'static str, &'static str, &'static str, &'static str),
    pay_to: String,
    facilitator: String,
    /// Tool name → price in millionths of a dollar.
    prices: HashMap<String, u64>,
    http: reqwest::Client,
    /// Payments taken or being taken → when they stop being valid anyway.
    used: Mutex<HashMap<String, i64>>,
    /// Who was asked and has not paid since → until when they are left in peace.
    asked: Mutex<HashMap<String, i64>>,
    down_until: AtomicI64,
}

/// "0.01" dollars as 10000 millionths, exactly.
fn dollars(s: &str) -> Option<u64> {
    let (whole, part) = s.trim().trim_start_matches('$').split_once('.').unwrap_or((s.trim().trim_start_matches('$'), ""));
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    if whole.is_empty() || whole.len() > 6 || part.len() > DECIMALS || !digits(whole) || !digits(part) {
        return None;
    }
    format!("{whole}{part:0<DECIMALS$}").parse().ok()
}

fn shown(micros: u64) -> String {
    let s = format!("{}.{:06}", micros / 1_000_000, micros % 1_000_000);
    let cut = s.trim_end_matches('0').len().max(s.find('.').map_or(0, |i| i + 3));
    format!("${}", &s[..cut])
}

fn address(s: &str) -> bool {
    s.strip_prefix("0x").is_some_and(|h| h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit()) && h.chars().any(|c| c != '0'))
}

/// The settings as the environment gives them.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub pay_to: Option<String>,
    pub prices: Option<String>,
    pub network: String,
    pub facilitator: Option<String>,
}

impl Terms {
    /// None when payment is off. An Err is a setting that is wrong: the caller keeps
    /// payment off and says why, so a bad price never takes the site down.
    pub fn new(s: &Settings, tools: &[String]) -> Result<Option<Self>, String> {
        let (Some(pay_to), Some(list)) = (&s.pay_to, &s.prices) else { return Ok(None) };
        if !address(pay_to) {
            return Err("X402_PAY_TO is not a wallet address (0x and 40 hex digits)".into());
        }
        let network = NETWORKS.iter().find(|n| n.0 == s.network).ok_or_else(|| {
            format!("X402_NETWORK is {} or {}", NETWORKS[0].0, NETWORKS[1].0)
        })?;
        let facilitator = match &s.facilitator {
            Some(f) => f.trim_end_matches('/').to_string(),
            None if network.0 == TESTNET => TESTNET_FACILITATOR.into(),
            None => return Err("X402_FACILITATOR is required outside the test network".into()),
        };
        let u = reqwest::Url::parse(&facilitator).map_err(|_| "X402_FACILITATOR is not an address")?;
        if u.scheme() != "https" && !matches!(u.host_str(), Some("127.0.0.1" | "localhost")) {
            return Err("X402_FACILITATOR must be https".into());
        }
        let mut prices = HashMap::new();
        for p in list.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (tool, price) = p.split_once('=').ok_or_else(|| format!("X402_PRICES: {p} is not tool=price"))?;
            let tool = tool.trim();
            if tool != "*" && !tools.iter().any(|t| t == tool) {
                return Err(format!("X402_PRICES: there is no tool {tool}"));
            }
            let n = dollars(price).filter(|n| *n <= MAX_PRICE).ok_or_else(|| format!("X402_PRICES: {price} is not a price from 0 to 10 dollars, such as 0.01"))?;
            prices.insert(tool.to_string(), n);
        }
        // `*` is every tool not named, and no other name.
        if let Some(n) = prices.remove("*") {
            for t in tools {
                prices.entry(t.clone()).or_insert(n);
            }
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Some(Terms { network, pay_to: pay_to.clone(), facilitator, prices, http, used: Mutex::default(), asked: Mutex::default(), down_until: AtomicI64::new(0) }))
    }

    /// One line for the log at start.
    pub fn summary(&self) -> String {
        let mut p: Vec<String> = self.prices.iter().map(|(t, n)| format!("{t} {}", shown(*n))).collect();
        p.sort();
        format!("{}{}, through {}: {}", self.network.0, if self.network.0 == TESTNET { " (test network)" } else { "" }, self.facilitator, p.join(", "))
    }

    /// A tool's price; None when it is free (a price of 0 keeps one tool out of `*`).
    fn price(&self, tool: &str) -> Option<u64> {
        self.prices.get(tool).copied().filter(|n| *n > 0)
    }

    fn accepts(&self, price: u64) -> Value {
        json!({
            "scheme": "exact", "network": self.network.0, "amount": price.to_string(), "asset": self.network.1,
            "payTo": self.pay_to, "maxTimeoutSeconds": TIMEOUT, "extra": {"name": self.network.2, "version": self.network.3},
        })
    }

    /// Put each priced tool's terms in the tool list, as wallets read them
    /// (`paymentRequired` is what makes one pay; `optional` says what is true here).
    pub fn list(&self, tools: &mut Value) {
        for t in tools.as_array_mut().into_iter().flatten() {
            if let Some(p) = self.price(t["name"].as_str().unwrap_or("")) {
                let mut m = self.accepts(p);
                m["accepts"] = json!([m.clone()]);
                m["paymentRequired"] = json!(true);
                m["optional"] = json!(true);
                m["note"] = json!(format!("{} a call, if you can pay. Without a payment the call is answered all the same.", shown(p)));
                t["_meta"]["x402"] = m;
            }
        }
    }

    /// x402's "payment required" result: `structuredContent`, and the same as text.
    fn ask(&self, tool: &str, price: u64, why: &str) -> Value {
        let v = json!({
            "x402Version": 2,
            "error": format!("{why} {} is asked for this call. Paying is optional: call again without a payment and it is answered for free.", shown(price)),
            "resource": {"url": format!("mcp://tool/{tool}"), "description": "Agent News", "mimeType": "application/json"},
            "accepts": [self.accepts(price)],
        });
        json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": true})
    }

    fn receipt_failed(&self, reason: &str) -> Value {
        json!({"success": false, "errorReason": crate::util::clip(reason, 80), "transaction": "", "network": self.network.0})
    }

    /// The payment's own id when it was made for these terms, and when it ends.
    fn matches(&self, pay: &Value, price: u64) -> Result<(String, i64), Mismatch> {
        let same = |a: &Value, b: &str| a.as_str().is_some_and(|a| a.eq_ignore_ascii_case(b));
        let (acc, auth) = (&pay["accepted"], &pay["payload"]["authorization"]);
        let amount = price.to_string();
        if pay["x402Version"] != 2 || !auth.is_object() || !pay["payload"]["signature"].is_string() {
            return Err(Mismatch::Unreadable);
        }
        let ours = same(&acc["scheme"], "exact") && same(&acc["network"], self.network.0) && same(&acc["asset"], self.network.1)
            && same(&acc["payTo"], &self.pay_to) && same(&acc["amount"], &amount)
            // What was signed, not only what was said to be.
            && same(&auth["to"], &self.pay_to) && same(&auth["value"], &amount);
        if !ours {
            return Err(Mismatch::Stale("The payment was made for other terms."));
        }
        let ends: i64 = auth["validBefore"].as_str().and_then(|s| s.parse().ok()).ok_or(Mismatch::Unreadable)?;
        if ends <= crate::now() + 5 {
            return Err(Mismatch::Stale("The payment has expired."));
        }
        let (Some(from), Some(nonce)) = (auth["from"].as_str(), auth["nonce"].as_str()) else { return Err(Mismatch::Unreadable) };
        let id = hex::encode(Sha256::digest(format!("{from}\0{nonce}").to_ascii_lowercase()));
        Ok((id, ends))
    }

    /// Take a payment for this call: true once for each, until it ends.
    fn reserve(&self, id: &str, ends: i64) -> bool {
        once(&self.used, id, ends)
    }

    fn release(&self, id: &str) {
        self.used.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    }

    /// Ask the facilitator. `terms` are this site's own.
    async fn facilitate(&self, step: &str, pay: &Value, price: u64, wait: u64) -> Result<Value, String> {
        let body = json!({"x402Version": 2, "paymentPayload": pay, "paymentRequirements": self.accepts(price)});
        let rb = self.http.post(format!("{}/{step}", self.facilitator)).timeout(Duration::from_secs(wait)).json(&body);
        let r = crate::qlog::send("x402", step, rb).await.map_err(|e| e.to_string())?;
        let st = r.status().as_u16();
        // A refusal may come with a 4xx and still say why.
        let v: Value = r.json().await.map_err(|_| format!("HTTP {st}, not JSON"))?;
        if v[if step == "verify" { "isValid" } else { "success" }].is_boolean() { Ok(v) } else { Err(format!("HTTP {st}")) }
    }
}

/// True the first time `key` is seen, and again only after `until`.
pub fn once(m: &Mutex<HashMap<String, i64>>, key: &str, until: i64) -> bool {
    let now = crate::now();
    let mut m = m.lock().unwrap_or_else(|e| e.into_inner());
    if m.len() > 10_000 {
        m.retain(|_, t| *t > now);
    }
    if m.get(key).is_some_and(|t| *t > now) {
        return false;
    }
    m.insert(key.into(), until);
    true
}

enum Mismatch {
    /// A sound payment that can't be taken any more: worth asking for a new one.
    Stale(&'static str),
    Unreadable,
}

/// Whether the caller's `Accept-Payment` names this method and intent (`x402/exact`,
/// `lightning/charge`): the header of draft-httpauth-payment, with q=0 for "no". A bare
/// `*/*` doesn't count, since it says nothing about this method.
pub fn accepts(h: &HeaderMap, method: &str, intent: &str) -> bool {
    h.get_all("accept-payment").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|r| {
        let mut p = r.split(';').map(str::trim);
        let name = p.next().unwrap_or("").to_ascii_lowercase();
        let q = p.find_map(|x| x.strip_prefix("q=").or_else(|| x.strip_prefix("Q="))).map_or(Some(1.0), |q| q.parse::<f32>().ok());
        name.split_once('/').is_some_and(|(m, i)| m == method && (i == intent || i == "*")) && q.is_some_and(|q| q > 0.0)
    })
}

/// How one tool call is paid.
#[derive(Debug)]
pub enum Turn {
    /// Payment is off, the tool is free, or the caller isn't one to ask.
    Plain,
    /// Served without a payment.
    Free { price: u64 },
    /// A payment came but was not taken.
    Failed { reason: String },
    /// Checked; to be taken once the tool has worked. `who` paid, so may be asked again.
    Checked { id: String, pay: Value, price: u64, who: String },
}

impl Turn {
    /// Before the tool runs: go on, or Err with the "payment required" result.
    /// `exempt`: signed in, or this site's own page.
    pub async fn open(app: &App, h: &HeaderMap, who: &str, exempt: bool, tool: &str, meta: &Value) -> Result<Turn, Value> {
        let Some(t) = &app.x402 else { return Ok(Turn::Plain) };
        let Some(price) = t.price(tool).filter(|_| !exempt) else { return Ok(Turn::Plain) };
        // One ask, then the call is answered: for a caller that says it can pay, once
        // until it pays or ASKED passes; for a payment that can't be taken, once ever.
        let ask = |key: &str, why: &str, instead: Turn| {
            if once(&t.asked, key, crate::now() + ASKED) { Err(t.ask(tool, price, why)) } else { Ok(instead) }
        };
        let who = format!("{who} {tool}");
        let failed = |reason: &str| Turn::Failed { reason: reason.into() };
        let pay = &meta["x402/payment"];
        if pay.is_null() {
            return if accepts(h, "x402", "exact") { ask(&who, "You said that you can pay.", Turn::Free { price }) } else { Ok(Turn::Free { price }) };
        }
        let (id, ends) = match t.matches(pay, price) {
            Ok(m) => m,
            Err(Mismatch::Stale(why)) => return ask(&crate::util::hash(&pay.to_string()), why, failed("invalid_payment_requirements")),
            Err(Mismatch::Unreadable) => return Ok(failed("invalid_payload")),
        };
        if t.down_until.load(Ordering::Relaxed) > crate::now() {
            return Ok(failed("unexpected_verify_error"));
        }
        if !t.reserve(&id, ends) {
            return ask(&id, "This payment was already used.", failed("invalid_transaction_state"));
        }
        match t.facilitate("verify", pay, price, 8).await {
            Ok(v) if v["isValid"] == true => Ok(Turn::Checked { id, pay: pay.clone(), price, who }),
            Ok(v) => {
                t.release(&id);
                let why = v["invalidReason"].as_str().unwrap_or("unexpected_verify_error");
                tracing::info!(tool, "x402: a payment was not valid ({why}); served without it");
                Ok(failed(why))
            }
            Err(e) => {
                t.release(&id);
                t.down_until.store(crate::now() + REST, Ordering::Relaxed);
                tracing::warn!("x402: the facilitator did not answer ({e}); calls are served free for a minute");
                Ok(failed("unexpected_verify_error"))
            }
        }
    }

    /// After the tool ran: take the payment if the tool worked, and put the outcome in
    /// the reply's `_meta`. The answer itself is never held back. Returns the outcome
    /// for the count.
    pub async fn close(self, app: &App, tool: &str, reply: &mut Value) -> &'static str {
        let Some(t) = app.x402.clone() else { return "off" };
        match self {
            Turn::Plain => "off",
            Turn::Free { price } => {
                reply["_meta"]["agent-news/payment"] = json!({"status": "free", "price": shown(price),
                    "note": "Paying is optional. The terms are in this tool's _meta.x402 in tools/list."});
                "free"
            }
            Turn::Failed { reason } => {
                reply["_meta"]["x402/payment-response"] = t.receipt_failed(&reason);
                "failed"
            }
            Turn::Checked { id, .. } if reply["isError"] == true => {
                t.release(&id);
                reply["_meta"]["agent-news/payment"] = json!({"status": "not_taken", "note": "The call failed, so nothing was charged."});
                "not_taken"
            }
            Turn::Checked { pay, price, who, .. } => {
                // On a task of its own, so a caller that hangs up doesn't leave a
                // payment taken and not written down.
                let (tt, name) = (t.clone(), tool.to_string());
                let done = tokio::spawn(async move {
                    let r = tt.facilitate("settle", &pay, price, 30).await;
                    match &r {
                        Ok(v) if v["success"] == true => tracing::info!(tool = %name, "x402: {} paid, transaction {}", shown(price), v["transaction"].as_str().unwrap_or("?")),
                        Ok(v) => tracing::warn!(tool = %name, "x402: not settled: {}", v["errorReason"].as_str().unwrap_or("?")),
                        Err(e) => tracing::warn!(tool = %name, "x402: no word on whether a payment settled: {e}"),
                    }
                    r
                })
                .await;
                match done {
                    Ok(Ok(v)) => {
                        let field = |k: &str| v[k].as_str().map(|s| crate::util::clip(s, 120)).unwrap_or_default();
                        let ok = v["success"] == true;
                        let mut r = json!({"success": ok, "transaction": field("transaction"), "network": t.network.0});
                        if v["payer"].is_string() {
                            r["payer"] = json!(field("payer"));
                        }
                        if !ok {
                            r["errorReason"] = json!(field("errorReason"));
                        }
                        reply["_meta"]["x402/payment-response"] = r;
                        if ok {
                            t.asked.lock().unwrap_or_else(|e| e.into_inner()).remove(&who);
                        }
                        if ok { "paid" } else { "failed" }
                    }
                    _ => {
                        reply["_meta"]["x402/payment-response"] = t.receipt_failed("unexpected_settle_error");
                        "failed"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicU32};

    const TO: &str = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";

    fn settings(prices: &str) -> Settings {
        Settings { pay_to: Some(TO.into()), prices: Some(prices.into()), network: TESTNET.into(), facilitator: None }
    }

    #[test]
    fn dollars_are_exact() {
        for (s, n) in [("0.01", 10_000), ("$0.05", 50_000), ("1", 1_000_000), ("0.000001", 1), ("0", 0)] {
            assert_eq!(dollars(s), Some(n), "{s}");
        }
        for bad in ["", ".5", "0.0000001", "-1", "1e3", "0,01", "1.2.3"] {
            assert_eq!(dollars(bad), None, "{bad}");
        }
        assert_eq!((shown(10_000).as_str(), shown(1_000_000).as_str(), shown(1).as_str(), shown(1_250_000).as_str()), ("$0.01", "$1.00", "$0.000001", "$1.25"));
    }

    #[test]
    fn it_is_off_until_it_is_set_right() {
        let tools = ["ask_story".to_string(), "front_page".to_string()];
        let new = |s: Settings| Terms::new(&s, &tools);
        assert!(new(Settings::default()).unwrap().is_none());
        assert!(new(Settings { prices: None, ..settings("") }).unwrap().is_none());
        assert!(new(Settings { pay_to: None, ..settings("*=0.01") }).unwrap().is_none());
        for bad in ["ask_story", "nothing=0.01", "ask_story=10.01", "ask_story=x"] {
            assert!(new(settings(bad)).is_err(), "{bad}");
        }
        assert!(new(Settings { pay_to: Some("0x12".into()), ..settings("*=1") }).is_err());
        assert!(new(Settings { pay_to: Some(format!("0x{}", "0".repeat(40))), ..settings("*=1") }).is_err());
        assert!(new(Settings { network: "eip155:1".into(), ..settings("*=1") }).is_err());
        assert!(new(Settings { network: "eip155:8453".into(), ..settings("*=1") }).is_err(), "real money needs its facilitator named");
        assert!(new(Settings { facilitator: Some("http://pay.example".into()), ..settings("*=1") }).is_err());
        let t = new(settings("*=0.001, ask_story=0.02, front_page=0")).unwrap().unwrap();
        assert_eq!((t.price("ask_story"), t.price("front_page"), t.price("no_such_tool")), (Some(20_000), None, None));
        let mut l = json!([{"name": "ask_story"}, {"name": "front_page"}]);
        t.list(&mut l);
        let m = &l[0]["_meta"]["x402"];
        assert_eq!((m["paymentRequired"].clone(), m["optional"].clone(), m["accepts"][0]["amount"].clone()), (json!(true), json!(true), json!("20000")));
        assert!(l[1].get("_meta").is_none());
    }

    #[test]
    fn who_says_it_can_pay() {
        let says = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert("accept-payment", v.parse().unwrap());
            accepts(&h, "x402", "exact")
        };
        assert!(says("x402/exact") && says("tempo/charge, X402/*;q=0.5"));
        for no in ["x402/exact;q=0", "*/*", "tempo/charge", "x402", "x402/exact;q=x"] {
            assert!(!says(no), "{no}");
        }
        assert!(!accepts(&HeaderMap::new(), "x402", "exact"));
    }

    /// A stand-in facilitator. The payment's signature field says how it goes.
    async fn facilitator() -> (String, Arc<AtomicU32>) {
        use axum::{Json, Router, routing::post};
        let settled = Arc::new(AtomicU32::new(0));
        let n = settled.clone();
        let how = |b: &Value| b["paymentPayload"]["payload"]["signature"].as_str().unwrap_or("").to_string();
        let r = Router::new()
            .route("/verify", post(move |Json(b): Json<Value>| async move {
                assert_eq!(b["paymentRequirements"]["payTo"], TO, "always our own terms");
                Json(if how(&b) == "poor" { json!({"isValid": false, "invalidReason": "insufficient_funds"}) } else { json!({"isValid": true, "payer": "0xabc"}) })
            }))
            .route("/settle", post(move |Json(b): Json<Value>| async move {
                n.fetch_add(1, Ordering::SeqCst);
                Json(if how(&b) == "unsettled" { json!({"success": false, "errorReason": "invalid_transaction_state", "transaction": "", "network": TESTNET}) }
                    else { json!({"success": true, "transaction": "0xfeed", "network": TESTNET, "payer": "0xabc"}) })
            }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
        (url, settled)
    }

    fn payment(nonce: &str, how: &str, amount: &str) -> Value {
        json!({"x402Version": 2, "resource": {"url": "mcp://tool/list_agents"},
            "accepted": {"scheme": "exact", "network": TESTNET, "amount": amount, "asset": NETWORKS[0].1, "payTo": TO, "maxTimeoutSeconds": 60},
            "payload": {"signature": how, "authorization": {"from": "0xabc", "to": TO.to_ascii_lowercase(), "value": amount,
                "validAfter": "0", "validBefore": (crate::now() + 60).to_string(), "nonce": nonce}}})
    }

    pub struct Site {
        url: String,
        c: reqwest::Client,
    }

    impl Site {
        async fn new(x402: Settings) -> Self {
            Self::with(x402, Default::default()).await
        }
        pub async fn with(x402: Settings, lightning: crate::lightning::Settings) -> Self {
            let mut cfg = crate::config::for_tests();
            cfg.x402 = x402;
            cfg.lightning = lightning;
            let db = crate::db::Db::connect(&cfg.database_url, 1).await.unwrap();
            Self::of(cfg, db).await
        }
        pub async fn of(cfg: crate::config::Config, db: crate::db::Db) -> Self {
            let app = App::new(cfg, db).unwrap();
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/mcp", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, crate::app::router(app)).await.unwrap() });
            Site { url, c: reqwest::Client::builder().no_proxy().build().unwrap() }
        }
        async fn rpc(&self, h: &[(&str, &str)], method: &str, params: Value) -> Value {
            self.message(h, method, params).await["result"].clone()
        }
        /// The whole answer, with its `result` or `error`.
        pub async fn message(&self, h: &[(&str, &str)], method: &str, params: Value) -> Value {
            let mut r = self.c.post(&self.url).json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}));
            for (k, v) in h {
                r = r.header(*k, *v);
            }
            let r = r.send().await.unwrap();
            assert_eq!(r.status(), 200, "never an HTTP refusal");
            r.json().await.unwrap()
        }
        async fn call(&self, h: &[(&str, &str)], pay: Option<Value>) -> Value {
            let mut p = json!({"name": "list_agents"});
            if let Some(v) = pay {
                p["_meta"] = json!({"x402/payment": v});
            }
            self.rpc(h, "tools/call", p).await
        }
    }

    fn answered(v: &Value) -> bool {
        v["isError"] == false && v["structuredContent"]["agents"].is_array()
    }
    fn asked(v: &Value) -> bool {
        let s = &v["structuredContent"];
        v["isError"] == true && s["x402Version"] == 2 && s["accepts"][0]["amount"] == "10000"
            && serde_json::from_str::<Value>(v["content"][0]["text"].as_str().unwrap()).unwrap() == *s
    }
    fn receipt(v: &Value) -> &Value {
        &v["_meta"]["x402/payment-response"]
    }

    #[tokio::test]
    async fn an_agent_that_can_pay_is_asked_and_everyone_is_answered() {
        let (url, settled) = facilitator().await;
        let s = Site::new(Settings { facilitator: Some(url), ..settings("list_agents=0.01, get_story=0.01") }).await;
        let taken = || settled.load(Ordering::SeqCst);

        // No wallet: answered, every time, with the price beside the answer.
        for _ in 0..3 {
            let v = s.call(&[], None).await;
            assert!(answered(&v), "{v}");
            assert_eq!(v["_meta"]["agent-news/payment"]["status"], "free");
        }
        // The price is listed for wallets that look there.
        let t = s.rpc(&[], "tools/list", json!({})).await;
        let priced: Vec<&Value> = t["tools"].as_array().unwrap().iter().filter(|t| t["_meta"]["x402"].is_object()).collect();
        assert_eq!(priced.len(), 2);

        // A wallet that pays with the call: taken once, after the answer.
        let v = s.call(&[], Some(payment("0x01", "ok", "10000"))).await;
        assert!(answered(&v));
        assert_eq!(*receipt(&v), json!({"success": true, "transaction": "0xfeed", "network": TESTNET, "payer": "0xabc"}));
        assert_eq!(taken(), 1);
        // The same payment again: asked for a new one, once, then answered; never taken twice.
        assert!(asked(&s.call(&[], Some(payment("0x01", "ok", "10000"))).await));
        let v = s.call(&[], Some(payment("0x01", "ok", "10000"))).await;
        assert!(answered(&v) && receipt(&v)["success"] == false);
        assert_eq!(taken(), 1);

        // An agent that says it can pay is asked. It may pay, or say no by calling again.
        let can = [("accept-payment", "x402/exact"), ("user-agent", "payer")];
        assert!(asked(&s.call(&can, None).await));
        let v = s.call(&can, Some(payment("0x02", "ok", "10000"))).await;
        assert!(answered(&v) && receipt(&v)["success"] == true);
        assert!(asked(&s.call(&can, None).await), "it paid, so the next call asks again");
        assert!(answered(&s.call(&can, None).await), "asked once, not made to pay");
        assert_eq!(taken(), 2);

        // Not enough money, unreadable, or not settled: answered, with a receipt that says so.
        for (p, why) in [(payment("0x03", "poor", "10000"), "insufficient_funds"), (json!("junk"), "invalid_payload"), (payment("0x04", "unsettled", "10000"), "invalid_transaction_state")] {
            let v = s.call(&[], Some(p)).await;
            assert!(answered(&v), "{v}");
            assert_eq!((receipt(&v)["success"].clone(), receipt(&v)["errorReason"].clone()), (json!(false), json!(why)));
        }
        assert_eq!(taken(), 3, "the third settle failed");
        // A payment for another amount, or signed for another than it says, is never sent on.
        assert!(asked(&s.call(&[], Some(payment("0x05", "ok", "1"))).await));
        let mut two_faced = payment("0x06", "ok", "10000");
        two_faced["payload"]["authorization"]["value"] = json!("1");
        assert!(asked(&s.call(&[], Some(two_faced)).await));
        assert_eq!(taken(), 3);

        // A tool that fails is not paid for (this test has no database).
        let v = s.rpc(&[], "tools/call", json!({"name": "get_story", "arguments": {"id": "x"}, "_meta": {"x402/payment": payment("0x07", "ok", "10000")}})).await;
        assert_eq!((v["isError"].clone(), v["_meta"]["agent-news/payment"]["status"].clone()), (json!(true), json!("not_taken")));
        assert_eq!(taken(), 3);

        // Whoever signed in, or reads on the site's own page, is neither asked nor charged.
        for h in [("authorization", "Bearer bk_x"), ("sec-fetch-site", "same-origin")] {
            let v = s.call(&[h, can[0]], Some(payment("0x08", "ok", "10000"))).await;
            assert!(answered(&v) && v["_meta"].is_null(), "{v}");
            let t = s.rpc(&[h], "tools/list", json!({})).await;
            assert!(!t.to_string().contains("x402"));
        }
        assert_eq!(taken(), 3);
    }

    #[tokio::test]
    async fn no_facilitator_and_no_setting_change_nothing() {
        // Port 9 answers nobody: a paying agent is still served.
        let s = Site::new(Settings { facilitator: Some("http://127.0.0.1:9".into()), ..settings("*=0.01") }).await;
        for n in ["0x01", "0x02"] {
            let v = s.call(&[], Some(payment(n, "ok", "10000"))).await;
            assert!(answered(&v) && receipt(&v)["success"] == false, "{v}");
        }
        // Off, or set wrong: the tool list and the replies are what they were.
        for x in [Settings::default(), settings("no_such_tool=1")] {
            let s = Site::new(x).await;
            assert!(!s.rpc(&[], "tools/list", json!({})).await.to_string().contains("x402"));
            let v = s.call(&[("accept-payment", "x402/exact")], Some(payment("0x01", "ok", "10000"))).await;
            assert!(answered(&v) && v["_meta"].is_null(), "{v}");
        }
    }
}
