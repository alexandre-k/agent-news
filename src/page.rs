//! A story's own page as a page reader gets it: the browser's assistant (such as
//! Firefox's Smart Window), a link preview or a fetcher that runs no script.
//! The app draws the page in the browser; the server sends the story's title,
//! description, canonical address, Open Graph tags, a NewsArticle record and
//! the story itself as plain HTML in <main>, which app.js replaces when it runs.

use serde_json::{json, Value};

/// HTML text and attribute escaping.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// "<story title> · Altera News", as the tab and the app show it.
pub fn page_title(title: &str) -> String {
    let t = title.trim();
    if t.is_empty() { "Altera News".into() } else { format!("{t} · Altera News") }
}

/// The story page: `base` is index.html as served, `story` the story's data.
pub fn story_page(base: &str, id: &str, story: &Value, public: &str) -> String {
    let title = story["title"].as_str().unwrap_or("").trim().to_string();
    let dek = story["dek"].as_str().unwrap_or("").trim().to_string();
    let url = format!("{}/story/{}", public.trim_end_matches('/'), urlencoding_path(id));
    let lang = story["lang"].as_str().filter(|l| l.len() <= 8 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).unwrap_or("en");
    let mut head = String::new();
    head.push_str(&format!("<link rel=\"canonical\" href=\"{}\">\n", esc(&url)));
    head.push_str(&format!("<link rel=\"alternate\" type=\"text/markdown\" href=\"/md/{}\">\n", esc(&urlencoding_path(id))));
    head.push_str("<meta property=\"og:type\" content=\"article\">\n<meta property=\"og:site_name\" content=\"Altera News\">\n");
    head.push_str(&format!("<meta property=\"og:title\" content=\"{}\">\n", esc(&title)));
    if !dek.is_empty() {
        head.push_str(&format!("<meta property=\"og:description\" content=\"{}\">\n", esc(&dek)));
    }
    head.push_str(&format!("<meta property=\"og:url\" content=\"{}\">\n", esc(&url)));
    head.push_str(&format!("<script type=\"application/ld+json\">{}</script>\n", ld_json(story, &url, lang)));

    let mut page = base.replacen("<title>Altera News</title>", &format!("<title>{}</title>", esc(&page_title(&title))), 1);
    if !dek.is_empty() {
        let tag = "<meta name=\"description\" content=\"";
        if let Some((a, b)) = page.find(tag).and_then(|a| page[a..].find("\">").map(|b| (a, a + b + 2))) {
            page.replace_range(a..b, &format!("{tag}{}\">", esc(&dek)));
        }
    }
    page = page.replacen("</head>", &format!("{head}</head>"), 1);
    let body = format!(
        "<main class=\"wrap\" id=\"main\" tabindex=\"-1\"><article id=\"ssr\" class=\"art ssr\" data-id=\"{}\" lang=\"{}\">{}</article></main>",
        esc(id),
        esc(lang),
        md_html(&crate::agent::story_md(story, public))
    );
    page.replacen("<main class=\"wrap\" id=\"main\" tabindex=\"-1\"></main>", &body, 1)
}

/// The story as a schema.org NewsArticle, safe inside a <script> element.
fn ld_json(story: &Value, url: &str, lang: &str) -> String {
    let mut v = json!({
        "@context": "https://schema.org",
        "@type": "NewsArticle",
        "headline": story["title"].as_str().unwrap_or(""),
        "url": url,
        "mainEntityOfPage": url,
        "inLanguage": lang,
        "publisher": {"@type": "Organization", "name": "Altera News"},
    });
    if let Some(d) = story["dek"].as_str().filter(|d| !d.trim().is_empty()) {
        v["description"] = json!(d);
    }
    if let Some(t) = story["built"].as_i64().filter(|&t| t > 0) {
        let (y, m, d) = crate::util::ymd(t);
        let s = t.rem_euclid(86_400);
        v["datePublished"] = json!(format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60));
    }
    let based: Vec<&str> = story["refs"].as_array().into_iter().flatten().filter_map(|r| r["url"].as_str()).filter(|u| u.starts_with("http")).collect();
    if !based.is_empty() {
        v["isBasedOn"] = json!(based);
    }
    // "</script>" or "<!--" inside a string would end the element early.
    v.to_string().replace('<', "\\u003c").replace('>', "\\u003e").replace('&', "\\u0026")
}

/// A story id in a path: ids are letters, digits and dashes, but keep it safe.
fn urlencoding_path(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.~".contains(c) { c.to_string() } else { format!("%{:02X}", c as u32 & 0xff) }).collect()
}

/// The Markdown story_md writes, as plain HTML: headings, lists, paragraphs,
/// bold, italics and http(s) links. Anything else stays as escaped text.
pub fn md_html(md: &str) -> String {
    let mut out = String::new();
    let mut list: Option<&str> = None;
    let close = |out: &mut String, list: &mut Option<&str>| {
        if let Some(l) = list.take() {
            out.push_str(&format!("</{l}>"));
        }
    };
    for raw in md.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            close(&mut out, &mut list);
            continue;
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            close(&mut out, &mut list);
            out.push_str(&format!("<h{hashes}>{}</h{hashes}>", inline(trimmed[hashes..].trim())));
            continue;
        }
        let bullet = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* "));
        let numbered = trimmed.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit())).map(|(_, r)| r);
        if let Some((kind, text)) = bullet.map(|t| ("ul", t)).or(numbered.map(|t| ("ol", t))) {
            if list != Some(kind) {
                close(&mut out, &mut list);
                out.push_str(&format!("<{kind}>"));
                list = Some(kind);
            }
            let nested = line.len() - trimmed.len() >= 2;
            out.push_str(&format!("<li{}>{}</li>", if nested { " class=\"sub\"" } else { "" }, inline(text)));
            continue;
        }
        close(&mut out, &mut list);
        out.push_str(&format!("<p>{}</p>", inline(trimmed)));
    }
    close(&mut out, &mut list);
    out
}

