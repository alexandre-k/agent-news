//! Sign-ins that need no billing account: the site's owner and guest passes.
//!
//! - **Owner:** `OWNER_KEY` (at least 24 characters) signs in as the site's owner,
//!   who is always an admin and a member, and whose model calls always come from
//!   the house key. It is meant for running the site on your own computer, where
//!   the billing service isn't reachable, but works on any deployment.
//! - **Guest passes:** `altera-news pass new DAYS LABEL` prints a code that signs in
//!   as a member until it expires, for judges and testers. A pass holder's model
//!   calls come from the house key within the members' monthly allowance, and
//!   never from a wallet, because a pass has none.
//!
//! Both are pasted where a member pastes an account number or key. Neither is
//! ever sent to billing or to the model gateway.
//!
//! - **Open MCP (temporary, for the hackathon demo):** with `MCP_OPEN_UNTIL` set, an
//!   MCP call that brings no key or sign-in acts as one shared member, [`OPEN`], until
//!   the end of that day. It is a guest pass in all but its code, which only this
//!   process knows ([`open_code`]) and puts on such calls itself (src/mcp.rs), so it
//!   opens nothing outside `/mcp`. Not an admin. Everyone shares its allowance and its
//!   rate limits, and everything it publishes is signed with its handle.
//! - **Visitors' agents:** with `VISITOR_AGENTS` on (the default), a visitor who is not
//!   signed in acts from the page as one shared member, [`VISITORS`]: they may send
//!   their assistant's answer as a review note, and find and add a story when the
//!   assistant runs on their own AI provider. The page says so with a header
//!   ([`OWN_MODEL_HEADER`]), which only the discuss routes read. Neither works over
//!   `/mcp`, whose calls carry neither header.

use crate::app::App;
use crate::session::Session;

/// The owner's subject: the key that marks the owner's member, admin and usage rows.
pub const OWNER: &str = "owner";
const PASS_PREFIX: &str = "pass:";
/// What a guest pass code starts with, so it is never mistaken for a billing key.
pub const CODE_PREFIX: &str = "gp_";
/// The shared member that anonymous MCP calls act as while `MCP_OPEN_UNTIL` lasts.
pub const OPEN: &str = "pass:open-mcp";

/// The shared member that visitors without a sign-in act as when they add a story
/// from the page with their own AI assistant connected (`VISITOR_AGENTS`).
pub const VISITORS: &str = "pass:visitor-agents";
/// The header the page sends when its assistant runs on the visitor's own provider.
pub const OWN_MODEL_HEADER: &str = "x-agent-news-assistant";

/// `MCP_OPEN_UNTIL=always`: open with no end date. The end of 2100, the last day
/// `MCP_OPEN_UNTIL` accepts, so the open member's membership has a real end too.
pub const OPEN_ALWAYS: i64 = 4_133_980_799;

/// How long anonymous MCP calls may write, in words: "until 2027-01-19 (UTC)" or
/// "with no end date".
pub fn open_until_text(until: i64) -> String {
    if until >= OPEN_ALWAYS {
        "with no end date".to_string()
    } else {
        format!("until {} (UTC)", crate::util::day(until))
    }
}

/// Whether anonymous MCP calls may write now (`MCP_OPEN_UNTIL`).
pub fn open_now(app: &App) -> bool {
    app.cfg.mcp_open_until.is_some_and(|u| u > crate::now())
}

/// This process's code for the open MCP member: random, never shown or logged.
pub fn open_code() -> &'static str {
    static CODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CODE.get_or_init(|| format!("op_{}", &new_code()[CODE_PREFIX.len()..]))
}

/// Who is behind a session that billing doesn't know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Local {
    Owner,
    Pass,
}

pub fn local(s: &Session) -> Option<Local> {
    if s.sub == OWNER {
        Some(Local::Owner)
    } else if s.sub.starts_with(PASS_PREFIX) {
        Some(Local::Pass)
    } else {
        None
    }
}

