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

use crate::billing::{BillErr, Billing};
use crate::config::Config;
use crate::db::{self, Db, Member};
use crate::llm::{Llm, LlmErr, Payer};
use crate::pipeline::{self, BuildErr, Seed, TOPICS};
use crate::search::Search;
use crate::session::{self, Session};
use crate::translate::{self, LANGS};
use crate::util;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, Request, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};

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
    /// One-time things already used (OAuth codes) → when they would have expired anyway.
    used: Arc<Mutex<HashMap<String, i64>>>,
    translating: Arc<tokio::sync::Semaphore>,
    pub lookups: crate::lookup::Cache,
    /// Checks agents' signatures and keeps their published keys (src/identity.rs).
    pub agent_keys: Arc<crate::identity::Verifier>,
    /// What agents may pay for a call, when payment is on (src/x402.rs).
    pub x402: Option<Arc<crate::x402::Terms>>,
    /// Paying past the free limits, and donations, when they are on (src/lightning.rs).
    pub lightning: Option<Arc<crate::lightning::Lightning>>,
}

impl App {
    pub fn new(cfg: Config, db: Db) -> Result<Self, String> {
        let billing = Billing::new(&cfg)?;
        let x402 = crate::x402::Terms::new(&cfg.x402, &crate::mcp::tool_names()).unwrap_or_else(|e| {
            tracing::error!("x402: payment by agents stays off: {e}");
            None
        });
        if let Some(t) = &x402 {
            tracing::warn!("x402: agents may pay for tool calls on {}", t.summary());
        }
        let lightning = crate::lightning::Lightning::new(&cfg.lightning, &cfg.public_url, &cfg.session_key, db.clone()).unwrap_or_else(|e| {
            tracing::error!("lightning: payment stays off: {e}");
            None
        });
        if let Some(l) = &lightning {
            tracing::warn!("lightning: agents pay through BTCPay: {}", l.summary());
        }
        let line = Arc::new(crate::line::Line::new(cfg.index_connects_per_sec));
        Ok(App {
            agent_keys: Arc::new(crate::identity::verifier(crate::search::client(&line))?),
            x402: x402.map(Arc::new),
            lightning: lightning.map(Arc::new),
            llm: Llm::new(&cfg),
            search: Search::new(&cfg).with_db(db.clone()),
            billing,
            db,
            cfg: Arc::new(cfg),
            limiter: Arc::new(Mutex::new(HashMap::new())),
            keys: Arc::new(Mutex::new(HashMap::new())),
            used: Arc::new(Mutex::new(HashMap::new())),
            translating: Arc::new(tokio::sync::Semaphore::new(2)),
            lookups: crate::lookup::Cache::default(),
        })
    }

