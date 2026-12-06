//! Daily database backup to `/data/backups/sebo-YYYYMMDD.db`.
//!
//! `VACUUM INTO` writes a consistent copy, even while SEBO is running.
//! The last `KEEP` daily copies are kept. Images are not backed up
//! (they can be fetched again at any time).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::params;

use crate::{db, state::AppState};

const KEEP: usize = 7;
/// Backups before database migrations (`sebo-before-migration-v<N>-<time>.db`).
const KEEP_MIGRATION: usize = 3;
const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);

pub fn spawn(state: AppState, data_dir: PathBuf) {
    tokio::spawn(async move {
        let dir = data_dir.join("backups");
        loop {
            match run(&state, &dir).await {
                Ok(Some(path)) => tracing::info!("Backup created: {}", path.display()),
                Ok(None) => {}
                Err(error) => tracing::error!("Backup failed: {error}"),
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// Creates today's backup unless it already exists.
async fn run(state: &AppState, dir: &Path) -> Result<Option<PathBuf>, String> {
    let name = format!(
        "sebo-{}.db",
        db::date_string(db::now_secs()).replace('-', "")
    );
    let target = dir.join(&name);
    if tokio::fs::try_exists(&target).await.unwrap_or(false) {
        return Ok(None);
    }
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|error| format!("Cannot create folder {}: {error}", dir.display()))?;

    // Write under a temporary name first so a half-written backup never remains.
    let temporary = dir.join(format!("{name}.tmp"));
    let _ = tokio::fs::remove_file(&temporary).await;
    let path = temporary.to_string_lossy().into_owned();
    state
        .db
        .call(move |conn| conn.execute("VACUUM INTO ?1", params![path]))
        .await
        .map_err(|error| error.to_string())?;
    tokio::fs::rename(&temporary, &target)
        .await
        .map_err(|error| error.to_string())?;

    rotate(dir).await;
    Ok(Some(target))
}

/// Deletes old daily copies, keeps the newest `KEEP`.
async fn rotate(dir: &Path) {
    let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
        return;
    };
    let mut daily = Vec::new();
    let mut migration = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_daily(&name) {
            daily.push(name);
        } else if let Some(time) = migration_time(&name) {
            migration.push((time, name));
        }
    }
    // Date format YYYYMMDD: alphabetical = chronological
    daily.sort();
    migration.sort();
    let migration: Vec<String> = migration.into_iter().map(|(_, name)| name).collect();
    for (list, keep) in [(&daily, KEEP), (&migration, KEEP_MIGRATION)] {
        let excess = list.len().saturating_sub(keep);
        for name in &list[..excess] {
            if let Err(error) = tokio::fs::remove_file(dir.join(name)).await {
                tracing::warn!("Cannot delete old backup {name}: {error}");
            }
        }
    }
}

/// Time of a pre-migration backup, taken from the file name.
fn migration_time(name: &str) -> Option<i64> {
    name.strip_prefix("sebo-before-migration-v")?
        .strip_suffix(".db")?
        .rsplit_once('-')?
        .1
        .parse()
        .ok()
}

/// `sebo-YYYYMMDD.db`, not the pre-migration backups.
fn is_daily(name: &str) -> bool {
    name.strip_prefix("sebo-")
        .and_then(|rest| rest.strip_suffix(".db"))
        .is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::test_state;

    #[test]
    fn recognizes_daily_backups() {
        assert!(is_daily("sebo-20261125.db"));
        assert!(!is_daily("sebo-before-migration-v1-1700000000.db"));
        assert!(!is_daily("sebo-20261125.db.tmp"));
        assert!(!is_daily("sebo-2026112.db"));
    }

    #[tokio::test]
    async fn backs_up_once_a_day_and_rotates() {
        let state = test_state().await;
        let dir = tempfile::tempdir().unwrap();
        // Old copies and a pre-migration backup
        tokio::fs::create_dir_all(dir.path()).await.unwrap();
        for day in 10..20 {
            std::fs::write(dir.path().join(format!("sebo-202001{day}.db")), b"old").unwrap();
        }
        for (version, time) in [(1, 1), (2, 5), (3, 30), (10, 20)] {
            std::fs::write(
                dir.path()
                    .join(format!("sebo-before-migration-v{version}-{time}.db")),
                b"x",
            )
            .unwrap();
        }

        let created = run(&state, dir.path()).await.unwrap().unwrap();
        assert!(created.exists());
        // Valid SQLite file
        let copy = rusqlite::Connection::open(&created).unwrap();
        let tables: i64 = copy
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name = 'bookmarks'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 1);

        // Second run on the same day: nothing
        assert!(run(&state, dir.path()).await.unwrap().is_none());

        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.iter().filter(|n| is_daily(n)).count(), KEEP);
        // Of the pre-migration backups the three newest remain
        assert!(!names.contains(&"sebo-before-migration-v1-1.db".to_string()));
        assert!(names.contains(&"sebo-before-migration-v2-5.db".to_string()));
        assert!(names.contains(&"sebo-before-migration-v10-20.db".to_string()));
        assert!(names.contains(&"sebo-before-migration-v3-30.db".to_string()));
        assert!(!names.contains(&"sebo-20200110.db".to_string()));
    }
}
