//! Persistent fetch cache, local news index, outlet feeds, and summary counts.

use super::{CachedFetch, Db, Result, e};
use serde_json::{Value, json};

impl Db {
    // ── fetch cache ──────────────────────────────────────────────────────────────

    pub async fn fetch_cache_get(&self, url: &str) -> Result<Option<CachedFetch>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT final_url, content_type, etag, modified, body, fetched FROM fetch_cache WHERE url = $1", &[&url])
            .await
            .map_err(e)?;
        Ok(r.map(|r| CachedFetch { final_url: r.get(0), content_type: r.get(1), etag: r.get(2), modified: r.get(3), body: r.get(4), fetched: r.get(5) }))
    }

    /// `size` is the unzipped size, for the admin page.
    pub async fn fetch_cache_put(&self, url: &str, f: &CachedFetch, size: i32) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO fetch_cache (url, final_url, content_type, etag, modified, body, size, fetched)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (url) DO UPDATE SET final_url = EXCLUDED.final_url, content_type = EXCLUDED.content_type,
               etag = EXCLUDED.etag, modified = EXCLUDED.modified, body = EXCLUDED.body, size = EXCLUDED.size, fetched = EXCLUDED.fetched",
            &[&url, &f.final_url, &f.content_type, &f.etag, &f.modified, &f.body, &size, &f.fetched],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Delete what was fetched before `before`; returns how many.
    pub async fn fetch_cache_prune(&self, before: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM fetch_cache WHERE fetched < $1", &[&before]).await.map_err(e)
    }

    /// (answers kept, their size unzipped, their size stored, oldest fetch).
    pub async fn fetch_cache_stats(&self) -> Result<(i64, i64, i64, Option<i64>)> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one("SELECT COUNT(*), COALESCE(SUM(size), 0)::BIGINT, COALESCE(SUM(octet_length(body)), 0)::BIGINT, MIN(fetched) FROM fetch_cache", &[])
            .await
            .map_err(e)?;
        Ok((r.get(0), r.get(1), r.get(2), r.get(3)))
    }


    // ── local news index ───────────────────────────────────────────────────────

    /// Feed state per outlet home page: (feed, next_at, fails).
    pub async fn outlet_feeds(&self) -> Result<std::collections::HashMap<String, (Option<String>, i64, i32)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT home, feed, next_at, fails FROM outlet_feeds", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect())
    }

    /// The outlets whose feed was read since then, by their home page.
    pub async fn outlets_read_since(&self, since: i64) -> Result<std::collections::HashSet<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT home FROM outlet_feeds WHERE ok_at >= $1 AND fails = 0", &[&since]).await.map_err(e)?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    /// Record one read of an outlet. A failure keeps the last known feed.
    pub async fn outlet_result(&self, home: &str, feed: Option<&str>, error: &str, items: i32, now: i64, next_at: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let ok = error.is_empty();
        c.execute(
            "INSERT INTO outlet_feeds (home, feed, ok_at, fails, next_at, error, items)
             VALUES ($1, $2, CASE WHEN $3 THEN $4::bigint END, CASE WHEN $3 THEN 0 ELSE 1 END, $5, $6, $7)
             ON CONFLICT (home) DO UPDATE SET
                feed = COALESCE(EXCLUDED.feed, outlet_feeds.feed),
                ok_at = COALESCE(EXCLUDED.ok_at, outlet_feeds.ok_at),
                fails = CASE WHEN $3 THEN 0 ELSE outlet_feeds.fails + 1 END,
                next_at = EXCLUDED.next_at, error = EXCLUDED.error,
                items = CASE WHEN $3 THEN EXCLUDED.items ELSE outlet_feeds.items END",
            &[&home, &feed, &ok, &now, &next_at, &error, &items],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Store headlines; ones already known are left as they are. Returns how many were new.
    pub async fn insert_items(&self, items: &[crate::crawl::index::NewsItem]) -> Result<u64> {
        if items.is_empty() {
            return Ok(0);
        }
        let col = |f: fn(&crate::crawl::index::NewsItem) -> String| items.iter().map(f).collect::<Vec<String>>();
        let (url, source, country, lang, title, summary, via) = (
            col(|i| i.url.clone()),
            col(|i| i.source.clone()),
            col(|i| i.country.clone()),
            col(|i| i.lang.clone()),
            col(|i| i.title.clone()),
            col(|i| i.summary.clone()),
            col(|i| i.via.clone()),
        );
        let published: Vec<i64> = items.iter().map(|i| i.published).collect();
        let seen: Vec<i64> = items.iter().map(|i| i.seen).collect();
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO news_items (url, source, country, lang, title, summary, published, seen, via)
             SELECT * FROM UNNEST($1::TEXT[], $2::TEXT[], $3::TEXT[], $4::TEXT[], $5::TEXT[], $6::TEXT[], $7::BIGINT[], $8::BIGINT[], $9::TEXT[])
             ON CONFLICT (url) DO NOTHING",
            &[&url, &source, &country, &lang, &title, &summary, &published, &seen, &via],
        )
        .await
        .map_err(e)
    }

    /// Headlines matching a parsed query (see index::sql_for), best first.
    pub async fn search_items(&self, sql: &str, params: &[Box<dyn tokio_postgres::types::ToSql + Sync + Send>]) -> Result<Vec<crate::crawl::index::NewsItem>> {
        let c = self.pool.get().await.map_err(e)?;
        let p: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = params.iter().map(|b| b.as_ref() as &(dyn tokio_postgres::types::ToSql + Sync)).collect();
        let rows = c.query(sql, &p).await.map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| crate::crawl::index::NewsItem {
                url: r.get("url"),
                source: r.get("source"),
                country: r.get("country"),
                lang: r.get("lang"),
                title: r.get("title"),
                summary: r.get("summary"),
                published: r.get("published"),
                seen: r.get("seen"),
                via: r.get("via"),
            })
            .collect())
    }

    /// Newest headlines, optionally in one language: edition candidates.
    pub async fn prune_items(&self, before: i64) -> Result<u64> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM news_items WHERE published < $1", &[&before]).await.map_err(e)
    }

    pub async fn index_stats(&self, now: i64) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT (SELECT COUNT(*) FROM news_items),
                        (SELECT COUNT(*) FROM news_items WHERE published >= $1),
                        (SELECT COALESCE(MAX(published), 0) FROM news_items),
                        (SELECT COUNT(*) FROM outlet_feeds WHERE fails = 0 AND ok_at IS NOT NULL),
                        (SELECT COUNT(*) FROM outlet_feeds WHERE fails > 0)",
                &[&(now - 86_400)],
            )
            .await
            .map_err(e)?;
        let langs = c
            .query("SELECT lang, COUNT(*) FROM news_items WHERE published >= $1 GROUP BY lang ORDER BY 2 DESC LIMIT 40", &[&(now - 86_400)])
            .await
            .map_err(e)?;
        let by_lang: serde_json::Map<String, Value> = langs.iter().map(|r| (r.get::<_, String>(0), json!(r.get::<_, i64>(1)))).collect();
        Ok(json!({
            "items": r.get::<_, i64>(0),
            "lastDay": r.get::<_, i64>(1),
            "newest": r.get::<_, i64>(2),
            "outletsOk": r.get::<_, i64>(3),
            "outletsFailing": r.get::<_, i64>(4),
            "lastDayByLanguage": by_lang,
        }))
    }

    /// Outlets whose feed fails, most failures first: what to fix in the outlet-origins list.
    pub async fn failing_outlets(&self, limit: i64) -> Result<Vec<(String, i32, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT home, fails, error FROM outlet_feeds WHERE fails > 0 ORDER BY fails DESC, home LIMIT $1", &[&limit])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect())
    }

    pub async fn counts(&self) -> Result<Value> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT (SELECT COUNT(*) FROM stories WHERE archived IS NULL),
                        (SELECT COUNT(*) FROM stories WHERE archived IS NOT NULL),
                        (SELECT COUNT(*) FROM comments),
                        (SELECT COUNT(*) FROM members WHERE paid_until > $1)",
                &[&crate::now()],
            )
            .await
            .map_err(e)?;
        Ok(json!({
            "stories": r.get::<_, i64>(0),
            "archived": r.get::<_, i64>(1),
            "comments": r.get::<_, i64>(2),
            "members": r.get::<_, i64>(3),
        }))
    }
}
