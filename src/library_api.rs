//! API for folders, bookmarks and images. All routes need a session.

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::DefaultBodyLimit,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::{Deserialize, Deserializer, Serialize};
use tower_http::compression::CompressionLayer;

use crate::{
    api::ApiError,
    crypto, db,
    library::{self, BookmarkUpdate, DeleteContents, LibraryError, Place},
    netscape,
    session::Authenticated,
    state::AppState,
    worker,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/library", get(load))
        .route("/folders", post(create_folder))
        .route("/folders/{id}", patch(update_folder).delete(delete_folder))
        .route("/folders/bulk-delete", post(delete_folders))
        .route("/folders/merge", post(merge_folders))
        .route("/folders/order", post(order_folders))
        .route("/bookmarks", post(create_bookmark))
        .route("/bookmarks/bulk", post(bulk_bookmarks))
        .route(
            "/bookmarks/{id}",
            patch(update_bookmark).delete(delete_bookmark),
        )
        .route("/bookmarks/{id}/refresh", post(refresh_bookmark))
        .route("/bookmarks/{id}/image", delete(remove_image))
        .route("/preview", post(preview))
        .route("/images/{name}", get(image))
        .route("/export", get(export))
        .route(
            "/import",
            post(import).layer(DefaultBodyLimit::max(MAX_IMPORT_BYTES)),
        )
        // Library and export can be large. Images are already compressed and
        // skipped by the default rule. Login responses deliberately without.
        .layer(CompressionLayer::new())
}

impl From<LibraryError> for ApiError {
    fn from(error: LibraryError) -> Self {
        match error {
            LibraryError::NotFound => ApiError::new(StatusCode::NOT_FOUND, "Nicht gefunden"),
            LibraryError::Invalid(message) => ApiError::new(StatusCode::BAD_REQUEST, message),
            LibraryError::Db(message) => ApiError::internal(message),
        }
    }
}

/// Runs a library function in the database.
async fn with_db<T, F>(state: &AppState, function: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut rusqlite::Connection) -> library::Result<T> + Send + 'static,
{
    match state.db.call(function).await {
        Ok(value) => Ok(value),
        Err(tokio_rusqlite::Error::Error(error)) => Err(error.into()),
        Err(error) => Err(ApiError::internal(error)),
    }
}

/// Distinguishes "field missing" (`None`) from "field is null" (`Some(None)`).
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// The whole library. With ETag: if the interface sends the last state
/// when asking again (`If-None-Match`), unchanged data only returns 304.
/// The response is still not stored in the browser.
async fn load(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let library = with_db(&state, move |conn| library::load(conn, user)).await?;
    let body = serde_json::to_vec(&library).map_err(ApiError::internal)?;
    let etag = format!("\"{}\"", &crypto::sha256_hex(&body)[..32]);
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == etag);
    let mut response = if unchanged {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut response = Response::new(Body::from(body));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        response
    };
    response.headers_mut().insert(
        header::ETAG,
        HeaderValue::from_str(&etag).map_err(ApiError::internal)?,
    );
    Ok(response)
}

#[derive(Deserialize)]
struct CreateFolder {
    name: String,
    parent_id: Option<i64>,
    /// Without `parent_id`: top level of this group instead of the own one.
    group_id: Option<i64>,
}

async fn create_folder(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<CreateFolder>,
) -> Result<(StatusCode, Json<library::Folder>), ApiError> {
    let folder = with_db(&state, move |conn| {
        library::create_folder(
            conn,
            user,
            &input.name,
            Place {
                folder_id: input.parent_id,
                group_id: input.group_id,
            },
        )
    })
    .await?;
    Ok((StatusCode::CREATED, Json(folder)))
}

#[derive(Deserialize)]
struct UpdateFolder {
    name: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    parent_id: Option<Option<i64>>,
    /// Together with `parent_id: null`: top level of this group.
    group_id: Option<i64>,
    /// `null` = back to the default icon.
    #[serde(default, deserialize_with = "double_option")]
    icon: Option<Option<String>>,
    /// `null` = back to the accent color.
    #[serde(default, deserialize_with = "double_option")]
    color: Option<Option<String>>,
}

