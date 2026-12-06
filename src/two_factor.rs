//! Zwei-Faktor-Authentifizierung pro Benutzer: TOTP-Einrichtung, Prüfung,
//! Wiederherstellungscodes.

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
/// Crockford-Base32: ohne I, L, O, U. 32 Zeichen = 5 Bit pro Zeichen,
/// 12 Zeichen = 60 Bit pro Code.
const RECOVERY_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const RECOVERY_LENGTH: usize = 12;

/// Fester Schlüssel für die Scheinprüfung bei unbekanntem Benutzer.
const DUMMY_SECRET: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";

fn build_totp(secret_base32: &str, username: &str) -> Result<Totp, String> {
    let secret = Secret::try_from_base32(secret_base32)
        .map_err(|_| "Gespeichertes 2FA-Geheimnis ist ungültig".to_string())?;
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some("SEBO"))
        .with_account_name(username)
        .build()
        .map_err(|error| format!("2FA konnte nicht erstellt werden: {error:?}"))
}

/// Neues, zufälliges Geheimnis (Base32).
pub fn new_secret() -> String {
    Secret::generate().to_base32()
}

/// `otpauth://`-Adresse für die Authenticator-App.
pub fn setup_url(secret: &str, username: &str) -> Result<String, String> {
    build_totp(secret, username)?
        .to_url()
        .map_err(|error| format!("otpauth-Adresse konnte nicht erstellt werden: {error:?}"))
}

/// QR-Code als Raster für die Anzeige im Browser: `modules` enthält
/// `size * size` Zeichen, `1` = dunkel. Das Frontend zeichnet daraus ein SVG,
/// ohne fremdes HTML einzufügen.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct QrMatrix {
    pub size: u32,
    pub modules: String,
}

