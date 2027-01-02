//! Bounded rolling 24h IP traffic overview for administrators only.
//!
//! Raw IP addresses never enter Prometheus labels, never identify users, and
//! never bind payment claims. This module keeps only an in-memory rolling table
//! (capped at `MAX_IPS`) exposed strictly behind `GET /api/admin/traffic`, with
//! an offline cloud-CIDR and User-Agent heuristic for datacenter likelihood.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{LazyLock, Mutex};

const MAX_IPS: usize = 2_000;
const WINDOW_SECS: i64 = 86_400;

struct IpEntry {
    requests: u64,
    human: u64,
    bot_blocked: u64,
    mcp: u64,
    browser_assistant: u64,
    first_seen: i64,
    last_seen: i64,
    ua: String,
    datacenter: &'static str,
    reason: &'static str,
}

#[derive(Default)]
struct State {
    entries: HashMap<String, IpEntry>,
}

static TRAFFIC: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

/// Record one request for the admin-only rolling IP overview.
pub fn record(ip: &str, kind: &str, ua: &str) {
    let ip = ip.trim();
    if ip.is_empty() || ip == "unknown" {
        return;
    }
    let now = crate::now();
    record_at(ip, kind, ua, now);
}

fn record_at(ip: &str, kind: &str, ua: &str, now: i64) {
    let mut st = TRAFFIC.lock().unwrap_or_else(|e| e.into_inner());
    // Periodically prune expired entries when near capacity.
    if st.entries.len() >= MAX_IPS && !st.entries.contains_key(ip) {
        let cutoff = now - WINDOW_SECS;
        st.entries.retain(|_, e| e.last_seen >= cutoff);
        if st.entries.len() >= MAX_IPS
            && let Some(oldest) = st
                .entries
                .iter()
                .min_by_key(|(_, e)| e.last_seen)
                .map(|(k, _)| k.clone())
        {
            st.entries.remove(&oldest);
        }
    }
    let (dc, reason) = classify_ip(ip, ua);
    let entry = st.entries.entry(ip.to_string()).or_insert_with(|| IpEntry {
        requests: 0,
        human: 0,
        bot_blocked: 0,
        mcp: 0,
        browser_assistant: 0,
        first_seen: now,
        last_seen: now,
        ua: String::new(),
        datacenter: dc,
        reason,
    });
    entry.requests += 1;
    entry.last_seen = now;
    match kind {
        "human" => entry.human += 1,
        "bot_blocked" => entry.bot_blocked += 1,
        "mcp" => entry.mcp += 1,
        "browser_assistant" => entry.browser_assistant += 1,
        _ => {}
    }
    if !ua.is_empty() && entry.ua.is_empty() {
        entry.ua = crate::util::clip(ua, 160);
    }
    // Upgrade likelihood if a later request matches a stronger signal (e.g. bot UA).
    if rank(dc) > rank(entry.datacenter) {
        entry.datacenter = dc;
        entry.reason = reason;
    }
}

fn rank(level: &str) -> u8 {
    match level {
        "high" => 3,
        "medium" => 2,
        "low" => 1,
        _ => 0,
    }
}

/// Snapshot of the last 24h traffic overview for `GET /api/admin/traffic`.
pub fn snapshot(limit: usize) -> Value {
    let now = crate::now();
    let cutoff = now - WINDOW_SECS;
    let limit = limit.clamp(1, 500);
    let mut st = TRAFFIC.lock().unwrap_or_else(|e| e.into_inner());
    st.entries.retain(|_, e| e.last_seen >= cutoff);

    let mut total_requests = 0u64;
    let mut human = 0u64;
    let mut bot_blocked = 0u64;
    let mut mcp = 0u64;
    let mut browser_assistant = 0u64;
    let mut dc_high = 0usize;
    let mut dc_medium = 0usize;

    let mut rows: Vec<(&String, &IpEntry)> = st.entries.iter().collect();
    for (_, e) in &rows {
        total_requests += e.requests;
        human += e.human;
        bot_blocked += e.bot_blocked;
        mcp += e.mcp;
        browser_assistant += e.browser_assistant;
        match e.datacenter {
            "high" => dc_high += 1,
            "medium" => dc_medium += 1,
            _ => {}
        }
    }
    rows.sort_by(|a, b| b.1.requests.cmp(&a.1.requests).then_with(|| b.1.last_seen.cmp(&a.1.last_seen)));
    let items: Vec<Value> = rows
        .into_iter()
        .take(limit)
        .map(|(ip, e)| {
            json!({
                "ip": ip,
                "requests": e.requests,
                "human": e.human,
                "botBlocked": e.bot_blocked,
                "mcp": e.mcp,
                "browserAssistant": e.browser_assistant,
                "datacenter": e.datacenter,
                "reason": e.reason,
                "ua": e.ua,
                "firstSeen": e.first_seen,
                "lastSeen": e.last_seen,
            })
        })
        .collect();

    json!({
        "windowHours": 24,
        "totalIps": st.entries.len(),
        "datacenterHighIps": dc_high,
        "datacenterMediumIps": dc_medium,
        "requests": {
            "total": total_requests,
            "human": human,
            "botBlocked": bot_blocked,
            "mcp": mcp,
            "browserAssistant": browser_assistant,
        },
        "ips": items,
    })
}

