//! Sessions: random token in the cookie, only its hash in the database.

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

/// Extractor for routes that need a valid session. Contains the
/// ID of the signed-in user.
pub struct Authenticated(pub i64);

impl FromRequestParts<AppState> for Authenticated {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let https = is_https(&parts.headers, state.config.trust_proxy);
        match current_user(&state.db, &parts.headers, https).await? {
            Some(user) => Ok(Self(user)),
            None => Err(ApiError::new(StatusCode::UNAUTHORIZED, "Not signed in")),
        }
    }
}

/// A session expires after 30 days without use.
pub const IDLE_TIMEOUT_SECS: i64 = 30 * 24 * 60 * 60;
/// `last_seen_at` is updated at most once per hour.
const TOUCH_INTERVAL_SECS: i64 = 60 * 60;

const COOKIE_SECURE: &str = "__Host-sebo_session";
const COOKIE_PLAIN: &str = "sebo_session";

/// Creates a new token (for the cookie) and stores the session.
pub fn create(conn: &Connection, user_id: i64) -> rusqlite::Result<String> {
    let token = hex(&random_bytes::<32>());
    let now = now_secs();
    conn.execute(
        "INSERT INTO sessions (token_hash, created_at, last_seen_at, user_id) VALUES (?1, ?2, ?2, ?3)",
        params![sha256_hex(token.as_bytes()), now, user_id],
    )?;
    Ok(token)
}

/// Checks whether the token belongs to a valid session and extends it.
/// Returns the user of the session.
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

/// Signs out all other sessions of a user (e.g. after a password change).
/// `keep` = token of the current session.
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

/// User of the session for the token in the headers, if valid.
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

/// Reads the session token from the cookie header. With HTTPS only the
/// `__Host-` cookie counts, which other subdomains cannot set. Invalid
/// values are skipped instead of hiding the valid cookie.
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

/// `Set-Cookie` for a new session. With HTTPS with `__Host-` prefix and `Secure`.
/// The lifetime in the browser is long; expiry happens on the server after inactivity.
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
    fn session_create_validate_expire() {
        let conn = open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let token = create(&conn, user).unwrap();
        let now = now_secs();
        assert_eq!(validate(&conn, &token, now).unwrap(), Some(user));
        assert_eq!(
            validate(&conn, "ff".repeat(32).as_str(), now).unwrap(),
            None
        );
        // Only the hash is stored in the database.
        let stored: String = conn
            .query_row("SELECT token_hash FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_ne!(stored, token);
        // Invalid and deleted after the inactivity period.
        assert_eq!(
            validate(&conn, &token, now + IDLE_TIMEOUT_SECS + 10).unwrap(),
            None
        );
        assert_eq!(validate(&conn, &token, now).unwrap(), None);
    }

    #[test]
    fn session_belongs_to_user() {
        let conn = open_test();
        let anna = crate::users::tests::add(&conn, "anna");
        let ben = crate::users::tests::add(&conn, "ben");
        let now = now_secs();
        let a1 = create(&conn, anna).unwrap();
        let a2 = create(&conn, anna).unwrap();
        let b = create(&conn, ben).unwrap();
        assert_eq!(validate(&conn, &b, now).unwrap(), Some(ben));

        // Sign out Anna's other sessions: a1 stays, Ben stays.
        assert_eq!(delete_others(&conn, anna, &a1).unwrap(), 1);
        assert_eq!(validate(&conn, &a1, now).unwrap(), Some(anna));
        assert_eq!(validate(&conn, &a2, now).unwrap(), None);
        assert_eq!(validate(&conn, &b, now).unwrap(), Some(ben));

        // User deleted: their sessions are gone.
        conn.execute("DELETE FROM users WHERE id = ?1", [ben])
            .unwrap();
        assert_eq!(validate(&conn, &b, now).unwrap(), None);
    }

    #[test]
    fn read_cookie() {
        let mut headers = HeaderMap::new();
        let token = "ab".repeat(32);
        headers.insert(
            header::COOKIE,
            format!("other=1; sebo_session={token}").parse().unwrap(),
        );
        assert_eq!(token_from_headers(&headers, false), Some(token.clone()));
        // With HTTPS only the __Host- cookie counts.
        assert_eq!(token_from_headers(&headers, true), None);

        // A planted invalid cookie does not hide the valid one.
        headers.insert(
            header::COOKIE,
            format!("sebo_session=broken; sebo_session={token}")
                .parse()
                .unwrap(),
        );
        assert_eq!(token_from_headers(&headers, false), Some(token));

        headers.insert(header::COOKIE, "sebo_session=broken".parse().unwrap());
        assert_eq!(token_from_headers(&headers, false), None);
    }
}
