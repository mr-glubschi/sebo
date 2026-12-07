//! Users: names, creating, changing and deleting.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::{db::now_secs, groups, library::remove_image_files, two_factor};

pub const MIN_USERNAME: usize = 3;
pub const MAX_USERNAME: usize = 32;
/// Longest accepted password input (argon2 handles any length, but very
/// long inputs only cost time).
pub const MAX_PASSWORD_BYTES: usize = 1024;

#[derive(Debug, PartialEq)]
pub enum UserError {
    Invalid(String),
    Taken,
    NotFound,
    Db(String),
}

impl std::fmt::Display for UserError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(message) | Self::Db(message) => write!(f, "{message}"),
            Self::Taken => write!(f, "This username is already taken"),
            Self::NotFound => write!(f, "User not found"),
        }
    }
}

impl From<rusqlite::Error> for UserError {
    fn from(error: rusqlite::Error) -> Self {
        if let rusqlite::Error::SqliteFailure(failure, _) = &error
            && failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
        {
            return Self::Taken;
        }
        Self::Db(error.to_string())
    }
}

/// Brings input into the canonical form: no surrounding spaces, lowercase.
/// For login, invitations and the CLI.
pub fn normalize_username(input: &str) -> String {
    input.trim().to_lowercase()
}

/// Validates a username (after `normalize_username`): only `a-z`, `0-9`,
/// `.`, `_`, `-`, 3 to 32 characters. The database checks the same again.
pub fn validate_username(input: &str) -> Result<String, UserError> {
    let name = normalize_username(input);
    let valid_chars = name
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'));
    if !valid_chars {
        return Err(UserError::Invalid(
            "The username may only contain lowercase letters (a–z), digits and . _ -".into(),
        ));
    }
    if !(MIN_USERNAME..=MAX_USERNAME).contains(&name.len()) {
        return Err(UserError::Invalid(format!(
            "The username must be {MIN_USERNAME} to {MAX_USERNAME} characters long"
        )));
    }
    Ok(name)
}