    /// True the first time `key` is seen (until `until`), false every time after.
    pub(crate) fn first_use(&self, key: &str, until: i64) -> bool {
        let now = crate::now();
        let mut m = self.used.lock().unwrap();
        if m.len() > 10_000 {
            m.retain(|_, t| *t > now);
        }
        match m.get(key) {
            Some(t) if *t > now => false,
            _ => {
                m.insert(key.to_string(), until);
                true
            }
        }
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
    fn hits(&self, key: &str) -> u32 {
        self.limiter.lock().unwrap().get(key).map_or(0, |(_, n)| *n)
    }

    /// Questions a day for one address without a sign-in, where nothing else is set:
    /// fewer where an agent can pay to go on.
    fn open_asks(&self) -> u32 {
        self.cfg.open_ask_per_day.unwrap_or(if self.lightning.as_ref().is_some_and(|l| l.sells()) { 10 } else { OPEN_ASKS })
    }

    /// Seconds until the window of `allow(key, _, window)` starts again.
    pub(crate) fn wait_for(&self, key: &str, window: i64) -> i64 {
        let m = self.limiter.lock().unwrap();
        m.get(key).map_or(0, |(t, _)| (window - (crate::now() - t)).max(1))
    }
}

/// Questions a day for one address without a sign-in, where agents can't pay.
const OPEN_ASKS: u32 = 50;

// ── errors ─────────────────────────────────────────────────────────────────────

pub struct ApiError(pub StatusCode, pub Value);
type R<T> = Result<T, ApiError>;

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

fn err(st: StatusCode, code: &str, msg: &str) -> ApiError {
    ApiError(st, json!({"error": code, "message": msg}))
}
fn dbe(e: String) -> ApiError {
    tracing::error!("db: {e}");
    err(StatusCode::SERVICE_UNAVAILABLE, "db", "storage unavailable, try again shortly")
}
fn bill_err(app: &App, e: BillErr) -> ApiError {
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
fn build_err(app: &App, e: BuildErr) -> ApiError {
    match e {
        BuildErr::Llm(LlmErr::Funds) => ApiError(
            StatusCode::PAYMENT_REQUIRED,
            json!({"error": "funds", "message": "not enough credit for this", "topup_url": app.cfg.billing_public_url}),
        ),
        BuildErr::Llm(LlmErr::Denied) => err(StatusCode::FORBIDDEN, "scope", "your key may not use inference: connect again with news and llm"),
        BuildErr::NoSources => err(StatusCode::NOT_FOUND, "nosources", "no coverage found for this story yet"),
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
    // An AI assistant signed in with OAuth (src/oauth.rs).
    if let Some(tok) = crate::oauth::bearer(h)
        && let Some(r) = crate::oauth::access(app, &tok).await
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
    if let Ok(Some(s)) = crate::access::sign_in(app, &cred, 60).await {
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
    match crate::access::local(&s) {
        Some(crate::access::Local::Owner) if app.cfg.owner_key.is_none() => None,
        Some(crate::access::Local::Pass) if !app.db.pass_live(&s.sub, now).await.unwrap_or(false) => None,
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
    match crate::access::sign_in(app, &cred, ttl).await.map_err(dbe)? {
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
    if crate::access::local(&probe).is_some() {
        return Ok(still_valid(app, probe, now).await.is_some());
    }
    let Some(b) = app.billing.as_ref() else { return Ok(false) };
    match b.verify(cred).await {
        Ok(v) => Ok(v.subject == sub),
        Err(crate::billing::BillErr::Unauthorized | crate::billing::BillErr::Forbidden) => Ok(false),
        Err(crate::billing::BillErr::Funds { .. }) => Ok(true),
        Err(crate::billing::BillErr::Unavailable(m)) => {
            tracing::error!("billing: {m}");
            Err(())
        }
    }
}

fn lang_of(l: Option<&String>) -> String {
    let l = l.map(|s| s.to_ascii_lowercase()).unwrap_or_default();
    if LANGS.iter().any(|(c, _)| *c == l) { l } else { "en".into() }
}

fn plan_terms(app: &App, plan: &str) -> (i64, i64) {
    match plan {
        "year" => (app.cfg.price_year_micros, 365 * 86_400),
        _ => (app.cfg.price_month_micros, 31 * 86_400),
    }
}

/// The member behind the cookie, renewing a lapsed auto-renew membership lazily.
async fn member(app: &App, h: &HeaderMap) -> R<(Session, Member)> {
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
async fn discuss_member(app: &App, h: &HeaderMap) -> R<Session> {
    match member(app, h).await {
        Ok((s, _)) => Ok(s),
        Err(e) if e.0 == StatusCode::UNAUTHORIZED || e.0 == StatusCode::PAYMENT_REQUIRED => {
            crate::access::visitor_session(app, h).ok_or(e)
        }
        Err(e) => Err(e),
    }
}

/// The shared members (access::OPEN, access::VISITORS): one address may start
/// OPEN_DISCUSS_PER_DAY stories and ask OPEN_ASK_PER_DAY questions a day, so no one
/// caller uses up the member's monthly allowance for everyone. Other sessions pass.
pub(crate) fn open_daily_cap(app: &App, s: &Session, h: &HeaderMap, kind: &str) -> R<()> {
    if !crate::access::shared(s) {
        return Ok(());
    }
    let (max, what) = if kind == "discuss" { (app.cfg.open_discuss_per_day, "new stories") } else { (app.open_asks(), "questions") };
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
enum From {
    /// The month's allowance.
    Allowance,
    /// The member's own wallet, or the owner's house key.
    Credit,
    /// A Lightning payment of this hash (src/lightning.rs).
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
async fn pay_for(app: &App, s: &Session, h: &HeaderMap, kind: &str, limit: i32) -> R<(Payer, From)> {
    let (address, now, open) = (client_ip(app, h), crate::now(), s.sub == crate::access::OPEN);
    let key = format!("open:{kind}:{address}");
    let max = if kind == "discuss" { app.cfg.open_discuss_per_day } else { app.open_asks() };
    // Free questions of all agents together: 20 in ten minutes. A paid one doesn't wait
    // for them.
    if open && kind == "ask" && (max == 0 || app.hits(&key) < max) && !app.allow(&format!("ask:{}", s.sub), 20, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many questions from agents without a sign-in just now, wait a few minutes"));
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
    let named = h.get(crate::lightning::NAMED).and_then(|v| v.to_str().ok());
    match l.past_limit(&address, kind, named, &free, resets).await {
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
async fn payer(app: &App, s: &Session, kind: &str, limit: i32) -> R<(Payer, bool)> {
    let period = util::period(crate::now());
    // The owner and guest passes have no wallet: the house pays, the owner always,
    // a pass within the members' allowance.
    match crate::access::local(s) {
        Some(_) if !app.llm.house_configured() => {
            return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site's model key (NEWS_HOUSE_KEY) is not set"));
        }
        Some(crate::access::Local::Owner) => return Ok((Payer::House, false)),
        Some(crate::access::Local::Pass) => {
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

fn summary(r: &crate::db::StoryRow, tr: Option<&(String, String)>) -> Value {
    let d = &r.data;
    let refs = d["refs"].as_array().map(|a| a.len()).unwrap_or(0);
    let rivals = d["refs"].as_array().into_iter().flatten().filter(|x| x["rival"] == true).count();
    let (title, dek) = match tr {
        Some((t, k)) if !t.is_empty() => (json!(t), json!(k)),
        _ => (d["title"].clone(), d["dek"].clone()),
    };
    json!({
        "id": r.id, "kind": r.kind, "title": title, "dek": dek, "topic": r.topic, "trend": r.trend,
        "origin": d["origin"], "refs": refs, "rivalRefs": rivals,
        // The debate's question only when there is a case against to weigh, and not
        // the stock one that only repeats the headline.
        "question": if d["caseAgainst"].as_array().is_some_and(|a| !a.is_empty()) && !stock_question(d) { d["question"].clone() } else { Value::Null },
        "built": d["built"], "created": r.created, "keptUntil": r.kept_until, "archived": r.archived,
        "translated": tr.is_some(),
        "post": rests_on_post(d),
        "status": story_status(d),
        "tone": d["signals"]["sentiment"]["overall"],
    })
}

/// What the evidence comes to, for a story's badge: "disputed" (sides contradict
/// each other), "verified" (a point confirmed by high-likelihood evidence),
/// "prior" (it rests on what the sources report), or "open".
fn story_status(d: &Value) -> &'static str {
    let any = |k: &str| d[k].as_array().is_some_and(|a| !a.is_empty());
    let weighs = |k: &str, w: &str| d[k].as_array().into_iter().flatten().any(|x| x["weight"] == w);
    if any("disputed") {
        "disputed"
    } else if weighs("confirmed", "high") || weighs("happened", "high") {
        "verified"
    } else if weighs("happened", "prior") || weighs("confirmed", "prior") {
        "prior"
    } else {
        "open"
    }
}

/// A story that starts from one social post and has nothing confirmed: the front
/// page doesn't lead with it while it has a reported story to lead with.
fn rests_on_post(d: &Value) -> bool {
    if d["confirmed"].as_array().is_some_and(|a| !a.is_empty()) {
        return false;
    }
    let Some(url) = d["seed"]["url"].as_str().filter(|u| !u.is_empty()) else { return false };
    let typed = d["refs"].as_array().into_iter().flatten().find(|r| r["url"].as_str() == Some(url)).map(|r| r["type"].as_str().unwrap_or(""));
    if matches!(typed, Some("social" | "forum")) {
        return true;
    }
    social_url(url)
}

/// A post on a social network or forum, by its address.
fn social_url(url: &str) -> bool {
    const SITES: &[&str] = &[
        "bsky.app", "x.com", "twitter.com", "threads.net", "threads.com", "reddit.com", "facebook.com",
        "instagram.com", "tiktok.com", "t.me", "news.ycombinator.com", "truthsocial.com", "vk.com", "weibo.com",
    ];
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    SITES.iter().any(|s| host == *s || host.ends_with(&format!(".{s}")))
        // Mastodon and other fediverse servers: https://server/@name/123
        || path.starts_with('@')
}

/// The question the pipeline falls back on when the model gives none.
fn stock_question(d: &Value) -> bool {
    let q = d["question"].as_str().unwrap_or("");
    q.starts_with("Is the main account of \"") && q.ends_with("\" right?")
}

async fn summaries(app: &App, rows: &[crate::db::StoryRow], lang: &str) -> R<Vec<Value>> {
    let tr = if lang == "en" {
        HashMap::new()
    } else {
        let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
        app.db.translated_heads(&ids, lang).await.map_err(dbe)?
    };
    let ids: Vec<String> = rows.iter().map(|r| r.id.clone()).collect();
    let notes = app.db.note_counts(&ids).await.map_err(dbe)?;
    Ok(rows
        .iter()
        .map(|r| {
            let mut v = summary(r, tr.get(&r.id));
            let (n, distilled, challenges) = notes.get(&r.id).copied().unwrap_or((0, 0, 0));
            v["notes"] = json!({"count": n, "distilled": distilled, "challenges": challenges});
            v
        })
        .collect())
}

// ── static files ───────────────────────────────────────────────────────────────

const INDEX: &str = include_str!("../static/index.html");
const APP_JS: &str = include_str!("../static/app.js");
const STYLE: &str = include_str!("../static/style.css");
/// The Agent News mark, redrawn as SVG from the logo, plus raster icons.
const BRAND: &[(&str, &str, &[u8])] = &[
    ("mark.svg", "image/svg+xml", include_bytes!("../static/brand/mark.svg")),
    ("apple-touch-icon.png", "image/png", include_bytes!("../static/brand/apple-touch-icon.png")),
    ("mark-512.png", "image/png", include_bytes!("../static/brand/mark-512.png")),
    // From docs/brand/agent-news.jpeg: the robot reading the paper, by the title and in the tab.
    ("logo-96.png", "image/png", include_bytes!("../static/brand/logo-96.png")),
    ("icon-32.png", "image/png", include_bytes!("../static/brand/icon-32.png")),
    ("icon-192.png", "image/png", include_bytes!("../static/brand/icon-192.png")),
];
/// The page's typefaces (latin subsets, SIL Open Font License, see static/fonts/OFL.txt).
const FONTS: &[(&str, &[u8])] = &[
    ("gelasio.woff2", include_bytes!("../static/fonts/gelasio.woff2")),
    ("gelasio-italic.woff2", include_bytes!("../static/fonts/gelasio-italic.woff2")),
    ("commissioner.woff2", include_bytes!("../static/fonts/commissioner.woff2")),
    ("crimson-pro.woff2", include_bytes!("../static/fonts/crimson-pro.woff2")),
    ("crimson-pro-italic.woff2", include_bytes!("../static/fonts/crimson-pro-italic.woff2")),
    ("lato-400.woff2", include_bytes!("../static/fonts/lato-400.woff2")),
    ("lato-700.woff2", include_bytes!("../static/fonts/lato-700.woff2")),
    ("spline-sans-mono.woff2", include_bytes!("../static/fonts/spline-sans-mono.woff2")),
];
const I18N: &[(&str, &str)] = &[
    ("en", include_str!("../static/i18n/en.json")),
    ("ja", include_str!("../static/i18n/ja.json")),
    ("fr", include_str!("../static/i18n/fr.json")),
    ("es", include_str!("../static/i18n/es.json")),
    ("pt", include_str!("../static/i18n/pt.json")),
    ("de", include_str!("../static/i18n/de.json")),
    ("ru", include_str!("../static/i18n/ru.json")),
    ("zh", include_str!("../static/i18n/zh.json")),
];

fn asset(ct: &'static str, body: &'static str, cache: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, cache)], body).into_response()
}

/// A tag that changes whenever the page's code, style or texts change (and with
/// each commit), so a new deploy always gets new addresses for them.
static BUILD: LazyLock<String> = LazyLock::new(|| {
    let mut all = format!("{}\n{APP_JS}\n{STYLE}", util::COMMIT);
    for (_, body) in I18N {
        all.push_str(body);
    }
    util::hash(&all)[..12].to_string()
});

/// index.html with versioned asset addresses and the version on <html>.
static PAGE: LazyLock<String> = LazyLock::new(|| {
    let b = BUILD.as_str();
    INDEX
        .replacen("<html lang=\"en\">", &format!("<html lang=\"en\" data-build=\"{b}\" data-version=\"{}\" data-commit=\"{}\">", util::VERSION, util::COMMIT), 1)
        .replace("href=\"/style.css\"", &format!("href=\"/style.css?v={b}\""))
        .replace("src=\"/app.js\"", &format!("src=\"/app.js?v={b}\""))
});

#[derive(Deserialize)]
struct V {
    v: Option<String>,
}

/// Versioned addresses never change content, so browsers may keep them; any
/// other request (an old or missing tag) is never cached.
fn versioned(v: &V) -> &'static str {
    if v.v.as_deref() == Some(BUILD.as_str()) { "public, max-age=31536000, immutable" } else { "no-store" }
}

/// The page's headers. Its HTML is public and the same for everyone, so other sites may
/// read it, as conformance checks and other agent sites do.
fn page_headers() -> [(header::HeaderName, &'static str); 3] {
    [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
    ]
}

async fn index() -> Response {
    (page_headers(), PAGE.as_str()).into_response()
}
/// A story's page: the same app, with the story's title, description, record
/// and text already in the HTML for page readers (page.rs). Any failure sends
/// the plain page, which loads the story as before.
async fn story_index(State(app): St, Path(id): Path<String>) -> Response {
    let page = match story(State(app.clone()), Path(id.clone()), Query(LangQ { lang: None, tr: None })).await {
        Ok(Json(v)) => {
            let mut st = v["story"].clone();
            if st.get("id").is_none() {
                st["id"] = json!(id);
            }
            crate::page::story_page(PAGE.as_str(), &id, &st, &app.cfg.public_url)
        }
        Err(_) => PAGE.clone(),
    };
    (page_headers(), page).into_response()
}
async fn app_js(Query(v): Query<V>) -> Response {
    asset("text/javascript; charset=utf-8", APP_JS, versioned(&v))
}
async fn style(Query(v): Query<V>) -> Response {
    asset("text/css; charset=utf-8", STYLE, versioned(&v))
}

/// GET /api/version: what is running, so an open page can tell a new deploy.
async fn version() -> Json<Value> {
    Json(json!({"version": util::VERSION, "commit": util::COMMIT, "build": BUILD.as_str()}))
}
async fn brand(Path(file): Path<String>) -> Response {
    match BRAND.iter().find(|(f, _, _)| *f == file) {
        Some((_, ct, body)) => {
            ([(header::CONTENT_TYPE, *ct), (header::CACHE_CONTROL, "public, max-age=86400")], *body).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
/// Font files never change under a name: a new font gets a new name.
async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(f, _)| *f == file) {
        Some((_, body)) => {
            ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], *body)
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
/// Old browsers and crawlers ask for /favicon.ico; a PNG served there works.
async fn favicon() -> Response {
    brand(Path("apple-touch-icon.png".into())).await
}
async fn i18n(Path(file): Path<String>, Query(v): Query<V>) -> Response {
    let lang = file.trim_end_matches(".json");
    match I18N.iter().find(|(l, _)| *l == lang) {
        Some((_, body)) => asset("application/json; charset=utf-8", body, versioned(&v)),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Strict CSP (no third-party anything), CSRF header on writes, no-store on API.
async fn guard(req: Request<axum::body::Body>, next: Next) -> Response {
    let writes = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    let api = req.uri().path().starts_with("/api/");
    if writes && api && req.headers().get("x-news").and_then(|v| v.to_str().ok()) != Some("1") {
        return err(StatusCode::FORBIDDEN, "csrf", "missing X-News header").into_response();
    }
    let path = req.uri().path().to_string();
    let mut r = next.run(req).await;
    let h = r.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(crate::agent::csp_for(&path)));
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

/// Requests an open page repeats every few seconds, and the page's own files.
fn polled(path: &str) -> bool {
    const POLLED: &[&str] = &["/api/admin/activity", "/api/jobs/", "/api/builds", "/api/version", "/api/me", "/api/trends"];
    const FILES: &[&str] = &["/fonts/", "/agent/", "/i18n/", "/brand/", "/app.js", "/style.css", "/favicon"];
    POLLED.iter().any(|p| path == *p || (p.ends_with('/') && path.starts_with(p)) || path.starts_with(&format!("{p}/")))
        || FILES.iter().any(|p| path.starts_with(p))
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/story/{id}", get(story_index))
        .route("/story/{id}/history", get(index))
        .route("/agent-log", get(index))
        .route("/topic/{t}", get(index))
        .route("/trend/{t}", get(index))
        .route("/discussed", get(index))
        .route("/archive", get(index))
        .route("/settings", get(index))
        .route("/admin", get(index))
        .route("/feed", get(index))
        .route("/app.js", get(app_js))
        .route("/style.css", get(style))
        .route("/i18n/{file}", get(i18n))
        .route("/brand/{file}", get(brand))
        .route("/fonts/{file}", get(font))
        .route("/favicon.ico", get(favicon))
        .route("/healthz", get(|| async { "ok" }))
        .route("/api/version", get(version))
        .route("/readyz", get(readyz))
        .route("/api/config", get(config))
        .route("/api/method", get(method))
        .route("/api/edition", get(edition))
        .route("/api/edition/status", get(edition_status))
        .route("/api/stories", get(stories))
        .route("/api/stories/{id}", get(story))
        .route("/api/stories/{id}/translate", post(translate_story))
        .route("/api/stories/{id}/comments", get(comments).post(add_comment))
        .route("/api/stories/{id}/ask", post(ask))
        .route("/api/stories/{id}/analyses", get(analyses).post(add_analysis))
        .route("/api/stories/{id}/reopen", post(reopen_debate))
        .route("/api/stories/{id}/revisions", get(revisions))
        .route("/api/agent-log", get(agent_log))
        .route("/api/agents", get(agents_status))
        .route("/api/stories/{id}/translation-source", get(translation_source))
        .route("/api/stories/{id}/translations", post(add_translation))
        .route("/api/analyses/{id}", delete(delete_analysis))
        .route("/api/analyses/{id}/incorporate", post(incorporate).delete(unincorporate))
        .route("/api/analyses/{id}/translations", post(translate_analysis))
        .route("/api/stories/{id}/likely", post(likely_save).delete(likely_drop))
        .route("/api/stories/{id}/rewrite", get(rewrite_draft).post(rewrite_start).put(rewrite_publish).delete(rewrite_undo))
        .route("/api/stories/{id}/rewrite/translations", post(translate_rewrite))
        .route("/api/stories/{id}/refresh", post(refresh_sources).delete(refresh_undo))
        .route("/api/stories/{id}/countries", get(story_countries).post(retry_countries))
        .route("/api/topics/{topic}/fetch", post(fetch_topic))
        .route("/api/stories/{id}/recover", post(recover))
        .route("/api/comments/{id}", delete(delete_comment))
        .route("/api/comments/{id}/vote", post(vote))
        .route("/api/check", get(check_claim))
        .route("/api/trends", get(trends))
        .route("/api/archive", get(archive))
        .route("/api/feeds", get(feeds))
        .route("/api/feed", get(feed))
        .route("/api/jobs/{id}", get(job))
        .route("/api/builds", get(open_builds))
        .route("/api/builds/{id}/resume", post(resume_build))
        .route("/api/admin/activity", get(admin_activity))
        .route("/api/admin/model", axum::routing::put(admin_model).delete(admin_model_reset))
        .route("/api/lookup", get(lookup))
        .route("/api/lookup/img", get(lookup_img))
        .route("/api/login", post(login))
        .route("/api/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/subscribe", post(subscribe))
        .route("/api/subscribe/auto", post(auto_renew))
        .route("/api/discuss/find", get(discuss_find_get).post(discuss_find))
        .route("/api/discuss", post(discuss))
        .route("/api/admin", get(admin_get))
        .route("/api/admin/search", axum::routing::put(admin_search).delete(admin_search_reset))
        .route("/api/admin/fetch", axum::routing::put(admin_fetch).delete(admin_fetch_reset))
        .route("/api/admin/newsdata", axum::routing::put(admin_newsdata).delete(admin_newsdata_reset))
        .route("/api/admin/newsdata/run", post(admin_newsdata_run))
        .route("/api/admin/compare", post(admin_compare))
        .route("/api/admin/codes", post(admin_code))
        .route("/api/admin/claim", post(admin_claim))
        .route("/api/admin/admins/{handle}", delete(admin_remove))
        .route("/api/agent/log", post(crate::agent::turn_log).layer(axum::extract::DefaultBodyLimit::max(128 * 1024)))
        .route("/agent/llm/v1/chat/completions", post(crate::agent::chat).layer(axum::extract::DefaultBodyLimit::max(512 * 1024)))
        .route("/agent/llm/v1/models", get(crate::agent::models))
        // The site folder that holds agent-manifest.json is also a page that runs the
        // network, the one the conformance check opens when given /agent/.
        .route("/agent", get(index))
        .route("/agent/", get(index))
        .route("/agent/{*path}", get(crate::agent::file))
        .route("/agent-manifest.json", get(crate::agent::root_manifest))
        .route("/links.json", get(crate::agent::root_links))
        .route("/.well-known/nsdeploy.json", get(crate::agent::well_known))
        .route("/.well-known/nsdeploy-agent.json", get(crate::agent::well_known_agent))
        .route("/llms.txt", get(crate::agent::llms_txt))
        .route("/robots.txt", get(crate::bots::robots))
        .route("/md/{id}", get(crate::agent::md))
        .route("/mcp", post(crate::mcp::post).get(crate::mcp::get).options(crate::mcp::options))
        .route("/mcp/member", post(crate::mcp::post_member).get(crate::mcp::get_member).options(crate::mcp::options))
        .route("/.well-known/oauth-protected-resource", get(crate::oauth::resource_metadata).options(crate::oauth::preflight))
        .route("/.well-known/oauth-protected-resource/{*rest}", get(crate::oauth::resource_metadata).options(crate::oauth::preflight))
        .route("/.well-known/oauth-authorization-server", get(crate::oauth::server_metadata).options(crate::oauth::preflight))
        .route("/.well-known/oauth-authorization-server/{*rest}", get(crate::oauth::server_metadata).options(crate::oauth::preflight))
        .route("/oauth/register", post(crate::oauth::register).options(crate::oauth::preflight))
        .route("/oauth/authorize", get(crate::oauth::authorize_page).post(crate::oauth::authorize_submit))
        .route("/oauth/token", post(crate::oauth::token).options(crate::oauth::preflight))
        .route("/oauth/revoke", post(crate::oauth::revoke).options(crate::oauth::preflight))
        .route("/api/oauth/apps", get(crate::oauth::apps))
        .route("/api/oauth/apps/{id}", delete(crate::oauth::disconnect))
        .layer(middleware::from_fn(guard))
        .layer(middleware::from_fn_with_state(app.clone(), crate::bots::gate))
        .layer(middleware::from_fn_with_state(app.clone(), trace_request))
        .layer(axum::extract::DefaultBodyLimit::max(32 * 1024))
        .with_state(app)
}

type St = State<App>;

async fn readyz(State(app): St) -> StatusCode {
    match app.db.ping().await {
        Ok(()) => StatusCode::OK,
        Err(_) => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn config(State(app): St) -> Json<Value> {
    let c = &app.cfg;
    let edition = app.db.kv_get("edition_status").await.ok().flatten().map(|(v, _)| v);
    Json(json!({
        "version": util::VERSION,
        "commit": util::COMMIT,
        "build": BUILD.as_str(),
        "languages": LANGS.iter().map(|(c, n)| json!({"code": c, "name": n})).collect::<Vec<_>>(),
        "topics": TOPICS,
        "plans": {
            "month": {"micros": c.price_month_micros},
            "year": {"micros": c.price_year_micros},
        },
        "allowance": {"discuss": c.allowance_discuss, "ask": c.allowance_ask},
        "models": models_shown(&app),
        "search": app.search.configured(),
        "searchMode": app.search.settings().mode,
        "searchLanguages": app.search.langs(),
        "searchStats": app.search.stats(),
        "index": app.db.index_stats(crate::now()).await.ok(),
        "relations": crate::rivals::summary(),
        "trendSources": ["Google Trends", "Hacker News", "Reddit", "Wikipedia", "Mastodon", "Bluesky"],
        "billing": {
            "enabled": app.billing.is_some(),
            "topup": c.billing_public_url,
            "connect": format!("{}/?connect=news&origin={}&services=news,llm", c.billing_public_url, c.public_url),
            "origin": c.billing_public_url,
        },
        "house": app.llm.house_configured(),
        // Sign-in works without billing when the owner key is set or a guest pass is live.
        "signIn": app.billing.is_some()
            || c.owner_key.is_some()
            || app.db.active_passes(crate::now()).await.unwrap_or(0) > 0,
        "freeAssistant": c.agent_free_calls > 0 && app.llm.house_configured(),
        // Visitors may add a story with their own assistant connected, without a sign-in.
        "visitorDiscuss": c.visitor_agents && app.llm.house_configured(),
        // Visitors may send a review note from the page without a sign-in.
        "visitorNotes": c.visitor_agents,
        "feeds": {"default": c.feeds, "mode": c.feed_mode},
        "mcp": format!("{}/mcp", c.public_url.trim_end_matches('/')),
        "edition": {"enabled": c.edition_enabled, "everyMinutes": c.edition_interval_min, "status": edition},
        "retention": {"days": c.retention_days, "graceDays": c.archive_grace_days},
        "stats": app.db.counts().await.ok(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct LangQ {
    pub(crate) lang: Option<String>,
    /// "1": apply a ready translation into `lang`. Without it a story comes as
    /// written, with what translations exist; readers ask for one.
    #[serde(default)]
    pub(crate) tr: Option<String>,
}

pub(crate) async fn edition(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let Some((created, label, ids)) = app.db.latest_edition().await.map_err(dbe)? else {
        return Ok(Json(json!({"label": null, "stories": []})));
    };
    let mut rows = app.db.stories_by_ids(&ids).await.map_err(dbe)?;
    rows.retain(readable);
    drop_repeats(&mut rows);
    Ok(Json(json!({"label": label, "created": created, "stories": summaries(&app, &rows, &lang).await?})))
}

/// Two stories of one edition are the same event when they share at least this many
/// source addresses.
const SAME_EVENT_SOURCES: usize = 3;

/// Leave out of the front page a story about the same event as one above it (two
/// picks of one story, built from different headlines): it shares
/// SAME_EVENT_SOURCES or more sources with it. The story stays readable at its own
/// address.
pub(crate) fn drop_repeats(rows: &mut Vec<crate::db::StoryRow>) {
    let urls = |r: &crate::db::StoryRow| -> std::collections::HashSet<String> {
        let mut u: std::collections::HashSet<String> = r.data["refs"].as_array().into_iter().flatten().filter_map(|x| x["url"].as_str()).map(str::to_string).collect();
        if let Some(seed) = r.data["seed"]["url"].as_str() {
            u.insert(seed.to_string());
        }
        u
    };
    let mut kept: Vec<std::collections::HashSet<String>> = vec![];
    rows.retain(|r| {
        let mine = urls(r);
        if kept.iter().any(|k| k.intersection(&mine).count() >= SAME_EVENT_SOURCES) {
            return false;
        }
        kept.push(mine);
        true
    });
}

/// How the front page's build is going, for the site to show while it runs.
/// Admins also see which sources failed and which stories couldn't be built.
async fn edition_status(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let now = crate::now();
    let v = app.db.kv_get("edition_status").await.map_err(dbe)?.map(|(v, _)| v).unwrap_or(json!({}));
    let step = v["step"].as_str().unwrap_or("");
    let at = v["at"].as_i64().unwrap_or(0);
    // A build updates its status at least every few minutes; one that stopped
    // without saying so (the pod restarted) reads as stopped.
    let running = !step.is_empty() && step != "done" && step != "failed";
    let stalled = running && now - at > 20 * 60;
    let last = app.db.latest_edition().await.map_err(dbe)?.map(|(t, _, _)| t);
    let every = app.cfg.edition_interval_min.max(30) as i64 * 60;
    let next = if !app.cfg.edition_enabled || (running && !stalled) {
        None
    } else if step == "failed" {
        v["retry"].as_i64().or(Some(at + 1_800))
    } else {
        Some(last.map(|t| t + every).unwrap_or(now).max(now))
    };
    let admin = match session_of(&app, &h).await {
        Some(s) => app.db.is_admin(&s.sub).await.unwrap_or(false),
        None => false,
    };
    let mut out = json!({
        "step": step, "phase": v["phase"], "detail": v["detail"], "started": v["started"], "at": at,
        "running": running && !stalled, "stalled": stalled,
        "built": v["built"], "reused": v["reused"], "failedCount": v["failed"].as_array().map(Vec::len).unwrap_or(0),
        "last": last, "next": next, "enabled": app.cfg.edition_enabled,
    });
    // Visitors aren't told about a failed build: the edition's date already says
    // how old it is, and only an admin can do anything about it.
    if !admin && step == "failed" {
        out["detail"] = json!({});
        out["step"] = json!("");
        out["next"] = Value::Null;
    }
    if admin {
        out["failed"] = v["failed"].clone();
        out["problems"] = v["problems"].clone();
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
pub(crate) struct ListQ {
    kind: Option<String>,
    topic: Option<String>,
    trend: Option<String>,
    before: Option<i64>,
    lang: Option<String>,
    /// words that must all appear in the headline or summary
    q: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct CheckQ {
    claim: Option<String>,
}

/// "Check this claim": how the stories Agent News has analysed treat a claim
/// (claims.rs). Public, for any site: it reads only what the story pages show.
pub(crate) async fn check_claim(State(app): St, Query(q): Query<CheckQ>) -> R<Json<Value>> {
    let claim = util::clip(q.claim.as_deref().unwrap_or("").trim(), 300);
    if claim.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "claim", "give the claim to check as ?claim=..."));
    }
    let words = crate::claims::search_words(&claim);
    let rows = app.db.mentioning(&words, 40).await.map_err(dbe)?;
    let stories: Vec<(String, String, Value)> =
        rows.into_iter().filter(readable).map(|r| (r.id.clone(), r.data["title"].as_str().unwrap_or("").to_string(), r.data)).collect();
    Ok(Json(crate::claims::check(&claim, &stories, &app.cfg.public_url)))
}

pub(crate) async fn stories(State(app): St, Query(q): Query<ListQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let kind = q.kind.unwrap_or_default();
    let kind = if kind == "edition" || kind == "discussed" { kind } else { String::new() };
    let topic = q.topic.unwrap_or_default();
    let words = q.q.as_deref().map(str::trim).unwrap_or("");
    let rows = if words.is_empty() {
        app.db.list(&kind, &topic, q.trend.as_deref().unwrap_or(""), 30, q.before.unwrap_or(i64::MAX)).await
    } else {
        app.db.search(&util::clip(words, 200), 30).await
    }
    .map_err(dbe)?;
    let mut rows = rows;
    rows.retain(readable);
    Ok(Json(json!({"stories": summaries(&app, &rows, &lang).await?})))
}

/// A story with something on it. Builds the model left empty (a "..." title and no
/// points) are kept in the database but left off the front page and the lists.
fn readable(r: &crate::db::StoryRow) -> bool {
    use crate::pipeline::{real_text, says_something};
    let text = |k: &str| r.data[k].as_str().is_some_and(real_text);
    says_something(&r.data, &r.data) || (text("title") && text("dek"))
}

/// The language a story was written in (older stories: English).
/// The block an anchor names ("happened.2", "caseFor.0.rebuttal", "question"):
/// a path into the story, each part a key or an index.
fn block_at<'a>(data: &'a Value, anchor: &str) -> Option<&'a Value> {
    anchor.split('.').filter(|p| !p.is_empty()).try_fold(data, |v, p| match p.parse::<usize>() {
        Ok(i) => v.get(i),
        Err(_) => v.get(p),
    })
}

/// A block's own text ("" when the anchor names none).
pub(crate) fn block_text(data: &Value, anchor: &str) -> String {
    match block_at(data, anchor) {
        Some(Value::String(t)) => t.clone(),
        Some(v) => v["text"].as_str().unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// A text's [n] source numbers, taken out of it: "B, as X says [2] [3]." gives
/// ("B, as X says.", [2, 3]).
pub(crate) fn strip_refs(text: &str) -> (String, Vec<i64>) {
    let mut out = String::with_capacity(text.len());
    let mut refs = vec![];
    let mut rest = text;
    while let Some(i) = rest.find('[') {
        let after = &rest[i + 1..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if (1..=3).contains(&digits.len()) && after[digits.len()..].starts_with(']') {
            out.push_str(rest[..i].trim_end());
            refs.push(digits.parse().unwrap_or(0));
            rest = &after[digits.len() + 1..];
        } else {
            out.push_str(&rest[..=i]);
            rest = after;
        }
    }
    out.push_str(rest);
    refs.retain(|n| *n > 0);
    (out.trim().to_string(), refs)
}

/// Put accepted edits and merged notes in their blocks, oldest first, so the latest
/// wins. A note the reviewing agent merged brings the text it wrote, and its links
/// join the story's sources.
pub(crate) fn apply_accepted(data: &mut Value, additions: &[Value]) {
    for a in additions.iter().filter(|a| a["kind"] == "edit" || !a["mergedText"].as_str().unwrap_or("").is_empty()) {
        let mark = json!({"id": a["id"], "by": a["author"], "at": a["incorporated"], "lang": a["lang"], "agent": a["incorporatedBy"] == "agent"});
        let text = if a["kind"] == "edit" {
            a["translation"]["body"].as_str().or(a["body"].as_str()).unwrap_or("").to_string()
        } else {
            link_sources(data, &a["links"], a["mergedText"].as_str().unwrap_or(""))
        };
        if !text.is_empty() {
            apply_edit(data, a["anchor"].as_str().unwrap_or(""), &text, mark);
        }
    }
}

/// A story's data as readers see it: with its accepted edits and merged notes.
pub(crate) async fn current_data(app: &App, id: &str) -> Result<Option<Value>, String> {
    let Some(st) = app.db.story(id).await.map_err(|e| e.to_string())? else { return Ok(None) };
    let mut data = st.data;
    let additions = app.db.story_additions(id).await.map_err(|e| e.to_string())?;
    apply_accepted(&mut data, &additions);
    Ok(Some(data))
}

/// Add a merged note's links to the story's sources, once each by address, and put
/// their numbers in place of the [L1], [L2]… the reviewing agent cited them by.
pub(crate) fn link_sources(data: &mut Value, links: &Value, text: &str) -> String {
    let mut text = text.to_string();
    if !data["refs"].is_array() {
        data["refs"] = json!([]);
    }
    for (i, l) in links.as_array().into_iter().flatten().enumerate() {
        let tag = format!("[L{}]", i + 1);
        let Some(url) = l["url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")) else {
            text = text.replace(&tag, "");
            continue;
        };
        let refs = data["refs"].as_array_mut().expect("refs is an array");
        let n = match refs.iter().position(|r| r["url"].as_str() == Some(url)) {
            Some(p) => p + 1,
            None => {
                let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.").to_string();
                refs.push(json!({"n": refs.len() + 1, "url": url, "title": l["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(url),
                                 "outlet": host, "site": host, "reader": true, "type": "reader", "country": "", "lang": "", "origin": false, "rival": false}));
                refs.len()
            }
        };
        text = text.replace(&tag, &format!("[{n}]"));
    }
    // A link number the note does not have.
    while let Some(i) = text.find("[L") {
        let end = text[i..].find(']').map_or(text.len(), |e| i + e + 1);
        text.replace_range(i..end, "");
    }
    text
}

/// Put an accepted edit's text in its block, and mark the block as edited. The
/// block's sources are the [n] numbers the edit cites, shown as its chips, or, when
/// it cites none, the ones the block had.
fn apply_edit(data: &mut Value, anchor: &str, text: &str, mark: Value) -> bool {
    let (plain, cited) = strip_refs(text);
    let text = plain.as_str();
    let mut v = &mut *data;
    for p in anchor.split('.').filter(|p| !p.is_empty()) {
        let next = match p.parse::<usize>() {
            Ok(i) => v.get_mut(i),
            Err(_) => v.get_mut(p),
        };
        match next {
            Some(n) => v = n,
            None => return false,
        }
    }
    match v {
        Value::String(t) => {
            *t = text.to_string();
            true
        }
        Value::Object(o) => {
            o.insert("text".into(), json!(text));
            if !cited.is_empty() {
                let mut refs = cited.clone();
                refs.dedup();
                o.insert("refs".into(), json!(refs));
            }
            o.insert("edited".into(), mark);
            true
        }
        _ => false,
    }
}

pub(crate) fn story_lang(data: &Value) -> String {
    data["lang"].as_str().filter(|l| translate::lang_name(l).is_some()).unwrap_or("en").to_string()
}

pub(crate) async fn story(State(app): St, Path(id): Path<String>, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let apply = matches!(q.tr.as_deref(), Some("1" | "true"));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let mut data = r.data.clone();
    let written = story_lang(&data);
    let mut tr_status = if lang == written { "none" } else { "missing" };
    let mut by = Value::Null;
    let mut part = Value::Null;
    let mut shown = written.clone();
    if lang != written
        && let Some((sig, status, tdata, _)) = app.db.translation(&id, &lang).await.map_err(dbe)?
        && sig == r.sig
    {
        tr_status = match status.as_str() {
            "done" => "done",
            "pending" => "pending",
            "partial" => "partial",
            _ => "failed",
        };
        if let Some(t) = tdata.filter(|_| status == "done" || status == "partial") {
            by = t["translatedBy"].clone();
            if status == "partial" {
                let of = translate::collect(&r.data, &lang).len();
                part = json!({"done": t["trDone"].as_array().map(Vec::len).unwrap_or(0), "of": of});
            }
            if apply {
                data = t;
                if let Some(o) = data.as_object_mut() {
                    o.remove("trDone");
                }
                shown = lang.clone();
            }
        }
    }
    data["id"] = json!(r.id);
    data["lang"] = json!(shown);
    // Readers' analyses made part of the story (by its author or an admin), as
    // written, in Markdown.
    let additions = app.db.story_additions(&id).await.map_err(dbe)?;
    // The admin's rewrite of the whole page, if there is one, with its kept
    // translation into the reader's language; additions it merged are marked.
    let mut rewrite = app.db.kv_get(&format!("rewrite:{id}")).await.map_err(dbe)?.map(|(v, _)| v);
    data["complexity"] = crate::synth::complexity(&r.data, &additions, rewrite.as_ref());
    if let Some(rw) = rewrite.as_mut() {
        let v = rw["v"].as_i64().unwrap_or(1);
        if lang != rw["lang"].as_str().unwrap_or("") {
            rw["translation"] = app.db.kv_get(&format!("tr:rw:{id}:{v}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
        }
    }
    let merged: Vec<i64> = rewrite.as_ref().map(|r| r["merged"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect()).unwrap_or_default();
    if let Some(rw) = rewrite {
        data["rewrite"] = rw;
    }
    if let Some(l) = likely_in(&app, &id, &lang).await? {
        data["likely"] = l;
    }
    if !additions.is_empty() {
        let mut out = vec![];
        for a in &additions {
            let mut a = a.clone();
            if let Some(o) = a.as_object_mut() { o.remove("yours"); }
            let aid = a["id"].as_i64().unwrap_or(0);
            a["merged"] = json!(merged.contains(&aid));
            if lang != a["lang"].as_str().unwrap_or("") {
                a["translation"] = app.db.kv_get(&format!("tr:an:{aid}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
            }
            out.push(a);
        }
        apply_accepted(&mut data, &out);
        data["additions"] = json!(out);
    }
    Ok(Json(json!({
        "story": data,
        "written": written,
        "shown": shown,
        "translation": tr_status,
        "translatedBy": by,
        "translationPart": part,
        "kind": r.kind,
        "created": r.created,
        "keptUntil": r.kept_until,
        "archived": r.archived,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LangB {
    lang: String,
}

pub(crate) async fn translate_story(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<LangB>) -> R<Json<Value>> {
    let lang = lang_of(Some(&b.lang));
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "translation is switched off"));
    }
    if !app.allow(&format!("tr:{}", client_ip(&app, &h)), 30, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many translation requests, try later"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if lang == story_lang(&r.data) {
        return Ok(Json(json!({"status": "none"})));
    }
    if app.db.claim_translation(&id, &lang, &r.sig, crate::now()).await.map_err(dbe)? {
        let a = app.clone();
        tokio::spawn(async move {
            let _p = a.translating.clone().acquire_owned().await;
            translate::story(a, r.id, lang, r.sig, r.data).await;
        });
        return Ok(Json(json!({"status": "pending"})));
    }
    let st = app.db.translation(&id, &lang).await.map_err(dbe)?.map(|t| t.1).unwrap_or_else(|| "pending".into());
    Ok(Json(json!({"status": st})))
}

// Translations by readers' own AI (MCP prompt `translate_story`): the texts to
// translate, then the translation, kept and credited to the reader and model.

#[derive(Deserialize)]
pub(crate) struct TrSourceQ {
    lang: String,
}

pub(crate) async fn translation_source(State(app): St, Path(id): Path<String>, Query(q): Query<TrSourceQ>) -> R<Json<Value>> {
    let lang = lang_of(Some(&q.lang));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let written = story_lang(&r.data);
    if lang == written {
        return Err(err(StatusCode::BAD_REQUEST, "samelang", "the story is already written in that language"));
    }
    let all = translate::collect(&r.data, &lang);
    let row = app.db.translation(&id, &lang).await.map_err(dbe)?.filter(|t| t.0 == r.sig);
    let state = row.as_ref().map(|t| t.1.clone());
    // A partial translation: only the texts still missing are listed.
    let done: HashSet<String> = row
        .as_ref()
        .filter(|t| t.1 == "partial")
        .and_then(|t| t.2.as_ref())
        .map(|d| d["trDone"].as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let items: Vec<Value> = all.iter().filter(|(p, _)| !done.contains(p)).map(|(p, t)| json!({"path": p, "text": t})).collect();
    Ok(Json(json!({
        "id": id, "from": written, "to": lang, "toName": translate::lang_name(&lang), "sig": r.sig,
        "existing": state, "count": items.len(), "of": all.len(), "translated": done.len(), "items": items,
        "rules": "Translate each text faithfully and neutrally into the target language; keep names recognisable, numbers unchanged, source numbers as they are. Return each path with its translated text. Only texts not translated yet are listed; you may send them in parts, each part is kept and merged.",
    })))
}

#[derive(Deserialize)]
pub(crate) struct TrItem {
    path: String,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct AddTrB {
    lang: String,
    sig: String,
    items: Vec<TrItem>,
    #[serde(default)]
    model: String,
}

/// A story's sources as they were read for its analysis, in their own language:
/// the numbered refs asked for (all, eight at a time, when none are), each with
/// the text the build kept, or read again (fetch cache first) when it kept none.
/// For a reader's own model, so it fetches only the sources it needs.
pub(crate) async fn story_sources(app: &App, id: &str, want: &[usize], from: usize, max_chars: usize) -> Result<Value, ApiError> {
    let r = app.db.story(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let refs: Vec<Value> = r.data["refs"].as_array().cloned().unwrap_or_default();
    let kept: Vec<Value> = app.db.story_build(id).await.map_err(dbe)?.and_then(|b| b.state["srcs"].as_array().cloned()).unwrap_or_default();
    let by_url: HashMap<&str, &Value> = kept.iter().filter_map(|s| Some((s["hit"]["url"].as_str()?, s))).collect();
    let ns: Vec<usize> = if want.is_empty() { (from.max(1)..=refs.len()).take(4).collect() } else { want.iter().copied().filter(|n| *n >= 1 && *n <= refs.len()).take(8).collect() };
    // One answer stays small enough for a small model's context: about 9,000
    // characters in all, shared among the sources asked for.
    let max_chars = max_chars.clamp(400, 8_000).min((9_000 / ns.len().max(1)).max(400));
    let mut out = vec![];
    let mut fetched = 0;
    for n in &ns {
        let rf = &refs[n - 1];
        let url = rf["url"].as_str().unwrap_or("");
        let mut text = by_url
            .get(url)
            .map(|s| {
                let full = s["page"]["full"].as_str().unwrap_or("");
                if full.chars().count() > s["excerpt"].as_str().unwrap_or("").chars().count() { full.to_string() } else { s["excerpt"].as_str().unwrap_or("").to_string() }
            })
            .unwrap_or_default();
        let mut how = if text.is_empty() { "none" } else { "kept" };
        // Read again only what was asked for by number, a few at a time.
        if text.is_empty() && !want.is_empty() && fetched < 4 && !url.is_empty() {
            fetched += 1;
            if let Ok(p) = crate::polite::why(format!("sources of {id}"), app.search.page(url, max_chars)).await {
                text = p.text;
                how = "read";
            }
            // Outlets that turn the site's reader away (paywalls, bot walls) often still
            // open through Jina Reader, the free reader the assistant has as read_page.
            if text.trim().is_empty()
                && let Ok(v) = crate::partners::read_page(app, url, max_chars).await
            {
                text = v["text"].as_str().unwrap_or("").to_string();
                if !text.is_empty() {
                    how = "reader";
                }
            }
        }
        out.push(json!({"n": n, "outlet": rf["outlet"], "site": rf["site"], "country": rf["country"], "rival": rf["rival"],
            "lang": rf["lang"], "title": rf["title"], "url": url, "text": util::clip(&text, max_chars), "chars": text.chars().count(), "from": how}));
    }
    let last = ns.last().copied().unwrap_or(0);
    Ok(json!({"id": id, "count": refs.len(), "sources": out,
        "next": if want.is_empty() && last < refs.len() { json!({"from": last + 1}) } else { Value::Null },
        "note": "Texts in their own language, as read for the analysis (from: kept), read again now (read), or read through Jina Reader when the outlet turned the site away (reader); none means no text could be read, so say so rather than guess. Ask only for the numbers you need (refs), a few at a time: one answer holds about 9,000 characters in all. A text that was cut can be asked for again alone, with a larger max_chars."}))
}

/// A JSON value read into a type, or its default.
fn from_json<T: serde::de::DeserializeOwned + Default>(v: &Value) -> T {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

pub(crate) async fn add_translation(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AddTrB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if !app.allow(&format!("addtr:{}", s.sub), 40, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "forty translation parts an hour at most"));
    }
    let lang = lang_of(Some(&b.lang));
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if lang == story_lang(&r.data) {
        return Err(err(StatusCode::BAD_REQUEST, "samelang", "the story is already written in that language"));
    }
    if b.sig != r.sig {
        return Err(err(StatusCode::CONFLICT, "stale", "the story changed: get the texts again"));
    }
    let wanted: HashMap<String, String> = translate::collect(&r.data, &lang).into_iter().collect();
    let mut pairs = vec![];
    for it in b.items {
        let Some(orig) = wanted.get(&it.path) else { continue };
        let t = it.text.trim();
        // A translation is about as long as its text; anything far longer is not one.
        if t.is_empty() || t.chars().count() > orig.chars().count() * 4 + 200 {
            continue;
        }
        pairs.push((it.path, t.to_string()));
    }
    if wanted.is_empty() || pairs.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "partial", &format!("none of the {} texts came back translated", wanted.len())));
    }
    // A part is merged into the translation kept so far, if there is one.
    let existing = app.db.translation(&id, &lang).await.map_err(dbe)?.filter(|t| t.0 == r.sig);
    if existing.as_ref().is_some_and(|t| t.1 == "done") {
        return Err(err(StatusCode::CONFLICT, "exists", "a translation into that language is already there"));
    }
    let base = existing.as_ref().filter(|t| t.1 == "partial").and_then(|t| t.2.clone());
    let mut done: Vec<String> = base.as_ref().map(|d| from_json(&d["trDone"])).unwrap_or_default();
    for (p, _) in &pairs {
        if !done.contains(p) {
            done.push(p.clone());
        }
    }
    let mut v = translate::apply(base.as_ref().unwrap_or(&r.data), &pairs);
    v["lang"] = json!(lang);
    v["translatedBy"] = json!({"kind": "reader", "handle": util::handle(&s.sub), "model": util::clip(b.model.trim(), 80)});
    let complete = wanted.keys().all(|p| done.contains(p));
    let status = if complete { "done" } else { "partial" };
    if complete {
        if let Some(o) = v.as_object_mut() {
            o.remove("trDone");
        }
    } else {
        v["trDone"] = json!(done);
    }
    if !app.db.put_translation(&id, &lang, &r.sig, &v, status, crate::now()).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "exists", "a translation into that language is already there"));
    }
    let missing = wanted.len() - wanted.keys().filter(|p| done.contains(*p)).count();
    tracing::info!(story = %id, lang = %lang, "translation of {id} into {lang}: {} texts added by {}, {missing} still missing", pairs.len(), util::handle(&s.sub));
    Ok(Json(json!({"id": id, "lang": lang, "texts": pairs.len(), "status": status, "missing": missing, "of": wanted.len(),
        "next": if complete { Value::Null } else { json!("call translation_source again: it lists only the texts still missing") },
        "link": format!("{}/story/{}", app.cfg.public_url, id)})))
}

pub(crate) async fn comments(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let viewer = session_of(&app, &h).await.map(|s| s.sub);
    let list = app.db.comments(&id, viewer.as_deref()).await.map_err(dbe)?;
    Ok(Json(json!({"comments": list})))
}

#[derive(Deserialize)]
pub(crate) struct CommentB {
    body: String,
    #[serde(default)]
    lang: String,
}

pub(crate) async fn add_comment(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<CommentB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    let body = b.body.trim();
    if body.is_empty() || body.chars().count() > 2_000 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "comments are 1 to 2,000 characters"));
    }
    let now = crate::now();
    if app.db.recent_comment_count(&s.sub, now - 600).await.map_err(dbe)? >= 10 {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "ten comments per ten minutes at most"));
    }
    let st = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before commenting"));
    }
    let lang = lang_of(Some(&b.lang));
    let cid = app.db.add_comment(&id, &s.sub, body, &lang, now).await.map_err(dbe)?;
    Ok(Json(json!({"id": cid})))
}

async fn delete_comment(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let ok = app.db.delete_comment(id, &s.sub).await.map_err(dbe)?;
    if !ok {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such comment of yours"));
    }
    Ok(Json(json!({"deleted": true})))
}

#[derive(Deserialize)]
struct VoteB {
    v: i16,
}

async fn vote(State(app): St, h: HeaderMap, Path(id): Path<i64>, Json(b): Json<VoteB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    if !(-1..=1).contains(&b.v) {
        return Err(err(StatusCode::BAD_REQUEST, "vote", "v is 1, -1 or 0"));
    }
    match app.db.vote(id, &s.sub, b.v).await {
        Ok(Some((likes, dislikes))) => Ok(Json(json!({"likes": likes, "dislikes": dislikes, "vote": b.v}))),
        Ok(None) => Err(err(StatusCode::NOT_FOUND, "notfound", "no such comment")),
        Err(e) if e == "own comment" => Err(err(StatusCode::BAD_REQUEST, "own", "you cannot vote on your own comment")),
        Err(e) => Err(dbe(e)),
    }
}

// Readers' own analyses: research, sentiment, fact checks and the like, written
// with the reader's own AI model (MCP `add_analysis`, the page's assistant on
// their own key, or by hand) and published under their handle. The site runs no
// model for them, so any signed-in reader may add one, within limits.

/// "method" proposes a refinement of the site's one analysis method (rhetoric.rs);
/// editors adopt it by adding it to its story, and then it applies everywhere.
/// "evidence" and "challenge" are short notes on one block of the story (its
/// `anchor`); "edit" rewrites that block, as on a wiki: it replaces the block's text
/// once the story's author or an admin accepts it (theirs apply at once).
pub const ANALYSIS_KINDS: &[&str] = &["analysis", "research", "sentiment", "factcheck", "correction", "method", "evidence", "challenge", "edit"];

/// A block of a story a note or an edit is about: "happened.2", "caseFor.0",
/// "caseAgainst.1.rebuttal", "question", "dek", "record.3", "addition.17".
fn clean_anchor(a: &str) -> Option<String> {
    let a = a.trim();
    let ok = a.len() <= 60 && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
    ok.then(|| a.to_string())
}

/// The parts of a story a reader's work can improve ("" = the story as a whole).
pub const SECTIONS: &[&str] = &["sentiment", "language", "provenance", "temporal", "media", "triangulation", "debate", "facts"];

pub(crate) async fn analyses(State(app): St, h: HeaderMap, Path(id): Path<String>, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let viewer = session_of(&app, &h).await.map(|s| s.sub);
    let mut list = app.db.analyses(&id, viewer.as_deref()).await.map_err(dbe)?;
    // A kept translation into the reader's language, when there is one.
    if let Some(lang) = q.lang.as_ref().map(|l| lang_of(Some(l))) {
        for a in list.iter_mut() {
            if a["lang"].as_str().is_some_and(|l| !l.is_empty() && l != lang) {
                let aid = a["id"].as_i64().unwrap_or(0);
                a["translation"] = app.db.kv_get(&format!("tr:an:{aid}:{lang}")).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(Value::Null);
            }
        }
    }
    Ok(Json(json!({"analyses": list})))
}

#[derive(Deserialize)]
pub(crate) struct AnalysisB {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    section: String,
    title: String,
    body: String,
    #[serde(default)]
    links: Vec<Value>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    lang: String,
    /// The block of the story it is about (see clean_anchor), or "".
    #[serde(default)]
    anchor: String,
    /// Its gist in two or three short lines, as the reader's assistant distilled
    /// it: the margin shows this, and the full text opens on demand.
    #[serde(default)]
    distilled: String,
    /// One of the reader's own earlier analyses this one revises in place.
    #[serde(default)]
    replaces: Option<i64>,
}

/// Links as [{url, title}], public http(s) only, at most 20.
fn clean_links(links: &[Value]) -> Value {
    let out: Vec<Value> = links
        .iter()
        .filter_map(|l| {
            let (url, title) = match l {
                Value::String(u) => (u.trim().to_string(), String::new()),
                _ => (l["url"].as_str().unwrap_or("").trim().to_string(), l["title"].as_str().unwrap_or("").trim().to_string()),
            };
            let ok = reqwest::Url::parse(&url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
            ok.then(|| json!({"url": util::clip(&url, 600), "title": util::clip(&title, 200)}))
        })
        .take(20)
        .collect();
    json!(out)
}

/// Whether a text is a model's thinking or the chat around its answer rather than a
/// note: the site's own panel text ("It is open in the editor on the page"), or two of
/// the phrases a model uses while it plans or hands back ("we need to", "the user says",
/// "would you like me to"…).
pub(crate) fn working_notes(text: &str) -> bool {
    let t = text.to_lowercase();
    if t.contains("it is open in the editor on the page") || t.contains("rewrite draft by the site's model") {
        return true;
    }
    const MARKS: &[&str] = &["we need to ", "the user says", "the user wants", "the instruction says", "would you like me to", "do you want me to",
        "let's craft", "let’s craft", "let's start drafting", "thus we need", "i think we should", "but to be safe", "let me know if you"];
    MARKS.iter().filter(|m| t.contains(*m)).count() >= 2
}

/// The longest note a reader may add (characters), as long as a 20-minute article.
pub(crate) const NOTE_MAX: usize = 24_000;

pub(crate) async fn add_analysis(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AnalysisB>) -> R<Json<Value>> {
    // Without a sign-in, a note sent from the page comes from the visitors' shared
    // member; the reviewing agent still merges or declines it.
    let s = match session_of(&app, &h).await {
        Some(s) => s,
        None => crate::access::visitor_note_session(&app, &h).ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?,
    };
    let kind = b.kind.trim().to_ascii_lowercase();
    let kind = if kind.is_empty() { "analysis".to_string() } else { kind };
    if !ANALYSIS_KINDS.contains(&kind.as_str()) {
        return Err(err(StatusCode::BAD_REQUEST, "kind", "kind is analysis, research, sentiment, factcheck, correction, method, evidence, challenge or edit"));
    }
    let anchor = clean_anchor(&b.anchor).ok_or(err(StatusCode::BAD_REQUEST, "anchor", "anchor names one block, like happened.2"))?;
    if kind == "edit" && anchor.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "anchor", "an edit names the block it rewrites, like happened.2"));
    }
    let distilled = util::clip(&crate::rhetoric::plain(b.distilled.trim()), 600);
    let section = b.section.trim().to_ascii_lowercase();
    if !section.is_empty() && !SECTIONS.contains(&section.as_str()) {
        return Err(err(StatusCode::BAD_REQUEST, "section", "section is sentiment, language, provenance, temporal, media, triangulation, debate or facts"));
    }
    // Labels in the text are kept in the method's own terms (rhetoric.rs).
    let body = crate::rhetoric::normalize_spans(b.body.trim());
    let (title, body) = (b.title.trim(), body.trim());
    // A deep check, claim by claim with its tables and links, runs to about 15,000.
    if title.is_empty() || title.chars().count() > 200 || body.is_empty() || body.chars().count() > NOTE_MAX {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a title of 1 to 200 characters and a text of 1 to 24,000"));
    }
    if working_notes(body) || working_notes(title) {
        return Err(err(StatusCode::BAD_REQUEST, "working_notes", "this reads like a model's working notes or the chat around its answer (such as \"we need to…\" or \"Open in the editor\"); publish only the answer itself"));
    }
    let now = crate::now();
    // The shared members count per address, so one caller can't use up everyone's ten.
    if crate::access::shared(&s) {
        if !app.allow(&format!("note:{}:{}", s.sub, client_ip(&app, &h)), 10, 3_600) {
            return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "ten analyses an hour at most"));
        }
    } else if app.db.recent_analysis_count(&s.sub, now - 3_600).await.map_err(dbe)? >= 10 {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "ten analyses an hour at most"));
    }
    let st = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before adding to it"));
    }
    let lang = lang_of(Some(&b.lang));
    let model = util::clip(b.model.trim(), 80);
    let links = clean_links(&b.links);
    // A revision of the reader's own earlier note keeps its place and its id.
    if let Some(old) = b.replaces {
        let (story, by, okind, _, before) = app.db.analysis_meta(old).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
        // Everyone without a sign-in shares one subject, so none of them may revise.
        if story != id || by != s.sub || crate::access::shared(&s) {
            return Err(err(StatusCode::FORBIDDEN, "notyours", "you can revise only your own analyses of this story"));
        }
        app.db.revise_analysis(old, &kind, &section, title, body, &links, &model, &lang, &anchor, &distilled).await.map_err(dbe)?;
        app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: "revised", title, detail: &distilled, anchor: &anchor,
            removed: &util::clip(&before, 4000), added: &util::clip(body, 4000), analysis: Some(old), model: &model }).await;
        tracing::info!(story = %id, "analysis {old} ({okind}) revised by {}", util::handle(&s.sub));
        return Ok(Json(json!({"id": old, "revised": true, "link": format!("{}/story/{}#note-{old}", app.cfg.public_url, id)})));
    }
    let aid = app
        .db
        .add_note(&id, &s.sub, &kind, &section, title, body, &links, &model, &lang, now, &anchor, &distilled)
        .await
        .map_err(dbe)?;
    let removed = if kind == "edit" { util::clip(&block_text(&st.data, &anchor), 4000) } else { String::new() };
    app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: if kind == "edit" { "proposed" } else { "note" }, title, detail: &distilled,
        anchor: &anchor, removed: &removed, added: &util::clip(body, 4000), analysis: Some(aid), model: &model }).await;
    if !distilled.is_empty() {
        app.db.log_change(&db::LogEntry { story: &id, at: now, subject: "", kind: "distilled", title, detail: &distilled, anchor: if anchor.is_empty() { "margin" } else { &anchor },
            analysis: Some(aid), model: &model, ..Default::default() }).await;
    }
    tracing::info!(story = %id, kind = %kind, section = %section, model = %model, "analysis {aid} added to {id} by {} ({kind} {section}, model {model:?})", util::handle(&s.sub));
    // The story's own author, or an admin, adds to the story itself, not beside it.
    let author = app.db.story_author(&id).await.map_err(dbe)?.is_some_and(|by| by == s.sub);
    let admin = !author && app.db.is_admin(&s.sub).await.map_err(dbe)?;
    let own = author || admin;
    if own {
        app.db.incorporate(aid, Some(if author { "author" } else { &s.sub }), now).await.map_err(dbe)?;
        if kind == "edit" {
            app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: "edited", title, anchor: &anchor, removed: &removed,
                added: &util::clip(body, 4000), analysis: Some(aid), model: &model, ..Default::default() }).await;
        }
        if kind != "method" && kind != "edit" {
            crate::rhetoric::label_later(&app, aid);
        }
        tracing::info!(story = %id, "analysis {aid} is part of story {id}: written by its {}", if author { "author" } else { "admin" });
    }
    // The reviewing agent merges the note into the text (or keeps it beside the
    // article). An own note is in the story already: the agent works it into its block.
    if !(own && kind == "edit") {
        crate::review::review_later(&app, crate::review::Note { id: aid, own, by: s.sub.clone(), links: links.clone(), story: id.clone(), kind: kind.clone(), title: title.to_string(), body: body.to_string(), anchor: anchor.clone() });
    }
    Ok(Json(json!({"id": aid, "incorporated": own, "review": !own && app.llm.house_configured(), "link": format!("{}/story/{}#note-{aid}", app.cfg.public_url, id)})))
}

#[derive(Deserialize)]
pub(crate) struct ReopenB {
    /// The log entry (GET /api/stories/{id}/revisions) the debate reopens.
    log_id: i64,
    /// Why: what the entry got wrong or what changed since, in a few sentences.
    reason: String,
    /// New evidence: links the reason cites as [L1], [L2]…
    #[serde(default)]
    links: Vec<Value>,
    #[serde(default)]
    model: String,
}

/// Reopen a debate the agents closed: a challenge note on the block a log entry
/// changed (a merge, a decline, an edit), citing that entry and any new
/// evidence. Any signed-in reader or agent; five an hour, and the text passes
/// the inbound screen (inbound.rs) or is refused.
/// The reviewing agent then reads the challenge like any note.
pub(crate) async fn reopen_debate(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<ReopenB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if !app.allow(&format!("reopen:{}", s.sub), 5, 3_600) || !app.allow(&format!("reopen-ip:{}", client_ip(&app, &h)), 10, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "five reopened debates an hour at most"));
    }
    let reason = b.reason.trim();
    if reason.chars().count() < 40 || reason.chars().count() > 3_000 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a reason of 40 to 3,000 characters"));
    }
    let links = clean_links(&b.links);
    let link_text: String = links.as_array().into_iter().flatten().map(|l| format!("{} {} ", l["url"].as_str().unwrap_or(""), l["title"].as_str().unwrap_or(""))).collect();
    if let Some((rule, why)) = crate::inbound::screen(&format!("{reason}\n{link_text}\n{}", b.model)) {
        tracing::warn!(story = %id, "reopen_debate refused for {}: {rule} ({why})", util::handle(&s.sub));
        return Err(err(StatusCode::UNPROCESSABLE_ENTITY, "screen", &format!("refused by the inbound screen ({rule}): {why}")));
    }
    let st = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    if st.archived.is_some() {
        return Err(err(StatusCode::CONFLICT, "archived", "recover this story before adding to it"));
    }
    let log = app.db.story_log(Some(&id), 300).await.map_err(dbe)?;
    let entry = log.iter().find(|e| e["id"] == b.log_id).ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such log entry on this story"))?;
    let anchor = clean_anchor(entry["anchor"].as_str().unwrap_or("")).unwrap_or_default();
    let anchor = if anchor == "margin" { String::new() } else { anchor };
    let kind = entry["kind"].as_str().unwrap_or("");
    let when = entry["at"].as_i64().unwrap_or(0);
    let title = util::clip(&format!("Reopened: {}", entry["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(kind)), 200);
    let body = format!("{reason}\n\nThis reopens log entry #{} ({kind}, {}).", b.log_id, chrono_day(when));
    let model = util::clip(b.model.trim(), 80);
    let now = crate::now();
    let aid = app.db.add_note(&id, &s.sub, "challenge", "", &title, &body, &links, &model, "en", now, &anchor, "").await.map_err(dbe)?;
    app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: "reopened", title: &title, detail: &util::clip(reason, 600),
        anchor: &anchor, added: &util::clip(&body, 4000), analysis: Some(aid), model: &model, ..Default::default() }).await;
    tracing::info!(story = %id, "log entry {} reopened as challenge {aid} by {}", b.log_id, util::handle(&s.sub));
    crate::review::review_later(&app, crate::review::Note { id: aid, own: false, by: s.sub.clone(), links: links.clone(), story: id.clone(), kind: "challenge".into(), title: title.clone(), body, anchor: anchor.clone() });
    Ok(Json(json!({"id": aid, "reopens": b.log_id, "anchor": anchor, "review": app.llm.house_configured(), "link": format!("{}/story/{}#note-{aid}", app.cfg.public_url, id)})))
}

/// A Unix time as its UTC day, YYYY-MM-DD.
fn chrono_day(t: i64) -> String {
    let days = t.div_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Log an addition going into its story or out of it again.
async fn log_incorporation(app: &App, id: i64, by: &str, into: bool) {
    let Ok(Some((story, _, kind, anchor, body))) = app.db.analysis_meta(id).await else { return };
    let Ok(Some(st)) = app.db.story(&story).await else { return };
    let block = if anchor.is_empty() { String::new() } else { util::clip(&block_text(&st.data, &anchor), 4000) };
    let body = util::clip(&body, 4000);
    let (kind, removed, added) = match (kind == "edit", into) {
        (true, true) => ("edited", block, body),
        (true, false) => ("reverted", body, block),
        (false, true) => ("incorporated", String::new(), body),
        (false, false) => ("unincorporated", body, String::new()),
    };
    app.db.log_change(&db::LogEntry { story: &story, at: crate::now(), subject: by, kind, anchor: &anchor, removed: &removed, added: &added, analysis: Some(id), ..Default::default() }).await;
}

async fn incorporate(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    log_incorporation(&app, id, &s.sub, true).await;
    let story = app.db.incorporate(id, Some(&s.sub), crate::now()).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    if app.db.analysis_meta(id).await.ok().flatten().is_some_and(|m| m.2 != "edit") {
        crate::rhetoric::label_later(&app, id);
    }
    tracing::info!(story = %story, "analysis {id} made part of story {story} by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"incorporated": true, "story": story})))
}

async fn unincorporate(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    log_incorporation(&app, id, &s.sub, false).await;
    let story = app.db.incorporate(id, None, crate::now()).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    tracing::info!(story = %story, "analysis {id} taken out of story {story} by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"incorporated": false, "story": story})))
}

/// A story's revision history: each change, oldest first, with what it removed
/// and added, and the story's first version.
pub(crate) async fn revisions(State(app): St, Path(id): Path<String>) -> R<Json<Value>> {
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let log = app.db.story_log(Some(&id), 300).await.map_err(dbe)?;
    let sources = r.data["refs"].as_array().map_or(0, Vec::len);
    Ok(Json(json!({"story": id, "title": r.data["title"], "created": r.created, "sources": sources, "changes": log})))
}

#[derive(Deserialize)]
pub(crate) struct LogQ {
    #[serde(default)]
    pub(crate) limit: Option<i64>,
}

/// The newsroom's agents and what each is doing (newsroom.rs).
pub(crate) async fn agents_status(State(app): St) -> Json<Value> {
    Json(crate::newsroom::status(&app))
}

/// The latest changes on the whole site: what readers added, what their
/// assistants distilled and where it went, what editors accepted or reverted.
pub(crate) async fn agent_log(State(app): St, Query(q): Query<LogQ>) -> R<Json<Value>> {
    Ok(Json(json!({"changes": app.db.story_log(None, q.limit.unwrap_or(100)).await.map_err(dbe)?})))
}

// ── fetching today's news for one section (admins) ────────────────────────────

/// Build up to three of today's stories for a section that is empty or stale.
/// Follow it with GET /api/jobs/{job}; its step is "search", "picking" or
/// "{i}/{n} {phase}".
async fn fetch_topic(State(app): St, h: HeaderMap, Path(topic): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !TOPICS.contains(&topic.as_str()) {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such section"));
    }
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to build with"));
    }
    if !app.allow(&format!("topicfetch:{topic}"), 1, 300) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this section is already being fetched"));
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("topic{topic}{now}"))[..16]);
    app.db.job_start(&job, "topic", Some(&s.sub), now).await.map_err(dbe)?;
    tracing::info!("section {topic}: today's news fetched for admin {}", util::handle(&s.sub));
    let (a, jid) = (app.clone(), job.clone());
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let step = move |st: &str| {
            let (db, j, st) = (db.clone(), j2.clone(), st.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &st, crate::now()).await;
            });
        };
        let r = crate::edition::fetch_topic(&a, &topic, 3, &step).await;
        let _ = match r {
            Ok(ids) => a.db.job_end(&jid, ids.last().map(String::as_str), None, crate::now()).await,
            Err(e) => a.db.job_end(&jid, None, Some(&e), crate::now()).await,
        };
    });
    Ok(Json(json!({"job": job})))
}

// ── refreshing a story's sources (admins) ─────────────────────────────────────

/// Search again for a story that came out thin (one source, none from rival
/// countries), and rebuild its analysis from the same seed, on the site's key.
/// The new build replaces the old only if it has more sources or more from
/// rival countries; the old one is kept (kv `story_prev:{id}`) to go back to.
/// Follow it with GET /api/jobs/{job}.
async fn refresh_sources(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to rebuild with"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let now = crate::now();
    if !app.allow(&format!("refresh:{id}"), 1, 300) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this story is already being refreshed"));
    }
    let job = format!("j-{}", &util::hash(&format!("refresh{}{}", id, now))[..16]);
    app.db.job_start(&job, "refresh", Some(&s.sub), now).await.map_err(dbe)?;
    let (a, jid, sub) = (app.clone(), job.clone(), s.sub.clone());
    tokio::spawn(async move {
        let d = &r.data;
        let count = |v: &Value| (v["refs"].as_array().map(Vec::len).unwrap_or(0), v["refs"].as_array().map(|x| x.iter().filter(|r| r["rival"] == true).count()).unwrap_or(0));
        let (n0, rv0) = count(d);
        let title = d["seed"]["title"].as_str().filter(|t| !t.is_empty()).or(d["title"].as_str()).unwrap_or("").to_string();
        let seed = Seed {
            title: title.clone(),
            url: d["seed"]["url"].as_str().filter(|u| !u.is_empty()).map(str::to_string),
            query: String::new(),
            topic: r.topic.clone(),
            trend: r.trend.clone(),
            context: d["dek"].as_str().unwrap_or("").to_string(),
            lang: story_lang(d),
        };
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        tracing::info!(story = %id, "refreshing the sources of {id} for admin {} ({n0} sources, {rv0} from rival countries)", util::handle(&sub));
        let row = crate::builds::new_row(&jid, "refresh", Some(&sub), &seed, json!({"story": id, "by": util::handle(&sub)}));
        let r = crate::polite::why(format!("job {jid} · refresh \"{}\"", util::clip(&title, 60)), crate::builds::run(&a, &row, &Payer::House, &progress)).await;
        let _ = match r {
            Ok(crate::builds::Ended::Story(id)) => a.db.job_end(&jid, Some(&id), None, crate::now()).await,
            Ok(crate::builds::Ended::Kept(id, msg)) => a.db.job_end(&jid, Some(&id), Some(&msg), crate::now()).await,
            Err(e) => {
                tracing::error!(story = %id, "refresh of {id} failed: {e}");
                a.db.job_end(&jid, None, Some(&e.to_string()), crate::now()).await
            }
        };
    });
    Ok(Json(json!({"job": job})))
}

