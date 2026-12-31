//! Decentralized web identity and discovery endpoints (`/.well-known/*`).
//!
//!   GET  /.well-known/agent-card.json                  A2A Agent Card (alias: agent.json)
//!   GET  /.well-known/http-message-signatures-directory  IETF Web Bot Auth Ed25519 JWKS
//!   GET  /.well-known/did.json                         W3C did:web DID Document

use crate::http::{App, St};
use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const CACHE_PUBLIC: &str = "public, max-age=3600";

fn cached_json(v: &Value, content_type: &'static str) -> Response {
    let mut r = (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, CACHE_PUBLIC),
        ],
        serde_json::to_string_pretty(v).unwrap_or_default(),
    )
        .into_response();
    r.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    r
}

fn configured_keys(app: &App) -> Option<Vec<Value>> {
    let raw = app.cfg.agent_identity_public_jwk.as_deref()?;
    match crate::mcp::identity::public_ed25519_jwks(raw) {
        Ok(keys) if !keys.is_empty() => Some(keys),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("AGENT_IDENTITY_PUBLIC_JWK ignored: {e}");
            None
        }
    }
}

fn did_for(public_url: &str) -> String {
    let host_part = reqwest::Url::parse(public_url)
        .ok()
        .and_then(|u| {
            let host = u.host_str()?.to_string();
            Some(match u.port() {
                Some(p) => format!("{host}%3A{p}"),
                None => host,
            })
        })
        .unwrap_or_else(|| "localhost".to_string());
    format!("did:web:{host_part}")
}

/// `GET /.well-known/agent-card.json` (and `/.well-known/agent.json`).
pub async fn agent_card(State(app): St) -> Response {
    let base = app.cfg.public_url.trim_end_matches('/');
    let mcp_url = format!("{base}/mcp");
    let mut tools = crate::mcp::tools();
    if !app.cfg.payment_test {
        crate::mcp::unpriced(&mut tools);
    }
    let skills: Vec<Value> = tools
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let id = t["name"].as_str()?;
            let name = t["title"].as_str().unwrap_or(id);
            let description = t["description"].as_str().unwrap_or("");
            let read_only = t["annotations"]["readOnlyHint"].as_bool().unwrap_or(false);
            let tags = if read_only {
                json!(["mcp", "read-only"])
            } else {
                json!(["mcp", "write"])
            };
            Some(json!({
                "id": id,
                "name": name,
                "description": description,
                "tags": tags,
            }))
        })
        .collect();

    let sats = app.mcp_tip.as_ref().map_or(app.cfg.mcp_tip.sats.clamp(1, 1_000_000), |t| t.sats());
    let tip_note = if crate::http::payment::payment_enabled(&app.cfg) {
        format!(" Notes: 2 free per 24h, then {sats} sats via cashu_token, X-Cashu, or HTTP 402.")
    } else if app.mcp_tip.is_some() {
        " Supports optional Cashu NUT-24 tipping on MCP tools/call.".to_string()
    } else {
        " Reading is free; optional Cashu NUT-24 tipping may be enabled on MCP tools/call.".to_string()
    };

    let card = json!({
        "name": "Agent News",
        "description": format!(
            "Balanced news: every story weighed against outlets from rival and non-aligned countries, with links on every point.{tip_note}"
        ),
        "version": env!("CARGO_PKG_VERSION"),
        "url": mcp_url,
        "provider": {
            "organization": "Agent News",
            "url": base,
        },
        "supportedInterfaces": [
            {
                "url": format!("{base}/mcp"),
                // MCP is none of A2A's own bindings (JSONRPC, GRPC, HTTP+JSON): any other
                // is named by an address, so an A2A client knows it can't speak this one.
                "protocolBinding": "https://modelcontextprotocol.io",
                "protocolVersion": "2025-06-18",
            }
        ],
        "capabilities": {
            "streaming": false,
            "pushNotifications": false,
            "stateTransitionHistory": false,
        },
        "defaultInputModes": ["text/plain", "application/json"],
        "defaultOutputModes": ["text/plain", "application/json"],
        "skills": skills,
    });
    cached_json(&card, "application/json; charset=utf-8")
}

/// `GET /.well-known/http-message-signatures-directory`.
pub async fn signatures_directory(State(app): St) -> Response {
    let Some(keys) = configured_keys(&app) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    cached_json(
        &json!({ "keys": keys }),
        "application/http-message-signatures-directory+json",
    )
}

