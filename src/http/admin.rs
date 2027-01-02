//! Administrator endpoints: settings, search/fetch/newsdata controls, model routing, activity, codes.

use super::{App, R, St, client_ip, dbe, err, session_of};
use crate::auth::session::Session;
use crate::editorial::translate::LANGS;
use crate::util;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};

/// The models the site's calls go to: the one an admin chose for everything, or
/// those configured (MODEL_ANALYSIS, MODEL_FAST, MODEL_TRANSLATE).
pub(super) fn models_shown(app: &App) -> Value {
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
pub(super) struct ModelB {
    model: String,
    /// Keep the site on whatever model the admin picks in the Research assistant.
    #[serde(default)]
    follow: bool,
}

/// Admins: send every model call of the site (analysis, plan, translation,
/// rewrites) to one model, such as the one chosen in the Research assistant.
/// It goes through the site's own gateway (LLM_URL) and house key; every
/// server follows within a minute.
pub(super) async fn admin_model(State(app): St, h: HeaderMap, Json(b): Json<ModelB>) -> R<Json<Value>> {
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

pub(super) async fn admin_model_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_del("site_model").await.map_err(dbe)?;
    app.llm.set_site_model("");
    app.llm.set_follow(false);
    tracing::info!("admin {}: back to the configured models", util::handle(&s.sub));
    Ok(Json(json!({"models": models_shown(&app)})))
}

fn valid_model_name(m: &str) -> bool {
    !m.is_empty() && m.len() <= 120 && m.chars().all(|c| c.is_ascii_alphanumeric() || "/._:-@".contains(c))
}

fn agent_models_payload(app: &App) -> Value {
    let overrides = app.llm.agent_models();
    let (newsroom, _) = crate::editorial::newsroom::parse(&app.cfg.newsroom_agents);
    let mut agents = vec![
        json!({"id": "lastminutus", "role": "edition / builds", "configured": app.cfg.model_analysis, "override": overrides.get("lastminutus")}),
        json!({"id": "rejectus", "role": "reviewer", "configured": app.cfg.agent_model_fast.as_deref().unwrap_or(&app.cfg.model_fast), "override": overrides.get("rejectus")}),
        json!({"id": "fixitus", "role": "repair-desk", "configured": app.cfg.model_analysis, "override": overrides.get("fixitus")}),
        json!({"id": "polyglottus", "role": "translator (browser-side)", "configured": app.cfg.model_translate, "override": overrides.get("polyglottus"), "browserSide": true}),
    ];
    for a in newsroom {
        let id = format!("newsroom:{}", a.name);
        agents.push(json!({"id": id, "role": a.role, "configured": a.model, "override": overrides.get(&id)}));
    }
    json!({"agents": agents, "overrides": overrides, "site": app.llm.site_model()})
}

/// Admins: list per-agent model overrides (kv "agent_models").
pub(super) async fn admin_agent_models_get(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    app.llm.load_agent_models(&app.db).await;
    Ok(Json(agent_models_payload(&app)))
}

#[derive(Deserialize)]
pub(super) struct AgentModelB {
    agent: String,
    model: String,
}

/// Admins: set one agent's model override (kv "agent_models").
pub(super) async fn admin_agent_models_put(State(app): St, h: HeaderMap, Json(b): Json<AgentModelB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let agent = b.agent.trim();
    if agent.is_empty() || agent.len() > 64 || !agent.chars().all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c)) {
        return Err(err(StatusCode::BAD_REQUEST, "length", "invalid agent id"));
    }
    let model = b.model.trim();
    if !valid_model_name(model) {
        return Err(err(StatusCode::BAD_REQUEST, "length", "a model name such as openrouter/free or provider/model-name"));
    }
    let mut map = app.llm.agent_models();
    map.insert(agent.to_string(), model.to_string());
    app.db
        .kv_set("agent_models", &json!({"models": map, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    app.llm.set_agent_models(map);
    tracing::info!("admin {}: agent {agent} model override -> {model}", util::handle(&s.sub));
    Ok(Json(agent_models_payload(&app)))
}

/// Admins: clear one agent's model override so it returns to AGENT_MODEL / configured default.
pub(super) async fn admin_agent_models_delete(State(app): St, h: HeaderMap, Path(agent): Path<String>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let mut map = app.llm.agent_models();
    map.remove(agent.trim());
    if map.is_empty() {
        app.db.kv_del("agent_models").await.map_err(dbe)?;
    } else {
        app.db
            .kv_set("agent_models", &json!({"models": map, "by": util::handle(&s.sub)}), crate::now())
            .await
            .map_err(dbe)?;
    }
    app.llm.set_agent_models(map);
    tracing::info!("admin {}: cleared model override for agent {agent}", util::handle(&s.sub));
    Ok(Json(agent_models_payload(&app)))
}

/// For admins: what this server is doing right now and what went wrong lately.
/// Model calls in flight (waiting for a slot or running, which attempt, for
/// which job), jobs and builds running or stuck, the last calls and errors.
pub(super) async fn admin_activity(State(app): St, h: HeaderMap) -> R<Response> {
    admin_of(&app, &h).await?;
    let (slots, free) = app.llm.slots();
    let jobs = app.db.running_jobs_list().await.map_err(dbe)?;
    let builds: Vec<Value> = app.db.open_builds(None, 30).await.map_err(dbe)?.iter().map(crate::editorial::builds::view).collect();
    let mut v = crate::llm::activity::snapshot();
    v["now"] = json!(crate::now());
    v["llm"] = json!({"slots": slots, "free": free, "timeoutSecs": app.cfg.llm_timeout_secs, "models": models_shown(&app)});
    v["jobs"] = json!(jobs);
    v["builds"] = json!(builds);
    let mut r = Json(v).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(r)
}


// ── administrators ─────────────────────────────────────────────────────────────
//
// An admin changes what applies to everyone: which news sources are asked, in
// which order, how their results combine, and the search languages. The first
// admin claims a code made with `agent-news admin code` on the server; admins
// then make codes for others. Settings live in kv "search_settings" and every
// pod reloads them each minute.

pub(super) async fn admin_of(app: &App, h: &HeaderMap) -> R<Session> {
    let s = session_of(app, h).await.ok_or(err(StatusCode::UNAUTHORIZED, "signin", "sign in first"))?;
    if app.db.is_admin(&s.sub).await.map_err(dbe)? {
        Ok(s)
    } else {
        Err(err(StatusCode::FORBIDDEN, "admin", "for administrators only"))
    }
}

pub(super) async fn admin_get(State(app): St, h: HeaderMap) -> R<Json<Value>> {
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
        "known": crate::crawl::search::KNOWN,
        "suggested": crate::crawl::search::SUGGESTED,
        "stats": app.search.stats(),
        "index": app.db.index_stats(crate::now()).await.ok(),
        "relations": crate::crawl::rivals::summary(),
        "languages": LANGS.iter().map(|(c, n)| json!({"code": c, "name": n})).collect::<Vec<_>>(),
        "admins": admins,
        "agents": {"stopped": crate::editorial::switch::stopped(&app.db).await.map_err(dbe)?},
        "newsdata": newsdata_state(&app).await.ok(),
        "fetch": {
            "settings": app.search.polite.settings(),
            "defaults": crate::crawl::polite::FetchSettings::default(),
            "saved": fetch_saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
            "stats": app.search.polite.stats(),
            "stored": app.db.fetch_cache_stats().await.ok().map(|(n, size, disk, oldest)| json!({"answers": n, "kb": size / 1024, "storedKb": disk / 1024, "oldest": oldest})),
            "userAgent": app.search.polite.user_agent(),
            "lanes": crate::crawl::polite::LANES,
        },
    })))
}

