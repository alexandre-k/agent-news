//! Settings from the environment (apps/news/configmap.yaml + news-secrets.sops.yaml).

fn opt(k: &str) -> Option<String> {
    std::env::var(k)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty() && v != "REPLACE_ME")
}
fn s(k: &str, d: &str) -> String {
    opt(k).unwrap_or_else(|| d.to_string())
}
fn n<T: std::str::FromStr>(k: &str, d: T) -> T {
    opt(k).and_then(|v| v.parse().ok()).unwrap_or(d)
}
fn b(k: &str, d: bool) -> bool {
    opt(k)
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(d)
}
/// How several search sources are used together: `first`, `merge` or `agree` (crawl/search.rs).
fn search_mode(v: &str) -> String {
    let v = v.trim().to_ascii_lowercase();
    if ["merge", "agree"].contains(&v.as_str()) { v } else { "first".into() }
}
fn list(k: &str, d: &str) -> Vec<String> {
    s(k, d)
        .split(',')
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

#[derive(Clone, Debug)]
pub struct BillingTls {
    pub ca_file: String,
    pub cert_file: String,
    pub key_file: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listen: String,
    pub public_url: String,
    pub database_url: String,
    pub db_pool_size: usize,
    /// 32-byte AES-256-GCM key for the member cookie.
    pub session_key: Vec<u8>,
    pub session_ttl_secs: i64,
    /// Header that carries the visitor's IP behind Traefik / the tunnel.
    pub client_ip_header: String,

    // ── billing (apps/billing): subscriptions and the members' wallets ──
    pub billing_url: Option<String>,
    pub billing_token: String,
    pub billing_tls: Option<BillingTls>,
    pub billing_allow_plaintext: bool,
    /// Where members add credit (pay.<zone>), also the Connect popup.
    pub billing_public_url: String,

    // ── inference (llm-gateway → LiteLLM) ──
    pub llm_url: String,
    /// bk_ key, scoped to `llm`, that pays for the edition, translations and the
    /// members' monthly allowance. Funding it is the spending cap.
    pub house_key: Option<String>,
    /// Free partner services the agents can ask (src/partners.rs); keys optional
    /// except Google Fact Check Tools, which needs one.
    pub jina_api_key: Option<String>,
    pub factcheck_api_key: Option<String>,
    pub openalex_api_key: Option<String>,
    pub safe_browsing_api_key: Option<String>,
    pub semantic_scholar_api_key: Option<String>,
    pub model_analysis: String,
    pub model_fast: String,
    /// The last model tried when a call failed on its own model and its group (MODEL_LAST).
    pub model_last: String,
    /// The newsroom's agents (newsroom.rs): a JSON list, from NEWSROOM_AGENTS, or the
    /// file NEWSROOM_AGENTS_FILE names (a mounted ConfigMap).
    pub newsroom_agents: String,
    /// Run only this single named newsroom agent (NEWSROOM_ONLY / `--only <name>`).
    pub newsroom_only: Option<String>,
    /// Skip automatic database migrations on startup (useful for worker pods).
    pub skip_migrate: bool,
    /// Toggle server-side agent loops inside `agent-news serve`.
    pub reviewer_enabled: bool,
    pub newsroom_enabled: bool,
    pub repair_enabled: bool,
    /// Per-container worker model overrides (AGENT_MODEL / AGENT_MODEL_FAST / AGENT_MODEL_FALLBACK).
    pub agent_model_override: Option<String>,
    pub agent_model_fast: Option<String>,
    pub agent_model_fallback: Option<String>,
    /// Where to serve Prometheus metrics, such as 0.0.0.0:9090 (empty: none).
    pub metrics_addr: String,
    /// GRAFANA_URL: where an administrator opens a run's log lines (docs/observability.md).
    pub grafana_url: String,
    /// Prompt capture level for OTel spans/logs: `off`, `summary` (default), or `full`.
    pub otel_capture_prompts: String,
    pub model_translate: String,
    pub llm_json_mode: bool,
    pub llm_concurrency: usize,
    pub llm_timeout_secs: u64,

    // ── search ──
    pub search_backends: Vec<String>,
    pub searxng_url: Option<String>,
    pub brave_api_key: Option<String>,
    pub eventregistry_key: Option<String>,
    pub newscatcher_key: Option<String>,
    pub perigon_key: Option<String>,
    /// gdeltcloud.com, a keyed GDELT with coded events and their articles.
    pub gdeltcloud_key: Option<String>,
    /// currentsapi.services, keyword news search.
    pub currents_key: Option<String>,
    /// Mastodon server to search (MASTODON_URL, default mastodon.social), and an
    /// optional access token for full-text search; without one, hashtags.
    pub mastodon_url: String,
    pub mastodon_token: Option<String>,
    /// newsdata.io, read into the index on admin settings (newsdata.rs).
    pub newsdata_key: Option<String>,
    /// first: the first backend with results answers; merge: every backend is
    /// asked at once and the results interleaved.
    pub search_mode: String,
    /// Languages every story is also searched in (planner-written keywords).
    pub search_langs: Vec<String>,
    pub max_sources: usize,
    /// Articles that must have been read for a front-page story to be written (MIN_READ).
    pub min_read: usize,
    /// Answer bots on the website and API with 429 and the MCP address (BOT_GATE).
    pub bot_gate: bool,
    /// User-Agent words let through anyway (BOT_ALLOW), lowercased.
    pub bot_allow: Vec<String>,
    /// Requests per IP per five minutes before 429 (BOT_RATE; 0 = no limit).
    pub bot_rate: u32,
    // Agents that identify themselves or pay (src/identity.rs, src/lightning.rs,
    // src/x402.rs):
    /// Read agents' request signatures (WEB_BOT_AUTH). They grant nothing.
    pub web_bot_auth: bool,
    /// Public Ed25519 OKP JWK for `/.well-known/http-message-signatures-directory` and `did.json`.
    pub agent_identity_public_jwk: Option<String>,
    /// Optional MCP Registry domain auth record served at `/.well-known/mcp-registry-auth`.
    pub mcp_registry_auth_record: Option<String>,
    /// Whether anyone may be required to pay (PAYMENT_TEST, off by default). While it is
    /// off no price is asked, and the limits that lead to one are off too: what stays are
    /// the limits against abuse. Donations, tips and memberships don't depend on it.
    pub payment_test: bool,
    /// The price agents may pay for a tool call (X402_*); off until it is set.
    pub x402: crate::mcp::x402::Settings,
    /// Donations over Lightning through BTCPay (BTCPAY_*, DONATION_SATS); off until set.
    pub lightning: crate::mcp::lightning::Settings,
    /// Tips of thanks with x402 over Lightning (X402_TIP_*); off until set.
    pub tips: crate::mcp::tips::Settings,
    /// Multi-protocol HTTP 402 settings (L402_*, MPP_*, CASHU_*).
    pub payment402: crate::http::payment::Settings,
    /// Non-blocking MCP optional tipping (MCP_TIP_*, MCP_WALLET_DATA_DIR, CASHU_*).
    pub mcp_tip: crate::mcp::open_tip::Settings,
    /// Story signals: "full" (measure, look up, and one model reading),
    /// "measure" (no model call), or "off".
    pub signals: String,
    /// The language the site writes its stories in (SITE_LANG): the edition,
    /// and any story nobody chose a language for. Readers ask for others.
    pub site_lang: String,

    // ── local news index (src/index.rs) ──
    pub index_enabled: bool,
    pub index_interval_min: u64,
    pub index_concurrency: usize,
    /// New connections a second the feed reader may open (src/line.rs).
    pub index_connects_per_sec: f64,
    pub index_keep_days: i64,
    /// CC-NEWS archive files to import per pass (about 1 GB each); 0 = off.
    pub ccnews_files: usize,

    // ── edition ──
    pub edition_enabled: bool,
    pub edition_interval_min: u64,
    pub edition_size: usize,
    /// Repairs the repair desk may start in a day (editorial/repair.rs); 0 = none.
    pub repairs_per_day: u32,
    pub trends_enabled: bool,
    pub trends_geos: Vec<String>,
    /// RSS/Atom feeds (or sites) the edition starts from; empty = none.
    pub feeds: Vec<String>,
    /// mix: feeds plus trends and topics; only: the feeds alone.
    pub feed_mode: String,

    // ── membership ──
    pub price_month_micros: i64,
    pub price_year_micros: i64,
    pub allowance_discuss: i32,
    pub allowance_ask: i32,

    // ── agent network (the assistant on the page, /agent) ──
    /// Model the publisher-funded assistant uses, whatever the browser asks for.
    pub agent_model: String,
    pub agent_max_tokens: u32,
    /// House-paid assistant model calls per member per month, then their own credit.
    pub allowance_agent: i32,
    /// House-paid assistant calls per visitor IP per day without an account; 0 = off.
    pub agent_free_calls: u32,
    /// All visitors' house-paid free calls together, per day; 0 = no overall limit.
    pub agent_free_daily_cap: u32,
    /// While open MCP lasts, how many stories (OPEN_DISCUSS_PER_DAY) and questions
    /// (OPEN_ASK_PER_DAY) one address may ask for a day as the shared demo member, so
    /// one caller can't use up its monthly allowance alone. 0: no daily cap.
    pub open_discuss_per_day: u32,
    /// Unset: 10 where an agent can pay to go on (src/lightning.rs), 50 where it can't.
    pub open_ask_per_day: Option<u32>,

    // ── sign-ins without billing (src/access.rs) ──
    /// Signs in as the site's owner: always an admin and a member, paid by the house key.
    pub owner_key: Option<String>,
    /// Let visitors take part from the page without signing in, as one shared member
    /// (access::VISITORS): send their assistant's answer as a review note, and, when the
    /// assistant runs on their own AI provider, find and add stories within the daily
    /// cap per address and that member's monthly allowance (VISITOR_AGENTS).
    pub visitor_agents: bool,

    // ── retention ──
    pub retention_days: i64,
    pub archive_grace_days: i64,
    /// How long a high-likelihood summary is kept, per story and language, before
    /// a reader may make a new one.
    pub likely_keep_days: i64,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let key_hex = opt("SESSION_KEY").ok_or("SESSION_KEY is required (64 hex characters)")?;
        let session_key = hex::decode(&key_hex).map_err(|_| "SESSION_KEY must be hex")?;
        if session_key.len() != 32 {
            return Err("SESSION_KEY must be 64 hex characters (32 bytes)".into());
        }
        let billing_tls = opt("BILLING_CA_FILE").map(|ca_file| BillingTls {
            ca_file,
            cert_file: s("BILLING_CLIENT_CERT", "/billing-tls/tls.crt"),
            key_file: s("BILLING_CLIENT_KEY", "/billing-tls/tls.key"),
        });
        let payment_test = b("PAYMENT_TEST", false);
        let cfg = Config {
            listen: s("LISTEN_ADDR", "0.0.0.0:8080"),
            public_url: s("PUBLIC_URL", "http://localhost:8080")
                .trim_end_matches('/')
                .to_string(),
            database_url: opt("DATABASE_URL").ok_or("DATABASE_URL is required")?,
            db_pool_size: n("DB_POOL_SIZE", 16),
            session_key,
            session_ttl_secs: n("SESSION_TTL_SECS", 30 * 86_400),
            client_ip_header: s("CLIENT_IP_HEADER", "cf-connecting-ip").to_ascii_lowercase(),
            billing_url: opt("BILLING_URL").map(|u| u.trim_end_matches('/').to_string()),
            billing_token: opt("BILLING_SERVICE_TOKEN").unwrap_or_default(),
            billing_tls,
            billing_allow_plaintext: b("BILLING_ALLOW_PLAINTEXT", false),
            billing_public_url: s("BILLING_PUBLIC_URL", "http://localhost:8081")
                .trim_end_matches('/')
                .to_string(),
            llm_url: s("LLM_URL", "http://localhost:4000")
                .trim_end_matches('/')
                .to_string(),
            house_key: opt("NEWS_HOUSE_KEY"),
            jina_api_key: opt("JINA_API_KEY"),
            factcheck_api_key: opt("GOOGLE_FACTCHECK_API_KEY"),
            openalex_api_key: opt("OPENALEX_API_KEY"),
            safe_browsing_api_key: opt("GOOGLE_SAFE_BROWSING_API_KEY"),
            semantic_scholar_api_key: opt("SEMANTIC_SCHOLAR_API_KEY"),
            // model_analysis: s("MODEL_ANALYSIS", "openrouter/free"),
            model_analysis: s("MODEL_ANALYSIS", "llama-swap/qwen3.5-4b-q4_k_m"),
            model_fast: s("MODEL_FAST", "llama-swap/qwen3.5-4b-q4_k_m"),
            model_last: s("MODEL_LAST", ""),
            newsroom_agents: match opt("NEWSROOM_AGENTS_FILE") {
                Some(f) => std::fs::read_to_string(&f).unwrap_or_else(|e| {
                    eprintln!("NEWSROOM_AGENTS_FILE {f}: {e}");
                    String::new()
                }),
                None => s("NEWSROOM_AGENTS", ""),
            },
            newsroom_only: opt("NEWSROOM_ONLY"),
            skip_migrate: b("SKIP_MIGRATE", false),
            reviewer_enabled: b("REVIEWER_ENABLED", true),
            newsroom_enabled: b("NEWSROOM_ENABLED", true),
            repair_enabled: b("REPAIR_ENABLED", true),
            agent_model_override: opt("AGENT_MODEL"),
            agent_model_fast: opt("AGENT_MODEL_FAST"),
            agent_model_fallback: opt("AGENT_MODEL_FALLBACK"),
            metrics_addr: s("METRICS_ADDR", ""),
            grafana_url: s("GRAFANA_URL", "").trim_end_matches('/').to_string(),
            otel_capture_prompts: s("OTEL_CAPTURE_PROMPTS", "summary"),
            // model_translate: s("MODEL_TRANSLATE", "openrouter/free"),
            model_translate: s("MODEL_TRANSLATE", "llama-swap/qwen3.5-4b-q4_k_m"),
            llm_json_mode: b("LLM_JSON_MODE", true),
            llm_concurrency: n("LLM_CONCURRENCY", 3),
            llm_timeout_secs: n("LLM_TIMEOUT_SECS", 300),
            search_backends: list("SEARCH_BACKENDS", "gdeltcloud,currents,local,googlenews,eventregistry,newscatcher,perigon,searxng,brave"),
            searxng_url: opt("SEARXNG_URL").map(|u| u.trim_end_matches('/').to_string()),
            brave_api_key: opt("BRAVE_API_KEY"),
            eventregistry_key: opt("EVENTREGISTRY_API_KEY"),
            newscatcher_key: opt("NEWSCATCHER_API_KEY"),
            perigon_key: opt("PERIGON_API_KEY"),
            gdeltcloud_key: opt("GDELTCLOUD_API_KEY"),
            currents_key: opt("CURRENTS_API_KEY"),
            newsdata_key: opt("NEWSDATA_API_KEY"),
            mastodon_url: s("MASTODON_URL", "https://mastodon.social").trim_end_matches('/').to_string(),
            mastodon_token: opt("MASTODON_TOKEN"),
            search_mode: search_mode(&s("SEARCH_MODE", "first")),
            search_langs: list("SEARCH_LANGS", "en,fr,ja,zh,pt,ar,hi,es"),
            index_enabled: b("INDEX_ENABLED", true),
            index_interval_min: n("INDEX_INTERVAL_MIN", 30),
            index_concurrency: n::<usize>("INDEX_CONCURRENCY", 8).clamp(1, 32),
            index_connects_per_sec: Some(n::<f64>("INDEX_CONNECTS_PER_SEC", 1.0)).filter(|r| r.is_finite()).unwrap_or(1.0).clamp(0.1, 50.0),
            index_keep_days: n("INDEX_KEEP_DAYS", 7),
            ccnews_files: n("CCNEWS_FILES_PER_DAY", 0),
            max_sources: n("MAX_SOURCES", 16),
            min_read: n("MIN_READ", 3),
            site_lang: {
                let l = s("SITE_LANG", "en").to_ascii_lowercase();
                if crate::editorial::translate::lang_name(&l).is_some() { l } else { "en".into() }
            },
            bot_gate: b("BOT_GATE", true),
            bot_allow: s("BOT_ALLOW", "").split(',').map(|w| w.trim().to_ascii_lowercase()).filter(|w| !w.is_empty()).collect(),
            bot_rate: n("BOT_RATE", 600) as u32,
            web_bot_auth: b("WEB_BOT_AUTH", true),
            agent_identity_public_jwk: match opt("AGENT_IDENTITY_PUBLIC_JWK_FILE") {
                Some(f) => match std::fs::read_to_string(&f) {
                    Ok(v) => Some(v.trim().to_string()).filter(|v| !v.is_empty()),
                    Err(e) => {
                        eprintln!("AGENT_IDENTITY_PUBLIC_JWK_FILE {f}: {e}");
                        None
                    }
                },
                None => opt("AGENT_IDENTITY_PUBLIC_JWK"),
            },
            mcp_registry_auth_record: opt("MCP_REGISTRY_AUTH_RECORD"),
            payment_test,
            x402: crate::mcp::x402::Settings {
                pay_to: opt("X402_PAY_TO"),
                prices: opt("X402_PRICES"),
                network: s("X402_NETWORK", crate::mcp::x402::TESTNET),
                facilitator: opt("X402_FACILITATOR"),
            },
            lightning: crate::mcp::lightning::Settings {
                url: opt("BTCPAY_URL"),
                store: opt("BTCPAY_STORE_ID"),
                key: opt("BTCPAY_API_KEY"),
                sats: n("DONATION_SATS", crate::mcp::lightning::SUGGESTED),
                price: n("PAID_SATS", crate::mcp::lightning::PRICE),
                asks: n("PAID_ASKS", 10),
                stories: n("PAID_STORIES", 1),
            },
            tips: crate::mcp::tips::Settings {
                network: s("X402_TIP_NETWORK", "testnet3"),
                node: opt("X402_TIP_NODE_URL"),
                password: opt("X402_TIP_NODE_PASSWORD"),
                sats: n("X402_TIP_SATS", crate::mcp::tips::SUGGESTED),
            },
            payment402: crate::http::payment::Settings {
                l402_root_key: opt("L402_ROOT_KEY").and_then(|v| hex::decode(v.trim()).ok()).filter(|b| !b.is_empty()),
                mpp_hmac_key: opt("MPP_HMAC_KEY").and_then(|v| hex::decode(v.trim()).ok()).filter(|b| !b.is_empty()),
                l402_accept_legacy_lsat: b("L402_ACCEPT_LEGACY_LSAT", false),
                cashu_mints: list("CASHU_MINTS", ""),
                cashu_nut26: b("CASHU_NUT26", false),
            },
            mcp_tip: {
                let mints = {
                    let tip_mints = list("MCP_TIP_MINTS", "");
                    if tip_mints.is_empty() { list("CASHU_MINTS", "") } else { tip_mints }
                };
                let default_enabled = !mints.is_empty();
                crate::mcp::open_tip::Settings {
                    enabled: b("MCP_TIP_ENABLED", default_enabled),
                    sats: n("MCP_TIP_SATS", crate::mcp::open_tip::DEFAULT_TIP_SATS),
                    cashu_mints: mints,
                    cashu_nut26: b("CASHU_NUT26", false),
                    wallet_data_dir: std::path::PathBuf::from(s("MCP_WALLET_DATA_DIR", "data/mcp-wallet")),
                    wallet_ln_address: opt("CASHU_WALLET_LN_ADDRESS"),
                    batch_melt_min_sats: n("CASHU_BATCH_MELT_MIN_SATS", 50),
                    nostr_recipient: opt("CASHU_NOSTR_RECIPIENT"),
                    nostr_relays: {
                        let r = list("CASHU_NOSTR_RELAYS", "");
                        if r.is_empty() {
                            crate::http::payment::nostr::DEFAULT_NOSTR_RELAYS.iter().map(|s| (*s).to_string()).collect()
                        } else {
                            r
                        }
                    },
                    nostr_sender_nsec: opt("CASHU_NOSTR_SENDER_NSEC"),
                }
            },
            signals: match s("SIGNALS", "full").to_ascii_lowercase().as_str() {
                m @ ("measure" | "off") => m.to_string(),
                _ => "full".to_string(),
            },
            edition_enabled: b("EDITION_ENABLED", true),
            edition_interval_min: n("EDITION_INTERVAL_MIN", 360),
            edition_size: n("EDITION_SIZE", 8),
            repairs_per_day: n("REPAIRS_PER_DAY", 6),
            trends_enabled: b("TRENDS_ENABLED", true),
            trends_geos: list("TRENDS_GEOS", "US,GB,FR,DE,JP,BR,ES,IN"),
            feeds: list("FEEDS", ""),
            feed_mode: if s("FEED_MODE", "mix").eq_ignore_ascii_case("only") { "only".into() } else { "mix".into() },
            price_month_micros: n("PRICE_MONTH_MICROS", 4_000_000),
            price_year_micros: n("PRICE_YEAR_MICROS", 40_000_000),
            allowance_discuss: n("ALLOWANCE_DISCUSS", 30),
            allowance_ask: n("ALLOWANCE_ASK", 200),
            agent_model: opt("AGENT_MODEL").unwrap_or_else(|| s("MODEL_FAST", "llama-swap/qwen3.5-4b-q4_k_m")),
            agent_max_tokens: n("AGENT_MAX_TOKENS", 1_500),
            allowance_agent: n("ALLOWANCE_AGENT", 300),
            agent_free_calls: n("AGENT_FREE_CALLS", 0),
            agent_free_daily_cap: n("AGENT_FREE_DAILY_CAP", 0),
            open_discuss_per_day: n("OPEN_DISCUSS_PER_DAY", if payment_test { 5 } else { 0 }),
            open_ask_per_day: opt("OPEN_ASK_PER_DAY").and_then(|v| v.trim().parse().ok()),
            owner_key: opt("OWNER_KEY"),
            visitor_agents: b("VISITOR_AGENTS", true),
            retention_days: n("RETENTION_DAYS", 365),
            archive_grace_days: n("ARCHIVE_GRACE_DAYS", 30),
            likely_keep_days: n("LIKELY_KEEP_DAYS", 30),
        };
        if cfg.owner_key.as_ref().is_some_and(|k| k.len() < 24) {
            return Err("OWNER_KEY must be at least 24 characters (try: openssl rand -hex 24)".into());
        }
        if cfg.billing_url.is_some() && cfg.billing_token.len() < 24 {
            return Err("BILLING_SERVICE_TOKEN is required with BILLING_URL".into());
        }
        if cfg.billing_url.is_some() && cfg.billing_tls.is_none() && !cfg.billing_allow_plaintext {
            return Err(
                "BILLING_CA_FILE is required (or BILLING_ALLOW_PLAINTEXT=true for local development)"
                    .into(),
            );
        }
        Ok(cfg)
    }
}

/// The defaults, for a site at https://news.example whose database can't be reached.
#[cfg(test)]
pub fn for_tests() -> Config {
    static SET: std::sync::Once = std::sync::Once::new();
    // The only place tests set the environment, once, before any of them reads it.
    SET.call_once(|| unsafe {
        std::env::set_var("SESSION_KEY", "11".repeat(32));
        std::env::set_var("DATABASE_URL", "postgres://x:x@127.0.0.1:9/x");
        std::env::set_var("PUBLIC_URL", "https://news.example");
    });
    Config::from_env().expect("config")
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_search_mode_can_be_set() {
        assert_eq!(["first", "Merge", " agree ", "", "all"].map(super::search_mode), ["first", "merge", "agree", "first", "first"]);
    }
}
