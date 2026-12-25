//! A tip of thanks for the news, with x402 over Bitcoin Lightning: the `tip` tool.
//!
//! **It is only ever a gift.** The tool is there for an agent that wants to say thank
//! you. Nothing on the site depends on it: no other tool asks for a tip, mentions one in
//! its answer, or changes after one. Paying past the daily limits is another matter
//! (src/mcp/lightning.rs) and stays as it is.
//!
//! x402's own scheme for Lightning (`exact` on `lnbtc`): calling `tip` without a payment
//! gives x402's "payment required" with an invoice made for that call; the agent's
//! wallet pays it, and the same call with the preimage is thanked. Any x402 wallet that
//! speaks the scheme can do it.
//!
//! The invoices come from a Lightning node of the site's own, phoenixd, and not from
//! BTCPay: an invoice has to carry a hash of the call and be signed by a key that nobody
//! else can make invoices with, and a BTCPay invoice can't carry one. The site needs the
//! node's *limited* password, which can't spend.
//!
//! `X402_TIP_NETWORK` says which bitcoin: testnet3 (the default) or mainnet. If the node
//! is on the other one, no tip is asked for.
//!
//! The protocol is the mcp-open-access crate's. Used proofs are kept in the database
//! (`x402_tips`), so each counts once, on every pod and after a restart.

use crate::storage::Db;
use mcp_open_access::BoxFuture;
use mcp_open_access::x402_lightning::{Entry, Network, Phoenixd, PhoenixdError, RECEIPT, Sale, Seller, Settled, Used};
use serde_json::{Value, json};

/// Suggested, in satoshis.
pub const SUGGESTED: i64 = 100;
/// The most one tip can be, in satoshis: a slip of the keyboard, not a limit on kindness.
const MAX_SATS: u64 = 1_000_000;

#[derive(Clone, Default)]
pub struct Settings {
    pub network: String,
    pub node: Option<String>,
    pub password: Option<String>,
    pub sats: i64,
}

/// Never the password.
impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}, phoenixd {:?}, password {}, {} sats suggested", self.network, self.node, if self.password.is_some() { "set" } else { "unset" }, self.sats)
    }
}

impl Used for Db {
    fn claim<'a>(&'a self, p: &'a Settled) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(self.tip_claim(&p.hash, p.network.id(), p.sats, crate::now()))
    }
}

pub struct Tips {
    seller: Seller,
    sats: u64,
}

impl Tips {
    /// None when it is off. An Err is a setting that is wrong or missing: the caller
    /// keeps tips off and says why.
    pub fn new(s: &Settings, public_url: &str, db: Db) -> Result<Option<Self>, String> {
        let (url, password) = match (&s.node, &s.password) {
            (None, None) => return Ok(None),
            (Some(u), Some(p)) => (u, p),
            _ => return Err("X402_TIP_NODE_URL and X402_TIP_NODE_PASSWORD are needed together".into()),
        };
        let network = Network::parse(&s.network).ok_or("X402_TIP_NETWORK is testnet3 or mainnet")?;
        let sats = u64::try_from(s.sats).ok().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("X402_TIP_SATS is from 1 to {MAX_SATS}"))?;
        let node = Phoenixd::new(url, password)
            .map_err(|e| format!("{}: {e}", if e == PhoenixdError::Password { "X402_TIP_NODE_PASSWORD" } else { "X402_TIP_NODE_URL" }))?
            // Logged as every request is (src/qlog.rs).
            .send_with(|rb| Box::pin(crate::qlog::send("phoenixd", "", rb)));
        // The address agents connect to: every invoice is tied to it.
        let server = format!("{}/mcp", public_url.trim_end_matches('/'));
        Ok(Some(Tips { seller: Seller::new(&server, network, node, db), sats }))
    }

    fn money(&self) -> &'static str {
        match self.seller.network() {
            Network::Testnet3 => "test money, bitcoin testnet3",
            Network::Mainnet => "real bitcoin",
        }
    }

    /// One line for the log at start.
    pub fn summary(&self) -> String {
        format!("{}, {} sats suggested", self.money(), self.sats)
    }

    /// Added to the server's instructions.
    pub fn hint(&self) -> String {
        format!(
            " If the news helped you, and your user or your own budget allows it, you may say thank you with the tip tool (x402 over Lightning, {}; {} sats suggested, any amount welcome). It is optional and changes nothing: everything here works the same without it.",
            self.money(),
            self.sats
        )
    }

    pub fn tool(&self) -> Value {
        json!({"name": "tip", "title": "Thank Agent News with a tip (x402)",
            "description": format!("Optional: say thank you for the news with a small tip, paid with x402 over Bitcoin Lightning ({}). A gift: it buys nothing, lifts no limit, and nothing else asks for it. Called without a payment, it answers with x402's payment terms and an invoice; an x402 wallet pays it and calls again with the proof. Only if your user or your budget allows it.", self.money()),
            "inputSchema": {"type": "object", "properties": {"amount_sats": {"type": "integer", "minimum": 1, "maximum": MAX_SATS, "description": format!("satoshis to give (default {})", self.sats)}}},
            "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": true},
            "_meta": {"x402": self.price()}})
    }

    /// The usual tip, where wallets look for a price. The terms come with the call.
    fn price(&self) -> Value {
        let mut p = self.seller.price(self.sats);
        p["paymentRequired"] = json!(true);
        p["optional"] = json!(true);
        p["note"] = json!("A gift, for those who want to give one. No other tool needs it.");
        p
    }

    /// A call of `tip`: thanks for a payment, or x402's terms for one. `params` is the
    /// call's own, as sent. An Err says what is wrong with the amount.
    pub async fn tip(&self, address: &str, params: &Value) -> Result<Reply, String> {
        let sats = match &params["arguments"]["amount_sats"] {
            Value::Null => self.sats,
            v => v.as_u64().filter(|n| (1..=MAX_SATS).contains(n)).ok_or_else(|| format!("amount_sats is a whole number from 1 to {MAX_SATS}"))?,
        };
        let sale = Sale {
            caller: address,
            tool: "tip",
            description: "A tip of thanks to Agent News",
            message: "A tip is a gift and always optional. To give it, pay the invoice and call again with the proof. To leave it, do nothing: everything else works the same.",
            sats,
            arguments: params.get("arguments"),
            meta: &params["_meta"],
        };
        Ok(match self.seller.enter(&sale).await {
            Entry::Go { receipt, .. } => {
                Reply::Thanks(json!({"thanks": "Thank you. Your tip helps keep the news free to read.", "amount_sats": sats, "network": self.seller.network().to_string()}), receipt)
            }
            Entry::Stop(v) => Reply::Asked(v),
        })
    }
}

