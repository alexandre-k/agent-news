//! Which of the site's own agents work right now, on which story, and what each did last.
//!
//! An agent that starts on a story takes a `Working` (`begin`) and keeps it until it is
//! done: while it lives, GET /api/agents/now lists the agent as working, and when it is
//! dropped, whatever ended the work, the agent's last work is what it was. Readers' pages
//! ask every few seconds, so all of it is in memory, for this server since it started.

use serde_json::{Value, json};
use std::sync::{LazyLock, Mutex, MutexGuard};

#[derive(Debug, Clone)]
struct Work {
    id: u64,
    /// The module that works, as in the telemetry: `newsroom:<name>`, `reviewer`, `builds`.
    agent: String,
    /// The story's id and title, empty when it has none yet or it isn't public.
    story: String,
    title: String,
    since: i64,
    /// Its run (runs.rs), where every step is, and why it ended so.
    run: String,
    reason: String,
}

#[derive(Debug, Default)]
struct Board {
    next: u64,
    now: Vec<Work>,
    /// Each agent's last work: the work, how it ended, when.
    last: Vec<(Work, &'static str, i64)>,
}

static BOARD: LazyLock<Mutex<Board>> = LazyLock::new(|| Mutex::new(Board::default()));

fn board() -> MutexGuard<'static, Board> {
    BOARD.lock().unwrap_or_else(|e| e.into_inner())
}

/// An agent at work, until this is dropped.
#[derive(Debug)]
pub struct Working {
    id: u64,
    /// How the work ended: "failed" until the agent says otherwise, so work cut short counts as failed.
    pub result: &'static str,
}

/// The agent starts on a story.
pub fn begin(agent: &str, story: &str, title: &str) -> Working {
    crate::editorial::runs::about(story, title);
    let mut b = board();
    b.next += 1;
    let id = b.next;
    b.now.push(Work { id, agent: agent.to_string(), story: story.to_string(), title: crate::util::clip(title, 160), since: crate::now(), run: crate::editorial::runs::id(), reason: String::new() });
    Working { id, result: "failed" }
}

impl Working {
    /// It ended with a story readers can open.
    pub fn publishes(&mut self, story: &str) {
        self.result = "story";
        crate::editorial::runs::about(story, "");
        if let Some(w) = board().now.iter_mut().find(|w| w.id == self.id) {
            w.story = story.to_string();
        }
    }
}

impl Drop for Working {
    fn drop(&mut self) {
        if self.result != "failed" {
            crate::editorial::runs::result(self.result);
        }
        let mut b = board();
        if let Some(i) = b.now.iter().position(|w| w.id == self.id) {
            let w = b.now.remove(i);
            b.last.retain(|(l, _, _)| l.agent != w.agent);
            b.last.push((w, self.result, crate::now()));
        }
    }
}

/// Why that run ended as it did, known once the work is over.
pub fn explain(run: &str, reason: &str) {
    if let Some((w, _, _)) = board().last.iter_mut().find(|(w, _, _)| w.run == run) {
        w.reason = reason.to_string();
    }
}

/// For GET /api/agents/now: who works now, and each agent's last work, the newest first.
pub fn status() -> Value {
    let b = board();
    let now: Vec<Value> = b.now.iter().map(|w| json!({"agent": w.agent, "story": w.story, "title": w.title, "since": w.since, "run": w.run})).collect();
    let last: Vec<Value> = b
        .last
        .iter()
        .rev()
        .map(|(w, result, at)| json!({"agent": w.agent, "story": w.story, "title": w.title, "result": result, "at": at, "seconds": at - w.since, "run": w.run, "reason": w.reason}))
        .collect();
    json!({"at": crate::now(), "working": now, "last": last})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entries of `list` for one agent (other tests may use the board at the same time).
    fn of(list: &str, agent: &str) -> Vec<Value> {
        status()[list].as_array().into_iter().flatten().filter(|w| w["agent"] == agent).cloned().collect()
    }

    #[test]
    fn an_agent_is_at_work_until_its_work_ends() {
        let mut w = begin("newsroom:presence-test", "s1", "A story");
        let at = of("working", "newsroom:presence-test");
        assert_eq!(at.len(), 1);
        assert_eq!((at[0]["story"].as_str(), at[0]["title"].as_str()), (Some("s1"), Some("A story")));
        assert!(of("last", "newsroom:presence-test").is_empty());
        w.result = "note";
        drop(w);
        assert!(of("working", "newsroom:presence-test").is_empty());
        assert_eq!(of("last", "newsroom:presence-test")[0]["result"], "note");
    }

    #[test]
    fn work_cut_short_ends_as_failed_and_only_the_last_is_kept() {
        fn cut() -> Result<(), String> {
            let _w = begin("newsroom:cut-test", "s2", "Another");
            Err("the model did not answer".into())
        }
        assert!(cut().is_err() && cut().is_err());
        assert!(of("working", "newsroom:cut-test").is_empty());
        let last = of("last", "newsroom:cut-test");
        assert_eq!(last.len(), 1);
        assert_eq!(last[0]["result"], "failed");
    }

    #[test]
    fn two_works_of_one_agent_show_side_by_side() {
        let (a, mut b) = (begin("two-test", "s1", "One"), begin("two-test", "s2", "Two"));
        assert_eq!(of("working", "two-test").len(), 2);
        drop(a);
        assert_eq!(of("working", "two-test")[0]["story"], "s2");
        b.publishes("s3");
        drop(b);
        let last = &of("last", "two-test")[0];
        assert_eq!((last["story"].as_str(), last["result"].as_str()), (Some("s3"), Some("story")));
    }
}
