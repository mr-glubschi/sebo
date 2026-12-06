//! Passwörter: argon2-Hashes erzeugen und prüfen.

use std::sync::OnceLock;

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};

pub const MIN_LENGTH: usize = 12;

pub fn hash(password: &str) -> Result<String, String> {
    let hash: PasswordHash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|error| format!("Hash konnte nicht erzeugt werden: {error}"))?;
    Ok(hash.to_string())
}

/// Prüft ein Passwort gegen einen gespeicherten argon2-Hash. Rechenintensiv,
/// daher aus async-Code über `spawn_blocking` aufrufen.
pub fn verify_hash(hash: &str, input: &str) -> bool {
    Argon2::default()
        .verify_password(input.as_bytes(), hash)
        .is_ok()
}

/// Gleich teure Prüfung wie `verify_hash`, für unbekannte Benutzer. So
/// verrät die Antwortzeit nicht, ob es einen Benutzernamen gibt.
pub fn dummy_verify(input: &str) {
    static DUMMY: OnceLock<String> = OnceLock::new();
    let hash = DUMMY.get_or_init(|| hash("dummy-passwort-fuer-gleiche-zeit").unwrap_or_default());
    let _ = verify_hash(hash, input);
}

/// Liest ein neues Passwort für die CLI: im Terminal zweimal verdeckt,
/// sonst (z. B. `echo … | docker exec -i`) eine Zeile von stdin.
pub fn read_new_password() -> Result<String, String> {
    use std::io::{BufRead, IsTerminal};

    let password = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("Neues Passwort: ")
            .map_err(|_| "Passwort konnte nicht gelesen werden".to_string())?;
        let second = rpassword::prompt_password("Passwort wiederholen: ")
            .map_err(|_| "Passwort konnte nicht gelesen werden".to_string())?;
        if first != second {
            return Err("Die Passwörter stimmen nicht überein.".into());
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|_| "Passwort konnte nicht gelesen werden".to_string())?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    crate::users::validate_password(&password).map_err(|error| error.to_string())?;
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_pruefen() {
        let hash = hash("geheimes-passwort").unwrap();
        assert!(hash.starts_with("$argon2"));
        assert!(!hash.contains("geheimes"));
        assert!(verify_hash(&hash, "geheimes-passwort"));
        assert!(!verify_hash(&hash, "anderes-passwort"));
        assert!(!verify_hash("kein-hash", "geheimes-passwort"));
    }
}
