//! Stories, editions, translations, and generic key-value entries.

use super::{Db, NewStory, Result, StoryRow, e, story_row};
use serde_json::{Value, json};

const STORY_COLS: &str = "id, kind, topic, trend, data, sig, created, kept_until, archived";

impl Db {
    // ── stories ────────────────────────────────────────────────────────────────

    pub async fn insert_story(&self, s: NewStory<'_>, now: i64, keep_secs: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let data = crate::util::no_nul(s.data);
        let sig = crate::util::sig(&data);
        c.execute(
            "INSERT INTO stories (id, kind, topic, trend, skey, title, data, sig, by_subject, created, kept_until)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)
             ON CONFLICT (id) DO UPDATE SET data = EXCLUDED.data, sig = EXCLUDED.sig,
               title = EXCLUDED.title, topic = EXCLUDED.topic, trend = EXCLUDED.trend,
               archived = NULL, kept_until = GREATEST(stories.kept_until, EXCLUDED.kept_until)",
            &[
                &s.id, &s.kind, &s.topic, &s.trend, &s.skey, &s.title, &*data, &sig, &s.by,
                &now, &(now + keep_secs),
            ],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Replace a story's analysis with a fresh build (an admin refreshed its
    /// sources). Its id, kind, readers' additions and comments stay.
    pub async fn replace_story_data(&self, id: &str, title: &str, topic: &str, data: &Value) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let data = crate::util::no_nul(data);
        let sig = crate::util::sig(&data);
        c.execute("UPDATE stories SET data = $2, sig = $3, title = $4, topic = $5 WHERE id = $1", &[&id, &*data, &sig, &title, &topic]).await.map_err(e)?;
        Ok(())
    }

    pub async fn story(&self, id: &str) -> Result<Option<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(&format!("SELECT {STORY_COLS} FROM stories WHERE id = $1"), &[&id])
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(story_row))
    }

    /// A story's topic (category) and title, for lightweight attribution.
    pub async fn story_brief(&self, id: &str) -> Result<Option<(String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT topic, title FROM stories WHERE id = $1", &[&id])
            .await
            .map_err(e)?;
        Ok(r.map(|row| (row.get(0), row.get(1))))
    }

    /// A recent live story built from the same link or headline, to avoid rebuilding it.
    pub async fn story_by_skey(&self, skey: &str, since: i64) -> Result<Option<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE skey = $1 AND skey <> '' AND created >= $2
                     AND archived IS NULL ORDER BY created DESC LIMIT 1"
                ),
                &[&skey, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(story_row))
    }

    /// Every story not archived, newest first: its id only.
    pub async fn live_story_ids(&self) -> Result<Vec<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c.query("SELECT id FROM stories WHERE archived IS NULL ORDER BY created DESC", &[]).await.map_err(e)?;
        Ok(rows.iter().map(|r| r.get(0)).collect())
    }

    pub async fn stories_by_ids(&self, ids: &[String]) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!("SELECT {STORY_COLS} FROM stories WHERE id = ANY($1) AND archived IS NULL"),
                &[&ids],
            )
            .await
            .map_err(e)?;
        let mut v: Vec<StoryRow> = rows.iter().map(story_row).collect();
        v.sort_by_key(|s| ids.iter().position(|i| *i == s.id).unwrap_or(usize::MAX));
        Ok(v)
    }

    /// Live stories, newest first, filtered by kind / topic / trend ("" = any).
    pub async fn list(
        &self,
        kind: &str,
        topic: &str,
        trend: &str,
        limit: i64,
        before: i64,
    ) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NULL
                     AND ($1 = '' OR kind = $1) AND ($2 = '' OR topic = $2) AND ($3 = '' OR trend = $3)
                     AND created < $4 ORDER BY created DESC LIMIT $5"
                ),
                &[&kind, &topic, &trend, &before, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// Live stories whose headline contains every word of `q`, newest first.
    pub async fn search(&self, q: &str, limit: i64) -> Result<Vec<StoryRow>> {
        let words: Vec<String> = q
            .split_whitespace()
            .take(6)
            .map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NULL
                     AND (title || ' ' || COALESCE(data->>'dek', '')) ILIKE ALL($1::TEXT[]) ORDER BY created DESC LIMIT $2"
                ),
                &[&words, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// Live stories whose analysis mentions any of `words`, those with the most of
    /// them first, then the newest: the candidates for a claim check (claims.rs).
    pub async fn mentioning(&self, words: &[String], limit: i64) -> Result<Vec<StoryRow>> {
        let pats: Vec<String> = words
            .iter()
            .map(|w| format!("%{}%", w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")))
            .collect();
        if pats.is_empty() {
            return Ok(vec![]);
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!("SELECT {STORY_COLS} FROM stories WHERE archived IS NULL AND data::text ILIKE ANY($1::TEXT[]) ORDER BY (SELECT count(*) FROM unnest($1::TEXT[]) AS p(w) WHERE data::text ILIKE p.w) DESC, created DESC LIMIT $2"),
                &[&pats, &limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    pub async fn archived(&self, limit: i64) -> Result<Vec<StoryRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                &format!(
                    "SELECT {STORY_COLS} FROM stories WHERE archived IS NOT NULL ORDER BY archived DESC LIMIT $1"
                ),
                &[&limit],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(story_row).collect())
    }

    /// A member keeps an archived (or ageing) story for another retention period.
    pub async fn recover(&self, id: &str, until: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "UPDATE stories SET archived = NULL, kept_until = GREATEST(kept_until, $2) WHERE id = $1",
                &[&id, &until],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    // ── editions, trends, misc state ───────────────────────────────────────────

    pub async fn add_edition(&self, label: &str, ids: &[String], now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO editions (created, label, ids) VALUES ($1, $2, $3) RETURNING id",
                &[&now, &label, &json!(ids)],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    /// The stories of an edition that is still being built.
    pub async fn set_edition_ids(&self, id: i64, ids: &[String]) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE editions SET ids = $2 WHERE id = $1", &[&id, &json!(ids)]).await.map_err(e)?;
        Ok(())
    }

    pub async fn latest_edition(&self) -> Result<Option<(i64, String, Vec<String>)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT created, label, ids FROM editions ORDER BY id DESC LIMIT 1", &[])
            .await
            .map_err(e)?;
        Ok(r.map(|r| {
            let ids: Value = r.get(2);
            (
                r.get(0),
                r.get(1),
                ids.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect(),
            )
        }))
    }


    pub async fn kv_get(&self, k: &str) -> Result<Option<(Value, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT v, updated FROM kv WHERE k = $1", &[&k])
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1))))
    }

    pub async fn kv_set(&self, k: &str, v: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO kv (k, v, updated) VALUES ($1, $2, $3)
             ON CONFLICT (k) DO UPDATE SET v = EXCLUDED.v, updated = EXCLUDED.updated",
            &[&k, v, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Keep `v` under `k` only if nothing is there yet (a published translation is
    /// kept, never replaced). Whether it was added.
    pub async fn kv_add(&self, k: &str, v: &Value, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c.execute("INSERT INTO kv (k, v, updated) VALUES ($1, $2, $3) ON CONFLICT (k) DO NOTHING", &[&k, v, &now]).await.map_err(e)?;
        Ok(n == 1)
    }

    pub async fn kv_del(&self, k: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM kv WHERE k = $1", &[&k]).await.map_err(e)?;
        Ok(())
    }


    // ── translations ───────────────────────────────────────────────────────────

    pub async fn translation(&self, id: &str, lang: &str) -> Result<Option<(String, String, Option<Value>, i64)>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(
                "SELECT sig, status, data, updated FROM translations WHERE story_id = $1 AND lang = $2",
                &[&id, &lang],
            )
            .await
            .map_err(e)?;
        Ok(r.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))))
    }

    /// Translated headline and summary of several stories in one language.
    pub async fn translated_heads(&self, ids: &[String], lang: &str) -> Result<std::collections::HashMap<String, (String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT t.story_id, COALESCE(t.data->>'title', ''), COALESCE(t.data->>'dek', '')
                 FROM translations t JOIN stories s ON s.id = t.story_id
                 WHERE t.story_id = ANY($1) AND t.lang = $2 AND t.status = 'done' AND t.sig = s.sig",
                &[&ids, &lang],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2)))).collect())
    }

    /// A reader's translation ("done", or "partial" with data.trDone), kept unless
    /// one is already done for this version.
    pub async fn put_translation(&self, id: &str, lang: &str, sig: &str, data: &Value, status: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute(
                "INSERT INTO translations (story_id, lang, sig, status, data, updated) VALUES ($1,$2,$3,$6,$4,$5)
                 ON CONFLICT (story_id, lang) DO UPDATE SET sig = EXCLUDED.sig, status = EXCLUDED.status, data = EXCLUDED.data,
                   updated = EXCLUDED.updated
                 WHERE translations.sig <> EXCLUDED.sig OR translations.status <> 'done'",
                &[&id, &lang, &sig, data, &now, &status],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn claim_translation(&self, id: &str, lang: &str, sig: &str, now: i64) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        // A pending claim older than 15 minutes is considered lost (pod restart).
        let n = c
            .execute(
                "INSERT INTO translations (story_id, lang, sig, status, updated) VALUES ($1,$2,$3,'pending',$4)
                 ON CONFLICT (story_id, lang) DO UPDATE SET sig = EXCLUDED.sig, status = 'pending',
                   updated = EXCLUDED.updated, data = NULL
                 WHERE translations.sig <> EXCLUDED.sig
                    OR translations.status = 'failed' AND translations.updated < $4::BIGINT - 300
                    OR translations.status = 'pending' AND translations.updated < $4::BIGINT - 900",
                &[&id, &lang, &sig, &now],
            )
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    pub async fn finish_translation(&self, id: &str, lang: &str, sig: &str, data: Option<&Value>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = match data {
            Some(d) if d.get("trDone").is_some() => "partial",
            Some(_) => "done",
            None => "failed",
        };
        c.execute(
            "UPDATE translations SET status = $4, data = $5, updated = $6
             WHERE story_id = $1 AND lang = $2 AND sig = $3",
            &[&id, &lang, &sig, &status, &data, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

}