pub fn qr_matrix(url: &str) -> Result<QrMatrix, String> {
    let code = QrCode::new(url.as_bytes())
        .map_err(|error| format!("QR-Code konnte nicht erzeugt werden: {error}"))?;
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

/// Gibt QR-Code und Adresse für die Einrichtung aus (direkt auf stdout,
/// damit der QR-Code nicht durch das Log-Format zerstört wird).
pub fn print_setup(url: &str, username: &str) {
    let qr = QrCode::new(url.as_bytes())
        .map(|code| {
            code.render::<Dense1x2>()
                .dark_color(Dense1x2::Light)
                .light_color(Dense1x2::Dark)
                .quiet_zone(true)
                .build()
        })
        .unwrap_or_else(|_| "(QR-Code konnte nicht erzeugt werden)".into());

    println!();
    println!("============ SEBO: Zwei-Faktor-Einrichtung für {username} ============");
    println!();
    println!("Diesen QR-Code mit einer Authenticator-App scannen:");
    println!();
    println!("{qr}");
    println!();
    println!("Falls der QR-Code verzerrt ist, diese Adresse manuell eintragen:");
    println!("{url}");
    println!();
    println!("Danach in SEBO mit Benutzername, Passwort und Code aus der App anmelden.");
    println!("Nach der Bestätigung wird dieser Code nie wieder angezeigt.");
    println!("=====================================================================");
    println!();
}

pub enum CodeCheck {
    /// Gültiger TOTP-Code bzw. gültiger Wiederherstellungscode.
    Valid,
    /// Einrichtung abgeschlossen; die Wiederherstellungscodes werden
    /// genau einmal zurückgegeben.
    SetupCompleted {
        recovery_codes: Vec<String>,
    },
    Invalid,
}

fn normalize_digits(input: &str) -> Option<String> {
    let code: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
}

/// Prüft einen Code gegen ein neues, noch nicht gespeichertes Geheimnis
/// (Registrierung, TOTP-Wechsel). Gibt den verwendeten Schritt zurück.
pub fn check_new_secret(secret: &str, username: &str, input: &str, now: u64) -> Option<u64> {
    let code = normalize_digits(input)?;
    build_totp(secret, username).ok()?.check(&code, now)
}

/// Prüft einen eingegebenen Code eines Benutzers. Während der Einrichtung
/// schliesst ein gültiger TOTP-Code sie ab. Danach werden TOTP-Codes (jeder
/// nur einmal) und Wiederherstellungscodes angenommen.
///
/// Muss innerhalb einer Transaktion aufgerufen werden, die der Aufrufer
/// nur bei Erfolg bestätigt (zusammen mit dem Anlegen der Sitzung).
pub fn check_code(
    tx: &Connection,
    user_id: i64,
    input: &str,
    now: u64,
) -> Result<CodeCheck, String> {
    let db_error = |error: rusqlite::Error| format!("Datenbankfehler: {error}");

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
            // Code wurde schon einmal verwendet (oder ein älterer).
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

    // Wiederherstellungscodes gibt es erst nach der Einrichtung.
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

/// Ungefähr gleich teure Arbeit wie `check_code`, ohne etwas zu ändern.
/// Wird bei falschem Passwort oder unbekanntem Benutzer ausgeführt, damit
/// die Antwortzeit nichts verrät.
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
    // Verwechselbare Zeichen wie bei Crockford-Base32 korrigieren.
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
    // Alle Hashes des Benutzers laden und in konstanter Zeit vergleichen.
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

/// Ersetzt die Wiederherstellungscodes eines Benutzers und gibt die neuen
/// (lesbar formatiert) genau einmal zurück.
pub fn replace_recovery_codes(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<String>> {
    conn.execute(
        "DELETE FROM recovery_codes WHERE user_id = ?1",
        params![user_id],
    )?;
    let mut codes = Vec::with_capacity(RECOVERY_CODE_COUNT);
    for _ in 0..RECOVERY_CODE_COUNT {
        let bytes = random_bytes::<RECOVERY_LENGTH>();
        // 256 ist durch 32 teilbar, daher gleichverteilt.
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

/// Setzt die 2FA eines Benutzers zurück: neues, unbestätigtes Geheimnis,
/// keine Wiederherstellungscodes, alle seine Sitzungen abgemeldet.
/// Gibt die neue `otpauth://`-Adresse zurück.
pub fn reset(conn: &mut Connection, user_id: i64) -> Result<String, String> {
    let db_error = |error: rusqlite::Error| format!("Datenbankfehler: {error}");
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

/// Aktuelle Zeit für die TOTP-Prüfung.
pub fn now() -> u64 {
    now_secs().max(0) as u64
}

/// Aktueller Code eines Benutzers (nur für Tests).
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

    /// Prüfung in eigener Transaktion, wie im Login.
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
    fn einrichtung_replay_und_wiederherstellung() {
        let mut conn = open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let t = 2_000_000_000;

        // Falscher Code schliesst die Einrichtung nicht ab.
        let wrong = other_code(&conn, user, t);
        assert!(matches!(
            check(&mut conn, user, wrong, t),
            CodeCheck::Invalid
        ));
        // Wiederherstellungscodes gibt es vor der Einrichtung nicht.
        assert!(matches!(
            check(&mut conn, user, "AAAA-AAAA-AAAA", t),
            CodeCheck::Invalid
        ));

        let code = current_code(&conn, user, t);
        let CodeCheck::SetupCompleted { recovery_codes } = check(&mut conn, user, &code, t) else {
            panic!("Einrichtung sollte abgeschlossen werden");
        };
        assert_eq!(recovery_codes.len(), RECOVERY_CODE_COUNT);

        // Derselbe Code darf nicht zweimal funktionieren.
        assert!(matches!(
            check(&mut conn, user, &code, t),
            CodeCheck::Invalid
        ));
        // Der nächste Code schon.
        let next = current_code(&conn, user, t + 30);
        assert!(matches!(
            check(&mut conn, user, &next, t + 30),
            CodeCheck::Valid
        ));

        // Wiederherstellungscode: klein geschrieben und ohne Striche erlaubt, aber nur einmal.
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
    fn codes_gelten_nur_fuer_den_eigenen_benutzer() {
        let mut conn = open_test();
        let anna = crate::users::tests::add(&conn, "anna");
        let ben = crate::users::tests::add(&conn, "ben");
        let t = 2_000_000_000;
        let code = current_code(&conn, anna, t);
        let CodeCheck::SetupCompleted { recovery_codes } = check(&mut conn, anna, &code, t) else {
            panic!("Einrichtung");
        };
        let ben_code = current_code(&conn, ben, t + 30);
        check(&mut conn, ben, &ben_code, t + 30);

        // Annas TOTP-Code und Wiederherstellungscode gelten nicht für Ben.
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
        // Und bleibt für Anna gültig.
        assert!(matches!(
            check(&mut conn, anna, &recovery_codes[0], t),
            CodeCheck::Valid
        ));
    }

    #[test]
    fn zuruecksetzen() {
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
        // Andere Benutzer bleiben angemeldet.
        assert_eq!(
            count("SELECT COUNT(*) FROM sessions WHERE user_id = ?1", other),
            1
        );
    }

    #[test]
    fn neues_geheimnis_pruefen_und_qr() {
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
