//! What this server is doing right now, for admins (GET /api/admin/activity):
//! every model call in flight (waiting for a slot, or how long it has run, on
//! which attempt, for which job), the last ones finished with their time, and
//! the last errors. In memory, per server; nothing here is sent to readers.

use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

struct Live {
    kind: &'static str,
    what: String,
    label: String,
    started: i64,
    state: String,
    attempt: u32,
    last_error: String,
}

#[derive(Default)]
struct Reg {
    live: BTreeMap<u64, Live>,
    recent: VecDeque<Value>,
    errors: VecDeque<Value>,
}

fn reg() -> &'static Mutex<Reg> {
    static R: OnceLock<Mutex<Reg>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Reg::default()))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn with<T>(f: impl FnOnce(&mut Reg) -> T) -> T {
    let mut g = reg().lock().unwrap_or_else(|e| e.into_inner());
    f(&mut g)
}

fn push(q: &mut VecDeque<Value>, v: Value, cap: usize) {
    q.push_front(v);
    q.truncate(cap);
}

/// One piece of work in flight; finished (and moved to "recent") when dropped.
pub struct Guard {
    id: u64,
    outcome: Option<(bool, String)>,
}

/// Start tracking `what` (e.g. the model's name), under the task's label
/// (polite::why: "job j-… · section tech · story 1 of 3").
pub fn start(kind: &'static str, what: impl Into<String>) -> Guard {
    static N: AtomicU64 = AtomicU64::new(1);
    let id = N.fetch_add(1, Ordering::Relaxed);
    let live = Live { kind, what: what.into(), label: crate::crawl::polite::current_why(), started: now_ms(), state: "starting".into(), attempt: 1, last_error: String::new() };
    with(|r| r.live.insert(id, live));
    Guard { id, outcome: None }
}

impl Guard {
    pub fn state(&self, s: impl Into<String>) {
        let s = s.into();
        with(|r| {
            if let Some(l) = r.live.get_mut(&self.id) {
                l.state = s;
            }
        });
    }

    pub fn attempt(&self, n: u32) {
        with(|r| {
            if let Some(l) = r.live.get_mut(&self.id) {
                l.attempt = n;
            }
        });
    }

    /// An attempt failed but the work goes on (a retry): kept as an error too.
    pub fn retry_error(&self, e: &str) {
        let (label, what) = with(|r| match r.live.get_mut(&self.id) {
            Some(l) => {
                l.last_error = crate::util::clip(e, 300);
                (l.label.clone(), l.what.clone())
            }
            None => (String::new(), String::new()),
        });
        error(&format!("{label} · {what}"), e);
    }

    pub fn ok(mut self) {
        self.outcome = Some((true, String::new()));
    }

    pub fn fail(mut self, e: &str) {
        self.outcome = Some((false, crate::util::clip(e, 300)));
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let (ok, err) = self.outcome.take().unwrap_or((false, "stopped before it ended (cancelled or timed out above)".into()));
        with(|r| {
            if let Some(l) = r.live.remove(&self.id) {
                let ms = now_ms() - l.started;
                let v = json!({"kind": l.kind, "what": l.what, "label": l.label, "ms": ms, "ok": ok, "attempts": l.attempt, "error": err, "at": now_ms() / 1000});
                if !ok {
                    tracing::error!(target: "activity", "{} {} · {} failed after {} ms: {}", l.kind, l.label, l.what, ms, err);
                    push(&mut r.errors, json!({"label": format!("{} · {}", l.label, l.what), "error": err, "at": now_ms() / 1000}), 60);
                }
                push(&mut r.recent, v, 60);
            }
        });
    }
}

/// An error worth an admin's eye (a failed job, a source that refused).
pub fn error(label: &str, msg: &str) {
    tracing::error!(target: "activity", "{label}: {msg}");
    let v = json!({"label": label, "error": crate::util::clip(msg, 300), "at": now_ms() / 1000});
    with(|r| push(&mut r.errors, v, 60));
}

/// Live work (oldest first), the last finished, the last errors.
pub fn snapshot() -> Value {
    let now = now_ms();
    with(|r| {
        let live: Vec<Value> = r
            .live
            .values()
            .map(|l| json!({"kind": l.kind, "what": l.what, "label": l.label, "secs": (now - l.started) / 1000, "state": l.state, "attempt": l.attempt, "lastError": l.last_error}))
            .collect();
        json!({"live": live, "recent": r.recent, "errors": r.errors})
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_live_then_recent_and_failures_are_errors() {
        let g = start("model", "test/model-a");
        g.state("waiting for a model slot");
        assert!(snapshot()["live"].as_array().unwrap().iter().any(|l| l["what"] == "test/model-a" && l["state"] == "waiting for a model slot"));
        g.retry_error("HTTP 429");
        g.fail("timed out after 300 s");
        let s = snapshot();
        assert!(!s["live"].as_array().unwrap().iter().any(|l| l["what"] == "test/model-a"));
        assert!(s["recent"].as_array().unwrap().iter().any(|l| l["what"] == "test/model-a" && l["ok"] == false));
        assert!(s["errors"].as_array().unwrap().iter().any(|e| e["error"].as_str().unwrap().contains("timed out")));
        let g = start("model", "test/model-b");
        drop(g);
        assert!(snapshot()["recent"].as_array().unwrap().iter().any(|l| l["what"] == "test/model-b" && l["error"].as_str().unwrap().contains("stopped")));
    }
}
