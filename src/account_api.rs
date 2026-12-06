//! Eigenes Konto: Benutzername, Passwort, TOTP und Löschen. Jede Änderung
//! verlangt Passwort und Code (TOTP oder Wiederherstellungscode), damit eine
//! gestohlene Sitzung allein nicht reicht. Es gibt keine Verwaltung anderer
//! Benutzer über die Weboberfläche (nur über die CLI im Container).

use std::time::Instant;

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};

use crate::{
    api::{
        ApiError, ClientIp, Credentials, TotpSetup, clear_session_cookies, run_db, totp_setup,
        verify_credentials,
    },
    library::remove_image_files,
    password,
    security::is_https,
    session::{self, Authenticated},
    state::AppState,
    two_factor, users,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/account", get(account))
        .route("/account/username", post(change_username))
        .route("/account/password", post(change_password))
        .route("/account/totp", post(start_totp))
        .route("/account/totp/confirm", post(confirm_totp))
        .route("/account/delete", post(delete_account))
}

async fn username_of(state: &AppState, user: i64) -> Result<String, ApiError> {
    Ok(run_db(&state.clone(), move |conn| users::get(conn, user))
        .await?
        .username)
}

/// Bestätigung mit Passwort und Code des angemeldeten Benutzers.
#[derive(Deserialize)]
struct Confirmation {
    password: String,
    code: String,
}

async fn confirm(
    state: &AppState,
    ip: &str,
    user: i64,
    confirmation: Confirmation,
) -> Result<(), ApiError> {
    let username = username_of(state, user).await?;
    let credentials = Credentials {
        username,
        password: confirmation.password,
        code: confirmation.code,
    };
    let verified = verify_credentials(state, ip, credentials, false).await?;
    if verified.user_id != user {
        return Err(ApiError::new(StatusCode::UNAUTHORIZED, "Nicht angemeldet"));
    }
    Ok(())
}

async fn account(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
) -> Result<Json<users::UserInfo>, ApiError> {
    Ok(Json(
        run_db(&state, move |conn| users::get(conn, user)).await?,
    ))
}

#[derive(Deserialize)]
struct ChangeUsername {
    username: String,
    #[serde(flatten)]
    confirmation: Confirmation,
}

async fn change_username(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(input): Json<ChangeUsername>,
) -> Result<Json<users::UserInfo>, ApiError> {
    if input.username.len() > 256 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Eingabe zu lang"));
    }
    // Erst das Format prüfen, damit kein Code für eine ungültige Eingabe verbraucht wird.
    let username = users::validate_username(&input.username)?;
    confirm(&state, &ip, user, input.confirmation).await?;
    let info = run_db(&state, move |conn| users::rename(conn, user, &username)).await?;
    tracing::info!("Benutzername geändert in {}", info.username);
    Ok(Json(info))
}

#[derive(Deserialize)]
struct ChangePassword {
    new_password: String,
    #[serde(flatten)]
    confirmation: Confirmation,
}

/// Neues Passwort. Alle anderen Sitzungen werden abgemeldet.
async fn change_password(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<ChangePassword>,
) -> Result<StatusCode, ApiError> {
    users::validate_password(&input.new_password)?;
    confirm(&state, &ip, user, input.confirmation).await?;
    let new_password = input.new_password;
    let hash = tokio::task::spawn_blocking(move || password::hash(&new_password))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    let https = is_https(&headers, state.config.trust_proxy);
    let current = session::token_from_headers(&headers, https).unwrap_or_default();
    run_db(&state, move |conn| {
        let tx = conn.transaction().map_err(users::UserError::from)?;
        users::set_password_hash(&tx, user, &hash)?;
        session::delete_others(&tx, user, &current).map_err(users::UserError::from)?;
        tx.commit().map_err(users::UserError::from)?;
        Ok::<_, users::UserError>(())
    })
    .await?;
    tracing::info!("Passwort geändert, andere Sitzungen abgemeldet");
    Ok(StatusCode::NO_CONTENT)
}

/// TOTP neu einrichten, Schritt 1: neues Geheimnis anzeigen. Das alte gilt,
/// bis das neue mit einem Code bestätigt ist.
async fn start_totp(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(input): Json<Confirmation>,
) -> Result<Json<TotpSetup>, ApiError> {
    confirm(&state, &ip, user, input).await?;
    let username = username_of(&state, user).await?;
    let secret = two_factor::new_secret();
    let setup = totp_setup(secret.clone(), &username)?;
    state
        .pending
        .lock()
        .await
        .set_totp(user, secret, Instant::now());
    Ok(Json(setup))
}

