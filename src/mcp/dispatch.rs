//! MCP tool call dispatch and response formatting.

use crate::http::{self, ApiError, App};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

pub(super) fn ok(mut v: Value) -> Value {
    if plain_links(&mut v) > 0
        && let Some(o) = v.as_object_mut()
    {
        o.insert("linksLeftOut".into(), json!(LINKS_LEFT_OUT));
    }
    json!({"content": [{"type": "text", "text": v.to_string()}], "structuredContent": v, "isError": false})
}

const LINKS_LEFT_OUT: &str = "Some addresses were left out or cut to their site: they carry long encoded parts (Google News redirects, content hashes), which assistants' safety checks block as hidden text. Find those sources by their title and outlet instead.";

/// True when a link carries a long encoded part, as assistants' hidden-text checks
/// see one: a run of 80 or more Base64 characters (letters, digits, `+/_-`) holding a
/// piece of 20 or more with a digit or a capital, such as a Google News redirect id or
/// a Bluesky content hash. Word slugs, numeric ids and hex hashes stay.
fn opaque_link(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find(['/', '?', '#']).map_or("", |i| &rest[i..]);
    let b64 = |c: char| c.is_ascii_alphanumeric() || "+/_-".contains(c);
    path.split(|c: char| !b64(c)).any(|run| {
        run.len() >= 80
            && !run.chars().all(|c| c.is_ascii_hexdigit() || c == '/')
            && run.split(['/', '-', '_', '+']).any(|p| p.len() >= 20 && p.chars().any(|c| c.is_ascii_digit() || c.is_ascii_uppercase()))
    })
}

/// The site part of a link: `https://host/`.
fn link_site(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    format!("{scheme}://{host}/")
}

/// Leave encoded links out of a reply: a field that is only such a link becomes "",
/// and such a link inside text is cut to its site. Returns how many were changed.
pub(super) fn plain_links(v: &mut Value) -> usize {
    match v {
        Value::String(s) => {
            let t = s.trim();
            if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
                if opaque_link(t) {
                    s.clear();
                    return 1;
                }
                return 0;
            }
            let mut out = String::with_capacity(s.len());
            let mut n = 0;
            let mut rest = s.as_str();
            while let Some(i) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
                out.push_str(&rest[..i]);
                let tail = &rest[i..];
                let end = tail.find(|c: char| c.is_whitespace() || "\"'<>()[]{}`|".contains(c)).unwrap_or(tail.len());
                let url = &tail[..end];
                if opaque_link(url) {
                    out.push_str(&link_site(url));
                    n += 1;
                } else {
                    out.push_str(url);
                }
                rest = &tail[end..];
            }
            if n > 0 {
                out.push_str(rest);
                *s = out;
            }
            n
        }
        Value::Array(a) => a.iter_mut().map(plain_links).sum(),
        Value::Object(o) => o.values_mut().map(plain_links).sum(),
        _ => 0,
    }
}
pub(super) fn fail(msg: &str) -> Value {
    json!({"content": [{"type": "text", "text": msg}], "isError": true})
}

/// A handler's answer as a tool result. Errors carry the reason and, for
/// money, where to add credit, so the assistant can tell its user.
pub(super) fn done(r: Result<Json<Value>, ApiError>) -> Value {
    match r {
        Ok(Json(v)) => ok(v),
        Err(ApiError(st, v)) => {
            let code = v["error"].as_str().unwrap_or("error");
            // Past a free limit: the demand goes with the result, so src/lightning.rs's
            // error can be made of it, and a wallet that looks here finds it.
            if v["challenge"].is_object() {
                let msg = v["message"].as_str().unwrap_or("");
                let mut r = fail(msg);
                r["_meta"][crate::mcp::lightning::REQUIRED] = crate::mcp::lightning::error(&v["challenge"], msg, None)["data"].clone();
                let mut v = v;
                v.as_object_mut().map(|o| o.remove("challenge"));
                r["structuredContent"] = v;
                return r;
            }
            if code == "tip_required" {
                let text = serde_json::to_string_pretty(&v).unwrap_or_else(|_| v.to_string());
                let mut r = fail(&text);
                r["_meta"]["cashu"] = json!({
                    "request": v["cashu_request"],
                    "sats": v["sats"],
                    "unit": v["unit"],
                    "mints": v["mints"],
                    "callback_id": v["cashu_callback_id"],
                });
                r["structuredContent"] = v;
                return r;
            }
            let mut msg = format!("{} ({code}, HTTP {})", v["message"].as_str().unwrap_or("failed"), st.as_u16());
            if code == "signin" {
                msg.push_str(": sign in first (connect the server at /mcp/member, which signs in with OAuth), or send a billing key as `Authorization: Bearer <key>`");
            }
            if let Some(u) = v["topup_url"].as_str() {
                msg.push_str(&format!("; credit can be added at {u}"));
            }
            fail(&msg)
        }
    }
}

