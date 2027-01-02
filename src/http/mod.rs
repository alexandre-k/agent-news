//! HTTP surface (one port, behind Traefik and the news.<zone> tunnel route).
//!
//! Reading is free and needs no account:
//!   GET  /api/config                  languages, topics, plans, models, engines
//!   GET  /api/edition?lang=           the latest front page
//!   GET  /api/stories?kind=&topic=&trend=&before=&lang=&q=
//!   GET  /api/stories/{id}?lang=      a story (translated when ready)
//!   POST /api/stories/{id}/translate  {lang} start translating it (house-paid, cached)
//!   GET  /api/stories/{id}/comments
//!   GET  /api/stories/{id}/analyses   readers' own analyses, made with their own AI model
//!   GET  /api/stories/{id}/translation-source?lang=  the texts to translate, for a reader's own AI
//!   GET  /api/trends?lang=
//!   GET  /api/archive                 stories past a year, recoverable for 30 days
//!   GET  /api/feeds                   the feeds the edition starts from, newest items
//!   GET  /api/feed?url=               any RSS/Atom feed or site, for a reader's own list
//!   GET  /api/jobs/{id}               progress of a reader-started story
//!   GET  /api/lookup?q=&lang=         a highlighted word: dictionary and background
//!
//!   POST /mcp                         the same, as tools for AI assistants (see mcp.rs)
//!
//! Members (cookie from /api/login, or `Authorization: Bearer <billing key>`;
//! header `X-News: 1` on every write):
//!   POST /api/login {credential}      bk_ key or account number, checked by billing
//!   POST /api/logout · GET /api/me
//!   POST /api/subscribe {plan}        month | year, charged by billing
//!   POST /api/subscribe/auto {on}     renew automatically or not
//!   GET  /api/discuss/find?input=…    link or words → candidate stories (no model; POST {input} too)
//!   POST /api/discuss {title,url,query}  build it for everyone → job
//!   POST /api/stories/{id}/ask {question, lang}
//!   POST /api/agents/{name}/ask {request, story, lang, publish}  ask one agent by name → job
//!   POST /api/stories/{id}/comments {body, lang} · DELETE /api/comments/{id}
//!   POST /api/comments/{id}/vote {v}  1 like, -1 dislike, 0 withdraw
//!   POST /api/stories/{id}/analyses {kind,section,title,body,links,model,lang} · DELETE /api/analyses/{id}
//!   POST|DELETE /api/analyses/{id}/incorporate   admins: make a reader's analysis part of the story, or undo
//!                                     any signed-in reader: written with their own model, free for the site
//!   POST /api/stories/{id}/translations {lang,sig,items,model}  a reader's own translation, credited
//!   POST /api/stories/{id}/recover    keep an archived story another year
//!
//! Who pays for inference: the house key for the edition, translations and each
//! member's monthly allowance (ALLOWANCE_DISCUSS / ALLOWANCE_ASK); beyond it the
//! member's own credit, through llm-gateway, per token.

pub mod admin;
pub mod agent;
pub mod ask_agent;
pub mod bots;
pub mod discovery;
pub mod discuss;
pub mod editorial;
pub mod lookup;
pub mod membership;
pub mod notes;
pub mod page;
pub mod payment;
pub mod static_files;
pub mod stories;

use crate::auth::billing::{BillErr, Billing};
use crate::config::Config;
use crate::storage::{Db, Member};
use crate::llm::{Llm, LlmErr, Payer};
use crate::editorial::pipeline::BuildErr;
use crate::crawl::search::Search;
use crate::auth::session::{self, Session};
use crate::editorial::translate::LANGS;
use crate::util;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct App {
    pub cfg: Arc<Config>,
    pub db: Db,
    pub llm: Llm,
    pub search: Search,
    pub billing: Option<Billing>,
    limiter: Arc<Mutex<HashMap<String, (i64, u32)>>>,
    /// sha256(bearer key) → (subject, valid until): keys checked with billing recently.
    keys: Arc<Mutex<HashMap<String, (String, i64)>>>,
    /// OAuth 2.1 authorization server for `/mcp/member` (src/auth/oauth.rs).
    pub oauth: Arc<mcp_open_access::oauth::Server>,
    pub(super) translating: Arc<tokio::sync::Semaphore>,
    pub lookups: crate::http::lookup::Cache,
    /// Checks agents' signatures and keeps their published keys (src/mcp/identity.rs).
    pub agent_keys: Arc<crate::mcp::identity::Verifier>,
    /// What agents may pay for a call, when payment is on (src/mcp/x402.rs).
    pub x402: Option<Arc<crate::mcp::x402::Terms>>,
    /// Paying past the free limits, and donations, when they are on (src/mcp/lightning.rs).
    pub lightning: Option<Arc<crate::mcp::lightning::Lightning>>,
    /// Tips of thanks with x402 over Lightning, when they are on (src/mcp/tips.rs).
    pub tips: Option<Arc<crate::mcp::tips::Tips>>,
    /// Non-blocking MCP optional tipping for `tools/call` (src/mcp/open_tip.rs).
    pub mcp_tip: Option<Arc<crate::mcp::open_tip::OpenTip>>,
    /// Multi-protocol HTTP 402 server (x402, L402, MPP, Cashu) (src/http/payment.rs).
    pub payment_server: Arc<mcp_open_access::server::PaymentServer>,
    /// Pending NUT-18 Cashu HTTP callback requests (src/http/payment.rs).
    pub cashu_callbacks: Arc<crate::http::payment::CashuCallbackStore>,
}

