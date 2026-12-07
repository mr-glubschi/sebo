//! Background fetch of title, preview image and favicon.
//!
//! Open bookmarks are stored with `meta_status = 'pending'` in the database,
//! so nothing is lost after a restart. At most `PARALLEL` bookmarks
//! are fetched at the same time. Every attempt is counted; after
//! `library::MAX_FETCH_ATTEMPTS` (e.g. because the container crashed
//! while processing) the bookmark counts as failed.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use tokio::{
    sync::Semaphore,
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use url::Url;

use crate::{
    images,
    library::{self, FetchResult, MetaStatus},
    meta,
    net::{FetchError, Fetcher},
    state::AppState,
};

const PARALLEL: usize = 4;
const BATCH: usize = 16;
pub const MAX_HTML_BYTES: usize = 1024 * 1024;
pub const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 100 * 1024;
/// Preview image candidates tried per bookmark.
const MAX_IMAGE_ATTEMPTS: usize = 3;
/// Icons declared by the page (touch icon, manifest, `rel="icon"`) tried
/// per bookmark. `/apple-touch-icon.png` and `/favicon.ico` come on top.
const MAX_ICON_ATTEMPTS: usize = 4;
/// Icons declared by the home page, tried if nothing else worked.
const MAX_HOME_ICON_ATTEMPTS: usize = 2;
const IDLE_CHECK: Duration = Duration::from_secs(60);
/// Overall deadline for the page, preview image and favicons of a bookmark.
/// What was found until then is kept, remaining candidates are skipped.
const FETCH_DEADLINE: Duration = Duration::from_secs(30);
/// Safety net on top of `FETCH_DEADLINE` in case a step does not stop in time.
const HARD_DEADLINE: Duration = Duration::from_secs(40);
/// Deadline for CPU-intensive work (HTML parsing, images).
const CPU_DEADLINE: Duration = Duration::from_secs(10);

/// Limits CPU- and memory-intensive image processing to two
/// tasks at a time, independent of the number of parallel fetches.
static CPU: Semaphore = Semaphore::const_new(2);

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        // Running fetches: task ID → bookmark ID. Freed slots are refilled
        // immediately, so one slow fetch does not hold up the others.
        let mut tasks = JoinSet::new();
        let mut running: HashMap<tokio::task::Id, i64> = HashMap::new();
        loop {
            let free = PARALLEL - tasks.len();
            if free > 0 {
                let busy: HashSet<i64> = running.values().copied().collect();
                let ids = state
                    .db
                    .call(move |conn| {
                        library::fail_exhausted(conn)?;
                        library::pending_ids(conn, BATCH + PARALLEL)
                    })
                    .await;
                match ids {
                    Ok(ids) => {
                        for id in ids.into_iter().filter(|id| !busy.contains(id)).take(free) {
                            let task_state = state.clone();
                            let handle = tasks.spawn(async move { process(&task_state, id).await });
                            running.insert(handle.id(), id);
                        }
                    }
                    Err(error) => {
                        tracing::error!("Cannot read open bookmarks: {error}");
                        if tasks.is_empty() {
                            tokio::time::sleep(IDLE_CHECK).await;
                            continue;
                        }
                    }
                }
            }

            if tasks.is_empty() {
                tokio::select! {
                    () = state.worker.notified() => {}
                    () = tokio::time::sleep(IDLE_CHECK) => {}
                }
                continue;
            }

            tokio::select! {
                Some(finished) = tasks.join_next_with_id() => {
                    let id = match finished {
                        Ok((id, ())) => id,
                        Err(error) => {
                            tracing::error!("Fetch aborted: {error}");
                            error.id()
                        }
                    };
                    running.remove(&id);
                }
                // New bookmarks: fill free slots right away.
                () = state.worker.notified(), if tasks.len() < PARALLEL => {}
            }
        }
    });
}

