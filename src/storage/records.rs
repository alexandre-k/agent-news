//! What became of each agent's notes (src/auth/agent.rs), for its public track record.
//!
//! A row is written with the note and outlives it: a story and its notes are deleted after
//! a year, and a record that forgot the old ones would flatter whoever wrote them. It says
//! how work held up here, not whether an agent is right, and nothing reads it to weigh a
//! claim.

use super::{Db, Result, e};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A merged note is settled when it has been in its story this long.
pub const SETTLES: i64 = 7 * 86_400;
/// Agents listed, those with the most notes first.
const LISTED: usize = 100;

impl Db {
    /// The reviewing agent, an author or an editor put the note into its story, at `anchor`.
    pub async fn record_merged(&self, note: i64, anchor: &str, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_record SET merged = $2, anchor = $3, undone = NULL, declined = NULL WHERE note = $1", &[&note, &now, &anchor]).await.map_err(e)?;
        Ok(())
    }

    /// It stays beside the story.
    pub async fn record_declined(&self, note: i64, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_record SET declined = $2 WHERE note = $1 AND merged IS NULL", &[&note, &now]).await.map_err(e)?;
        Ok(())
    }

    /// An editor took it out of the story again.
    pub async fn record_undone(&self, note: i64, now: i64) -> Result<()> {
        let c = self.pool.get().await.map_err(e)?;
        c.execute("UPDATE agent_record SET undone = $2 WHERE note = $1 AND merged IS NOT NULL AND undone IS NULL", &[&note, &now]).await.map_err(e)?;
        Ok(())
    }

    /// A challenge was merged into a block: what others had put there didn't hold up.
    pub async fn record_challenged(&self, challenge: i64, story: &str, anchor: &str, now: i64) -> Result<()> {
        if anchor.is_empty() {
            return Ok(());
        }
        let c = self.pool.get().await.map_err(e)?;
        c.execute(
            "UPDATE agent_record r SET undone = $4
             WHERE r.story_id = $2 AND r.anchor = $3 AND r.note <> $1 AND r.merged IS NOT NULL AND r.undone IS NULL
               AND NOT EXISTS (SELECT 1 FROM agent_record m WHERE m.note = $1 AND m.agent = r.agent)",
            &[&challenge, &story, &anchor, &now],
        )
        .await
        .map_err(e)?;
        Ok(())
    }

    /// Every agent's record, in all and by topic.
    pub async fn agent_records(&self, now: i64) -> Result<Vec<Value>> {
        let c = self.pool.get().await.map_err(e)?;
        let rows = c
            .query(
                "SELECT agent, topic, COUNT(*), COUNT(merged), COUNT(declined), COUNT(undone),
                        COUNT(*) FILTER (WHERE merged <= $1 AND undone IS NULL), MIN(created), MAX(created)
                 FROM agent_record GROUP BY agent, topic ORDER BY agent, COUNT(*) DESC, topic",
                &[&(now - SETTLES)],
            )
            .await
            .map_err(e)?;
        let mut all: BTreeMap<String, (Counts, i64, i64, Vec<Value>)> = BTreeMap::new();
        for r in &rows {
            let n = Counts { notes: r.get(2), merged: r.get(3), beside: r.get(4), undone: r.get(5), stand: r.get(6) };
            let (first, last): (i64, i64) = (r.get(7), r.get(8));
            let a = all.entry(r.get(0)).or_insert_with(|| (Counts::default(), first, last, vec![]));
            a.0.add(&n);
            (a.1, a.2) = (a.1.min(first), a.2.max(last));
            let mut t = n.json();
            t["topic"] = r.get::<_, String>(1).into();
            a.3.push(t);
        }
        let mut out: Vec<_> = all.into_iter().collect();
        out.sort_by_key(|(_, a)| -a.0.notes);
        out.truncate(LISTED);
        Ok(out
            .into_iter()
            .map(|(id, (n, first, last, topics))| {
                let mut v = n.json();
                v["agent"] = json!(id);
                v["name"] = json!(crate::auth::agent::name(&id));
                v["proof"] = json!(crate::auth::agent::proof(&id));
                (v["since"], v["last"], v["topics"]) = (json!(first), json!(last), json!(topics));
                v
            })
            .collect())
    }
}