/// One line's inline Markdown: [text](http…), **bold**, *italic*.
fn inline(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        let (before, from) = rest.split_at(i);
        out.push_str(&emphasis(before));
        // A labelled span, "[text]{.claim weight=high ...}": the labels are for the app.
        let label = from.find("]{.").filter(|&c| !from[1..c].contains('[')).and_then(|c| from[c + 2..].find('}').map(|e| (c, c + 3 + e)));
        if let Some((close, after)) = label {
            out.push_str(&emphasis(&from[1..close]));
            rest = &from[after..];
            continue;
        }
        let link = from.find("](").and_then(|m| from[m + 2..].find(')').map(|e| (m, m + 2 + e)));
        match link {
            Some((m, e)) if from[m + 2..e].starts_with("http") && !from[1..m].contains('[') => {
                let href = &from[m + 2..e];
                out.push_str(&format!("<a href=\"{}\" rel=\"noopener\">{}</a>", esc(href), emphasis(&from[1..m])));
                rest = &from[e + 1..];
            }
            _ => {
                out.push('[');
                rest = &from[1..];
            }
        }
    }
    out.push_str(&emphasis(rest));
    out
}

fn emphasis(s: &str) -> String {
    let e = esc(s);
    let mut out = String::new();
    let mut parts = e.split("**");
    if let Some(first) = parts.next() {
        out.push_str(&italics(first));
    }
    let mut bold = false;
    for p in parts {
        bold = !bold;
        out.push_str(if bold { "<strong>" } else { "</strong>" });
        out.push_str(&italics(p));
    }
    if bold {
        out.push_str("</strong>");
    }
    out
}

fn italics(s: &str) -> String {
    let n = s.matches('*').count();
    if n < 2 {
        return s.to_string();
    }
    let mut out = String::new();
    let mut open = false;
    let mut left = n - n % 2;
    for c in s.chars() {
        if c == '*' && left > 0 {
            out.push_str(if open { "</em>" } else { "<em>" });
            open = !open;
            left -= 1;
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta name=\"description\" content=\"Balanced news.\">\n<title>Altera News</title>\n</head>\n<body><main class=\"wrap\" id=\"main\" tabindex=\"-1\"></main></body></html>";

    fn story() -> Value {
        json!({
            "id": "d-1", "title": "Ledger confirms <flaw> & more", "dek": "Users are told to \"move funds\".",
            "lang": "en", "built": 1_766_000_000,
            "confirmed": [{"text": "Ledger says older versions are affected", "refs": [1]}],
            "refs": [{"url": "https://example.com/a", "title": "A", "outlet": "Example"}]
        })
    }

    #[test]
    fn a_story_page_names_the_story_not_the_front_page() {
        let p = story_page(BASE, "d-1", &story(), "https://n.example");
        assert!(p.contains("<title>Ledger confirms &lt;flaw&gt; &amp; more · Altera News</title>"), "{p}");
        assert!(p.contains("<meta name=\"description\" content=\"Users are told to &quot;move funds&quot;.\">"), "{p}");
        assert!(!p.contains("Balanced news."), "the site's description is replaced");
        assert!(p.contains("<link rel=\"canonical\" href=\"https://n.example/story/d-1\">"));
        assert!(p.contains("<meta property=\"og:title\" content=\"Ledger confirms &lt;flaw&gt; &amp; more\">"));
        assert!(p.contains("\"@type\":\"NewsArticle\""));
        assert!(p.contains("\"datePublished\":\"2025-12-17T19:33:20Z\""), "{p}");
        // The story itself is in <main>, for readers that run no script.
        assert!(p.contains("<article id=\"ssr\" class=\"art ssr\" data-id=\"d-1\" lang=\"en\"><h1>Ledger confirms &lt;flaw&gt; &amp; more</h1>"), "{p}");
        assert!(p.contains("Ledger says older versions are affected"));
        assert!(p.contains("<a href=\"https://example.com/a\" rel=\"noopener\">A</a>"), "{p}");
    }

    #[test]
    fn json_ld_cannot_close_its_script() {
        let mut st = story();
        st["title"] = json!("</script><script>alert(1)</script>");
        let p = story_page(BASE, "d-1", &st, "https://n.example");
        let ld = &p[p.find("application/ld+json").unwrap()..];
        let end = ld.find("</script>").unwrap();
        assert!(!ld[..end].contains('<'), "{}", &ld[..end]);
    }

    #[test]
    fn markdown_becomes_plain_html() {
        let h = md_html("# T\n\nA **b** and *c* [x](https://e.x/y?a=1&b=2) [y](javascript:z)\n\n- one\n  - two\n1. first\n");
        assert_eq!(
            h,
            "<h1>T</h1><p>A <strong>b</strong> and <em>c</em> <a href=\"https://e.x/y?a=1&amp;b=2\" rel=\"noopener\">x</a> [y](javascript:z)</p><ul><li>one</li><li class=\"sub\">two</li></ul><ol><li>first</li></ol>"
        );
    }

    #[test]
    fn labelled_spans_show_their_text_only() {
        assert_eq!(md_html("- [China pledged support]{.claim .reason weight=prior tone=1} (State Council)"), "<ul><li>China pledged support (State Council)</li></ul>");
    }

    #[test]
    fn titles() {
        assert_eq!(page_title("  "), "Altera News");
        assert_eq!(page_title("A"), "A · Altera News");
    }
}