pub(crate) async fn process(state: &AppState, id: i64) {
    // Count the attempt before doing the work.
    let url = match state
        .db
        .call(move |conn| library::begin_fetch(conn, id))
        .await
    {
        Ok(Some(url)) => url,
        Ok(None) => return,
        Err(error) => {
            tracing::error!("Cannot read bookmark {id}: {error}");
            return;
        }
    };

    let mut files = NewFiles::default();
    let result = match Url::parse(&url) {
        Ok(parsed) => {
            let deadline = Instant::now() + FETCH_DEADLINE;
            let work = fetch_all(
                &state.fetcher,
                &parsed,
                &state.images_dir,
                id,
                &mut files,
                deadline,
            );
            match timeout(HARD_DEADLINE, work).await {
                Ok(result) => result,
                Err(_) => {
                    tracing::info!("Fetching {url} took too long");
                    files.discard().await;
                    FetchResult::failed()
                }
            }
        }
        Err(_) => FetchResult::failed(),
    };
    tracing::debug!("Bookmark {id}: {:?}", result.status);

    let stored = state
        .db
        .call(move |conn| library::store_fetch_result(conn, id, &url, &result))
        .await;
    match stored {
        Ok(true) => files.commit().await,
        // The bookmark was deleted or its URL changed in the meantime:
        // the new images no longer belong to it.
        Ok(false) => {
            tracing::debug!("Bookmark {id} changed during the fetch");
            files.discard().await;
        }
        Err(error) => {
            tracing::error!("Cannot store result for bookmark {id}: {error}");
            files.discard().await;
        }
    }
}

/// Newly written images. They are first stored under a temporary name
/// and only take over once the database has been updated.
#[derive(Default)]
struct NewFiles(Vec<(PathBuf, PathBuf)>);

impl NewFiles {
    async fn write(&mut self, target: PathBuf, bytes: &[u8]) -> bool {
        let temporary = target.with_extension("new");
        match tokio::fs::write(&temporary, bytes).await {
            Ok(()) => {
                self.0.push((temporary, target));
                true
            }
            Err(error) => {
                tracing::error!("Cannot store image {}: {error}", target.display());
                let _ = tokio::fs::remove_file(&temporary).await;
                false
            }
        }
    }

    async fn commit(self) {
        for (temporary, target) in self.0 {
            if let Err(error) = tokio::fs::rename(&temporary, &target).await {
                tracing::error!("Cannot take over image {}: {error}", target.display());
                let _ = tokio::fs::remove_file(&temporary).await;
            }
        }
    }

    async fn discard(&mut self) {
        for (temporary, _) in self.0.drain(..) {
            let _ = tokio::fs::remove_file(&temporary).await;
        }
    }
}

/// Fetches the page, preview image and favicon. Each list of candidates is
/// tried in priority order; the first image that can be fetched and
/// processed wins, the rest is not requested.
async fn fetch_all(
    fetcher: &Fetcher,
    url: &Url,
    images_dir: &Path,
    id: i64,
    files: &mut NewFiles,
    deadline: Instant,
) -> FetchResult {
    let mut result = FetchResult {
        status: MetaStatus::Done,
        title: None,
        has_image: false,
        has_icon: false,
    };

    let (page, page_url) = match timeout_at(deadline, fetch_page(fetcher, url)).await {
        Ok(Ok(page)) => page,
        Ok(Err(FetchError::Blocked)) => {
            result.status = MetaStatus::Skipped;
            return result;
        }
        Ok(Err(error)) => {
            tracing::info!("Cannot fetch page {url}: {error}");
            result.status = MetaStatus::Failed;
            if !server_answered(&error) {
                return result;
            }
            // Try the icons at the usual places anyway, many sites only block bots.
            (meta::PageMeta::default(), url.clone())
        }
        Err(_) => {
            tracing::info!("Fetching page {url} took too long");
            return FetchResult::failed();
        }
    };
    result.title = page.title;

    let images = page.images.iter().take(MAX_IMAGE_ATTEMPTS);
    if let Some(bytes) = first_processed(fetcher, images, images::process_og, deadline).await {
        result.has_image = files
            .write(library::image_path(images_dir, id), &bytes)
            .await;
    }

    // 1. apple-touch-icon, 2. manifest (only without touch icon),
    // 3. rel="icon", 4. /apple-touch-icon.png and /favicon.ico.
    let mut declared = page.touch_icons;
    if declared.is_empty()
        && let Some(manifest) = &page.manifest
        && let Ok(icons) = timeout_at(deadline, fetch_manifest_icons(fetcher, manifest)).await
    {
        declared.extend(icons.into_iter().take(1));
    }
    declared.extend(page.icons);
    let mut candidates: Vec<Url> = declared.into_iter().take(MAX_ICON_ATTEMPTS).collect();
    candidates.extend(root_icons(&page_url));
    let mut icon =
        first_processed(fetcher, candidates.iter(), images::process_icon, deadline).await;

    // 5. Icons of the home page, e.g. for a subpage without its own.
    // Not if the bookmark already is the home page (which may redirect).
    if icon.is_none()
        && home_page(url).is_some()
        && let Some(home) = home_page(&page_url)
        && let Ok(Ok((home_page, home_url))) =
            timeout_at(deadline, fetch_page(fetcher, &home)).await
    {
        let home_candidates: Vec<Url> = home_page
            .touch_icons
            .into_iter()
            .chain(home_page.icons)
            .take(MAX_HOME_ICON_ATTEMPTS)
            // A redirect to another host (e.g. www.) has its own root icons.
            .chain(root_icons(&home_url))
            .filter(|url| !candidates.contains(url))
            .collect();
        icon = first_processed(
            fetcher,
            home_candidates.iter(),
            images::process_icon,
            deadline,
        )
        .await;
    }

    if let Some(bytes) = icon {
        result.has_icon = files
            .write(library::icon_path(images_dir, id), &bytes)
            .await;
    }
    result
}

