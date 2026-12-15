//! Client of the shared billing service's internal API (apps/billing, docs/08):
//! mutual TLS with a cert-manager client certificate + `Bearer SERVICE_TOKEN_NEWS`.
//!
//! news never sees an account number in the clear unless a member typed one: it
//! forwards the member's credential, and billing answers with a balance and a
//! pseudonymous per-service `subject` that keys comments and memberships.

use crate::config::Config;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone)]
pub struct Billing {
    url: String,
    token: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BillErr {
    /// Unknown account number or key.
    Unauthorized,
    /// The key is not scoped for `news`.
    Forbidden,
    /// Not enough credit.
    Funds { balance_micros: i64 },
    Unavailable(String),
}

#[derive(Debug, Clone)]
pub struct Verified {
    pub subject: String,
    pub balance_micros: i64,
}

fn http(cfg: &Config) -> Result<reqwest::Client, String> {
    let mut b = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .connect_timeout(Duration::from_secs(3));
    if let Some(t) = &cfg.billing_tls {
        let read = |p: &str| std::fs::read(p).map_err(|e| format!("{p}: {e}"));
        let ca = reqwest::Certificate::from_pem(&read(&t.ca_file)?)
            .map_err(|e| format!("{}: {e}", t.ca_file))?;
        let mut pem = read(&t.cert_file)?;
        pem.push(b'\n');
        pem.extend(read(&t.key_file)?);
        let id =
            reqwest::Identity::from_pem(&pem).map_err(|e| format!("client certificate: {e}"))?;
        // Trust only the private CA here, never the public web PKI.
        b = b
            .tls_built_in_root_certs(false)
            .add_root_certificate(ca)
            .identity(id)
            .https_only(true);
    }
    b.build().map_err(|e| e.to_string())
}

impl Billing {
    pub fn new(cfg: &Config) -> Result<Option<Self>, String> {
        let Some(url) = cfg.billing_url.clone() else {
            return Ok(None);
        };
        Ok(Some(Billing {
            url,
            token: cfg.billing_token.clone(),
            http: http(cfg)?,
        }))
    }

    async fn call(&self, path: &str, body: Value) -> Result<Value, BillErr> {
        let mut last = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            let r = match self
                .http
                .post(format!("{}{path}", self.url))
                .bearer_auth(&self.token)
                .json(&body)
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => {
                    last = e.to_string();
                    continue;
                }
            };
            let st = r.status().as_u16();
            let v: Value = r.json().await.unwrap_or(Value::Null);
            return match st {
                200 => Ok(v),
                401 => Err(BillErr::Unauthorized),
                403 => Err(BillErr::Forbidden),
                402 => Err(BillErr::Funds {
                    balance_micros: v["balance_micros"].as_i64().unwrap_or(0),
                }),
                s if s >= 500 => {
                    last = format!("billing {s}");
                    continue;
                }
                s => Err(BillErr::Unavailable(format!(
                    "billing {s}: {}",
                    v["error"].as_str().unwrap_or("")
                ))),
            };
        }
        Err(BillErr::Unavailable(last))
    }

    fn verified(v: &Value) -> Result<Verified, BillErr> {
        let subject = v["subject"].as_str().unwrap_or("").to_string();
        if subject.len() < 16 {
            // Older billing without per-service subjects (services/billing ≥ this PR).
            return Err(BillErr::Unavailable("billing returned no subject".into()));
        }
        Ok(Verified {
            subject,
            balance_micros: v["balance_micros"].as_i64().unwrap_or(0),
        })
    }

    pub async fn verify(&self, credential: &str) -> Result<Verified, BillErr> {
        let v = self.call("/v1/verify", json!({"credential": credential})).await?;
        Self::verified(&v)
    }

    /// One-shot charge, e.g. a month of membership.
    pub async fn charge(&self, credential: &str, micros: i64) -> Result<Verified, BillErr> {
        let v = self
            .call(
                "/v1/charge",
                json!({"credential": credential, "amount_micros": micros}),
            )
            .await?;
        Self::verified(&v)
    }
}