async fn update_folder(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateFolder>,
) -> Result<Json<library::Folder>, ApiError> {
    let folder = with_db(&state, move |conn| {
        // All or nothing, e.g. if the move is rejected.
        let tx = conn.transaction()?;
        let change = library::FolderUpdate {
            name: input.name.as_deref(),
            parent: input.parent_id.map(|folder_id| Place {
                folder_id,
                group_id: input.group_id,
            }),
            icon: input.icon.as_ref().map(Option::as_deref),
            color: input.color.as_ref().map(Option::as_deref),
        };
        let folder = library::update_folder(&tx, user, id, change)?;
        tx.commit()?;
        Ok(folder)
    })
    .await?;
    Ok(Json(folder))
}

#[derive(Deserialize)]
struct DeleteFolderQuery {
    /// `delete`: delete the content too, `move`: into the parent folder.
    contents: String,
}

fn delete_contents(value: &str) -> Result<DeleteContents, ApiError> {
    match value {
        "delete" => Ok(DeleteContents::Delete),
        "move" => Ok(DeleteContents::MoveUp),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "contents must be delete or move",
        )),
    }
}

async fn delete_folder(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<DeleteFolderQuery>,
) -> Result<StatusCode, ApiError> {
    let contents = delete_contents(&query.contents)?;
    let deleted = with_db(&state, move |conn| {
        library::delete_folder(conn, user, id, contents)
    })
    .await?;
    library::remove_image_files(&state.images_dir, &deleted);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DeleteFolders {
    ids: Vec<i64>,
    contents: String,
}

async fn delete_folders(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<DeleteFolders>,
) -> Result<StatusCode, ApiError> {
    let contents = delete_contents(&input.contents)?;
    let deleted = with_db(&state, move |conn| {
        library::delete_folders(conn, user, &input.ids, contents)
    })
    .await?;
    library::remove_image_files(&state.images_dir, &deleted);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct OrderFolders {
    parent_id: Option<i64>,
    /// Without `parent_id`: top level of this group instead of the own one.
    group_id: Option<i64>,
    /// All folders of the level in the desired order.
    ids: Vec<i64>,
}

async fn order_folders(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<OrderFolders>,
) -> Result<StatusCode, ApiError> {
    with_db(&state, move |conn| {
        let place = Place {
            folder_id: input.parent_id,
            group_id: input.group_id,
        };
        library::order_folders(conn, user, place, &input.ids)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MergeFolders {
    target: i64,
    sources: Vec<i64>,
}

async fn merge_folders(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<MergeFolders>,
) -> Result<Json<library::Folder>, ApiError> {
    let folder = with_db(&state, move |conn| {
        library::merge_folders(conn, user, input.target, &input.sources)
    })
    .await?;
    Ok(Json(folder))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum BulkActionName {
    Move,
    Delete,
    Favorite,
    Unfavorite,
}

#[derive(Deserialize)]
struct BulkBookmarks {
    ids: Vec<i64>,
    action: BulkActionName,
    /// Only for `move`: target folder, `null` = unsorted.
    #[serde(default, deserialize_with = "double_option")]
    folder_id: Option<Option<i64>>,
    /// Only for `move` with `folder_id: null`: "Unsorted" of this group.
    group_id: Option<i64>,
}

#[derive(Serialize)]
struct BulkResult {
    changed: usize,
}

async fn bulk_bookmarks(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<BulkBookmarks>,
) -> Result<Json<BulkResult>, ApiError> {
    let action = match (input.action, input.folder_id) {
        (BulkActionName::Move, Some(folder_id)) => library::BulkAction::Move(Place {
            folder_id,
            group_id: input.group_id,
        }),
        (BulkActionName::Move, None) => {
            return Err(ApiError::new(StatusCode::BAD_REQUEST, "folder_id fehlt"));
        }
        (BulkActionName::Delete, _) => library::BulkAction::Delete,
        (BulkActionName::Favorite, _) => library::BulkAction::Favorite(true),
        (BulkActionName::Unfavorite, _) => library::BulkAction::Favorite(false),
    };
    let ids = input.ids;
    let (changed, deleted) = with_db(&state, move |conn| {
        library::bulk_bookmarks(conn, user, &ids, action)
    })
    .await?;
    library::remove_image_files(&state.images_dir, &deleted);
    Ok(Json(BulkResult { changed }))
}

#[derive(Deserialize)]
struct CreateBookmark {
    url: String,
    title: Option<String>,
    folder_id: Option<i64>,
    /// Without `folder_id`: "Unsorted" of this group instead of the own one.
    group_id: Option<i64>,
}

async fn create_bookmark(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<CreateBookmark>,
) -> Result<(StatusCode, Json<library::Bookmark>), ApiError> {
    let bookmark = with_db(&state, move |conn| {
        let place = Place {
            folder_id: input.folder_id,
            group_id: input.group_id,
        };
        library::create_bookmark(conn, user, &input.url, input.title.as_deref(), place)
    })
    .await?;
    state.worker.notify_one();
    Ok((StatusCode::CREATED, Json(bookmark)))
}

#[derive(Deserialize)]
struct UpdateBookmark {
    url: Option<String>,
    title: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    folder_id: Option<Option<i64>>,
    /// Together with `folder_id: null`: "Unsorted" of this group.
    group_id: Option<i64>,
    favorite: Option<bool>,
}

async fn update_bookmark(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<UpdateBookmark>,
) -> Result<Json<library::Bookmark>, ApiError> {
    let outcome = with_db(&state, move |conn| {
        let update = BookmarkUpdate {
            url: input.url.as_deref(),
            title: input.title.as_deref(),
            place: input.folder_id.map(|folder_id| Place {
                folder_id,
                group_id: input.group_id,
            }),
            favorite: input.favorite,
        };
        let tx = conn.transaction()?;
        let outcome = library::update_bookmark(&tx, user, id, update)?;
        tx.commit()?;
        Ok(outcome)
    })
    .await?;
    if outcome.url_changed {
        library::remove_image_files(&state.images_dir, &[id]);
    }
    if outcome.refetch {
        state.worker.notify_one();
    }
    Ok(Json(outcome.bookmark))
}

async fn delete_bookmark(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    with_db(&state, move |conn| library::delete_bookmark(conn, user, id)).await?;
    library::remove_image_files(&state.images_dir, &[id]);
    Ok(StatusCode::NO_CONTENT)
}

async fn refresh_bookmark(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<library::Bookmark>, ApiError> {
    let bookmark = with_db(&state, move |conn| {
        library::mark_for_refresh(conn, user, id)
    })
    .await?;
    state.worker.notify_one();
    Ok(Json(bookmark))
}

async fn remove_image(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<library::Bookmark>, ApiError> {
    let bookmark = with_db(&state, move |conn| library::remove_image(conn, user, id)).await?;
    let _ = tokio::fs::remove_file(library::image_path(&state.images_dir, id)).await;
    Ok(Json(bookmark))
}

#[derive(Deserialize)]
struct PreviewRequest {
    url: String,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
struct Preview {
    /// Normalisierte URL.
    url: String,
    title: Option<String>,
}

/// Title suggestion for the "+" dialog.
async fn preview(
    _: Authenticated,
    State(state): State<AppState>,
    Json(input): Json<PreviewRequest>,
) -> Result<Json<Preview>, ApiError> {
    let url = library::parse_url(&input.url)?;
    let title = worker::fetch_title(&state.fetcher, &url).await;
    Ok(Json(Preview {
        url: url.to_string(),
        title,
    }))
}

/// Serves a stored preview image or favicon.
async fn image(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    let not_found = || ApiError::new(StatusCode::NOT_FOUND, "Nicht gefunden");

    // Only exactly <number>-og.jpg or <number>-icon.png, no path.
    let (id, kind) = name.split_once('-').ok_or_else(not_found)?;
    let (content_type, icon) = match kind {
        "og.jpg" => ("image/jpeg", false),
        "icon.png" => ("image/png", true),
        _ => return Err(not_found()),
    };
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) || id.len() > 18 {
        return Err(not_found());
    }
    let id: i64 = id.parse().map_err(|_| not_found())?;
    // Only serve images that belong to the bookmark according to the database.
    let exists = with_db(&state, move |conn| library::has_file(conn, user, id, icon)).await?;
    if !exists {
        return Err(not_found());
    }

    let bytes = tokio::fs::read(state.images_dir.join(&name))
        .await
        .map_err(|_| not_found())?;
    let mut response = Response::new(Body::from(bytes));
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    // The address contains ?v=<modification time>, so it may be cached for long.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(response.into_response())
}

/// Builds the export tree: own folders and bookmarks as stored, every group
/// as a top folder with its name. The group folders get negative IDs so
/// they do not collide with real folders.
fn export_tree(library: library::Library) -> (Vec<library::Folder>, Vec<library::Bookmark>) {
    let mut folders: Vec<library::Folder> = library
        .groups
        .iter()
        .map(|group| library::Folder {
            id: -group.id,
            parent_id: None,
            group_id: Some(group.id),
            name: group.name.clone(),
            icon: None,
            color: None,
            // After the own folders.
            position: i64::MAX,
            created_at: group.created_at,
        })
        .collect();
    folders.sort_by_key(|folder| folder.name.to_lowercase());
    let mut own: Vec<library::Folder> = library
        .folders
        .into_iter()
        .map(|mut folder| {
            if folder.parent_id.is_none()
                && let Some(group) = folder.group_id
            {
                folder.parent_id = Some(-group);
            }
            folder
        })
        .collect();
    own.append(&mut folders);
    let bookmarks = library
        .bookmarks
        .into_iter()
        .map(|mut bookmark| {
            if bookmark.folder_id.is_none()
                && let Some(group) = bookmark.group_id
            {
                bookmark.folder_id = Some(-group);
            }
            bookmark
        })
        .collect();
    (own, bookmarks)
}

/// Largest import file (browser exports with embedded favicons can be large).
const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;

async fn import(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<library::ImportResult>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "The file is empty"));
    }
    // Parsing takes CPU time: not on the async thread.
    let (root, dropped) =
        tokio::task::spawn_blocking(move || netscape::parse(&netscape::decode(&body)))
            .await
            .map_err(ApiError::internal)?
            .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))?;
    if root.bookmarks.is_empty() && root.folders.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "No bookmarks found. Expected an HTML export file from a browser.",
        ));
    }
    let result = with_db(&state, move |conn| {
        library::import(conn, user, &root, dropped)
    })
    .await?;
    tracing::info!(
        "Import: {} bookmarks, {} folders, {} duplicates, {} invalid",
        result.bookmarks,
        result.folders,
        result.duplicates,
        result.invalid
    );
    state.worker.notify_one();
    Ok(Json(result))
}