#[derive(Deserialize)]
struct ConfirmTotp {
    code: String,
}

#[derive(Serialize)]
struct RecoveryCodes {
    recovery_codes: Vec<String>,
}

/// TOTP neu einrichten, Schritt 2: Code aus der App mit dem neuen Geheimnis
/// bestätigen. Danach gelten nur noch das neue Geheimnis und neue
/// Wiederherstellungscodes; andere Sitzungen werden abgemeldet.
async fn confirm_totp(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<ConfirmTotp>,
) -> Result<Json<RecoveryCodes>, ApiError> {
    if input.code.len() > 64 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Eingabe zu lang"));
    }
    let username = username_of(&state, user).await?;
    let change = state
        .pending
        .lock()
        .await
        .totp(user, Instant::now())
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::BAD_REQUEST,
                "Die Einrichtung ist abgelaufen. Bitte neu beginnen.",
            )
        })?;
    let Some(step) =
        two_factor::check_new_secret(&change.secret, &username, &input.code, two_factor::now())
    else {
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Der Code ist falsch",
        ));
    };
    state.pending.lock().await.remove_totp(user);
    let https = is_https(&headers, state.config.trust_proxy);
    let current = session::token_from_headers(&headers, https).unwrap_or_default();
    let recovery_codes = run_db(&state, move |conn| {
        let tx = conn.transaction().map_err(users::UserError::from)?;
        let codes = users::replace_totp(&tx, user, &change.secret, step)?;
        session::delete_others(&tx, user, &current).map_err(users::UserError::from)?;
        tx.commit().map_err(users::UserError::from)?;
        Ok::<_, users::UserError>(codes)
    })
    .await?;
    tracing::info!("Zwei-Faktor-Authentifizierung für {username} neu eingerichtet");
    Ok(Json(RecoveryCodes { recovery_codes }))
}

/// Konto mit allen eigenen Daten löschen. Gruppen, deren letztes Mitglied
/// der Benutzer ist, werden mitgelöscht.
async fn delete_account(
    Authenticated(user): Authenticated,
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(input): Json<Confirmation>,
) -> Result<Response, ApiError> {
    confirm(&state, &ip, user, input).await?;
    let deleted = run_db(&state, move |conn| users::delete(conn, user)).await?;
    remove_image_files(&state.images_dir, &deleted);
    state.pending.lock().await.remove_totp(user);
    tracing::info!("Ein Konto wurde gelöscht");
    let mut response = StatusCode::NO_CONTENT.into_response();
    clear_session_cookies(&mut response, is_https(&headers, state.config.trust_proxy));
    Ok(response)
}

#[cfg(test)]
mod tests {
    use axum::http::header;
    use serde_json::{Value, json};

    use crate::api::tests::{
        PASSWORD, add_user, cookie_for, cookie_from, fresh_code, json_request, login, send,
        test_state,
    };

    use super::*;

    async fn post(state: &AppState, path: &str, cookie: &str, body: Value) -> (StatusCode, Value) {
        let (status, _, body) =
            send(state, json_request("POST", path, Some(cookie), Some(body))).await;
        (status, body)
    }

    async fn valid(state: &AppState, cookie: &str) -> bool {
        let (_, _, body) = send(
            state,
            json_request("GET", "/api/auth/status", Some(cookie), None),
        )
        .await;
        body["authenticated"] == true
    }

    #[tokio::test]
    async fn nur_angemeldet() {
        let state = test_state().await;
        for path in [
            "/api/account/username",
            "/api/account/password",
            "/api/account/totp",
            "/api/account/totp/confirm",
            "/api/account/delete",
        ] {
            let (status, _) = post(&state, path, "sebo_session=x", json!({})).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        }
    }

    #[tokio::test]
    async fn benutzernamen_aendern() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        add_user(&state, "ben", true).await;
        let cookie = cookie_for(&state, anna).await;