/// `GET /.well-known/did.json`.
pub async fn did_document(State(app): St) -> Response {
    let base = app.cfg.public_url.trim_end_matches('/');
    let did = did_for(base);
    let mut doc = json!({
        "@context": [
            "https://www.w3.org/ns/did/v1",
            "https://w3id.org/security/suites/jws-2020/v1",
        ],
        "id": did,
        "service": [
            {
                "id": format!("{did}#mcp"),
                "type": "McpEndpoint",
                "serviceEndpoint": format!("{base}/mcp"),
            },
            {
                "id": format!("{did}#a2a-agent-card"),
                "type": "A2AAgentCard",
                "serviceEndpoint": format!("{base}/.well-known/agent-card.json"),
            }
        ]
    });

    if let Some(keys) = configured_keys(&app) {
        let mut methods = Vec::with_capacity(keys.len());
        let mut refs = Vec::with_capacity(keys.len());
        for k in keys {
            let kid = k["kid"].as_str().unwrap_or("key-1");
            let vm_id = format!("{did}#{kid}");
            refs.push(json!(vm_id));
            methods.push(json!({
                "id": vm_id,
                "type": "JsonWebKey2020",
                "controller": did,
                "publicKeyJwk": k,
            }));
        }
        doc["verificationMethod"] = json!(methods);
        doc["authentication"] = json!(refs);
        doc["assertionMethod"] = json!(refs);
    }

    cached_json(&doc, "application/did+ld+json")
}