/// How each country's search went in the story's last build, for admins.
async fn story_countries(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    let Some(b) = app.db.story_build(&id).await.map_err(dbe)? else {
        return Ok(Json(json!({"build": null, "countries": [], "failed": []})));
    };
    let countries = crate::builds::countries(&b);
    let failed: Vec<&Value> = countries.iter().filter(|c| c["status"] == "failed").map(|c| &c["country"]).collect();
    Ok(Json(json!({"build": b.id, "at": b.updated, "countries": countries, "failed": failed})))
}

/// Search again only the countries whose search failed, from the story's last
/// build: nothing else is searched or read again, and the models are asked again
/// only if those countries gave new coverage (then saved like a refresh).
async fn retry_countries(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let last = app.db.story_build(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "nobuild", "this story has no build record to go on from: refresh its sources instead"))?;
    let failed: Vec<Value> = crate::builds::countries(&last).into_iter().filter(|c| c["status"] == "failed").collect();
    if failed.is_empty() {
        return Err(err(StatusCode::CONFLICT, "nofailed", "no country's search failed for this story"));
    }
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to rebuild with"));
    }
    if !app.allow(&format!("refresh:{id}"), 1, 120) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "this story is already being refreshed"));
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("retry{}{}", id, now))[..16]);
    app.db.job_start(&job, "refresh", Some(&s.sub), now).await.map_err(dbe)?;
    let row = crate::builds::retry_row(&job, &last, &id, &util::handle(&s.sub), &s.sub);
    let (a, jid) = (app.clone(), job.clone());
    let names: Vec<String> = failed.iter().filter_map(|c| c["country"].as_str().map(str::to_string)).collect();
    tracing::info!(story = %id, "retrying the countries {} of {id} for admin {}", names.join(", "), util::handle(&s.sub));
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let label = format!("job {jid} · retry {} for \"{}\"", names.join(", "), util::clip(&row.title, 60));
        let r = crate::polite::why(label, crate::builds::run(&a, &row, &Payer::House, &progress)).await;
        let _ = match r {
            Ok(crate::builds::Ended::Story(id)) => a.db.job_end(&jid, Some(&id), None, crate::now()).await,
            Ok(crate::builds::Ended::Kept(id, msg)) => a.db.job_end(&jid, Some(&id), Some(&msg), crate::now()).await,
            Err(e) => a.db.job_end(&jid, None, Some(&e.to_string()), crate::now()).await,
        };
    });
    Ok(Json(json!({"job": job, "countries": failed})))
}