/// Well-known cloud / hosting IPv4 prefixes (compact offline heuristic).
const CLOUD_V4: &[(&str, u8, &str)] = &[
    // AWS (major public ranges)
    ("3.0.0.0", 8, "aws"),
    ("13.32.0.0", 11, "aws"),
    ("13.112.0.0", 12, "aws"),
    ("18.128.0.0", 9, "aws"),
    ("34.192.0.0", 10, "aws"),
    ("35.152.0.0", 13, "aws"),
    ("52.0.0.0", 10, "aws"),
    ("54.64.0.0", 10, "aws"),
    ("54.144.0.0", 12, "aws"),
    ("54.160.0.0", 11, "aws"),
    ("54.192.0.0", 10, "aws"),
    // Google Cloud
    ("34.64.0.0", 10, "gcp"),
    ("34.128.0.0", 10, "gcp"),
    ("35.184.0.0", 13, "gcp"),
    ("35.192.0.0", 12, "gcp"),
    ("35.208.0.0", 12, "gcp"),
    ("35.224.0.0", 12, "gcp"),
    ("35.240.0.0", 13, "gcp"),
    // Azure
    ("13.64.0.0", 11, "azure"),
    ("20.0.0.0", 10, "azure"),
    ("20.64.0.0", 10, "azure"),
    ("20.128.0.0", 10, "azure"),
    ("40.64.0.0", 10, "azure"),
    ("52.128.0.0", 9, "azure"),
    // Cloudflare
    ("104.16.0.0", 12, "cloudflare"),
    ("108.162.192.0", 18, "cloudflare"),
    ("162.158.0.0", 15, "cloudflare"),
    ("172.64.0.0", 13, "cloudflare"),
    ("173.245.48.0", 20, "cloudflare"),
    // DigitalOcean
    ("104.131.0.0", 16, "digitalocean"),
    ("104.236.0.0", 16, "digitalocean"),
    ("134.122.0.0", 16, "digitalocean"),
    ("138.68.0.0", 16, "digitalocean"),
    ("143.198.0.0", 16, "digitalocean"),
    ("157.245.0.0", 16, "digitalocean"),
    ("159.65.0.0", 16, "digitalocean"),
    ("161.35.0.0", 16, "digitalocean"),
    ("165.22.0.0", 16, "digitalocean"),
    ("167.99.0.0", 16, "digitalocean"),
    // Hetzner
    ("49.12.0.0", 14, "hetzner"),
    ("65.21.0.0", 16, "hetzner"),
    ("65.108.0.0", 15, "hetzner"),
    ("78.46.0.0", 15, "hetzner"),
    ("88.99.0.0", 16, "hetzner"),
    ("88.198.0.0", 16, "hetzner"),
    ("95.216.0.0", 15, "hetzner"),
    ("116.202.0.0", 15, "hetzner"),
    ("135.181.0.0", 16, "hetzner"),
    ("138.201.0.0", 16, "hetzner"),
    ("148.251.0.0", 16, "hetzner"),
    ("157.90.0.0", 16, "hetzner"),
    ("162.55.0.0", 16, "hetzner"),
    ("168.119.0.0", 16, "hetzner"),
    ("195.201.0.0", 16, "hetzner"),
    // OVH
    ("51.38.0.0", 16, "ovh"),
    ("51.68.0.0", 16, "ovh"),
    ("51.75.0.0", 16, "ovh"),
    ("51.77.0.0", 16, "ovh"),
    ("51.83.0.0", 16, "ovh"),
    ("51.89.0.0", 16, "ovh"),
    ("51.91.0.0", 16, "ovh"),
    ("54.36.0.0", 14, "ovh"),
    ("141.94.0.0", 15, "ovh"),
    ("145.239.0.0", 16, "ovh"),
    ("147.135.0.0", 16, "ovh"),
    ("192.99.0.0", 16, "ovh"),
    // Linode / Akamai Cloud
    ("45.33.0.0", 16, "linode"),
    ("45.56.0.0", 16, "linode"),
    ("45.79.0.0", 16, "linode"),
    ("139.144.0.0", 16, "linode"),
    ("172.104.0.0", 15, "linode"),
    ("172.232.0.0", 14, "linode"),
    // Vultr
    ("45.32.0.0", 16, "vultr"),
    ("45.63.0.0", 16, "vultr"),
    ("45.76.0.0", 16, "vultr"),
    ("45.77.0.0", 16, "vultr"),
    ("104.156.224.0", 19, "vultr"),
    ("108.61.0.0", 16, "vultr"),
    ("149.28.0.0", 16, "vultr"),
    ("207.148.0.0", 16, "vultr"),
    // Oracle Cloud
    ("129.144.0.0", 12, "oracle-cloud"),
    ("132.145.0.0", 16, "oracle-cloud"),
    ("140.238.0.0", 16, "oracle-cloud"),
    ("150.136.0.0", 16, "oracle-cloud"),
];