/// Compare without leaking where two strings first differ.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A session for the owner key or a live guest pass code, or None for anything
/// else (which may still be a billing credential).
pub async fn sign_in(app: &App, cred: &str, ttl: i64) -> Result<Option<Session>, String> {
    let now = crate::now();
    if let Some(k) = &app.cfg.owner_key
        && same(cred, k)
    {
        return Ok(Some(Session {
            cred: OWNER.into(),
            sub: OWNER.into(),
            exp: now + ttl,
        }));
    }
    if let Some(until) = app.cfg.mcp_open_until
        && until > now
        && same(cred, open_code())
    {
        return Ok(Some(Session {
            cred: "pass".into(),
            sub: OPEN.into(),
            exp: until.min(now + ttl),
        }));
    }
    if cred.starts_with(CODE_PREFIX)
        && let Some((sub, until)) = app.db.pass_by_hash(&crate::util::hash(cred), now).await?
    {
        return Ok(Some(Session {
            cred: "pass".into(),
            sub,
            exp: until.min(now + ttl),
        }));
    }
    Ok(None)
}

/// Make the owner an admin and a member for as long as the key is set.
pub async fn ensure_owner(app: &App) -> Result<(), String> {
    if app.cfg.owner_key.is_none() {
        return Ok(());
    }
    let now = crate::now();
    app.db.add_admin(OWNER, "OWNER_KEY", now).await?;
    app.db
        .grant_member(OWNER, "owner", now + 10 * 365 * 86_400, now)
        .await?;
    Ok(())
}