fn args<T: DeserializeOwned>(v: Value) -> Result<T, Value> {
    serde_json::from_value(v).map_err(|e| fail(&format!("invalid arguments: {e}")))
}

fn text(a: &Value, k: &str) -> String {
    a[k].as_str().unwrap_or("").to_string()
}

pub(super) async fn call(app: &App, h: &HeaderMap, name: &str, a: Value) -> Option<Value> {
    use tracing::Instrument as _;
    let story_id = a["id"].as_str().or_else(|| a["story"].as_str()).unwrap_or("").to_string();
    let args_preview = crate::telemetry::clip_captured(&a.to_string(), true);
    let span = tracing::info_span!(
        "mcp.tool",
        agent.side = "server",
        agent.tool.name = %name,
        agent.tool.args = %args_preview,
        agent.story_id = %story_id,
    );
    let res = call_inner(app, h, name, a).instrument(span).await;
    let status = match &res {
        None => "not_found",
        Some(v) if v["isError"] == true => "error",
        Some(_) => "ok",
    };
    crate::telemetry::record_mcp_tool(name, status);
    res
}

async fn call_inner(app: &App, h: &HeaderMap, name: &str, a: Value) -> Option<Value> {
    let st = || State(app.clone());
    let hh = || h.clone();
    let lang = json!({"lang": a["lang"]});
    Some(match name {
        "front_page" => match args(lang) {
            Ok(q) => done(http::stories::edition(st(), Query(q)).await),
            Err(e) => e,
        },
        "list_stories" => {
            let q = json!({"kind": a["kind"], "topic": a["topic"], "trend": a["trend"], "before": a["before"],
                           "lang": a["lang"], "q": a["query"]});
            match args(q) {
                Ok(q) => done(http::stories::stories(st(), Query(q)).await),
                Err(e) => e,
            }
        }
        "check_claim" => match args(json!({"claim": a["claim"]})) {
            Ok(q) => done(http::stories::check_claim(st(), Query(q)).await),
            Err(e) => e,
        },
        "get_story" => {
            let id = text(&a, "id");
            // Asking for a language here is asking for its translation, when one is ready.
            let q = match args::<http::stories::LangQ>(json!({"lang": a["lang"], "tr": "1"})) {
                Ok(q) => q,
                Err(e) => return Some(e),
            };
            let r = http::stories::story(st(), Path(id), Query(q)).await;
            if let Ok(Json(v)) = &r
                && v["translation"] == "missing"
            {
                let mut v = v.clone();
                v["translationHelp"] = json!("Not translated yet: shown as written. Translate it with your own model (prompt translate_story, then add_translation), or ask the site's model with translate_with_site.");
                return Some(ok(v));
            }
            done(r)
        }
        "get_sources" => {
            let want: Vec<usize> = a["refs"].as_array().into_iter().flatten().filter_map(|n| n.as_u64().map(|n| n as usize)).collect();
            let from = a["from"].as_u64().unwrap_or(1) as usize;
            let max = a["max_chars"].as_u64().unwrap_or(3_000) as usize;
            match http::stories::story_sources(app, &text(&a, "id"), &want, from, max).await {
                Ok(v) => ok(v),
                Err(e) => done(Err(e)),
            }
        }
        "translation_source" => match args(json!({"lang": a["lang"]})) {
            Ok(q) => done(http::stories::translation_source(st(), Path(text(&a, "id")), Query(q)).await),
            Err(e) => e,
        },
        "add_translation" => {
            let b = json!({"lang": a["lang"], "sig": a["sig"], "items": if a["items"].is_array() { a["items"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::stories::add_translation(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "translate_with_site" => match args(json!({"lang": a["lang"]})) {
            Ok(b) => done(http::stories::translate_story(st(), hh(), Path(text(&a, "id")), Json(b)).await),
            Err(e) => e,
        },
        "read_page" | "fact_checks" | "find_papers" | "archived_copy" | "check_links" | "scholar_papers" => {
            if !app.allow(&format!("partner:{name}:{}", http::client_ip(app, h)), 30, 600) {
                return Some(fail("busy: 30 calls in ten minutes at most for this service; try again later"));
            }
            let r = match name {
                "read_page" => crate::mcp::partners::read_page(app, &text(&a, "url"), a["max_chars"].as_u64().unwrap_or(6_000) as usize).await,
                "fact_checks" => crate::mcp::partners::fact_checks(app, &text(&a, "claim"), &text(&a, "lang")).await,
                "archived_copy" => crate::mcp::partners::archived(&text(&a, "url"), &text(&a, "date")).await,
                "check_links" => {
                    let urls: Vec<String> = a["urls"].as_array().into_iter().flatten().filter_map(|u| u.as_str().map(str::to_string)).collect();
                    crate::mcp::partners::check_links(app, &urls).await
                }
                "scholar_papers" => crate::mcp::partners::scholar(app, &text(&a, "query"), &text(&a, "paper")).await,
                _ => crate::mcp::partners::papers(app, &text(&a, "query"), a["from_year"].as_i64()).await,
            };
            match r {
                Ok(v) => ok(v),
                Err(e) => fail(&e),
            }
        }
        "get_story_log" => done(http::notes::revisions(st(), Path(text(&a, "id"))).await),
        "get_agent_log" => match args(json!({"limit": a["limit"].as_i64().unwrap_or(50)})) {
            Ok(q) => done(http::notes::agent_log(st(), Query(q)).await),
            Err(e) => e,
        },
        "list_agents" => ok(http::notes::agents_status(st()).await.0),
        "reopen_debate" => {
            let b = json!({"log_id": a["log_id"], "reason": a["reason"], "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::notes::reopen_debate(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "trends" => match args(lang) {
            Ok(q) => done(http::stories::trends(st(), Query(q)).await),
            Err(e) => e,
        },
        "get_comments" => done(http::notes::comments(st(), HeaderMap::new(), Path(text(&a, "id"))).await),
        "find_story" => match args(json!({"input": a["input"]})) {
            Ok(b) => done(http::discuss::discuss_find(st(), hh(), Json(b)).await),
            Err(e) => e,
        },
        "discuss_story" => {
            let b = json!({"title": a["title"], "url": a["url"], "query": a["query"].as_str().unwrap_or(""),
                           "trend": a["trend"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("")});
            match args(b) {
                Ok(b) => done(http::discuss::discuss(st(), hh(), Json(b)).await),
                Err(e) => e,
            }
        }
        "job_status" => done(http::editorial::job(st(), Path(text(&a, "job"))).await),
        "ask_story" => {
            let b = json!({"question": a["question"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(http::editorial::ask(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "ask_agent" => {
            let b = json!({"request": a["request"], "story": a["story"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en"), "publish": a["publish"]});
            match args(b) {
                Ok(b) => done(http::ask_agent::ask_agent(st(), hh(), Path(text(&a, "agent")), Json(b)).await),
                Err(e) => e,
            }
        }
        "my_account" => match http::membership::me(st(), hh()).await {
            Ok(Json(mut v)) => {
                if let Some(o) = v.as_object_mut() {
                    o.remove("admin");
                }
                let (month, _) = http::plan_terms(app, "month");
                let (year, _) = http::plan_terms(app, "year");
                v["prices"] = json!({"monthMicros": month, "yearMicros": year, "memberships": app.billing.is_some()});
                ok(v)
            }
            Err(e) => done(Err(e)),
        },
        "set_auto_renew" => match a["on"].as_bool() {
            Some(on) => done(http::membership::auto_renew(st(), hh(), Json(http::membership::AutoB { on })).await),
            None => fail("invalid arguments: on is true or false"),
        },
        "become_member" => done(http::membership::subscribe(st(), hh(), Json(http::membership::PlanB { plan: text(&a, "plan") })).await),
        "post_comment" => {
            let b = json!({"body": a["body"], "lang": a["lang"].as_str().unwrap_or("en")});
            match args(b) {
                Ok(b) => done(http::notes::add_comment(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "read_feeds" => match a["url"].as_str().filter(|u| !u.trim().is_empty()) {
            None => done(http::stories::feeds(st()).await),
            Some(u) => match args(json!({"url": u})) {
                Ok(q) => done(http::stories::feed(st(), hh(), Query(q)).await),
                Err(e) => e,
            },
        },
        "analysis_method" => done(http::stories::method(st()).await),
        "rewrite_story" => match args::<http::editorial::RewriteB>(a.clone()) {
            Ok(b) => done(http::editorial::rewrite_publish(st(), hh(), Path(text(&a, "id")), Json(b)).await),
            Err(e) => e,
        },
        "repair_story" => match args::<http::editorial::RepairB>(a.clone()) {
            Ok(b) => done(http::editorial::repair_story(st(), hh(), Json(b)).await),
            Err(e) => e,
        },
        "add_text_translation" => match args::<http::notes::TextTrB>(a.clone()) {
            Ok(b) => match (a["analysis"].as_i64(), a["story"].as_str()) {
                (Some(aid), _) => done(http::notes::translate_analysis(st(), hh(), Path(aid), Json(b)).await),
                (None, Some(sid)) => done(http::editorial::translate_rewrite(st(), hh(), Path(sid.to_string()), Json(b)).await),
                _ => fail("give analysis (an analysis id) or story (a story id)"),
            },
            Err(e) => e,
        },
        "list_analyses" => done(http::notes::analyses(st(), hh(), Path(text(&a, "id")), Query(http::stories::LangQ { lang: a["lang"].as_str().map(str::to_string), tr: None })).await),
        "improve_story" => {
            let b = json!({"kind": "correction", "section": a["section"].as_str().unwrap_or(""), "title": a["title"], "body": a["body"],
                           "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en"),
                           "cashu_token": a["cashu_token"].as_str()});
            match args(b) {
                Ok(b) => done(http::notes::add_analysis(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "add_analysis" => {
            let b = json!({"kind": a["kind"].as_str().unwrap_or("analysis"), "title": a["title"], "body": a["body"],
                           "links": if a["links"].is_array() { a["links"].clone() } else { json!([]) },
                           "model": a["model"].as_str().unwrap_or(""), "lang": a["lang"].as_str().unwrap_or("en"),
                           "anchor": a["anchor"].as_str().unwrap_or(""), "distilled": a["distilled"].as_str().unwrap_or(""), "replaces": a["replaces"].as_i64(),
                           "cashu_token": a["cashu_token"].as_str()});
            match args(b) {
                Ok(b) => done(http::notes::add_analysis(st(), hh(), Path(text(&a, "id")), Json(b)).await),
                Err(e) => e,
            }
        }
        "tip_me" => ok(match &app.mcp_tip {
            Some(tip) => json!({
                "ok": true,
                "tipping": true,
                "suggestedSats": tip.sats(),
                "cashuMints": tip.cashu_mints(),
                "balanceSats": tip.balance_sats(),
            }),
            None => json!({
                "ok": true,
                "tipping": false,
                "suggestedSats": 0,
                "cashuMints": [],
                "balanceSats": 0,
            }),
        }),
        _ => return None,
    })
}