const CLOUD_V6: &[(&str, u8, &str)] = &[
    ("2600:1f00::", 24, "aws"),
    ("2600:1900::", 28, "gcp"),
    ("2603:1000::", 24, "azure"),
    ("2606:4700::", 32, "cloudflare"),
    ("2a01:4f8::", 32, "hetzner"),
    ("2a01:4f9::", 32, "hetzner"),
    ("2001:41d0::", 32, "ovh"),
    ("2600:3c00::", 32, "linode"),
    ("2001:19f0::", 32, "vultr"),
];

fn match_v4(ip: Ipv4Addr, net_str: &str, prefix: u8) -> bool {
    let Ok(net) = net_str.parse::<Ipv4Addr>() else { return false };
    let mask = if prefix == 0 { 0 } else { !0u32 << (32 - prefix) };
    (u32::from(ip) & mask) == (u32::from(net) & mask)
}

fn match_v6(ip: Ipv6Addr, net_str: &str, prefix: u8) -> bool {
    let Ok(net) = net_str.parse::<Ipv6Addr>() else { return false };
    let mask = if prefix == 0 { 0 } else { !0u128 << (128 - prefix) };
    (u128::from(ip) & mask) == (u128::from(net) & mask)
}

/// Offline datacenter likelihood classification: `("high"|"medium"|"low"|"unknown", reason)`.
pub fn classify_ip(ip_str: &str, ua: &str) -> (&'static str, &'static str) {
    if let Ok(ip) = ip_str.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                if v4.is_loopback() || v4.is_private() || v4.is_link_local() {
                    return ("low", "private/lan");
                }
                for &(net, prefix, provider) in CLOUD_V4 {
                    if match_v4(v4, net, prefix) {
                        return ("high", provider);
                    }
                }
            }
            IpAddr::V6(v6) => {
                if v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local() {
                    return ("low", "private/lan");
                }
                for &(net, prefix, provider) in CLOUD_V6 {
                    if match_v6(v6, net, prefix) {
                        return ("high", provider);
                    }
                }
            }
        }
    }
    if !ua.is_empty() && crate::http::bots::bot_word(ua, &[]).is_some() {
        return ("medium", "automated-ua");
    }
    ("unknown", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_cloud_private_and_bot_ua() {
        assert_eq!(classify_ip("192.168.1.42", "Mozilla/5.0"), ("low", "private/lan"));
        assert_eq!(classify_ip("127.0.0.1", "curl/8.6.0"), ("low", "private/lan"));
        assert_eq!(classify_ip("3.5.10.20", "Mozilla/5.0"), ("high", "aws"));
        assert_eq!(classify_ip("95.216.10.5", "Mozilla/5.0"), ("high", "hetzner"));
        assert_eq!(classify_ip("2a01:4f8::1", "Mozilla/5.0"), ("high", "hetzner"));
        assert_eq!(classify_ip("8.8.8.8", "python-requests/2.32"), ("medium", "automated-ua"));
        assert_eq!(
            classify_ip("8.8.8.8", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0"),
            ("unknown", "")
        );
    }

    #[test]
    fn snapshot_sorts_by_requests_and_aggregates_counts() {
        let base = crate::now();
        record_at("198.51.100.1", "human", "Mozilla/5.0 (X11; Linux) Chrome/131.0", base);
        record_at("198.51.100.2", "bot_blocked", "curl/8.6.0", base);
        record_at("198.51.100.2", "bot_blocked", "curl/8.6.0", base);
        record_at("198.51.100.2", "mcp", "claude/1.0", base);
        let snap = snapshot(10);
        assert!(snap["totalIps"].as_u64().unwrap() >= 2);
        let ips = snap["ips"].as_array().unwrap();
        let top = ips.iter().find(|r| r["ip"] == "198.51.100.2").unwrap();
        assert_eq!(top["requests"], 3);
        assert_eq!(top["botBlocked"], 2);
        assert_eq!(top["mcp"], 1);
        assert_eq!(top["datacenter"], "medium");
    }
}