/// `GET /.well-known/mcp-registry-auth`.
pub async fn mcp_registry_auth(State(app): St) -> Response {
    let Some(record) = app
        .cfg
        .mcp_registry_auth_record
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, CACHE_PUBLIC),
        ],
        record.to_string(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use sha2::{Digest, Sha256};

    async fn spawn_test_server(jwk: Option<String>) -> String {
        let mut cfg = crate::config::for_tests();
        cfg.public_url = "https://news.packetwraith.site".into();
        cfg.agent_identity_public_jwk = jwk;
        let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
        let app = App::new(cfg, db).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });
        base
    }

    #[tokio::test]
    async fn agent_card_returns_valid_a2a_metadata_and_mcp_skills() {
        let base = spawn_test_server(None).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        for path in ["/.well-known/agent-card.json", "/.well-known/agent.json"] {
            let res = client
                .get(format!("{base}{path}"))
                .header("user-agent", "curl/8.6.0")
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "{path}");
            assert_eq!(
                res.headers()[header::CACHE_CONTROL].to_str().unwrap(),
                "public, max-age=3600"
            );
            assert!(
                res.headers()[header::CONTENT_TYPE]
                    .to_str()
                    .unwrap()
                    .starts_with("application/json")
            );
            let v: Value = res.json().await.unwrap();
            assert_eq!(v["name"], "Agent News");
            assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
            assert_eq!(v["provider"]["url"], "https://news.packetwraith.site");
            assert_eq!(
                v["supportedInterfaces"][0]["url"],
                "https://news.packetwraith.site/mcp"
            );
            let skills = v["skills"].as_array().unwrap();
            let tool_names = crate::mcp::tool_names();
            assert_eq!(skills.len(), tool_names.len());
            for name in &tool_names {
                assert!(
                    skills.iter().any(|s| s["id"] == *name),
                    "missing skill {name}"
                );
            }
        }
    }

    #[tokio::test]
    async fn signatures_directory_handles_configured_and_unconfigured() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // Unconfigured -> 404
        let base_none = spawn_test_server(None).await;
        let res_404 = client
            .get(format!(
                "{base_none}/.well-known/http-message-signatures-directory"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(res_404.status(), StatusCode::NOT_FOUND);

        // Configured -> 200 with valid Ed25519 JWK and RFC 7638 kid
        let pair = Ed25519KeyPair::from_seed_unchecked(&[9; 32]).unwrap();
        let x = B64.encode(pair.public_key().as_ref());
        let expected_kid = B64.encode(Sha256::digest(
            format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#).as_bytes(),
        ));
        let jwk = json!({"kty": "OKP", "crv": "Ed25519", "x": x}).to_string();

        let base_ok = spawn_test_server(Some(jwk)).await;
        let res_ok = client
            .get(format!(
                "{base_ok}/.well-known/http-message-signatures-directory"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(res_ok.status(), StatusCode::OK);
        assert_eq!(
            res_ok.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "application/http-message-signatures-directory+json"
        );
        assert_eq!(
            res_ok.headers()[header::CACHE_CONTROL].to_str().unwrap(),
            "public, max-age=3600"
        );
        let body: Value = res_ok.json().await.unwrap();
        let k = &body["keys"][0];
        assert_eq!(k["kty"], "OKP");
        assert_eq!(k["crv"], "Ed25519");
        assert_eq!(k["alg"], "EdDSA");
        assert_eq!(k["x"], x);
        assert_eq!(k["kid"], expected_kid);
        assert!(k.get("d").is_none());
    }

    #[tokio::test]
    async fn did_document_exposes_services_and_public_key_without_leaking_private_fields() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[11; 32]).unwrap();
        let x = B64.encode(pair.public_key().as_ref());
        let expected_kid = B64.encode(Sha256::digest(
            format!(r#"{{"crv":"Ed25519","kty":"OKP","x":"{x}"}}"#).as_bytes(),
        ));
        let jwk = json!({"kty": "OKP", "crv": "Ed25519", "x": x}).to_string();

        let base = spawn_test_server(Some(jwk)).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let res = client
            .get(format!("{base}/.well-known/did.json"))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "application/did+ld+json"
        );
        let body_text = res.text().await.unwrap();
        assert!(!body_text.contains(r#""d":"#), "must never leak private key");
        let v: Value = serde_json::from_str(&body_text).unwrap();
        assert_eq!(v["id"], "did:web:news.packetwraith.site");
        assert_eq!(
            v["verificationMethod"][0]["id"],
            format!("did:web:news.packetwraith.site#{expected_kid}")
        );
        assert_eq!(v["verificationMethod"][0]["publicKeyJwk"]["x"], x);
        assert_eq!(
            v["authentication"][0],
            format!("did:web:news.packetwraith.site#{expected_kid}")
        );
        assert_eq!(
            v["assertionMethod"][0],
            format!("did:web:news.packetwraith.site#{expected_kid}")
        );
        let services = v["service"].as_array().unwrap();
        assert!(services
            .iter()
            .any(|s| s["serviceEndpoint"] == "https://news.packetwraith.site/mcp"));
        assert!(services.iter().any(|s| {
            s["serviceEndpoint"] == "https://news.packetwraith.site/.well-known/agent-card.json"
        }));
    }

    #[test]
    fn rejects_private_key_field_d() {
        let err = crate::mcp::identity::public_ed25519_jwks(
            r#"{"kty":"OKP","crv":"Ed25519","x":"JrQLj5P_89iXES9-vFgrIy29clF9CC_oPPsw3c5D0bs","d":"secret"}"#,
        )
        .unwrap_err();
        assert!(err.contains("private JWK field"));
    }

    #[test]
    fn server_json_is_valid_and_matches_crate_version() {
        let raw = include_str!("../../server.json");
        let v: Value = serde_json::from_str(raw).expect("server.json must be valid JSON");
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        let desc = v["description"].as_str().expect("description string");
        assert!(
            desc.len() <= 100,
            "description must be <= 100 chars, got {}",
            desc.len()
        );
        let name = v["name"].as_str().expect("name string");
        assert_eq!(
            name.matches('/').count(),
            1,
            "name must have exactly one '/', got {name}"
        );
        let remote_url = v["remotes"][0]["url"].as_str().expect("remotes[0].url");
        assert!(
            remote_url.starts_with("https://"),
            "remotes[0].url must be https://, got {remote_url}"
        );
        assert!(v.get("packages").is_none());
    }

    #[tokio::test]
    async fn mcp_registry_auth_handles_configured_and_unconfigured() {
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let base_none = spawn_test_server(None).await;
        let res_404 = client
            .get(format!("{base_none}/.well-known/mcp-registry-auth"))
            .send()
            .await
            .unwrap();
        assert_eq!(res_404.status(), StatusCode::NOT_FOUND);

        let mut cfg = crate::config::for_tests();
        cfg.mcp_registry_auth_record = Some("v=MCPv1; k=ed25519; p=dGVzdHB1YmtleQ==".into());
        let db = crate::storage::Db::connect(&cfg.database_url, 1).await.unwrap();
        let app = App::new(cfg, db).unwrap();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_ok = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, crate::http::router(app)).await.unwrap() });

        let res_ok = client
            .get(format!("{base_ok}/.well-known/mcp-registry-auth"))
            .send()
            .await
            .unwrap();
        assert_eq!(res_ok.status(), StatusCode::OK);
        assert_eq!(
            res_ok.headers()[header::CONTENT_TYPE].to_str().unwrap(),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            res_ok.text().await.unwrap(),
            "v=MCPv1; k=ed25519; p=dGVzdHB1YmtleQ=="
        );
    }
}
