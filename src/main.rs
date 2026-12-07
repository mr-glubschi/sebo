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

const USAGE: &str = "Usage: sebo [serve | add-user <name> | delete-user <name> | list-users \
                     | reset-2fa <name> | reset-password <name> | refresh-images [--all]]";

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
        (Some("refresh-images"), None) => cli(|ctx| refresh_images(ctx, false)),
        (Some("refresh-images"), Some(flag)) if flag == "--all" => {
            cli(|ctx| refresh_images(ctx, true))
        }
        (Some("refresh-images"), Some(other)) => {
            eprintln!("Unknown option: {other}\n{USAGE}");
            ExitCode::FAILURE
        }
        (Some("add-user" | "delete-user" | "reset-2fa" | "reset-password"), None) => {
            eprintln!("Please specify a username.\n{USAGE}");
            ExitCode::FAILURE
        }
        (Some("-h") | Some("--help"), _) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        (Some(other), _) => {
            eprintln!("Unknown command: {other}\n{USAGE}");
            ExitCode::FAILURE
        }
    }
}

fn fail(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("Error: {message}");
    ExitCode::FAILURE
}

fn serve() -> ExitCode {
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(message) => return fail(message),
    };
    init_tracing(&config.log_level);

    // Prepare the database (synchronously, before the server starts).
    let conn = match db::prepare(&config.data_dir) {
        Ok(conn) => conn,
        Err(message) => return fail(message),
    };
    if let Err(message) = startup_notes(&conn) {
        return fail(message);
    }
    if let Err(error) = session::purge_expired(&conn) {
        return fail(format!("Could not delete expired sessions: {error}"));
    }

    let images_dir = config.data_dir.join("images");
    if let Err(error) = std::fs::create_dir_all(&images_dir) {
        return fail(format!(
            "Cannot create image folder {}: {error}",
            images_dir.display()
        ));
    }
    // Remove images without a bookmark (e.g. after a crash in the middle of a fetch).
    // Before the fetch starts, otherwise files being written would be deleted.
    match library::remove_orphan_images(&conn, &images_dir) {
        Ok(0) => {}
        Ok(removed) => tracing::info!("Removed {removed} image files without a bookmark"),
        Err(error) => tracing::warn!("Could not clean up image files: {error}"),
    }
    drop(conn);
    restrict_data_dir(&config.data_dir);
    let fetcher = match net::Fetcher::new(config.allow_private_urls) {
        Ok(fetcher) => fetcher,
        Err(message) => return fail(message),
    };
    if config.allow_private_urls {
        tracing::info!("ALLOW_PRIVATE_URLS is active: internal addresses are fetched too");
    }

    // Few users, little load: a few threads are enough, even on servers with
    // many cores (the default would be one thread per core).
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(threads)
        .max_blocking_threads(32)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            return fail(format!("Could not start the runtime: {error}"));
        }
    };

    let result = runtime.block_on(async {
        let db = db::Db::open(db::db_path(&config.data_dir))
            .await
            .map_err(|error| format!("Cannot open database: {error}"))?;
        db.call(|conn| db::configure(conn))
            .await
            .map_err(|error| format!("Cannot configure database: {error}"))?;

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
            tracing::error!("Server stopped with error: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Note at startup as long as there is no user yet.
fn startup_notes(conn: &rusqlite::Connection) -> Result<(), String> {
    let users = users::count(conn).map_err(|error| format!("Database error: {error}"))?;
    if users == 0 {
        tracing::info!(
            "No users yet. Create an account with: docker exec -it sebo add-user <name> \
             (or set REGISTRATION=true)"
        );
    }
    Ok(())
}

/// Context for the commands in the container.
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
        .map_err(|error| format!("Database error: {error}"))?
        .ok_or_else(|| format!("User \"{}\" not found", users::normalize_username(name)))
}

/// Command `add-user <name>`: ask for the password, create the account with
/// pending 2FA setup, show the QR code only here in the console.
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
    println!("User \"{username}\" created.");
    two_factor::print_setup(&two_factor::setup_url(&secret, &username)?, &username);
    Ok(())
}

/// Command `delete-user <name>`: delete the account with all its own data.
fn delete_user(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        println!(
            "Delete user \"{}\" with all their own bookmarks? Groups in which they are \
             the last member are deleted too. Type \"yes\" to confirm:",
            users::normalize_username(name)
        );
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|error| error.to_string())?;
        if answer.trim() != "yes" {
            return Err("Cancelled, nothing deleted.".into());
        }
    }
    users::delete_with_files(&mut cli.conn, id, &cli.images_dir)
        .map_err(|error| error.to_string())?;
    println!("User deleted. No restart needed.");
    Ok(())
}

/// Command `list-users`.
fn list_users(cli: &mut Cli) -> Result<(), String> {
    let list = users::list(&cli.conn).map_err(|error| error.to_string())?;
    if list.is_empty() {
        println!("No users yet.");
    }
    for (name, confirmed) in list {
        let note = if confirmed {
            ""
        } else {
            "  (2FA not set up yet)"
        };
        println!("{name}{note}");
    }
    Ok(())
}

/// Command `refresh-images [--all]`: fetch the preview images and icons
/// again, by default only for bookmarks missing one of them. The running
/// server picks them up within a minute, no restart needed.
fn refresh_images(cli: &mut Cli, all: bool) -> Result<(), String> {
    let queued = library::queue_refresh(&cli.conn, all).map_err(|error| error.to_string())?;
    println!(
        "{queued} bookmark(s) queued. The running server fetches them in the background, \
         starting within a minute. No restart needed."
    );
    Ok(())
}

/// Command `reset-2fa <name>`: new secret, signs out all sessions of the user.
/// The running server reads the state from the database on every request,
/// so no restart is needed.
fn reset_2fa(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    let username = users::get(&cli.conn, id)
        .map_err(|e| e.to_string())?
        .username;
    let url = two_factor::reset(&mut cli.conn, id)?;
    println!("Two-factor authentication of \"{username}\" has been reset.");
    println!("All sessions of this user have been signed out. No restart needed.");
    two_factor::print_setup(&url, &username);
    Ok(())
}

/// Command `reset-password <name>`: set a new password and sign out all
/// sessions of the user.
fn reset_password(cli: &mut Cli, name: &str) -> Result<(), String> {
    let id = user_id(cli, name)?;
    let password = password::read_new_password()?;
    let hash = password::hash(&password)?;
    let tx = cli.conn.transaction().map_err(|error| error.to_string())?;
    users::set_password_hash(&tx, id, &hash).map_err(|error| error.to_string())?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])
        .map_err(|error| error.to_string())?;
    tx.commit().map_err(|error| error.to_string())?;
    println!("Password changed, all sessions of this user signed out.");
    Ok(())
}

/// The database and backups contain the 2FA secret: make the data folder
/// accessible only to the app user (also applies to older files).
fn restrict_data_dir(data_dir: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) =
            std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))
        {
            tracing::warn!(
                "Cannot restrict permissions of {}: {error}",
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
