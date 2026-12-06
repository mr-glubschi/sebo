//! JSON-API unter `/api`.

use std::{net::SocketAddr, time::Instant};

use axum::{
    Json, Router,
    extract::{ConnectInfo, FromRequestParts, State},
    http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    password,
    security::is_https,
    session,
    state::AppState,
    two_factor::{self, CodeCheck},
    users,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/status", get(status))
        .route("/auth/login", post(login))
        .route("/auth/logout", post(logout))
        .route("/auth/register", post(register))
        .route("/auth/register/confirm", post(confirm_registration))
        .merge(crate::account_api::router())
        .merge(crate::group_api::router())
        .merge(crate::library_api::router())
        .fallback(|| async { ApiError::new(StatusCode::NOT_FOUND, "Nicht gefunden") })
}

/// Fehlerantwort als JSON: `{ "error": "…" }`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: String,
    pub(crate) retry_after: Option<u64>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn internal(error: impl std::fmt::Display) -> Self {
        tracing::error!("Interner Fehler: {error}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Interner Fehler")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self.retry_after {
            Some(seconds) => json!({ "error": self.message, "retry_after": seconds }),
            None => json!({ "error": self.message }),
        };
        let mut response = (self.status, Json(body)).into_response();
        if let Some(seconds) = self.retry_after
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

impl<E: std::fmt::Display> From<tokio_rusqlite::Error<E>> for ApiError {
    fn from(error: tokio_rusqlite::Error<E>) -> Self {
        Self::internal(error)
    }
}

/// Führt eine Funktion in der Datenbank aus. Fehler der Funktion werden über
/// `Into<ApiError>` übersetzt (z. B. „nicht gefunden“, „vergeben“), Fehler
/// der Verbindung selbst als interner Fehler.
pub(crate) async fn run_db<T, E, F>(state: &AppState, function: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    E: Into<ApiError> + Send + Sync + std::fmt::Display + 'static,
    F: FnOnce(&mut rusqlite::Connection) -> Result<T, E> + Send + 'static,
{
    match state.db.call(function).await {
        Ok(value) => Ok(value),
        Err(tokio_rusqlite::Error::Error(error)) => Err(error.into()),
        Err(error) => Err(ApiError::internal(error)),
    }
}

/// IP des Clients fürs Log (hinter Proxy nur mit `TRUST_PROXY`).
pub(crate) struct ClientIp(pub String);

impl FromRequestParts<AppState> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let forwarded = state
            .config
            .trust_proxy
            .then(|| parts.headers.get("x-forwarded-for"))
            .flatten()
            .and_then(|v| v.to_str().ok())
            // Der letzte Eintrag stammt vom eigenen Proxy, die vorderen
            // kann der Client selbst setzen.
            .and_then(|v| v.rsplit(',').next())
            .map(|v| v.trim().to_string());
        let direct = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|info| info.0.ip().to_string());
        Ok(Self(
            forwarded.or(direct).unwrap_or_else(|| "unbekannt".into()),
        ))
    }
}

#[derive(Serialize)]
struct StatusResponse {
    authenticated: bool,
    /// Können sich neue Benutzer selbst ein Konto erstellen?
    registration: bool,
    /// Angemeldeter Benutzer.
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
}

async fn status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<StatusResponse>, ApiError> {
    let https = is_https(&headers, state.config.trust_proxy);
    let user = session::current_user(&state.db, &headers, https).await?;
    let username = match user {
        Some(id) => state
            .db
            .call(move |conn| Ok::<_, rusqlite::Error>(users::get(conn, id).ok()))
            .await?
            .map(|user| user.username),
        None => None,
    };
    Ok(Json(StatusResponse {
        authenticated: username.is_some(),
        registration: state.config.registration,
        username,
    }))
}

/// Benutzername, Passwort und Code (TOTP oder Wiederherstellungscode).
#[derive(Deserialize)]
pub(crate) struct Credentials {
    pub username: String,
    pub password: String,
    pub code: String,
}

/// Ergebnis einer erfolgreichen Prüfung.
pub(crate) struct Verified {
    pub user_id: i64,
    /// Nur direkt nach Abschluss der 2FA-Einrichtung gesetzt.
    pub recovery_codes: Option<Vec<String>>,
    /// Neue Sitzung, falls angefordert.
    pub token: Option<String>,
}

