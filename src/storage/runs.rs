//! What the site's agents did in each run (src/editorial/runs.rs): one row a run, one a step.

use super::{Db, Result, e};
use crate::editorial::runs::Row as Run;
use serde_json::Value;
use std::collections::HashMap;

/// Which runs to list, the newest first.
#[derive(Debug, Default, Clone)]
pub struct RunQuery {
    /// Also those that readers don't see.
    pub all: bool,
    pub agent: String,
    pub story: String,
    pub result: String,
    pub id: String,
    /// Only those that started before this, in milliseconds. 0: from now.
    pub before: i64,
    pub limit: i64,
}

impl Db {
    pub async fn run_start(&self, r: &Run) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("INSERT INTO agent_runs (id, parent, agent, started, updated, trace) VALUES ($1, $2, $3, $4, $4, $5)", &[&r.id, &r.parent, &r.agent, &r.started, &r.trace])
            .await
            .map_err(e)?;
        Ok(())
    }

    /// The story a run is about, once it is known.
    pub async fn run_about(&self, r: &Run) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_runs SET story_id = $2, title = $3, open = open OR $4, updated = $5 WHERE id = $1 AND ended IS NULL", &[&r.id, &r.story, &r.title, &r.open, &r.updated])
            .await
            .map_err(e)?;
        Ok(())
    }

    pub async fn run_step(&self, run: &str, n: i32, data: &Value, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("INSERT INTO agent_steps (run, n, data) VALUES ($1, $2, $3)", &[&run, &n, data]).await.map_err(e)?;
        c.execute("UPDATE agent_runs SET updated = GREATEST(updated, $2) WHERE id = $1", &[&run, &now]).await.map_err(e)?;
        Ok(())
    }

    /// The run is still going.
    pub async fn run_beat(&self, run: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_runs SET updated = GREATEST(updated, $2) WHERE id = $1 AND ended IS NULL", &[&run, &now]).await.map_err(e)?;
        Ok(())
    }

    pub async fn run_end(&self, r: &Run) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE agent_runs SET story_id = $2, title = $3, open = $4, updated = $5, ended = $6, result = $7, reason = $8, why = $9, error = $10 WHERE id = $1",
            &[&r.id, &r.story, &r.title, &r.open, &r.updated, &r.ended, &r.result, &r.reason, &r.why, &r.error],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// The runs a query asks for. Readers get those that are open and whose story is still here.
    pub async fn runs(&self, q: &RunQuery) -> Result<Vec<Run>> {
        let c = self.pool.get().await.map_err(e)?;
        let before = if q.before > 0 { q.before } else { i64::MAX };
        let rows = c
            .query(
                "SELECT id, parent, agent, story_id, COALESCE(NULLIF(title, ''), (SELECT data->>'title' FROM stories s WHERE s.id = r.story_id), ''), open, started, updated, ended, result, reason, why, error, trace FROM agent_runs r
                 WHERE ($1::bool OR (open AND (story_id = '' OR EXISTS (SELECT 1 FROM stories s WHERE s.id = r.story_id))))
                   AND ($2::text = '' OR agent = $2) AND ($3::text = '' OR story_id = $3) AND ($4::text = '' OR result = $4) AND ($5::text = '' OR id = $5) AND started < $6
                 ORDER BY started DESC, id DESC LIMIT $7",
                &[&q.all, &q.agent, &q.story, &q.result, &q.id, &before, &q.limit.clamp(1, 200)],
            )
            .await
            .map_err(e)?;
        Ok(rows
            .iter()
            .map(|r| Run {
                id: r.get(0),
                parent: r.get(1),
                agent: r.get(2),
                story: r.get(3),
                title: r.get(4),
                open: r.get(5),
                started: r.get(6),
                updated: r.get(7),
                ended: r.get(8),
                result: r.get(9),
                reason: r.get(10),
                why: r.get(11),
                error: r.get(12),
                trace: r.get(13),
            })
            .collect())
    }

    /// The steps of these runs, each run's in order.
    pub async fn run_steps(&self, runs: &[String]) -> Result<HashMap<String, Vec<Value>>> {
        let c = self.pool.get().await.map_err(e)?;
        let mut out: HashMap<String, Vec<Value>> = HashMap::new();
        for r in c.query("SELECT run, data FROM agent_steps WHERE run = ANY($1) ORDER BY run, n", &[&runs]).await.map_err(e)? {
            out.entry(r.get(0)).or_default().push(r.get(1));
        }
        Ok(out)
    }
}