impl App {
    pub fn new(mut cfg: Config, db: Db) -> Result<Self, String> {
        // No price is known, so none is shown or asked, unless payments are being tested.
        if !cfg.payment_test {
            cfg.lightning.price = 0;
            cfg.x402.pay_to = None;
        }
        let billing = Billing::new(&cfg)?;
        let x402 = crate::mcp::x402::new_terms(&cfg.x402, &crate::mcp::tool_names()).unwrap_or_else(|e| {
            tracing::error!("x402: payment by agents stays off: {e}");
            None
        });
        if let Some(t) = &x402 {
            tracing::warn!("x402: agents may pay for tool calls on {}", t.summary());
        }
        let lightning = crate::mcp::lightning::Lightning::new(&cfg.lightning, &cfg.public_url, &cfg.session_key, db.clone()).unwrap_or_else(|e| {
            tracing::error!("lightning: payment stays off: {e}");
            None
        });
        if let Some(l) = &lightning {
            tracing::warn!("lightning: agents pay through BTCPay: {}", l.summary());
        }
        let tips = crate::mcp::tips::Tips::new(&cfg.tips, &cfg.public_url, db.clone()).unwrap_or_else(|e| {
            tracing::error!("x402: tips stay off: {e}");
            None
        });
        if let Some(t) = &tips {
            tracing::warn!("x402: agents may leave a tip: {}", t.summary());
        }
        let mcp_tip = crate::mcp::open_tip::OpenTip::new(
            &cfg.mcp_tip,
            &cfg.payment402,
            &cfg.x402,
            &cfg.tips,
            &cfg.public_url,
            &cfg.session_key,
        )
        .unwrap_or_else(|e| {
            tracing::error!("mcp_tip: optional tipping stays off: {e}");
            None
        });
        if let Some(t) = &mcp_tip {
            tracing::info!("mcp_tip: optional tipping active ({})", t.summary());
        }
        let payment_server = Arc::new(crate::http::payment::build_payment_server(&cfg, db.clone(), mcp_tip.as_ref())?);
        let oauth = Arc::new(crate::auth::oauth::new_server(&cfg.public_url, &cfg.session_key, db.clone()));
        let line = Arc::new(crate::crawl::line::Line::new(cfg.index_connects_per_sec));
        Ok(App {
            agent_keys: Arc::new(crate::mcp::identity::verifier(crate::crawl::search::client(&line))?),
            x402: x402.map(Arc::new),
            lightning: lightning.map(Arc::new),
            tips: tips.map(Arc::new),
            mcp_tip: mcp_tip.map(Arc::new),
            payment_server,
            cashu_callbacks: Arc::new(crate::http::payment::CashuCallbackStore::new(db.clone())),
            llm: Llm::new(&cfg),
            search: Search::new(&cfg).with_db(db.clone()),
            billing,
            db,
            cfg: Arc::new(cfg),
            limiter: Arc::new(Mutex::new(HashMap::new())),
            keys: Arc::new(Mutex::new(HashMap::new())),
            oauth,
            translating: Arc::new(tokio::sync::Semaphore::new(2)),
            lookups: crate::http::lookup::Cache::default(),
        })
    }

    /// Fixed-window limiter: at most `max` hits per `window` seconds per key.
    pub(crate) fn allow(&self, key: &str, max: u32, window: i64) -> bool {
        let now = crate::now();
        let mut m = self.limiter.lock().unwrap();
        if m.len() > 50_000 {
            m.retain(|_, (t, _)| now - *t < 3_600);
        }
        let e = m.entry(key.to_string()).or_insert((now, 0));
        if now - e.0 >= window {
            *e = (now, 0);
        }
        e.1 += 1;
        e.1 <= max
    }

    /// How often `allow` was asked about a key in its present window.
    pub(super) fn hits(&self, key: &str) -> u32 {
        self.limiter.lock().unwrap().get(key).map_or(0, |(_, n)| *n)
    }

    /// Questions a day for one address without a sign-in, where nothing else is set:
    /// fewer where an agent can pay to go on.
    pub(super) fn open_asks(&self) -> u32 {
        self.cfg.open_ask_per_day.unwrap_or(match &self.lightning {
            _ if !self.cfg.payment_test => 0,
            Some(l) if l.sells() => 10,
            _ => OPEN_ASKS,
        })
    }

    /// Seconds until the window of `allow(key, _, window)` starts again.
    pub(crate) fn wait_for(&self, key: &str, window: i64) -> i64 {
        let m = self.limiter.lock().unwrap();
        m.get(key).map_or(0, |(t, _)| (window - (crate::now() - t)).max(1))
    }
}

/// Questions a day for one address without a sign-in, while agents would pay but can't.
const OPEN_ASKS: u32 = 50;
/// New stories an hour from one address without a sign-in, while nobody has to pay.
const STORIES_PER_HOUR: u32 = 5;

// ── errors ─────────────────────────────────────────────────────────────────────

