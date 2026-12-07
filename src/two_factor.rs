//! Two-factor authentication per user: TOTP setup, verification,
//! recovery codes.

use qrcode::{QrCode, render::unicode::Dense1x2};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;
use subtle::ConstantTimeEq;
use totp_rs::{Builder, Secret, Totp};

use crate::{
    crypto::{random_bytes, sha256_hex},
    db::now_secs,
};

pub const RECOVERY_CODE_COUNT: usize = 10;
/// Crockford Base32: without I, L, O, U. 32 characters = 5 bits per character,
/// 12 characters = 60 bits per code.
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const RECOVERY_LENGTH: usize = 12;

/// Fixed key for the dummy check with an unknown user.
const DUMMY_SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn build_totp(secret_base32: &str, username: &str) -> Result<Totp, String> {
    let secret = Secret::try_from_base32(secret_base32)
        .map_err(|_| "Stored 2FA secret is invalid".to_string())?;
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some("SEBO"))
        .with_account_name(username)
        .build()
        .map_err(|error| format!("Could not create 2FA: {error:?}"))
}

/// New random secret (Base32).
pub fn new_secret() -> String {
    Secret::generate().to_base32()
}

/// `otpauth://` address for the authenticator app.
pub fn setup_url(secret: &str, username: &str) -> Result<String, String> {
    build_totp(secret, username)?
        .to_url()
        .map_err(|error| format!("Could not create otpauth address: {error:?}"))
}

/// QR code as a grid for display in the browser: `modules` contains
/// `size * size` characters, `1` = dark. The frontend draws an SVG from it
/// without inserting foreign HTML.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct QrMatrix {
    pub size: u32,
    pub modules: String,
}

pub fn qr_matrix(url: &str) -> Result<QrMatrix, String> {
    let code = QrCode::new(url.as_bytes())
        .map_err(|error| format!("Could not create QR code: {error}"))?;
    let size = u32::try_from(code.width()).unwrap_or(0);
    let modules = code
        .to_colors()
        .iter()
        .map(|color| match color {
            qrcode::Color::Dark => '1',
            qrcode::Color::Light => '0',
        })
        .collect();
    Ok(QrMatrix { size, modules })
}

