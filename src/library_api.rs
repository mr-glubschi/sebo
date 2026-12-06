//! API für Ordner, Bookmarks und Bilder. Alle Routen brauchen eine Sitzung.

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
        // Bibliothek und Export können groß sein. Bilder sind schon komprimiert und
        // werden von der Standardregel übersprungen. Login-Antworten bewusst ohne.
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

/// Führt eine Bibliotheksfunktion in der Datenbank aus.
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

/// Unterscheidet „Feld fehlt“ (`None`) von „Feld ist null“ (`Some(None)`).
fn double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Die ganze Bibliothek. Mit ETag: Schickt die Oberfläche beim Nachfragen
/// den letzten Stand mit (`If-None-Match`), kommt bei unveränderten Daten
/// nur 304 zurück. Die Antwort wird trotzdem nicht im Browser gespeichert.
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
    /// Ohne `parent_id`: oberste Ebene dieser Gruppe statt der eigenen.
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
    /// Zusammen mit `parent_id: null`: oberste Ebene dieser Gruppe.
    group_id: Option<i64>,
    /// `null` = wieder das Standard-Symbol.
    #[serde(default, deserialize_with = "double_option")]
    icon: Option<Option<String>>,
    /// `null` = wieder die Akzentfarbe.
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
        // Alles oder nichts, falls z. B. das Verschieben abgelehnt wird.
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
    /// `delete`: Inhalt mitlöschen, `move`: in den übergeordneten Ordner.
    contents: String,
}