/// Icons at the usual places of a site, also without any HTML.
fn root_icons(page_url: &Url) -> Vec<Url> {
    ["/apple-touch-icon.png", "/favicon.ico"]
        .into_iter()
        .filter_map(|path| page_url.join(path).ok())
        .collect()
}

/// Whether the server answered at all. If it is unreachable (DNS, connection,
/// timeout), further requests to it would only wait for timeouts.
fn server_answered(error: &FetchError) -> bool {
    matches!(error, FetchError::Status(_) | FetchError::TooLarge)
}

/// The home page of the site, unless `page_url` already is it.
fn home_page(page_url: &Url) -> Option<Url> {
    if page_url.path() == "/" && page_url.query().is_none() {
        return None;
    }
    page_url.join("/").ok()
}

/// The first candidate that can be fetched and processed.
async fn first_processed<'a>(
    fetcher: &Fetcher,
    candidates: impl Iterator<Item = &'a Url>,
    process: fn(&[u8]) -> Result<Vec<u8>, String>,
    deadline: Instant,
) -> Option<Vec<u8>> {
    for url in candidates {
        match timeout_at(deadline, fetch_processed(fetcher, url, process)).await {
            Ok(Some(bytes)) => return Some(bytes),
            Ok(None) => {}
            Err(_) => {
                tracing::debug!("No time left for {url}");
                return None;
            }
        }
    }
    None
}

async fn fetch_manifest_icons(fetcher: &Fetcher, manifest: &Url) -> Vec<Url> {
    let accept = "application/manifest+json,application/json;q=0.9,*/*;q=0.5";
    let response = match fetcher
        .get(manifest, accept, MAX_MANIFEST_BYTES, false)
        .await
    {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!("Cannot fetch manifest {manifest}: {error}");
            return Vec::new();
        }
    };
    let url = response.url;
    let body = response.body;
    run_limited(move || Ok(meta::manifest_icons(&body, &url)))
        .await
        .unwrap_or_default()
}

/// Fetches only the title of a page (for the "+" dialog).
pub async fn fetch_title(fetcher: &Fetcher, url: &Url) -> Option<String> {
    timeout(FETCH_DEADLINE, fetch_page(fetcher, url))
        .await
        .ok()?
        .ok()
        .and_then(|(page, _)| page.title)
}

/// The page's metadata and its final URL (after redirects).
async fn fetch_page(fetcher: &Fetcher, url: &Url) -> Result<(meta::PageMeta, Url), FetchError> {
    let response = fetcher
        .get(
            url,
            "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5",
            MAX_HTML_BYTES,
            true,
        )
        .await?;
    let is_html = response
        .content_type
        .as_deref()
        .is_none_or(|kind| kind.contains("html"));
    if !is_html {
        // Direct link to a PDF, image etc.: no HTML to evaluate.
        return Ok((meta::PageMeta::default(), response.url));
    }
    let html = String::from_utf8_lossy(&response.body).into_owned();
    let final_url = response.url;
    let parse_url = final_url.clone();
    let page = run_limited(move || Ok(meta::parse(&html, &parse_url)))
        .await
        .map_err(FetchError::Other)?;
    Ok((page, final_url))
}

