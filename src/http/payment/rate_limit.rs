//! Fixed-window challenge rate limiter for HTTP 402 endpoints.

use mcp_open_access::BoxFuture;
use mcp_open_access::server::{ChallengeRateLimiter, ServerError};
use std::collections::HashMap;
use std::sync::Mutex;

/// Fixed-window [`ChallengeRateLimiter`] to throttle unauthenticated `402` invoice generation.
#[derive(Default)]
pub struct WindowChallengeRateLimiter {
    hits: Mutex<HashMap<String, (i64, u32)>>,
    max_per_window: u32,
    window_secs: i64,
}

impl WindowChallengeRateLimiter {
    pub fn new(max_per_window: u32, window_secs: i64) -> Self {
        Self {
            hits: Mutex::new(HashMap::new()),
            max_per_window,
            window_secs,
        }
    }
}

impl ChallengeRateLimiter for WindowChallengeRateLimiter {
    fn check_and_record<'a>(&'a self, caller_key: &'a str) -> BoxFuture<'a, Result<bool, ServerError>> {
        Box::pin(async move {
            let now = crate::now();
            let mut map = self
                .hits
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if map.len() > 50_000 {
                map.retain(|_, (t, _)| now - *t < self.window_secs);
            }
            let entry = map.entry(caller_key.to_string()).or_insert((now, 0));
            if now - entry.0 >= self.window_secs {
                *entry = (now, 0);
            }
            entry.1 += 1;
            Ok(entry.1 <= self.max_per_window)
        })
    }
}

