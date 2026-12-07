//! Passwords: create and verify argon2 hashes.

use std::sync::OnceLock;

use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};

pub const MIN_LENGTH: usize = 12;

pub fn hash(password: &str) -> Result<String, String> {
    let hash: PasswordHash = Argon2::default()
        .hash_password(password.as_bytes())
        .map_err(|error| format!("Could not create hash: {error}"))?;
    Ok(hash.to_string())
}

/// Verifies a password against a stored argon2 hash. CPU-intensive,
/// so call it from async code via `spawn_blocking`.
pub fn verify_hash(hash: &str, input: &str) -> bool {
    Argon2::default()
        .verify_password(input.as_bytes(), hash)
        .is_ok()
}

/// Same cost as `verify_hash`, for unknown users, so the response time
/// does not reveal whether a username exists.
pub fn dummy_verify(input: &str) {
    static DUMMY: OnceLock<String> = OnceLock::new();
    let hash = DUMMY.get_or_init(|| hash("dummy-passwort-fuer-gleiche-zeit").unwrap_or_default());
    let _ = verify_hash(hash, input);
}

/// Reads a new password for the CLI: hidden and twice in a terminal,
/// otherwise (e.g. `echo … | docker exec -i`) one line from stdin.
pub fn read_new_password() -> Result<String, String> {
    use std::io::{BufRead, IsTerminal};

    let password = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("New password: ")
            .map_err(|_| "Could not read password".to_string())?;
        let second = rpassword::prompt_password("Repeat password: ")
            .map_err(|_| "Could not read password".to_string())?;
        if first != second {
            return Err("The passwords do not match.".into());
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .map_err(|_| "Could not read password".to_string())?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    crate::users::validate_password(&password).map_err(|error| error.to_string())?;
    Ok(password)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_hash_roundtrip() {
        let hash = hash("secret-passphrase").unwrap();
        assert!(hash.starts_with("$argon2"));
        assert!(!hash.contains("secret"));
        assert!(verify_hash(&hash, "secret-passphrase"));
        assert!(!verify_hash(&hash, "another-password"));
        assert!(!verify_hash("not-a-hash", "secret-passphrase"));
    }
}