        // Ohne richtigen Code bzw. mit falschem Passwort: nichts passiert.
        let (status, _) = post(
            &state,
            "/api/account/username",
            &cookie,
            json!({ "username": "anni", "password": PASSWORD, "code": "000000" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let code = fresh_code(&state, anna).await;
        let (status, _) = post(
            &state,
            "/api/account/username",
            &cookie,
            json!({ "username": "anni", "password": "falsches-passwort", "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // Vergeben oder ungültig.
        let code = fresh_code(&state, anna).await;
        let (status, _) = post(
            &state,
            "/api/account/username",
            &cookie,
            json!({ "username": "BEN", "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        let (status, _) = post(
            &state,
            "/api/account/username",
            &cookie,
            json!({ "username": "a b", "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let code = fresh_code(&state, anna).await;
        let (status, body) = post(
            &state,
            "/api/account/username",
            &cookie,
            json!({ "username": "Anni", "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["username"], "anni");
        // Anmelden geht mit dem neuen Namen, nicht mehr mit dem alten.
        let code = fresh_code(&state, anna).await;
        assert_eq!(
            login(&state, "anna", PASSWORD, &code).await.0,
            StatusCode::UNAUTHORIZED
        );
        let code = fresh_code(&state, anna).await;
        assert_eq!(
            login(&state, "anni", PASSWORD, &code).await.0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn passwort_aendern_meldet_andere_ab() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let ben = add_user(&state, "ben", true).await;
        let current = cookie_for(&state, anna).await;
        let other = cookie_for(&state, anna).await;
        let bens = cookie_for(&state, ben).await;
        const NEW: &str = "ganz-neues-passwort";

        let code = fresh_code(&state, anna).await;
        let (status, _) = post(
            &state,
            "/api/account/password",
            &current,
            json!({ "new_password": "kurz", "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = post(
            &state,
            "/api/account/password",
            &current,
            json!({ "new_password": NEW, "password": "falsches-passwort", "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(valid(&state, &other).await);

        let (status, _) = post(
            &state,
            "/api/account/password",
            &current,
            json!({ "new_password": NEW, "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(valid(&state, &current).await, "aktuelle Sitzung bleibt");
        assert!(!valid(&state, &other).await, "andere Sitzung abgemeldet");
        assert!(valid(&state, &bens).await, "andere Benutzer unberührt");

        let code = fresh_code(&state, anna).await;
        assert_eq!(
            login(&state, "anna", PASSWORD, &code).await.0,
            StatusCode::UNAUTHORIZED
        );
        let code = fresh_code(&state, anna).await;
        assert_eq!(login(&state, "anna", NEW, &code).await.0, StatusCode::OK);
        // Im Speicher steht nur der Hash.
        let stored: String = state
            .db
            .call(move |c| {
                c.query_row(
                    "SELECT password_hash FROM users WHERE id = ?1",
                    [anna],
                    |r| r.get(0),
                )
            })
            .await
            .unwrap();
        assert!(stored.starts_with("$argon2") && !stored.contains(NEW));
    }

    #[tokio::test]
    async fn totp_neu_einrichten() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let current = cookie_for(&state, anna).await;
        let other = cookie_for(&state, anna).await;

        // Bestätigen ohne Start: abgelehnt.
        let (status, _) = post(
            &state,
            "/api/account/totp/confirm",
            &current,
            json!({ "code": "123456" }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        // Start braucht Passwort und Code.
        let (status, _) = post(
            &state,
            "/api/account/totp",
            &current,
            json!({ "password": PASSWORD, "code": "000000" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let old_code = fresh_code(&state, anna).await;
        let (status, setup) = post(
            &state,
            "/api/account/totp",
            &current,
            json!({ "password": PASSWORD, "code": old_code }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let secret = setup["secret"].as_str().unwrap().to_string();
        assert!(setup["qr"]["modules"].as_str().unwrap().len() > 100);

        // Bis zur Bestätigung gilt das alte Geheimnis weiter.
        let still_old = fresh_code(&state, anna).await;
        assert_eq!(still_old, old_code);
        let new_code = two_factor::code_for(&secret, "anna", two_factor::now());
        let wrong = if new_code == "000000" {
            "111111"
        } else {
            "000000"
        };
        let (status, _) = post(
            &state,
            "/api/account/totp/confirm",
            &current,
            json!({ "code": wrong }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, body) = post(
            &state,
            "/api/account/totp/confirm",
            &current,
            json!({ "code": new_code }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let recovery = body["recovery_codes"].as_array().unwrap();
        assert_eq!(recovery.len(), 10);
        assert!(valid(&state, &current).await);
        assert!(!valid(&state, &other).await);

        // Altes Geheimnis gilt nicht mehr, das neue schon (nächster Schritt).
        if old_code != two_factor::code_for(&secret, "anna", two_factor::now()) {
            assert_eq!(
                login(&state, "anna", PASSWORD, &old_code).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        let next = two_factor::code_for(&secret, "anna", two_factor::now() + 30);
        assert_eq!(
            login(&state, "anna", PASSWORD, &next).await.0,
            StatusCode::OK
        );
        // Neue Wiederherstellungscodes funktionieren.
        let (status, _, _) = login(&state, "anna", PASSWORD, recovery[0].as_str().unwrap()).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn konto_loeschen() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let ben = add_user(&state, "ben", true).await;
        let cookie = cookie_for(&state, anna).await;
        let bens = cookie_for(&state, ben).await;
        let (_, own) = post(
            &state,
            "/api/bookmarks",
            &cookie,
            json!({ "url": "https://a.example" }),
        )
        .await;
        let own_id = own["id"].as_i64().unwrap();
        let image = crate::library::image_path(&state.images_dir, own_id);
        std::fs::write(&image, b"x").unwrap();
        let (_, alone) = post(&state, "/api/groups", &cookie, json!({ "name": "Allein" })).await;
        let (_, shared) = post(
            &state,
            "/api/groups",
            &cookie,
            json!({ "name": "Gemeinsam" }),
        )
        .await;
        let shared_id = shared["id"].as_i64().unwrap();
        post(
            &state,
            &format!("/api/groups/{shared_id}/invite"),
            &cookie,
            json!({ "username": "ben" }),
        )
        .await;
        post(
            &state,
            &format!("/api/groups/{shared_id}/accept"),
            &bens,
            json!({}),
        )
        .await;

        // Falscher Code: nichts gelöscht.
        let (status, _) = post(
            &state,
            "/api/account/delete",
            &cookie,
            json!({ "password": PASSWORD, "code": "000000" }),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(valid(&state, &cookie).await);

        let code = fresh_code(&state, anna).await;
        let (status, headers, _) = send(
            &state,
            json_request(
                "POST",
                "/api/account/delete",
                Some(&cookie),
                Some(json!({ "password": PASSWORD, "code": code })),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(
            headers
                .get(header::SET_COOKIE)
                .unwrap()
                .to_str()
                .unwrap()
                .contains("Max-Age=0")
        );
        assert!(!valid(&state, &cookie).await);
        assert!(!image.exists(), "Bilddateien gelöscht");
        let code = fresh_code(&state, ben).await;
        let _ = code;
        // Konto weg, Anmelden unmöglich.
        let exists = state
            .db
            .call(|c| crate::users::find_id(c, "anna"))
            .await
            .unwrap();
        assert_eq!(exists, None);

        // Ben behält die gemeinsame Gruppe, die Gruppe „Allein“ ist weg.
        let (_, _, library) = send(
            &state,
            json_request("GET", "/api/library", Some(&bens), None),
        )
        .await;
        let groups = library["groups"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["id"], shared_id);
        assert_eq!(groups[0]["members"], json!(["ben"]));
        let alone_id = alone["id"].as_i64().unwrap();
        let count: i64 = state
            .db
            .call(move |c| {
                c.query_row(
                    "SELECT COUNT(*) FROM groups WHERE id = ?1",
                    [alone_id],
                    |r| r.get(0),
                )
            })
            .await
            .unwrap();
        assert_eq!(count, 0);
        let _ = cookie_from;
    }

    #[tokio::test]
    async fn wartezeit_gilt_auch_fuer_kontoaktionen() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let cookie = cookie_for(&state, anna).await;
        // Mit gestohlener Sitzung das Passwort durchprobieren: wird gebremst.
        for _ in 0..4 {
            let (status, _) = post(
                &state,
                "/api/account/delete",
                &cookie,
                json!({ "password": "geraten-passwort", "code": "123456" }),
            )
            .await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        let code = fresh_code(&state, anna).await;
        let (status, _) = post(
            &state,
            "/api/account/delete",
            &cookie,
            json!({ "password": PASSWORD, "code": code }),
        )
        .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(valid(&state, &cookie).await);
    }
}