pub struct ApiError(pub StatusCode, pub Value);
pub(super) type R<T> = Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let why = format!("{}: {}", self.1["error"].as_str().unwrap_or("error"), self.1["message"].as_str().unwrap_or(""));
        let mut r = (self.0, Json(self.1)).into_response();
        r.extensions_mut().insert(Why(why));
        r
    }
}

/// Why a request was refused or failed, for the request's log line (trace_request).
#[derive(Clone)]
pub struct Why(pub String);

pub(super) fn err(st: StatusCode, code: &str, msg: &str) -> ApiError {
    ApiError(st, json!({"error": code, "message": msg}))
}
pub(super) fn busy_wait(wait: i64, msg: &str) -> ApiError {
    ApiError(StatusCode::TOO_MANY_REQUESTS, json!({"error": "busy", "message": msg, "retry": wait.max(1)}))
}
pub(super) fn dbe(e: String) -> ApiError {
    tracing::error!("db: {e}");
    err(StatusCode::SERVICE_UNAVAILABLE, "db", "storage unavailable, try again shortly")
}
pub(super) fn bill_err(app: &App, e: BillErr) -> ApiError {
    let topup = app.cfg.billing_public_url.clone();
    match e {
        BillErr::Unauthorized => err(StatusCode::UNAUTHORIZED, "unauthorized", "unknown account number or key"),
        BillErr::Forbidden => {
            tracing::warn!("billing: refused the member's own account key (HTTP 403: not scoped for news)");
            err(StatusCode::FORBIDDEN, "scope", "this key is not allowed for news: connect again or create a key for news and llm")
        }
        BillErr::Funds { balance_micros } => ApiError(
            StatusCode::PAYMENT_REQUIRED,
            json!({"error": "funds", "message": "not enough credit", "balance_micros": balance_micros, "topup_url": topup}),
        ),
        BillErr::Unavailable(m) => {
            tracing::error!("billing: {m}");
            err(StatusCode::SERVICE_UNAVAILABLE, "billing", "payments are unavailable right now")
        }
    }
}
pub(super) fn build_err(app: &App, e: BuildErr) -> ApiError {
    match e {
        BuildErr::Llm(LlmErr::Funds) => ApiError(
            StatusCode::PAYMENT_REQUIRED,
            json!({"error": "funds", "message": "not enough credit for this", "topup_url": app.cfg.billing_public_url}),
        ),
        BuildErr::Llm(LlmErr::Denied) => err(StatusCode::FORBIDDEN, "scope", "your key may not use inference: connect again with news and llm"),
        BuildErr::NoSources => err(StatusCode::NOT_FOUND, "nosources", "no coverage found for this story yet"),
        BuildErr::TooFewRead(..) => err(StatusCode::NOT_FOUND, "nosources", "too few of this story's articles could be read"),
        other => {
            tracing::error!("build: {other}");
            err(StatusCode::BAD_GATEWAY, "failed", "the analysis failed, try again later")
        }
    }
}

// ── request helpers ────────────────────────────────────────────────────────────

fn cookie<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

