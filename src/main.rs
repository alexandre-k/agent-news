#![recursion_limit = "256"]
//! Agent News: a balanced news service (README.md).
//!
//!   agent-news serve      web app + API (:8080), edition and retention loops
//!   agent-news migrate    apply the schema and exit
//!   agent-news edition    build one front page now
//!   agent-news trends     refresh the trends now
//!   agent-news index      read the outlets' feeds that are due now, show the index
//!   agent-news ccnews [n] import the n newest CC-NEWS files (about 1 GB each)
//!   agent-news relations  where the country rivalries come from, pairs to review
//!   agent-news relabel [--apply] [STORY_ID...]
//!                          sources whose country or rival mark is wrong by today's rules
//!   agent-news refresh STORY_ID...
//!                          search again and rebuild these stories, one after another,
//!                          on the house key (the same as an admin's refresh)
//!   agent-news compare "keywords" [--country NAME]
//!                          one query in every language through every search option
//!   agent-news admin code | list | remove HANDLE
//!   agent-news pass new DAYS [LABEL] | list | revoke LABEL_OR_HANDLE
//!                          guest passes: sign-ins without a billing account
//!   agent-news version

mod auth;
mod config;
mod crawl;
mod editorial;
mod http;
mod llm;
mod mcp;
mod qlog;
mod storage;
mod telemetry;
mod tools;
mod traffic;
mod util;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut telemetry = telemetry::init();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let r = rt.block_on(run(args));
    // Send what is still buffered before leaving.
    telemetry.shutdown();
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("serve");
    if matches!(cmd, "version" | "--version" | "-V") {
        println!("agent-news {}", util::version());
        return Ok(());
    }
    let cfg = config::Config::from_env()?;
    telemetry::set_capture_mode(telemetry::CaptureMode::parse(&cfg.otel_capture_prompts));
    let db = storage::Db::connect(&cfg.database_url, cfg.db_pool_size).await?;
    if !cfg.skip_migrate {
        db.migrate().await?;
    }
    let app = http::App::new(cfg, db)?;
    app.search.load_settings(&app.db).await;
    app.llm.load_site_model(&app.db).await;
    http::admin::load_cashu_wallet(&app).await;
    match cmd {
        "migrate" => Ok(()),
        "agent" => run_worker(app, &args[1..]).await,
        "edition" => {
            let v = match editorial::edition::run_once(&app).await {
                Err(e) if e == editorial::edition::BUSY => editorial::edition::follow(&app).await?,
                r => r?,
            };
            println!("{v}");
            Ok(())
        }
        "trends" => {
            let v = crawl::trends::refresh(&app).await?;
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            Ok(())
        }
        "index" => tools::index(&app).await,
        "ccnews" => tools::ccnews(&app, args.get(1).and_then(|n| n.parse().ok()).unwrap_or(1)).await,
        "relations" => tools::relations(),
        "check-notes" => tools::check_notes(&app, &args[1..]).await,
        "relabel" => tools::relabel(&app, &args[1..]).await,
        "refresh" => tools::refresh(&app, &args[1..]).await,
        "compare" => tools::compare(&app, &args[1..]).await,
        "admin" => tools::admin(&app, &args[1..]).await,
        "pass" => auth::access::cli(&app, &args[1..]).await,
        "serve" => serve(app).await,
        other => Err(format!("unknown command {other}")),
    }
}

fn spawn_metrics(app: &http::App) {
    if app.cfg.metrics_addr.is_empty() {
        return;
    }
    let addr = app.cfg.metrics_addr.clone();
    let db = app.db.clone();
    tokio::spawn(async move {
        // Prometheus metrics + liveness/readiness probes on a port of their own, never the public one.
        let r = axum::Router::new()
            .route("/metrics", axum::routing::get(|| async {
                let mut body = editorial::newsroom::metrics()
                    + &editorial::runs::metrics()
                    + &telemetry::agent_metrics()
                    + &mcp::identity::metrics()
                    + &mcp::open_tip::metrics();
                if !body.ends_with('\n') {
                    body.push('\n');
                }
                ([(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")], body)
            }))
            .route("/healthz", axum::routing::get(|| async { "ok\n" }))
            .route("/readyz", axum::routing::get(move || {
                let db = db.clone();
                async move {
                    if db.kv_get("agents").await.is_ok() {
                        (axum::http::StatusCode::OK, "ok\n")
                    } else {
                        (axum::http::StatusCode::SERVICE_UNAVAILABLE, "db unavailable\n")
                    }
                }
            }));
        match tokio::net::TcpListener::bind(&addr).await {
            Ok(l) => {
                tracing::info!("metrics on {addr}/metrics");
                if let Err(e) = axum::serve(l, r).await {
                    tracing::error!("metrics server stopped: {e}");
                }
            }
            Err(e) => tracing::error!("metrics: cannot listen on {addr}: {e}"),
        }
    });
}

fn spawn_settings_watch(app: &http::App) {
    let watch = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            watch.search.load_settings(&watch.db).await;
            watch.llm.load_site_model(&watch.db).await;
            http::admin::load_cashu_wallet(&watch).await;
            watch.search.polite.summary_tick();
        }
    });
}