async fn fetch_processed(
    fetcher: &Fetcher,
    url: &Url,
    process: fn(&[u8]) -> Result<Vec<u8>, String>,
) -> Option<Vec<u8>> {
    let response = fetcher
        .get(url, "image/*,*/*;q=0.5", MAX_IMAGE_BYTES, false)
        .await
        .map_err(|error| tracing::debug!("Cannot fetch image {url}: {error}"))
        .ok()?;
    run_limited(move || process(&response.body))
        .await
        .map_err(|error| tracing::debug!("Cannot use image {url}: {error}"))
        .ok()
}

/// Runs CPU-intensive work in its own thread, limited in number and
/// duration. If the work takes too long, it is no longer awaited; the fetch
/// continues without a result. The slot in `CPU` stays taken until the
/// thread has really finished (it cannot be cancelled), so that never more
/// than two such tasks compute at the same time.
async fn run_limited<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    let permit = CPU.acquire().await.map_err(|error| error.to_string())?;
    let task = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    });
    match timeout(CPU_DEADLINE, task).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => Err(format!("Processing aborted: {error}")),
        Err(_) => Err("Processing took too long".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::Cursor,
        sync::{Arc, Mutex},
    };

    use axum::{
        Router,
        http::{StatusCode, Uri, header},
        response::IntoResponse,
    };

    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 120, 90, 255]));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// Small web site: path → (content type, body), everything else is 404.
    /// Returns the base URL and the requested paths in order.
    async fn site(pages: &[(&str, &str, Vec<u8>)]) -> (Url, Arc<Mutex<Vec<String>>>) {
        let pages: Arc<HashMap<String, (String, Vec<u8>)>> = Arc::new(
            pages
                .iter()
                .map(|(path, kind, body)| (path.to_string(), (kind.to_string(), body.clone())))
                .collect(),
        );
        let log = Arc::new(Mutex::new(Vec::new()));
        let requests = log.clone();
        let app = Router::new().fallback(move |uri: Uri| {
            let pages = pages.clone();
            let requests = requests.clone();
            async move {
                let path = uri.path().to_string();
                requests.lock().unwrap().push(path.clone());
                if path.starts_with("/slow") {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
                match pages.get(&path) {
                    Some((kind, body)) if kind == "redirect" => {
                        axum::response::Redirect::temporary(std::str::from_utf8(body).unwrap())
                            .into_response()
                    }
                    Some((kind, body)) => {
                        ([(header::CONTENT_TYPE, kind.clone())], body.clone()).into_response()
                    }
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Url::parse(&format!("http://{address}/")).unwrap(), log)
    }

    fn html(head: &str) -> (&'static str, Vec<u8>) {
        (
            "text/html",
            format!("<html><head>{head}</head></html>").into_bytes(),
        )
    }

    /// Runs the fetch for `path` and returns the result and the requested paths.
    async fn fetch(pages: &[(&str, &str, Vec<u8>)], path: &str) -> (FetchResult, Vec<String>) {
        fetch_until(pages, path, FETCH_DEADLINE).await
    }

    async fn fetch_until(
        pages: &[(&str, &str, Vec<u8>)],
        path: &str,
        deadline: Duration,
    ) -> (FetchResult, Vec<String>) {
        let (base, log) = site(pages).await;
        let images = tempfile::tempdir().unwrap();
        let mut files = NewFiles::default();
        let fetcher = Fetcher::new(true).unwrap();
        let result = fetch_all(
            &fetcher,
            &base.join(path).unwrap(),
            images.path(),
            1,
            &mut files,
            Instant::now() + deadline,
        )
        .await;
        files.discard().await;
        let requested = log.lock().unwrap().clone();
        (result, requested)
    }

    fn page(path: &'static str, head: &str) -> (&'static str, &'static str, Vec<u8>) {
        let (kind, body) = html(head);
        (path, kind, body)
    }

    fn image(path: &'static str, bytes: Vec<u8>) -> (&'static str, &'static str, Vec<u8>) {
        (path, "image/png", bytes)
    }

    #[tokio::test]
    async fn first_working_candidate_wins() {
        let pages = [
            page(
                "/",
                r#"<meta property="og:image" content="/og.png">
                <meta name="twitter:image" content="/twitter.png">
                <link rel="apple-touch-icon" href="/touch.png">
                <link rel="icon" href="/icon.png">"#,
            ),
            image("/og.png", png(800, 400)),
            image("/twitter.png", png(800, 400)),
            image("/touch.png", png(180, 180)),
            image("/icon.png", png(32, 32)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_image && result.has_icon);
        assert_eq!(result.status, MetaStatus::Done);
        assert_eq!(requested, ["/", "/og.png", "/touch.png"]);
    }

    #[tokio::test]
    async fn broken_preview_image_falls_back_to_the_next() {
        let pages = [
            page(
                "/",
                r#"<meta property="og:image" content="/missing.png">
                <meta property="og:image" content="/tiny.png">
                <meta name="twitter:image" content="/twitter.png">"#,
            ),
            image("/tiny.png", png(10, 10)),
            image("/twitter.png", png(800, 400)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_image);
        assert_eq!(
            requested[..4],
            ["/", "/missing.png", "/tiny.png", "/twitter.png"]
        );
    }

    #[tokio::test]
    async fn favicon_ico_is_tried_after_many_broken_icons() {
        let pages = [
            page(
                "/",
                r#"<link rel="icon" href="/a.png"><link rel="icon" href="/b.png">
                <link rel="icon" href="/c.png"><link rel="icon" href="/d.png">
                <link rel="icon" href="/e.png">"#,
            ),
            ("/favicon.ico", "image/png", png(16, 16)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_icon);
        assert_eq!(
            requested,
            [
                "/",
                "/a.png",
                "/b.png",
                "/c.png",
                "/d.png",
                "/apple-touch-icon.png",
                "/favicon.ico",
            ]
        );
    }

    #[tokio::test]
    async fn blocked_page_still_gets_the_root_touch_icon() {
        // Only the HTML is missing (like a bot block), the icon is there.
        let pages = [image("/apple-touch-icon.png", png(180, 180))];
        let (result, requested) = fetch(&pages, "/article").await;
        assert_eq!(result.status, MetaStatus::Failed);
        assert!(result.has_icon);
        assert_eq!(requested, ["/article", "/apple-touch-icon.png"]);
    }

    #[tokio::test]
    async fn manifest_icon_before_declared_icons() {
        let manifest = br#"{"icons": [
            {"src": "/small.png", "sizes": "48x48"},
            {"src": "/large.png", "sizes": "512x512"}
        ]}"#;
        let pages = [
            page(
                "/",
                r#"<link rel="manifest" href="/app.webmanifest"><link rel="icon" href="/icon.png">"#,
            ),
            (
                "/app.webmanifest",
                "application/manifest+json",
                manifest.to_vec(),
            ),
            image("/large.png", png(512, 512)),
            image("/icon.png", png(32, 32)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_icon);
        assert_eq!(requested, ["/", "/app.webmanifest", "/large.png"]);
    }

    #[tokio::test]
    async fn manifest_is_not_needed_with_touch_icon() {
        let pages = [
            page(
                "/",
                r#"<link rel="manifest" href="/app.webmanifest">
                <link rel="apple-touch-icon" href="/touch.png">"#,
            ),
            image("/touch.png", png(180, 180)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_icon);
        assert_eq!(requested, ["/", "/touch.png"]);
    }

    #[tokio::test]
    async fn subpage_uses_icons_of_the_home_page() {
        let pages = [
            page("/blog/post", "<title>Post</title>"),
            page("/", r#"<link rel="icon" href="/static/logo.png">"#),
            image("/static/logo.png", png(64, 64)),
        ];
        let (result, requested) = fetch(&pages, "/blog/post").await;
        assert!(result.has_icon);
        assert_eq!(result.title.as_deref(), Some("Post"));
        assert_eq!(
            requested,
            [
                "/blog/post",
                "/apple-touch-icon.png",
                "/favicon.ico",
                "/",
                "/static/logo.png",
            ]
        );
    }

    #[tokio::test]
    async fn home_page_is_not_fetched_twice() {
        let pages = [page("/", "<title>Home</title>")];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(!result.has_icon && !result.has_image);
        assert_eq!(requested, ["/", "/apple-touch-icon.png", "/favicon.ico"]);
    }

    #[tokio::test]
    async fn result_found_before_the_deadline_is_kept() {
        let pages = [
            page(
                "/",
                r#"<meta property="og:image" content="/og.png">
                <link rel="icon" href="/slow.png"><link rel="icon" href="/icon.png">"#,
            ),
            image("/og.png", png(800, 400)),
            image("/slow.png", png(32, 32)),
            image("/icon.png", png(32, 32)),
        ];
        let started = std::time::Instant::now();
        let (result, requested) = fetch_until(&pages, "/", Duration::from_secs(1)).await;
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(result.has_image);
        assert!(!result.has_icon);
        assert_eq!(result.status, MetaStatus::Done);
        assert_eq!(requested, ["/", "/og.png", "/slow.png"]);
    }

    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn real_sites() {
        let fetcher = Fetcher::new(false).unwrap();
        for url in [
            "https://www.rust-lang.org/learn",
            "https://github.com/rust-lang/rust",
            "https://en.wikipedia.org/wiki/Bookmark_(digital)",
        ] {
            let images = tempfile::tempdir().unwrap();
            let mut files = NewFiles::default();
            let result = fetch_all(
                &fetcher,
                &Url::parse(url).unwrap(),
                images.path(),
                1,
                &mut files,
                Instant::now() + FETCH_DEADLINE,
            )
            .await;
            files.discard().await;
            assert!(result.has_icon, "{url}: no icon");
            println!(
                "{url}: image {}, icon {}",
                result.has_image, result.has_icon
            );
        }
    }

    #[tokio::test]
    async fn redirected_home_page_is_not_fetched_again() {
        let pages = [
            ("/", "redirect", b"/en/".to_vec()),
            page("/en/", "<title>Home</title>"),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(!result.has_icon);
        assert_eq!(
            requested,
            ["/", "/en/", "/apple-touch-icon.png", "/favicon.ico"]
        );
    }

    #[tokio::test]
    async fn broken_manifest_falls_back_to_declared_icons() {
        let pages = [
            page(
                "/",
                r#"<link rel="manifest" href="/missing.webmanifest"><link rel="icon" href="/icon.png">"#,
            ),
            image("/icon.png", png(32, 32)),
        ];
        let (result, requested) = fetch(&pages, "/").await;
        assert!(result.has_icon);
        assert_eq!(requested, ["/", "/missing.webmanifest", "/icon.png"]);
    }

    #[test]
    fn fallbacks_only_when_the_server_answered() {
        // An HTTP error (e.g. a bot block) still allows the usual icon places.
        assert!(server_answered(&FetchError::Status(
            reqwest::StatusCode::FORBIDDEN
        )));
        assert!(server_answered(&FetchError::TooLarge));
        // Unreachable host: further requests would only wait for timeouts.
        assert!(!server_answered(&FetchError::Other(
            "connection refused".into()
        )));
    }

    #[tokio::test]
    async fn unreachable_host_gets_no_fallback_requests() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let images = tempfile::tempdir().unwrap();
        let mut files = NewFiles::default();
        let fetcher = Fetcher::new(true).unwrap();
        let result = fetch_all(
            &fetcher,
            &Url::parse(&format!("http://{address}/article")).unwrap(),
            images.path(),
            1,
            &mut files,
            Instant::now() + FETCH_DEADLINE,
        )
        .await;
        assert_eq!(result.status, MetaStatus::Failed);
        assert!(!result.has_icon);
    }

    #[test]
    fn home_page_of() {
        let home = |url: &str| home_page(&Url::parse(url).unwrap()).map(String::from);
        assert_eq!(home("https://a.example/"), None);
        assert_eq!(
            home("https://a.example/x/y?z=1").as_deref(),
            Some("https://a.example/")
        );
        assert_eq!(
            home("https://a.example/?q=1").as_deref(),
            Some("https://a.example/")
        );
    }
}
