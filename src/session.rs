//! Sitzungen: zufälliges Token im Cookie, in der Datenbank nur dessen Hash.

use axum::{
    extract::FromRequestParts,
    http::{HeaderMap, StatusCode, header, request::Parts},
};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    api::ApiError,
    crypto::{hex, random_bytes, sha256_hex},
    db::{Db, now_secs},
    security::is_https,
    state::AppState,
};

/// Extractor für Routen, die eine gültige Sitzung brauchen. Enthält die
/// ID des angemeldeten Benutzers.
pub struct Authenticated(pub i64);

impl FromRequestParts<AppState> for Authenticated {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let https = is_https(&parts.headers, state.config.trust_proxy);
        match current_user(&state.db, &parts.headers, https).await? {
            Some(user) => Ok(Self(user)),
            None => Err(ApiError::new(StatusCode::UNAUTHORIZED, "Nicht angemeldet")),
        }
    }
}

/// Nach 30 Tagen ohne Nutzung läuft eine Sitzung ab.
pub const IDLE_TIMEOUT_SECS: i64 = 30 * 24 * 60 * 60;
/// `last_seen_at` wird höchstens einmal pro Stunde aktualisiert.
const TOUCH_INTERVAL_SECS: i64 = 60 * 60;

const COOKIE_SECURE: &str = "__Host-sebo_session";
const COOKIE_PLAIN: &str = "sebo_session";

/// Erzeugt ein neues Token (für das Cookie) und legt die Sitzung an.
pub fn create(conn: &Connection, user_id: i64) -> rusqlite::Result<String> {
    let token = hex(&random_bytes::<32>());
    let now = now_secs();
    conn.execute(
        "INSERT INTO sessions (token_hash, created_at, last_seen_at, user_id) VALUES (?1, ?2, ?2, ?3)",
        params![sha256_hex(token.as_bytes()), now, user_id],
    )?;
    Ok(token)
}

/// Prüft, ob das Token zu einer gültigen Sitzung gehört, und verlängert sie.
/// Gibt den Benutzer der Sitzung zurück.
pub fn validate(conn: &Connection, token: &str, now: i64) -> rusqlite::Result<Option<i64>> {
    let hash = sha256_hex(token.as_bytes());
    let found: Option<(i64, Option<i64>)> = conn
        .query_row(
            "SELECT last_seen_at, user_id FROM sessions WHERE token_hash = ?1",
            params![hash],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;

    let Some((last_seen, Some(user_id))) = found else {
        return Ok(None);
    };
    if now - last_seen > IDLE_TIMEOUT_SECS {
        conn.execute("DELETE FROM sessions WHERE token_hash = ?1", params![hash])?;
        return Ok(None);
    }
    if now - last_seen > TOUCH_INTERVAL_SECS {
        conn.execute(
            "UPDATE sessions SET last_seen_at = ?2 WHERE token_hash = ?1",
            params![hash, now],
        )?;
    }
    Ok(Some(user_id))
}

/// Meldet alle anderen Sitzungen eines Benutzers ab (z. B. nach einem
/// Passwortwechsel). `keep` = Token der aktuellen Sitzung.
pub fn delete_others(conn: &Connection, user_id: i64, keep: &str) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND token_hash <> ?2",
        params![user_id, sha256_hex(keep.as_bytes())],
    )
}

pub fn delete(conn: &Connection, token: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        params![sha256_hex(token.as_bytes())],
    )?;
    Ok(())
}

pub fn purge_expired(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM sessions WHERE last_seen_at < ?1",
        params![now_secs() - IDLE_TIMEOUT_SECS],
    )
}

/// Benutzer der Sitzung zum Token in den Headern, falls gültig.
pub async fn current_user(
    db: &Db,
    headers: &HeaderMap,
    https: bool,
) -> Result<Option<i64>, tokio_rusqlite::Error> {
    let Some(token) = token_from_headers(headers, https) else {
        return Ok(None);
    };
    let now = now_secs();
    db.call(move |conn| validate(conn, &token, now)).await
}