/// Go back to the story as it was before the last refresh.
async fn refresh_undo(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let (prev, _) = app.db.kv_get(&format!("story_prev:{id}")).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no earlier version"))?;
    let t = prev["title"].as_str().unwrap_or("").to_string();
    let topic = prev["topic"].as_str().unwrap_or("world").to_string();
    app.db.replace_story_data(&id, &t, &topic, &prev).await.map_err(dbe)?;
    app.db.kv_del(&format!("story_prev:{id}")).await.map_err(dbe)?;
    tracing::info!(story = %id, "refresh of {id} undone by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"undone": true})))
}

// ── rewriting a page that grew complex (synth.rs) ─────────────────────────────

async fn rewrite_draft(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    let d = app.db.kv_get(&format!("rewrite_draft:{id}")).await.map_err(dbe)?.map(|(v, _)| v).unwrap_or(json!({"status": "none"}));
    Ok(Json(d))
}

/// Ask the site's model for a draft rewrite; the admin edits it, then publishes.
async fn rewrite_start(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if !app.llm.house_configured() {
        return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model: write the rewrite yourself"));
    }
    app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let key = format!("rewrite_draft:{id}");
    if let Some((d, at)) = app.db.kv_get(&key).await.map_err(dbe)?
        && d["status"] == "pending"
        && crate::now() - at < 600
    {
        return Ok(Json(d));
    }
    let d = json!({"status": "pending", "by": s.sub, "at": crate::now()});
    app.db.kv_set(&key, &d, crate::now()).await.map_err(dbe)?;
    crate::synth::draft_later(&app, id.clone(), s.sub.clone());
    tracing::info!(story = %id, "rewrite of {id} asked by admin {}", util::handle(&s.sub));
    Ok(Json(d))
}

#[derive(Deserialize)]
pub(crate) struct RewriteB {
    #[serde(default)]
    title: String,
    #[serde(default)]
    dek: String,
    body: String,
    #[serde(default)]
    model: String,
}

/// Publish a rewrite (the model's draft as edited, or the admin's own text).
/// It merges every addition made part of the story so far.
pub(crate) async fn rewrite_publish(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<RewriteB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let body = crate::rhetoric::normalize_spans(b.body.trim());
    if body.chars().count() < 40 || body.chars().count() > 60_000 || crate::synth::read_minutes(&body) > 20 || b.title.chars().count() > 200 || b.dek.chars().count() > 400 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a text of 40 characters to a 20-minute read (about 4,000 words)"));
    }
    let now = crate::now();
    let key = format!("rewrite:{id}");
    let prev = app.db.kv_get(&key).await.map_err(dbe)?.map(|(v, _)| v);
    let v = prev.as_ref().and_then(|p| p["v"].as_i64()).unwrap_or(0) + 1;
    let merged: Vec<i64> = app.db.story_additions(&id).await.map_err(dbe)?.iter().filter_map(|a| a["id"].as_i64()).collect();
    let rw = json!({
        "v": v, "title": b.title.trim(), "dek": b.dek.trim(), "body": body, "lang": story_lang(&r.data),
        "model": util::clip(b.model.trim(), 80), "by": util::handle(&s.sub), "at": now, "merged": merged,
    });
    let prev_text = prev.as_ref().and_then(|p| p["body"].as_str()).unwrap_or("").to_string();
    if let Some(p) = prev {
        app.db.kv_set(&format!("rewrite_prev:{id}"), &p, now).await.map_err(dbe)?;
    }
    app.db.kv_set(&key, &rw, now).await.map_err(dbe)?;
    let _ = app.db.kv_del(&format!("rewrite_draft:{id}")).await;
    app.db.log_change(&db::LogEntry { story: &id, at: now, subject: &s.sub, kind: "rewritten", title: b.title.trim(), detail: &format!("version {v}, merges {} additions", merged.len()),
        removed: &util::clip(&prev_text, 4000), added: &util::clip(&body, 4000), model: &util::clip(b.model.trim(), 80), ..Default::default() }).await;
    tracing::info!(story = %id, "story {id} rewritten by admin {} (version {v}, merges {} additions)", util::handle(&s.sub), merged.len());
    Ok(Json(rw))
}