fn too_many(seconds: u64) -> ApiError {
    ApiError {
        retry_after: Some(seconds),
        ..ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            format!("Zu viele Fehlversuche. Bitte {seconds} Sekunden warten."),
        )
    }
}

/// Prüft Benutzername, Passwort und Code mit Wartezeit nach Fehlversuchen.
/// Für den Login (`create_session`) und für Bestätigungen im Konto.
///
/// Der Code wird nur geprüft, wenn das Passwort stimmt, damit ein Angreifer
/// keine TOTP-Schritte oder Wiederherstellungscodes verbrauchen kann. Bei
/// falschem Passwort oder unbekanntem Namen läuft eine gleich teure
/// Scheinprüfung, damit die Antwortzeit nichts verrät. Codeprüfung und
/// Anlegen der Sitzung laufen in einer Transaktion, damit ein gleichzeitiges
/// `reset-2fa` keine Sitzung übrig lässt.
pub(crate) async fn verify_credentials(
    state: &AppState,
    ip: &str,
    credentials: Credentials,
    create_session: bool,
) -> Result<Verified, ApiError> {
    if credentials.password.len() > users::MAX_PASSWORD_BYTES
        || credentials.code.len() > 64
        || credentials.username.len() > 256
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Eingabe zu lang"));
    }
    let username = users::normalize_username(&credentials.username);

    // Prüfungen laufen nacheinander; die Sperre gilt bis zum Ende des Versuchs.
    let mut guard = state.login.lock().await;
    if let Some(wait) = guard.wait_time(&username, Instant::now()) {
        return Err(too_many(wait.as_secs().max(1)));
    }

    let lookup = username.clone();
    let found = state
        .db
        .call(move |conn| users::find_login(conn, &lookup))
        .await?;
    let user_id = found.as_ref().map(|(id, _)| *id);
    let input = credentials.password;
    let password_ok = tokio::task::spawn_blocking(move || match found {
        Some((_, hash)) => password::verify_hash(&hash, &input),
        None => {
            password::dummy_verify(&input);
            false
        }
    })
    .await
    .unwrap_or(false);

    let code = credentials.code;
    let outcome = state
        .db
        .call(move |conn| {
            let now = two_factor::now();
            let Some(user_id) = user_id.filter(|_| password_ok) else {
                two_factor::dummy_check(conn, user_id, &code, now);
                return Ok::<_, String>((CodeCheck::Invalid, None));
            };
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|error| error.to_string())?;
            let outcome = two_factor::check_code(&tx, user_id, &code, now)?;
            if matches!(outcome, CodeCheck::Invalid) {
                return Ok((outcome, None));
            }
            let token = if create_session {
                Some(session::create(&tx, user_id).map_err(|error| error.to_string())?)
            } else {
                None
            };
            tx.commit().map_err(|error| error.to_string())?;
            Ok((outcome, token))
        })
        .await?;

    let now = Instant::now();
    let recovery_codes = match outcome.0 {
        CodeCheck::Valid => None,
        CodeCheck::SetupCompleted { recovery_codes } => {
            tracing::info!("Zwei-Faktor-Einrichtung für {username} abgeschlossen.");
            Some(recovery_codes)
        }
        CodeCheck::Invalid => {
            if password_ok {
                guard.record_code_failure(&username, now);
                tracing::warn!("Fehlgeschlagener Login von {ip}: Passwort richtig, Code falsch");
            } else {
                guard.record_failure(&username, now);
                tracing::warn!("Fehlgeschlagener Login von {ip}");
            }
            return Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "Benutzername, Passwort oder Code falsch",
            ));
        }
    };
    guard.record_success(&username, now);
    drop(guard);
    Ok(Verified {
        user_id: user_id.unwrap_or_default(),
        recovery_codes,
        token: outcome.1,
    })
}

#[derive(Serialize)]
struct LoginResponse {
    /// Nur direkt nach Abschluss der 2FA-Einrichtung gesetzt.
    #[serde(skip_serializing_if = "Option::is_none")]
    recovery_codes: Option<Vec<String>>,
}

