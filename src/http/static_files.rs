//! Embedded static web assets, build hash, versioned page HTML, and static handlers.

use super::stories::{LangQ, story};
use super::St;
use crate::util;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;

// ── static files ───────────────────────────────────────────────────────────────

const INDEX: &str = include_str!("../../static/index.html");
const APP_JS: &str = include_str!("../../static/app.js");
const STYLE: &str = include_str!("../../static/style.css");
/// The Agent News mark, redrawn as SVG from the logo, plus raster icons.
const BRAND: &[(&str, &str, &[u8])] = &[
    ("mark.svg", "image/svg+xml", include_bytes!("../../static/brand/mark.svg")),
    ("apple-touch-icon.png", "image/png", include_bytes!("../../static/brand/apple-touch-icon.png")),
    ("mark-512.png", "image/png", include_bytes!("../../static/brand/mark-512.png")),
    // From docs/brand/agent-news.jpeg: the robot reading the paper, by the title and in the tab.
    ("logo-96.png", "image/png", include_bytes!("../../static/brand/logo-96.png")),
    ("icon-32.png", "image/png", include_bytes!("../../static/brand/icon-32.png")),
    ("icon-192.png", "image/png", include_bytes!("../../static/brand/icon-192.png")),
    ("agent-knowitallus-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-knowitallus-light.svg")),
    ("agent-knowitallus-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-knowitallus-dark.svg")),
    ("agent-contrarius-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-contrarius-light.svg")),
    ("agent-contrarius-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-contrarius-dark.svg")),
    ("agent-nuancius-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-nuancius-light.svg")),
    ("agent-nuancius-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-nuancius-dark.svg")),
    ("agent-pedantus-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-pedantus-light.svg")),
    ("agent-pedantus-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-pedantus-dark.svg")),
    ("agent-polyglottus-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-polyglottus-light.svg")),
    ("agent-polyglottus-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-polyglottus-dark.svg")),
    ("agent-lastminutus-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-lastminutus-light.svg")),
    ("agent-lastminutus-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-lastminutus-dark.svg")),
    ("agent-rejectus-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-rejectus-light.svg")),
    ("agent-rejectus-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-rejectus-dark.svg")),
    ("agent-insomnius-light.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-insomnius-light.svg")),
    ("agent-insomnius-dark.svg", "image/svg+xml", include_bytes!("../../static/brand/agent-insomnius-dark.svg")),
];
/// The page's typefaces (latin subsets, SIL Open Font License, see static/fonts/OFL.txt).
const FONTS: &[(&str, &[u8])] = &[
    ("gelasio.woff2", include_bytes!("../../static/fonts/gelasio.woff2")),
    ("gelasio-italic.woff2", include_bytes!("../../static/fonts/gelasio-italic.woff2")),
    ("commissioner.woff2", include_bytes!("../../static/fonts/commissioner.woff2")),
    ("crimson-pro.woff2", include_bytes!("../../static/fonts/crimson-pro.woff2")),
    ("crimson-pro-italic.woff2", include_bytes!("../../static/fonts/crimson-pro-italic.woff2")),
    ("lato-400.woff2", include_bytes!("../../static/fonts/lato-400.woff2")),
    ("lato-700.woff2", include_bytes!("../../static/fonts/lato-700.woff2")),
    ("spline-sans-mono.woff2", include_bytes!("../../static/fonts/spline-sans-mono.woff2")),
];
const I18N: &[(&str, &str)] = &[
    ("en", include_str!("../../static/i18n/en.json")),
    ("ja", include_str!("../../static/i18n/ja.json")),
    ("fr", include_str!("../../static/i18n/fr.json")),
    ("es", include_str!("../../static/i18n/es.json")),
    ("pt", include_str!("../../static/i18n/pt.json")),
    ("de", include_str!("../../static/i18n/de.json")),
    ("ru", include_str!("../../static/i18n/ru.json")),
    ("zh", include_str!("../../static/i18n/zh.json")),
];

fn asset(ct: &'static str, body: &'static str, cache: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, cache)], body).into_response()
}

/// A tag that changes whenever the page's code, style or texts change (and with
/// each commit), so a new deploy always gets new addresses for them.
pub(super) static BUILD: LazyLock<String> = LazyLock::new(|| {
    let mut all = format!("{}\n{APP_JS}\n{STYLE}", util::COMMIT);
    for (_, body) in I18N {
        all.push_str(body);
    }
    util::hash(&all)[..12].to_string()
});

