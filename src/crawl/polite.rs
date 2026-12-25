//! Polite fetching adapter for Agent News: re-exports `gentle-crawl` and wires
//! it to the site's User-Agent, `robots.txt` token, and PostgreSQL [`DbStore`].

pub use gentle_crawl::{
    ACCEPT_ANY, ACCEPT_HTML, ACCEPT_RSS, FetchSettings, Kind, LANES, Polite, Store, StoreStats, StoredFetch, current_why, decode, why,
};

use gentle_crawl::BoxFuture;
use std::sync::Arc;

/// Construct a [`Polite`] client configured with Agent News' User-Agent and `robots.txt` token.
pub fn new_polite(line: Arc<crate::crawl::line::Line>) -> Polite {
    Polite::with_user_agent(
        line,
        format!("Mozilla/5.0 (compatible; AlteraNews/{}; +https://github.com/alexandre-k/agent-news)", crate::util::VERSION),
        "alteranews",
    )
}

/// PostgreSQL-backed [`Store`] implementation using `kv` (`fetch_settings`) and `fetch_cache`.
pub struct DbStore(pub crate::storage::Db);

impl Store for DbStore {
    fn settings(&self) -> BoxFuture<'_, Result<Option<FetchSettings>, String>> {
        Box::pin(async move {
            let row = self.0.kv_get("fetch_settings").await.map_err(|e| e.to_string())?;
            Ok(row.and_then(|(v, _)| serde_json::from_value::<FetchSettings>(v["settings"].clone()).ok()))
        })
    }

    fn set_settings<'a>(&'a self, settings: Option<&'a FetchSettings>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.0
                .kv_set("fetch_settings", &serde_json::json!({"settings": settings}), crate::now())
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn get<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Option<StoredFetch>, String>> {
        Box::pin(async move { self.0.fetch_cache_get(url).await.map_err(|e| e.to_string()) })
    }

    fn put<'a>(&'a self, url: &'a str, entry: &'a StoredFetch, size: usize) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move { self.0.fetch_cache_put(url, entry, size as i32).await.map_err(|e| e.to_string()) })
    }

    fn prune(&self, before: i64) -> BoxFuture<'_, Result<u64, String>> {
        Box::pin(async move { self.0.fetch_cache_prune(before).await.map_err(|e| e.to_string()) })
    }

    fn stats(&self) -> BoxFuture<'_, Result<StoreStats, String>> {
        Box::pin(async move {
            let (n, size, disk, oldest) = self.0.fetch_cache_stats().await.map_err(|e| e.to_string())?;
            Ok(StoreStats { answers: n.max(0) as u64, unzipped_bytes: size.max(0) as u64, stored_bytes: disk.max(0) as u64, oldest })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crawl::line::Line;
    use std::time::Duration;

    /// What was read is kept in the database (gzipped) and read from there by a
    /// pod that never fetched it; copies older than `store_days` are deleted.
    #[tokio::test]
    async fn kept_in_the_database() {
        let _serial = crate::storage::pg_tests::SERIAL.lock().await;
        let Some(db) = crate::storage::pg_tests::db().await else { return };
        use std::sync::atomic::{AtomicUsize, Ordering};
        static HITS: AtomicUsize = AtomicUsize::new(0);
        let app = axum::Router::new()
            .route("/robots.txt", axum::routing::get(|| async { "" }))
            .route("/story", axum::routing::get(|| async { HITS.fetch_add(1, Ordering::SeqCst); ([("content-type", "text/html")], "<title>Kept</title>".repeat(50)) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let url = reqwest::Url::parse(&format!("http://{addr}/story")).unwrap();
        let http = reqwest::Client::new();
        let mut s = FetchSettings::default();
        (s.lanes.get_mut("sites").unwrap().min_delay, s.lanes.get_mut("sites").unwrap().max_delay) = (0.0, 0.0);
        let s = s.clean();

        let one = new_polite(Arc::new(Line::new(1.0)));
        one.set_store(Arc::new(DbStore(db.clone())));
        one.set_settings(s.clone());
        one.get(&http, url.clone(), 100_000, ACCEPT_HTML, Kind::Page).await.unwrap();
        // The database write runs in the background.
        for _ in 0..50 {
            if db.fetch_cache_get(url.as_str()).await.unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let row = db.fetch_cache_get(url.as_str()).await.unwrap().expect("kept");
        assert!(row.body.len() < 950, "gzipped: {} bytes", row.body.len());

        let two = new_polite(Arc::new(Line::new(1.0)));
        two.set_store(Arc::new(DbStore(db.clone())));
        two.set_settings(s);
        let again = two.get(&http, url.clone(), 100_000, ACCEPT_HTML, Kind::Page).await.unwrap();
        assert_eq!(again.body.as_str(), "<title>Kept</title>".repeat(50));
        assert_eq!(HITS.load(Ordering::SeqCst), 1, "read from the database, not fetched again");

        db.fetch_cache_put(url.as_str(), &crate::storage::CachedFetch { fetched: crate::now() - 31 * 86_400, ..row }, 950).await.unwrap();
        two.prune().await;
        assert!(db.fetch_cache_get(url.as_str()).await.unwrap().is_none(), "older than 30 days: deleted");
    }
}
