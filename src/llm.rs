//! Chat completions through llm-gateway (apps/ai-bridge), which meters every call
//! against the bearer credential in billing and forwards to LiteLLM.
//!
//! Who pays is explicit on every call: the house key (edition, translations,
//! members' monthly allowance) or the member's own credential (beyond it).

use crate::config::Config;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

#[derive(Clone, Debug, PartialEq)]
pub enum LlmErr {
    /// The paying wallet is empty: {topup}.
    Funds,
    /// Credential unknown, or not scoped for `llm`.
    Denied,
    /// No house key configured for house-paid work.
    NoHouseKey,
    Failed(String),
}

impl std::fmt::Display for LlmErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmErr::Funds => write!(f, "not enough credit for inference"),
            LlmErr::Denied => write!(f, "this key may not use inference (scope it to llm)"),
            LlmErr::NoHouseKey => write!(f, "NEWS_HOUSE_KEY is not set"),
            LlmErr::Failed(e) => write!(f, "{e}"),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Payer {
    House,
    Member(String),
}

#[derive(Clone)]
pub struct Llm {
    url: String,
    house: Option<String>,
    json_mode: bool,
    http: reqwest::Client,
    gate: Arc<Semaphore>,
}

impl Llm {
    pub fn new(cfg: &Config) -> Self {
        Llm {
            url: cfg.llm_url.clone(),
            house: cfg.house_key.clone(),
            json_mode: cfg.llm_json_mode,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(cfg.llm_timeout_secs))
                .connect_timeout(Duration::from_secs(5))
                .build()
                .expect("http client"),
            gate: Arc::new(Semaphore::new(cfg.llm_concurrency.max(1))),
        }
    }

    pub fn house_configured(&self) -> bool {
        self.house.is_some()
    }

    /// One completion, parsed as JSON. Retries once without response_format if the
    /// model rejects it, and once more on unparseable output.
    pub async fn json(
        &self,
        payer: &Payer,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
    ) -> Result<Value, LlmErr> {
        let key = match payer {
            Payer::House => self.house.clone().ok_or(LlmErr::NoHouseKey)?,
            Payer::Member(c) => c.clone(),
        };
        let _permit = self.gate.acquire().await.map_err(|e| LlmErr::Failed(e.to_string()))?;
        let mut json_mode = self.json_mode;
        let mut last = String::new();
        for _ in 0..3 {
            match self.chat(&key, model, system, user, max_tokens, json_mode).await {
                Ok(text) => match extract_json(&text) {
                    Some(v) => return Ok(v),
                    None => last = "model returned no JSON".into(),
                },
                Err(LlmErr::Failed(e)) if json_mode && e.contains("400") => {
                    json_mode = false;
                    last = e;
                }
                Err(e @ LlmErr::Failed(_)) => last = e.to_string(),
                Err(e) => return Err(e),
            }
        }
        Err(LlmErr::Failed(last))
    }

    /// One streamed (or not) chat completion for the agent proxy, passed through as
    /// it comes. The body is built by the caller; this adds the paying key.
    pub async fn passthrough(&self, payer: &Payer, body: &Value) -> Result<reqwest::Response, LlmErr> {
        let key = match payer {
            Payer::House => self.house.clone().ok_or(LlmErr::NoHouseKey)?,
            Payer::Member(c) => c.clone(),
        };
        let r = self
            .http
            .post(format!("{}/v1/chat/completions", self.url))
            .bearer_auth(key)
            .json(body)
            .send()
            .await
            .map_err(|e| LlmErr::Failed(format!("llm-gateway unreachable: {e}")))?;
        match r.status().as_u16() {
            200 => Ok(r),
            402 => Err(LlmErr::Funds),
            401 | 403 => Err(LlmErr::Denied),
            s => Err(LlmErr::Failed(format!("llm {s}"))),
        }
    }

    async fn chat(
        &self,
        key: &str,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        json_mode: bool,
    ) -> Result<String, LlmErr> {
        let mut body = json!({
            "model": model,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
            "temperature": 0.2,
            "max_tokens": max_tokens,
            "stream": false,
        });
        if json_mode {
            body["response_format"] = json!({"type": "json_object"});
        }
        let r = self
            .http
            .post(format!("{}/v1/chat/completions", self.url))
            .bearer_auth(key)
            .json(&body)
            .send()
            .await
            .map_err(|e| LlmErr::Failed(format!("llm-gateway unreachable: {e}")))?;
        let st = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        match st {
            200 => {}
            402 => return Err(LlmErr::Funds),
            401 | 403 => return Err(LlmErr::Denied),
            s => {
                return Err(LlmErr::Failed(format!(
                    "llm {s}: {}",
                    v["error"]["message"].as_str().unwrap_or("")
                )));
            }
        }
        let msg = &v["choices"][0]["message"];
        Ok(msg["content"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or(msg["reasoning_content"].as_str())
            .unwrap_or("")
            .to_string())
    }
}

/// First JSON object/array in model output (code fences, chatter, <think> blocks).
pub fn extract_json(text: &str) -> Option<Value> {
    let t = match text.rfind("</think>") {
        Some(i) => &text[i + 8..],
        None => text,
    };
    if let Ok(v) = serde_json::from_str::<Value>(t.trim()) {
        return Some(v);
    }
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(s), Some(e)) = (t.find(open), t.rfind(close))
            && e > s
            && let Ok(v) = serde_json::from_str::<Value>(&t[s..=e])
        {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::extract_json;

    #[test]
    fn json_extraction() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```").unwrap()["a"], 1);
        assert_eq!(extract_json("<think>{x}</think> sure: [1,2]").unwrap()[1], 2);
        assert!(extract_json("no json here").is_none());
    }
}