/// Liest das Sitzungs-Token aus dem Cookie-Header. Bei HTTPS zählt nur das
/// `__Host-`-Cookie, das andere Subdomains nicht setzen können. Ungültige
/// Werte werden übersprungen, statt das gültige Cookie zu verdecken.
pub fn token_from_headers(headers: &HeaderMap, https: bool) -> Option<String> {
    let wanted = if https { COOKIE_SECURE } else { COOKIE_PLAIN };
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter(|(name, _)| *name == wanted)
        .map(|(_, value)| value)
        .find(|value| value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_string)
}

/// `Set-Cookie` für eine neue Sitzung. Bei HTTPS mit `__Host-`-Präfix und `Secure`.
/// Die Laufzeit im Browser ist lang, abgelaufen wird serverseitig nach Inaktivität.
pub fn set_cookie(token: &str, https: bool) -> String {
    let name = if https { COOKIE_SECURE } else { COOKIE_PLAIN };
    let secure = if https { "; Secure" } else { "" };
    format!("{name}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age=34560000{secure}")
}

pub fn clear_cookies(https: bool) -> Vec<String> {
    let secure = if https { "; Secure" } else { "" };
    let mut cookies = vec![format!(
        "{COOKIE_PLAIN}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}"
    )];
    if https {
        cookies.push(format!(
            "{COOKIE_SECURE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0; Secure"
        ));
    }
    cookies
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test;

    #[test]
    fn sitzung_anlegen_pruefen_ablaufen() {
        let conn = open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let token = create(&conn, user).unwrap();
        let now = now_secs();
        assert_eq!(validate(&conn, &token, now).unwrap(), Some(user));
        assert_eq!(
            validate(&conn, "ff".repeat(32).as_str(), now).unwrap(),
            None
        );
        // Nur der Hash steht in der Datenbank.
        let stored: String = conn
            .query_row("SELECT token_hash FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_ne!(stored, token);
        // Nach Ablauf der Inaktivitätszeit ungültig und gelöscht.
        assert_eq!(
            validate(&conn, &token, now + IDLE_TIMEOUT_SECS + 10).unwrap(),
            None
        );
        assert_eq!(validate(&conn, &token, now).unwrap(), None);
    }

    #[test]
    fn sitzung_gehoert_zum_benutzer() {
        let conn = open_test();
        let anna = crate::users::tests::add(&conn, "anna");
        let ben = crate::users::tests::add(&conn, "ben");
        let now = now_secs();
        let a1 = create(&conn, anna).unwrap();
        let a2 = create(&conn, anna).unwrap();
        let b = create(&conn, ben).unwrap();
        assert_eq!(validate(&conn, &b, now).unwrap(), Some(ben));

        // Andere Sitzungen von Anna abmelden: a1 bleibt, Ben bleibt.
        assert_eq!(delete_others(&conn, anna, &a1).unwrap(), 1);
        assert_eq!(validate(&conn, &a1, now).unwrap(), Some(anna));
        assert_eq!(validate(&conn, &a2, now).unwrap(), None);
        assert_eq!(validate(&conn, &b, now).unwrap(), Some(ben));

        // Benutzer gelöscht: seine Sitzungen sind weg.
        conn.execute("DELETE FROM users WHERE id = ?1", [ben])
            .unwrap();
        assert_eq!(validate(&conn, &b, now).unwrap(), None);
    }

    #[test]
    fn cookie_lesen() {
        let mut headers = HeaderMap::new();
        let token = "ab".repeat(32);
        headers.insert(
            header::COOKIE,
            format!("andere=1; sebo_session={token}").parse().unwrap(),
        );
        assert_eq!(token_from_headers(&headers, false), Some(token.clone()));
        // Bei HTTPS zählt nur das __Host-Cookie.
        assert_eq!(token_from_headers(&headers, true), None);

        // Ein untergeschobenes ungültiges Cookie verdeckt das gültige nicht.
        headers.insert(
            header::COOKIE,
            format!("sebo_session=kaputt; sebo_session={token}")
                .parse()
                .unwrap(),
        );
        assert_eq!(token_from_headers(&headers, false), Some(token));

        headers.insert(header::COOKIE, "sebo_session=kaputt".parse().unwrap());
        assert_eq!(token_from_headers(&headers, false), None);
    }
}
