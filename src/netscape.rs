//! Import and export in the Netscape bookmark format (known to all browsers).
//!
//! Structure: `<DL>` contains `<DT>` entries; a folder is `<DT><H3>Name</H3><DL>…</DL>`,
//! a bookmark `<DT><A HREF="…" ADD_DATE="…">Title</A>`. Depending on the file, the
//! HTML parser puts the `<DL>` inside or next to the `<DT>`; both are understood.

use std::fmt::Write;

use scraper::{ElementRef, Html};

use crate::library::{Bookmark, Folder};

/// Maximum number of bookmarks or folders per import.
pub const MAX_BOOKMARKS: usize = 50_000;
pub const MAX_FOLDERS: usize = 10_000;
/// Deeper nested folders are put into the folder on this level.
pub const MAX_DEPTH: usize = 32;

#[derive(Debug, Default, PartialEq)]
pub struct ImportFolder {
    pub name: String,
    pub add_date: Option<i64>,
    pub folders: Vec<ImportFolder>,
    pub bookmarks: Vec<ImportBookmark>,
}

#[derive(Debug, PartialEq)]
pub struct ImportBookmark {
    pub url: String,
    pub title: String,
    pub add_date: Option<i64>,
}

#[derive(Default)]
struct Counter {
    bookmarks: usize,
    folders: usize,
    /// Entries left out because of the limits.
    dropped: usize,
}

/// Maximum recursion depth when walking the document (in addition to the
/// nesting check before parsing).
const MAX_RECURSION: usize = 2 * crate::meta::MAX_NESTING;

/// Reads the file. The root folder (without a name) stands for the top level.
/// Documents nested too deeply are rejected (parser and recursion
/// would otherwise be vulnerable).
pub fn parse(html: &str) -> Result<(ImportFolder, usize), &'static str> {
    if !crate::meta::nesting_within(html, crate::meta::MAX_NESTING) {
        return Err("The file is nested too deeply.");
    }
    let document = Html::parse_document(html);
    let mut root = ImportFolder::default();
    let mut counter = Counter::default();
    walk(document.root_element(), &mut root, 0, 0, &mut counter);
    Ok((root, counter.dropped))
}

/// Walks the children of `element`. Returns a folder just created via `<H3>`
/// whose `<DL>` has not been found yet (index into `current.folders`).
fn walk(
    element: ElementRef,
    current: &mut ImportFolder,
    depth: usize,
    level: usize,
    counter: &mut Counter,
) -> Option<usize> {
    if level > MAX_RECURSION {
        counter.dropped += 1;
        return None;
    }
    let mut pending: Option<usize> = None;
    for child in element.children().filter_map(ElementRef::wrap) {
        visit(child, current, depth, level, counter, &mut pending);
    }
    pending
}