#[derive(Deserialize)]
pub(super) struct AgentsB {
    stopped: bool,
}

/// Admins: stop the site's own agents, or start them again (editorial/switch.rs).
pub(super) async fn admin_agents(State(app): St, h: HeaderMap, Json(b): Json<AgentsB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    crate::editorial::switch::set(&app.db, b.stopped, &util::handle(&s.sub)).await.map_err(dbe)?;
    tracing::info!("admin {}: the site's agents are {}", util::handle(&s.sub), if b.stopped { "stopped" } else { "started" });
    Ok(Json(json!({"stopped": crate::editorial::switch::stopped(&app.db).await.map_err(dbe)?})))
}

/// How politely news is read: pace, jitter, how many at once, keeping answers,
/// "too many requests" handling and robots.txt, per lane (kv "fetch_settings").
pub(super) async fn admin_fetch(State(app): St, h: HeaderMap, Json(b): Json<crate::crawl::polite::FetchSettings>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let clean = b.clean();
    app.db
        .kv_set("fetch_settings", &json!({"settings": clean, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    tracing::info!("admin {}: fetch {}", util::handle(&s.sub), crate::crawl::polite::Polite::describe(&clean));
    app.search.polite.set_settings(clean.clone());
    Ok(Json(json!({"settings": clean})))
}

pub(super) async fn admin_fetch_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_set("fetch_settings", &json!({"settings": null, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    let d = crate::crawl::polite::FetchSettings::default();
    tracing::info!("admin {}: fetch back to defaults: {}", util::handle(&s.sub), crate::crawl::polite::Polite::describe(&d));
    app.search.polite.set_settings(d.clone());
    Ok(Json(json!({"settings": d})))
}

pub(super) async fn admin_search(State(app): St, h: HeaderMap, Json(b): Json<crate::crawl::search::Settings>) -> R<Json<Value>> {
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
pub(super) async fn admin_search_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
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
    let s = crate::crawl::newsdata::settings(app).await;
    let last = crate::crawl::newsdata::last_run(app).await;
    let pending = app.cfg.newsdata_key.is_some() && crate::crawl::newsdata::due(&s, last.as_ref(), asked, crate::now());
    Ok(json!({
        "configured": app.cfg.newsdata_key.is_some(),
        "settings": s,
        "defaults": crate::crawl::newsdata::Settings::default(),
        "categories": crate::crawl::newsdata::CATEGORIES,
        "saved": saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
        "last": last,
        "pending": pending,
    }))
}

pub(super) async fn admin_newsdata(State(app): St, h: HeaderMap, Json(b): Json<crate::crawl::newsdata::Settings>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let clean = b.clean().map_err(|e| err(StatusCode::BAD_REQUEST, "settings", &e))?;
    app.db
        .kv_set("newsdata_settings", &json!({"settings": clean, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    tracing::info!("admin {}: newsdata {}", util::handle(&s.sub), json!(clean));
    Ok(Json(newsdata_state(&app).await.map_err(dbe)?))
}

pub(super) async fn admin_newsdata_reset(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    app.db.kv_set("newsdata_settings", &json!({"settings": null, "by": util::handle(&s.sub)}), crate::now()).await.map_err(dbe)?;
    tracing::info!("admin {}: newsdata back to defaults", util::handle(&s.sub));
    Ok(Json(newsdata_state(&app).await.map_err(dbe)?))
}

/// Read once more with the current settings, within a minute.
pub(super) async fn admin_newsdata_run(State(app): St, h: HeaderMap) -> R<Json<Value>> {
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
pub(super) struct CompareB {
    q: String,
    #[serde(default)]
    country: Option<String>,
}

pub(super) async fn admin_compare(State(app): St, h: HeaderMap, Json(b): Json<CompareB>) -> R<Json<Value>> {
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
pub(super) async fn admin_code(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let now = crate::now();
    let code = util::new_code();
    app.db.add_admin_code(&util::hash(&util::code_norm(&code)), now + 86_400, &s.sub, now).await.map_err(dbe)?;
    Ok(Json(json!({"code": code, "expires": now + 86_400})))
}

#[derive(Deserialize)]
pub(super) struct ClaimB {
    code: String,
}

pub(super) async fn admin_claim(State(app): St, h: HeaderMap, Json(b): Json<ClaimB>) -> R<Json<Value>> {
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

pub(super) async fn admin_remove(State(app): St, h: HeaderMap, Path(handle): Path<String>) -> R<Json<Value>> {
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

#[derive(Deserialize)]
pub(super) struct TipsWalletB {
    #[serde(rename = "walletLnAddress")]
    wallet_ln_address: String,
}

/// Sync the runtime Cashu forwarding wallet from `CASHU_WALLET_LN_ADDRESS` (pinned) or `kv` `"cashu_wallet"`.
pub async fn load_cashu_wallet(app: &App) {
    let Some(tip) = &app.mcp_tip else { return };
    if let Some(env_raw) = app.cfg.mcp_tip.wallet_ln_address.as_deref()
        && let Ok(clean) = crate::http::payment::validate_ln_address(env_raw)
    {
        tip.set_wallet_ln_address(Some(clean));
        return;
    }
    if let Ok(Some((v, _))) = app.db.kv_get("cashu_wallet").await
        && let Some(addr) = v["lnAddress"].as_str()
        && let Ok(clean) = crate::http::payment::validate_ln_address(addr)
    {
        tip.set_wallet_ln_address(Some(clean));
        return;
    }
    tip.set_wallet_ln_address(None);
}

async fn tips_payload(app: &App) -> R<Value> {
    let env_wallet = app.cfg.mcp_tip.wallet_ln_address.clone();
    let wallet_locked = env_wallet.is_some();
    let saved = if wallet_locked {
        None
    } else {
        app.db.kv_get("cashu_wallet").await.map_err(dbe)?
    };
    let current_wallet = app
        .mcp_tip
        .as_ref()
        .and_then(|t| t.wallet_ln_address())
        .or_else(|| env_wallet.clone())
        .map(|a| crate::http::payment::mask_ln_address(&a));
    let wallet_source = if wallet_locked {
        Some("env")
    } else if saved.as_ref().is_some_and(|(v, _)| v["lnAddress"].is_string()) {
        Some("admin")
    } else {
        None
    };

    let ecash = match &app.mcp_tip {
        Some(t) => {
            let mut ov = t.overview();
            ov["enabled"] = json!(true);
            ov["suggestedSats"] = json!(t.sats());
            ov["cashuMints"] = json!(t.cashu_mints());
            ov
        }
        None => json!({
            "enabled": false,
            "suggestedSats": 0,
            "cashuMints": [],
            "balanceSats": 0,
            "tipsCount": 0,
            "forwardedSats": 0,
            "recent": [],
        }),
    };

    let (ln_count, ln_sats, ln_recent) = app.db.tips_overview(20).await.unwrap_or((0, 0, Vec::new()));
    let ln_rows: Vec<Value> = ln_recent
        .into_iter()
        .map(|(network, hash, sats, paid_at)| {
            json!({"network": network, "hash": hash, "sats": sats, "paidAt": paid_at})
        })
        .collect();

    Ok(json!({
        "walletLnAddress": current_wallet,
        "walletSource": wallet_source,
        "walletLocked": wallet_locked,
        "batchMeltMinSats": app.mcp_tip.as_ref().map_or(0, |t| t.batch_melt_min_sats()),
        "nostrRecipient": app.mcp_tip.as_ref().and_then(|t| t.nostr_recipient()).map(|r| crate::http::payment::nostr::mask_nostr_recipient(&r)),
        "saved": saved.map(|(v, at)| json!({"by": v["by"], "at": at})),
        "ecash": ecash,
        "lightning": {
            "enabled": app.tips.is_some(),
            "network": app.cfg.tips.network,
            "count": ln_count,
            "totalSats": ln_sats,
            "recent": ln_rows,
        },
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TipsClaimB {
    reference: String,
    #[serde(default = "default_true")]
    claimed: bool,
}

fn default_true() -> bool {
    true
}

/// Overview of ecash & Lightning tips and attached wallet destination.
pub(super) async fn admin_tips(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    Ok(Json(tips_payload(&app).await?))
}

/// Attach a Lightning Address to receive melted Cashu ecash tips.
pub(super) async fn admin_tips_put(State(app): St, h: HeaderMap, Json(b): Json<TipsWalletB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if app.cfg.mcp_tip.wallet_ln_address.is_some() {
        return Err(err(StatusCode::FORBIDDEN, "wallet_locked", "CASHU_WALLET_LN_ADDRESS is pinned by the server environment"));
    }
    let clean = crate::http::payment::validate_ln_address(&b.wallet_ln_address)
        .map_err(|msg| err(StatusCode::BAD_REQUEST, "ln_address", &msg))?;
    app.db
        .kv_set("cashu_wallet", &json!({"lnAddress": clean, "by": util::handle(&s.sub)}), crate::now())
        .await
        .map_err(dbe)?;
    if let Some(tip) = &app.mcp_tip {
        tip.set_wallet_ln_address(Some(clean.clone()));
    }
    tracing::info!("admin {}: attached ecash wallet {}", util::handle(&s.sub), crate::http::payment::mask_ln_address(&clean));
    Ok(Json(tips_payload(&app).await?))
}

/// Detach the admin-configured Lightning Address.
pub(super) async fn admin_tips_delete(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    if app.cfg.mcp_tip.wallet_ln_address.is_some() {
        return Err(err(StatusCode::FORBIDDEN, "wallet_locked", "CASHU_WALLET_LN_ADDRESS is pinned by the server environment"));
    }
    app.db.kv_del("cashu_wallet").await.map_err(dbe)?;
    load_cashu_wallet(&app).await;
    tracing::info!("admin {}: detached admin ecash wallet", util::handle(&s.sub));
    Ok(Json(tips_payload(&app).await?))
}

/// Mark a swapped ecash token claimed (or unclaimed) from the admin panel.
pub(super) async fn admin_tips_claim(State(app): St, h: HeaderMap, Json(b): Json<TipsClaimB>) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let Some(tip) = &app.mcp_tip else {
        return Err(err(StatusCode::NOT_FOUND, "disabled", "ecash tipping is not enabled"));
    };
    if !tip.mark_swapped_claimed(b.reference.trim(), b.claimed) {
        return Err(err(StatusCode::NOT_FOUND, "not_found", "swapped token not found"));
    }
    tracing::info!("admin {}: marked swapped token {} claimed={}", util::handle(&s.sub), b.reference, b.claimed);
    Ok(Json(tips_payload(&app).await?))
}

/// Admins: bounded rolling 24h IP traffic overview with offline datacenter likelihood.
pub(super) async fn admin_traffic(
    State(app): St,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> R<Json<Value>> {
    admin_of(&app, &h).await?;
    let limit = q
        .get("limit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(100);
    Ok(Json(crate::traffic::snapshot(limit)))
}

/// Manually batch-melt all unclaimed swapped ecash tokens to the attached Lightning Address.
pub(super) async fn admin_tips_melt(State(app): St, h: HeaderMap) -> R<Json<Value>> {
    let s = admin_of(&app, &h).await?;
    let Some(tip) = &app.mcp_tip else {
        return Err(err(StatusCode::NOT_FOUND, "disabled", "ecash tipping is not enabled"));
    };
    let result = tip
        .melt_unclaimed(None)
        .await
        .map_err(|msg| err(StatusCode::BAD_REQUEST, "melt_failed", &msg))?;
    tracing::info!("admin {}: triggered batch melt: {result}", util::handle(&s.sub));
    let mut payload = tips_payload(&app).await?;
    payload["meltResult"] = result;
    Ok(Json(payload))
}