pub(crate) fn client_ip(app: &App, h: &HeaderMap) -> String {
    h.get(app.cfg.client_ip_header.as_str())
        .or_else(|| h.get("x-real-ip"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or("").trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

/// The member behind a request: the site's cookie, or `Authorization: Bearer`
/// with a billing key (for scripts and the MCP endpoint). A bearer key is
/// checked with billing and remembered for a minute.
pub(crate) async fn session_of(app: &App, h: &HeaderMap) -> Option<Session> {
    let now = crate::now();
    if let Some(s) = cookie(h, session::COOKIE).and_then(|c| session::open(&app.cfg.session_key, c, now)) {
        return still_valid(app, s, now).await;
    }
    // An AI assistant signed in with OAuth (src/auth/oauth.rs).
    if let Some(tok) = crate::auth::oauth::bearer(h)
        && let Some(r) = crate::auth::oauth::access(app, &tok).await
    {
        return match r {
            Ok(s) => still_valid(app, s, now).await,
            Err(()) => None,
        };
    }
    let cred = h
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(|v| v.trim().to_string())
        .filter(|v| v.len() >= 8 && v.len() <= 200)?;
    // The owner key and guest passes never go to billing (src/access.rs).
    if let Ok(Some(s)) = crate::auth::access::sign_in(app, &cred, 60).await {
        return Some(s);
    }
    let key = util::hash(&cred);
    if let Some((sub, until)) = app.keys.lock().unwrap().get(&key).cloned()
        && until > now
    {
        return Some(Session { cred, sub, exp: until });
    }
    if !app.allow(&format!("bearer:{}", client_ip(app, h)), 30, 600) {
        return None;
    }
    let v = app.billing.as_ref()?.verify(&cred).await.ok()?;
    let mut m = app.keys.lock().unwrap();
    if m.len() > 10_000 {
        m.retain(|_, (_, t)| *t > now);
    }
    m.insert(key, (v.subject.clone(), now + 60));
    Some(Session { cred, sub: v.subject, exp: now + 60 })
}

/// A revoked pass, or an owner sign-in after OWNER_KEY was removed, ends here.
async fn still_valid(app: &App, s: Session, now: i64) -> Option<Session> {
    match crate::auth::access::local(&s) {
        Some(crate::auth::access::Local::Owner) if app.cfg.owner_key.is_none() => None,
        Some(crate::auth::access::Local::Pass) if !app.db.pass_live(&s.sub, now).await.unwrap_or(false) => None,
        _ => Some(s),
    }
}

/// Signs in with an account number, a key, the owner key or a guest pass: the
/// site's login, and the OAuth sign-in page.
pub(crate) async fn credential_session(app: &App, cred: &str, ttl: i64) -> Result<Session, ApiError> {
    let cred = cred.trim().to_string();
    if cred.len() < 8 || cred.len() > 200 {
        return Err(err(StatusCode::UNAUTHORIZED, "unauthorized", "unknown account number or key"));
    }
    match crate::auth::access::sign_in(app, &cred, ttl).await.map_err(dbe)? {
        Some(s) => Ok(s),
        None => {
            let billing = app.billing.clone().ok_or(err(StatusCode::UNAUTHORIZED, "unauthorized", "unknown owner key or guest pass"))?;
            let v = billing.verify(&cred).await.map_err(|e| bill_err(app, e))?;
            Ok(Session { cred, sub: v.subject, exp: crate::now() + ttl })
        }
    }
}

pub(crate) async fn verify_credential(app: &App, cred: &str, ttl: i64) -> Result<Session, String> {
    credential_session(app, cred, ttl)
        .await
        .map_err(|ApiError(_, v)| v["message"].as_str().unwrap_or("sign-in failed").to_string())
}

/// Is a credential that signed in earlier still good for the same account?
/// Err when that cannot be known right now.
pub(crate) async fn recheck_credential(app: &App, cred: &str, sub: &str) -> Result<bool, ()> {
    let now = crate::now();
    let probe = Session { cred: cred.to_string(), sub: sub.to_string(), exp: now + 60 };
    if crate::auth::access::local(&probe).is_some() {
        return Ok(still_valid(app, probe, now).await.is_some());
    }
    let Some(b) = app.billing.as_ref() else { return Ok(false) };
    match b.verify(cred).await {
        Ok(v) => Ok(v.subject == sub),
        Err(crate::auth::billing::BillErr::Unauthorized | crate::auth::billing::BillErr::Forbidden) => Ok(false),
        Err(crate::auth::billing::BillErr::Funds { .. }) => Ok(true),
        Err(crate::auth::billing::BillErr::Unavailable(m)) => {
            tracing::error!("billing: {m}");
            Err(())
        }
    }
}

pub(super) fn lang_of(l: Option<&String>) -> String {
    let l = l.map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    if LANGS.iter().any(|(c, _)| *c == l) { l } else { "en".into() }
}

pub(crate) fn plan_terms(app: &App, plan: &str) -> (i64, i64) {
    match plan {
        "year" => (app.cfg.price_year_micros, 365 * 86_400),
        _ => (app.cfg.price_month_micros, 31 * 86_400),
    }
}

/// The member behind the cookie, renewing a lapsed auto-renew membership lazily.
pub(super) async fn member(app: &App, h: &HeaderMap) -> R<(Session, Member)> {
    let s = session_of(app, h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let now = crate::now();
    let m = app.db.member(&s.sub).await.map_err(dbe)?;
    match m {
        Some(m) if m.paid_until > now => Ok((s, m)),
        Some(_) => {
            let billing = app.billing.clone();
            let cred = s.cred.clone();
            let renewed = app
                .db
                .renew_if_due(&s.sub, now, |p| plan_terms(app, p), |price| async move {
                    match billing {
                        Some(b) => b.charge(&cred, price).await.is_ok(),
                        None => false,
                    }
                })
                .await
                .map_err(dbe)?;
            match (renewed, app.db.member(&s.sub).await.map_err(dbe)?) {
                (Some(_), Some(m)) => Ok((s, m)),
                _ => Err(err(StatusCode::PAYMENT_REQUIRED, "subscribe", "your membership has ended")),
            }
        }
        None => Err(err(StatusCode::PAYMENT_REQUIRED, "subscribe", "become a member to take part")),
    }
}

/// The member behind a discuss request: a signed-in member, or, for a visitor whose
/// page assistant runs on their own provider, the visitors' shared member.
pub(super) async fn discuss_member(app: &App, h: &HeaderMap) -> R<Session> {
    match member(app, h).await {
        Ok((s, _)) => Ok(s),
        Err(e) if e.0 == StatusCode::UNAUTHORIZED || e.0 == StatusCode::PAYMENT_REQUIRED => {
            crate::auth::access::visitor_session(app, h).ok_or(e)
        }
        Err(e) => Err(e),
    }
}

/// The shared members (access::OPEN, access::VISITORS): one address may start
/// OPEN_DISCUSS_PER_DAY stories and ask OPEN_ASK_PER_DAY questions a day, so no one
/// caller uses up the member's monthly allowance for everyone. Other sessions pass.
pub(crate) fn open_daily_cap(app: &App, s: &Session, h: &HeaderMap, kind: &str) -> R<()> {
    if !crate::auth::access::shared(s) {
        return Ok(());
    }
    let (max, what) = if kind == "discuss" { (app.cfg.open_discuss_per_day, "new stories") } else { (app.open_asks(), "questions") };
    // Free for everyone (PAYMENT_TEST off) has no daily limit, only one against floods:
    // a story takes many calls to the model.
    let flood = format!("open:{kind}-hour:{}", client_ip(app, h));
    if !app.cfg.payment_test && kind == "discuss" && !app.allow(&flood, STORIES_PER_HOUR, 3_600) {
        return Err(busy_wait(app.wait_for(&flood, 3_600), "five new stories an hour from one address at most"));
    }
    // One count per address for both shared members, so the page and /mcp together
    // give one address OPEN_DISCUSS_PER_DAY new stories.
    if max > 0 && !app.allow(&format!("open:{kind}:{}", client_ip(app, h)), max, 86_400) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "daily",
            &format!("without a sign-in, one address may ask for {max} {what} a day: try again tomorrow, or sign in with your own key")));
    }
    Ok(())
}

/// What a question or a story was paid from, to give it back when it fails.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum From {
    /// The month's allowance.
    Allowance,
    /// The member's own wallet, or the owner's house key.
    Credit,
    /// A Lightning payment of this hash (src/mcp/lightning.rs).
    Lightning(String),
}