/// Processes an element. `pending` is a folder just created via `<H3>`
/// (index into `current.folders`) whose `<DL>` may still follow.
fn visit(
    child: ElementRef,
    current: &mut ImportFolder,
    depth: usize,
    level: usize,
    counter: &mut Counter,
    pending: &mut Option<usize>,
) {
    match child.value().name() {
        "h3" => {
            if counter.folders >= MAX_FOLDERS || depth >= MAX_DEPTH {
                // Content goes into the current folder.
                if counter.folders >= MAX_FOLDERS {
                    counter.dropped += 1;
                }
                *pending = None;
                return;
            }
            counter.folders += 1;
            current.folders.push(ImportFolder {
                name: heading_text(child),
                add_date: date(child),
                ..Default::default()
            });
            let index = current.folders.len() - 1;
            *pending = Some(index);

            // Broken files: an unclosed <H3> contains its <DL> and all
            // following siblings. Everything up to and including the first <DL>
            // belongs into this folder, the rest into the current level.
            let mut list_seen = false;
            for inner in child.children().filter_map(ElementRef::wrap) {
                if list_seen {
                    visit(inner, current, depth, level + 1, counter, pending);
                } else {
                    let is_list = inner.value().name() == "dl";
                    let folder = &mut current.folders[index];
                    let mut inner_pending = None;
                    if is_list {
                        walk(inner, folder, depth + 1, level + 1, counter);
                        list_seen = true;
                        *pending = None;
                    } else if inner.value().name() == "a" {
                        // An <A> in a heading is a copy of an unclosed link
                        // before it, not a bookmark of its own.
                        for nested in inner.children().filter_map(ElementRef::wrap) {
                            visit(
                                nested,
                                folder,
                                depth + 1,
                                level + 1,
                                counter,
                                &mut inner_pending,
                            );
                        }
                    } else {
                        visit(
                            inner,
                            folder,
                            depth + 1,
                            level + 1,
                            counter,
                            &mut inner_pending,
                        );
                    }
                }
            }
        }
        "dl" => match pending.take() {
            Some(index) => {
                let folder = &mut current.folders[index];
                walk(child, folder, depth + 1, level + 1, counter);
            }
            None => {
                walk(child, current, depth, level + 1, counter);
            }
        },
        "a" => {
            // Copy of an unclosed <A> that the parser wraps around following
            // entries (no text of its own, only structure): only the content counts.
            let own_text = child
                .children()
                .any(|node| node.value().as_text().is_some_and(|t| !t.trim().is_empty()));
            let has_elements = child.children().any(|node| node.value().is_element());
            if !own_text && has_elements {
                for inner in child.children().filter_map(ElementRef::wrap) {
                    visit(inner, current, depth, level + 1, counter, pending);
                }
                return;
            }
            let Some(url) = child.value().attr("href") else {
                return;
            };
            if counter.bookmarks >= MAX_BOOKMARKS {
                counter.dropped += 1;
                return;
            }
            // Copies of the same link directly after each other (created when
            // parsing unclosed <A>) are taken over only once.
            let url = url.trim();
            if current.bookmarks.last().is_some_and(|last| last.url == url) {
                return;
            }
            counter.bookmarks += 1;
            current.bookmarks.push(ImportBookmark {
                url: url.to_string(),
                title: text(child),
                add_date: date(child),
            });
            // Broken files: an unclosed <A> contains the following entries.
            // Do not count their links twice, but take them over.
            if child.children().any(|node| node.value().is_element()) {
                for inner in child.children().filter_map(ElementRef::wrap) {
                    visit(inner, current, depth, level + 1, counter, pending);
                }
            }
        }
        // DT, P, DD, BODY etc.: content belongs to the same level. A folder
        // created in it may have its DL as the next sibling.
        _ => {
            if let Some(index) = walk(child, current, depth, level + 1, counter) {
                *pending = Some(index);
            }
        }
    }
}

/// Name of a folder: only the own text of the <H3>, not that of
/// elements accidentally inside it.
fn heading_text(element: ElementRef) -> String {
    let own: String = element
        .children()
        .filter_map(|node| node.value().as_text().map(|text| text.to_string()))
        .collect();
    let own = own.split_whitespace().collect::<Vec<_>>().join(" ");
    if own.is_empty() { text(element) } else { own }
}

/// Reads the file as UTF-8. Older exports (Internet Explorer, Netscape)
/// are often encoded as Windows-1252 or ISO-8859-1: if the file is not
/// valid UTF-8, it is read that way.
pub fn decode(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.strip_prefix('\u{feff}').unwrap_or(text).to_string();
    }
    // Windows-1252: 0x80–0x9F differ from ISO-8859-1.
    const HIGH: [char; 32] = [
        '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}',
        '\u{8f}', '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}',
        '\u{2014}', '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}',
        '\u{178}',
    ];
    bytes
        .iter()
        .map(|&byte| match byte {
            0x80..=0x9f => HIGH[usize::from(byte - 0x80)],
            _ => char::from(byte),
        })
        .collect()
}

fn text(element: ElementRef) -> String {
    element
        .text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// `ADD_DATE` in seconds. Some programs write milliseconds or microseconds.
fn date(element: ElementRef) -> Option<i64> {
    let mut value: i64 = element.value().attr("add_date")?.trim().parse().ok()?;
    while value > 100_000_000_000 {
        value /= 1000;
    }
    (value > 0).then_some(value)
}

/// Writes all folders and bookmarks. All texts are HTML-escaped.
pub fn export(folders: &[Folder], bookmarks: &[Bookmark]) -> String {
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n\
         <!-- Exported from SEBO. -->\n\
         <META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n\
         <TITLE>Bookmarks</TITLE>\n\
         <H1>Bookmarks</H1>\n",
    );
    write_level(&mut out, None, folders, bookmarks, 0);
    out
}

