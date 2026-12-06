mod account_api;
mod api;
mod backup;
mod config;
mod crypto;
mod db;
mod group_api;
mod groups;
mod images;
mod library;
mod library_api;
mod meta;
mod net;
mod netscape;
mod password;
mod pending;
mod security;
mod session;
mod state;
mod two_factor;
mod users;
mod web;
mod worker;

use std::{process::ExitCode, sync::Arc};

use config::Config;
use state::AppState;

const USAGE: &str = "Verwendung: sebo [serve | add-user <name> | delete-user <name> | list-users \
                     | reset-2fa <name> | reset-password <name>]";

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let name = args.next();

    match (command.as_deref(), name) {
        (None | Some("serve"), _) => serve(),
        (Some("add-user"), Some(name)) => cli(|ctx| add_user(ctx, &name)),
        (Some("delete-user"), Some(name)) => cli(|ctx| delete_user(ctx, &name)),
        (Some("list-users"), _) => cli(list_users),
        (Some("reset-2fa"), Some(name)) => cli(|ctx| reset_2fa(ctx, &name)),
        (Some("reset-password"), Some(name)) => cli(|ctx| reset_password(ctx, &name)),
        (Some("add-user" | "delete-user" | "reset-2fa" | "reset-password"), None) => {
            eprintln!("Bitte einen Benutzernamen angeben.\n{USAGE}");
            ExitCode::FAILURE
        }
        (Some("-h") | Some("--help"), _) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        (Some(other), _) => {
            eprintln!("Unbekannter Befehl: {other}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("Fehler: {message}");
    ExitCode::FAILURE
}

fn serve() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(message) => return fail(message),
    };
    init_tracing(&config.log_level);

    // Datenbank vorbereiten (synchron, vor dem Start des Servers).
    let conn = match db::prepare(&config.data_dir) {
        Ok(conn) => conn,
        Err(message) => return fail(message),
    };
    if let Err(message) = startup_notes(&conn) {
        return fail(message);
    }
    if let Err(error) = session::purge_expired(&conn) {
        return fail(format!(
            "Abgelaufene Sitzungen konnten nicht gelöscht werden: {error}"
        ));
    }

    let images_dir = config.data_dir.join("images");
    if let Err(error) = std::fs::create_dir_all(&images_dir) {
        return fail(format!(
            "Bildordner {} kann nicht angelegt werden: {error}",
            images_dir.display()
        ));
    }
    // Bilder ohne Bookmark (z. B. nach einem Absturz mitten im Abruf) entfernen. Vor dem Start des Abrufs, sonst würden
    // gerade entstehende Dateien gelöscht.
    match library::remove_orphan_images(&conn, &images_dir) {
        Ok(0) => {}
        Ok(removed) => tracing::info!("{removed} Bilddateien ohne Bookmark entfernt"),
        Err(error) => tracing::warn!("Bilddateien konnten nicht aufgeräumt werden: {error}"),
    }
    drop(conn);
    restrict_data_dir(&config.data_dir);
    let fetcher = match net::Fetcher::new(config.allow_private_urls) {
        Ok(fetcher) => fetcher,
        Err(message) => return fail(message),
    };
    if config.allow_private_urls {
        tracing::info!("ALLOW_PRIVATE_URLS ist aktiv: auch interne Adressen werden abgerufen");
    }

    // Wenige Benutzer, wenig Last: wenige Threads reichen, auch auf Servern mit
    // vielen Kernen (Standard wäre ein Thread pro Kern).
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .max_blocking_threads(32)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            return fail(format!(
                "Laufzeitumgebung konnte nicht gestartet werden: {error}"
            ));
        }
    };

    let result = runtime.block_on(async {
        let db = db::Db::open(db::db_path(&config.data_dir))
            .await
            .map_err(|error| format!("Datenbank kann nicht geöffnet werden: {error}"))?;
        db.call(|conn| db::configure(conn))
            .await
            .map_err(|error| format!("Datenbank kann nicht eingerichtet werden: {error}"))?;

        let state = AppState {
            db,
            config: Arc::new(config),
            login: Default::default(),
            pending: Default::default(),
            fetcher: Arc::new(fetcher),
            worker: Default::default(),
            images_dir,
        };
        worker::spawn(state.clone());
        backup::spawn(state.clone(), state.config.data_dir.clone());
        web::run(state).await.map_err(|error| error.to_string())
    });

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("Server beendet mit Fehler: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Hinweis beim Start, solange es noch keinen Benutzer gibt.
fn startup_notes(conn: &rusqlite::Connection) -> Result<(), String> {
    let users = users::count(conn).map_err(|error| format!("Datenbankfehler: {error}"))?;
    if users == 0 {
        tracing::info!(
            "Noch kein Benutzer. Konto anlegen mit: docker exec -it sebo add-user <name> \
             (oder REGISTRATION=true setzen)"
        );
    }
    Ok(())
}

/// Umgebung für die Befehle im Container.
struct Cli {
    conn: rusqlite::Connection,
    images_dir: std::path::PathBuf,
}

fn cli(command: impl FnOnce(&mut Cli) -> Result<(), String>) -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(message) => return fail(message),
    };
    init_tracing(&config.log_level);
    let conn = match db::prepare(&config.data_dir) {
        Ok(conn) => conn,
        Err(message) => return fail(message),
    };
    let mut cli = Cli {
        conn,
        images_dir: config.data_dir.join("images"),
    };
    match command(&mut cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => fail(message),
    }
}