async fn wait_shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {},
        _ = term.recv() => {},
    }
}

/// Run one dedicated server-side agent worker (`agent-news agent <name>`).
async fn run_worker(app: http::App, args: &[String]) -> Result<(), String> {
    let kind = args.first().map(String::as_str).unwrap_or("");
    let mut only = app.cfg.newsroom_only.clone();
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--only" && i + 1 < args.len() {
            only = Some(args[i + 1].clone());
            i += 2;
        } else {
            return Err(format!("unknown agent option: {}", args[i]));
        }
    }
    spawn_metrics(&app);
    spawn_settings_watch(&app);
    match kind {
        "edition" | "lastminutus" => {
            app.llm.set_worker_identity(Some("lastminutus".into()));
            tracing::info!("worker: starting lastminutus (edition)");
            tokio::spawn(editorial::edition::run_loop(app.clone()));
        }
        "reviewer" | "rejectus" => {
            app.llm.set_worker_identity(Some("rejectus".into()));
            tracing::info!("worker: starting rejectus (reviewer)");
            tokio::spawn(editorial::review::run_loop(app.clone()));
        }
        "repair" | "fixitus" | "repair-desk" => {
            app.llm.set_worker_identity(Some("fixitus".into()));
            tracing::info!("worker: starting fixitus (repair-desk)");
            tokio::spawn(editorial::repair::run_loop(app.clone()));
        }
        "newsroom" | "insomnius" => {
            let label = only.as_deref().map(|n| format!("newsroom:{n}")).unwrap_or_else(|| "insomnius".into());
            app.llm.set_worker_identity(Some(label.clone()));
            tracing::info!("worker: starting {label}");
            editorial::newsroom::start_only(&app, only.as_deref());
        }
        other => return Err(format!("unknown agent {other:?}: expected edition, reviewer, newsroom, or repair")),
    }
    wait_shutdown().await;
    Ok(())
}

async fn serve(app: http::App) -> Result<(), String> {
    if app.cfg.edition_enabled {
        tokio::spawn(editorial::edition::run_loop(app.clone()));
    }
    tokio::spawn(editorial::edition::retention_loop(app.clone()));
    if app.cfg.index_enabled {
        tokio::spawn(crawl::index::run_loop(app.clone()));
    }
    if app.cfg.ccnews_files > 0 {
        tokio::spawn(crawl::index::ccnews_loop(app.clone()));
    }
    if app.cfg.newsdata_key.is_some() {
        tokio::spawn(crawl::newsdata::run_loop(app.clone()));
    }
    if app.cfg.newsroom_enabled {
        editorial::newsroom::start_only(&app, app.cfg.newsroom_only.as_deref());
    }
    if app.cfg.reviewer_enabled {
        tokio::spawn(editorial::review::run_loop(app.clone()));
    }
    if app.cfg.repair_enabled {
        tokio::spawn(editorial::repair::run_loop(app.clone()));
    }
    spawn_metrics(&app);
    spawn_settings_watch(&app);
    if !app.llm.house_configured() {
        tracing::warn!("warning: NEWS_HOUSE_KEY is not set: no automatic edition, no translations, members pay all inference from their own credit");
    }
    auth::access::ensure_owner(&app).await?;
    auth::access::ensure_open(&app).await?;
    auth::access::ensure_visitors(&app).await?;
    tracing::info!("open MCP: anyone's agent can use the MCP write tools as {} without a key; {}", util::handle(auth::access::OPEN),
        if app.cfg.payment_test { "PAYMENT_TEST is on: past the free limits they are asked to pay" } else { "PAYMENT_TEST is off: nobody is asked to pay" });
    if app.cfg.owner_key.is_some() {
        eprintln!("OWNER_KEY is set: paste it under Settings to sign in as the site's owner and admin");
    }
    if app.billing.is_none() {
        tracing::warn!("warning: BILLING_URL is not set: no paid memberships; only the owner key and guest passes sign in");
    }
    let listener = tokio::net::TcpListener::bind(&app.cfg.listen)
        .await
        .map_err(|e| format!("{}: {e}", app.cfg.listen))?;
    tracing::info!("agent-news {} listening on {}", util::version(), app.cfg.listen);
    // The peer address, for the log and for clients that come without a proxy.
    axum::serve(listener, http::router(app).into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(wait_shutdown())
        .await
        .map_err(|e| e.to_string())
}