/// Prints the QR code and address for the setup (directly to stdout,
/// so the log format does not break the QR code).
pub fn print_setup(url: &str, username: &str) {
    let qr = QrCode::new(url.as_bytes())
        .map(|code| {
            code.render::<Dense1x2>()
                .dark_color(Dense1x2::Light)
                .light_color(Dense1x2::Dark)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_else(|_| "(could not create QR code)".into());

    println!();
    println!("============ SEBO: two-factor setup for {username} ============");
    println!();
    println!("Scan this QR code with an authenticator app:");
    println!();
    println!("{qr}");
    println!();
    println!("If the QR code looks distorted, enter this address manually:");
    println!("{url}");
    println!();
    println!("Then sign in to SEBO with username, password and a code from the app.");
    println!("After confirmation this code is never shown again.");
    println!("===============================================================");
    println!();
}

pub enum CodeCheck {
    /// Valid TOTP code or valid recovery code.
    Valid,
    /// Setup completed; the recovery codes are returned
    /// exactly once.
    SetupCompleted {
        recovery_codes: Vec<String>,
    },
    Invalid,
}

fn normalize_digits(input: &str) -> Option<String> {
    let code: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
}

/// Checks a code against a new, not yet stored secret
/// (registration, TOTP change). Returns the step used.
pub fn check_new_secret(secret: &str, username: &str, input: &str, now: u64) -> Option<u64> {
    let code = normalize_digits(input)?;
    build_totp(secret, username).ok()?.check(&code, now)
}

/// Checks a code entered by a user. During setup a valid TOTP code
/// completes it. After that TOTP codes (each only once) and recovery
/// codes are accepted.
///
/// Must be called inside a transaction that the caller only commits
/// on success (together with creating the session).
pub fn check_code(
    tx: &Connection,
    user_id: i64,
    input: &str,
    now: u64,
) -> Result<CodeCheck, String> {
    let db_error = |error: rusqlite::Error| format!("Database error: {error}");

    let row: Option<(String, String, bool, Option<i64>)> = tx
        .query_row(
            "SELECT username, totp_secret, totp_confirmed, totp_last_step FROM users WHERE id = ?1",
            params![user_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(db_error)?;
    let Some((username, secret, confirmed, last_step)) = row else {
        return Ok(CodeCheck::Invalid);
    };

    if let Some(code) = normalize_digits(input) {
        let totp = build_totp(&secret, &username)?;
        let Some(step) = totp.check(&code, now) else {
            return Ok(CodeCheck::Invalid);
        };
        if last_step.is_some_and(|last| i64::try_from(step).is_ok_and(|step| step <= last)) {
            // The code was already used (or an older one).
            return Ok(CodeCheck::Invalid);
        }
        tx.execute(
            "UPDATE users SET totp_last_step = ?2 WHERE id = ?1",
            params![user_id, i64::try_from(step).unwrap_or(i64::MAX)],
        )
        .map_err(db_error)?;

        let result = if confirmed {
            CodeCheck::Valid
        } else {
            tx.execute(
                "UPDATE users SET totp_confirmed = 1 WHERE id = ?1",
                params![user_id],
            )
            .map_err(db_error)?;
            let recovery_codes = replace_recovery_codes(tx, user_id).map_err(db_error)?;
            CodeCheck::SetupCompleted { recovery_codes }
        };
        return Ok(result);
    }

    // Recovery codes only exist after the setup.
    if !confirmed {
        return Ok(CodeCheck::Invalid);
    }
    let Some(normalized) = normalize_recovery_code(input) else {
        return Ok(CodeCheck::Invalid);
    };
    if consume_recovery_code(tx, user_id, &normalized).map_err(db_error)? {
        Ok(CodeCheck::Valid)
    } else {
        Ok(CodeCheck::Invalid)
    }
}

/// Roughly as expensive as `check_code`, without changing anything.
/// Runs for a wrong password or an unknown user so the response time
/// reveals nothing.
pub fn dummy_check(conn: &Connection, user_id: Option<i64>, input: &str, now: u64) {
    let _ = conn
        .query_row(
            "SELECT totp_secret, totp_confirmed, totp_last_step FROM users WHERE id = ?1",
            params![user_id.unwrap_or(-1)],
            |row| row.get::<_, String>(0),
        )
        .optional();
    if let Ok(totp) = build_totp(DUMMY_SECRET, "dummy") {
        let _ = totp.check(input.trim(), now);
    }
}

fn normalize_recovery_code(input: &str) -> Option<String> {
    // Correct confusable characters as in Crockford Base32.
    let normalized: String = input
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect();
    (normalized.len() == RECOVERY_LENGTH
        && normalized.bytes().all(|b| RECOVERY_ALPHABET.contains(&b)))
    .then_some(normalized)
}

fn consume_recovery_code(
    conn: &Connection,
    user_id: i64,
    normalized: &str,
) -> rusqlite::Result<bool> {
    let wanted = sha256_hex(normalized.as_bytes());
    // Load all hashes of the user and compare in constant time.
    let mut stmt = conn.prepare("SELECT code_hash FROM recovery_codes WHERE user_id = ?1")?;
    let hashes: Vec<String> = stmt
        .query_map(params![user_id], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let found = hashes
        .iter()
        .find(|hash| bool::from(hash.as_bytes().ct_eq(wanted.as_bytes())));
    match found {
        Some(hash) => {
            conn.execute(
                "DELETE FROM recovery_codes WHERE code_hash = ?1 AND user_id = ?2",
                params![hash, user_id],
            )?;
            Ok(true)
        }
        None => Ok(false),
    }
}

/// Replaces the recovery codes of a user and returns the new ones
/// (formatted for reading) exactly once.
pub fn replace_recovery_codes(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<String>> {
    conn.execute(
        "DELETE FROM recovery_codes WHERE user_id = ?1",
        params![user_id],
    )?;
    let mut codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let bytes = random_bytes::<RECOVERY_LENGTH>();
        // 256 is divisible by 32, so uniformly distributed.
        let raw: String = bytes
            .iter()
            .map(|b| RECOVERY_ALPHABET[(b & 31) as usize] as char)
            .collect();
        conn.execute(
            "INSERT INTO recovery_codes (code_hash, user_id) VALUES (?1, ?2)",
            params![sha256_hex(raw.as_bytes()), user_id],
        )?;
        codes.push(format!("{}-{}-{}", &raw[0..4], &raw[4..8], &raw[8..12]));
    }
    Ok(codes)
}

/// Resets the 2FA of a user: new unconfirmed secret, no recovery codes,
/// all their sessions signed out.
/// Returns the new `otpauth://` address.
pub fn reset(conn: &mut Connection, user_id: i64) -> Result<String, String> {
    let db_error = |error: rusqlite::Error| format!("Database error: {error}");
    let tx = conn.transaction().map_err(db_error)?;
    let username: String = tx
        .query_row(
            "SELECT username FROM users WHERE id = ?1",
            params![user_id],
            |row| row.get(0),
        )
        .map_err(db_error)?;
    let secret = new_secret();
    tx.execute(
        "UPDATE users SET totp_secret = ?2, totp_confirmed = 0, totp_last_step = NULL WHERE id = ?1",
        params![user_id, secret],
    )
    .map_err(db_error)?;
    tx.execute(
        "DELETE FROM recovery_codes WHERE user_id = ?1",
        params![user_id],
    )
    .map_err(db_error)?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", params![user_id])
        .map_err(db_error)?;
    let url = setup_url(&secret, &username)?;
    tx.commit().map_err(db_error)?;
    Ok(url)
}

/// Current time for the TOTP check.
pub fn now() -> u64 {
    now_secs().max(0) as u64
}

/// Current code of a user (tests only).
#[cfg(test)]
pub fn current_code(conn: &Connection, user_id: i64, time: u64) -> String {
    let (username, secret): (String, String) = conn
        .query_row(
            "SELECT username, totp_secret FROM users WHERE id = ?1",
            params![user_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    code_for(&secret, &username, time)
}

#[cfg(test)]
pub fn code_for(secret: &str, username: &str, time: u64) -> String {
    build_totp(secret, username)
        .unwrap()
        .generate(time)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_test;

    /// Check in its own transaction, as in the login.
    fn check(conn: &mut Connection, user: i64, code: &str, time: u64) -> CodeCheck {
        let tx = conn.transaction().unwrap();
        let result = check_code(&tx, user, code, time).unwrap();
        tx.commit().unwrap();
        result
    }

    fn other_code(conn: &Connection, user: i64, t: u64) -> &'static str {
        if current_code(conn, user, t) == "000000" {
            "111111"
        } else {
            "000000"
        }
    }

    #[test]
    fn setup_replay_and_recovery() {
        let mut conn = open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let t = 2_000_000_000;

        // A wrong code does not complete the setup.
        let wrong = other_code(&conn, user, t);
        assert!(matches!(
            check(&mut conn, user, wrong, t),
            CodeCheck::Invalid
        ));
        // Recovery codes do not exist before the setup.
        assert!(matches!(
            check(&mut conn, user, "AAAA-AAAA-AAAA", t),
            CodeCheck::Invalid
        ));

        let code = current_code(&conn, user, t);
        let CodeCheck::SetupCompleted { recovery_codes } = check(&mut conn, user, &code, t) else {
            panic!("setup should be completed");
        };
        assert_eq!(recovery_codes.len(), RECOVERY_CODE_COUNT);

        // The same code must not work twice.
        assert!(matches!(
            check(&mut conn, user, &code, t),
            CodeCheck::Invalid
        ));
        // The next code does.
        let next = current_code(&conn, user, t + 30);
        assert!(matches!(
            check(&mut conn, user, &next, t + 30),
            CodeCheck::Valid
        ));

        // Recovery code: lowercase and without dashes allowed, but only once.
        let recovery = recovery_codes[0].replace('-', "").to_lowercase();
        assert!(matches!(
            check(&mut conn, user, &recovery, t),
            CodeCheck::Valid
        ));
        assert!(matches!(
            check(&mut conn, user, &recovery, t),
            CodeCheck::Invalid
        ));
        assert!(matches!(
            check(&mut conn, user, &recovery_codes[1], t),
            CodeCheck::Valid
        ));
    }

    #[test]
    fn codes_only_work_for_their_own_user() {
        let mut conn = open_test();
        let anna = crate::users::tests::add(&conn, "anna");
        let ben = crate::users::tests::add(&conn, "ben");
        let t = 2_000_000_000;
        let code = current_code(&conn, anna, t);
        let CodeCheck::SetupCompleted { recovery_codes } = check(&mut conn, anna, &code, t) else {
            panic!("setup");
        };
        let ben_code = current_code(&conn, ben, t + 30);
        check(&mut conn, ben, &ben_code, t + 30);

        // Anna's TOTP code and recovery code do not work for Ben.
        let anna_next = current_code(&conn, anna, t + 60);
        if anna_next != current_code(&conn, ben, t + 60) {
            assert!(matches!(
                check(&mut conn, ben, &anna_next, t + 60),
                CodeCheck::Invalid
            ));
        }
        assert!(matches!(
            check(&mut conn, ben, &recovery_codes[0], t),
            CodeCheck::Invalid
        ));
        // And stays valid for Anna.
        assert!(matches!(
            check(&mut conn, anna, &recovery_codes[0], t),
            CodeCheck::Valid
        ));
    }

    #[test]
    fn reset_two_factor() {
        let mut conn = open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let other = crate::users::tests::add(&conn, "ben");
        let t = 2_000_000_000;
        let code = current_code(&conn, user, t);
        check(&mut conn, user, &code, t);
        crate::session::create(&conn, user).unwrap();
        crate::session::create(&conn, other).unwrap();
        let old_secret: String = conn
            .query_row("SELECT totp_secret FROM users WHERE id = ?1", [user], |r| {
                r.get(0)
            })
            .unwrap();

        let url = reset(&mut conn, user).unwrap();
        assert!(url.starts_with("otpauth://totp/"));
        let (secret, confirmed): (String, bool) = conn
            .query_row(
                "SELECT totp_secret, totp_confirmed FROM users WHERE id = ?1",
                [user],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_ne!(secret, old_secret);
        assert!(!confirmed);
        let count =
            |sql: &str, id: i64| -> i64 { conn.query_row(sql, [id], |r| r.get(0)).unwrap() };
        assert_eq!(
            count("SELECT COUNT(*) FROM sessions WHERE user_id = ?1", user),
            0
        );
        assert_eq!(
            count(
                "SELECT COUNT(*) FROM recovery_codes WHERE user_id = ?1",
                user
            ),
            0
        );
        // Other users stay signed in.
        assert_eq!(
            count("SELECT COUNT(*) FROM sessions WHERE user_id = ?1", other),
            1
        );
    }

    #[test]
    fn check_new_secret_and_qr() {
        let secret = new_secret();
        let t = 2_000_000_000;
        let code = code_for(&secret, "anna", t);
        assert!(check_new_secret(&secret, "anna", &code, t).is_some());
        assert!(check_new_secret(&secret, "anna", "12345", t).is_none());
        assert!(check_new_secret(&secret, "anna", "abcdef", t).is_none());

        let url = setup_url(&secret, "anna").unwrap();
        assert!(url.contains("anna"));
        let qr = qr_matrix(&url).unwrap();
        assert_eq!(qr.modules.len(), (qr.size * qr.size) as usize);
        assert!(qr.modules.bytes().all(|b| b == b'0' || b == b'1'));
    }
}
