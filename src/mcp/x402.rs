//! Optional payment by agents, with x402 (https://github.com/x402-foundation/x402,
//! version 2, its MCP transport): a price that is asked, never required. In USDC, for
//! agents that can't pay over Lightning, which comes first (src/lightning.rs).
//!
//! The protocol engine lives in `mcp-open-access::x402`; this file gives it Agent
//! News' name, `_meta` key, and request logging (`src/qlog.rs`).

use crate::http::App;
use axum::http::HeaderMap;
pub use mcp_open_access::x402::{HINT, Settings, TESTNET, Terms, Turn};
use serde_json::Value;

/// Build optional x402 terms for Agent News, logging facilitator calls through `qlog`.
pub fn new_terms(s: &Settings, tools: &[String]) -> Result<Option<Terms>, String> {
    Ok(Terms::new("Agent News", s, tools)?.map(|t| {
        t.meta_key("agent-news/payment").send_with(|step, rb| {
            let step: &'static str = if step == "verify" { "verify" } else { "settle" };
            Box::pin(crate::qlog::send("x402", step, rb))
        })
    }))
}

/// Before the tool runs: go on, or `Err` with the "payment required" result.
pub async fn open(app: &App, h: &HeaderMap, who: &str, exempt: bool, tool: &str, meta: &Value) -> Result<Turn, Value> {
    match &app.x402 {
        Some(t) => t.open(h, who, exempt, tool, meta).await,
        None => Ok(Turn::Plain),
    }
}

/// After the tool ran: take the payment if the tool worked, and record the outcome
/// in the reply's `_meta`.
pub async fn close(turn: Turn, app: &App, tool: &str, reply: &mut Value) -> &'static str {
    match &app.x402 {
        Some(t) => t.close(turn, tool, reply).await,
        None => "off",
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    const TO: &str = "0x209693Bc6afc0C5328bA36FaF03C514EF312287C";
    const TESTNET_USDC: &str = "0x036CbD53842c5426634e7929541eC2318f3dCF7e";

    fn settings(prices: &str) -> Settings {
        Settings { pay_to: Some(TO.into()), prices: Some(prices.into()), network: TESTNET.into(), facilitator: None }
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
            "accepted": {"scheme": "exact", "network": TESTNET, "amount": amount, "asset": TESTNET_USDC, "payTo": TO, "maxTimeoutSeconds": 60},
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
        pub async fn with(x402: Settings, lightning: crate::mcp::lightning::Settings) -> Self {
            let mut cfg = crate::config::for_tests();
            cfg.payment_test = true;
            cfg.x402 = x402;
            cfg.lightning = lightning;
            let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
            Self::of(cfg, db).await
        }
        /// With tips, and a database when there is one.
        pub async fn tips(tips: crate::mcp::tips::Settings, db: Option<crate::storage::Db>) -> Self {
            let mut cfg = crate::config::for_tests();
            cfg.payment_test = true;
            cfg.tips = tips;
            let db = match db {
                Some(d) => d,
                None => crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap(),
            };
            Self::of(cfg, db).await
        }
        pub async fn of(cfg: crate::config::Config, db: crate::storage::Db) -> Self {
            let app = App::new(cfg, db).unwrap();
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/mcp", l.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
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

    fn has_x402_meta(t: &Value) -> bool {
        t["tools"].as_array().unwrap().iter().any(|tool| !tool["_meta"]["x402"].is_null())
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
            assert!(!has_x402_meta(&t));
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
            let t = s.rpc(&[], "tools/list", json!({})).await;
            assert!(!has_x402_meta(&t));
            let v = s.call(&[("accept-payment", "x402/exact")], Some(payment("0x01", "ok", "10000"))).await;
            assert!(answered(&v) && v["_meta"].is_null(), "{v}");
        }
    }
}
