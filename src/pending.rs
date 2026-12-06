//! Angefangene, noch nicht bestätigte Vorgänge: Registrierungen und
//! TOTP-Wechsel. Nur im Speicher; nach einem Neustart oder nach
//! `PENDING_TTL` sind sie verfallen. Ein Konto entsteht erst, wenn der erste
//! Code aus der Authenticator-App bestätigt ist.

use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};

use crate::crypto::{hex, random_bytes};

pub const PENDING_TTL: Duration = Duration::from_secs(15 * 60);
/// Höchstzahl gleichzeitig offener Registrierungen.
pub const MAX_REGISTRATIONS: usize = 50;
/// Höchstzahl begonnener Registrierungen pro `START_WINDOW` (Schutz gegen
/// Missbrauch und gegen viele teure Passwort-Hashes).
pub const MAX_STARTS: usize = 20;
const START_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Falsche Codes pro offener Registrierung, danach verfällt sie.
pub const MAX_CODE_ATTEMPTS: u32 = 5;

#[derive(Debug, Clone)]
pub struct Registration {
    pub username: String,
    pub password_hash: String,
    pub secret: String,
    created: Instant,
    attempts: u32,
}

#[derive(Debug, Clone)]
pub struct TotpChange {
    pub secret: String,
    created: Instant,
}

#[derive(Debug, PartialEq)]
pub enum StartError {
    /// Zu viele Registrierungen in kurzer Zeit.
    TooMany,
}

#[derive(Debug, Default)]
pub struct Pending {
    registrations: HashMap<String, Registration>,
    totp: HashMap<i64, TotpChange>,
    starts: VecDeque<Instant>,
}

impl Pending {
    fn prune(&mut self, now: Instant) {
        let fresh = |created: Instant| now.duration_since(created) < PENDING_TTL;
        self.registrations.retain(|_, r| fresh(r.created));
        self.totp.retain(|_, t| fresh(t.created));
        while self
            .starts
            .front()
            .is_some_and(|first| now.duration_since(*first) > START_WINDOW)
        {
            self.starts.pop_front();
        }
    }

    /// Prüft das Limit und zählt den Versuch. Vor dem teuren Hashen aufrufen.
    pub fn allow_start(&mut self, now: Instant) -> Result<(), StartError> {
        self.prune(now);
        if self.starts.len() >= MAX_STARTS || self.registrations.len() >= MAX_REGISTRATIONS {
            return Err(StartError::TooMany);
        }
        self.starts.push_back(now);
        Ok(())
    }

    /// Ist der Name schon von einer offenen Registrierung belegt?
    pub fn username_reserved(&mut self, username: &str, now: Instant) -> bool {
        self.prune(now);
        self.registrations.values().any(|r| r.username == username)
    }

    /// Merkt sich eine Registrierung und gibt das Token für die Bestätigung zurück.
    pub fn add_registration(
        &mut self,
        username: String,
        password_hash: String,
        secret: String,
        now: Instant,
    ) -> String {
        self.prune(now);
        let token = hex(&random_bytes::<32>());
        self.registrations.insert(
            token.clone(),
            Registration {
                username,
                password_hash,
                secret,
                created: now,
                attempts: 0,
            },
        );
        token
    }

    pub fn registration(&mut self, token: &str, now: Instant) -> Option<Registration> {
        self.prune(now);
        self.registrations.get(token).cloned()
    }

    /// Zählt einen falschen Code; nach zu vielen verfällt die Registrierung.
    pub fn registration_failed(&mut self, token: &str) {
        if let Some(registration) = self.registrations.get_mut(token) {
            registration.attempts += 1;
            if registration.attempts >= MAX_CODE_ATTEMPTS {
                self.registrations.remove(token);
            }
        }
    }

    pub fn remove_registration(&mut self, token: &str) {
        self.registrations.remove(token);
    }

    pub fn set_totp(&mut self, user: i64, secret: String, now: Instant) {
        self.prune(now);
        self.totp.insert(
            user,
            TotpChange {
                secret,
                created: now,
            },
        );
    }

    pub fn totp(&mut self, user: i64, now: Instant) -> Option<TotpChange> {
        self.prune(now);
        self.totp.get(&user).cloned()
    }

    pub fn remove_totp(&mut self, user: i64) {
        self.totp.remove(&user);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registrierung_verfaellt_und_ist_begrenzt() {
        let now = Instant::now();
        let mut pending = Pending::default();
        let token = pending.add_registration("anna".into(), "h".into(), "s".into(), now);
        assert!(pending.username_reserved("anna", now));
        assert_eq!(pending.registration(&token, now).unwrap().username, "anna");
        assert!(pending.registration("falsch", now).is_none());
        // Nach Ablauf weg.
        let later = now + PENDING_TTL + Duration::from_secs(1);
        assert!(pending.registration(&token, later).is_none());
        assert!(!pending.username_reserved("anna", later));

        // Zu viele falsche Codes: verfällt.
        let token = pending.add_registration("ben".into(), "h".into(), "s".into(), now);
        for _ in 0..MAX_CODE_ATTEMPTS {
            assert!(pending.registration(&token, now).is_some());
            pending.registration_failed(&token);
        }
        assert!(pending.registration(&token, now).is_none());

        // Begrenzte Zahl an Starts pro Zeitfenster.
        let mut pending = Pending::default();
        for _ in 0..MAX_STARTS {
            pending.allow_start(now).unwrap();
        }
        assert_eq!(pending.allow_start(now), Err(StartError::TooMany));
        assert!(
            pending
                .allow_start(now + START_WINDOW + Duration::from_secs(1))
                .is_ok()
        );
    }

    #[test]
    fn totp_wechsel_pro_benutzer() {
        let now = Instant::now();
        let mut pending = Pending::default();
        pending.set_totp(1, "a".into(), now);
        assert_eq!(pending.totp(1, now).unwrap().secret, "a");
        assert!(pending.totp(2, now).is_none());
        pending.remove_totp(1);
        assert!(pending.totp(1, now).is_none());
        pending.set_totp(1, "b".into(), now);
        assert!(pending.totp(1, now + PENDING_TTL).is_none());
    }
}
