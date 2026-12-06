use std::{path::PathBuf, sync::Arc};

use tokio::sync::{Mutex, Notify};

use crate::{config::Config, db::Db, net::Fetcher, pending::Pending, security::LoginGuard};

/// Gemeinsamer Zustand aller Anfragen.
#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub config: Arc<Config>,
    /// Holds the delays after failed attempts. Logins and confirmations
    /// run one after another so parallel attempts cannot bypass them.
    pub login: Arc<Mutex<LoginGuard>>,
    /// Ongoing registrations and TOTP changes (in memory only).
    pub pending: Arc<Mutex<Pending>>,
    /// Fetches foreign pages with SSRF protection.
    pub fetcher: Arc<Fetcher>,
    /// Wakes the background fetch when there are new bookmarks.
    pub worker: Arc<Notify>,
    /// Storage for preview images and favicons.
    pub images_dir: PathBuf,
}