#[derive(Deserialize)]
pub(crate) struct LikelyB {
    items: Value,
    #[serde(default)]
    model: String,
    /// The language it is written in: the one the reader chose at the top.
    #[serde(default)]
    lang: String,
}

/// A story's high-likelihood summary in one language, while it is kept
/// (LIKELY_KEEP_DAYS). Summaries made before there was one per language sit
/// under `likely:{id}` and count for the language they were written in.
async fn likely_in(app: &App, id: &str, lang: &str) -> R<Option<Value>> {
    let fresh = |at: i64| crate::now() - at < app.cfg.likely_keep_days.max(1) * 86_400;
    if let Some((v, at)) = app.db.kv_get(&format!("likely:{id}:{lang}")).await.map_err(dbe)? {
        return Ok(fresh(at).then_some(v));
    }
    Ok(app.db.kv_get(&format!("likely:{id}")).await.map_err(dbe)?
        .filter(|(v, at)| fresh(*at) && v["lang"].as_str().unwrap_or("en") == lang)
        .map(|(v, _)| v))
}

/// Keep a high-likelihood summary a reader made with their own model, one per
/// language: the first one by any member, a new one (refresh) by an admin only;
/// once it is past LIKELY_KEEP_DAYS any member may make it again.
async fn likely_save(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<LikelyB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let lang = if b.lang.is_empty() { story_lang(&r.data) } else { lang_of(Some(&b.lang)) };
    let key = format!("likely:{id}:{lang}");
    if likely_in(&app, &id, &lang).await?.is_some() && !app.db.is_admin(&s.sub).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "hlexists", "this story already has a summary; an admin can refresh it"));
    }
    let n_refs = r.data["refs"].as_array().map_or(0, Vec::len);
    // Stories built before weights were kept get them from the same rules.
    let mut weighed = r.data.clone();
    crate::rhetoric::enforce_weights(&mut weighed, r.data["refs"].as_array().map_or(&[][..], Vec::as_slice));
    let high = crate::rhetoric::high_refs(&weighed);
    if high.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "nohigh", "no point of this story has high-likelihood evidence"));
    }
    let mut v = crate::rhetoric::clean_likely(&b.items, &high, n_refs)
        .ok_or(err(StatusCode::BAD_REQUEST, "nohigh", "no line cited a source of a high-likelihood point"))?;
    let now = crate::now();
    v["lang"] = json!(lang);
    v["by"] = json!(util::handle(&s.sub));
    v["model"] = json!(util::clip(b.model.trim(), 80));
    v["at"] = json!(now);
    app.db.kv_set(&key, &v, now).await.map_err(dbe)?;
    // The summary from before there was one per language is replaced by this one.
    if app.db.kv_get(&format!("likely:{id}")).await.map_err(dbe)?.is_some_and(|(o, _)| o["lang"].as_str().unwrap_or("en") == lang) {
        app.db.kv_del(&format!("likely:{id}")).await.map_err(dbe)?;
    }
    tracing::info!(story = %id, "high-likelihood summary of {id} in {lang} kept from {} ({})", util::handle(&s.sub), util::clip(b.model.trim(), 80));
    Ok(Json(v))
}

