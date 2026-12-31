//! One switch for the site's own agents: the front page, the newsroom, the reviewing agent
//! and the repair desk.
//! An administrator turns it at /admin; it is kept in kv "agents", so it holds for
//! every server and over a restart, and each agent reads it before it starts something.
//! What is under way is finished first. Readers' own requests are not part of it: they have
//! limits of their own.

use crate::http::App;
use crate::storage::Db;
use serde_json::{Value, json};
use std::time::Duration;

const KEY: &str = "agents";

/// Who stopped the agents and when, or None while they work.
pub async fn stopped(db: &Db) -> Result<Option<Value>, String> {
    Ok(db.kv_get(KEY).await?.filter(|(v, _)| v["stopped"] == true).map(|(v, at)| json!({"by": v["by"], "at": at})))
}

pub async fn set(db: &Db, stopped: bool, by: &str) -> Result<(), String> {
    db.kv_set(KEY, &json!({"stopped": stopped, "by": by}), crate::now()).await
}

/// Return at once while the agents work, else when they are started again. A switch that
/// can't be read counts as stopped: without its database an agent has nothing to do.
pub async fn wait(app: &App, who: &str) {
    let mut said = false;
    while !matches!(stopped(&app.db).await, Ok(None)) {
        if !said {
            tracing::info!("{who}: waiting, the site's agents are stopped");
            said = true;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
    if said {
        tracing::info!("{who}: the site's agents work again");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::pg_tests::{SERIAL, db};

    #[tokio::test]
    async fn the_switch_is_kept_with_who_and_when() {
        let _serial = SERIAL.lock().await;
        let Some(db) = db().await else { return };
        assert_eq!(stopped(&db).await.unwrap(), None, "at work until somebody stops them");
        set(&db, true, "crane-12").await.unwrap();
        let s = stopped(&db).await.unwrap().unwrap();
        assert!(s["by"] == "crane-12" && s["at"].as_i64().unwrap() > 0);
        set(&db, false, "crane-12").await.unwrap();
        assert_eq!(stopped(&db).await.unwrap(), None);
    }
}