fn user_id(cli: &Cli, name: &str) -> Result<i64, String> {
    users::find_id(&cli.conn, name)
        .map_err(|error| format!("Datenbankfehler: {error}"))?
        .ok_or_else(|| {
            format!(
                "Benutzer „{}“ nicht gefunden",
                users::normalize_username(name)
            )
        })
}

/// Befehl `add-user <name>`: Passwort abfragen, Konto mit offener
/// 2FA-Einrichtung anlegen, QR-Code nur hier in der Konsole zeigen.
fn add_user(cli: &mut Cli, name: &str) -> Result<(), String> {
    let username = users::validate_username(name).map_err(|error| error.to_string())?;
    if users::find_id(&cli.conn, &username)
        .map_err(|error| error.to_string())?
        .is_some()
    {
        return Err(users::UserError::Taken.to_string());
    }
    let password = password::read_new_password()?;
    let hash = password::hash(&password)?;
    let secret = two_factor::new_secret();
    users::create(&cli.conn, &username, &hash, &secret, false)
        .map_err(|error| error.to_string())?;
    println!("Benutzer „{username}“ angelegt.");
    two_factor::print_setup(&two_factor::setup_url(&secret, &username)?, &username);
    Ok(())
}

/// Befehl `delete-user <name>`: Konto mit allen eigenen Daten löschen.
fn delete_user(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        println!(
            "Benutzer „{}“ mit allen eigenen Bookmarks löschen? Gruppen, deren letztes \
             Mitglied er ist, werden mitgelöscht. Zum Bestätigen „ja“ eingeben:",
            users::normalize_username(name)
        );
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|error| error.to_string())?;
        if answer.trim() != "ja" {
            return Err("Abgebrochen, nichts gelöscht.".into());
        }
    }
    users::delete_with_files(&mut cli.conn, id, &cli.images_dir)
        .map_err(|error| error.to_string())?;
    println!("Benutzer gelöscht. Ein Neustart ist nicht nötig.");
    Ok(())
}

/// Befehl `list-users`.
fn list_users(cli: &mut Cli) -> Result<(), String> {
    let list = users::list(&cli.conn).map_err(|error| error.to_string())?;
    if list.is_empty() {
        println!("Noch keine Benutzer.");
    }
    for (name, confirmed) in list {
        let note = if confirmed {
            ""
        } else {
            "  (2FA noch nicht eingerichtet)"
        };
        println!("{name}{note}");
    }
    Ok(())
}

/// Befehl `reset-2fa <name>`: neues Geheimnis, alle Sitzungen des Benutzers
/// abmelden. Der laufende Server liest den Zustand bei jeder Anfrage aus der
/// Datenbank, ein Neustart ist daher nicht nötig.
fn reset_2fa(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    let username = users::get(&cli.conn, id)
        .map_err(|e| e.to_string())?
        .username;
    let url = two_factor::reset(&mut cli.conn, id)?;
    println!("Die Zwei-Faktor-Authentifizierung von „{username}“ wurde zurückgesetzt.");
    println!("Alle Sitzungen dieses Benutzers wurden abgemeldet. Ein Neustart ist nicht nötig.");
    two_factor::print_setup(&url, &username);
    Ok(())
}

/// Befehl `reset-password <name>`: neues Passwort setzen und alle Sitzungen
/// des Benutzers abmelden.
fn reset_password(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    let password = password::read_new_password()?;
    let hash = password::hash(&password)?;
    let tx = cli.conn.transaction().map_err(|error| error.to_string())?;
    users::set_password_hash(&tx, id, &hash).map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])
        .map_err(|error| error.to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    println!("Passwort geändert, alle Sitzungen dieses Benutzers abgemeldet.");
    Ok(())
}

/// Datenbank und Sicherungen enthalten das 2FA-Geheimnis: den Datenordner
/// nur für den App-Benutzer zugänglich machen (gilt auch für ältere Dateien).
fn restrict_data_dir(data_dir: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) =
            std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))
        {
            tracing::warn!(
                "Rechte von {} nicht einschränkbar: {error}",
                data_dir.display()
            );
        }
    }
    #[cfg(not(unix))]
    let _ = data_dir;
}

fn init_tracing(level: &str) {
    let filter = tracing_subscriber::EnvFilter::try_new(format!("sebo={level}"))
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("sebo=info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
}