fn delete_contents(value: &str) -> Result<DeleteContents, ApiError> {
    match value {
        "delete" => Ok(DeleteContents::Delete),
        "move" => Ok(DeleteContents::MoveUp),
        _ => Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "contents muss delete oder move sein",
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
    /// Ohne `parent_id`: oberste Ebene dieser Gruppe statt der eigenen.
    group_id: Option<i64>,
    /// Alle Ordner der Ebene in der gewünschten Reihenfolge.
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
    /// Nur bei `move`: Zielordner, `null` = Unsortiert.
    #[serde(default, deserialize_with = "double_option")]
    folder_id: Option<Option<i64>>,
    /// Nur bei `move` mit `folder_id: null`: „Unsortiert“ dieser Gruppe.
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
    /// Ohne `folder_id`: „Unsortiert“ dieser Gruppe statt dem eigenen.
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
    /// Zusammen mit `folder_id: null`: „Unsortiert“ dieser Gruppe.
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

/// Titelvorschlag für den „+“-Dialog.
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

/// Liefert ein gespeichertes Vorschaubild oder Favicon aus.
async fn image(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Response, ApiError> {
    let not_found = || ApiError::new(StatusCode::NOT_FOUND, "Nicht gefunden");

    // Nur exakt <zahl>-og.jpg oder <zahl>-icon.png, kein Pfad.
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
    // Nur Bilder ausliefern, die laut Datenbank zum Bookmark gehören.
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
    // Die Adresse enthält ?v=<Änderungszeit>, daher darf lange gecacht werden.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(response.into_response())
}

/// Baut den Export-Baum: eigene Ordner und Bookmarks wie gespeichert, jede
/// Gruppe als oberer Ordner mit ihrem Namen. Die Gruppen-Ordner bekommen
/// negative IDs, damit sie sich nicht mit echten Ordnern überschneiden.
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
            // Nach den eigenen Ordnern.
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

/// Größte Importdatei (Browser-Exporte mit eingebetteten Favicons können groß sein).
const MAX_IMPORT_BYTES: usize = 20 * 1024 * 1024;

async fn import(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<library::ImportResult>, ApiError> {
    if body.is_empty() {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Die Datei ist leer"));
    }
    // Parsen braucht Rechenzeit: nicht auf dem Async-Thread.
    let (root, dropped) =
        tokio::task::spawn_blocking(move || netscape::parse(&netscape::decode(&body)))
            .await
            .map_err(ApiError::internal)?
            .map_err(|message| ApiError::new(StatusCode::BAD_REQUEST, message))?;
    if root.bookmarks.is_empty() && root.folders.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "Keine Bookmarks gefunden. Erwartet wird eine HTML-Exportdatei eines Browsers.",
        ));
    }
    let result = with_db(&state, move |conn| {
        library::import(conn, user, &root, dropped)
    })
    .await?;
    tracing::info!(
        "Import: {} Bookmarks, {} Ordner, {} doppelt, {} ungültig",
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
    // Immer herunterladen, nie im Browser anzeigen.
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

    /// Meldet „anna“ an (legt sie beim ersten Mal an).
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
    async fn ohne_anmeldung_gesperrt() {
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
    async fn ordner_und_bookmarks_ueber_die_api() {
        let state = test_state().await;
        let cookie = login(&state).await;

        let (status, folder) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Lesen" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let folder_id = folder["id"].as_i64().unwrap();

        let (status, sub) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Später", "parent_id": folder_id })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(sub["parent_id"], folder_id);

        let (status, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "example.org/artikel", "folder_id": folder_id })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(bookmark["url"], "https://example.org/artikel");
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

        // Titel setzen und nach „Unsortiert“ verschieben (folder_id: null).
        let path = format!("/api/bookmarks/{id}");
        let (status, updated) = call(
            &state,
            "PATCH",
            &path,
            &cookie,
            Some(json!({ "title": "Guter Artikel", "folder_id": null })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["title"], "Guter Artikel");
        assert_eq!(updated["folder_id"], Value::Null);

        // Ein fehlendes Feld lässt den Ordner unverändert.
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
            Some(json!({ "title": "Noch besser" })),
        )
        .await;
        assert_eq!(updated["folder_id"], folder_id);

        let (status, all) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(all["folders"].as_array().unwrap().len(), 2);
        assert_eq!(all["bookmarks"].as_array().unwrap().len(), 1);

        let folder_path = format!("/api/folders/{folder_id}");
        let (status, _) = call(&state, "DELETE", &folder_path, &cookie, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "contents fehlt");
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
    async fn sammelaktionen_ueber_die_api() {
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

        // B vor A; B als Unterordner von sich selbst wird abgelehnt.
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
    async fn bilddateinamen_werden_geprueft() {
        let state = test_state().await;
        let cookie = login(&state).await;
        std::fs::write(state.images_dir.join("geheim.txt"), "x").unwrap();
        for name in [
            "geheim.txt",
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

    const TEST_PAGE: &str = "<html><head><title>Testseite</title>\
        <meta property=\"og:image\" content=\"/og.png\">\
        <link rel=\"icon\" href=\"/icon.png\"></head></html>";

    /// Kleiner Webserver als Gegenstelle. Zählt die Anfragen.
    async fn test_site() -> (String, Arc<AtomicUsize>) {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let og = png(800, 400);
        let icon = png(32, 32);
        let app = Router::new()
            .route("/", get(|| async { axum::response::Html(TEST_PAGE) }))
            .route("/weiter", get(|| async { Redirect::temporary("/") }))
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
    async fn abruf_von_titel_und_bildern() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (site, _) = test_site().await;

        let (_, bookmark) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": format!("{site}/weiter") })),
        )
        .await;
        let id = bookmark["id"].as_i64().unwrap();
        crate::worker::process(&state, id).await;

        let bookmark = stored(&state, id).await;
        assert_eq!(bookmark.meta_status, MetaStatus::Done);
        assert_eq!(bookmark.title, "Testseite");
        assert!(bookmark.icon.is_some(), "Favicon");
        let image_url = bookmark.image.expect("Vorschaubild");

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

        // Bild entfernen und Bookmark löschen räumt die Dateien auf.
        let path = format!("/api/bookmarks/{id}");
        let (_, without) = call(&state, "DELETE", &format!("{path}/image"), &cookie, None).await;
        assert_eq!(without["image"], Value::Null);
        assert!(!library::image_path(&state.images_dir, id).exists());
        call(&state, "DELETE", &path, &cookie, None).await;
        assert!(!library::icon_path(&state.images_dir, id).exists());

        // Titelvorschlag für den „+“-Dialog.
        let (status, preview) = call(
            &state,
            "POST",
            "/api/preview",
            &cookie,
            Some(json!({ "url": site })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(preview["title"], "Testseite");
    }

    #[tokio::test]
    async fn interne_adressen_werden_nicht_abgerufen() {
        let mut state = test_state().await;
        state.fetcher = Arc::new(Fetcher::new(false).unwrap());
        let cookie = login(&state).await;
        let (site, hits) = test_site().await;

        // Speichern geht, abgerufen wird nichts.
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
            "keine Anfrage an die interne Adresse"
        );
    }

    #[tokio::test]
    async fn import_und_export() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, existing) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "https://schon-da.example/" })),
        )
        .await;
        assert!(existing["id"].is_number());

        let file = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><H3>Ordner</H3>
  <DL><p>
    <DT><A HREF="https://neu.example/a" ADD_DATE="1600000000">A &amp; B</A>
    <DT><A HREF="https://schon-da.example/">doppelt</A>
    <DT><A HREF="javascript:alert(1)">böse</A>
    <DT><A HREF="https://neu.example/a">doppelt in der Datei</A>
  </DL><p>
  <DT><A HREF="neu.example/ohne-schema"></A>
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

        // Zweiter Import: Ordner wird wiederverwendet, alles doppelt.
        let (_, _, again) = send(&state, import(file)).await;
        assert_eq!(again["folders"], 0);
        assert_eq!(again["bookmarks"], 0);

        let (_, library) = call(&state, "GET", "/api/library", &cookie, None).await;
        assert_eq!(library["folders"].as_array().unwrap().len(), 1);
        let a = library["bookmarks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["url"] == "https://neu.example/a")
            .unwrap();
        assert_eq!(a["title"], "A & B");
        assert_eq!(a["created_at"], 1_600_000_000);
        assert_eq!(a["meta_status"], "pending");

        // Keine Bookmarks in der Datei
        let (status, _, _) = send(&state, import("<html>hallo</html>")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Ohne Origin (CSRF) abgelehnt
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
        assert!(html.contains("https://schon-da.example/"));
    }

    #[tokio::test]
    async fn export_braucht_anmeldung() {
        let state = test_state().await;
        let (status, _) = call(&state, "GET", "/api/export", "", None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    fn request_get(path: &str, cookie: &str) -> Request<Body> {
        request("GET", path, cookie, None)
    }

    #[tokio::test]
    async fn kompression_nur_fuer_bibliothek() {
        let state = test_state().await;
        let cookie = login(&state).await;
        for i in 0..20 {
            call(
                &state,
                "POST",
                "/api/bookmarks",
                &cookie,
                Some(json!({ "url": format!("https://seite{i}.example/") })),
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
    async fn leerer_titel_setzt_hostnamen() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, created) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &cookie,
            Some(json!({ "url": "http://10.0.0.1/admin", "title": "Mein Router" })),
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
    async fn bibliothek_mit_etag() {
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
            Some(json!({ "name": "Neu" })),
        )
        .await;
        let (status, changed, _) = get(Some(etag.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(changed, etag);
    }

    #[tokio::test]
    async fn fremde_bilder_und_daten_ueber_die_api() {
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

        // Anna sieht ihr Bild, Ben bekommt für dieselbe Adresse 404.
        let (status, _) = call(&state, "GET", &image, &anna_cookie, None).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(&state, "GET", &image, &ben_cookie, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // Bibliothek und Export von Ben enthalten nichts von Anna.
        let (_, library) = call(&state, "GET", "/api/library", &ben_cookie, None).await;
        assert_eq!(library["bookmarks"], json!([]));
        let response = crate::web::router(state.clone())
            .oneshot(request_get("/api/export", &ben_cookie))
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(!String::from_utf8_lossy(&body).contains(&site));

        // Ändern, Löschen, Neu abrufen und Bild entfernen fremder Einträge: 404.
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
        assert_eq!(stored(&state, id).await.title, "Testseite");
        assert!(library::image_path(&state.images_dir, id).exists());
    }

    #[tokio::test]
    async fn export_enthaelt_gruppen_als_ordner() {
        let state = test_state().await;
        let cookie = login(&state).await;
        let (_, group) = call(
            &state,
            "POST",
            "/api/groups",
            &cookie,
            Some(json!({ "name": "Familie & Co" })),
        )
        .await;
        let group_id = group["id"].as_i64().unwrap();
        let (_, folder) = call(
            &state,
            "POST",
            "/api/folders",
            &cookie,
            Some(json!({ "name": "Ferien", "group_id": group_id })),
        )
        .await;
        for body in [
            json!({ "url": "https://lose.example", "group_id": group_id }),
            json!({ "url": "https://ferien.example", "folder_id": folder["id"] }),
            json!({ "url": "https://eigen.example" }),
        ] {
            call(&state, "POST", "/api/bookmarks", &cookie, Some(body)).await;
        }
        let response = crate::web::router(state.clone())
            .oneshot(request_get("/api/export", &cookie))
            .await
            .unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let html = String::from_utf8(body.to_vec()).unwrap();
        // Wieder einlesen: Gruppe als Ordner, darin der Unterordner und das lose Bookmark.
        let (root, _) = netscape::parse(&html).unwrap();
        assert_eq!(root.bookmarks.len(), 1);
        assert_eq!(root.bookmarks[0].url, "https://eigen.example/");
        assert_eq!(root.folders.len(), 1);
        let exported = &root.folders[0];
        assert_eq!(exported.name, "Familie & Co");
        assert_eq!(exported.bookmarks[0].url, "https://lose.example/");
        assert_eq!(exported.folders[0].name, "Ferien");
        assert_eq!(
            exported.folders[0].bookmarks[0].url,
            "https://ferien.example/"
        );
    }
}
