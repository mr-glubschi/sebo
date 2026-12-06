use std::{path::PathBuf, sync::Arc};

use tokio::sync::{Mutex, Notify};

use crate::{config::Config, db::Db, net::Fetcher, pending::Pending, security::LoginGuard};

/// Gemeinsamer Zustand aller Anfragen.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub config: Arc<Config>,
    /// Hält die Wartezeiten nach Fehlversuchen. Logins und Bestätigungen
    /// laufen nacheinander, damit parallele Versuche sie nicht umgehen.
    pub login: Arc<Mutex<LoginGuard>>,
    /// Laufende Registrierungen und TOTP-Wechsel (nur im Speicher).
    pub pending: Arc<Mutex<Pending>>,
    /// Abruf fremder Seiten mit SSRF-Schutz.
    pub fetcher: Arc<Fetcher>,
    /// Weckt den Hintergrund-Abruf, wenn es neue Bookmarks gibt.
    pub worker: Arc<Notify>,
    /// Ablage der Vorschaubilder und Favicons.
    pub images_dir: PathBuf,
}