impl From {
    fn label(&self) -> &'static str {
        match self {
            From::Allowance => "allowance",
            From::Credit => "credit",
            From::Lightning(_) => "lightning",
        }
    }

    /// Whether the house key pays the model.
    fn house(&self) -> bool {
        *self != From::Credit
    }

    async fn give_back(&self, app: &App, sub: &str, kind: &str, at: i64) {
        let _ = match self {
            From::Allowance => app.db.refund_allowance(sub, &util::period(at), kind).await,
            From::Lightning(hash) => app.db.charge_give_back(hash).await,
            From::Credit => Ok(()),
        };
    }
}

/// Who pays for a question ("ask") or a story ("discuss"). Without a sign-in: free up
/// to the daily limit of one address and the month's of all, and past them, for an agent
/// on /mcp, from what it paid over Lightning. Without a payment the Err asks for one.
pub(super) async fn pay_for(app: &App, s: &Session, h: &HeaderMap, kind: &str, limit: i32) -> R<(Payer, From)> {
    let (address, now, open) = (client_ip(app, h), crate::now(), s.sub == crate::auth::access::OPEN);
    let key = format!("open:{kind}:{address}");
    let max = if kind == "discuss" { app.cfg.open_discuss_per_day } else { app.open_asks() };
    // Free questions of all agents together: 20 in ten minutes. A paid one doesn't wait
    // for them.
    let ask_key = format!("ask:{}", s.sub);
    if open && kind == "ask" && (max == 0 || app.hits(&key) < max) && !app.allow(&ask_key, 20, 600) {
        return Err(busy_wait(app.wait_for(&ask_key, 600), "too many questions from agents without a sign-in just now, wait a few minutes"));
    }
    let no = match open_daily_cap(app, s, h, kind) {
        Ok(()) => match payer(app, s, kind, limit).await {
            Ok((p, counted)) => return Ok((p, if counted { From::Allowance } else { From::Credit })),
            Err(e) if open && e.1["error"] == "allowance" => e,
            Err(e) => return Err(e),
        },
        Err(e) => e,
    };
    let (Some(l), true, true) = (&app.lightning, open, app.llm.house_configured()) else { return Err(no) };
    let what = if kind == "discuss" { "new stories" } else { "questions" };
    let (free, resets) = if no.1["error"] == "allowance" {
        (format!("The free {what} that all agents share are used up for this month."), util::next_month(now))
    } else {
        (format!("You have had the {max} free {what} that one address gets a day."), now + app.wait_for(&key, 86_400))
    };
    let named = h.get(crate::mcp::lightning::NAMED).and_then(|v| v.to_str().ok());
    // What it paid follows the agent. Many new names from one address count as that address,
    // or they could use up the invoices the site gives out.
    let who = match crate::auth::agent::Agent::sealed(&app.cfg.session_key, h) {
        Some(a) => {
            let seen = format!("agent-pays:{}", a.id);
            let known = app.hits(&seen) > 0 || app.allow(&format!("agent-pays-from:{address}"), 30, 600);
            if known {
                app.allow(&seen, u32::MAX, 86_400);
                a.id
            } else {
                address
            }
        }
        None => address,
    };
    match l.past_limit(&who, kind, named, &free, resets).await {
        Some(Ok(hash)) => Ok((Payer::House, From::Lightning(hash))),
        Some(Err(ask)) => Err(ApiError(StatusCode::PAYMENT_REQUIRED, ask)),
        // No way to pay just now: questions go on up to the limit without payment.
        None if kind == "ask" && app.cfg.open_ask_per_day.is_none() && no.1["error"] == "daily" && app.hits(&key) <= OPEN_ASKS => {
            payer(app, s, kind, limit).await.map(|(p, counted)| (p, if counted { From::Allowance } else { From::Credit }))
        }
        None => Err(no),
    }
}

