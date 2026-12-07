//! Reads the title, preview images, icons and the manifest link from the
//! HTML of a page. Everything is a candidate in priority order: the fetch
//! tries them one after the other and takes the first that works.

use scraper::{Html, Selector};
use url::Url;

#[derive(Debug, Default, PartialEq)]
pub struct PageMeta {
    pub title: Option<String>,
    /// Preview images, best first: `og:image`, `twitter:image`,
    /// `itemprop="image"`, `rel="image_src"`.
    pub images: Vec<Url>,
    /// `apple-touch-icon`, largest first.
    pub touch_icons: Vec<Url>,
    /// Other declared icons, best first: PNG (largest first), other
    /// formats, SVG. Root fallbacks like `/favicon.ico` are not included.
    pub icons: Vec<Url>,
    /// Web app manifest, which may list further icons.
    pub manifest: Option<Url>,
}

pub const MAX_TITLE_CHARS: usize = 300;
/// Candidates kept per list (a page could contain thousands).
const MAX_CANDIDATES: usize = 8;

pub fn parse(html: &str, page_url: &Url) -> PageMeta {
    // Title, meta tags and icons live in the head: the rest of the page is not needed.
    let head = match find_ascii_ci(html, "<body") {
        Some(end) => &html[..end],
        None => html,
    };
    if !nesting_within(head, MAX_NESTING) {
        tracing::info!("Page {page_url} is nested too deeply, not evaluated");
        return PageMeta::default();
    }
    let document = Html::parse_document(head);
    let selector = |s: &str| Selector::parse(s).expect("valid selector");

    // Respect <base href>, but only http(s).
    let base = document
        .select(&selector("base[href]"))
        .next()
        .and_then(|element| element.value().attr("href"))
        .and_then(|href| page_url.join(href).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .unwrap_or_else(|| page_url.clone());
    let resolve = |href: &str| {
        base.join(href.trim())
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
    };

    let mut og_title = None;
    let mut og_images = Vec::new();
    let mut twitter_images = Vec::new();
    let mut itemprop_images = Vec::new();
    for element in document.select(&selector("meta[content]")) {
        let element = element.value();
        let Some(content) = element.attr("content") else {
            continue;
        };
        let is_itemprop_image = element.attr("itemprop").is_some_and(|value| {
            value
                .split_ascii_whitespace()
                .any(|v| v.eq_ignore_ascii_case("image"))
        });
        if is_itemprop_image && let Some(url) = resolve(content) {
            push_unique(&mut itemprop_images, url);
        }
        let key = element
            .attr("property")
            .or_else(|| element.attr("name"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        match key.as_str() {
            "og:title" if og_title.is_none() => og_title = clean_title(content),
            "og:image" | "og:image:url" | "og:image:secure_url" => {
                if let Some(url) = resolve(content) {
                    push_unique(&mut og_images, url);
                }
            }
            "twitter:image" | "twitter:image:src" => {
                if let Some(url) = resolve(content) {
                    push_unique(&mut twitter_images, url);
                }
            }
            _ => {}
        }
    }

    let title = og_title.or_else(|| {
        document
            .select(&selector("title"))
            .next()
            .and_then(|element| clean_title(&element.text().collect::<String>()))
    });

    let mut image_src = Vec::new();
    let mut manifest = None;
    // (priority, size, URL); the higher, the better.
    let mut touch: Vec<(u32, u32, Url)> = Vec::new();
    let mut icons: Vec<(u32, u32, Url)> = Vec::new();
    for element in document.select(&selector("link[rel][href]")) {
        let element = element.value();
        let rel = element.attr("rel").unwrap_or_default().to_ascii_lowercase();
        let rels: Vec<&str> = rel.split_ascii_whitespace().collect();
        let Some(url) = element.attr("href").and_then(resolve) else {
            continue;
        };
        if rels.contains(&"manifest") {
            manifest.get_or_insert(url);
            continue;
        }
        if rels.contains(&"image_src") {
            push_unique(&mut image_src, url);
            continue;
        }
        let size = element
            .attr("sizes")
            .and_then(|sizes| sizes.split(['x', 'X']).next())
            .and_then(|width| width.trim().parse().ok())
            .unwrap_or(0);
        if rels.contains(&"apple-touch-icon") || rels.contains(&"apple-touch-icon-precomposed") {
            touch.push((0, size, url));
            continue;
        }
        if !rels.contains(&"icon") {
            continue;
        }
        let path = url.path().to_ascii_lowercase();
        let kind = element
            .attr("type")
            .unwrap_or_default()
            .to_ascii_lowercase();
        // SVG only as a last resort.
        let score = if kind.contains("svg") || path.ends_with(".svg") {
            1
        } else if kind.contains("png") || path.ends_with(".png") {
            3
        } else {
            2
        };
        icons.push((score, size, url));
    }

    let images = og_images
        .into_iter()
        .chain(twitter_images)
        .chain(itemprop_images)
        .chain(image_src)
        .fold(Vec::new(), |mut list, url| {
            push_unique(&mut list, url);
            list
        });

    PageMeta {
        title,
        images,
        touch_icons: best_first(touch),
        icons: best_first(icons),
        manifest,
    }
}

/// Adds `url` unless it is already there or the list is full.
fn push_unique(list: &mut Vec<Url>, url: Url) {
    if list.len() < MAX_CANDIDATES && !list.contains(&url) {
        list.push(url);
    }
}

/// Sorts by priority, then size, and keeps the best candidates.
fn best_first(mut candidates: Vec<(u32, u32, Url)>) -> Vec<Url> {
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    let mut list = Vec::new();
    for (_, _, url) in candidates {
        push_unique(&mut list, url);
    }
    list
}

/// Icons listed in a web app manifest, best first: bitmaps before SVG,
/// icons for any purpose before maskable ones, larger first. Monochrome-only
/// icons are skipped: they are single-coloured masks.
pub fn manifest_icons(json: &[u8], manifest_url: &Url) -> Vec<Url> {
    use serde_json::Value;

    let Ok(manifest) = serde_json::from_slice::<Value>(json) else {
        return Vec::new();
    };
    let Some(entries) = manifest.get("icons").and_then(Value::as_array) else {
        return Vec::new();
    };
    let text = |entry: &Value, key: &str| {
        entry
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let mut candidates = Vec::new();
    for entry in entries {
        let Some(url) = entry
            .get("src")
            .and_then(Value::as_str)
            .and_then(|src| manifest_url.join(src.trim()).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"))
        else {
            continue;
        };
        let purpose = text(entry, "purpose");
        let purposes: Vec<&str> = purpose.split_ascii_whitespace().collect();
        let any = purposes.is_empty() || purposes.contains(&"any");
        if !any && !purposes.contains(&"maskable") {
            continue;
        }
        let is_svg = text(entry, "type").contains("svg")
            || url.path().to_ascii_lowercase().ends_with(".svg");
        let score = match (is_svg, any) {
            (false, true) => 4,
            (false, false) => 3,
            (true, true) => 2,
            (true, false) => 1,
        };
        // "48x48 96x96": the largest width counts.
        let size = text(entry, "sizes")
            .split_ascii_whitespace()
            .filter_map(|size| size.split('x').next()?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        candidates.push((score, size, url));
    }
    best_first(candidates)
}

/// Position of `needle` (ASCII, case-insensitive) in `text`.
fn find_ascii_ci(text: &str, needle: &str) -> Option<usize> {
    text.as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Removes control characters, collapses whitespace and truncates.
pub fn clean_title(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE_CHARS)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Maximum allowed nesting depth of foreign HTML documents.
pub const MAX_NESTING: usize = 512;

/// Checks roughly and in linear time whether a document is nested deeper
/// than `limit`. The HTML parser needs quadratic time for deeply nested
/// elements (and the import recurses over the tree), so such documents are
/// rejected beforehand. Elements that close themselves or are closed
/// automatically by the parser (`<p>`, `<dt>`, `<li>` …) do not
/// count.
pub fn nesting_within(html: &str, limit: usize) -> bool {
    const IGNORED: &[&str] = &[
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
        "track", "wbr", "param", "keygen", "p", "dt", "dd", "li", "option", "optgroup", "tr", "td",
        "th", "thead", "tbody", "tfoot", "colgroup", "rb", "rt", "rp", "html", "head", "body",
    ];
    const RAW_TEXT: &[&str] = &["script", "style", "textarea", "title", "xmp", "noscript"];

    let bytes = html.as_bytes();
    let lower = |range: &[u8]| String::from_utf8_lossy(range).to_ascii_lowercase();
    let find = |from: usize, needle: &[u8]| {
        bytes[from.min(bytes.len())..]
            .windows(needle.len())
            .position(|window| window.eq_ignore_ascii_case(needle))
            .map(|offset| from + offset)
    };
    let mut stack: Vec<String> = Vec::new();
    let mut i = 0;
    while let Some(offset) = bytes[i..].iter().position(|&b| b == b'<') {
        let start = i + offset + 1;
        if bytes[start..].starts_with(b"!--") {
            i = find(start, b"-->").map_or(bytes.len(), |end| end + 3);
            continue;
        }
        let closing = bytes.get(start) == Some(&b'/');
        let name_start = start + usize::from(closing);
        let name_len = bytes[name_start..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len == 0 || !bytes[name_start].is_ascii_alphabetic() {
            i = start;
            continue;
        }
        let name = lower(&bytes[name_start..name_start + name_len]);
        let Some(end) = bytes[name_start..].iter().position(|&b| b == b'>') else {
            break;
        };
        let end = name_start + end;
        i = end + 1;

        if closing {
            // Like the browser: close up to the matching open element,
            // otherwise ignore.
            if let Some(position) = stack.iter().rposition(|open| *open == name) {
                stack.truncate(position);
            }
        } else if RAW_TEXT.contains(&name.as_str()) {
            // Content is not HTML (e.g. `a<b` in scripts).
            let closing_tag = format!("</{name}");
            i = find(i, closing_tag.as_bytes()).unwrap_or(bytes.len());
        } else if bytes[end - 1] != b'/' && !IGNORED.contains(&name.as_str()) {
            stack.push(name);
            if stack.len() > limit {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_title_image_and_icons() {
        let html = r#"<!doctype html><html><head>
            <title>  Page
              Title </title>
            <meta property="og:image" content="/images/preview.jpg">
            <link rel="icon" type="image/svg+xml" href="/icon.svg">
            <link rel="icon" href="/favicon-32.png" sizes="32x32">
            <link rel="icon" href="/favicon-16.png" sizes="16x16">
            <link rel="apple-touch-icon" href="https://cdn.example.com/apple.png">
            <link rel="stylesheet" href="/style.css">
            <link rel="icon" href="javascript:alert(1)">
        </head><body>Content</body></html>"#;
        let meta = parse(html, &Url::parse("https://example.com/article/1").unwrap());
        assert_eq!(meta.title.as_deref(), Some("Page Title"));
        let strings = |list: &[Url]| list.iter().map(|url| url.to_string()).collect::<Vec<_>>();
        assert_eq!(
            strings(&meta.images),
            ["https://example.com/images/preview.jpg"]
        );
        assert_eq!(
            strings(&meta.touch_icons),
            ["https://cdn.example.com/apple.png"]
        );
        assert_eq!(
            strings(&meta.icons),
            [
                "https://example.com/favicon-32.png",
                "https://example.com/favicon-16.png",
                "https://example.com/icon.svg",
            ]
        );
        assert_eq!(meta.manifest, None);
    }

    #[test]
    fn og_title_and_twitter_image() {
        let html = r#"<head><title>Page</title>
            <meta property="og:title" content="Better title">
            <meta name="twitter:image" content="https://example.com/t.png"></head>"#;
        let meta = parse(html, &Url::parse("https://example.com/").unwrap());
        assert_eq!(meta.title.as_deref(), Some("Better title"));
        assert_eq!(
            meta.images,
            [Url::parse("https://example.com/t.png").unwrap()]
        );
        assert!(meta.icons.is_empty());
    }

    #[test]
    fn preview_images_in_priority_order() {
        let html = r#"<head>
            <link rel="image_src" href="/src.jpg">
            <meta itemprop="image" content="/itemprop.jpg">
            <meta name="twitter:image" content="/twitter.jpg">
            <meta property="og:image" content="/og-1.jpg">
            <meta property="og:image" content="/og-2.jpg">
            <meta name="twitter:image:src" content="/og-1.jpg">
            <meta property="og:image" content="javascript:alert(1)">
        </head>"#;
        let meta = parse(html, &Url::parse("https://example.com/a/b").unwrap());
        let images: Vec<&str> = meta.images.iter().map(Url::as_str).collect();
        assert_eq!(
            images,
            [
                "https://example.com/og-1.jpg",
                "https://example.com/og-2.jpg",
                "https://example.com/twitter.jpg",
                "https://example.com/itemprop.jpg",
                "https://example.com/src.jpg",
            ]
        );
    }

    #[test]
    fn touch_icons_and_manifest() {
        let html = r#"<head>
            <link rel="apple-touch-icon" href="/touch-120.png" sizes="120x120">
            <link rel="apple-touch-icon-precomposed" href="/touch-180.png" sizes="180x180">
            <link rel="shortcut icon" href="/favicon.ico">
            <link rel="manifest" href="/site.webmanifest">
            <link rel="manifest" href="/second.webmanifest">
        </head>"#;
        let meta = parse(html, &Url::parse("https://example.com/").unwrap());
        let touch: Vec<&str> = meta.touch_icons.iter().map(Url::as_str).collect();
        assert_eq!(
            touch,
            [
                "https://example.com/touch-180.png",
                "https://example.com/touch-120.png",
            ]
        );
        assert_eq!(meta.icons[0].as_str(), "https://example.com/favicon.ico");
        assert_eq!(
            meta.manifest.unwrap().as_str(),
            "https://example.com/site.webmanifest"
        );
    }

    #[test]
    fn candidate_lists_are_limited() {
        let html = format!(
            "<head>{}</head>",
            (0..1000)
                .map(|i| format!(r#"<link rel="icon" href="/{i}.png" sizes="{i}x{i}">"#))
                .collect::<String>()
        );
        let meta = parse(&html, &Url::parse("https://example.com/").unwrap());
        assert_eq!(meta.icons.len(), MAX_CANDIDATES);
        assert_eq!(meta.icons[0].as_str(), "https://example.com/999.png");
    }

    #[test]
    fn manifest_icons_best_first() {
        let json = br#"{"name": "App", "icons": [
            {"src": "icons/mono.png", "sizes": "512x512", "purpose": "monochrome"},
            {"src": "icons/vector.svg", "type": "image/svg+xml", "sizes": "any"},
            {"src": "icons/mask.png", "sizes": "512x512", "purpose": "maskable"},
            {"src": "icons/small.png", "sizes": "48x48 96x96"},
            {"src": "icons/large.png", "sizes": "192x192", "purpose": "any maskable"},
            {"src": "javascript:alert(1)"},
            {"sizes": "512x512"}
        ]}"#;
        let url = Url::parse("https://example.com/app/manifest.json").unwrap();
        let icons: Vec<String> = manifest_icons(json, &url)
            .iter()
            .map(|url| url.to_string())
            .collect();
        assert_eq!(
            icons,
            [
                "https://example.com/app/icons/large.png",
                "https://example.com/app/icons/small.png",
                "https://example.com/app/icons/mask.png",
                "https://example.com/app/icons/vector.svg",
            ]
        );
    }

    #[test]
    fn broken_manifests() {
        let url = Url::parse("https://example.com/manifest.json").unwrap();
        for json in [
            &b"not json"[..],
            b"[]",
            b"{}",
            br#"{"icons": "x"}"#,
            br#"{"icons": [1, null]}"#,
        ] {
            assert!(manifest_icons(json, &url).is_empty());
        }
    }

    #[test]
    fn nesting() {
        assert!(nesting_within("<div><div><span>x</span></div></div>", 3));
        assert!(!nesting_within(&"<div>".repeat(600), 512));
        // Automatically closed and empty elements do not count
        assert!(nesting_within(
            &"<dt><p><li><br><img src=x>".repeat(5000),
            10
        ));
        // Mismatched closing tags do not reduce the depth
        assert!(!nesting_within(&"<div></span></p>".repeat(600), 512));
        // Scripts and comments are skipped
        assert!(nesting_within(
            &format!(
                "<script>{}</script><!-- {} -->",
                "a<b ".repeat(1000),
                "<div>".repeat(1000)
            ),
            10
        ));
        // A bookmark export with many entries is flat
        let export = format!(
            "<DL><p>{}</DL>",
            "<DT><A HREF=\"https://a/\">a</A>
"
            .repeat(10_000)
        );
        assert!(nesting_within(&export, 10));
    }

    #[test]
    fn deep_page_is_not_parsed() {
        let html = format!("<title>T</title>{}", "<div>".repeat(200_000));
        let started = std::time::Instant::now();
        let meta = parse(&html, &Url::parse("https://example.com/").unwrap());
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        assert_eq!(meta.title, None);
        // Only the head is read
        let html = format!("<title>T</title><body>{}", "<div>".repeat(200_000));
        assert_eq!(
            parse(&html, &Url::parse("https://example.com/").unwrap())
                .title
                .as_deref(),
            Some("T")
        );
    }

    #[test]
    fn empty_page() {
        let meta = parse("", &Url::parse("https://example.com/x").unwrap());
        assert_eq!(meta.title, None);
        assert_eq!(meta, PageMeta::default());
    }
}
