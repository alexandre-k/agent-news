//! Altera News: a balanced news service (README.md).
//!
//!   altera-news serve      web app + API (:8080), edition and retention loops
//!   altera-news migrate    apply the schema and exit
//!   altera-news edition    build one front page now
//!   altera-news trends     refresh the trends now
//!   altera-news version

mod agent;
mod app;
mod billing;
mod config;
mod db;
mod edition;
mod feeds;
mod llm;
mod lookup;
mod mcp;
mod pipeline;
mod rivals;
mod search;
mod session;
mod translate;
mod trends;
mod util;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Err(e) = rt.block_on(run(args)) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

async fn run(args: Vec<String>) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("serve");
    if cmd == "version" {
        println!("altera-news {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let cfg = config::Config::from_env()?;
    let db = db::Db::connect(&cfg.database_url, cfg.db_pool_size).await?;
    db.migrate().await?;
    let app = app::App::new(cfg, db)?;
    match cmd {
        "migrate" => Ok(()),
        "edition" => {
            let v = edition::run_once(&app).await?;
            println!("{v}");
            Ok(())
        }
        "trends" => {
            let v = trends::refresh(&app).await?;
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            Ok(())
        }
        "serve" => serve(app).await,
        other => Err(format!("unknown command {other}")),
    }
}

async fn serve(app: app::App) -> Result<(), String> {
    if app.cfg.edition_enabled {
        tokio::spawn(edition::run_loop(app.clone()));
    }
    tokio::spawn(edition::retention_loop(app.clone()));
    if !app.llm.house_configured() {
        eprintln!("warning: NEWS_HOUSE_KEY is not set: no automatic edition, no translations, members pay all inference from their own credit");
    }
    if app.billing.is_none() {
        eprintln!("warning: BILLING_URL is not set: reading only, no memberships");
    }
    let listener = tokio::net::TcpListener::bind(&app.cfg.listen)
        .await
        .map_err(|e| format!("{}: {e}", app.cfg.listen))?;
    eprintln!("altera-news listening on {}", app.cfg.listen);
    axum::serve(listener, app::router(app))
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
