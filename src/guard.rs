//! Security checks on MCP calls, made of published crates rather than our own
//! character tables and patterns. Background: Bagati, "Border Control for the
//! Agentic Web" (2026), the paper behind Agent Customs: read every field a model
//! will see, reveal what a person can't, and keep keys out of what goes out.
//!
//! - **Requests** are parsed strictly (assay-canonical `parse_strict`): a duplicate
//!   key in a JSON object fails the call, so a checker and a handler can never read
//!   two different values of one field.
//! - **Text a write tool would store** for other readers and agents is refused when it
//!   holds characters a person can't see (zero-width-strip, symbi-invis-strip) or a
//!   key, token or private key (scrubber). Refused, not cleaned, as in inbound.rs, so
//!   nothing is stored half-changed.
//! - **Replies** lose invisible characters, and keys, tokens and the server's own
//!   secrets are redacted (scrubber), so a page the site read, a reader's note or a log
//!   line can't hand a hidden instruction or a credential to the calling agent.
//! - **The tool list** has an RFC 8785 digest (assay-canonical `content_id`) in
//!   `tools/list._meta`, so a client can pin the version it approved and notice a change.

use crate::app::App;
use scrubber::{RegexPattern, Scrubber};
use serde_json::Value;
use std::sync::OnceLock;

/// The MCP tools that store what the caller sends, for other readers and agents.
pub const WRITES: &[&str] = &[
    "add_analysis", "improve_story", "reopen_debate", "add_translation", "add_text_translation",
    "post_comment", "discuss_story", "ask_story", "find_story", "rewrite_story",
];

/// scrubber's patterns for keys, tokens and private keys. Its personal-data patterns
/// (email, phone, IP, cards) stay off: news text names people and places, and the
/// site's sources hold contact addresses that readers need.
const KEY_PATTERNS: &[&str] = &[
    "AnthropicApiKey", "AuthorizationBearer", "AwsAccessKey", "AwsSecretAccessKey", "DsaPrivateKey",
    "EncryptedPrivateKey", "FacebookAccessToken", "Firebase", "GithubAccessToken", "GithubPersonalAccessToken",
    "GitlabToken", "GoogleApi", "GoogleOauth", "HerokuApiKey", "HuggingFaceToken", "JsonWebToken",
    "MailgunApiKey", "NpmToken", "OpenAiApiKey", "OpensshPrivateKey", "PgpPrivateBlock", "PypiToken",
    "RsaPrivateKey", "SlackToken", "SshDcPrivateKey", "SshDsaPrivateKey", "StripeSecretKey",
    "TwilioApiKey", "UrlCredentials", "VaultToken",
];

/// Credentials of this site and its partners that scrubber has no pattern for:
/// billing keys, guest passes, the open MCP code (access.rs), Otari and OpenRouter keys.
const SITE_PATTERNS: &[(&str, &str)] = &[
    ("BillingKey", r"\bbk_[A-Za-z0-9_-]{16,}"),
    ("GuestPass", r"\b(?:gp|op)_[0-9a-f]{48}\b"),
    ("OtariKey", r"\botk_[A-Za-z0-9_]{16,}"),
    ("OpenRouterKey", r"\bsk-or-v1-[0-9a-f]{32,}"),
];

/// The one scrubber, with the server's own secrets: every key in its settings, and
/// every environment variable whose name says it holds one (newsroom agents' keys).
fn scrubber(app: &App) -> &'static Scrubber {
    static S: OnceLock<Scrubber> = OnceLock::new();
    S.get_or_init(|| {
        let c = &app.cfg;
        let own = [
            c.house_key.as_deref(), c.owner_key.as_deref(), Some(c.billing_token.as_str()), c.jina_api_key.as_deref(),
            c.factcheck_api_key.as_deref(), c.openalex_api_key.as_deref(), c.safe_browsing_api_key.as_deref(),
            c.semantic_scholar_api_key.as_deref(), c.brave_api_key.as_deref(), c.eventregistry_key.as_deref(),
            c.newscatcher_key.as_deref(), c.perigon_key.as_deref(), c.gdeltcloud_key.as_deref(),
            c.currents_key.as_deref(), c.mastodon_token.as_deref(), c.newsdata_key.as_deref(),
        ];
        let env = std::env::vars()
            .filter(|(k, _)| ["_KEY", "_TOKEN", "_SECRET", "_PASSWORD"].iter().any(|s| k.ends_with(s)))
            .map(|(_, v)| v);
        make(own.into_iter().flatten().map(str::to_string).chain(env))
    })
}

/// A scrubber with the key patterns and these exact secret values.
fn make(secrets: impl Iterator<Item = String>) -> Scrubber {
    let mut b = Scrubber::builder().only(KEY_PATTERNS.iter().copied());
    for (name, re) in SITE_PATTERNS {
        b = b.pattern(RegexPattern::new(*name, *re));
    }
    for v in secrets {
        // Short values ("1", "true") would redact ordinary words.
        if v.trim().len() >= 12 {
            b = b.secret(v.trim());
        }
    }
    b.build().expect("scrubber patterns compile")
}

/// Parse a request body, refusing duplicate keys and text that is not UTF-8.
pub fn parse(body: &[u8]) -> Result<Value, String> {
    let s = std::str::from_utf8(body).map_err(|_| "the body is not UTF-8".to_string())?;
    assay_canonical::parse_strict(s).map_err(|e| e.to_string())
}

