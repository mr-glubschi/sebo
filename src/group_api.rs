//! API for groups. Content (folders, bookmarks) goes through the library
//! API with `group_id`; this is only about the group itself.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{patch, post},
};
use serde::{Deserialize, Serialize};

use crate::{
    api::{ApiError, run_db},
    groups::{self, GroupInfo},
    library::remove_image_files,
    session::Authenticated,
    state::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/groups", post(create))
        .route("/groups/{id}", patch(rename))
        .route("/groups/{id}/invite", post(invite))
        .route("/groups/{id}/accept", post(accept))
        .route("/groups/{id}/decline", post(decline))
        .route("/groups/{id}/leave", post(leave))
}

#[derive(Deserialize)]
struct NameInput {
    name: String,
}

async fn create(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Json(input): Json<NameInput>,
) -> Result<(StatusCode, Json<GroupInfo>), ApiError> {
    let group = run_db(&state, move |conn| groups::create(conn, user, &input.name)).await?;
    Ok((StatusCode::CREATED, Json(group)))
}

async fn rename(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<NameInput>,
) -> Result<Json<GroupInfo>, ApiError> {
    let group = run_db(&state, move |conn| {
        groups::rename(conn, user, id, &input.name)
    })
    .await?;
    Ok(Json(group))
}

#[derive(Deserialize)]
struct InviteInput {
    username: String,
}