/// Antwort mit neuem Sitzungs-Cookie.
fn with_session_cookie(
    body: impl IntoResponse,
    token: &str,
    headers: &HeaderMap,
    state: &AppState,
) -> Result<Response, ApiError> {
    let https = is_https(headers, state.config.trust_proxy);
    let mut response = body.into_response();
    let cookie =
        HeaderValue::from_str(&session::set_cookie(token, https)).map_err(ApiError::internal)?;
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(response)
}

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(request): Json<Credentials>,
) -> Result<Response, ApiError> {
    let verified = verify_credentials(&state, &ip, request, true).await?;
    let token = verified
        .token
        .ok_or_else(|| ApiError::internal("Sitzung fehlt"))?;
    tracing::info!("Erfolgreicher Login von {ip}");
    with_session_cookie(
        Json(LoginResponse {
            recovery_codes: verified.recovery_codes,
        }),
        &token,
        &headers,
        &state,
    )
}

/// Löscht die Sitzungs-Cookies im Browser.
pub(crate) fn clear_session_cookies(response: &mut Response, https: bool) {
    for cookie in session::clear_cookies(https) {
        if let Ok(value) = HeaderValue::from_str(&cookie) {
            response.headers_mut().append(header::SET_COOKIE, value);
        }
    }
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, ApiError> {
    let https = is_https(&headers, state.config.trust_proxy);
    if let Some(token) = session::token_from_headers(&headers, https) {
        state
            .db
            .call(move |conn| session::delete(conn, &token))
            .await?;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    clear_session_cookies(&mut response, https);
    Ok(response)
}

impl From<users::UserError> for ApiError {
    fn from(error: users::UserError) -> Self {
        match error {
            users::UserError::Invalid(message) => ApiError::new(StatusCode::BAD_REQUEST, message),
            users::UserError::Taken => ApiError::new(StatusCode::CONFLICT, error.to_string()),
            users::UserError::NotFound => ApiError::new(StatusCode::NOT_FOUND, "Nicht gefunden"),
            users::UserError::Db(message) => ApiError::internal(message),
        }
    }
}

/// Neues Geheimnis für die Authenticator-App, wie es der Browser anzeigt.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub(crate) struct TotpSetup {
    /// Geheimnis zum Abtippen, falls der QR-Code nicht gescannt werden kann.
    pub secret: String,
    pub otpauth_url: String,
    pub qr: two_factor::QrMatrix,
}

pub(crate) fn totp_setup(secret: String, username: &str) -> Result<TotpSetup, ApiError> {
    let otpauth_url = two_factor::setup_url(&secret, username).map_err(ApiError::internal)?;
    let qr = two_factor::qr_matrix(&otpauth_url).map_err(ApiError::internal)?;
    Ok(TotpSetup {
        secret,
        otpauth_url,
        qr,
    })
}

fn registration_closed() -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "Die Registrierung ist geschlossen")
}

#[derive(Deserialize)]
struct RegisterRequest {
    username: String,
    password: String,
}

#[derive(Serialize)]
struct RegisterResponse {
    /// Für die Bestätigung; nur im Speicher des Servers, läuft nach 15 Minuten ab.
    token: String,
    #[serde(flatten)]
    setup: TotpSetup,
}

/// Schritt 1 der Registrierung: Name und Passwort prüfen, Geheimnis für die
/// Authenticator-App erzeugen. Das Konto entsteht erst mit der Bestätigung.
async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Json(request): Json<RegisterRequest>,
) -> Result<Json<RegisterResponse>, ApiError> {
    if !state.config.registration {
        return Err(registration_closed());
    }
    if request.username.len() > 256 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Eingabe zu lang"));
    }
    let username = users::validate_username(&request.username)?;
    users::validate_password(&request.password)?;

    let now = Instant::now();
    {
        let mut pending = state.pending.lock().await;
        if pending.allow_start(now).is_err() {
            tracing::warn!("Registrierung von {ip} abgewiesen: zu viele in kurzer Zeit");
            return Err(ApiError {
                retry_after: Some(60),
                ..ApiError::new(
                    StatusCode::TOO_MANY_REQUESTS,
                    "Gerade sind zu viele Registrierungen offen. Bitte später erneut versuchen.",
                )
            });
        }
        if pending.username_reserved(&username, now) {
            return Err(users::UserError::Taken.into());
        }
    }
    let lookup = username.clone();
    if state
        .db
        .call(move |conn| users::find_id(conn, &lookup))
        .await?
        .is_some()
    {
        return Err(users::UserError::Taken.into());
    }

    let password = request.password;
    let hash = tokio::task::spawn_blocking(move || password::hash(&password))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?;
    let secret = two_factor::new_secret();
    let setup = totp_setup(secret.clone(), &username)?;
    let token = state
        .pending
        .lock()
        .await
        .add_registration(username, hash, secret, Instant::now());
    Ok(Json(RegisterResponse { token, setup }))
}