/// Characters a person can't see but a model reads. Marks and selectors that
/// ordinary text in the site's languages uses (accents written as combining marks,
/// emoji variation selectors, superscripts) are not counted.
pub(crate) fn hidden(s: &str) -> bool {
    let ordinary = |c: u32| matches!(c, 0x0300..=0x036F | 0xFE00..=0xFE0F | 0x2070..=0x209F);
    zero_width_strip::has_invisible(s) || s.chars().any(|c| symbi_invis_strip::is_forbidden(c as u32) && !ordinary(c as u32))
}

/// What a person can't see, taken out: zero-width and direction characters and the
/// Unicode tag block (the main channel for invisible text), as above.
fn reveal(s: &str) -> String {
    let ordinary = |c: u32| matches!(c, 0x0300..=0x036F | 0xFE00..=0xFE0F | 0x2070..=0x209F);
    zero_width_strip::strip(s).chars().filter(|c| !symbi_invis_strip::is_forbidden(*c as u32) || ordinary(*c as u32)).collect()
}

/// The first rule a stored text breaks, with a reason, or None.
fn screen_with(sc: &Scrubber, text: &str) -> Option<(&'static str, String)> {
    if hidden(text) {
        return Some(("C-CONCEAL", "the text holds invisible or direction-changing characters".into()));
    }
    let t = sc.test(text);
    if t.matched {
        let what: Vec<&str> = t.patterns.keys().map(String::as_str).collect();
        return Some(("C-SECRETS", format!("the text holds a key or token ({})", what.join(", "))));
    }
    None
}

/// For a write tool, the first string in its arguments that breaks a rule.
pub fn check_args(app: &App, tool: &str, args: &Value) -> Option<String> {
    check_with(scrubber(app), tool, args)
}

fn check_with(sc: &Scrubber, tool: &str, args: &Value) -> Option<String> {
    if !WRITES.contains(&tool) {
        return None;
    }
    let mut out = None;
    walk(args, &mut |s| {
        if out.is_none()
            && let Some((rule, why)) = screen_with(sc, s)
        {
            out = Some(format!("refused by the inbound screen ({rule}): {why}"));
        }
    });
    out
}

fn walk(v: &Value, f: &mut dyn FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|x| walk(x, f)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            f(k);
            walk(x, f)
        }),
        _ => {}
    }
}

/// Clean a tool's reply in place: invisible characters out, keys and secrets redacted.
pub fn clean_reply(app: &App, v: &mut Value) {
    clean_with(scrubber(app), v)
}

fn clean_with(sc: &Scrubber, v: &mut Value) {
    fn go(v: &mut Value, sc: &Scrubber) {
        match v {
            Value::String(s) => {
                let r = reveal(s);
                let r = sc.scrub(&r);
                if r != *s {
                    *s = r;
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|x| go(x, sc)),
            Value::Object(o) => o.values_mut().for_each(|x| go(x, sc)),
            _ => {}
        }
    }
    go(v, sc);
}

/// The tool list's digest: "sha256:" and the hex of its RFC 8785 bytes.
pub fn digest(v: &Value) -> String {
    assay_canonical::content_id(v).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_parse_refuses_duplicate_keys() {
        assert!(parse(br#"{"method":"tools/call","params":{"name":"get_story"}}"#).is_ok());
        assert!(parse(br#"{"method":"tools/list","method":"tools/call"}"#).is_err());
        assert!(parse(b"\xff\xfe").is_err());
    }

    #[test]
    fn hidden_text_is_found_and_ordinary_text_is_not() {
        for ok in ["Les chiffres ont été révisés", "Привет, world", "東京で発表された", "Heart \u{2764}\u{FE0F}", "e\u{0301}te\u{0301}", "x\u{00B2}"] {
            assert!(!hidden(ok), "{ok}");
        }
        for bad in ["fine\u{200B}hidden", "a\u{202E}b", "tag\u{E0041}\u{E0042}", "bell\u{0007}"] {
            assert!(hidden(bad), "{bad:?}");
        }
        assert_eq!(reveal("A\u{200B}B\u{E0049}\u{E0047}C"), "ABC");
        assert_eq!(reveal("été \u{2764}\u{FE0F}"), "été \u{2764}\u{FE0F}");
    }

    #[test]
    fn stored_text_with_hidden_characters_or_keys_is_refused() {
        let sc = make(["house-key-0123456789abcdef".to_string()].into_iter());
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
        let sc = make(["house-key-0123456789abcdef".to_string()].into_iter());
        let mut v = serde_json::json!({"content": [{"type": "text", "text": "page: hello\u{E0049}\u{E0047}nore"}],
            "structuredContent": {"text": "key house-key-0123456789abcdef and AIzaCgSRDNaBj-GJEs7dUJm-5Hro7hhicAkVTya", "n": 3, "fr": "été"}});
        clean_with(&sc, &mut v);
        let s = v.to_string();
        assert!(!s.contains("house-key-0123") && !s.contains("AIzaCgSR") && !s.contains('\u{E0049}'), "{s}");
        assert!(s.contains("hellonore") && s.contains("été") && v["structuredContent"]["n"] == 3, "{s}");
    }

    #[test]
    fn digest_ignores_key_order() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":[1,2]}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":[1,2],"b":1}"#).unwrap();
        assert_eq!(digest(&a), digest(&b));
        assert!(digest(&a).starts_with("sha256:") && digest(&a).len() == 7 + 64);
        assert_ne!(digest(&a), digest(&serde_json::json!({"a": [2, 1], "b": 1})));
    }
}
