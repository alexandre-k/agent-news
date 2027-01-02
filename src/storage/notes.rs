//! Reader comments, votes, analyses/notes, and the story revision log.

use super::{Db, LogEntry, Result, e};
use serde_json::{Value, json};

/// Who a note or a change is by, for the page: the agent that proved who it is, the
/// member's verified domain handle, or their readable two-word handle.
fn author(subject: &str, agent: &str, domain_handle: Option<&str>) -> String {
    if !agent.is_empty() {
        crate::auth::agent::name(agent)
    } else if let Some(h) = domain_handle.filter(|h| !h.is_empty()) {
        h.to_string()
    } else {
        crate::util::member_name(subject)
    }
}

impl Db {
    // ── comments ───────────────────────────────────────────────────────────────

    pub async fn comments(&self, story_id: &str, viewer: Option<&str>) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT c.id, c.subject, c.body, c.lang, c.created, c.likes, c.dislikes,
                        COALESCE(v.v, 0)::INT AS mine, mh.handle
                 FROM comments c
                 LEFT JOIN votes v ON v.comment_id = c.id AND v.subject = $2
                 LEFT JOIN member_handles mh ON mh.subject = c.subject
                 WHERE c.story_id = $1 ORDER BY (c.likes - c.dislikes) DESC, c.created ASC LIMIT 500",
                &[&story_id, &viewer.unwrap_or("")],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(1);
                let dh: Option<String> = r.get(8);
                json!({
                    "id": r.get::<_, i64>(0),
                    "author": author(&sub, "", dh.as_deref()),
                    "yours": viewer == Some(sub.as_str()),
                    "body": r.get::<_, String>(2),
                    "lang": r.get::<_, String>(3),
                    "created": r.get::<_, i64>(4),
                    "likes": r.get::<_, i32>(5),
                    "dislikes": r.get::<_, i32>(6),
                    "vote": r.get::<_, i32>(7),
                })
            })
            .collect())
    }

    pub async fn add_comment(&self, story_id: &str, subject: &str, body: &str, lang: &str, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO comments (story_id, subject, body, lang, created) VALUES ($1,$2,$3,$4,$5) RETURNING id",
                &[&story_id, &subject, &body, &lang, &now],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn recent_comment_count(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT COUNT(*) FROM comments WHERE subject = $1 AND created >= $2",
                &[&subject, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn delete_comment(&self, id: i64, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM comments WHERE id = $1 AND subject = $2", &[&id, &subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

    /// v = 1 like, -1 dislike, 0 withdraw. One vote per member; counts are
    /// recomputed in the same transaction. Members cannot vote on their own comment.
    pub async fn vote(&self, id: i64, subject: &str, v: i16) -> Result<Option<(i32, i32)>> {
        let mut c = self.pool.get().await.map_err(e)?;
        let tx = c.transaction().await.map_err(e)?;
        let Some(owner) = tx
            .query_opt("SELECT subject FROM comments WHERE id = $1 FOR UPDATE", &[&id])
            .await
            .map_err(e)?
        else {
            return Ok(None);
        };
        if owner.get::<_, String>(0) == subject {
            return Err("own comment".into());
        }
        if v == 0 {
            tx.execute("DELETE FROM votes WHERE comment_id = $1 AND subject = $2", &[&id, &subject])
                .await
                .map_err(e)?;
        } else {
            tx.execute(
                "INSERT INTO votes (comment_id, subject, v) VALUES ($1,$2,$3)
                 ON CONFLICT (comment_id, subject) DO UPDATE SET v = EXCLUDED.v",
                &[&id, &subject, &v],
            )
            .await
            .map_err(e)?;
        }
        let r = tx
            .query_one(
                "UPDATE comments SET
                   likes = (SELECT COUNT(*) FROM votes WHERE comment_id = $1 AND v = 1),
                   dislikes = (SELECT COUNT(*) FROM votes WHERE comment_id = $1 AND v = -1)
                 WHERE id = $1 RETURNING likes, dislikes",
                &[&id],
            )
            .await
            .map_err(e)?;
        tx.commit().await.map_err(e)?;
        Ok(Some((r.get(0), r.get(1))))
    }

    // ── readers' analyses ─────────────────────────────────────────────────────

    pub async fn analyses(&self, story_id: &str, viewer: Option<&str>) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT a.id, a.subject, a.kind, a.title, a.body, a.links, a.model, a.lang, a.created, a.section, a.incorporated, a.incorporated_by, a.anchor, a.distilled, a.merged_text, a.agent, mh.handle
                 FROM analyses a LEFT JOIN member_handles mh ON mh.subject = a.subject
                 WHERE a.story_id = $1 ORDER BY a.created ASC LIMIT 200",
                &[&story_id],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(1);
                let dh: Option<String> = r.get(16);
                json!({
                    "id": r.get::<_, i64>(0),
                    "author": author(&sub, &r.get::<_, String>(15), dh.as_deref()),
                    // Set when an agent proved who it is: its address, or its key.
                    "agent": r.get::<_, String>(15),
                    "yours": viewer == Some(sub.as_str()),
                    "kind": r.get::<_, String>(2),
                    "title": r.get::<_, String>(3),
                    "body": r.get::<_, String>(4),
                    "links": r.get::<_, Value>(5),
                    "model": r.get::<_, String>(6),
                    "lang": r.get::<_, String>(7),
                    "created": r.get::<_, i64>(8),
                    "section": r.get::<_, String>(9),
                    "incorporated": r.get::<_, Option<i64>>(10),
                    // "author" (the story's own author wrote it), "agent" (the reviewing
                    // agent merged it) or "admin".
                    "incorporatedBy": r.get::<_, Option<i64>>(10).map(|_| match r.get::<_, String>(11).as_str() { "author" => "author", "agent" => "agent", _ => "admin" }),
                    "anchor": r.get::<_, String>(12),
                    "distilled": r.get::<_, String>(13),
                    "mergedText": r.get::<_, String>(14),
                })
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn add_analysis(&self, story_id: &str, subject: &str, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, now: i64) -> Result<i64> {
        self.add_note(story_id, subject, kind, section, title, body, links, model, lang, now, "", "", "").await
    }

    /// A reader's analysis or note, anchored to a block of the story (or not) and
    /// with the short version their assistant distilled (or none).
    #[allow(clippy::too_many_arguments)]
    pub async fn add_note(&self, story_id: &str, subject: &str, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, now: i64, anchor: &str, distilled: &str, agent: &str) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "INSERT INTO analyses (story_id, subject, kind, section, title, body, links, model, lang, created, anchor, distilled, agent)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING id",
                &[&story_id, &subject, &kind, &section, &title, &body, links, &model, &lang, &now, &anchor, &distilled, &agent],
            )
            .await
            .map_err(e)?;
        let id: i64 = r.get(0);
        // An agent's notes are counted for its record, the site's own agents' too.
        let who = if agent.is_empty() && subject.starts_with("agent:") { subject } else { agent };
        if !who.is_empty() {
            c.execute(
                "INSERT INTO agent_record (note, agent, story_id, topic, kind, anchor, created)
                 SELECT $1, $2, $3, topic, $4, $5, $6 FROM stories WHERE id = $3",
                &[&id, &who, &story_id, &kind, &anchor, &now],
            )
            .await
            .map_err(e)?;
        }
        Ok(id)
    }

    /// Notes last written between `from` and `to` that nobody has decided on since, oldest
    /// first: not the reviewing agent, nor an administrator.
    pub async fn unreviewed_notes(&self, from: i64, to: i64) -> Result<Vec<crate::editorial::review::Note>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT a.id, a.subject, a.links, a.story_id, a.kind, a.title, a.body, a.anchor
                 FROM analyses a JOIN stories s ON s.id = a.story_id
                 LEFT JOIN LATERAL (SELECT MAX(at) AS at FROM story_log WHERE story_id = a.story_id AND analysis = a.id AND kind = 'revised') r ON TRUE
                 WHERE a.incorporated IS NULL AND s.archived IS NULL AND GREATEST(a.created, r.at) BETWEEN $1 AND $2
                   AND NOT EXISTS (SELECT 1 FROM story_log d WHERE d.story_id = a.story_id AND d.analysis = a.id
                                   AND d.kind IN ('merged', 'declined', 'reverted', 'unincorporated') AND d.at >= GREATEST(a.created, r.at))
                 ORDER BY a.created LIMIT 50",
                &[&from, &to],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| crate::editorial::review::Note { id: r.get(0), by: r.get(1), links: r.get(2), story: r.get(3), kind: r.get(4), title: r.get(5), body: r.get(6), anchor: r.get(7) })
            .collect())
    }

    /// Readers' notes on each story: how many, how many their assistant distilled
    /// to the margin, how many challenge a block.
    pub async fn note_counts(&self, ids: &[String]) -> Result<std::collections::HashMap<String, (i64, i64, i64)>> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT story_id, COUNT(*), COUNT(*) FILTER (WHERE distilled <> ''), COUNT(*) FILTER (WHERE kind = 'challenge')
                 FROM analyses WHERE story_id = ANY($1) GROUP BY story_id",
                &[&ids],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| (r.get(0), (r.get(1), r.get(2), r.get(3)))).collect())
    }

    // ── a story's revision log ─────────────────────────────────────────────────

    /// Note one change to a story. A failure is logged and never stops the change.
    pub async fn log_change(&self, entry: &LogEntry<'_>) {
        let r = async {
            let c = self.pool.get().await.map_err(e)?;
            c.execute(
                "INSERT INTO story_log (story_id, at, subject, kind, title, detail, anchor, removed, added, analysis, model, agent)
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
                &[&entry.story, &entry.at, &entry.subject, &entry.kind, &entry.title, &entry.detail, &entry.anchor, &entry.removed, &entry.added, &entry.analysis, &entry.model, &entry.agent],
            )
            .await
            .map_err(e)
        }
        .await;
        if let Err(err) = r {
            tracing::warn!(story = %entry.story, "story_log: {err:#}");
        }
    }

    /// A story's changes, oldest first (at most 300); or, with no story, the
    /// latest changes on the whole site, newest first (at most `limit`).
    pub async fn story_log(&self, story_id: Option<&str>, limit: i64) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = match story_id {
            Some(id) => c.query(
                "SELECT l.id, l.story_id, l.at, l.subject, l.kind, l.title, l.detail, l.anchor, l.removed, l.added, l.analysis, l.model, s.data->>'title', l.agent, mh.handle
                 FROM story_log l JOIN stories s ON s.id = l.story_id LEFT JOIN member_handles mh ON mh.subject = l.subject
                 WHERE l.story_id = $1 ORDER BY l.at ASC, l.id ASC LIMIT 300",
                &[&id],
            ).await,
            None => c.query(
                "SELECT l.id, l.story_id, l.at, l.subject, l.kind, l.title, l.detail, l.anchor, l.removed, l.added, l.analysis, l.model, s.data->>'title', l.agent, mh.handle
                 FROM story_log l JOIN stories s ON s.id = l.story_id LEFT JOIN member_handles mh ON mh.subject = l.subject
                 ORDER BY l.at DESC, l.id DESC LIMIT $1",
                &[&limit.clamp(1, 200)],
            ).await,
        }
        .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| {
                let sub: String = r.get(3);
                let dh: Option<String> = r.get(14);
                json!({
                    "id": r.get::<_, i64>(0),
                    "story": r.get::<_, String>(1),
                    "at": r.get::<_, i64>(2),
                    "by": if sub.is_empty() { String::new() } else { author(&sub, &r.get::<_, String>(13), dh.as_deref()) },
                    "agent": r.get::<_, String>(13),
                    "kind": r.get::<_, String>(4),
                    "title": r.get::<_, String>(5),
                    "detail": r.get::<_, String>(6),
                    "anchor": r.get::<_, String>(7),
                    "removed": r.get::<_, String>(8),
                    "added": r.get::<_, String>(9),
                    "analysis": r.get::<_, Option<i64>>(10),
                    "model": r.get::<_, String>(11),
                    "storyTitle": r.get::<_, Option<String>>(12).unwrap_or_default(),
                })
            })
            .collect())
    }

    /// An analysis's story, author, kind and anchor, to log its removal.
    pub async fn analysis_meta(&self, id: i64) -> Result<Option<(String, String, String, String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT story_id, subject, kind, anchor, body FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4))))
    }

    /// The agent that wrote a note, or "".
    pub async fn analysis_agent(&self, id: i64) -> Result<String> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT agent FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| r.get(0)).unwrap_or_default())
    }

    /// The stories among `ids` a newsroom agent wrote on, or skipped, since `since`.
    pub async fn noted_by(&self, subject: &str, ids: &[String], since: i64) -> Result<std::collections::HashSet<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT story_id FROM analyses WHERE subject = $1 AND story_id = ANY($2) AND created >= $3
                 UNION SELECT story_id FROM story_log WHERE subject = $1 AND story_id = ANY($2) AND at >= $3",
                &[&subject, &ids, &since],
            )
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| r.get::<_, String>(0)).collect())
    }

    /// Tie a note to another block (the one the reviewing agent worked it into).
    pub async fn set_analysis_anchor(&self, id: i64, anchor: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET anchor = $2 WHERE id = $1", &[&id, &anchor]).await.map_err(e)?;
        Ok(())
    }

    /// The block text the reviewing agent wrote when it merged a note.
    pub async fn set_merged_text(&self, id: i64, text: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET merged_text = $2 WHERE id = $1", &[&id, &text]).await.map_err(e)?;
        Ok(())
    }

    /// Revise one analysis in place (its author's new version).
    #[allow(clippy::too_many_arguments)]
    pub async fn revise_analysis(&self, id: i64, kind: &str, section: &str, title: &str, body: &str, links: &Value, model: &str, lang: &str, anchor: &str, distilled: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE analyses SET kind = $2, section = $3, title = $4, body = $5, links = $6, model = $7, lang = $8, anchor = $9, distilled = $10 WHERE id = $1",
            &[&id, &kind, &section, &title, &body, links, &model, &lang, &anchor, &distilled],
        )
        .await
        .map_err(e)?;
        Ok(())
    }


    /// Readers' analyses that are part of the story itself, oldest first.
    pub async fn story_additions(&self, story_id: &str) -> Result<Vec<Value>> {
        Ok(self.analyses(story_id, None).await?.into_iter().filter(|a| a["incorporated"].is_i64()).collect())
    }

    /// Refinements of the analysis method that editors adopted (incorporated
    /// analyses of kind "method"), newest first, at most eight.
    pub async fn method_refinements(&self) -> Result<Vec<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT title, body FROM analyses WHERE kind = 'method' AND incorporated IS NOT NULL AND incorporated_by NOT IN ('agent', 'author') ORDER BY incorporated DESC LIMIT 8", &[])
            .await
            .map_err(e)?;
        Ok(rows.iter().map(|r| format!("{}: {}", r.get::<_, String>(0), crate::editorial::rhetoric::plain(&r.get::<_, String>(1)))).collect())
    }

    /// After a story was rebuilt: its notes about one block are now beside the whole story,
    /// since that block is gone, and none is in its text any more.
    pub async fn loosen_notes(&self, story_id: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET anchor = '', merged_text = '', incorporated = NULL, incorporated_by = '' WHERE story_id = $1 AND anchor <> ''", &[&story_id]).await.map_err(e)?;
        Ok(())
    }

    /// An analysis's story, title, text and language.
    pub async fn analysis_text(&self, id: i64) -> Result<Option<(String, String, String, String)>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT story_id, title, body, lang FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| (r.get(0), r.get(1), r.get(2), r.get(3))))
    }

    pub async fn analysis_body(&self, id: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT body FROM analyses WHERE id = $1", &[&id]).await.map_err(e)?.map(|r| r.get(0)))
    }

    /// The same text with label spans added (rhetoric.rs); never other changes.
    pub async fn set_analysis_body(&self, id: i64, body: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE analyses SET body = $2 WHERE id = $1 AND char_length($2) <= 16000", &[&id, &body]).await.map_err(e)?;
        Ok(())
    }

    /// Who started a story (a reader's discussed story), if anyone.
    pub async fn story_author(&self, story_id: &str) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        Ok(c.query_opt("SELECT by_subject FROM stories WHERE id = $1", &[&story_id]).await.map_err(e)?.and_then(|r| r.get(0)))
    }

    /// Make an analysis part of its story (`by` is "author" or the admin's
    /// subject), or take it out again. The story it belongs to, if it exists.
    pub async fn incorporate(&self, id: i64, by: Option<&str>, now: i64) -> Result<Option<String>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = match by {
            Some(by) => c.query_opt("UPDATE analyses SET incorporated = $2, incorporated_by = $3 WHERE id = $1 RETURNING story_id", &[&id, &now, &by]).await,
            None => c.query_opt("UPDATE analyses SET incorporated = NULL, incorporated_by = '' WHERE id = $1 RETURNING story_id", &[&id]).await,
        }
        .map_err(e)?;
        Ok(r.map(|r| r.get(0)))
    }

    pub async fn recent_analysis_count(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one("SELECT COUNT(*) FROM analyses WHERE subject = $1 AND created >= $2", &[&subject, &since])
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    /// Seconds until the oldest analysis in the current window expires.
    pub async fn recent_analysis_wait(&self, subject: &str, since: i64, now: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT MIN(created) FROM analyses WHERE subject = $1 AND created >= $2", &[&subject, &since])
            .await
            .map_err(e)?;
        let oldest: Option<i64> = r.and_then(|row| row.get(0));
        let _ = now;
        Ok(oldest.map_or(60, |t| (t - since).max(1)))
    }

    pub async fn shared_note_count(&self, key: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one("SELECT COUNT(*) FROM note_limits WHERE bucket_key = $1 AND created >= $2", &[&key, &since])
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    pub async fn shared_note_wait(&self, key: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT MIN(created) FROM note_limits WHERE bucket_key = $1 AND created >= $2", &[&key, &since])
            .await
            .map_err(e)?;
        let oldest: Option<i64> = r.and_then(|row| row.get(0));
        Ok(oldest.map_or(60, |t| (t - since).max(1)))
    }

    pub async fn record_shared_note(&self, key: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("INSERT INTO note_limits (bucket_key, created) VALUES ($1, $2)", &[&key, &now])
            .await
            .map_err(e)?;
        let _ = c
            .execute("DELETE FROM note_limits WHERE created < $1", &[&(now - 2 * 86_400)])
            .await;
        Ok(())
    }

    pub async fn delete_analysis(&self, id: i64, subject: &str) -> Result<bool> {
        let c = self.pool.get().await.map_err(e)?;
        let n = c
            .execute("DELETE FROM analyses WHERE id = $1 AND subject = $2", &[&id, &subject])
            .await
            .map_err(e)?;
        Ok(n == 1)
    }

}
