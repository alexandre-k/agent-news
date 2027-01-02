//! Chat completions through llm-gateway (apps/ai-bridge), which meters every call
//! against the bearer credential in billing and forwards to LiteLLM.
//!
//! Who pays is explicit on every call: the house key (edition, translations,
//! members' monthly allowance) or the member's own credential (beyond it).

pub mod activity;

use crate::config::Config;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// What makes a model's JSON answer count (`Llm::json_with`).
pub type Usable<'a> = Option<&'a (dyn Fn(&Value) -> bool + Sync)>;

/// Added to the instructions of every request that wants JSON back.
const JSON_ONLY: &str = "Reply with the JSON object only: no thinking aloud, no explanation, no Markdown.";
/// Added to the request after an answer ran out of room before its JSON.
const CUT_OFF: &str = "Your previous answer ran out of room before the JSON. Skip any reasoning and reply with the JSON object only.";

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

impl Payer {
    /// Which key pays, for the log; never the key itself.
    pub fn who(&self) -> &'static str {
        match self {
            Payer::House => "the house key (NEWS_HOUSE_KEY)",
            Payer::Member(_) => "the member's own account key",
        }
    }
}

/// A request that never got an answer: a timeout said as such (it is not retried).
fn unreachable(e: &reqwest::Error) -> LlmErr {
    if e.is_timeout() {
        LlmErr::Failed(format!("{TIMED_OUT} (LLM_TIMEOUT_SECS): {e}"))
    } else {
        LlmErr::Failed(format!("llm-gateway unreachable: {e}"))
    }
}

/// How long calls skip a site model the gateway refused before trying it again:
/// longer when the model itself is gone or has no working deployment, shorter when
/// it was only busy, slow or failing for a moment.
const SITE_REFUSED_FOR: Duration = Duration::from_secs(30 * 60);
const SITE_BUSY_FOR: Duration = Duration::from_secs(5 * 60);

/// An error that says the gateway has nowhere to send this model now: no healthy
/// deployment and no fallback group (a free model that OpenRouter dropped, or that
/// is rate-limited everywhere). The configured groups (fast, smart, tools) have
/// fallbacks, so a call sent to them instead can still be answered.
pub fn no_deployment(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    ["no healthy deployments", "no fallback model group", "no deployments available"].iter().any(|p| e.contains(p))
}

/// An error that says no model answers just now (none deployed, all busy, the gateway
/// away), so that the same request may well succeed later. A slow model, an unusable
/// answer or an empty wallet is something else.
pub fn away(e: &str) -> bool {
    let l = e.to_ascii_lowercase();
    no_deployment(e) || l.starts_with("llm 429") || l.starts_with("llm 5") || l.starts_with("llm-gateway unreachable")
}

/// An error that says the model itself can't serve a chat (not a chat model,
/// unknown, retired), as opposed to a busy or slow one.
pub fn unusable(e: &str) -> bool {
    let e = e.to_ascii_lowercase();
    e.starts_with("llm 404")
        || ["cannot be used with the chat/completions", "model not found", "no endpoints found", "is not a valid model", "does not exist", "invalid model"]
            .iter()
            .any(|p| e.contains(p))
}

pub const TIMED_OUT: &str = "the model did not answer in time";

/// Say in the log which key the gateway refused, for which model, and why.
fn log_refused(who: &str, model: &str, status: u16, v: &Value) {
    let why = v["error"]["message"].as_str().or(v["error"].as_str()).unwrap_or("no reason given");
    tracing::error!("llm {model}: llm-gateway refused {who} (HTTP {status}: {why})");
}

#[derive(Clone)]
pub struct Llm {
    url: String,
    house: Option<String>,
    json_mode: bool,
    http: reqwest::Client,
    gate: Arc<Semaphore>,
    slots: usize,
    /// One model for every call the site makes (analysis, plan, translation,
    /// rewrites), when an admin chose one: kv "site_model", reloaded each minute.
    site_model: Arc<std::sync::RwLock<String>>,
    /// The site's model follows the one an admin picks in the Research assistant.
    site_follow: Arc<std::sync::atomic::AtomicBool>,
    /// The site's model when the gateway refused it as unusable (not a chat model,
    /// not found), and when: calls go to the configured models for a while.
    site_refused: Arc<std::sync::RwLock<Option<(String, std::time::Instant, Duration)>>>,
    /// The last model tried when a call failed on its own model and on the
    /// configured group (MODEL_LAST, e.g. a small model on the workstation): slower
    /// to fail than to answer, so the site keeps going. Empty: none.
    last: String,
    /// Per-agent model overrides saved by admins in kv "agent_models", reloaded each minute.
    agent_models: Arc<std::sync::RwLock<std::collections::BTreeMap<String, String>>>,
    /// Active worker identity when running as a dedicated `agent <name>` container.
    worker_identity: Arc<std::sync::RwLock<Option<String>>>,
    /// Container-level AGENT_MODEL override (used in `agent <name>` worker mode).
    worker_model: Option<String>,
}