async fn export(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
) -> Result<Response, ApiError> {
    let library = with_db(&state, move |conn| library::load(conn, user)).await?;
    let (folders, bookmarks) = export_tree(library);
    let html = netscape::export(&folders, &bookmarks);
    let filename = format!("sebo-bookmarks-{}.html", db::date_string(db::now_secs()));
    let mut response = Response::new(Body::from(html));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    // Always download, never display in the browser.
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .map_err(ApiError::internal)?,
    );
    Ok(response.into_response())
}

#[cfg(test)]
mod tests {
    use std::{
        io::Cursor,
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use axum::{body::Body, http::Request, response::Redirect};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use crate::{
        api::tests::{HOST, send, test_state},
        library::MetaStatus,
        net::Fetcher,
        session,
    };

    const ORIGIN: &str = "http://sebo.test";

    /// Signs in "anna" (creates her the first time).
    async fn login(state: &AppState) -> String {
        let user = anna(state).await;
        let token = state
            .db
            .call(move |conn| session::create(conn, user))
            .await
            .unwrap();
        format!("sebo_session={token}")
    }

    async fn anna(state: &AppState) -> i64 {
        state
            .db
            .call(|conn| {
                if let Some(id) = crate::users::find_id(conn, "anna")? {
                    return Ok::<_, rusqlite::Error>(id);
                }
                Ok(crate::users::tests::add(conn, "anna"))
            })
            .await
            .unwrap()
    }

    fn request(method: &str, path: &str, cookie: &str, body: Option<Value>) -> Request<Body> {
        let builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, cookie);
        match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        }
    }

    async fn call(
        state: &AppState,
        method: &str,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (status, _, json) = send(state, request(method, path, cookie, body)).await;
        (status, json)
    }

    async fn stored(state: &AppState, id: i64) -> library::Bookmark {
        let user = anna(state).await;
        state
            .db
            .call(move |conn| library::get_bookmark(conn, user, id).map_err(|e| e.to_string()))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn blocked_without_login() {
        let state = test_state().await;
        for (method, path) in [
            ("GET", "/api/library"),
            ("POST", "/api/bookmarks"),
            ("GET", "/api/images/1-og.jpg"),
            ("POST", "/api/preview"),
        ] {
            let (status, _) = call(&state, method, path, "sebo_session=x", Some(json!({}))).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn folders_and_bookmarks_via_api() {
        let state = test_state().await;
        let cookie = login(&state).await;

        let (status, folder) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Reading" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let folder_id = folder["id"].as_i64().unwrap();

        let (status, sub) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Later", "parent_id": folder_id })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(sub["parent_id"], folder_id);

        let (status, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "example.org/article", "folder_id": folder_id })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(bookmark["url"], "https://example.org/article");
        assert_eq!(bookmark["title"], "example.org");
        assert_eq!(bookmark["meta_status"], "pending");
        let id = bookmark["id"].as_i64().unwrap();

        let (status, error) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "javascript:alert(1)" })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error["error"].as_str().unwrap().contains("http"));

        // Set the title and move to "Unsorted" (folder_id: null).
        let path = format!("/api/bookmarks/{id}");
        let (status, updated) = call(
            &state,
            "PATCH",
            &path,
            &cookie,
            Some(json!({ "title": "Good article", "folder_id": null })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["title"], "Good article");
        assert_eq!(updated["folder_id"], Value::Null);

        // A missing field leaves the folder unchanged.
        call(
            &state,
            "PATCH",
            &path,
            &cookie,
            Some(json!({ "folder_id": folder_id })),
        )
        .await;
        let (_, updated) = call(
            &state,
            "PATCH",
            &path,
            &cookie,
            Some(json!({ "title": "Even better" })),
        )
        .await;
        assert_eq!(updated["folder_id"], folder_id);

        let (status, all) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(all["folders"].as_array().unwrap().len(), 2);
        assert_eq!(all["bookmarks"].as_array().unwrap().len(), 1);

        let folder_path = format!("/api/folders/{folder_id}");
        let (status, _) = call(&state, "DELETE", &folder_path, &cookie, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "contents missing");
        let (status, _) = call(
            &state,
            "DELETE",
            &format!("{folder_path}?contents=delete"),
            &cookie,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, all) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert!(all["folders"].as_array().unwrap().is_empty());
        assert!(all["bookmarks"].as_array().unwrap().is_empty());

        let (status, _) = call(&state, "DELETE", &path, &cookie, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn bulk_actions_via_api() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let post = |path: &'static str, body: Value| {
            let state = state.clone();
            let cookie = cookie.clone();
            async move { call(&state, "POST", path, &cookie, Some(body)).await }
        };

        let (_, a) = post("/api/folders", json!({ "name": "A" })).await;
        let (_, b) = post("/api/folders", json!({ "name": "B" })).await;
        let (a, b) = (a["id"].as_i64().unwrap(), b["id"].as_i64().unwrap());
        let mut ids = Vec::new();
        for url in ["https://1.example", "https://2.example"] {
            let (_, bookmark) = post("/api/bookmarks", json!({ "url": url })).await;
            ids.push(bookmark["id"].as_i64().unwrap());
        }

        let (status, result) = post(
            "/api/bookmarks/bulk",
            json!({ "ids": ids, "action": "move", "folder_id": b }),
        )
        .await;
        assert_eq!(
            (status, result["changed"].as_i64()),
            (StatusCode::OK, Some(2))
        );
        let (status, _) = post(
            "/api/bookmarks/bulk",
            json!({ "ids": ids, "action": "move" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = post(
            "/api/bookmarks/bulk",
            json!({ "ids": ids, "action": "favorite" }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(stored(&state, ids[0]).await.favorite);

        let (status, _) = call(
            &state,
            "PATCH",
            &format!("/api/folders/{a}"),
            &cookie,
            Some(json!({ "icon": "music", "color": "blue" })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        // B before A; B as a subfolder of itself is rejected.
        let (status, _) = post(
            "/api/folders/order",
            json!({ "parent_id": null, "ids": [b, a] }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = post("/api/folders/order", json!({ "parent_id": b, "ids": [b] })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, folder) =
            post("/api/folders/merge", json!({ "target": a, "sources": [b] })).await;
        assert_eq!(
            (status, folder["icon"].as_str()),
            (StatusCode::OK, Some("music"))
        );
        assert_eq!(stored(&state, ids[1]).await.folder_id, Some(a));

        let (status, _) = post(
            "/api/folders/bulk-delete",
            json!({ "ids": [a], "contents": "delete" }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, library) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert_eq!(library["bookmarks"].as_array().unwrap().len(), 0);
        assert_eq!(library["folders"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn image_file_names_are_checked() {
        let state = test_state().await;
        let cookie = login(&state).await;
        std::fs::write(state.images_dir.join("secret.txt"), "x").unwrap();
        for name in [
            "secret.txt",
            "..%2Fapp.db",
            "1-og.png",
            "-og.jpg",
            "abc-og.jpg",
            "1-og.jpg",
        ] {
            let path = format!("/api/images/{name}");
            let (status, _) = call(&state, "GET", &path, &cookie, None).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
        }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 120, 90, 255]));
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    const TEST_PAGE: &str = "<html><head><title>Test page</title>\
        <meta property=\"og:image\" content=\"/og.png\">\
        <link rel=\"icon\" href=\"/icon.png\"></head></html>";

    /// Small web server as the counterpart. Counts the requests.
    async fn test_site() -> (String, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let og = png(800, 400);
        let icon = png(32, 32);
        let app = Router::new()
            .route("/", get(|| async { axum::response::Html(TEST_PAGE) }))
            .route("/next", get(|| async { Redirect::temporary("/") }))
            .route(
                "/og.png",
                get(move || async move { ([(header::CONTENT_TYPE, "image/png")], og) }),
            )
            .route(
                "/icon.png",
                get(move || async move { ([(header::CONTENT_TYPE, "image/png")], icon) }),
            )
            .layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    next.run(request)
                },
            ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{address}"), hits)
    }

    #[tokio::test]
    async fn fetches_title_and_images() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (site, _) = test_site().await;

        let (_, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": format!("{site}/next") })),
        )
        .await;
        let id = bookmark["id"].as_i64().unwrap();
        crate::worker::process(&state, id).await;

        let bookmark = stored(&state, id).await;
        assert_eq!(bookmark.meta_status, MetaStatus::Done);
        assert_eq!(bookmark.title, "Test page");
        assert!(bookmark.icon.is_some(), "Favicon");
        let image_url = bookmark.image.expect("preview image");

        let response = crate::web::router(state.clone())
            .oneshot(request("GET", &image_url, &cookie, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "image/jpeg");
        let cache = headers
            .get(header::CACHE_CONTROL)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(cache.contains("immutable"), "{cache}");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let saved = image::load_from_memory(&bytes).unwrap();
        assert_eq!((saved.width(), saved.height()), (600, 300));

        // Removing the image and deleting the bookmark cleans up the files.
        let path = format!("/api/bookmarks/{id}");
        let (_, without) = call(&state, "DELETE", &format!("{path}/image"), &cookie, None).await;
        assert_eq!(without["image"], Value::Null);
        assert!(!library::image_path(&state.images_dir, id).exists());
        call(&state, "DELETE", &path, &cookie, None).await;
        assert!(!library::icon_path(&state.images_dir, id).exists());

        // Title suggestion for the "+" dialog.
        let (status, preview) = call(
            &state,
            "POST",
            "/api/preview",
            &cookie,
            Some(json!({ "url": site })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(preview["title"], "Test page");
    }

    #[tokio::test]
    async fn internal_addresses_are_not_fetched() {
        let mut state = test_state().await;
        state.fetcher = Arc::new(Fetcher::new(false).unwrap());
        let cookie = login(&state).await;
        let (site, hits) = test_site().await;

        // Saving works, nothing is fetched.
        let (status, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": format!("{site}/") })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let id = bookmark["id"].as_i64().unwrap();
        crate::worker::process(&state, id).await;

        let bookmark = stored(&state, id).await;
        assert_eq!(bookmark.meta_status, MetaStatus::Skipped);
        assert_eq!(bookmark.image, None);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "no request to the internal address"
        );
    }

    #[tokio::test]
    async fn import_and_export() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, existing) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "https://already-there.example/" })),
        )
        .await;
        assert!(existing["id"].is_number());

        let file = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><H3>Folder</H3>
  <DL><p>
    <DT><A HREF="https://new.example/a" ADD_DATE="1600000000">A &amp; B</A>
    <DT><A HREF="https://already-there.example/">duplicate</A>
    <DT><A HREF="javascript:alert(1)">evil</A>
    <DT><A HREF="https://new.example/a">duplicate within the file</A>
  </DL><p>
  <DT><A HREF="new.example/no-scheme"></A>
</DL>"#;
        let import = |body: &'static str| {
            Request::builder()
                .method("POST")
                .uri("/api/import")
                .header(header::HOST, HOST)
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "text/html")
                .body(Body::from(body))
                .unwrap()
        };
        let (status, _, result) = send(&state, import(file)).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(
            result,
            json!({ "folders": 1, "bookmarks": 2, "duplicates": 2, "invalid": 1, "dropped": 0 })
        );

        // Second import: the folder is reused, everything is a duplicate.
        let (_, _, again) = send(&state, import(file)).await;
        assert_eq!(again["folders"], 0);
        assert_eq!(again["bookmarks"], 0);

        let (_, library) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert_eq!(library["folders"].as_array().unwrap().len(), 1);
        let a = library["bookmarks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["url"] == "https://new.example/a")
            .unwrap();
        assert_eq!(a["title"], "A & B");
        assert_eq!(a["created_at"], 1_600_000_000);
        assert_eq!(a["meta_status"], "pending");

        // No bookmarks in the file
        let (status, _, _) = send(&state, import("<html>hello</html>")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Rejected without Origin (CSRF)
        let mut request = import(file);
        request.headers_mut().remove(header::ORIGIN);
        let (status, _, _) = send(&state, request).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // Export
        let response = crate::web::router(state.clone())
            .oneshot(request_get("/api/export", &cookie))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let disposition = response.headers()[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .to_string();
        assert!(disposition.starts_with("attachment; filename=\"sebo-bookmarks-"));
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        assert!(html.contains("<H3 ADD_DATE="));
        assert!(html.contains(">A &amp; B</A>"));
        assert!(html.contains("https://already-there.example/"));
    }

    #[tokio::test]
    async fn export_requires_login() {
        let state = test_state().await;
        let (status, _) = call(&state, "GET", "/api/export", "", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    fn request_get(path: &str, cookie: &str) -> Request<Body> {
        request("GET", path, cookie, None)
    }

    #[tokio::test]
    async fn compression_only_for_library() {
        let state = test_state().await;
        let cookie = login(&state).await;
        for i in 0..20 {
            call(
                &state,
                "POST",
                "/api/bookmarks",
                &cookie,
                Some(json!({ "url": format!("https://site{i}.example/") })),
            )
            .await;
        }
        let encoding = |path: &'static str| {
            let mut request = request_get(path, &cookie);
            request
                .headers_mut()
                .insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
            let state = state.clone();
            async move {
                let response = crate::web::router(state).oneshot(request).await.unwrap();
                response
                    .headers()
                    .get(header::CONTENT_ENCODING)
                    .map(|v| v.to_str().unwrap().to_string())
            }
        };
        assert_eq!(encoding("/api/library").await.as_deref(), Some("gzip"));
        assert_eq!(encoding("/api/auth/status").await, None);
    }

    #[tokio::test]
    async fn empty_title_sets_host_name() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, created) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "http://10.0.0.1/admin", "title": "My router" })),
        )
        .await;
        let id = created["id"].as_i64().unwrap();
        let (status, updated) = call(
            &state,
            "PATCH",
            &format!("/api/bookmarks/{id}"),
            &cookie,
            Some(json!({ "title": "  " })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["title"], "10.0.0.1");
    }

    #[tokio::test]
    async fn library_with_etag() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let get = |etag: Option<String>| {
            let mut request = request_get("/api/library", &cookie);
            if let Some(etag) = etag {
                request
                    .headers_mut()
                    .insert(header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
            }
            let state = state.clone();
            async move {
                let response = crate::web::router(state).oneshot(request).await.unwrap();
                let status = response.status();
                let etag = response.headers()[header::ETAG]
                    .to_str()
                    .unwrap()
                    .to_string();
                let cache = response.headers()[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .to_string();
                (status, etag, cache)
            }
        };
        let (status, etag, cache) = get(None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache, "no-store");
        let (status, same, _) = get(Some(etag.clone())).await;
        assert_eq!(status, StatusCode::NOT_MODIFIED);
        assert_eq!(same, etag);

        call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "New" })),
        )
        .await;
        let (status, changed, _) = get(Some(etag.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(changed, etag);
    }

    #[tokio::test]
    async fn foreign_images_and_data_via_api() {
        let state = test_state().await;
        let anna_cookie = login(&state).await;
        let ben = crate::api::tests::add_user(&state, "ben", true).await;
        let ben_cookie = crate::api::tests::cookie_for(&state, ben).await;
        let (site, _) = test_site().await;
        let (_, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &anna_cookie,
            Some(json!({ "url": format!("{site}/") })),
        )
        .await;
        let id = bookmark["id"].as_i64().unwrap();
        crate::worker::process(&state, id).await;
        let image = stored(&state, id).await.image.unwrap();

        // Anna sees her image, Ben gets 404 for the same address.
        let (status, _) = call(&state, "GET", &image, &anna_cookie, None).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(&state, "GET", &image, &ben_cookie, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Ben's library and export contain nothing of Anna's.
        let (_, library) = call(&state, "GET", "/api/library", &ben_cookie, None).await;
        assert_eq!(library["bookmarks"], json!([]));
        let response = crate::web::router(state.clone())
            .oneshot(request_get("/api/export", &ben_cookie))
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(!String::from_utf8_lossy(&body).contains(&site));

        // Changing, deleting, refetching and removing the image of foreign entries: 404.
        let path = format!("/api/bookmarks/{id}");
        for (method, target) in [
            ("PATCH", path.clone()),
            ("DELETE", path.clone()),
            ("POST", format!("{path}/refresh")),
            ("DELETE", format!("{path}/image")),
        ] {
            let (status, _) = call(
                &state,
                method,
                &target,
                &ben_cookie,
                Some(json!({ "title": "x" })),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {target}");
        }
        assert_eq!(stored(&state, id).await.title, "Test page");
        assert!(library::image_path(&state.images_dir, id).exists());
    }

    #[tokio::test]
    async fn export_contains_groups_as_folders() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, group) = call(
            &state,
            "POST",
            "/api/groups",
            &cookie,
            Some(json!({ "name": "Family & Co" })),
        )
        .await;
        let group_id = group["id"].as_i64().unwrap();
        let (_, folder) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Holidays", "group_id": group_id })),
        )
        .await;
        for body in [
            json!({ "url": "https://loose.example", "group_id": group_id }),
            json!({ "url": "https://holidays.example", "folder_id": folder["id"] }),
            json!({ "url": "https://own.example" }),
        ] {
            call(&state, "POST", "/api/bookmarks", &cookie, Some(body)).await;
        }
        let response = crate::web::router(state.clone())
            .oneshot(request_get("/api/export", &cookie))
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        // Read it back: the group as a folder, containing the subfolder and the loose bookmark.
        let (root, _) = netscape::parse(&html).unwrap();
        assert_eq!(root.bookmarks.len(), 1);
        assert_eq!(root.bookmarks[0].url, "https://own.example/");
        assert_eq!(root.folders.len(), 1);
        let exported = &root.folders[0];
        assert_eq!(exported.name, "Family & Co");
        assert_eq!(exported.bookmarks[0].url, "https://loose.example/");
        assert_eq!(exported.folders[0].name, "Holidays");
        assert_eq!(
            exported.folders[0].bookmarks[0].url,
            "https://holidays.example/"
        );
    }
}