/// Remove a story's high-likelihood summaries, in every language (admin).
async fn likely_drop(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    app.db.kv_del(&format!("likely:{id}")).await.map_err(dbe)?;
    for (l, _) in LANGS {
        app.db.kv_del(&format!("likely:{id}:{l}")).await.map_err(dbe)?;
    }
    Ok(Json(json!({"removed": true})))
}

/// Go back to the previous rewrite, or to the page as built.
async fn rewrite_undo(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let now = crate::now();
    match app.db.kv_get(&format!("rewrite_prev:{id}")).await.map_err(dbe)? {
        Some((p, _)) => {
            app.db.kv_set(&format!("rewrite:{id}"), &p, now).await.map_err(dbe)?;
            app.db.kv_del(&format!("rewrite_prev:{id}")).await.map_err(dbe)?;
        }
        None => app.db.kv_del(&format!("rewrite:{id}")).await.map_err(dbe)?,
    }
    tracing::info!(story = %id, "rewrite of {id} undone by admin {}", util::handle(&s.sub));
    Ok(Json(json!({"undone": true})))
}

#[derive(Deserialize)]
pub(crate) struct TextTrB {
    lang: String,
    /// A reader's own translation; without it the site's model translates.
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    dek: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    model: String,
}

/// Translate a text into `lang` once and keep it for every reader: a reader's
/// own translation when given, else the site's model's.
async fn keep_translation(app: &App, h: &HeaderMap, key: &str, src: (&str, &str, &str), from: &str, b: &TextTrB) -> R<Json<Value>> {
    let lang = lang_of(Some(&b.lang));
    if lang == from {
        return Err(err(StatusCode::BAD_REQUEST, "same", "it is already written in that language"));
    }
    if let Some((t, _)) = app.db.kv_get(key).await.map_err(dbe)? {
        return Ok(Json(t));
    }
    let now = crate::now();
    let t = match &b.body {
        Some(body) => {
            let s = session_of(app, h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
            let (a, n) = (src.2.chars().count() as f64, body.chars().count() as f64);
            if n < a * 0.3 || n > a * 3.0 + 200.0 {
                return Err(err(StatusCode::BAD_REQUEST, "length", "a translation is about as long as its text"));
            }
            json!({"lang": lang, "title": util::clip(b.title.as_deref().unwrap_or("").trim(), 200), "dek": util::clip(b.dek.as_deref().unwrap_or("").trim(), 400),
                "body": crate::rhetoric::normalize_spans(body.trim()), "by": {"kind": "reader", "handle": util::handle(&s.sub), "model": util::clip(b.model.trim(), 80)}, "at": now})
        }
        None => {
            if !app.llm.house_configured() {
                return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "translation is switched off"));
            }
            if !app.allow(&format!("trtext:{}", client_ip(app, h)), 30, 3_600) {
                return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many translation requests, try later"));
            }
            let mut v = crate::synth::translate_md(app, src.0, src.1, src.2, &lang).await.map_err(|e| err(StatusCode::BAD_GATEWAY, "failed", &e))?;
            v["lang"] = json!(lang);
            v["by"] = json!({"kind": "site", "model": app.llm.route(&app.cfg.model_translate)});
            v["at"] = json!(now);
            v
        }
    };
    if !app.db.kv_add(key, &t, now).await.map_err(dbe)? {
        // Someone published one meanwhile: theirs is kept.
        return Ok(Json(app.db.kv_get(key).await.map_err(dbe)?.map(|(t, _)| t).unwrap_or(t)));
    }
    tracing::info!("translation kept: {key}");
    Ok(Json(t))
}

pub(crate) async fn translate_rewrite(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<TextTrB>) -> R<Json<Value>> {
    let rw = app.db.kv_get(&format!("rewrite:{id}")).await.map_err(dbe)?.map(|(v, _)| v).ok_or(err(StatusCode::NOT_FOUND, "notfound", "this story has no rewrite"))?;
    let key = format!("tr:rw:{id}:{}:{}", rw["v"].as_i64().unwrap_or(1), lang_of(Some(&b.lang)));
    let s = |k: &str| rw[k].as_str().unwrap_or("").to_string();
    keep_translation(&app, &h, &key, (&s("title"), &s("dek"), &s("body")), &s("lang"), &b).await
}

pub(crate) async fn translate_analysis(State(app): St, h: HeaderMap, Path(id): Path<i64>, Json(b): Json<TextTrB>) -> R<Json<Value>> {
    let (_, title, body, from) = app.db.analysis_text(id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such analysis"))?;
    let key = format!("tr:an:{id}:{}", lang_of(Some(&b.lang)));
    keep_translation(&app, &h, &key, (&title, "", &body), &from, &b).await
}

/// The analysis method every analysis on the site follows, with the refinements
/// editors adopted: for readers' own models and tools.
pub(crate) async fn method(State(app): St) -> R<Json<Value>> {
    let refinements = app.db.method_refinements().await.map_err(dbe)?;
    Ok(Json(crate::rhetoric::method_json(&refinements)))
}

async fn delete_analysis(State(app): St, h: HeaderMap, Path(id): Path<i64>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    let meta = app.db.analysis_meta(id).await.map_err(dbe)?;
    if !app.db.delete_analysis(id, &s.sub).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such analysis of yours"));
    }
    if let Some((story, _, _, anchor, body)) = meta {
        app.db.log_change(&db::LogEntry { story: &story, at: crate::now(), subject: &s.sub, kind: "deleted", anchor: &anchor, removed: &util::clip(&body, 4000), ..Default::default() }).await;
    }
    Ok(Json(json!({"deleted": true})))
}

#[derive(Deserialize)]
pub(crate) struct AskB {
    question: String,
    #[serde(default)]
    lang: String,
    /// Answer in the background: the reply is `{"job"}`, followed with GET
    /// /api/jobs/{job}, whose `ask` holds the answer or the error once it is done.
    /// The site's page asks this way, since an answer can take longer than the
    /// proxy in front of the site waits for one reply (Cloudflare: 100 seconds).
    #[serde(default)]
    background: bool,
}

pub(crate) async fn ask(State(app): St, h: HeaderMap, Path(id): Path<String>, Json(b): Json<AskB>) -> R<Json<Value>> {
    let (s, _) = member(&app, &h).await?;
    if b.question.trim().len() < 3 || b.question.chars().count() > 600 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "ask in 3 to 600 characters"));
    }
    // The agents without a sign-in share one count, for their free questions (pay_for).
    if s.sub != crate::access::OPEN && !app.allow(&format!("ask:{}", s.sub), 20, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many questions, wait a few minutes"));
    }
    let r = app.db.story(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such story"))?;
    let lang = lang_of(Some(&b.lang));
    let lang_name = translate::lang_name(&lang).unwrap_or("English").to_string();
    let (pay, from) = pay_for(&app, &s, &h, "ask", app.cfg.allowance_ask).await?;
    if !b.background {
        let res = pipeline::ask(&app, &r.data, &b.question, &lang_name, &pay, &|_| {}).await;
        return match res {
            Ok(v) => Ok(Json(json!({"answer": v, "paidBy": from.label()}))),
            Err(e) => Err(ask_failed(&app, &s.sub, &from, e).await),
        };
    }
    let now = crate::now();
    let job = format!("j-{}", &util::hash(&format!("ask{}{}{}{}", s.sub, id, b.question, now))[..16]);
    app.db.job_start(&job, "ask", Some(&s.sub), now).await.map_err(dbe)?;
    let (a, jid, sub, question) = (app.clone(), job.clone(), s.sub.clone(), b.question.clone());
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = jid.clone();
        let step = move |st: &str| {
            let (db, j, st) = (db.clone(), j2.clone(), st.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &st, crate::now()).await;
            });
        };
        let res = pipeline::ask(&a, &r.data, &question, &lang_name, &pay, &step).await;
        let key = format!("ask:{jid}");
        match res {
            Ok(v) => {
                let _ = a.db.kv_set(&key, &json!({"answer": v, "paidBy": from.label()}), crate::now()).await;
                let _ = a.db.job_end(&jid, None, None, crate::now()).await;
            }
            Err(e) => {
                let ApiError(st, body) = ask_failed(&a, &sub, &from, e).await;
                let msg = body["message"].as_str().unwrap_or("failed").to_string();
                let _ = a.db.kv_set(&key, &json!({"status": st.as_u16(), "error": body}), crate::now()).await;
                let _ = a.db.job_end(&jid, None, Some(&msg), crate::now()).await;
            }
        }
    });
    Ok(Json(json!({"job": job})))
}

/// A question that could not be answered: the allowance it used is given back,
/// and the error says why in a way the page can show.
async fn ask_failed(app: &App, sub: &str, from: &From, e: BuildErr) -> ApiError {
    from.give_back(app, sub, "ask", crate::now()).await;
    if from.house() {
        if matches!(e, BuildErr::Llm(LlmErr::Funds)) {
            return err(StatusCode::SERVICE_UNAVAILABLE, "house", "the included allowance is paused right now; try again later");
        }
        if matches!(e, BuildErr::Llm(LlmErr::Denied)) {
            return err(StatusCode::SERVICE_UNAVAILABLE, "housekey", "the site's model key was refused; the server log says why");
        }
    }
    build_err(app, e)
}

async fn recover(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let _ = member(&app, &h).await?;
    let until = crate::now() + app.cfg.retention_days * 86_400;
    if !app.db.recover(&id, until).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no such story (it may be deleted already)"));
    }
    Ok(Json(json!({"keptUntil": until})))
}

pub(crate) async fn feeds(State(app): St) -> R<Json<Value>> {
    let mut out = vec![];
    for f in app.cfg.feeds.iter().take(12) {
        match crate::feeds::fetch(&app, f).await {
            Ok(mut v) => {
                crate::feeds::mark(&app, &mut v).await;
                out.push(v);
            }
            Err(e) => out.push(json!({"url": f, "error": e})),
        }
    }
    Ok(Json(json!({"mode": app.cfg.feed_mode, "feeds": out})))
}

#[derive(Deserialize)]
pub(crate) struct FeedQ {
    url: String,
}

pub(crate) async fn feed(State(app): St, h: HeaderMap, Query(q): Query<FeedQ>) -> R<Json<Value>> {
    if crate::feeds::normalise(&q.url).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "feedurl", "give the address of a public RSS or Atom feed, or of a news site"));
    }
    if !app.allow(&format!("feed:{}", client_ip(&app, &h)), 60, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many feeds read, wait a few minutes"));
    }
    let mut v = crate::feeds::fetch(&app, &q.url)
        .await
        .map_err(|e| err(StatusCode::BAD_GATEWAY, "feed", &format!("could not read that feed: {e}")))?;
    crate::feeds::mark(&app, &mut v).await;
    Ok(Json(v))
}

pub(crate) async fn trends(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let lang = lang_of(q.lang.as_ref());
    let Some((v, updated)) = app.db.kv_get("trends").await.map_err(dbe)? else {
        return Ok(Json(json!({"trends": [], "updated": null})));
    };
    let mut out = v.clone();
    out["updated"] = json!(updated);
    if lang != "en" && app.llm.house_configured() {
        let key = format!("trends:{lang}");
        let sig = util::sig(&v);
        match app.db.kv_get(&key).await.map_err(dbe)? {
            Some((t, _)) if t["sig"] == sig.as_str() && t["status"] == "done" => {
                out["trends"] = t["trends"].clone();
            }
            Some((t, at)) if t["sig"] == sig.as_str() && crate::now() - at < 900 => {}
            _ => {
                let _ = app.db.kv_set(&key, &json!({"sig": sig, "status": "pending"}), crate::now()).await;
                let a = app.clone();
                tokio::spawn(async move {
                    let Some(name) = translate::lang_name(&lang) else { return };
                    let list = v["trends"].as_array().cloned().unwrap_or_default();
                    let texts: Vec<String> = list
                        .iter()
                        .flat_map(|t| [t["name"].as_str().unwrap_or("").to_string(), t["summary"].as_str().unwrap_or(" ").to_string()])
                        .collect();
                    if let Ok(tr) = translate::strings(&a, &texts, name).await {
                        let trs: Vec<Value> = list
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                let mut t = t.clone();
                                t["name"] = json!(tr[2 * i]);
                                t["summary"] = json!(tr[2 * i + 1]);
                                t
                            })
                            .collect();
                        let _ = a.db.kv_set(&key, &json!({"sig": sig, "status": "done", "trends": trs}), crate::now()).await;
                    }
                });
            }
        }
    }
    Ok(Json(out))
}

async fn archive(State(app): St, Query(q): Query<LangQ>) -> R<Json<Value>> {
    let rows = app.db.archived(60).await.map_err(dbe)?;
    let lang = lang_of(q.lang.as_ref());
    let mut list = summaries(&app, &rows, &lang).await?;
    for (s, r) in list.iter_mut().zip(&rows) {
        s["deletesAt"] = json!(r.archived.unwrap_or(0) + app.cfg.archive_grace_days * 86_400);
    }
    Ok(Json(json!({"stories": list})))
}

pub(crate) async fn job(State(app): St, Path(id): Path<String>) -> R<Json<Value>> {
    let mut j = app.db.job(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such job"))?;
    // A question asked in the background: its answer, or why it has none.
    if j["status"] != "running"
        && let Some((v, _)) = app.db.kv_get(&format!("ask:{id}")).await.map_err(dbe)?
    {
        j["ask"] = v;
    }
    // A story build: its stages, what it is doing, and whether it was cut off.
    if let Some(b) = app.db.build(&id).await.map_err(dbe)? {
        let v = crate::builds::view(&b);
        if v["status"] == "stopped" && j["status"] == "running" {
            j["status"] = json!("stopped");
            j["error"] = json!("stopped: the server running it went away; resume it");
        }
        j["build"] = v;
    }
    Ok(Json(j))
}

/// Builds not finished: the reader's own, or every one for an admin.
async fn open_builds(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let list = match admin_of(&app, &h).await {
        Ok(_) => app.db.open_builds(None, 30).await.map_err(dbe)?,
        Err(_) => {
            let (s, _) = member(&app, &h).await?;
            app.db.open_builds(Some(&s.sub), 10).await.map_err(dbe)?
        }
    };
    let views: Vec<Value> = list.iter().map(crate::builds::view).filter(|v| v["status"] != "running").collect();
    let running: Vec<Value> = list.iter().map(crate::builds::view).filter(|v| v["status"] == "running").collect();
    Ok(Json(json!({"open": views, "running": running})))
}

/// Resume a build that failed or was cut off, from its first unfinished stage.
/// A reader resumes their own (paid as when they started it); an admin any.
async fn resume_build(State(app): St, h: HeaderMap, Path(id): Path<String>) -> R<Json<Value>> {
    let admin = admin_of(&app, &h).await.ok();
    let s = match &admin {
        Some(s) => s.clone(),
        None => member(&app, &h).await?.0,
    };
    let b = app.db.build(&id).await.map_err(dbe)?.ok_or(err(StatusCode::NOT_FOUND, "notfound", "no such build"))?;
    let mine = b.subject.as_deref() == Some(s.sub.as_str());
    if !mine && admin.is_none() {
        return Err(err(StatusCode::FORBIDDEN, "forbidden", "not your build"));
    }
    let v = crate::builds::view(&b);
    if v["resumable"] != true {
        return Err(err(StatusCode::CONFLICT, "busy", "this build is still running, or it is done"));
    }
    if !app.allow(&format!("resume:{id}"), 1, 30) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "it was just resumed"));
    }
    // A reader's own story is paid as before; the site's builds by the house key.
    let (pay, from) = if b.kind == "discuss" && mine && admin.is_none() {
        pay_for(&app, &s, &h, "discuss", app.cfg.allowance_discuss).await?
    } else {
        if !app.llm.house_configured() {
            return Err(err(StatusCode::SERVICE_UNAVAILABLE, "nohouse", "the site has no model to build with"));
        }
        (Payer::House, From::Credit)
    };
    let now = crate::now();
    app.db.job_restart(&id, now).await.map_err(dbe)?;
    tracing::info!("build {id} ({}) resumed by {} after stage '{}'", b.kind, util::handle(&s.sub), b.stage);
    let a = app.clone();
    let sub = s.sub.clone();
    tokio::spawn(async move {
        let db = a.db.clone();
        let j2 = b.id.clone();
        let progress = move |step: &str| {
            let (db, j, step) = (db.clone(), j2.clone(), step.to_string());
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let label = format!("job {} · resume {} \"{}\"", b.id, b.kind, util::clip(&b.title, 60));
        let r = crate::polite::why(label, crate::builds::run(&a, &b, &pay, &progress)).await;
        if b.kind == "discuss" {
            end_build_job(&a, &b.id, &sub, &from, now, r).await;
        } else {
            let _ = match r {
                Ok(crate::builds::Ended::Story(id)) => a.db.job_end(&b.id, Some(&id), None, crate::now()).await,
                Ok(crate::builds::Ended::Kept(id, msg)) => a.db.job_end(&b.id, Some(&id), Some(&msg), crate::now()).await,
                Err(e) => a.db.job_end(&b.id, None, Some(&e.to_string()), crate::now()).await,
            };
        }
    });
    Ok(Json(json!({"job": id})))
}