impl Llm {
    pub fn new(cfg: &Config) -> Self {
        Llm {
            last: cfg.agent_model_fallback.clone().unwrap_or_else(|| cfg.model_last.clone()),
            agent_models: Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: Arc::new(std::sync::RwLock::new(None)),
            worker_model: cfg.agent_model_override.clone(),
            url: cfg.llm_url.clone(),
            house: cfg.house_key.clone(),
            json_mode: cfg.llm_json_mode,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(cfg.llm_timeout_secs))
                .connect_timeout(Duration::from_secs(5))
                .build()
                .expect("http client"),
            gate: Arc::new(Semaphore::new(cfg.llm_concurrency.max(1))),
            slots: cfg.llm_concurrency.max(1),
            site_model: Arc::new(std::sync::RwLock::new(String::new())),
            site_follow: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            site_refused: Arc::new(std::sync::RwLock::new(None)),
        }
    }

    /// The model every call of the site goes to, when an admin set one.
    pub fn site_model(&self) -> String {
        self.site_model.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_site_model(&self, m: &str) {
        let m = m.trim().to_string();
        let mut g = self.site_model.write().unwrap_or_else(|e| e.into_inner());
        if *g != m {
            if m.is_empty() {
                tracing::info!("llm: back to the configured models (MODEL_ANALYSIS, MODEL_FAST, MODEL_TRANSLATE)");
            } else {
                tracing::info!("llm: every model call of the site now goes to {m}");
            }
            *g = m;
        }
    }

    /// Follow what an admin saved (kv "site_model" and kv "agent_models"); run at start and each minute.
    pub async fn load_site_model(&self, db: &crate::storage::Db) {
        let v = db.kv_get("site_model").await.ok().flatten().map(|(v, _)| v).unwrap_or_default();
        self.set_site_model(v["model"].as_str().unwrap_or(""));
        self.set_follow(v["follow"].as_bool().unwrap_or(false));
        self.load_agent_models(db).await;
    }

    /// Load per-agent model overrides from kv "agent_models".
    pub async fn load_agent_models(&self, db: &crate::storage::Db) {
        let v = db.kv_get("agent_models").await.ok().flatten().map(|(v, _)| v).unwrap_or_default();
        let mut map = std::collections::BTreeMap::new();
        if let Some(obj) = v["models"].as_object().or_else(|| v.as_object()) {
            for (k, val) in obj {
                if let Some(m) = val.as_str().map(str::trim).filter(|m| !m.is_empty()) {
                    map.insert(k.trim().to_string(), m.to_string());
                }
            }
        }
        self.set_agent_models(map);
    }

    pub fn agent_models(&self) -> std::collections::BTreeMap<String, String> {
        self.agent_models.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn set_agent_models(&self, map: std::collections::BTreeMap<String, String>) {
        *self.agent_models.write().unwrap_or_else(|e| e.into_inner()) = map;
    }

    /// Set the identity of this process when running in `agent <name>` worker mode.
    pub fn set_worker_identity(&self, id: Option<String>) {
        *self.worker_identity.write().unwrap_or_else(|e| e.into_inner()) = id;
    }

    pub fn worker_identity(&self) -> Option<String> {
        self.worker_identity.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Resolve a model for a specific agent identity with precedence:
    /// `kv "agent_models"` > container `AGENT_MODEL` > `kv "site_model"` > fallback.
    pub fn route_for(&self, agent: &str, model: &str) -> String {
        let map = self.agent_models.read().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = map.get(agent).filter(|m| !m.is_empty() && !self.refused(m)) {
            return m.clone();
        }
        let canon = crate::telemetry::agent_identity(agent);
        if let Some(m) = map.get(canon).filter(|m| !m.is_empty() && !self.refused(m)) {
            return m.clone();
        }
        drop(map);
        if self.worker_identity().as_deref() == Some(agent)
            && let Some(wm) = self.worker_model.as_deref().filter(|m| !m.is_empty() && !self.refused(m))
        {
            return wm.to_string();
        }
        let m = self.site_model();
        if m.is_empty() || self.refused(&m) { model.to_string() } else { m }
    }

    pub fn follows(&self) -> bool {
        self.site_follow.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn set_follow(&self, on: bool) {
        self.site_follow.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    /// The model a call goes to: per-agent override (task-local scope or worker mode),
    /// else container AGENT_MODEL, else the site's chosen one, else the one asked for.
    pub fn route(&self, model: &str) -> String {
        if let Some(id) = scoped_agent().or_else(|| self.worker_identity()) {
            return self.route_for(&id, model);
        }
        let m = self.site_model();
        if m.is_empty() || self.refused(&m) { model.to_string() } else { m }
    }

    /// Whether this site model failed recently (see `refuse_site`).
    fn refused(&self, m: &str) -> bool {
        let g = self.site_refused.read().unwrap_or_else(|e| e.into_inner());
        matches!(&*g, Some((r, at, d)) if r == m && at.elapsed() < *d)
    }

    /// The site model the gateway refused, if it still stands: shown to admins.
    pub fn site_refused(&self) -> Option<String> {
        let m = self.site_model();
        (!m.is_empty() && self.refused(&m)).then_some(m)
    }

    /// Whether `model` came from an explicit per-agent override in `kv "agent_models"`.
    fn is_agent_override(&self, model: &str) -> bool {
        let map = self.agent_models.read().unwrap_or_else(|e| e.into_inner());
        scoped_agent().or_else(|| self.worker_identity()).is_some_and(|id| {
            let canon = crate::telemetry::agent_identity(&id);
            map.get(&id).is_some_and(|m| m == model) || map.get(canon).is_some_and(|m| m == model)
        })
    }

    /// After the site's model failed: send calls to the configured models (which
    /// have fallbacks) for a while, so one model an admin chose can't stop the site.
    fn refuse_site(&self, m: &str, why: &str) {
        if self.is_agent_override(m) {
            tracing::warn!("llm: agent override {m} failed ({why}); falling back for this call only");
            return;
        }
        let d = if unusable(why) || no_deployment(why) { SITE_REFUSED_FOR } else { SITE_BUSY_FOR };
        tracing::error!("llm: the site's model {m} failed ({why}); using the configured models for {} minutes", d.as_secs() / 60);
        *self.site_refused.write().unwrap_or_else(|e| e.into_inner()) = Some((m.to_string(), std::time::Instant::now(), d));
    }

    /// Model calls at once (LLM_CONCURRENCY), and how many are free now.
    pub fn slots(&self) -> (usize, usize) {
        (self.slots, self.gate.available_permits())
    }

    pub fn house_configured(&self) -> bool {
        self.house.is_some()
    }

    /// One completion, parsed as JSON. Retries once without response_format if the
    /// model rejects it, and once more on unparseable output.
    pub async fn json(&self, payer: &Payer, model: &str, system: &str, user: &str, max_tokens: u32) -> Result<Value, LlmErr> {
        self.json_with(payer, model, system, user, max_tokens, None).await
    }

    /// `json`, where an answer only counts when `usable` says it holds something.
    /// A model that answers with the shape's empty strings, or is cut off before
    /// the lists and only its first fields can be saved, is asked again with more
    /// room, and then the fallback models are, as when it fails.
    pub async fn json_with(&self, payer: &Payer, model: &str, system: &str, user: &str, max_tokens: u32, usable: Usable<'_>) -> Result<Value, LlmErr> {
        use tracing::Instrument as _;
        let routed = self.route(model);
        let started = std::time::Instant::now();
        let prompt_hash = crate::telemetry::prompt_hash(system);
        let prompt_preview = crate::telemetry::clip_captured(user, false);
        let span = tracing::info_span!(
            "llm.call",
            gen_ai.request.model = %routed,
            gen_ai.system = "litellm",
            agent.prompt.hash = %prompt_hash,
            agent.prompt.text = %prompt_preview,
            llm.caller = %payer.who(),
            llm.mode = "json",
            max_tokens = max_tokens,
        );
        let r = async {
            let mut r = self.json_inner(payer, &routed, system, user, max_tokens, None, usable).await;
            // The site's own model failed: the configured group, with its fallbacks, answers.
            if let Err(LlmErr::Failed(e)) = &r
                && routed != model
            {
                self.refuse_site(&routed, &e.clone());
                r = self.json_inner(payer, model, system, user, max_tokens, None, usable).await;
            }
            if let Err(LlmErr::Failed(e)) = &r
                && self.last_resort(model, &routed)
            {
                tracing::warn!("llm: {model} failed ({e}); trying the last model, {}", self.last);
                r = self.json_inner(payer, &self.last, system, user, max_tokens, None, usable).await;
            }
            r
        }
        .instrument(span)
        .await;
        let status = if r.is_ok() { "ok" } else { "error" };
        crate::telemetry::record_llm_call(&routed, payer.who(), status, started.elapsed().as_secs_f64());
        r
    }

    /// Whether a call that failed on `model` (and the site's `routed` one) has a
    /// last model of its own to try.
    fn last_resort(&self, model: &str, routed: &str) -> bool {
        !self.last.is_empty() && self.last != model && self.last != routed
    }

    /// A plain-text completion, streamed to `progress`; `(text, finish reason)`.
    /// For long writing (a whole article), where JSON would cost room and
    /// escaping, and a reasoning model's thinking must be told from its answer.
    pub async fn text_streamed(&self, payer: &Payer, model: &str, system: &str, user: &str, max_tokens: u32, progress: &Progress) -> Result<(String, String), LlmErr> {
        use tracing::Instrument as _;
        let key = match payer {
            Payer::House => self.house.clone().ok_or(LlmErr::NoHouseKey)?,
            Payer::Member(c) => c.clone(),
        };
        let routed = self.route(model);
        let started = std::time::Instant::now();
        let prompt_hash = crate::telemetry::prompt_hash(system);
        let prompt_preview = crate::telemetry::clip_captured(user, false);
        let span = tracing::info_span!(
            "llm.call",
            gen_ai.request.model = %routed,
            gen_ai.system = "litellm",
            agent.prompt.hash = %prompt_hash,
            agent.prompt.text = %prompt_preview,
            llm.caller = %payer.who(),
            llm.mode = "stream",
            max_tokens = max_tokens,
        );
        let r = async {
            let act = crate::llm::activity::start("model", &routed);
            act.state(format!("waiting for a model slot ({} of {} free)", self.gate.available_permits(), self.slots));
            let _permit = self.gate.acquire().await.map_err(|e| LlmErr::Failed(e.to_string()))?;
            act.state("writing (streamed)");
            let mut r = self.streamed(&key, payer.who(), &routed, system, user, max_tokens, false, progress).await;
            if let Err(LlmErr::Failed(e)) = &r
                && routed != model
            {
                self.refuse_site(&routed, e);
                r = self.streamed(&key, payer.who(), model, system, user, max_tokens, false, progress).await;
            }
            if let Err(LlmErr::Failed(e)) = &r
                && self.last_resort(model, &routed)
            {
                tracing::warn!("llm: {model} failed ({e}); trying the last model, {}", self.last);
                r = self.streamed(&key, payer.who(), &self.last, system, user, max_tokens, false, progress).await;
            }
            match &r {
                Ok(_) => act.ok(),
                Err(e) => act.fail(&e.to_string()),
            }
            r
        }
        .instrument(span)
        .await;
        let status = if r.is_ok() { "ok" } else { "error" };
        crate::telemetry::record_llm_call(&routed, payer.who(), status, started.elapsed().as_secs_f64());
        r
    }

    #[allow(clippy::too_many_arguments)]
    async fn json_inner(
        &self,
        payer: &Payer,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        progress: Option<&Progress>,
        usable: Usable<'_>,
    ) -> Result<Value, LlmErr> {
        let key = match payer {
            Payer::House => self.house.clone().ok_or(LlmErr::NoHouseKey)?,
            Payer::Member(c) => c.clone(),
        };
        let act = crate::llm::activity::start("model", model);
        act.state(format!("waiting for a model slot ({} of {} free)", self.gate.available_permits(), self.slots));
        let waited = std::time::Instant::now();
        let _permit = self.gate.acquire().await.map_err(|e| LlmErr::Failed(e.to_string()))?;
        if waited.elapsed() >= Duration::from_secs(2) {
            crate::editorial::runs::step("slot", true, json!({"ms": waited.elapsed().as_millis() as u64}));
        }
        let mut json_mode = self.json_mode;
        let mut max_tokens = max_tokens;
        let mut last = String::new();
        // Free reasoning models often think aloud in the answer itself and run out
        // of room before the JSON: ask for the JSON alone, and after such a cut,
        // say so, turn off thinking, and allow much more room.
        let system = format!("{system}\n\n{JSON_ONLY}");
        let mut user = user.to_string();
        let mut nudged = false;
        let mut skip_thinking = no_reasoning();
        for attempt in 1..=3u32 {
            act.attempt(attempt);
            act.state(format!("asking for JSON, attempt {attempt} of 3, up to {max_tokens} tokens"));
            if attempt > 1 {
                act.retry_error(&last);
            }
            let reply = if skip_thinking && !no_reasoning() {
                with_reasoning(false, async {
                    match progress {
                        Some(p) => self.streamed(&key, payer.who(), model, &system, &user, max_tokens, json_mode, p).await,
                        None => self.asked(&key, payer.who(), model, &system, &user, max_tokens, json_mode).await,
                    }
                })
                .await
            } else {
                match progress {
                    Some(p) => self.streamed(&key, payer.who(), model, &system, &user, max_tokens, json_mode, p).await,
                    None => self.asked(&key, payer.who(), model, &system, &user, max_tokens, json_mode).await,
                }
            };
            match reply {
                Ok((text, finish)) => match extract_json(&text).or_else(|| repair_json(&text)) {
                    Some(v) if usable.is_none_or(|ok| ok(&v)) => {
                        act.ok();
                        return Ok(v);
                    }
                    Some(_) => {
                        last = format!(
                            "model answered with nothing usable ({} characters, finish {})",
                            text.trim().chars().count(),
                            if finish.is_empty() { "unknown" } else { &finish }
                        );
                        crate::editorial::runs::step("check", false, json!({"reason": crate::editorial::runs::reason(&last), "error": last, "again": attempt < 3}));
                        if finish == "length" {
                            max_tokens = (max_tokens * 3).min(16_000);
                            skip_thinking = true;
                            if !nudged {
                                user.push_str(&format!("\n\n{CUT_OFF}"));
                                nudged = true;
                            }
                        }
                    }
                    None => {
                        // Say what came back, so the log shows why: an empty answer
                        // (often a busy free model), or one cut off at the limit.
                        let shown: String = text.trim().chars().take(160).collect();
                        last = format!(
                            "model returned no JSON ({} characters, finish {}{})",
                            text.trim().chars().count(),
                            if finish.is_empty() { "unknown" } else { &finish },
                            if shown.is_empty() { String::new() } else { format!(": {shown}") }
                        );
                        crate::editorial::runs::step("check", false, json!({"reason": crate::editorial::runs::reason(&last), "error": last, "again": attempt < 3}));
                        if finish == "length" {
                            max_tokens = (max_tokens * 3).min(16_000);
                            skip_thinking = true;
                            if !nudged {
                                user.push_str(&format!("\n\n{CUT_OFF}"));
                                nudged = true;
                            }
                        }
                    }
                },
                // The model can't serve this at all: trying again only waits.
                Err(LlmErr::Failed(e)) if unusable(&e) || no_deployment(&e) => {
                    act.fail(&e);
                    return Err(LlmErr::Failed(e));
                }
                Err(LlmErr::Failed(e)) if json_mode && e.contains("400") => {
                    json_mode = false;
                    last = e;
                }
                // Waiting the full timeout again would only double the wait.
                Err(e @ LlmErr::Failed(_)) if e.to_string().contains(TIMED_OUT) => {
                    act.fail(&e.to_string());
                    return Err(e);
                }
                Err(e @ LlmErr::Failed(_)) => last = e.to_string(),
                Err(e) => {
                    act.fail(&e.to_string());
                    return Err(e);
                }
            }
        }
        act.fail(&last);
        Err(LlmErr::Failed(last))
    }

    /// One streamed (or not) chat completion for the agent proxy, passed through as
    /// it comes. The body is built by the caller; this adds the paying key.
    pub async fn passthrough(&self, payer: &Payer, body: &Value) -> Result<reqwest::Response, LlmErr> {
        let key = match payer {
            Payer::House => self.house.clone().ok_or(LlmErr::NoHouseKey)?,
            Payer::Member(c) => c.clone(),
        };
        let detail = format!("assistant, model {}, paid by {}", body["model"].as_str().unwrap_or("?"), payer.who());
        let r = crate::qlog::send_streamed("llm", &detail, self.http.post(format!("{}/v1/chat/completions", self.url)).bearer_auth(key).json(body))
            .await
            .map_err(|e| unreachable(&e))?;
        match r.status().as_u16() {
            200 => Ok(r),
            402 => Err(LlmErr::Funds),
            s @ (401 | 403) => {
                let v: Value = r.json().await.unwrap_or(Value::Null);
                log_refused(payer.who(), body["model"].as_str().unwrap_or("?"), s, &v);
                Err(LlmErr::Denied)
            }
            s => Err(LlmErr::Failed(format!("llm {s}"))),
        }
    }

    /// `chat`, kept as a step of the run it is part of (src/editorial/runs.rs).
    #[allow(clippy::too_many_arguments)]
    async fn asked(&self, key: &str, who: &str, model: &str, system: &str, user: &str, max_tokens: u32, json_mode: bool) -> Result<(String, String), LlmErr> {
        let started = std::time::Instant::now();
        let r = self.chat(key, who, model, system, user, max_tokens, json_mode).await;
        kept(model, system, user, max_tokens, started, &r);
        r.map(|(text, finish, _)| (text, finish))
    }

    /// `chat_streamed`, kept as a step in the same way.
    #[allow(clippy::too_many_arguments)]
    async fn streamed(&self, key: &str, who: &str, model: &str, system: &str, user: &str, max_tokens: u32, json_mode: bool, progress: &Progress) -> Result<(String, String), LlmErr> {
        let started = std::time::Instant::now();
        let r = self.chat_streamed(key, who, model, system, user, max_tokens, json_mode, progress).await.map(|(text, finish)| (text, finish, (0, 0)));
        kept(model, system, user, max_tokens, started, &r);
        r.map(|(text, finish, _)| (text, finish))
    }

    /// `chat`, streamed (server-sent events): the text is gathered as it comes and
    /// `progress` is told about it, at most a few times a second.
    #[allow(clippy::too_many_arguments)]
    async fn chat_streamed(
        &self,
        key: &str,
        who: &str,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        json_mode: bool,
        progress: &Progress,
    ) -> Result<(String, String), LlmErr> {
        use futures_util::StreamExt;
        let mut body = json!({
            "model": model,
            "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}],
            "temperature": 0.2,
            "max_tokens": max_tokens,
            "stream": true,
        });
        if json_mode {
            body["response_format"] = json!({"type": "json_object"});
        }
        apply_reasoning(&mut body);
        let detail = format!("model {model}, paid by {who}, max {max_tokens} tokens, streamed, instructions {} + request {} characters", system.chars().count(), user.chars().count());
        let r = crate::qlog::send_streamed("llm", &detail, self.http.post(format!("{}/v1/chat/completions", self.url)).bearer_auth(key).json(&body))
            .await
            .map_err(|e| unreachable(&e))?;
        let st = r.status().as_u16();
        if st != 200 {
            let v: Value = r.json().await.unwrap_or(Value::Null);
            return match st {
                402 => Err(LlmErr::Funds),
                401 | 403 => {
                    log_refused(who, model, st, &v);
                    Err(LlmErr::Denied)
                }
                s => Err(LlmErr::Failed(format!("llm {s}: {}", v["error"]["message"].as_str().unwrap_or("")))),
            };
        }
        let (mut text, mut thinking, mut finish, mut buf) = (String::new(), String::new(), String::new(), String::new());
        let mut last = std::time::Instant::now();
        let mut bytes = r.bytes_stream();
        while let Some(chunk) = bytes.next().await {
            let chunk = chunk.map_err(|e| LlmErr::Failed(format!("llm stream: {e}")))?;
            buf.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(nl) = buf.find('\n') {
                let line: String = buf.drain(..=nl).collect();
                let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else { continue };
                if data == "[DONE]" {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
                let c = &v["choices"][0];
                if let Some(t) = c["delta"]["content"].as_str() {
                    text.push_str(t);
                }
                if let Some(t) = c["delta"]["reasoning_content"].as_str().or(c["delta"]["reasoning"].as_str()) {
                    thinking.push_str(t);
                }
                if let Some(f) = c["finish_reason"].as_str() {
                    finish = f.to_string();
                }
            }
            if last.elapsed().as_millis() >= 400 {
                progress(&text, &thinking);
                last = std::time::Instant::now();
            }
        }
        progress(&text, &thinking);
        // Like `chat`: a reasoning model may leave its answer in the reasoning.
        tracing::debug!(model, finish = %finish, "llm {model}: streamed {} characters of answer and {} of thinking (finish {})",
            text.chars().count(), thinking.chars().count(), if finish.is_empty() { "unknown" } else { &finish });
        let out = if text.trim().is_empty() { thinking } else { text };
        Ok((out, finish))
    }

    #[allow(clippy::too_many_arguments)]
    async fn chat(
        &self,
        key: &str,
        who: &str,
        model: &str,
        system: &str,
        user: &str,
        max_tokens: u32,
        json_mode: bool,
    ) -> Result<Answered, LlmErr> {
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
        apply_reasoning(&mut body);
        let detail = format!(
            "model {model}, paid by {who}, max {max_tokens} tokens, instructions {} + request {} characters",
            system.chars().count(),
            user.chars().count()
        );
        let r = crate::qlog::send("llm", &detail, self.http.post(format!("{}/v1/chat/completions", self.url)).bearer_auth(key).json(&body))
            .await
            .map_err(|e| unreachable(&e))?;
        let st = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or(Value::Null);
        match st {
            200 => {}
            402 => return Err(LlmErr::Funds),
            401 | 403 => {
                log_refused(who, model, st, &v);
                return Err(LlmErr::Denied);
            }
            s => {
                return Err(LlmErr::Failed(format!(
                    "llm {s}: {}",
                    v["error"]["message"].as_str().unwrap_or("")
                )));
            }
        }
        let msg = &v["choices"][0]["message"];
        let finish = v["choices"][0]["finish_reason"].as_str().unwrap_or("").to_string();
        let text = msg["content"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or(msg["reasoning_content"].as_str().filter(|s| !s.trim().is_empty()))
            .or(msg["reasoning"].as_str())
            .unwrap_or("")
            .to_string();
        let tokens = |k: &str| v["usage"][k].as_u64().unwrap_or(0);
        tracing::debug!(model, finish = %finish, "llm {model}: answered {} characters (finish {}, {} tokens in, {} out)",
            text.chars().count(), if finish.is_empty() { "unknown" } else { &finish },
            tokens("prompt_tokens"), tokens("completion_tokens"));
        Ok((text, finish, (tokens("prompt_tokens"), tokens("completion_tokens"))))
    }
}

// Task-local override naming the agent identity for the duration of a scoped job
// (so in-process spawns inside the web pod still honor kv "agent_models").
tokio::task_local! {
    static AGENT_ID: String;
}

/// Run `fut` routing LLM calls under `agent` (checked before `worker_identity()`).
/// The inner future is heap-pinned to keep caller async state machines small on the stack.
pub async fn with_agent<F: std::future::Future>(agent: &str, fut: F) -> F::Output {
    AGENT_ID.scope(agent.to_string(), Box::pin(fut)).await
}

/// Like `with_agent`, but keeps an outer scoped identity (e.g. `fixitus` calling `builds::run`).
pub async fn with_default_agent<F: std::future::Future>(agent: &str, fut: F) -> F::Output {
    if scoped_agent().is_some() {
        Box::pin(fut).await
    } else {
        AGENT_ID.scope(agent.to_string(), Box::pin(fut)).await
    }
}

fn scoped_agent() -> Option<String> {
    AGENT_ID.try_with(Clone::clone).ok()
}

// Task-local override asking OpenRouter / LiteLLM to disable reasoning tokens
// (`"reasoning": {"enabled": false}`) for the duration of a scoped job.
tokio::task_local! {
    static NO_REASONING: bool;
}

/// Run `fut` with reasoning explicitly enabled or disabled on every LLM request it makes.
pub async fn with_reasoning<F: std::future::Future>(enabled: bool, fut: F) -> F::Output {
    NO_REASONING.scope(!enabled, Box::pin(fut)).await
}

fn no_reasoning() -> bool {
    NO_REASONING.try_with(|v| *v).unwrap_or(false)
}

fn apply_reasoning(body: &mut Value) {
    if no_reasoning() {
        body["reasoning"] = json!({"enabled": false});
        body["chat_template_kwargs"] = json!({"enable_thinking": false});
    }
}

/// A completion's text, why it stopped, and its tokens in and out.
type Answered = (String, String, (u64, u64));

fn kept(model: &str, system: &str, user: &str, max_tokens: u32, started: std::time::Instant, r: &Result<Answered, LlmErr>) {
    let r = r.as_ref().map(|(text, finish, (tokens_in, tokens_out))| crate::editorial::runs::Reply { text, finish, tokens_in: *tokens_in, tokens_out: *tokens_out }).map_err(LlmErr::to_string);
    crate::editorial::runs::model_call(model, system, user, max_tokens, started, r);
}

/// Told the answer and the reasoning so far while a streamed completion comes in.
pub type Progress = dyn Fn(&str, &str) + Send + Sync;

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

/// A JSON object cut off by the token limit: drop the unfinished last part and
/// close what is open, so the complete items before it are kept.
pub fn repair_json(text: &str) -> Option<Value> {
    let t = match text.rfind("</think>") {
        Some(i) => &text[i + 8..],
        None => text,
    };
    let start = t.find('{')?;
    let t = &t[start..];
    // Positions after each complete value inside a container (after a , or a
    // closing bracket), with the stack of open brackets at that point.
    let mut stack: Vec<char> = vec![];
    let mut cuts: Vec<(usize, Vec<char>)> = vec![];
    let (mut in_str, mut esc) = (false, false);
    for (i, c) in t.char_indices() {
        if in_str {
            match (esc, c) {
                (true, _) => esc = false,
                (false, '\\') => esc = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '{' | '[' => stack.push(c),
            '}' | ']' => {
                stack.pop();
                if stack.is_empty() {
                    return serde_json::from_str(&t[..=i]).ok();
                }
                cuts.push((i + 1, stack.clone()));
            }
            ',' => cuts.push((i, stack.clone())),
            _ => {}
        }
    }
    for (at, open) in cuts.into_iter().rev() {
        let mut s = t[..at].trim_end().trim_end_matches(',').to_string();
        for o in open.iter().rev() {
            s.push(if *o == '{' { '}' } else { ']' });
        }
        if let Ok(v) = serde_json::from_str::<Value>(&s) {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{LlmErr, away, extract_json, repair_json, unusable};

    /// A site model the gateway refuses as not a chat model: the call is answered by
    /// the configured model, and later calls skip the refused one.
    #[tokio::test]
    async fn refused_site_model_falls_back() {
        use axum::{Json, Router, routing::post};
        use serde_json::{Value, json};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let gw = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(b): Json<Value>| {
                let s2 = s2.clone();
                async move {
                    let m = b["model"].as_str().unwrap_or("").to_string();
                    s2.lock().unwrap().push(m.clone());
                    if m == "perplexity/pplx-decider-flash-v1.3:free" {
                        (axum::http::StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "perplexity/pplx-decider-flash-v1.3:free is a decisions model and cannot be used with the chat/completions endpoint."}})))
                    } else {
                        (axum::http::StatusCode::OK, Json(json!({"choices": [{"message": {"content": "{\"ok\": true}"}, "finish_reason": "stop"}]})))
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, gw).await.unwrap() });
        let llm = super::Llm {
            url,
            house: Some("bk_test".into()),
            json_mode: true,
            http: reqwest::Client::new(),
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            slots: 2,
            site_model: std::sync::Arc::new(std::sync::RwLock::new(String::new())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: String::new(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(None)),
            worker_model: None,
        };
        llm.set_site_model("perplexity/pplx-decider-flash-v1.3:free");
        let v = llm.json(&super::Payer::House, "smart", "s", "u", 100).await.expect("answered by the configured model");
        assert_eq!(v["ok"], true);
        assert_eq!(llm.site_refused().as_deref(), Some("perplexity/pplx-decider-flash-v1.3:free"));
        assert_eq!(llm.route("fast"), "fast");
        llm.json(&super::Payer::House, "fast", "s", "u", 100).await.unwrap();
        // One refused call, then only configured models: no retries on the bad one.
        assert_eq!(*seen.lock().unwrap(), vec!["perplexity/pplx-decider-flash-v1.3:free", "smart", "fast"]);
        // Choosing another model clears it.
        llm.set_site_model("z-ai/glm-5.3:free");
        assert_eq!(llm.route("fast"), "z-ai/glm-5.3:free");
    }

    /// A site model with no healthy deployment and no fallback group (the error of
    /// Dec 23 on nvidia/nemotron-3.5-lightning:free): the call goes to the
    /// configured group, which has fallbacks, instead of stopping the story.
    #[tokio::test]
    async fn site_model_without_deployment_falls_back() {
        use axum::{Json, Router, routing::post};
        use serde_json::{Value, json};
        const BAD: &str = "nvidia/nemotron-3.5-lightning:free";
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let gw = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(b): Json<Value>| {
                let s2 = s2.clone();
                async move {
                    let m = b["model"].as_str().unwrap_or("").to_string();
                    s2.lock().unwrap().push(m.clone());
                    if m == BAD {
                        (axum::http::StatusCode::BAD_REQUEST, Json(json!({"error": {"message": "litellm.BadRequestError: You passed in model=nvidia/nemotron-3.5-lightning:free. There are no healthy deployments for this model. No fallback model group found for original model_group=nvidia/nemotron-3.5-lightning:free. Fallbacks=[{'fast': ['free-backup']}]"}})))
                    } else {
                        (axum::http::StatusCode::OK, Json(json!({"choices": [{"message": {"content": "{\"ok\": true}"}, "finish_reason": "stop"}]})))
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, gw).await.unwrap() });
        let llm = super::Llm {
            url,
            house: Some("bk_test".into()),
            json_mode: true,
            http: reqwest::Client::new(),
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            slots: 2,
            site_model: std::sync::Arc::new(std::sync::RwLock::new(String::new())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: String::new(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(None)),
            worker_model: None,
        };
        llm.set_site_model(BAD);
        let v = llm.json(&super::Payer::House, "fast", "s", "u", 100).await.expect("answered by the configured group");
        assert_eq!(v["ok"], true);
        llm.json(&super::Payer::House, "smart", "s", "u", 100).await.unwrap();
        // One try on the bad model (no second try without JSON mode), then the groups.
        assert_eq!(*seen.lock().unwrap(), vec![BAD, "fast", "smart"]);
        assert!(super::no_deployment("llm 400: litellm.BadRequestError: You passed in model=x:free. There are no healthy deployments for this model"));
    }

    /// When the site model and the configured group both fail, the last model answers.
    #[tokio::test]
    async fn last_model_answers_when_all_else_fails() {
        use axum::{Json, Router, routing::post};
        use serde_json::{Value, json};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let gw = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(b): Json<Value>| {
                let s2 = s2.clone();
                async move {
                    let m = b["model"].as_str().unwrap_or("").to_string();
                    s2.lock().unwrap().push(m.clone());
                    if m == "local-small" {
                        (axum::http::StatusCode::OK, Json(json!({"choices": [{"message": {"content": "{\"ok\": true}"}, "finish_reason": "stop"}]})))
                    } else {
                        (axum::http::StatusCode::TOO_MANY_REQUESTS, Json(json!({"error": {"message": "rate limited"}})))
                    }
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, gw).await.unwrap() });
        let llm = super::Llm {
            url,
            house: Some("bk_test".into()),
            json_mode: false,
            http: reqwest::Client::new(),
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            slots: 2,
            site_model: std::sync::Arc::new(std::sync::RwLock::new(String::new())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: "local-small".into(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(None)),
            worker_model: None,
        };
        llm.set_site_model("x/y:free");
        let v = llm.json(&super::Payer::House, "fast", "s", "u", 100).await.expect("answered by the last model");
        assert_eq!(v["ok"], true);
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.last().map(String::as_str), Some("local-small"));
        assert!(seen.contains(&"x/y:free".to_string()) && seen.contains(&"fast".to_string()));
    }

    /// A model that keeps answering with nothing in it (the shape's empty strings,
    /// or a headline cut off before the lists): `json` takes it as it is, but
    /// `json_with` asks again with more room and then the last model.
    #[tokio::test]
    async fn an_empty_answer_goes_to_the_next_model() {
        use axum::{Json, Router, routing::post};
        use serde_json::{Value, json};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<(String, u64)>::new()));
        let s2 = seen.clone();
        let gw = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(b): Json<Value>| {
                let s2 = s2.clone();
                async move {
                    let m = b["model"].as_str().unwrap_or("").to_string();
                    s2.lock().unwrap().push((m.clone(), b["max_tokens"].as_u64().unwrap_or(0)));
                    let (content, finish) = if m == "local-small" {
                        ("{\"title\": \"T\", \"happened\": [{\"text\": \"The vote passed.\"}]}", "stop")
                    } else {
                        ("{\"title\": \"T\", \"dek\": \"D\", \"happened\": [{\"text\": \"", "length")
                    };
                    Json(json!({"choices": [{"message": {"content": content}, "finish_reason": finish}]}))
                }
            }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, gw).await.unwrap() });
        let llm = super::Llm {
            url,
            house: Some("bk_test".into()),
            json_mode: false,
            http: reqwest::Client::new(),
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
            slots: 2,
            site_model: std::sync::Arc::new(std::sync::RwLock::new(String::new())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: "local-small".into(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(None)),
            worker_model: None,
        };
        // Without a check, the repaired headline is the answer, as before.
        let v = llm.json(&super::Payer::House, "fast", "s", "u", 100).await.unwrap();
        assert_eq!(v["title"], "T");
        assert_eq!(seen.lock().unwrap().len(), 1);
        seen.lock().unwrap().clear();
        let has_points = |v: &Value| v["happened"].as_array().is_some_and(|x| x.iter().any(|p| p["text"].as_str().is_some_and(|t| !t.is_empty())));
        let v = llm.json_with(&super::Payer::House, "fast", "s", "u", 100, Some(&has_points as &(dyn Fn(&Value) -> bool + Sync))).await.expect("answered by the last model");
        assert_eq!(v["happened"][0]["text"], "The vote passed.");
        let seen = seen.lock().unwrap().clone();
        // Three tries on the cut model, each with more room, then the last model.
        assert_eq!(seen.iter().map(|(m, _)| m.as_str()).collect::<Vec<_>>(), vec!["fast", "fast", "fast", "local-small"]);
        assert_eq!(seen[1].1, 300);
    }

    #[test]
    fn unusable_models() {
        assert!(unusable("llm 400: litellm.BadRequestError: OpenrouterException - perplexity/pplx-decider-flash-v1.3:free is a decisions model and cannot be used with the chat/completions endpoint."));
        assert!(unusable("llm 404: model not found"));
        assert!(unusable("llm 400: No endpoints found for x/y:free."));
        assert!(!unusable("llm 429: rate limited"));
        assert!(!unusable("llm 400: response_format is not supported"));
        assert!(!unusable("the model did not answer in time"));
    }

    #[test]
    fn no_model_for_now() {
        assert!(away("llm 429: litellm.InternalServerError: Connection error. Fallback to x also failed"));
        assert!(away("llm 503: overloaded") && away("llm-gateway unreachable: connection refused"));
        assert!(away("llm 400: There are no healthy deployments for this model"));
        assert!(!away("the model did not answer in time (LLM_TIMEOUT_SECS): timeout"));
        assert!(!away("model returned no JSON (0 characters, finish stop)"));
        assert!(!away("llm 404: model not found") && !away(&LlmErr::Funds.to_string()));
    }

    #[test]
    fn json_repair() {
        let cut = "```json\n{\"picks\": [{\"title\": \"A\", \"item\": 1}, {\"title\": \"B\", \"item\": 2}, {\"title\": \"C is cut";
        let v = repair_json(cut).unwrap();
        assert_eq!(v["picks"].as_array().unwrap().len(), 2);
        assert_eq!(v["picks"][1]["title"], "B");
        assert!(repair_json("nothing").is_none());
    }

    #[test]
    fn json_extraction() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```").unwrap()["a"], 1);
        assert_eq!(extract_json("<think>{x}</think> sure: [1,2]").unwrap()[1], 2);
        assert!(extract_json("no json here").is_none());
    }

    #[test]
    fn per_agent_model_precedence() {
        let llm = super::Llm {
            url: "http://localhost:9".into(),
            house: Some("k".into()),
            json_mode: true,
            http: reqwest::Client::new(),
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            slots: 1,
            site_model: std::sync::Arc::new(std::sync::RwLock::new("site/default".into())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: String::new(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::new())),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(Some("rejectus".into()))),
            worker_model: Some("env/worker-model".into()),
        };
        assert_eq!(llm.route("cfg/fast"), "env/worker-model");
        let mut map = std::collections::BTreeMap::new();
        map.insert("rejectus".to_string(), "db/reviewer-model".to_string());
        llm.set_agent_models(map);
        assert_eq!(llm.route("cfg/fast"), "db/reviewer-model");
        assert_eq!(llm.route_for("fixitus", "cfg/analysis"), "site/default");
    }

    #[tokio::test]
    async fn reasoning_override_sets_payload_flag() {
        use super::{apply_reasoning, with_reasoning};
        use serde_json::json;

        let mut body = json!({"model": "openrouter/free"});
        apply_reasoning(&mut body);
        assert!(body.get("reasoning").is_none());

        with_reasoning(false, async {
            let mut b = json!({"model": "openrouter/free"});
            apply_reasoning(&mut b);
            assert_eq!(b["reasoning"], json!({"enabled": false}));
            assert_eq!(b["chat_template_kwargs"], json!({"enable_thinking": false}));
        })
        .await;

        with_reasoning(true, async {
            let mut b = json!({"model": "openrouter/free"});
            apply_reasoning(&mut b);
            assert!(b.get("reasoning").is_none());
            assert!(b.get("chat_template_kwargs").is_none());
        })
        .await;
    }

    #[tokio::test]
    async fn scoped_agent_override_applies_without_worker_identity() {
        use super::{Llm, with_agent, with_default_agent};
        let llm = Llm {
            http: reqwest::Client::new(),
            url: "http://127.0.0.1:1".into(),
            house: Some("sk-test".into()),
            json_mode: false,
            gate: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
            slots: 1,
            site_model: std::sync::Arc::new(std::sync::RwLock::new("site/default".into())),
            site_follow: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            site_refused: std::sync::Arc::new(std::sync::RwLock::new(None)),
            last: String::new(),
            agent_models: std::sync::Arc::new(std::sync::RwLock::new(std::collections::BTreeMap::from([
                ("fixitus".to_string(), "local/fixitus-model".to_string()),
                ("lastminutus".to_string(), "local/build-model".to_string()),
            ]))),
            worker_identity: std::sync::Arc::new(std::sync::RwLock::new(None)),
            worker_model: None,
        };
        assert_eq!(llm.route("smart"), "site/default");

        with_agent("fixitus", async {
            assert_eq!(llm.route("smart"), "local/fixitus-model");
            with_default_agent("lastminutus", async {
                assert_eq!(llm.route("smart"), "local/fixitus-model");
            })
            .await;
        })
        .await;

        with_default_agent("lastminutus", async {
            assert_eq!(llm.route("smart"), "local/build-model");
        })
        .await;
    }
}
