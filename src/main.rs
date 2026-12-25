#![recursion_limit = "256"]
//! Agent News: a balanced news service (README.md).
//!
//!   altera-news serve      web app + API (:8080), edition and retention loops
//!   altera-news migrate    apply the schema and exit
//!   altera-news edition    build one front page now
//!   altera-news trends     refresh the trends now
//!   altera-news index      read the outlets' feeds that are due now, show the index
//!   altera-news ccnews [n] import the n newest CC-NEWS files (about 1 GB each)
//!   altera-news relations  where the country rivalries come from, pairs to review
//!   altera-news relabel [--apply] [STORY_ID...]
//!                          sources whose country or rival mark is wrong by today's rules
//!   altera-news refresh STORY_ID...
//!                          search again and rebuild these stories, one after another,
//!                          on the house key (the same as an admin's refresh)
//!   altera-news compare "keywords" [--country NAME]
//!                          one query in every language through every search option
//!   altera-news admin code | list | remove HANDLE
//!   altera-news pass new DAYS [LABEL] | list | revoke LABEL_OR_HANDLE
//!                          guest passes: sign-ins without a billing account
//!   altera-news version

mod access;
mod activity;
mod agent;
mod app;
mod builds;
mod citations;
mod claims;
mod backends;
mod billing;
mod bots;
mod newsroom;
mod review;
mod rhetoric;
mod config;
mod db;
mod edition;
mod feeds;
mod guard;
mod identity;
mod inbound;
mod index;
mod line;
mod llm;
mod lookup;
mod mcp;
mod newsdata;
mod oauth;
mod page;
mod partners;
mod pipeline;
mod polite;
mod qlog;
mod rivals;
mod search;
mod signals;
mod session;
mod telemetry;
mod tools;
mod synth;
mod translate;
mod trends;
mod util;
mod x402;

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
        println!("altera-news {}", util::version());
        return Ok(());
    }
    let cfg = config::Config::from_env()?;
    let db = db::Db::connect(&cfg.database_url, cfg.db_pool_size).await?;
    db.migrate().await?;
    let app = app::App::new(cfg, db)?;
    app.search.load_settings(&app.db).await;
    app.llm.load_site_model(&app.db).await;
    match cmd {
        "migrate" => Ok(()),
        "edition" => {
            let v = match edition::run_once(&app).await {
                Err(e) if e == "another edition is running" => edition::follow(&app).await?,
                r => r?,
            };
            println!("{v}");
            Ok(())
        }
        "trends" => {
            let v = trends::refresh(&app).await?;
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
        "pass" => access::cli(&app, &args[1..]).await,
        "serve" => serve(app).await,
        other => Err(format!("unknown command {other}")),
    }
}

async fn serve(app: app::App) -> Result<(), String> {
    if app.cfg.edition_enabled {
        tokio::spawn(edition::run_loop(app.clone()));
    }
    tokio::spawn(edition::retention_loop(app.clone()));
    if app.cfg.index_enabled {
        tokio::spawn(index::run_loop(app.clone()));
    }
    if app.cfg.ccnews_files > 0 {
        tokio::spawn(index::ccnews_loop(app.clone()));
    }
    if app.cfg.newsdata_key.is_some() {
        tokio::spawn(newsdata::run_loop(app.clone()));
    }
    crate::newsroom::start(&app);
    if !app.cfg.metrics_addr.is_empty() {
        let addr = app.cfg.metrics_addr.clone();
        tokio::spawn(async move {
            // Prometheus metrics on a port of their own, never the public one.
            let r = axum::Router::new().route("/metrics", axum::routing::get(|| async {
                ([(axum::http::header::CONTENT_TYPE, "text/plain; version=0.0.4")], crate::newsroom::metrics() + &crate::identity::metrics())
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
    // Follow what an admin saves, on every pod, within a minute.
    let watch = app.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            watch.search.load_settings(&watch.db).await;
            watch.llm.load_site_model(&watch.db).await;
            watch.search.polite.summary_tick();
        }
    });
    if !app.llm.house_configured() {
        tracing::warn!("warning: NEWS_HOUSE_KEY is not set: no automatic edition, no translations, members pay all inference from their own credit");
    }
    access::ensure_owner(&app).await?;
    access::ensure_open(&app).await?;
    access::ensure_visitors(&app).await?;
    if let Some(until) = app.cfg.mcp_open_until.filter(|_| access::open_now(&app)) {
        tracing::warn!("MCP_OPEN_UNTIL: {}, anyone's agent can use the MCP write tools as {} without a key", access::open_until_text(until), util::handle(access::OPEN));
    }
    if app.cfg.owner_key.is_some() {
        eprintln!("OWNER_KEY is set: paste it under Settings to sign in as the site's owner and admin");
    }
    if app.billing.is_none() {
        tracing::warn!("warning: BILLING_URL is not set: no paid memberships; only the owner key and guest passes sign in");
    }
    let listener = tokio::net::TcpListener::bind(&app.cfg.listen)
        .await
        .map_err(|e| format!("{}: {e}", app.cfg.listen))?;
    tracing::info!("altera-news {} listening on {}", util::version(), app.cfg.listen);
    // The peer address, for the log and for clients that come without a proxy.
    axum::serve(listener, app::router(app).into_make_service_with_connect_info::<std::net::SocketAddr>())
        .with_graceful_shutdown(async {
            let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = term.recv() => {},
            }
        })
        .await
        .map_err(|e| e.to_string())
}
