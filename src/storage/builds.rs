//! Resumable story builds, jobs, and retention sweeps.

use super::{BuildRow, Db, Result, e};
use serde_json::{Value, json};
use tokio_postgres::Row;

const BUILD_COLS: &str = "id, kind, subject, title, seed, finish, stage, state, status, doing, error, story_id, created, updated";

fn build_row(r: &Row) -> BuildRow {
    BuildRow {
        id: r.get(0),
        kind: r.get(1),
        subject: r.get(2),
        title: r.get(3),
        seed: r.get(4),
        finish: r.get(5),
        stage: r.get(6),
        state: r.get(7),
        status: r.get(8),
        doing: r.get(9),
        error: r.get(10),
        story_id: r.get(11),
        created: r.get(12),
        updated: r.get(13),
    }
}

impl Db {
    // ── builds (a story's stages, resumable) ───────────────────────────────────

    /// A new build (a retry starts with the stages it reuses), or one resumed.
    pub async fn build_start(&self, b: &BuildRow) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let state = if b.state.is_object() { b.state.clone() } else { serde_json::json!({}) };
        c.execute(
            "INSERT INTO builds (id, kind, subject, title, seed, finish, stage, state, status, created, updated) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,'running',$9,$9)
             ON CONFLICT (id) DO UPDATE SET status = 'running', error = NULL, updated = EXCLUDED.updated",
            &[&b.id, &b.kind, &b.subject, &b.title, &b.seed, &b.finish, &b.stage, &state, &b.created],
        )
        .await
        .map_err(e)?;
        tracing::info!(build = %b.id, "build {} ({}) running from stage '{}': {}", b.id, b.kind, b.stage, crate::util::clip(&b.title, 80));
        Ok(())
    }

    /// A stage ended: keep what it produced.
    pub async fn build_stage(&self, id: &str, stage: &str, state: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let state = crate::util::no_nul(state);
        c.execute("UPDATE builds SET stage = $2, state = $3, updated = $4 WHERE id = $1", &[&id, &stage, &*state, &now]).await.map_err(e)?;
        tracing::debug!(build = %id, stage, "build {id}: saved (last stage done: '{stage}')");
        Ok(())
    }

    /// What it is doing now; also the heartbeat that tells a live build from one cut off.
    pub async fn build_doing(&self, id: &str, doing: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE builds SET doing = $2, updated = $3 WHERE id = $1 AND status = 'running'", &[&id, doing, &now]).await.map_err(e)?;
        tracing::debug!(build = %id, "build {id}: {doing}");
        Ok(())
    }

    pub async fn build_beat(&self, id: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE builds SET updated = $2 WHERE id = $1 AND status = 'running'", &[&id, &now]).await.map_err(e)?;
        Ok(())
    }

    pub async fn build_end(&self, id: &str, story: Option<&str>, err: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = if err.is_some() { "failed" } else { "done" };
        c.execute(
            // The state is kept when done: a later retry of the countries that failed starts from it.
            "UPDATE builds SET status = $2, story_id = $3, error = $4, updated = $5, state = state - 'partial' WHERE id = $1",
            &[&id, &status, &story, &err, &now],
        )
        .await
        .map_err(e)?;
        // A failure is logged where it happened (builds.rs, as an ERROR).
        if err.is_none() {
            tracing::info!(build = %id, "build {id} done: story {}", story.unwrap_or("-"));
        }
        Ok(())
    }

    /// Remove a build from the queue (used when too few articles could be read).
    pub async fn build_delete(&self, id: &str) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("DELETE FROM builds WHERE id = $1", &[&id]).await.map_err(e)?;
        Ok(())
    }

    /// The last finished build of a story (its own, or a later refresh of it).
    pub async fn story_build(&self, story: &str) -> Result<Option<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt(&format!("SELECT {BUILD_COLS} FROM builds WHERE story_id = $1 AND status = 'done' ORDER BY updated DESC LIMIT 1"), &[&story])
            .await
            .map_err(e)?;
        Ok(r.as_ref().map(build_row))
    }

    pub async fn build(&self, id: &str) -> Result<Option<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c.query_opt(&format!("SELECT {BUILD_COLS} FROM builds WHERE id = $1"), &[&id]).await.map_err(e)?;
        Ok(r.as_ref().map(build_row))
    }

    /// Builds not done: the caller's own, or everyone's for an admin (subject None).
    /// Excludes builds rejected because too few articles could be read.
    pub async fn open_builds(&self, subject: Option<&str>, limit: i64) -> Result<Vec<BuildRow>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = match subject {
            Some(s) => c.query(&format!("SELECT {BUILD_COLS} FROM builds WHERE status <> 'done' AND (error IS NULL OR error NOT LIKE '%articles could be read, and a story needs%') AND subject = $1 ORDER BY updated DESC LIMIT $2"), &[&s, &limit]).await,
            None => c.query(&format!("SELECT {BUILD_COLS} FROM builds WHERE status <> 'done' AND (error IS NULL OR error NOT LIKE '%articles could be read, and a story needs%') ORDER BY updated DESC LIMIT $1"), &[&limit]).await,
        }
        .map_err(e)?;
        Ok(rows.iter().map(build_row).collect())
    }

    /// A job back to running, for a resumed build.
    pub async fn job_restart(&self, id: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO jobs (id, kind, subject, status, created, updated) VALUES ($1,'resume',NULL,'running',$2,$2)
             ON CONFLICT (id) DO UPDATE SET status = 'running', error = NULL, story_id = NULL, updated = EXCLUDED.updated",
            &[&id, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    // ── jobs (reader-started story builds) ─────────────────────────────────────

    pub async fn job_start(&self, id: &str, kind: &str, subject: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "INSERT INTO jobs (id, kind, subject, status, created, updated) VALUES ($1,$2,$3,'running',$4,$4)",
            &[&id, &kind, &subject, &now],
        )
        .await
        .map_err(e)?;
        tracing::info!(job = %id, kind, "job {id} started ({kind})");
        Ok(())
    }

    pub async fn job_step(&self, id: &str, step: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE jobs SET step = $2, updated = $3 WHERE id = $1", &[&id, &step, &now])
            .await
            .map_err(e)?;
        tracing::debug!(job = %id, step, "job {id}: {step}");
        Ok(())
    }

    pub async fn job_end(&self, id: &str, story: Option<&str>, err: Option<&str>, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        let status = if err.is_some() { "failed" } else { "done" };
        if let Some(m) = err {
            crate::llm::activity::error(&format!("job {id}"), m);
        }
        c.execute(
            "UPDATE jobs SET status = $2, story_id = $3, error = $4, updated = $5 WHERE id = $1",
            &[&id, &status, &story, &err, &now],
        )
        .await
        .map_err(e)?;
        // A failure is an ERROR through activity::error above.
        if err.is_none() {
            tracing::info!(job = %id, "job {id} done: story {}", story.unwrap_or("-"));
        }
        Ok(())
    }

    /// Every job still running (for the admin's activity view), oldest first.
    pub async fn running_jobs_list(&self) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query("SELECT id, kind, step, created, updated FROM jobs WHERE status = 'running' ORDER BY created LIMIT 40", &[])
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| json!({"id": r.get::<_, String>(0), "kind": r.get::<_, String>(1), "step": r.get::<_, String>(2), "created": r.get::<_, i64>(3), "updated": r.get::<_, i64>(4)}))
            .collect())
    }

    pub async fn job(&self, id: &str) -> Result<Option<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_opt("SELECT status, step, story_id, error, updated FROM jobs WHERE id = $1", &[&id])
            .await
            .map_err(e)?;
        Ok(r.map(|r| {
            json!({
                "status": r.get::<_, String>(0),
                "step": r.get::<_, String>(1),
                "story": r.get::<_, Option<String>>(2),
                "error": r.get::<_, Option<String>>(3),
                "updated": r.get::<_, i64>(4),
            })
        }))
    }

    pub async fn running_jobs(&self, subject: &str, since: i64) -> Result<i64> {
        let c = self.pool.get().await.map_err(e)?;
        let r = c
            .query_one(
                "SELECT COUNT(*) FROM jobs WHERE subject = $1 AND status = 'running' AND updated >= $2",
                &[&subject, &since],
            )
            .await
            .map_err(e)?;
        Ok(r.get(0))
    }

    // ── retention ──────────────────────────────────────────────────────────────

    /// Archive stories past their keep date; delete those archived longer than the
    /// grace period (comments, votes and translations go with them); drop expired
    /// bookkeeping. Returns (archived, deleted).
    pub async fn retention(&self, now: i64, grace_secs: i64, keep_secs: i64) -> Result<(u64, u64)> {
        let c = self.pool.get().await.map_err(e)?;
        let archived = c
            .execute(
                "UPDATE stories SET archived = $1 WHERE archived IS NULL AND kept_until < $1",
                &[&now],
            )
            .await
            .map_err(e)?;
        let deleted = c
            .execute("DELETE FROM stories WHERE archived IS NOT NULL AND archived < $1", &[&(now - grace_secs)])
            .await
            .map_err(e)?;
        let year_ago = now - keep_secs;
        c.execute("DELETE FROM comments WHERE created < $1", &[&year_ago]).await.map_err(e)?;
        c.execute("DELETE FROM editions WHERE created < $1", &[&year_ago]).await.map_err(e)?;
        c.execute("DELETE FROM jobs WHERE updated < $1", &[&(now - 2 * 86_400)]).await.map_err(e)?;
        // Builds keep their record two weeks: an unfinished one to resume, a finished
        // one to retry the countries whose search failed without searching the rest again.
        c.execute("DELETE FROM builds WHERE updated < $1", &[&(now - 14 * 86_400)]).await.map_err(e)?;
        c.execute("DELETE FROM agent_runs WHERE started < $1", &[&((now - crate::editorial::runs::KEEP_DAYS * 86_400) * 1_000)]).await.map_err(e)?;
        // Usage counters of months older than ~13 months, lapsed members after a year.
        let old = crate::util::period(now - 400 * 86_400);
        c.execute("DELETE FROM usage WHERE period < $1", &[&old]).await.map_err(e)?;
        c.execute("DELETE FROM members WHERE paid_until < $1", &[&year_ago]).await.map_err(e)?;
        Ok((archived, deleted))
    }

}