/// Always responds the same, whether the name exists or not.
async fn invite(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(input): Json<InviteInput>,
) -> Result<StatusCode, ApiError> {
    run_db(&state, move |conn| {
        groups::invite(conn, user, id, &input.username)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn accept(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<GroupInfo>, ApiError> {
    Ok(Json(
        run_db(&state, move |conn| groups::accept(conn, user, id)).await?,
    ))
}

async fn decline(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    run_db(&state, move |conn| groups::decline(conn, user, id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct LeaveResult {
    /// The group was deleted because no member was left.
    group_deleted: bool,
}

async fn leave(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Json<LeaveResult>, ApiError> {
    let outcome = run_db(&state, move |conn| groups::leave(conn, user, id)).await?;
    remove_image_files(&state.images_dir, &outcome.deleted_bookmarks);
    if outcome.group_deleted {
        tracing::info!("Group deleted: last member left");
    }
    Ok(Json(LeaveResult {
        group_deleted: outcome.group_deleted,
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::api::tests::{add_user, cookie_for, json_request, send, test_state};

    use super::*;

    async fn call(
        state: &AppState,
        method: &str,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let (status, _, body) = send(state, json_request(method, path, Some(cookie), body)).await;
        (status, body)
    }

    async fn library(state: &AppState, cookie: &str) -> Value {
        call(state, "GET", "/api/library", cookie, None).await.1
    }

    #[tokio::test]
    async fn group_via_api() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let ben = add_user(&state, "ben", true).await;
        let mallory = add_user(&state, "mallory", true).await;
        let (a, b, m) = (
            cookie_for(&state, anna).await,
            cookie_for(&state, ben).await,
            cookie_for(&state, mallory).await,
        );

        let (status, group) = call(
            &state,
            "POST",
            "/api/groups",
            &a,
            Some(json!({ "name": "Family" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let id = group["id"].as_i64().unwrap();
        let path = |action: &str| format!("/api/groups/{id}/{action}");

        // Invitation to an unknown and a known name: same response.
        let (s1, b1) = call(
            &state,
            "POST",
            &path("invite"),
            &a,
            Some(json!({ "username": "nobody" })),
        )
        .await;
        let (s2, b2) = call(
            &state,
            "POST",
            &path("invite"),
            &a,
            Some(json!({ "username": "Ben" })),
        )
        .await;
        assert_eq!((s1, &b1), (StatusCode::NO_CONTENT, &Value::Null));
        assert_eq!((s2, &b2), (s1, &b1));

        // Ben sees the invitation, Anna sees nothing of it.
        let invites = library(&state, &b).await["invites"].clone();
        assert_eq!(
            invites,
            json!([{ "group_id": id, "group_name": "Family", "invited_by": "anna", "created_at": invites[0]["created_at"] }])
        );
        assert_eq!(library(&state, &a).await["invites"], json!([]));
        assert_eq!(
            library(&state, &a).await["groups"][0]["members"],
            json!(["anna"])
        );

        // Outsiders may do nothing.
        for (method, action, body) in [
            ("POST", "invite", Some(json!({ "username": "mallory" }))),
            ("POST", "leave", None),
            ("POST", "accept", None),
            ("PATCH", "", Some(json!({ "name": "Hijacked" }))),
        ] {
            let target = if action.is_empty() {
                format!("/api/groups/{id}")
            } else {
                path(action)
            };
            let (status, _) = call(&state, method, &target, &m, body).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {action}");
        }
        let (status, _) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &m,
            Some(json!({ "url": "https://spam.example", "group_id": id })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Ben accepts and works in the group.
        let (status, joined) = call(&state, "POST", &path("accept"), &b, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(joined["members"], json!(["anna", "ben"]));
        let (status, folder) = call(
            &state,
            "POST",
            "/api/folders",
            &b,
            Some(json!({ "name": "Holidays", "group_id": id })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(folder["group_id"], id);
        let (_, link) = call(
            &state,
            "POST",
            "/api/bookmarks",
            &b,
            Some(json!({ "url": "https://holidays.example", "folder_id": folder["id"] })),
        )
        .await;
        assert_eq!(link["group_id"], id);
        let anna_sees = library(&state, &a).await;
        assert_eq!(
            anna_sees["bookmarks"][0]["url"],
            "https://holidays.example/"
        );
        assert_eq!(anna_sees["folders"][0]["name"], "Holidays");
        assert!(
            library(&state, &m).await["bookmarks"]
                .as_array()
                .unwrap()
                .is_empty()
        );

        // Every member can rename.
        let (_, renamed) = call(
            &state,
            "PATCH",
            &format!("/api/groups/{id}"),
            &b,
            Some(json!({ "name": "Holiday group" })),
        )
        .await;
        assert_eq!(renamed["name"], "Holiday group");

        // Anna leaves: the group stays for Ben.
        let (status, left) = call(&state, "POST", &path("leave"), &a, None).await;
        assert_eq!(
            (status, left),
            (StatusCode::OK, json!({ "group_deleted": false }))
        );
        assert!(
            library(&state, &a).await["bookmarks"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            library(&state, &b).await["bookmarks"]
                .as_array()
                .unwrap()
                .len(),
            1
        );

        // Ben leaves last: group, content and images are gone.
        let link_id = link["id"].as_i64().unwrap();
        let image = crate::library::image_path(&state.images_dir, link_id);
        std::fs::write(&image, b"x").unwrap();
        let (_, left) = call(&state, "POST", &path("leave"), &b, None).await;
        assert_eq!(left, json!({ "group_deleted": true }));
        assert!(!image.exists());
        let library_b = library(&state, &b).await;
        assert_eq!(library_b["groups"], json!([]));
        assert_eq!(library_b["bookmarks"], json!([]));
        assert_eq!(library_b["folders"], json!([]));
    }

    #[tokio::test]
    async fn declining_is_silent() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let ben = add_user(&state, "ben", true).await;
        let (a, b) = (
            cookie_for(&state, anna).await,
            cookie_for(&state, ben).await,
        );
        let (_, group) = call(
            &state,
            "POST",
            "/api/groups",
            &a,
            Some(json!({ "name": "G" })),
        )
        .await;
        let id = group["id"].as_i64().unwrap();
        let before = library(&state, &a).await;
        call(
            &state,
            "POST",
            &format!("/api/groups/{id}/invite"),
            &a,
            Some(json!({ "username": "ben" })),
        )
        .await;
        let (status, _) = call(
            &state,
            "POST",
            &format!("/api/groups/{id}/decline"),
            &b,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        // Anna's view is exactly as before, Ben has no invitation anymore.
        assert_eq!(library(&state, &a).await, before);
        assert_eq!(library(&state, &b).await["invites"], json!([]));
        // Declining without an invitation responds the same.
        let (status, _) = call(
            &state,
            "POST",
            &format!("/api/groups/{id}/decline"),
            &b,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (status, _) = call(&state, "POST", "/api/groups/9999/decline", &b, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
}