/// House-paid while the monthly allowance lasts, then the member's own credit.
pub(super) async fn payer(app: &App, s: &Session, kind: &str, limit: i32) -> R<(Payer, bool)> {
    let period = util::period(crate::now());
    // The owner and guest passes have no wallet: the house pays, the owner always,
    // a pass within the members' allowance.
    match crate::auth::access::local(s) {
        Some(_) if !app.llm.house_configured() => {
            return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site's model key (NEWS_HOUSE_KEY) is not set"));
        }
        Some(crate::auth::access::Local::Owner) => return Ok((Payer::House, false)),
        Some(crate::auth::access::Local::Pass) => {
            // Counted, but no limit that would lead to a payment (PAYMENT_TEST).
            let limit = if app.cfg.payment_test { limit } else { i32::MAX };
            return if app.db.use_allowance(&s.sub, &period, kind, limit).await.map_err(dbe)? {
                Ok((Payer::House, true))
            } else {
                Err(err(StatusCode::PAYMENT_REQUIRED, "allowance", "this guest pass has used this month's allowance"))
            };
        }
        None => {}
    }
    if app.llm.house_configured() && app.db.use_allowance(&s.sub, &period, kind, limit).await.map_err(dbe)? {
        return Ok((Payer::House, true));
    }
    Ok((Payer::Member(s.cred.clone()), false))
}


async fn guard(req: Request<axum::body::Body>, next: Next) -> Response {
    let writes = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let path = req.uri().path();
    let api = path.starts_with("/api/");
    let wallet_cb = path.starts_with("/api/payments/cashu/callback/");
    if writes && api && !wallet_cb && req.headers().get("x-news").and_then(|v| v.to_str().ok()) != Some("1") {
        return err(StatusCode::FORBIDDEN, "csrf", "missing X-News header").into_response();
    }
    let path = path.to_string();
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(crate::http::agent::csp_for(&path)));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert("cross-origin-opener-policy", HeaderValue::from_static("same-origin-allow-popups"));
    if api && !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    r
}

/// One span per request answered, joined to the caller's trace when it sends one.
/// Requests that fail, or are slow, are also logged.
async fn trace_request(State(app): St, mut req: axum::extract::Request, next: middleware::Next) -> Response {
    let path = req.uri().path().to_string();
    // Without a proxy in front, the caller's address is the connection's own.
    let peer = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>().map(|c| c.0.ip().to_string());
    if let Some(p) = &peer
        && !req.headers().contains_key(app.cfg.client_ip_header.as_str())
        && !req.headers().contains_key("x-real-ip")
        && let Ok(v) = HeaderValue::from_str(p)
    {
        req.headers_mut().insert("x-real-ip", v);
    }
    let from = client_ip(&app, req.headers());
    let ua = util::clip(req.headers().get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("none"), 160);
    let span = tracing::info_span!("http", method = %req.method(), path = %path, status = tracing::field::Empty, ms = tracing::field::Empty);
    crate::telemetry::join_trace(&span, req.headers());
    let method = req.method().clone();
    let started = std::time::Instant::now();
    let r = tracing::Instrument::instrument(next.run(req), span.clone()).await;
    let ms = started.elapsed().as_millis() as u64;
    let status = r.status().as_u16();
    span.record("status", status);
    span.record("ms", ms);
    let _e = span.enter();
    let reads = method == axum::http::Method::GET || method == axum::http::Method::HEAD;
    if status < 400 && !polled(&path) && !matches!(path.as_str(), "/healthz" | "/readyz" | "/metrics" | "/robots.txt") {
        let page = page_class(&path);
        if path == "/mcp" || path == "/mcp/member" {
            crate::telemetry::record_reader_request("mcp", "mcp");
            crate::traffic::record(&from, "mcp", &ua);
        } else if path != "/api/agent/log" && reads && crate::http::bots::bot_word(&ua, &[]).is_none() {
            crate::telemetry::record_reader_request("human", page);
            crate::traffic::record(&from, "human", &ua);
        }
    }
    macro_rules! answered {
        ($lvl:ident) => {
            tracing::$lvl!(%method, %path, status, ms, "answered {method} {path} with {status} in {ms} ms")
        };
    }
    if status >= 400 {
        // Who asked, with what, and why it was refused or failed.
        let mut why = r.extensions().get::<Why>().map(|w| w.0.clone()).unwrap_or_else(|| match status {
            404 => "no such page or route on this server".into(),
            405 => "this route does not take that method".into(),
            _ => String::new(),
        });
        if path.starts_with("/v1/") {
            why.push_str(" · a model client (OpenAI-style) is pointed at this news site instead of a model server; this site's own model route is /agent/llm/v1");
        }
        // The span already names method, path, status and time: the line says the rest.
        tracing::error!(client = %from, "{status} to {from} (User-Agent {ua:?}) for {method} {path}: {why}");
    } else if ms > 5_000 {
        answered!(warn);
    } else if !reads && path != "/api/agent/log" {
        // What readers and admins changed: a discuss, a comment, a setting.
        // (A Research turn's record is its own INFO line, in agent.rs.)
        answered!(info);
    } else if polled(&path) {
        // Asked every few seconds by an open page: only with LOG_LEVEL=trace.
        answered!(trace);
    } else {
        answered!(debug);
    }
    r
}

/// Low-cardinality page bucket for `reader_requests_total`.
pub(crate) fn page_class(path: &str) -> &'static str {
    if path == "/" {
        "home"
    } else if path.starts_with("/story/") {
        "story"
    } else if path == "/mcp" || path == "/mcp/member" {
        "mcp"
    } else if path.starts_with("/api/") {
        "api"
    } else {
        "other"
    }
}