/// While `MCP_OPEN_UNTIL` lasts, keep the open MCP member's membership to that day.
pub async fn ensure_open(app: &App) -> Result<(), String> {
    let now = crate::now();
    match app.cfg.mcp_open_until {
        Some(until) if until > now => {
            // "pass": the members table allows only month, year, owner and pass.
            app.db.grant_member(OPEN, "pass", until, now).await?;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Keep the visitors' shared member a member while `VISITOR_AGENTS` is on.
pub async fn ensure_visitors(app: &App) -> Result<(), String> {
    if !app.cfg.visitor_agents {
        return Ok(());
    }
    let now = crate::now();
    app.db.grant_member(VISITORS, "pass", now + 10 * 365 * 86_400, now).await
}

/// A session for the visitors' shared member when the request says the page's
/// assistant runs on the visitor's own provider. The server can't check that: the
/// header is the page's word for it, so the daily cap per address and the shared
/// monthly allowance are what bound it.
pub fn visitor_session(app: &App, h: &axum::http::HeaderMap) -> Option<Session> {
    let own = h.get(OWN_MODEL_HEADER).and_then(|v| v.to_str().ok()) == Some("own");
    (app.cfg.visitor_agents && own).then(|| Session { cred: "pass".into(), sub: VISITORS.into(), exp: 0 })
}

/// A session for the visitors' shared member, for a review note sent from the page
/// (its writes carry `X-News: 1`; `/mcp`'s calls don't).
pub fn visitor_note_session(app: &App, h: &axum::http::HeaderMap) -> Option<Session> {
    let page = h.get("x-news").and_then(|v| v.to_str().ok()) == Some("1");
    (app.cfg.visitor_agents && page).then(|| Session { cred: "pass".into(), sub: VISITORS.into(), exp: 0 })
}

/// Whether the session is one of the members everyone without a sign-in shares.
pub fn shared(s: &Session) -> bool {
    s.sub == OPEN || s.sub == VISITORS
}

fn new_code() -> String {
    let mut b = [0u8; 24];
    getrandom::getrandom(&mut b).expect("random");
    format!("{CODE_PREFIX}{}", hex::encode(b))
}

/// `altera-news pass new DAYS [LABEL] | list | revoke LABEL_OR_HANDLE`
pub async fn cli(app: &App, args: &[String]) -> Result<(), String> {
    let now = crate::now();
    match args.first().map(String::as_str) {
        Some("new") => {
            let days: i64 = args
                .get(1)
                .and_then(|d| d.parse().ok())
                .filter(|d| (1..=366).contains(d))
                .ok_or("usage: altera-news pass new DAYS [LABEL]   (DAYS from 1 to 366)")?;
            let label = args.get(2..).map(|l| l.join(" ")).unwrap_or_default();
            let label = crate::util::clip(&label, 60);
            let code = new_code();
            let sub = format!("{PASS_PREFIX}{}", &crate::util::hash(&code)[..16]);
            let until = now + days * 86_400;
            // Membership first, so a failure leaves no pass that can't be used.
            app.db.grant_member(&sub, "pass", until, now).await?;
            app.db
                .add_pass(&crate::util::hash(&code), &sub, &label, until, "cli", now)
                .await?;
            println!("{code}");
            eprintln!(
                "Guest pass {} ({}), a member until {}. To sign in, paste the code in the sign-in field under Settings. Anyone with the code can use it: share it only with the people it is for.",
                crate::util::handle(&sub),
                if label.is_empty() {
                    "no label"
                } else {
                    label.as_str()
                },
                crate::util::day(until)
            );
            Ok(())
        }
        Some("list") => {
            let list = app.db.passes().await?;
            if list.is_empty() {
                println!("no guest passes yet: run `altera-news pass new DAYS LABEL`");
            }
            for (sub, label, until, _, created) in list {
                let state = if until > now {
                    format!("until {}", crate::util::day(until))
                } else {
                    format!("ended {}", crate::util::day(until))
                };
                println!(
                    "{}  {}  {state}  made {}",
                    crate::util::handle(&sub),
                    if label.is_empty() { "-" } else { &label },
                    crate::util::day(created)
                );
            }
            Ok(())
        }
        Some("revoke") => {
            let want = args
                .get(1..)
                .map(|l| l.join(" "))
                .filter(|l| !l.trim().is_empty())
                .ok_or("usage: altera-news pass revoke LABEL_OR_HANDLE")?;
            let want = want.trim();
            let hits: Vec<String> = app
                .db
                .passes()
                .await?
                .into_iter()
                .filter(|(sub, label, until, _, _)| {
                    *until > now
                        && (label.eq_ignore_ascii_case(want)
                            || crate::util::handle(sub).eq_ignore_ascii_case(want))
                })
                .map(|(sub, ..)| sub)
                .collect();
            match hits.as_slice() {
                [] => Err(format!("no live pass is labelled or handled {want}")),
                [sub] => {
                    app.db.revoke_pass(sub, now).await?;
                    println!("ended pass {}", crate::util::handle(sub));
                    Ok(())
                }
                _ => Err(format!(
                    "{} live passes match {want}: revoke them by handle (altera-news pass list)",
                    hits.len()
                )),
            }
        }
        _ => Err("usage: altera-news pass new DAYS [LABEL] | list | revoke LABEL_OR_HANDLE".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_mcp_can_have_no_end_date() {
        assert_eq!(Some(OPEN_ALWAYS), crate::util::end_of_day("2100-12-31"));
        assert_eq!(open_until_text(OPEN_ALWAYS), "with no end date");
        let jan19 = crate::util::end_of_day("2027-01-19").unwrap();
        assert_eq!(open_until_text(jan19), "until 2027-01-19 (UTC)");
    }

    #[test]
    fn kinds_and_codes() {
        let s = |sub: &str| Session {
            cred: "x".into(),
            sub: sub.into(),
            exp: 1,
        };
        assert_eq!(local(&s("owner")), Some(Local::Owner));
        assert_eq!(local(&s("pass:abc")), Some(Local::Pass));
        assert_eq!(local(&s("a1b2c3")), None, "a billing subject");
        let c = new_code();
        assert!(c.starts_with(CODE_PREFIX) && c.len() == CODE_PREFIX.len() + 48);
        assert_ne!(c, new_code());
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd"));
    }
}