#[derive(Deserialize)]
struct ConfirmRegistration {
    token: String,
    code: String,
}

/// Schritt 2: Code aus der App bestätigen, Konto anlegen und anmelden.
async fn confirm_registration(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(request): Json<ConfirmRegistration>,
) -> Result<Response, ApiError> {
    if !state.config.registration {
        return Err(registration_closed());
    }
    if request.token.len() > 128 || request.code.len() > 64 {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "Eingabe zu lang"));
    }
    let expired = || {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "Die Registrierung ist abgelaufen. Bitte neu beginnen.",
        )
    };
    let registration = state
        .pending
        .lock()
        .await
        .registration(&request.token, Instant::now())
        .ok_or_else(expired)?;
    let Some(step) = two_factor::check_new_secret(
        &registration.secret,
        &registration.username,
        &request.code,
        two_factor::now(),
    ) else {
        state
            .pending
            .lock()
            .await
            .registration_failed(&request.token);
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "Der Code ist falsch",
        ));
    };
    state
        .pending
        .lock()
        .await
        .remove_registration(&request.token);

    let username = registration.username.clone();
    let (recovery_codes, token) = run_db(&state, move |conn| {
        let tx = conn.transaction().map_err(users::UserError::from)?;
        let id = users::create(
            &tx,
            &registration.username,
            &registration.password_hash,
            &registration.secret,
            true,
        )?;
        let recovery_codes = users::replace_totp(&tx, id, &registration.secret, step)?;
        let token = session::create(&tx, id).map_err(users::UserError::from)?;
        tx.commit().map_err(users::UserError::from)?;
        Ok::<_, users::UserError>((recovery_codes, token))
    })
    .await?;
    tracing::info!("Neues Konto {username} registriert (von {ip})");
    with_session_cookie(
        Json(LoginResponse {
            recovery_codes: Some(recovery_codes),
        }),
        &token,
        &headers,
        &state,
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{config::Config, db, two_factor, web};

    use super::*;

    pub(crate) const PASSWORD: &str = "ein-sicheres-passwort";
    pub(crate) const HOST: &str = "sebo.test";
    pub(crate) const ORIGIN: &str = "http://sebo.test";

    pub(crate) async fn test_state() -> AppState {
        let db = db::Db::open_in_memory().await.unwrap();
        db.call(|conn| {
            db::configure(conn).map_err(|error| error.to_string())?;
            db::migrate(conn)?;
            Ok::<_, String>(())
        })
        .await
        .unwrap();
        AppState {
            db,
            config: Arc::new(Config::for_tests()),
            login: Default::default(),
            pending: Default::default(),
            fetcher: Arc::new(crate::net::Fetcher::new(true).unwrap()),
            worker: Default::default(),
            images_dir: tempfile::tempdir().unwrap().keep(),
        }
    }

    pub(crate) async fn with_registration() -> AppState {
        let mut state = test_state().await;
        let mut config = Config::for_tests();
        config.registration = true;
        state.config = Arc::new(config);
        state
    }

    /// Legt einen Benutzer mit dem Test-Passwort an. `confirmed`: 2FA schon eingerichtet.
    pub(crate) async fn add_user(state: &AppState, name: &'static str, confirmed: bool) -> i64 {
        let hash = password::hash(PASSWORD).unwrap();
        state
            .db
            .call(move |conn| {
                users::create(conn, name, &hash, &two_factor::new_secret(), confirmed)
                    .map_err(|e| e.to_string())
            })
            .await
            .unwrap()
    }

    /// Sitzungs-Cookie für einen Benutzer (ohne Login).
    pub(crate) async fn cookie_for(state: &AppState, user: i64) -> String {
        let token = state
            .db
            .call(move |conn| session::create(conn, user))
            .await
            .unwrap();
        format!("sebo_session={token}")
    }

    /// Aktueller TOTP-Code; gibt den letzten Schritt wieder frei, damit
    /// Tests mehrere Codes im selben 30-Sekunden-Fenster nutzen können.
    pub(crate) async fn fresh_code(state: &AppState, user: i64) -> String {
        let now = two_factor::now();
        state
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE users SET totp_last_step = NULL WHERE id = ?1",
                    [user],
                )?;
                Ok::<_, rusqlite::Error>(two_factor::current_code(conn, user, now))
            })
            .await
            .unwrap()
    }

    pub(crate) async fn send(
        state: &AppState,
        request: Request<Body>,
    ) -> (StatusCode, HeaderMap, serde_json::Value) {
        let response = web::router(state.clone()).oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, headers, json)
    }

    /// JSON-Anfrage mit passender Herkunft und optionalem Cookie.
    pub(crate) fn json_request(
        method: &str,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> Request<Body> {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::ORIGIN, ORIGIN);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        match body {
            Some(body) => builder
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        }
    }

    fn login_request(
        username: &str,
        password: &str,
        code: &str,
        origin: Option<&str>,
    ) -> Request<Body> {
        let mut builder = Request::post("/api/auth/login")
            .header(header::HOST, HOST)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(origin) = origin {
            builder = builder.header(header::ORIGIN, origin);
        }
        builder
            .body(Body::from(
                json!({ "username": username, "password": password, "code": code }).to_string(),
            ))
            .unwrap()
    }

    pub(crate) async fn login(
        state: &AppState,
        username: &str,
        password: &str,
        code: &str,
    ) -> (StatusCode, HeaderMap, Value) {
        send(state, login_request(username, password, code, Some(ORIGIN))).await
    }

    fn status_request(cookie: Option<&str>) -> Request<Body> {
        let mut builder = Request::get("/api/auth/status").header(header::HOST, HOST);
        if let Some(cookie) = cookie {
            builder = builder.header(header::COOKIE, cookie);
        }
        builder.body(Body::empty()).unwrap()
    }

    pub(crate) fn cookie_from(headers: &HeaderMap) -> String {
        let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        set_cookie.split(';').next().unwrap().to_string()
    }

    async fn sessions(state: &AppState) -> i64 {
        state
            .db
            .call(|conn| {
                conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            })
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn kompletter_login_ablauf() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", false).await;

        let (status, headers, body) = send(&state, status_request(None)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body,
            json!({ "authenticated": false, "registration": false })
        );
        assert!(headers.get(header::CONTENT_SECURITY_POLICY).is_some());
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");

        // Ohne passende Herkunft: abgewiesen (CSRF).
        let code = fresh_code(&state, anna).await;
        let (status, _, _) = send(&state, login_request("anna", PASSWORD, &code, None)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _, _) = send(
            &state,
            login_request("anna", PASSWORD, &code, Some("https://boese.example")),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        // Falsches Passwort mit richtigem Code: abgewiesen, Code bleibt unverbraucht.
        let (status, _, body) = login(&state, "anna", "falsches-passwort!", &code).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["error"], "Benutzername, Passwort oder Code falsch");

        // Einrichtung abschliessen; der Name ist unabhängig von Gross-/Kleinschreibung.
        let (status, headers, body) = login(&state, " ANNA ", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let recovery: Vec<String> = serde_json::from_value(body["recovery_codes"].clone()).unwrap();
        assert_eq!(recovery.len(), 10);
        let cookie = cookie_from(&headers);
        let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Lax"));

        let (_, _, body) = send(&state, status_request(Some(&cookie))).await;
        assert_eq!(
            body,
            json!({ "authenticated": true, "registration": false, "username": "anna" })
        );

        // Derselbe Code ein zweites Mal: abgewiesen.
        let (status, _, _) = login(&state, "anna", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Wiederherstellungscode funktioniert genau einmal, ohne neue Codes zu liefern.
        let (status, _, body) = login(&state, "anna", PASSWORD, &recovery[0]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.get("recovery_codes").is_none());
        let (status, _, _) = login(&state, "anna", PASSWORD, &recovery[0]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Abmelden: Sitzung ist danach ungültig.
        let (status, headers, _) = send(
            &state,
            json_request("POST", "/api/auth/logout", Some(&cookie), None),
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
        let (_, _, body) = send(&state, status_request(Some(&cookie))).await;
        assert_eq!(body["authenticated"], false);
    }

    #[tokio::test]
    async fn unbekannter_benutzer_verraet_nichts() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let code = fresh_code(&state, anna).await;
        // Gleiche Antwort wie bei falschem Passwort, keine Sitzung.
        for name in ["gibt-es-nicht", "", "ANNA mit Leerzeichen", "аnna"] {
            let (status, headers, body) = login(&state, name, PASSWORD, &code).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}");
            assert_eq!(
                body,
                json!({ "error": "Benutzername, Passwort oder Code falsch" })
            );
            assert!(headers.get(header::SET_COOKIE).is_none());
        }
        assert_eq!(sessions(&state).await, 0);
        // Annas Code wurde dabei nicht verbraucht.
        let (status, _, _) = login(&state, "anna", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn code_eines_anderen_benutzers_gilt_nicht() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        add_user(&state, "ben", true).await;
        let annas_code = fresh_code(&state, anna).await;
        // Ben kennt sein Passwort (gleich wie Annas), aber nur Annas Code.
        let (status, _, _) = login(&state, "ben", PASSWORD, &annas_code).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn wartezeit_pro_benutzer_nach_fehlversuchen() {
        let state = test_state().await;
        let anna = add_user(&state, "anna", true).await;
        let ben = add_user(&state, "ben", true).await;
        for _ in 0..4 {
            let (status, _, _) = login(&state, "anna", "falsches-passwort!", "123456").await;
            assert_eq!(status, StatusCode::UNAUTHORIZED);
        }
        // Anna muss warten, auch mit richtigen Daten …
        let code = fresh_code(&state, anna).await;
        let (status, headers, body) = login(&state, "anna", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        assert!(headers.get(header::RETRY_AFTER).is_some());
        assert!(body["retry_after"].as_u64().unwrap() >= 1);
        // … auch in anderer Schreibweise.
        let (status, _, _) = login(&state, "Anna", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
        // Ben ist davon nicht betroffen.
        let code = fresh_code(&state, ben).await;
        let (status, _, _) = login(&state, "ben", PASSWORD, &code).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn registrierung_geschlossen() {
        let state = test_state().await;
        let (status, _, body) = send(
            &state,
            json_request(
                "POST",
                "/api/auth/register",
                None,
                Some(json!({ "username": "neu", "password": PASSWORD })),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"], "Die Registrierung ist geschlossen");
        let (status, _, _) = send(
            &state,
            json_request(
                "POST",
                "/api/auth/register/confirm",
                None,
                Some(json!({ "token": "x", "code": "123456" })),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let users = state.db.call(|conn| users::count(conn)).await.unwrap();
        assert_eq!(users, 0);
    }

    async fn register(state: &AppState, username: &str, password: &str) -> (StatusCode, Value) {
        let (status, _, body) = send(
            state,
            json_request(
                "POST",
                "/api/auth/register",
                None,
                Some(json!({ "username": username, "password": password })),
            ),
        )
        .await;
        (status, body)
    }

    async fn confirm(state: &AppState, token: &str, code: &str) -> (StatusCode, HeaderMap, Value) {
        send(
            state,
            json_request(
                "POST",
                "/api/auth/register/confirm",
                None,
                Some(json!({ "token": token, "code": code })),
            ),
        )
        .await
    }

    #[tokio::test]
    async fn registrierung_mit_bestaetigung() {
        let state = with_registration().await;
        let (_, _, body) = send(&state, status_request(None)).await;
        assert_eq!(body["registration"], true);

        // Ungültige Eingaben.
        assert_eq!(
            register(&state, "ab", PASSWORD).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            register(&state, "mit leer", PASSWORD).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            register(&state, "neu", "zu-kurz").await.0,
            StatusCode::BAD_REQUEST
        );

        // Schritt 1: Gross geschrieben wird klein, QR-Code für den Browser.
        let (status, body) = register(&state, "Neu", PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let token = body["token"].as_str().unwrap().to_string();
        let secret = body["secret"].as_str().unwrap().to_string();
        assert!(body["otpauth_url"].as_str().unwrap().contains("neu"));
        let size = body["qr"]["size"].as_u64().unwrap();
        assert_eq!(
            body["qr"]["modules"].as_str().unwrap().len() as u64,
            size * size
        );
        // Noch kein Konto, der Name ist aber reserviert.
        assert_eq!(state.db.call(|c| users::count(c)).await.unwrap(), 0);
        assert_eq!(
            register(&state, "neu", PASSWORD).await.0,
            StatusCode::CONFLICT
        );

        // Falscher Code oder falsches Token: kein Konto.
        let now = two_factor::now();
        let right = two_factor::code_for(&secret, "neu", now);
        let wrong = if right == "000000" {
            "111111"
        } else {
            "000000"
        };
        let (status, _, _) = confirm(&state, &token, wrong).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _, _) = confirm(&state, "falsches-token", &right).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(state.db.call(|c| users::count(c)).await.unwrap(), 0);

        // Richtiger Code: Konto angelegt, angemeldet, Wiederherstellungscodes.
        let (status, headers, body) = confirm(&state, &token, &right).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["recovery_codes"].as_array().unwrap().len(), 10);
        let cookie = cookie_from(&headers);
        let (_, _, body) = send(&state, status_request(Some(&cookie))).await;
        assert_eq!(body["username"], "neu");
        // 2FA ist bestätigt, der Code kein zweites Mal verwendbar.
        let confirmed: bool = state
            .db
            .call(|c| {
                c.query_row(
                    "SELECT totp_confirmed FROM users WHERE username = 'neu'",
                    [],
                    |r| r.get(0),
                )
            })
            .await
            .unwrap();
        assert!(confirmed);
        let (status, _, _) = login(&state, "neu", PASSWORD, &right).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Das Token ist verbraucht, der Name vergeben.
        let (status, _, _) = confirm(&state, &token, &right).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            register(&state, "NEU", PASSWORD).await.0,
            StatusCode::CONFLICT
        );
    }

    #[tokio::test]
    async fn registrierung_verfaellt_nach_falschen_codes() {
        let state = with_registration().await;
        let (_, body) = register(&state, "neu", PASSWORD).await;
        let token = body["token"].as_str().unwrap().to_string();
        let secret = body["secret"].as_str().unwrap().to_string();
        let right = two_factor::code_for(&secret, "neu", two_factor::now());
        let wrong = if right == "000000" {
            "111111"
        } else {
            "000000"
        };
        for _ in 0..crate::pending::MAX_CODE_ATTEMPTS {
            assert_eq!(
                confirm(&state, &token, wrong).await.0,
                StatusCode::UNAUTHORIZED
            );
        }
        // Auch der richtige Code hilft jetzt nicht mehr.
        assert_eq!(
            confirm(&state, &token, &right).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(state.db.call(|c| users::count(c)).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn registrierungen_sind_begrenzt() {
        let state = with_registration().await;
        for i in 0..crate::pending::MAX_STARTS {
            let (status, _) = register(&state, &format!("user{i}"), PASSWORD).await;
            assert_eq!(status, StatusCode::OK);
        }
        let (status, _) = register(&state, "einer-zu-viel", PASSWORD).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn unbekannte_api_und_frontend_routen() {
        let state = test_state().await;
        let request = Request::get("/api/gibt-es-nicht")
            .body(Body::empty())
            .unwrap();
        let (status, _, body) = send(&state, request).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body["error"], "Nicht gefunden");

        let request = Request::get("/healthz").body(Body::empty()).unwrap();
        let response = web::router(state.clone()).oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
}