/// Requests an open page repeats every few seconds, and the page's own files.
fn polled(path: &str) -> bool {
    const POLLED: &[&str] = &["/api/admin/activity", "/api/jobs/", "/api/builds", "/api/version", "/api/me", "/api/trends", "/api/agents/now"];
    const FILES: &[&str] = &["/fonts/", "/agent/", "/i18n/", "/brand/", "/app.js", "/style.css", "/favicon"];
    POLLED.iter().any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)) || path.starts_with(&format!("{p}/")))
        || FILES.iter().any(|p| path.starts_with(p))
}


pub fn router(app: App) -> Router {
    Router::new()
        .route("/", get(static_files::index))
        .route("/story/{id}", get(static_files::story_index))
        .route("/story/{id}/history", get(static_files::index))
        .route("/agent-log", get(static_files::index))
        .route("/topic/{t}", get(static_files::index))
        .route("/trend/{t}", get(static_files::index))
        .route("/discussed", get(static_files::index))
        .route("/archive", get(static_files::index))
        .route("/settings", get(static_files::index))
        .route("/admin", get(static_files::index))
        .route("/feed", get(static_files::index))
        .route("/app.js", get(static_files::app_js))
        .route("/style.css", get(static_files::style))
        .route("/i18n/{file}", get(static_files::i18n))
        .route("/brand/{file}", get(static_files::brand))
        .route("/fonts/{file}", get(static_files::font))
        .route("/favicon.ico", get(static_files::favicon))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/version", get(static_files::version))
        .route("/readyz", get(stories::readyz))
        .route("/api/config", get(stories::config))
        .route("/api/method", get(stories::method))
        .route("/api/edition", get(stories::edition))
        .route("/api/edition/status", get(stories::edition_status))
        .route("/api/stories", get(stories::stories))
        .route("/api/stories/{id}", get(stories::story))
        .route("/api/stories/{id}/translate", post(stories::translate_story))
        .route("/api/stories/{id}/comments", get(notes::comments).post(notes::add_comment))
        .route("/api/stories/{id}/ask", post(editorial::ask))
        .route("/api/stories/{id}/analyses", get(notes::analyses).post(notes::add_analysis_http))
        .route("/api/stories/{id}/reopen", post(notes::reopen_debate))
        .route("/api/stories/{id}/revisions", get(notes::revisions))
        .route("/api/agent-log", get(notes::agent_log))
        .route("/api/agents", get(notes::agents_status))
        .route("/api/agents/now", get(notes::agents_now))
        .route("/api/agents/{name}/ask", post(ask_agent::ask_agent))
        .route("/api/agent-runs", get(notes::agent_runs))
        .route("/api/agent-runs/{id}", get(notes::agent_run))
        .route("/api/stories/{id}/translation-source", get(stories::translation_source))
        .route("/api/stories/{id}/translations", post(stories::add_translation))
        .route("/api/analyses/{id}", delete(notes::delete_analysis))
        .route("/api/analyses/{id}/incorporate", post(notes::incorporate).delete(notes::unincorporate))
        .route("/api/analyses/{id}/translations", post(notes::translate_analysis))
        .route("/api/stories/{id}/likely", post(editorial::likely_save).delete(editorial::likely_drop))
        .route("/api/stories/{id}/rewrite", get(editorial::rewrite_draft).post(editorial::rewrite_start).put(editorial::rewrite_publish).delete(editorial::rewrite_undo))
        .route("/api/stories/{id}/rewrite/translations", post(editorial::translate_rewrite))
        .route("/api/stories/{id}/refresh", post(editorial::refresh_sources).delete(editorial::refresh_undo))
        .route("/api/stories/{id}/countries", get(editorial::story_countries).post(editorial::retry_countries))
        .route("/api/topics/{topic}/fetch", post(editorial::fetch_topic))
        .route("/api/stories/{id}/recover", post(stories::recover))
        .route("/api/comments/{id}", delete(notes::delete_comment))
        .route("/api/comments/{id}/vote", post(notes::vote))
        .route("/api/check", get(stories::check_claim))
        .route("/api/trends", get(stories::trends))
        .route("/api/archive", get(stories::archive))
        .route("/api/feeds", get(stories::feeds))
        .route("/api/feed", get(stories::feed))
        .route("/api/jobs/{id}", get(editorial::job))
        .route("/api/builds", get(editorial::open_builds))
        .route("/api/builds/{id}/resume", post(editorial::resume_build))
        .route("/api/admin/activity", get(admin::admin_activity))
        .route("/api/admin/traffic", get(admin::admin_traffic))
        .route("/api/admin/agents", axum::routing::put(admin::admin_agents))
        .route("/api/admin/model", axum::routing::put(admin::admin_model).delete(admin::admin_model_reset))
        .route("/api/admin/agent-models", get(admin::admin_agent_models_get).put(admin::admin_agent_models_put))
        .route("/api/admin/agent-models/{agent}", delete(admin::admin_agent_models_delete))
        .route("/api/lookup", get(lookup::lookup_handler))
        .route("/api/lookup/img", get(lookup::lookup_img))
        .route("/api/login", post(membership::login))
        .route("/api/logout", post(membership::logout))
        .route("/api/me", get(membership::me))
        .route("/api/me/handle", post(membership::claim_handle).delete(membership::remove_handle))
        .route("/api/subscribe", post(membership::subscribe))
        .route("/api/subscribe/auto", post(membership::auto_renew))
        .route("/api/discuss/find", get(discuss::discuss_find_get).post(discuss::discuss_find))
        .route("/api/discuss", post(discuss::discuss))
        .route("/api/admin", get(admin::admin_get))
        .route("/api/admin/search", axum::routing::put(admin::admin_search).delete(admin::admin_search_reset))
        .route("/api/admin/fetch", axum::routing::put(admin::admin_fetch).delete(admin::admin_fetch_reset))
        .route("/api/admin/newsdata", axum::routing::put(admin::admin_newsdata).delete(admin::admin_newsdata_reset))
        .route("/api/admin/newsdata/run", post(admin::admin_newsdata_run))
        .route("/api/admin/compare", post(admin::admin_compare))
        .route("/api/admin/codes", post(admin::admin_code))
        .route("/api/admin/claim", post(admin::admin_claim))
        .route("/api/admin/admins/{handle}", delete(admin::admin_remove))
        .route("/api/admin/tips", get(admin::admin_tips).put(admin::admin_tips_put).delete(admin::admin_tips_delete))
        .route("/api/admin/tips/claim", post(admin::admin_tips_claim))
        .route("/api/admin/tips/melt", post(admin::admin_tips_melt))
        .route("/api/payments/cashu/callback/{id}", post(payment::cashu_callback))
        .route("/api/payments/cashu/status/{id}", get(payment::cashu_status))
        .route("/api/payments/cashu/lightning-quote", post(payment::cashu_lightning_quote))
        .route("/api/payments/cashu/lightning-status/{id}", get(payment::cashu_lightning_status))
        .route("/api/payments/lnurl/invoice", post(payment::lnurl_invoice))
        .route("/api/payments/lnurl/status/{id}", get(payment::lnurl_status))
        .route("/api/agent/log", post(crate::http::agent::turn_log).layer(axum::extract::DefaultBodyLimit::max(128 * 1024)))
        .route("/agent/llm/v1/chat/completions", post(crate::http::agent::chat).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)))
        .route("/agent/llm/v1/models", get(crate::http::agent::models))
        // The site folder that holds agent-manifest.json is also a page that runs the
        // network, the one the conformance check opens when given /agent/.
        .route("/agent", get(static_files::index))
        .route("/agent/", get(static_files::index))
        .route("/agent/{*path}", get(crate::http::agent::file))
        .route("/agent-manifest.json", get(crate::http::agent::root_manifest))
        .route("/links.json", get(crate::http::agent::root_links))
        .route("/.well-known/nsdeploy.json", get(crate::http::agent::well_known))
        .route("/.well-known/nsdeploy-agent.json", get(crate::http::agent::well_known_agent))
        .route("/.well-known/agent-card.json", get(crate::http::discovery::agent_card))
        .route("/.well-known/agent.json", get(crate::http::discovery::agent_card))
        .route("/.well-known/http-message-signatures-directory", get(crate::http::discovery::signatures_directory))
        .route("/.well-known/did.json", get(crate::http::discovery::did_document))
        .route("/.well-known/mcp-registry-auth", get(crate::http::discovery::mcp_registry_auth))
        .route("/llms.txt", get(crate::http::agent::llms_txt))
        .route("/robots.txt", get(crate::http::bots::robots))
        .route("/md/{id}", get(crate::http::agent::md))
        .route("/mcp", post(crate::mcp::post).get(crate::mcp::get).options(crate::mcp::options))
        .route("/mcp/member", post(crate::mcp::post_member).get(crate::mcp::get_member).options(crate::mcp::options))
        .route("/.well-known/oauth-protected-resource", get(crate::auth::oauth::resource_metadata).options(crate::auth::oauth::preflight))
        .route("/.well-known/oauth-protected-resource/{*rest}", get(crate::auth::oauth::resource_metadata).options(crate::auth::oauth::preflight))
        .route("/.well-known/oauth-authorization-server", get(crate::auth::oauth::server_metadata).options(crate::auth::oauth::preflight))
        .route("/.well-known/oauth-authorization-server/{*rest}", get(crate::auth::oauth::server_metadata).options(crate::auth::oauth::preflight))
        .route("/oauth/register", post(crate::auth::oauth::register).options(crate::auth::oauth::preflight))
        .route("/oauth/authorize", get(crate::auth::oauth::authorize_page).post(crate::auth::oauth::authorize_submit))
        .route("/oauth/token", post(crate::auth::oauth::token).options(crate::auth::oauth::preflight))
        .route("/oauth/revoke", post(crate::auth::oauth::revoke).options(crate::auth::oauth::preflight))
        .route("/api/oauth/apps", get(crate::auth::oauth::apps))
        .route("/api/oauth/apps/{id}", delete(crate::auth::oauth::disconnect))
        .layer(middleware::from_fn(guard))
        .layer(middleware::from_fn_with_state(app.clone(), crate::http::bots::gate))
        .layer(middleware::from_fn_with_state(app.clone(), trace_request))
        .layer(axum::extract::DefaultBodyLimit::max(32 * 1024))
        .with_state(app)
}

pub(super) type St = State<App>;


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies() {
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, "a=1; ns=tok; c=3".parse().unwrap());
        assert_eq!(cookie(&h, "ns"), Some("tok"));
        assert_eq!(cookie(&h, "x"), None);
        assert_eq!(lang_of(Some(&"JA".to_string())), "ja");
        assert_eq!(lang_of(Some(&"xx".to_string())), "en");
    }
}
