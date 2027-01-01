//! Security checks on MCP calls. The checks are the mcp-open-access crate's; this file
//! adds the site's own secrets and key formats, and says which tools store text.
//! Background: Bagati, "Border Control for the Agentic Web" (2026), the paper behind
//! Agent Customs: read every field a model will see, reveal what a person can't, and
//! keep keys out of what goes out.
//!
//! - **Requests** are parsed strictly: a duplicate key in a JSON object fails the call.
//! - **Text a write tool would store** for other readers and agents is refused when it
//!   holds characters a person can't see, or a key, token or private key. Refused, not
//!   cleaned, as in inbound.rs, so nothing is stored half-changed.
//! - **Replies** lose invisible characters, and keys, tokens and the server's own
//!   secrets are redacted.
//! - **The tool list** has a digest in `tools/list._meta`, so a client can pin the
//!   version it approved and notice a change.

use crate::http::App;
pub use mcp_open_access::guard::{has_hidden as hidden, parse};
use mcp_open_access::guard::{Builder, Finding, Guard};
use serde_json::Value;
use std::sync::OnceLock;

/// The MCP tools that store what the caller sends, for other readers and agents.
pub const WRITES: &[&str] = &[
    "add_analysis", "improve_story", "reopen_debate", "add_translation", "add_text_translation",
    "post_comment", "discuss_story", "ask_story", "ask_agent", "find_story", "rewrite_story", "repair_story",
];

/// Credentials of this site and its partners: billing keys, guest passes and the open
/// MCP code (access.rs).
fn site_keys() -> Builder {
    Guard::builder().pattern("BillingKey", r"\bbk_[A-Za-z0-9_-]{16,}").pattern("GuestPass", r"\b(?:gp|op)_[0-9a-f]{48}\b")
}

/// The one guard, with the server's own secrets: every key in its settings, and
/// every environment variable whose name says it holds one (newsroom agents' keys).
fn guard(app: &App) -> &'static Guard {
    static G: OnceLock<Guard> = OnceLock::new();
    G.get_or_init(|| {
        let c = &app.cfg;
        let own = [
            c.house_key.as_deref(), c.owner_key.as_deref(), Some(c.billing_token.as_str()), c.jina_api_key.as_deref(),
            c.factcheck_api_key.as_deref(), c.openalex_api_key.as_deref(), c.safe_browsing_api_key.as_deref(),
            c.semantic_scholar_api_key.as_deref(), c.brave_api_key.as_deref(), c.eventregistry_key.as_deref(),
            c.newscatcher_key.as_deref(), c.perigon_key.as_deref(), c.gdeltcloud_key.as_deref(),
            c.currents_key.as_deref(), c.mastodon_token.as_deref(), c.newsdata_key.as_deref(),
        ];
        site_keys().secrets(own.into_iter().flatten().map(str::to_string)).secrets_from_env().build().expect("the patterns compile")
    })
}

/// For a write tool, the first string in its arguments that breaks a rule.
pub fn check_args(app: &App, tool: &str, args: &Value) -> Option<String> {
    check_with(guard(app), tool, args)
}

fn check_with(g: &Guard, tool: &str, args: &Value) -> Option<String> {
    if !WRITES.contains(&tool) {
        return None;
    }
    let why = g.check(args)?;
    let rule = match why {
        Finding::Hidden => "C-CONCEAL",
        Finding::Secret(_) => "C-SECRETS",
    };
    Some(format!("refused by the inbound screen ({rule}): {why}"))
}

/// Clean a tool's reply in place: invisible characters out, keys and secrets redacted.
pub fn clean_reply(app: &App, v: &mut Value) {
    guard(app).clean(v)
}

/// The tool list's digest: "sha256:" and the hex of its RFC 8785 bytes.
pub fn digest(v: &Value) -> String {
    mcp_open_access::guard::digest(v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_text_with_hidden_characters_or_keys_is_refused() {
        let sc = site_keys().secrets(["house-key-0123456789abcdef".to_string()]).build().unwrap();
        let note = serde_json::json!({"id": "s", "title": "T", "body": "Reuters reports 41 dead, not 14 [1].", "links": [{"url": "https://news.google.com/rss/articles/CBMiqAFBVV95cUxNZ0lYbHlHSkZ5R0Y5Vm1fN0RGd3RGcHhUWkF0OTFJ"}]});
        assert_eq!(check_with(&sc, "add_analysis", &note), None);
        let leak = serde_json::json!({"id": "s", "body": "use sk-proj-AbCdEfGhIjKlMnOpQrStUvWx12345678 to call it"});
        assert!(check_with(&sc, "add_analysis", &leak).unwrap().contains("C-SECRETS"));
        let own = serde_json::json!({"body": "the key is house-key-0123456789abcdef"});
        assert!(check_with(&sc, "post_comment", &own).unwrap().contains("C-SECRETS"));
        let pass = serde_json::json!({"body": format!("try gp_{}", "a1".repeat(24))});
        assert!(check_with(&sc, "post_comment", &pass).unwrap().contains("C-SECRETS"));
        let hid = serde_json::json!({"items": [{"path": "title", "text": "Titre\u{E0049}\u{E0047}"}]});
        assert!(check_with(&sc, "add_translation", &hid).unwrap().contains("C-CONCEAL"));
        // Reading tools are never refused for what they are asked.
        assert_eq!(check_with(&sc, "check_claim", &leak), None);
    }

    #[test]
    fn replies_lose_hidden_text_and_secrets() {
        let sc = site_keys().secrets(["house-key-0123456789abcdef".to_string()]).build().unwrap();
        let mut v = serde_json::json!({"content": [{"type": "text", "text": "page: hello\u{E0049}\u{E0047}nore"}],
            "structuredContent": {"text": "key house-key-0123456789abcdef and AIzaCgSRDNaBj-GJEs7dUJm-5Hro7hhicAkVTya", "n": 3, "fr": "été"}});
        sc.clean(&mut v);
        let s = v.to_string();
        assert!(!s.contains("house-key-0123") && !s.contains("AIzaCgSR") && !s.contains('\u{E0049}'), "{s}");
        assert!(s.contains("hellonore") && s.contains("été") && v["structuredContent"]["n"] == 3, "{s}");
    }
}