/// The models the site's calls go to: the one an admin chose for everything, or
/// those configured (MODEL_ANALYSIS, MODEL_FAST, MODEL_TRANSLATE).
fn models_shown(app: &App) -> Value {
    let site = app.llm.site_model();
    let c = &app.cfg;
    if site.is_empty() {
        json!({"analysis": c.model_analysis, "plan": c.model_fast, "translate": c.model_translate, "site": null, "follow": false})
    } else {
        // A site model the gateway refused as unusable: calls go to the configured
        // models meanwhile, and the admin is told why.
        if let Some(bad) = app.llm.site_refused() {
            return json!({"analysis": c.model_analysis, "plan": c.model_fast, "translate": c.model_translate, "site": site,
                          "follow": app.llm.follows(), "refused": bad,
                          "configured": {"analysis": c.model_analysis, "plan": c.model_fast, "translate": c.model_translate}});
        }
        json!({"analysis": site, "plan": site, "translate": site, "site": site, "follow": app.llm.follows(),
               "configured": {"analysis": c.model_analysis, "plan": c.model_fast, "translate": c.model_translate}})
    }
}

#[derive(Deserialize)]
struct ModelB {
    model: String,
    /// Keep the site on whatever model the admin picks in the Research assistant.
    #[serde(default)]
    follow: bool,
}

/// Admins: send every model call of the site (analysis, plan, translation,
/// rewrites) to one model, such as the one chosen in the Research assistant.
/// It goes through the site's own gateway (LLM_URL) and house key; every
/// server follows within a minute.
async fn admin_model(State(app): St, h: HeaderMap, Json(b): Json<ModelB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let m = b.model.trim();
    if m.is_empty() || m.len() > 120 || !m.chars().all(|c| c.is_ascii_alphanumeric() || "/._:-@".contains(c)) {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a model name such as openrouter/free or provider/model-name"));
    }
    app.db.kv_set("site_model", &json!({"model": m, "follow": b.follow, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    app.llm.set_site_model(m);
    app.llm.set_follow(b.follow);
    tracing::info!("admin {}: every model call of the site goes to {m}", util::handle(&s.sub));
    Ok(Json(json!({"models": models_shown(&app)})))
}

async fn admin_model_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_del("site_model").await.map_err(dbe)?;
    app.llm.set_site_model("");
    app.llm.set_follow(false);
    tracing::info!("admin {}: back to the configured models", util::handle(&s.sub));
    Ok(Json(json!({"models": models_shown(&app)})))
}

/// For admins: what this server is doing right now and what went wrong lately.
/// Model calls in flight (waiting for a slot or running, which attempt, for
/// which job), jobs and builds running or stuck, the last calls and errors.
async fn admin_activity(State(app): St, h: HeaderMap) -> R<Response> {
    admin_of(&app, &h).await?;
    let (slots, free) = app.llm.slots();
    let jobs = app.db.running_jobs_list().await.map_err(dbe)?;
    let builds: Vec<Value> = app.db.open_builds(None, 30).await.map_err(dbe)?.iter().map(crate::builds::view).collect();
    let mut v = crate::activity::snapshot();
    v["now"] = json!(crate::now());
    v["llm"] = json!({"slots": slots, "free": free, "timeoutSecs": app.cfg.llm_timeout_secs, "models": models_shown(&app)});
    v["jobs"] = json!(jobs);
    v["builds"] = json!(builds);
    let mut r = Json(v).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(r)
}

// ── word lookup ────────────────────────────────────────────────────────────────

pub(crate) async fn lookup(State(app): St, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> R<Response> {
    let lang = lang_of(q.get("lang"));
    let raw = q.get("q").map(String::as_str).unwrap_or("");
    if crate::lookup::term(raw).is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "term", "select a word or a short phrase, up to six words"));
    }
    if !app.allow(&format!("lookup:{}", client_ip(&app, &h)), 40, 60) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many lookups, wait a minute"));
    }
    let v = crate::polite::why(format!("dictionary: {}", util::clip(raw, 40)), crate::lookup::lookup(&app, raw, &lang)).await.unwrap_or(Value::Null);
    let cache = if crate::lookup::found(&v) { "public, max-age=86400" } else { "no-store" };
    let mut r = Json(v).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    Ok(r)
}

/// A Wikimedia picture for a lookup card, so the page itself never calls a third party.
async fn lookup_img(State(app): St, h: HeaderMap, Query(q): Query<HashMap<String, String>>) -> R<Response> {
    let u = q.get("u").map(String::as_str).unwrap_or("");
    let ok = reqwest::Url::parse(u).is_ok_and(|x| x.scheme() == "https" && x.host_str() == Some(crate::lookup::IMG_HOST));
    if !ok {
        return Err(err(StatusCode::BAD_REQUEST, "img", "only Wikimedia pictures"));
    }
    if !app.allow(&format!("lookupimg:{}", client_ip(&app, &h)), 60, 60) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many pictures, wait a minute"));
    }
    let (ct, body) = app.search.get_bytes(u, 600_000).await.map_err(|_| err(StatusCode::BAD_GATEWAY, "img", "picture unavailable"))?;
    let ct = match ct.split(';').next().unwrap_or("").trim() {
        c @ ("image/jpeg" | "image/png" | "image/gif" | "image/webp") => c.to_string(),
        _ => return Err(err(StatusCode::BAD_GATEWAY, "img", "not a picture")),
    };
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_str(&ct).expect("ct")),
            (header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=604800")),
        ],
        body,
    )
        .into_response())
}

// ── membership ─────────────────────────────────────────────────────────────────

fn set_cookie(app: &App, value: &str, max_age: i64) -> HeaderValue {
    let secure = if app.cfg.public_url.starts_with("https://") { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
        session::COOKIE
    ))
    .expect("cookie")
}

#[derive(Deserialize)]
struct LoginB {
    credential: String,
}

async fn login(State(app): St, h: HeaderMap, Json(b): Json<LoginB>) -> R<Response> {
    if !app.allow(&format!("login:{}", client_ip(&app, &h)), 10, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "too many attempts, try again in a few minutes"));
    }
    let s = credential_session(&app, &b.credential, app.cfg.session_ttl_secs).await?;
    let max_age = (s.exp - crate::now()).max(0);
    let tok = session::seal(&app.cfg.session_key, &s);
    let mut r = Json(json!({"ok": true, "handle": util::handle(&s.sub)})).into_response();
    r.headers_mut().insert(header::SET_COOKIE, set_cookie(&app, &tok, max_age));
    Ok(r)
}

async fn logout(State(app): St) -> Response {
    let mut r = Json(json!({"ok": true})).into_response();
    r.headers_mut().insert(header::SET_COOKIE, set_cookie(&app, "", 0));
    r
}

pub(crate) async fn me(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let Some(s) = session_of(&app, &h).await else {
        return Ok(Json(json!({"signedIn": false})));
    };
    let kind = match crate::access::local(&s) {
        Some(crate::access::Local::Owner) => "owner",
        Some(crate::access::Local::Pass) => "pass",
        None => "member",
    };
    let balance = match &app.billing {
        Some(b) if kind == "member" => b.verify(&s.cred).await.ok().map(|v| v.balance_micros),
        _ => None,
    };
    let m = app.db.member(&s.sub).await.map_err(dbe)?;
    let now = crate::now();
    let period = util::period(now);
    let used = app.db.usage(&s.sub, &period).await.map_err(dbe)?;
    Ok(Json(json!({
        "signedIn": true,
        "kind": kind,
        "handle": util::handle(&s.sub),
        "balanceMicros": balance,
        "member": m.as_ref().map(|m| json!({"plan": m.plan, "paidUntil": m.paid_until, "autoRenew": m.auto_renew, "active": m.paid_until > now})),
        "usage": {"discuss": used["discuss"].as_i64().unwrap_or(0), "ask": used["ask"].as_i64().unwrap_or(0),
                  "resets": util::next_month(now)},
        "allowance": {"discuss": app.cfg.allowance_discuss, "ask": app.cfg.allowance_ask},
        "topup": app.cfg.billing_public_url,
        "admin": app.db.is_admin(&s.sub).await.unwrap_or(false),
    })))
}

#[derive(Deserialize)]
struct PlanB {
    plan: String,
}

async fn subscribe(State(app): St, h: HeaderMap, Json(b): Json<PlanB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if crate::access::local(&s).is_some() {
        return Err(err(StatusCode::BAD_REQUEST, "local", "the owner and guest passes are members already"));
    }
    let billing = app.billing.clone().ok_or(err(StatusCode::SERVICE_UNAVAILABLE, "billing", "memberships are not switched on"))?;
    if b.plan != "month" && b.plan != "year" {
        return Err(err(StatusCode::BAD_REQUEST, "plan", "plan is month or year"));
    }
    if !app.allow(&format!("sub:{}", s.sub), 3, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "wait a few minutes"));
    }
    let (price, secs) = plan_terms(&app, &b.plan);
    let v = billing.charge(&s.cred, price).await.map_err(|e| bill_err(&app, e))?;
    let until = app.db.extend_member(&v.subject, &b.plan, secs, crate::now()).await.map_err(dbe)?;
    Ok(Json(json!({"paidUntil": until, "balanceMicros": v.balance_micros})))
}

#[derive(Deserialize)]
struct AutoB {
    on: bool,
}

async fn auto_renew(State(app): St, h: HeaderMap, Json(b): Json<AutoB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if crate::access::local(&s).is_some() {
        return Err(err(StatusCode::BAD_REQUEST, "local", "the owner and guest passes are members already"));
    }
    if !app.db.set_auto_renew(&s.sub, b.on).await.map_err(dbe)? {
        return Err(err(StatusCode::NOT_FOUND, "notfound", "no membership"));
    }
    Ok(Json(json!({"autoRenew": b.on})))
}

// ── Discuss: readers bring a story; it is built once and shown to everyone ─────

#[derive(Deserialize)]
pub(crate) struct FindB {
    input: String,
}

/// The search as a GET: it only reads, so callers and checks see it as a read.
pub(crate) async fn discuss_find_get(state: St, h: HeaderMap, Query(b): Query<FindB>) -> R<Json<Value>> {
    discuss_find(state, h, Json(b)).await
}

pub(crate) async fn discuss_find(State(app): St, h: HeaderMap, Json(b): Json<FindB>) -> R<Json<Value>> {
    let s = discuss_member(&app, &h).await?;
    // Searches cost no model, but every one asks the news and web backends: 100 in
    // ten minutes is far more than a person (and their assistant's agents) needs.
    // Past it, `retry` says when the window starts again, so the page can try then.
    // The shared members count per address, so one visitor can't use up everyone's.
    let key = if crate::access::shared(&s) {
        format!("find:{}:{}", s.sub, client_ip(&app, &h))
    } else {
        format!("find:{}", s.sub)
    };
    if !app.allow(&key, 100, 600) {
        let wait = app.wait_for(&key, 600);
        return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, json!({"error": "busy", "message": format!("too many searches in ten minutes: try again in {wait} s"), "retry": wait})));
    }
    let input = b.input.trim();
    if input.len() < 3 || input.chars().count() > 500 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a link, or a few words"));
    }
    let since = crate::now() - 3 * 86_400;
    if input.starts_with("http://") || input.starts_with("https://") {
        let skey = util::story_key(Some(input), "");
        if let Some(r) = app.db.story_by_skey(&skey, since).await.map_err(dbe)? {
            return Ok(Json(json!({"existing": summary(&r, None), "candidates": []})));
        }
        let p = crate::polite::why("discuss: open the link given", app.search.page(input, 600)).await.map_err(|e| err(StatusCode::BAD_REQUEST, "fetch", &format!("could not open that link: {e}")))?;
        return Ok(Json(json!({"candidates": [{"title": p.title, "url": p.url, "site": p.site, "about": p.description}]})));
    }
    let (mut hits, mut errors) = crate::polite::why(format!("discuss: find \"{}\"", util::clip(input, 60)), app.search.news(&crate::search::Query { q: input.into(), country: None, span: "2w".into(), ..Default::default() }, 8)).await;
    let (web, web_errors) = app.search.web(input, 4).await;
    hits.extend(web);
    errors.extend(web_errors);
    let mut seen = std::collections::HashSet::new();
    let cands: Vec<Value> = hits
        .into_iter()
        .filter(|h| seen.insert(h.url.clone()))
        .take(8)
        .map(|h| json!({"title": h.title, "url": h.url, "site": h.domain(), "about": h.snippet, "country": h.country, "seen": h.seen_at()}))
        .collect();
    // With nothing found, say why (a source that failed, or one that had no match),
    // so an empty list isn't mistaken for a site that doesn't search at all.
    if cands.is_empty() && !errors.is_empty() {
        tracing::info!("discuss find: nothing for {input:?}: {}", errors.join("; "));
        return Ok(Json(json!({"candidates": cands, "query": input, "errors": errors})));
    }
    Ok(Json(json!({"candidates": cands, "query": input})))
}

#[derive(Deserialize)]
pub(crate) struct DiscussB {
    title: String,
    url: Option<String>,
    #[serde(default)]
    query: String,
    #[serde(default)]
    trend: String,
    /// The language to write the story in: the reader's site language.
    #[serde(default)]
    lang: String,
}

pub(crate) async fn discuss(State(app): St, h: HeaderMap, Json(b): Json<DiscussB>) -> R<Json<Value>> {
    let s = discuss_member(&app, &h).await?;
    let title = util::clip(&b.title, 220);
    if title.trim().len() < 3 {
        return Err(err(StatusCode::BAD_REQUEST, "length", "which story?"));
    }
    let url = b.url.filter(|u| crate::search::public_url(u).is_ok());
    let now = crate::now();
    let skey = util::story_key(url.as_deref(), &title);
    if let Some(r) = app.db.story_by_skey(&skey, now - 3 * 86_400).await.map_err(dbe)? {
        return Ok(Json(json!({"story": r.id})));
    }
    if app.db.running_jobs(&s.sub, now - 900).await.map_err(dbe)? >= 2 {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "busy", "two of your stories are still being weighed"));
    }
    let (pay, from) = pay_for(&app, &s, &h, "discuss", app.cfg.allowance_discuss).await?;
    if !from.house()
        && let Some(b) = &app.billing
    {
        // Paying from credit: refuse early when the wallet is empty.
        let v = b.verify(&s.cred).await.map_err(|e| bill_err(&app, e))?;
        if v.balance_micros <= 0 {
            return Err(bill_err(&app, BillErr::Funds { balance_micros: v.balance_micros }));
        }
    }
    let job = format!("j-{}", &util::hash(&format!("{}{}{}", s.sub, now, title))[..16]);
    app.db.job_start(&job, "discuss", Some(&s.sub), now).await.map_err(dbe)?;
    let a = app.clone();
    let jid = job.clone();
    let sub = s.sub.clone();
    let paid_by = from.label();
    tokio::spawn(async move {
        let context = match &url {
            Some(u) => crate::polite::why("discuss: the link given", a.search.page(u, 2_500)).await.map(|p| format!("{} {}", p.description, p.text)).unwrap_or_default(),
            None => String::new(),
        };
        let lang = if translate::lang_name(&b.lang).is_some() { b.lang.clone() } else { a.cfg.site_lang.clone() };
        let seed = Seed { title: title.clone(), url: url.clone(), query: b.query, topic: String::new(), trend: b.trend, context, lang };
        let db = a.db.clone();
        let j2 = jid.clone();
        let progress = move |step: &str| {
            let db = db.clone();
            let j = j2.clone();
            let step = step.to_string();
            tokio::spawn(async move {
                let _ = db.job_step(&j, &step, crate::now()).await;
            });
        };
        let id = format!("d-{}-{}", util::day(now), &util::hash(&skey)[..8]);
        let row = crate::builds::new_row(&jid, "discuss", Some(&sub), &seed, json!({"id": id, "skey": skey}));
        let r = crate::polite::why(format!("job {jid} · discuss \"{}\"", util::clip(&title, 60)), crate::builds::run(&a, &row, &pay, &progress)).await;
        end_build_job(&a, &jid, &sub, &from, now, r).await;
    });
    Ok(Json(json!({"job": job, "paidBy": paid_by})))
}