/// Validates a new password.
pub fn validate_password(password: &str) -> Result<(), UserError> {
    if password.chars().count() < crate::password::MIN_LENGTH {
        return Err(UserError::Invalid(format!(
            "The password must be at least {} characters long",
            crate::password::MIN_LENGTH
        )));
    }
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(UserError::Invalid("The password is too long".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct UserInfo {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub username: String,
}

/// For login: ID and password hash for the username.
pub fn find_login(conn: &Connection, username: &str) -> rusqlite::Result<Option<(i64, String)>> {
    conn.query_row(
        "SELECT id, password_hash FROM users WHERE username = ?1",
        params![username],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

pub fn find_id(conn: &Connection, username: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT id FROM users WHERE username = ?1",
        params![normalize_username(username)],
        |row| row.get(0),
    )
    .optional()
}

pub fn get(conn: &Connection, id: i64) -> Result<UserInfo, UserError> {
    conn.query_row(
        "SELECT id, username FROM users WHERE id = ?1",
        params![id],
        |row| {
            Ok(UserInfo {
                id: row.get(0)?,
                username: row.get(1)?,
            })
        },
    )
    .optional()?
    .ok_or(UserError::NotFound)
}

pub fn list(conn: &Connection) -> rusqlite::Result<Vec<(String, bool)>> {
    conn.prepare("SELECT username, totp_confirmed FROM users ORDER BY username")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

pub fn count(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM users", [], |row| row.get(0))
}

/// Creates a user. `confirmed = false`: the 2FA setup is completed
/// with the first login (`add-user`).
pub fn create(
    conn: &Connection,
    username: &str,
    password_hash: &str,
    totp_secret: &str,
    confirmed: bool,
) -> Result<i64, UserError> {
    let username = validate_username(username)?;
    conn.execute(
        "INSERT INTO users (username, password_hash, totp_secret, totp_confirmed, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![username, password_hash, totp_secret, confirmed, now_secs()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn rename(conn: &Connection, id: i64, username: &str) -> Result<UserInfo, UserError> {
    let username = validate_username(username)?;
    if conn.execute(
        "UPDATE users SET username = ?2 WHERE id = ?1",
        params![id, username],
    )? == 0
    {
        return Err(UserError::NotFound);
    }
    get(conn, id)
}

/// Sets a new password (already hashed).
pub fn set_password_hash(conn: &Connection, id: i64, hash: &str) -> Result<(), UserError> {
    if conn.execute(
        "UPDATE users SET password_hash = ?2 WHERE id = ?1",
        params![id, hash],
    )? == 0
    {
        return Err(UserError::NotFound);
    }
    Ok(())
}

/// Takes over a new, confirmed TOTP secret and creates new
/// recovery codes.
pub fn replace_totp(
    conn: &Connection,
    id: i64,
    secret: &str,
    step: u64,
) -> Result<Vec<String>, UserError> {
    if conn.execute(
        "UPDATE users SET totp_secret = ?2, totp_confirmed = 1, totp_last_step = ?3 WHERE id = ?1",
        params![id, secret, i64::try_from(step).unwrap_or(i64::MAX)],
    )? == 0
    {
        return Err(UserError::NotFound);
    }
    Ok(two_factor::replace_recovery_codes(conn, id)?)
}

/// Deletes a user with all their own data. They leave all groups;
/// groups in which they were the last member are deleted too. Returns the
/// IDs of deleted bookmarks so their images can be removed.
pub fn delete(conn: &mut Connection, id: i64) -> Result<Vec<i64>, UserError> {
    let tx = conn.transaction()?;
    get(&tx, id)?;
    let mut deleted: Vec<i64> = tx
        .prepare("SELECT id FROM bookmarks WHERE user_id = ?1")?
        .query_map(params![id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let memberships: Vec<i64> = tx
        .prepare("SELECT group_id FROM group_members WHERE user_id = ?1")?
        .query_map(params![id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for group in memberships {
        let outcome =
            groups::leave_in(&tx, id, group).map_err(|error| UserError::Db(error.to_string()))?;
        deleted.extend(outcome.deleted_bookmarks);
    }
    // ON DELETE CASCADE: folders, bookmarks, sessions, codes, favorites, invites.
    tx.execute("DELETE FROM users WHERE id = ?1", params![id])?;
    tx.commit()?;
    Ok(deleted)
}

/// Deletes a user including image files.
pub fn delete_with_files(
    conn: &mut Connection,
    id: i64,
    images_dir: &Path,
) -> Result<(), UserError> {
    let deleted = delete(conn, id)?;
    remove_image_files(images_dir, &deleted);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::db::open_test;

    /// Creates a test user with unconfirmed 2FA (fast hash).
    pub(crate) fn add(conn: &Connection, name: &str) -> i64 {
        create(
            conn,
            name,
            "$argon2id$test",
            &two_factor::new_secret(),
            false,
        )
        .unwrap()
    }

    #[test]
    fn validate_usernames() {
        assert_eq!(validate_username("  Yannick ").unwrap(), "yannick");
        assert_eq!(validate_username("a.b_c-1").unwrap(), "a.b_c-1");
        for bad in [
            "ab",
            "",
            &"a".repeat(33),
            "with space",
            "ümlaut",
            "аnna",
            "a/b",
            "a@b",
            "a+b",
        ] {
            assert!(validate_username(bad).is_err(), "{bad:?}");
        }
        assert_eq!(validate_username(&"a".repeat(32)).unwrap().len(), 32);
    }

    #[test]
    fn database_enforces_lowercase() {
        let conn = open_test();
        // Even bypassing the check, the database only accepts valid names.
        for bad in ["Anna", "an na", "ab", "аnna", "a*b"] {
            let result = conn.execute(
                "INSERT INTO users (username, password_hash, totp_secret, created_at)
                 VALUES (?1, 'x', 'x', 0)",
                [bad],
            );
            assert!(result.is_err(), "{bad:?}");
        }
        conn.execute(
            "INSERT INTO users (username, password_hash, totp_secret, created_at)
             VALUES ('a.b_c-9', 'x', 'x', 0)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn unique_and_rename() {
        let conn = open_test();
        let anna = add(&conn, "anna");
        assert_eq!(
            create(&conn, "ANNA", "x", "x", false),
            Err(UserError::Taken),
            "uppercase is the same name"
        );
        let ben = add(&conn, "ben");
        assert_eq!(rename(&conn, ben, "Anna"), Err(UserError::Taken));
        assert_eq!(
            rename(&conn, ben, "x"),
            Err(UserError::Invalid(
                "The username must be 3 to 32 characters long".into()
            ))
        );
        assert_eq!(
            rename(&conn, ben, " Benjamin ").unwrap().username,
            "benjamin"
        );
        assert_eq!(find_id(&conn, "BENJAMIN").unwrap(), Some(ben));
        assert_eq!(find_id(&conn, "ben").unwrap(), None);
        assert_eq!(get(&conn, anna).unwrap().username, "anna");
        assert_eq!(rename(&conn, 999, "new"), Err(UserError::NotFound));
    }

    #[test]
    fn validate_passwords() {
        assert!(validate_password("short").is_err());
        assert!(validate_password(&"x".repeat(12)).is_ok());
        assert!(validate_password(&"x".repeat(MAX_PASSWORD_BYTES + 1)).is_err());
    }

    #[test]
    fn deleting_a_user() {
        let mut conn = open_test();
        let anna = add(&conn, "anna");
        let ben = add(&conn, "ben");
        let own = crate::library::create_bookmark(
            &conn,
            anna,
            "https://a.example",
            None,
            Default::default(),
        )
        .unwrap();
        crate::session::create(&conn, anna).unwrap();
        // A group with only Anna is deleted, the shared group remains.
        let alone = groups::create(&conn, anna, "Alone").unwrap();
        let shared = groups::create(&conn, anna, "Shared").unwrap();
        groups::invite(&conn, anna, shared.id, "ben").unwrap();
        groups::accept(&conn, ben, shared.id).unwrap();
        let in_alone = crate::library::create_bookmark(
            &conn,
            anna,
            "https://alone.example",
            None,
            crate::library::Place {
                folder_id: None,
                group_id: Some(alone.id),
            },
        )
        .unwrap();
        let in_shared = crate::library::create_bookmark(
            &conn,
            anna,
            "https://shared.example",
            None,
            crate::library::Place {
                folder_id: None,
                group_id: Some(shared.id),
            },
        )
        .unwrap();

        let mut deleted = delete(&mut conn, anna).unwrap();
        deleted.sort();
        assert_eq!(deleted, vec![own.id, in_alone.id]);
        assert_eq!(get(&conn, anna), Err(UserError::NotFound));
        let one = |sql: &str| -> i64 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(one("SELECT COUNT(*) FROM sessions"), 0);
        assert_eq!(
            one(&format!(
                "SELECT COUNT(*) FROM groups WHERE id = {}",
                alone.id
            )),
            0
        );
        // Ben still sees the shared group with its content.
        let library = crate::library::load(&conn, ben).unwrap();
        assert_eq!(library.groups.len(), 1);
        assert_eq!(library.groups[0].members, vec!["ben".to_string()]);
        assert_eq!(
            library.bookmarks.iter().map(|b| b.id).collect::<Vec<_>>(),
            vec![in_shared.id]
        );
        assert_eq!(delete(&mut conn, anna), Err(UserError::NotFound));
    }
}