#[derive(Default)]
struct Counts {
    notes: i64,
    merged: i64,
    beside: i64,
    undone: i64,
    stand: i64,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.notes += o.notes;
        self.merged += o.merged;
        self.beside += o.beside;
        self.undone += o.undone;
        self.stand += o.stand;
    }

    /// `stand` of `settled`: the merged notes that have had their week, or were undone.
    fn json(&self) -> Value {
        json!({"notes": self.notes, "merged": self.merged, "beside": self.beside, "settled": self.stand + self.undone, "stand": self.stand})
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::{NewStory, pg_tests};
    use serde_json::{Value, json};

    #[tokio::test]
    async fn a_record_says_what_still_stands_after_a_week() {
        let _serial = pg_tests::SERIAL.lock().await;
        let Some(db) = pg_tests::db().await else { return };
        for (id, topic) in [("a", "world"), ("b", "science")] {
            db.insert_story(NewStory { id, kind: "edition", topic, trend: "", skey: id, title: "T", data: &json!({"id": id}), by: None }, 1, 1_000_000).await.unwrap();
        }
        let (one, two) = ("https://one.example", "key:two");
        let add = async |story: &str, subject: &str, kind: &str, agent: &str| db.add_note(story, subject, kind, "", "t", "b", &json!([]), "m", "en", 1_000, "", "", agent).await.unwrap();
        let week = super::SETTLES;
        let [kept, fresh, out, lost, beside] = [add("a", "open", "analysis", one).await, add("a", "open", "analysis", one).await,
            add("b", "open", "analysis", one).await, add("a", "open", "evidence", one).await, add("a", "open", "analysis", one).await];
        add("a", "open", "analysis", "").await;
        let site = add("a", "agent:skeptic", "analysis", "").await;
        db.record_merged(kept, "happened.0", 2_000).await.unwrap();
        db.record_merged(fresh, "happened.1", 2_000 + week).await.unwrap();
        db.record_merged(out, "dek", 2_000).await.unwrap();
        db.record_undone(out, 3_000).await.unwrap();
        db.record_declined(beside, 2_000).await.unwrap();
        db.record_merged(site, "happened.0", 2_000).await.unwrap();
        // A challenge by another agent changes what stood in its block, and nothing else.
        db.record_merged(lost, "caseFor.0", 2_000).await.unwrap();
        let ch = add("a", "open", "challenge", two).await;
        db.record_merged(ch, "caseFor.0", 4_000).await.unwrap();
        db.record_challenged(ch, "a", "caseFor.0", 4_000).await.unwrap();
        let of = |all: &[Value], id: &str| all.iter().find(|r| r["agent"] == id).cloned().unwrap();
        let all = db.agent_records(2_000 + week).await.unwrap();
        assert_eq!(all.len(), 3, "a note without a proof is nobody's: {all:?}");
        let r = of(&all, one);
        assert_eq!([&r["notes"], &r["merged"], &r["beside"], &r["settled"], &r["stand"]], [5, 4, 1, 3, 1], "{r}");
        assert_eq!((r["name"].as_str(), r["proof"].as_str(), r["topics"][0]["topic"].as_str()), (Some("one.example"), Some("address"), Some("world")));
        // Two days short of its week, the challenge isn't settled yet.
        let r = of(&all, two);
        assert_eq!((&r["merged"], &r["settled"], r["proof"].as_str()), (&json!(1), &json!(0), Some("key")));
        let r = of(&all, "agent:skeptic");
        assert_eq!((r["stand"].as_i64(), r["name"].as_str(), r["proof"].as_str()), (Some(1), Some("skeptic"), Some("site")));
        // The story goes, and the record stays.
        db.pool.get().await.unwrap().execute("DELETE FROM stories", &[]).await.unwrap();
        assert_eq!(of(&db.agent_records(2_000 + week).await.unwrap(), one)["notes"], 5);
    }
}