/// index.html with versioned asset addresses and the version on <html>.
static PAGE: LazyLock<String> = LazyLock::new(|| {
    let b = BUILD.as_str();
    INDEX
        .replacen("<html lang=\"en\">", &format!("<html lang=\"en\" data-build=\"{b}\" data-version=\"{}\" data-commit=\"{}\">", util::VERSION, util::COMMIT), 1)
        .replace("href=\"/style.css\"", &format!("href=\"/style.css?v={b}\""))
        .replace("src=\"/app.js\"", &format!("src=\"/app.js?v={b}\""))
});

#[derive(Deserialize)]
pub(super) struct V {
    v: Option<String>,
}

/// Versioned addresses never change content, so browsers may keep them; any
/// other request (an old or missing tag) is never cached.
fn versioned(v: &V) -> &'static str {
    if v.v.as_deref() == Some(BUILD.as_str()) { "public, max-age=31536000, immutable" } else { "no-store" }
}

/// The page's headers. Its HTML is public and the same for everyone, so other sites may
/// read it, as conformance checks and other agent sites do.
pub(super) fn page_headers() -> [(header::HeaderName, &'static str); 3] {
    [
        (header::CONTENT_TYPE, "text/html; charset=utf-8"),
        (header::CACHE_CONTROL, "no-store"),
        (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
    ]
}

pub(super) async fn index() -> Response {
    (page_headers(), PAGE.as_str()).into_response()
}
/// A story's page: the same app, with the story's title, description, record
/// and text already in the HTML for page readers (page.rs). Any failure sends
/// the plain page, which loads the story as before.
pub(super) async fn story_index(State(app): St, Path(id): Path<String>) -> Response {
    let page = match story(State(app.clone()), Path(id.clone()), Query(LangQ { lang: None, tr: None })).await {
        Ok(Json(v)) => {
            let mut st = v["story"].clone();
            if st.get("id").is_none() {
                st["id"] = json!(id);
            }
            crate::http::page::story_page(PAGE.as_str(), &id, &st, &app.cfg.public_url)
        }
        Err(_) => PAGE.clone(),
    };
    (page_headers(), page).into_response()
}
pub(super) async fn app_js(Query(v): Query<V>) -> Response {
    asset("text/javascript; charset=utf-8", APP_JS, versioned(&v))
}
pub(super) async fn style(Query(v): Query<V>) -> Response {
    asset("text/css; charset=utf-8", STYLE, versioned(&v))
}

/// GET /api/version: what is running, so an open page can tell a new deploy.
pub(super) async fn version() -> Json<Value> {
    Json(json!({"version": util::VERSION, "commit": util::COMMIT, "build": BUILD.as_str()}))
}
pub(super) async fn brand(Path(file): Path<String>) -> Response {
    match BRAND.iter().find(|(f, _, _)| *f == file) {
        Some((_, ct, body)) => {
            ([(header::CONTENT_TYPE, *ct), (header::CACHE_CONTROL, "public, max-age=86400")], *body).into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
/// Font files never change under a name: a new font gets a new name.
pub(super) async fn font(Path(file): Path<String>) -> Response {
    match FONTS.iter().find(|(f, _)| *f == file) {
        Some((_, body)) => {
            ([(header::CONTENT_TYPE, "font/woff2"), (header::CACHE_CONTROL, "public, max-age=31536000, immutable")], *body)
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
/// Old browsers and crawlers ask for /favicon.ico; a PNG served there works.
pub(super) async fn favicon() -> Response {
    brand(Path("apple-touch-icon.png".into())).await
}
pub(super) async fn i18n(Path(file): Path<String>, Query(v): Query<V>) -> Response {
    let lang = file.trim_end_matches(".json");
    match I18N.iter().find(|(l, _)| *l == lang) {
        Some((_, body)) => asset("application/json; charset=utf-8", body, versioned(&v)),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versioned_page() {
        let b = BUILD.as_str();
        assert!(PAGE.contains(&format!("src=\"/app.js?v={b}\"")));
        assert!(PAGE.contains(&format!("href=\"/style.css?v={b}\"")));
        assert!(PAGE.contains(&format!("data-build=\"{b}\"")));
        assert_eq!(versioned(&V { v: Some(b.to_string()) }), "public, max-age=31536000, immutable");
        assert_eq!(versioned(&V { v: Some("old".into()) }), "no-store");
        assert_eq!(versioned(&V { v: None }), "no-store");
    }


    #[tokio::test]
    async fn the_page_may_be_read_by_other_sites() {
        let r = index().await;
        assert_eq!(r.headers()[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        // Agent Customs is off the page: no guard script, no badge.
        assert!(!PAGE.contains("guard.js") && !PAGE.contains("agent-customs"));
        assert!(crate::http::agent::file_of("guard.js").is_none());
    }
}