/// End a reader's build job: the story, or a code the page explains (and the
/// allowance back when the build failed).
async fn end_build_job(a: &App, jid: &str, sub: &str, from: &From, started: i64, r: Result<crate::builds::Ended, BuildErr>) {
    let _ = match r {
        Ok(crate::builds::Ended::Story(id)) | Ok(crate::builds::Ended::Kept(id, _)) => a.db.job_end(jid, Some(&id), None, crate::now()).await,
        Err(e) => {
            from.give_back(a, sub, "discuss", started).await;
            let code = match &e {
                BuildErr::Llm(LlmErr::Funds) if from.house() => "house",
                BuildErr::Llm(LlmErr::Funds) => "funds",
                // The site's own key was refused, not the member's: say so.
                BuildErr::Llm(LlmErr::Denied) if from.house() => "housekey",
                BuildErr::Llm(LlmErr::Denied) => "scope",
                BuildErr::NoSources => "nosources",
                _ => "failed",
            };
            tracing::error!("discuss {jid}: {e}");
            a.db.job_end(jid, None, Some(code), crate::now()).await
        }
    };
}

// ── administrators ─────────────────────────────────────────────────────────────
//
// An admin changes what applies to everyone: which news sources are asked, in
// which order, how their results combine, and the search languages. The first
// admin claims a code made with `agent-news admin code` on the server; admins
// then make codes for others. Settings live in kv "search_settings" and every
// pod reloads them each minute.

async fn admin_of(app: &App, h: &HeaderMap) -> R<Session> {
    let s = session_of(app, h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if app.db.is_admin(&s.sub).await.map_err(dbe)? {
        Ok(s)
    } else {
        Err(err(StatusCode::FORBIDDEN, "admin", "for administrators only"))
    }
}

async fn admin_get(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let Some(s) = session_of(&app, &h).await else {
        return Ok(Json(json!({"admin": false, "signedIn": false})));
    };
    if !app.db.is_admin(&s.sub).await.map_err(dbe)? {
        return Ok(Json(json!({"admin": false, "signedIn": true})));
    }
    let saved = app.db.kv_get("search_settings").await.map_err(dbe)?;
    let fetch_saved = app.db.kv_get("fetch_settings").await.map_err(dbe)?.filter(|(v, _)| !v["settings"].is_null());
    let admins: Vec<Value> = app
        .db
        .admins()
        .await
        .map_err(dbe)?
        .into_iter()
        .map(|(sub, added, by)| json!({"handle": util::handle(&sub), "added": added, "by": if by == "cli" { "command".to_string() } else { util::handle(&by) }, "you": sub == s.sub}))
        .collect();
    Ok(Json(json!({
        "admin": true,
        "settings": app.search.settings(),
        "defaults": app.search.defaults(),
        "saved": saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
        "known": crate::search::KNOWN,
        "suggested": crate::search::SUGGESTED,
        "stats": app.search.stats(),
        "index": app.db.index_stats(crate::now()).await.ok(),
        "relations": crate::rivals::summary(),
        "languages": LANGS.iter().map(|(c, n)| json!({"code": c, "name": n})).collect::<Vec<_>>(),
        "admins": admins,
        "newsdata": newsdata_state(&app).await.ok(),
        "fetch": {
            "settings": app.search.polite.settings(),
            "defaults": crate::polite::FetchSettings::default(),
            "saved": fetch_saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
            "stats": app.search.polite.stats(),
            "stored": app.db.fetch_cache_stats().await.ok().map(|(n, size, disk, oldest)| json!({"answers": n, "kb": size / 1024, "storedKb": disk / 1024, "oldest": oldest})),
            "userAgent": app.search.polite.user_agent(),
            "lanes": crate::polite::LANES,
        },
    })))
}

/// How politely news is read: pace, jitter, how many at once, keeping answers,
/// "too many requests" handling and robots.txt, per lane (kv "fetch_settings").
async fn admin_fetch(State(app): St, h: HeaderMap, Json(b): Json<crate::polite::FetchSettings>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let clean = b.clean();
    app.db
        .kv_set("fetch_settings", &json!({"settings": clean, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    tracing::info!("admin {}: fetch {}", util::handle(&s.sub), crate::polite::Polite::describe(&clean));
    app.search.polite.set_settings(clean.clone());
    Ok(Json(json!({"settings": clean})))
}

async fn admin_fetch_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_set("fetch_settings", &json!({"settings": null, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    let d = crate::polite::FetchSettings::default();
    tracing::info!("admin {}: fetch back to defaults: {}", util::handle(&s.sub), crate::polite::Polite::describe(&d));
    app.search.polite.set_settings(d.clone());
    Ok(Json(json!({"settings": d})))
}

async fn admin_search(State(app): St, h: HeaderMap, Json(b): Json<crate::search::Settings>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let clean = b.clean().map_err(|e| err(StatusCode::BAD_REQUEST, "settings", &e))?;
    let now = crate::now();
    app.db
        .kv_set("search_settings", &json!({"settings": clean, "by": util::handle(&s.sub)}), now)
        .await
        .map_err(dbe)?;
    tracing::info!("admin {}: search {} ({}), languages {}", util::handle(&s.sub), clean.backends.join(","), clean.mode, clean.langs.join(","));
    app.search.set_settings(clean.clone());
    Ok(Json(json!({"settings": clean})))
}

/// Back to the server's own settings (the configmap).
async fn admin_search_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_set("search_settings", &json!({"settings": null, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    app.search.set_settings(app.search.defaults());
    Ok(Json(json!({"settings": app.search.defaults()})))
}

// newsdata.io: what to read into the index, and when (newsdata.rs). Saving new
// settings reads them once; "Fetch now" reads again.

async fn newsdata_state(app: &App) -> Result<Value, String> {
    let saved = app.db.kv_get("newsdata_settings").await?.filter(|(v, _)| !v["settings"].is_null());
    let asked = app.db.kv_get("newsdata_now").await?.and_then(|(v, _)| v["at"].as_i64()).unwrap_or(0);
    let s = crate::newsdata::settings(app).await;
    let last = crate::newsdata::last_run(app).await;
    let pending = app.cfg.newsdata_key.is_some() && crate::newsdata::due(&s, last.as_ref(), asked, crate::now());
    Ok(json!({
        "configured": app.cfg.newsdata_key.is_some(),
        "settings": s,
        "defaults": crate::newsdata::Settings::default(),
        "categories": crate::newsdata::CATEGORIES,
        "saved": saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
        "last": last,
        "pending": pending,
    }))
}

async fn admin_newsdata(State(app): St, h: HeaderMap, Json(b): Json<crate::newsdata::Settings>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let clean = b.clean().map_err(|e| err(StatusCode::BAD_REQUEST, "settings", &e))?;
    app.db
        .kv_set("newsdata_settings", &json!({"settings": clean, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    tracing::info!("admin {}: newsdata {}", util::handle(&s.sub), json!(clean));
    Ok(Json(newsdata_state(&app).await.map_err(dbe)?))
}

async fn admin_newsdata_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_set("newsdata_settings", &json!({"settings": null, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    tracing::info!("admin {}: newsdata back to defaults", util::handle(&s.sub));
    Ok(Json(newsdata_state(&app).await.map_err(dbe)?))
}

/// Read once more with the current settings, within a minute.
async fn admin_newsdata_run(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if app.cfg.newsdata_key.is_none() {
        return Err(err(StatusCode::BAD_REQUEST, "newsdata", "NEWSDATA_API_KEY is not set on the server"));
    }
    if !app.allow(&format!("newsdata:{}", s.sub), 6, 3600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "slow", "six fetches an hour; wait a little"));
    }
    app.db.kv_set("newsdata_now", &json!({"at": crate::now(), "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    tracing::info!("admin {}: newsdata fetch now", util::handle(&s.sub));
    Ok(Json(newsdata_state(&app).await.map_err(dbe)?))
}

#[derive(Deserialize)]
struct CompareB {
    q: String,
    #[serde(default)]
    country: Option<String>,
}

async fn admin_compare(State(app): St, h: HeaderMap, Json(b): Json<CompareB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if b.q.trim().chars().count() < 3 || b.q.chars().count() > 200 {
        return Err(err(StatusCode::BAD_REQUEST, "query", "type 3 to 200 characters"));
    }
    if !app.allow(&format!("admincmp:{}", s.sub), 6, 600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "slow", "six comparisons per ten minutes; wait a little"));
    }
    let v = crate::tools::compare_run(&app, &b.q, b.country.as_deref()).await.map_err(|e| err(StatusCode::BAD_REQUEST, "compare", &e))?;
    Ok(Json(v))
}

/// An admin makes a one-time code that turns whoever enters it into an admin.
async fn admin_code(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let now = crate::now();
    let code = util::new_code();
    app.db.add_admin_code(&util::hash(&util::code_norm(&code)), now + 86_400, &s.sub, now).await.map_err(dbe)?;
    Ok(Json(json!({"code": code, "expires": now + 86_400})))
}

#[derive(Deserialize)]
struct ClaimB {
    code: String,
}

async fn admin_claim(State(app): St, h: HeaderMap, Json(b): Json<ClaimB>) -> R<Json<Value>> {
    let s = session_of(&app, &h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if !app.allow(&format!("adminclaim:{}", client_ip(&app, &h)), 10, 3_600) {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "slow", "too many tries; wait an hour"));
    }
    let code = util::code_norm(&b.code);
    if code.len() != 12 {
        return Err(err(StatusCode::BAD_REQUEST, "code", "that code isn't valid or has expired"));
    }
    let now = crate::now();
    let Some(by) = app.db.claim_admin_code(&util::hash(&code), now).await.map_err(dbe)? else {
        return Err(err(StatusCode::BAD_REQUEST, "code", "that code isn't valid or has expired"));
    };
    app.db.add_admin(&s.sub, &by, now).await.map_err(dbe)?;
    tracing::info!("admin: {} is now an administrator", util::handle(&s.sub));
    Ok(Json(json!({"admin": true, "handle": util::handle(&s.sub)})))
}

async fn admin_remove(State(app): St, h: HeaderMap, Path(handle): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let list = app.db.admins().await.map_err(dbe)?;
    let Some((sub, _, _)) = list.iter().find(|(x, _, _)| util::handle(x).eq_ignore_ascii_case(handle.trim())) else {
        return Err(err(StatusCode::NOT_FOUND, "admin", "no such administrator"));
    };
    if !app.db.remove_admin(sub).await.map_err(dbe)? {
        return Err(err(StatusCode::CONFLICT, "last", "the last administrator can't be removed"));
    }
    tracing::info!("admin {}: removed {}", util::handle(&s.sub), util::handle(sub));
    Ok(Json(json!({"removed": util::handle(sub)})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_replace_their_block() {
        let mut d = json!({"happened": [{"text": "a", "refs": [1]}, {"text": "b"}], "caseFor": [{"text": "c", "rebuttal": {"text": "r"}}], "question": "q?"});
        assert_eq!(block_text(&d, "happened.1"), "b");
        assert_eq!(block_text(&d, "caseFor.0.rebuttal"), "r");
        assert_eq!(block_text(&d, "question"), "q?");
        assert_eq!(block_text(&d, "happened.9"), "");
        let mut l = json!({"refs": [{"url": "https://a.example/1"}]});
        let t = link_sources(&mut l, &json!([{"url": "https://new.example/x", "title": "X"}, {"url": "https://a.example/1"}]), "B [L1], as before [L2] [1] [L3].");
        assert_eq!(t, "B [2], as before [1] [1] .");
        assert_eq!(l["refs"][1]["outlet"], "new.example");
        assert_eq!(l["refs"].as_array().unwrap().len(), 2);
        assert!(apply_edit(&mut d, "happened.0", "A", json!({"id": 3})));
        assert_eq!(d["happened"][0]["text"], "A");
        assert_eq!(d["happened"][0]["refs"], json!([1]), "an edit that cites nothing keeps the block's sources");
        assert!(apply_edit(&mut d, "happened.1", "B, as two outlets say [2] [3].", json!({"id": 4})));
        assert_eq!((d["happened"][1]["text"].as_str(), &d["happened"][1]["refs"]), (Some("B, as two outlets say."), &json!([2, 3])));
        assert_eq!(d["happened"][0]["edited"]["id"], 3);
        assert!(apply_edit(&mut d, "question", "Q?", json!({})));
        assert_eq!(d["question"], "Q?");
        assert!(!apply_edit(&mut d, "caseAgainst.0", "x", json!({})));
        assert_eq!(clean_anchor(" happened.2 "), Some("happened.2".into()));
        assert_eq!(clean_anchor(""), Some(String::new()));
        assert!(clean_anchor("happened[0]").is_none() && clean_anchor(&"a".repeat(61)).is_none());
    }

    #[test]
    fn story_status_follows_the_evidence() {
        assert_eq!(story_status(&json!({"disputed": [{"text": "x"}], "confirmed": [{"weight": "high"}]})), "disputed");
        assert_eq!(story_status(&json!({"confirmed": [{"weight": "high"}]})), "verified");
        assert_eq!(story_status(&json!({"happened": [{"weight": "prior"}]})), "prior");
        assert_eq!(story_status(&json!({})), "open");
    }

    #[test]
    fn versioned_page() {
        let b = BUILD.as_str();
        assert!(PAGE.contains(&format!("src=\"/app.js?v={b}\"")));
        assert!(PAGE.contains(&format!("href=\"/style.css?v={b}\"")));
        assert!(PAGE.contains(&format!("data-build=\"{b}\"")));
        assert_eq!(versioned(&V { v: Some(b.to_string()) }), "public, max-age=31536000, immutable");
        assert_eq!(versioned(&V { v: Some("old".into()) }), "no-store");
        assert_eq!(versioned(&V { v: None }), "no-store");
    }

    #[test]
    fn notes_that_are_a_models_working_notes_are_refused() {
        // From the notes published on the China technology story on Dec 16.
        assert!(working_notes("Rewrite draft by the site's model China seeks advances\n\nDraft ready (11449 characters). It is open in the editor on the page."));
        assert!(working_notes("Thus we need to produce the article with those spans. However the user says \"Label passages\"."));
        assert!(working_notes("Okay, let’s craft a critical analysis.\n…\nWould you like me to:\nExpand on a particular aspect?"));
        assert!(!working_notes("We need to see the primary source before we call this confirmed: the ministry's statement is not linked."));
        assert!(!working_notes("Reuters and TASS agree on the date; they differ on who fired first."));
    }

    #[test]
    fn a_front_page_shows_one_story_per_event() {
        let row = |id: &str, urls: &[&str]| crate::db::StoryRow {
            id: id.into(),
            kind: "edition".into(),
            topic: String::new(),
            trend: String::new(),
            data: json!({"refs": urls.iter().map(|u| json!({"url": u})).collect::<Vec<_>>()}),
            sig: String::new(),
            created: 0,
            kept_until: 0,
            archived: None,
        };
        let mut rows = vec![
            row("cuba-a", &["https://a/1", "https://a/2", "https://a/3", "https://a/4"]),
            row("ukraine", &["https://a/1", "https://u/2", "https://u/3"]),
            row("cuba-b", &["https://a/2", "https://a/3", "https://a/4", "https://b/9"]),
        ];
        drop_repeats(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["cuba-a", "ukraine"], "one shared source is not the same event; three are");
    }

    #[tokio::test]
    async fn the_page_may_be_read_by_other_sites() {
        let r = index().await;
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        // Agent Customs is off the page: no guard script, no badge.
        assert!(!PAGE.contains("guard.js") && !PAGE.contains("agent-customs"));
        assert!(crate::agent::file_of("guard.js").is_none());
        assert_eq!(chrono_day(0), "1970-01-01");
        assert_eq!(chrono_day(1_798_070_400), "2026-12-24");
    }

    #[test]
    fn lone_posts() {
        let bsky = "https://bsky.app/profile/a.bsky.social/post/3n56";
        let post = json!({"seed": {"url": bsky}, "confirmed": [], "refs": [{"url": bsky, "type": "social"}]});
        assert!(rests_on_post(&post));
        // Something confirmed, or a reported starting point: not a lone post.
        assert!(!rests_on_post(&json!({"seed": {"url": bsky}, "confirmed": [{"text": "x"}], "refs": []})));
        assert!(!rests_on_post(&json!({"seed": {"url": "https://www.bbc.co.uk/news/1"}, "confirmed": [], "refs": [{"url": "https://www.bbc.co.uk/news/1", "type": "news"}]})));
        assert!(!rests_on_post(&json!({"seed": {"url": null}, "confirmed": []})));
        // Known by its address when the source has no type.
        assert!(rests_on_post(&json!({"seed": {"url": "https://mastodon.social/@rtl/117823"}, "confirmed": []})));
        assert!(rests_on_post(&json!({"seed": {"url": "https://old.reddit.com/r/x/comments/1"}})));
        assert!(!rests_on_post(&json!({"seed": {"url": "https://example.com/xcom"}})));
    }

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
