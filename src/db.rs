//! SQLite: Öffnen, Einstellungen, Migrationen und Sicherung vor Migrationen.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use rusqlite_migration::{M, Migrations};

/// Asynchroner Zugriff auf die eine Datenbankverbindung.
pub type Db = tokio_rusqlite::Connection;

pub(crate) const MIGRATIONS: &[M<'static>] = &[M::up(include_str!("../migrations/001_schema.sql"))];

fn migrations() -> Migrations<'static> {
    Migrations::from_slice(MIGRATIONS)
}

pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("app.db")
}

/// Einstellungen, die für jede Verbindung gelten.
pub fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(())
}

/// Bringt die Datenbank auf den neuesten Stand.
pub fn migrate(conn: &mut Connection) -> Result<(), String> {
    migrations()
        .to_latest(conn)
        .map_err(|error| format!("Datenbank-Migration fehlgeschlagen: {error}"))
}

/// Legt Datenverzeichnis und Datenbank an, sichert sie vor anstehenden
/// Migrationen und migriert. Gibt eine fertige, synchrone Verbindung zurück.
pub fn prepare(data_dir: &Path) -> Result<Connection, String> {
    std::fs::create_dir_all(data_dir).map_err(|error| {
        format!(
            "Datenverzeichnis {} kann nicht angelegt werden: {error}",
            data_dir.display()
        )
    })?;

    let path = db_path(data_dir);
    let mut conn = Connection::open(&path).map_err(|error| {
        format!(
            "Datenbank {} kann nicht geöffnet werden: {error}",
            path.display()
        )
    })?;
    configure(&conn)
        .map_err(|error| format!("Datenbank kann nicht eingerichtet werden: {error}"))?;

    let current: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|error| format!("Datenbankversion nicht lesbar: {error}"))?;
    // Datenbank einer neueren SEBO-Version: nicht anfassen.
    let known = MIGRATIONS.len() as i64;
    if current > known {
        return Err(format!(
            "Die Datenbank hat Version {current}, dieses SEBO kennt nur bis {known}. Ein Wechsel \
             auf eine ältere Version wird nicht unterstützt. Die Daten wurden nicht verändert."
        ));
    }
    if current > 0 && current < known {
        backup_before_migration(&conn, data_dir, current)?;
    }

    migrate(&mut conn)?;
    Ok(conn)
}

fn backup_before_migration(conn: &Connection, data_dir: &Path, version: i64) -> Result<(), String> {
    let dir = data_dir.join("backups");
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Sicherungsordner kann nicht angelegt werden: {error}"))?;
    let target = dir.join(format!("sebo-vor-migration-v{version}-{}.db", now_secs()));
    conn.execute("VACUUM INTO ?1", params![target.to_string_lossy()])
        .map_err(|error| format!("Sicherung vor der Migration fehlgeschlagen: {error}"))?;
    tracing::info!(
        "Sicherung vor der Datenbank-Migration: {}",
        target.display()
    );
    Ok(())
}

/// Aktuelle Zeit in Sekunden seit 1970.
/// Datum (UTC) als JJJJ-MM-TT, ohne Datumsbibliothek.
pub fn date_string(secs: i64) -> String {
    // Algorithmus „civil_from_days“ von Howard Hinnant
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub fn open_test() -> Connection {
    let mut conn = Connection::open_in_memory().expect("In-Memory-Datenbank");
    configure(&conn).expect("Datenbank einrichten");
    migrate(&mut conn).expect("Migration");
    conn
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    /// Datenbank einer neueren Version: Start abbrechen, nichts verändern.
    #[test]
    fn neuere_datenbank_wird_nicht_angefasst() {
        let dir = tempfile::tempdir().unwrap();
        let path = super::db_path(dir.path());
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE beispiel (wert TEXT NOT NULL);
                 INSERT INTO beispiel VALUES ('bleibt');
                 PRAGMA user_version = 99;",
            )
            .unwrap();
        }
        let error = super::prepare(dir.path()).unwrap_err();
        assert!(error.contains("Version 99"), "{error}");

        let conn = Connection::open(&path).unwrap();
        let (version, wert): (i64, String) = conn
            .query_row(
                "SELECT (SELECT user_version FROM pragma_user_version), wert FROM beispiel",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((version, wert.as_str()), (99, "bleibt"));
        assert!(
            !dir.path().join("backups").exists(),
            "keine Migration versucht"
        );
    }

    /// Neuer Datenordner: Schema anlegen; zweiter Start ändert nichts.
    #[test]
    fn neuinstallation_und_neustart() {
        let dir = tempfile::tempdir().unwrap();
        let conn = super::prepare(dir.path()).unwrap();
        let user = crate::users::tests::add(&conn, "anna");
        drop(conn);
        let conn = super::prepare(dir.path()).unwrap();
        assert_eq!(crate::users::find_id(&conn, "anna").unwrap(), Some(user));
    }

    /// Ordner und Bookmarks brauchen genau einen Besitzer.
    #[test]
    fn genau_ein_besitzer() {
        let conn = super::open_test();
        let user = crate::users::tests::add(&conn, "anna");
        let group = crate::groups::create(&conn, user, "G").unwrap().id;
        let insert = |owner: &str| {
            conn.execute(
                &format!(
                    "INSERT INTO bookmarks (url, title, created_at, updated_at, user_id, group_id)
                     VALUES ('x', 'x', 0, 0, {owner})"
                ),
                [],
            )
        };
        assert!(insert("NULL, NULL").is_err());
        assert!(insert(&format!("{user}, {group}")).is_err());
        assert!(insert(&format!("{user}, NULL")).is_ok());
        assert!(insert(&format!("NULL, {group}")).is_ok());
        let folder = |owner: &str| {
            conn.execute(
                &format!("INSERT INTO folders (name, created_at, user_id, group_id) VALUES ('f', 0, {owner})"),
                [],
            )
        };
        assert!(folder("NULL, NULL").is_err());
        assert!(folder(&format!("{user}, {group}")).is_err());
        assert!(folder(&format!("{user}, NULL")).is_ok());
    }

    #[test]
    fn datum() {
        assert_eq!(super::date_string(0), "1970-01-01");
        assert_eq!(super::date_string(951_782_400), "2000-02-29");
        assert_eq!(super::date_string(1_795_651_200), "2026-11-26");
    }

    #[test]
    fn migrationen_sind_gueltig() {
        super::migrations().validate().expect("Migrationen gültig");
    }
}