fn write_level(
    out: &mut String,
    parent: Option<i64>,
    folders: &[Folder],
    bookmarks: &[Bookmark],
    depth: usize,
) {
    let indent = "    ".repeat(depth);
    out.push_str(&indent);
    out.push_str("<DL><p>\n");
    // Protection against cycles in damaged data.
    if depth < 256 {
        for folder in folders.iter().filter(|f| f.parent_id == parent) {
            let _ = writeln!(
                out,
                "{indent}    <DT><H3 ADD_DATE=\"{}\">{}</H3>",
                folder.created_at,
                escape(&folder.name)
            );
            write_level(out, Some(folder.id), folders, bookmarks, depth + 1);
        }
    }
    for bookmark in bookmarks.iter().filter(|b| b.folder_id == parent) {
        let _ = writeln!(
            out,
            "{indent}    <DT><A HREF=\"{}\" ADD_DATE=\"{}\" LAST_MODIFIED=\"{}\">{}</A>",
            escape(&bookmark.url),
            bookmark.created_at,
            bookmark.updated_at,
            escape(&bookmark.title)
        );
    }
    out.push_str(&indent);
    out.push_str("</DL><p>\n");
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::MetaStatus;

    const FIREFOX: &str = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks Menu</H1>
<DL><p>
    <DT><A HREF="https://top.example/" ADD_DATE="1700000000">Top</A>
    <DT><H3 ADD_DATE="1600000000">Development</H3>
    <DL><p>
        <DT><A HREF="https://www.rust-lang.org/" ADD_DATE="1700000001123">Rust &amp; Co</A>
        <DT><H3>Empty</H3>
        <DL><p>
        </DL><p>
        <DT><H3>Deep</H3>
        <DL><p>
            <DT><A HREF="javascript:alert(1)">Evil</A>
            <DT><A HREF="place:sort=8">Firefox query</A>
        </DL><p>
    </DL><p>
    <DT><A>no address</A>
</DL>"#;

    #[test]
    fn reads_folder_structure() {
        let (root, dropped) = parse(FIREFOX).unwrap();
        assert_eq!(dropped, 0);
        assert_eq!(root.bookmarks.len(), 1);
        assert_eq!(root.bookmarks[0].url, "https://top.example/");
        assert_eq!(root.bookmarks[0].add_date, Some(1_700_000_000));
        assert_eq!(root.folders.len(), 1);
        let dev = &root.folders[0];
        assert_eq!(dev.name, "Development");
        assert_eq!(dev.add_date, Some(1_600_000_000));
        assert_eq!(dev.bookmarks[0].title, "Rust & Co");
        // Milliseconds become seconds
        assert_eq!(dev.bookmarks[0].add_date, Some(1_700_000_001));
        let names: Vec<_> = dev.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["Empty", "Deep"]);
        assert_eq!(dev.folders[1].bookmarks.len(), 2);
    }

    #[test]
    fn dl_next_to_dt_is_recognized() {
        // Some programs close the DT, the DL is then next to it.
        let html = "<DL><DT><H3>A</H3></DT><DL><DT><A HREF='https://a.example/'>a</A></DT></DL>\
                    <DT><A HREF='https://b.example/'>b</A></DT></DL>";
        let (root, _) = parse(html).unwrap();
        assert_eq!(root.folders.len(), 1);
        assert_eq!(root.folders[0].bookmarks[0].url, "https://a.example/");
        assert_eq!(root.bookmarks[0].url, "https://b.example/");
    }

    #[test]
    fn limits_depth() {
        let mut html = String::new();
        for i in 0..(MAX_DEPTH + 10) {
            let _ = write!(html, "<DL><DT><H3>{i}</H3>");
        }
        html.push_str("<DL><DT><A HREF='https://deep.example/'>x</A></DL>");
        let (root, _) = parse(&html).unwrap();
        let mut depth = 0;
        let mut folder = &root;
        while let Some(child) = folder.folders.first() {
            folder = child;
            depth += 1;
        }
        assert_eq!(depth, MAX_DEPTH);
        assert_eq!(folder.bookmarks[0].url, "https://deep.example/");
    }

    #[test]
    fn broken_html() {
        let html = "<DL><p><DT><H3>Open<DL><DT><A HREF=\"http://10.3.0.1/\">no end                    <DT><A HREF=http://10.3.0.2/>no quotes</a></DL>                    <DT><H3>More</H3><DL><DT><A HREF=\"http://10.3.0.3/\">inside";
        let (root, _) = parse(html).unwrap();
        let mut urls = Vec::new();
        let mut names = Vec::new();
        fn collect<'a>(f: &'a ImportFolder, urls: &mut Vec<&'a str>, names: &mut Vec<&'a str>) {
            urls.extend(f.bookmarks.iter().map(|b| b.url.as_str()));
            for child in &f.folders {
                names.push(child.name.as_str());
                collect(child, urls, names);
            }
        }
        collect(&root, &mut urls, &mut names);
        urls.sort_unstable();
        assert_eq!(
            urls,
            ["http://10.3.0.1/", "http://10.3.0.2/", "http://10.3.0.3/"]
        );
        assert_eq!(names[0], "Open");
        assert!(names.contains(&"More"));
    }

    fn urls(folder: &ImportFolder) -> Vec<String> {
        folder.bookmarks.iter().map(|b| b.url.clone()).collect()
    }

    #[test]
    fn unclosed_h3_with_siblings() {
        let html = r#"<DL><DT><H3>F21a<DL><DT><A HREF="http://a/">a</A></DL><DT><H3>F21b</H3><DL><DT><A HREF="http://b/">b</A></DL></DL>"#;
        let (root, _) = parse(html).unwrap();
        let names: Vec<_> = root.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["F21a", "F21b"]);
        assert_eq!(urls(&root.folders[0]), ["http://a/"]);
        assert_eq!(urls(&root.folders[1]), ["http://b/"]);

        let html = r#"<DL><DT><H3>F23a<DL><DT><A HREF="http://a/">a</A></DL><DT><A HREF="http://c/">c</A></DL>"#;
        let (root, _) = parse(html).unwrap();
        assert_eq!(urls(&root.folders[0]), ["http://a/"]);
        assert_eq!(urls(&root), ["http://c/"]);
    }

    #[test]
    fn unclosed_links_are_not_counted_twice() {
        let html = r#"<DL><DT><H3>F22a</H3><DL><DT><A HREF="http://a/">a<DT><A HREF="http://b/">b</DL><DT><H3>F22b</H3><DL><DT><A HREF="http://c/">c</A></DL></DL>"#;
        let (root, _) = parse(html).unwrap();
        let mut all = Vec::new();
        fn collect(folder: &ImportFolder, all: &mut Vec<String>) {
            all.extend(folder.bookmarks.iter().map(|b| b.url.clone()));
            for child in &folder.folders {
                collect(child, all);
            }
        }
        collect(&root, &mut all);
        all.sort();
        assert_eq!(all, ["http://a/", "http://b/", "http://c/"]);
    }

    #[test]
    fn charset() {
        assert_eq!(decode("Grüße".as_bytes()), "Grüße");
        assert_eq!(decode(b"Gr\xfc\xdfe aus K\xf6ln \x80"), "Grüße aus Köln €");
        assert_eq!(decode("\u{feff}<DL>".as_bytes()), "<DL>");
    }

    #[test]
    fn deep_files_are_rejected() {
        assert!(parse(&"<div>".repeat(10_000)).is_err());
        assert!(parse(&"<dl>".repeat(10_000)).is_err());
        let started = std::time::Instant::now();
        assert!(parse(&"<div>".repeat(4_000_000)).is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    #[test]
    fn export_escapes_and_can_be_read_back() {
        let folders = vec![Folder {
            id: 1,
            parent_id: None,
            group_id: None,
            name: "<Folder> & \"Quote\"".into(),
            icon: None,
            color: None,
            position: 0,
            created_at: 5,
        }];
        let bookmark = |id, folder_id, url: &str, title: &str| Bookmark {
            id,
            folder_id,
            group_id: None,
            url: url.into(),
            title: title.into(),
            image: None,
            icon: None,
            meta_status: MetaStatus::Done,
            favorite: false,
            created_at: 10,
            updated_at: 11,
        };
        let bookmarks = vec![
            bookmark(
                1,
                Some(1),
                "https://a.example/?x=1&y=\"2\"",
                "<script>alert(1)</script>",
            ),
            bookmark(2, None, "https://b.example/", "B"),
        ];
        let html = export(&folders, &bookmarks);
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("x=1&amp;y=&quot;2&quot;"));

        let (root, _) = parse(&html).unwrap();
        assert_eq!(root.folders[0].name, "<Folder> & \"Quote\"");
        assert_eq!(
            root.folders[0].bookmarks[0].url,
            "https://a.example/?x=1&y=\"2\""
        );
        assert_eq!(
            root.folders[0].bookmarks[0].title,
            "<script>alert(1)</script>"
        );
        assert_eq!(root.bookmarks[0].add_date, Some(10));
    }
}