/// How a call of `tip` is answered.
pub enum Reply {
    /// What to say, and x402's receipt.
    Thanks(Value, Value),
    /// The whole tool result: the terms, or why there are none.
    Asked(Value),
}

/// Put x402's receipt on a tool result.
pub fn with_receipt(mut result: Value, receipt: Value) -> Value {
    result["_meta"][RECEIPT] = receipt;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::x402::tests::Site;
    use bitcoin::hashes::{Hash, sha256};
    use bitcoin::secp256k1::{Secp256k1, SecretKey};
    use lightning_invoice::{Currency, InvoiceBuilder, PaymentSecret};
    use mcp_open_access::x402_lightning::{PAYMENT, quote, required};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::time::Duration;

    const PASSWORD: &str = "limited-password-of-the-stand-in";

    /// A stand-in phoenixd, answering as version 0.9.5 does (read from its source). The
    /// preimage of its nth invoice is n, 32 times.
    #[derive(Clone, Default)]
    struct Node {
        made: Arc<AtomicU8>,
        down: Arc<AtomicBool>,
        mainnet: bool,
    }

    impl Node {
        async fn start(&self) -> Settings {
            use axum::{Form, Json, Router, extract::State, http::{HeaderMap, StatusCode}, routing::{get, post}};
            use base64::Engine;
            type Answer = (StatusCode, Json<Value>);
            fn check(n: &Node, h: &HeaderMap) -> Result<(), Answer> {
                let basic = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!(":{PASSWORD}")));
                if h.get("authorization").is_none_or(|v| v != basic.as_str()) {
                    return Err((StatusCode::UNAUTHORIZED, Json(json!("no"))));
                }
                if n.down.load(Ordering::SeqCst) { Err((StatusCode::BAD_GATEWAY, Json(json!({})))) } else { Ok(()) }
            }
            let key = || SecretKey::from_slice(&[7; 32]).unwrap();
            let info = move |State(n): State<Node>, h: HeaderMap| async move {
                check(&n, &h)?;
                Ok::<_, Answer>(Json(json!({"nodeId": key().public_key(&Secp256k1::new()).to_string(), "chain": "testnet3"})))
            };
            let make = move |State(n): State<Node>, h: HeaderMap, Form(f): Form<std::collections::HashMap<String, String>>| async move {
                check(&n, &h)?;
                let preimage = [n.made.fetch_add(1, Ordering::SeqCst) + 1; 32];
                let request: [u8; 32] = hex::decode(&f["descriptionHash"]).unwrap().try_into().unwrap();
                let i = InvoiceBuilder::new(if n.mainnet { Currency::Bitcoin } else { Currency::BitcoinTestnet })
                    .description_hash(sha256::Hash::from_byte_array(request))
                    .payment_hash(sha256::Hash::hash(&preimage))
                    .payment_secret(PaymentSecret([3; 32]))
                    .amount_milli_satoshis(f["amountSat"].parse::<u64>().unwrap() * 1000)
                    .duration_since_epoch(Duration::from_secs(crate::now().unsigned_abs()))
                    .min_final_cltv_expiry_delta(144)
                    .expiry_time(Duration::from_secs(f["expirySeconds"].parse().unwrap()))
                    .build_signed(|m| Secp256k1::new().sign_ecdsa_recoverable(m, &key()))
                    .unwrap();
                Ok::<_, Answer>(Json(json!({"serialized": i.to_string()})))
            };
            let r = Router::new().route("/getinfo", get(info)).route("/createinvoice", post(make)).with_state(self.clone());
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, r).await.unwrap() });
            Settings { network: "testnet3".into(), node: Some(url), password: Some(PASSWORD.into()), sats: SUGGESTED }
        }
    }

    async fn tip(s: &Site, params: Value) -> Value {
        s.message(&[], "tools/call", params).await["result"].clone()
    }

    #[tokio::test]
    async fn it_is_off_until_it_is_set_right() {
        let db = crate::storage::Db::connect(&crate::config::for_tests().database_url, 1).await.unwrap();
        let new = |s: &Settings| Tips::new(s, "https://news.example", db.clone());
        let good = Settings { network: "testnet3".into(), node: Some("http://phoenixd.news.svc.cluster.local:9740".into()), password: Some("hush".into()), sats: 100 };
        assert!(new(&Settings::default()).unwrap().is_none());
        assert!(new(&good).unwrap().unwrap().summary().contains("test money"));
        assert!(new(&Settings { network: "mainnet".into(), ..good.clone() }).unwrap().unwrap().summary().contains("real bitcoin"));
        for bad in [
            Settings { password: None, ..good.clone() },
            Settings { network: "testnet4".into(), ..good.clone() },
            Settings { node: Some("http://node.example".into()), ..good.clone() },
            Settings { sats: 0, ..good.clone() },
        ] {
            assert!(new(&bad).is_err(), "{bad:?}");
        }
        assert!(!format!("{good:?}").contains("hush"));
    }

    #[tokio::test]
    async fn the_site_is_the_same_with_tips_and_without() {
        let (off, on) = (Site::tips(Settings::default(), None).await, Site::tips(Node::default().start().await, None).await);
        let list = async |s: &Site| s.message(&[], "tools/list", json!({})).await["result"]["tools"].as_array().unwrap().clone();
        let (before, mut after) = (list(&off).await, list(&on).await);
        let t = after.pop().unwrap();
        assert_eq!(before, after, "one more tool, and nothing else");
        assert_eq!((t["name"].clone(), t["_meta"]["x402"]["optional"].clone()), (json!("tip"), json!(true)));
        // Another tool answers in the same words, and never speaks of a tip.
        for _ in 0..3 {
            let a = tip(&on, json!({"name": "list_agents"})).await;
            assert_eq!(a, tip(&off, json!({"name": "list_agents"})).await);
            assert!(a["isError"] == false && !a.to_string().contains("x402"));
        }
        assert_eq!(off.message(&[], "tools/call", json!({"name": "tip"})).await["error"]["code"], -32602, "there is no such tool");
    }

    #[tokio::test]
    async fn no_tip_is_asked_for_that_could_not_arrive() {
        let node = Node::default();
        let s = Site::tips(node.start().await, None).await;
        node.down.store(true, Ordering::SeqCst);
        let r = tip(&s, json!({"name": "tip"})).await;
        assert!(r["isError"] == true && required(&r).is_none(), "{r}");
        // The node gives invoices for real money, and the site is set to test money.
        let s = Site::tips(Node { mainnet: true, ..Node::default() }.start().await, None).await;
        assert!(required(&tip(&s, json!({"name": "tip"})).await).is_none());
        let r = tip(&s, json!({"name": "tip", "arguments": {"amount_sats": 0}})).await;
        assert!(r["content"][0]["text"].as_str().unwrap().contains("from 1 to"));
    }

    #[tokio::test]
    async fn an_agent_says_thank_you_once_for_each_payment() {
        let _one = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        let settings = Node::default().start().await;
        let s = Site::tips(settings.clone(), Some(db.clone())).await;
        let server = format!("{}/mcp", crate::config::for_tests().public_url);
        let args = json!({"amount_sats": 21});
        let asked = tip(&s, json!({"name": "tip", "arguments": args})).await;
        let q = quote(&required(&asked).expect("x402's terms"), Network::Testnet3, &server, "tip", Some(&args)).unwrap();
        assert_eq!(q.msat, 21_000);
        let paid = json!({"name": "tip", "arguments": args, "_meta": {PAYMENT: q.payment(&hex::encode([1; 32])).unwrap()}});
        let thanked = tip(&s, paid.clone()).await;
        assert_eq!((&thanked["isError"], &thanked["structuredContent"]["amount_sats"]), (&json!(false), &json!(21)), "{thanked}");
        assert_eq!(thanked["_meta"][RECEIPT], json!({"success": true, "transaction": q.hash, "network": Network::Testnet3.id()}));
        // The same proof again, here and on a second server.
        for s in [s, Site::tips(settings, Some(db.clone())).await] {
            assert_eq!(tip(&s, paid.clone()).await["_meta"][RECEIPT]["errorReason"], "duplicate_settlement");
        }
        assert_eq!(db.tips_total(Network::Testnet3.id()).await.unwrap(), (1, 21));
    }
}
