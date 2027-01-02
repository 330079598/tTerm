//! The app's SQLite database (`tterm.db` in the config directory).
//!
//! All writes share one connection. Stores keep their queries in
//! functions that take a `&Connection` so tests can run them against an
//! in-memory database, and reach the app database through [`get`].

pub mod client_lock;
pub mod legacy_import;
pub mod meta;
mod migrations;

use crate::config::paths::ensure_config_dir;
use rusqlite::{Connection, Transaction};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

pub(crate) const DATABASE_FILE: &str = "tterm.db";

static DATABASE: OnceLock<Result<Database, String>> = OnceLock::new();
/// Set when the JSON import failed; the database then refuses to be used so
/// nothing is written that a retried import would overwrite.
pub static IMPORT_ERROR: OnceLock<String> = OnceLock::new();

pub struct Database {
    connection: Mutex<Connection>,
    monitor_changes: tokio::sync::watch::Sender<()>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut connection = Connection::open(path)
            .map_err(|error| format!("Failed to open database '{}': {error}", path.display()))?;
        configure(&connection)?;
        migrations::apply(&mut connection)?;
        restrict_file_permissions(path)?;

        Ok(Self {
            connection: Mutex::new(connection),
            monitor_changes: tokio::sync::watch::Sender::new(()),
        })
    }

    /// Opens the app database inside a caller-provided config directory.
    ///
    /// This keeps the database filename in this module while letting isolated
    /// instances use the normal migrations without installing process-wide
    /// config or database paths.
    pub fn open_in_config_dir(config_dir: &Path) -> Result<Self, String> {
        Self::open(&config_dir.join(DATABASE_FILE))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn open_in_memory() -> Result<Self, String> {
        let mut connection = Connection::open_in_memory()
            .map_err(|error| format!("Failed to open in-memory database: {error}"))?;
        configure(&connection)?;
        migrations::apply(&mut connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
            monitor_changes: tokio::sync::watch::Sender::new(()),
        })
    }

    /// A long history scan can share the WAL without monopolizing the app's
    /// connection mutex. In-memory databases have no second connection.
    pub(crate) fn open_reader(&self) -> Result<Option<Self>, String> {
        let path =
            self.read(|conn| Ok(conn.path().filter(|p| !p.is_empty()).map(str::to_owned)))?;
        let Some(path) = path else {
            return Ok(None);
        };
        let connection =
            Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(sql_error("Open history reader"))?;
        connection
            .busy_timeout(Duration::from_millis(150))
            .map_err(sql_error("Configure history reader"))?;
        connection
            .execute_batch("PRAGMA cache_size = -1024; PRAGMA query_only = ON;")
            .map_err(sql_error("Configure history cache"))?;
        Ok(Some(Self {
            connection: Mutex::new(connection),
            monitor_changes: tokio::sync::watch::Sender::new(()),
        }))
    }

    /// Only committed settings imports and syncs bypass the recorder's own queue.
    pub(crate) fn monitor_settings_changed(&self) {
        self.monitor_changes.send_replace(());
    }

    pub(crate) fn subscribe_monitor_settings(&self) -> tokio::sync::watch::Receiver<()> {
        self.monitor_changes.subscribe()
    }

    pub fn lock(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.connection
            .lock()
            .map_err(|_| "Database lock was poisoned".to_string())
    }

    /// Runs `f` on the shared connection.
    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
        let connection = self.lock()?;
        f(&connection)
    }

    /// Runs `f` in a transaction that commits only when `f` succeeds.
    pub fn write<T>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut connection = self.lock()?;
        let transaction = connection
            .transaction()
            .map_err(|error| format!("Failed to start database transaction: {error}"))?;
        let value = f(&transaction)?;
        transaction
            .commit()
            .map_err(|error| format!("Failed to commit database transaction: {error}"))?;
        Ok(value)
    }
}

/// Opens the app database. Called once during setup, after the config
/// directory is initialized; the outcome is kept so later calls to [`get`]
/// report the same error instead of retrying.
pub fn init() -> Result<&'static Database, String> {
    DATABASE
        .get_or_init(|| {
            ensure_config_dir().and_then(|directory| Database::open_in_config_dir(&directory))
        })
        .as_ref()
        .map_err(Clone::clone)
}

pub fn get() -> Result<&'static Database, String> {
    if let Some(error) = IMPORT_ERROR.get() {
        return Err(error.clone());
    }
    match DATABASE.get() {
        Some(database) => database.as_ref().map_err(Clone::clone),
        None => Err("Database is not initialized".to_string()),
    }
}

pub fn read<T>(f: impl FnOnce(&Connection) -> Result<T, String>) -> Result<T, String> {
    get()?.read(f)
}

pub fn write<T>(f: impl FnOnce(&Transaction<'_>) -> Result<T, String>) -> Result<T, String> {
    get()?.write(f)
}

pub fn sql_error(context: &str) -> impl Fn(rusqlite::Error) -> String + '_ {
    move |error| format!("{context}: {error}")
}

fn configure(connection: &Connection) -> Result<(), String> {
    connection
        .busy_timeout(Duration::from_secs(5))
        .map_err(|error| format!("Failed to configure SQLite busy timeout: {error}"))?;
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;\
             PRAGMA journal_mode = WAL;\
             PRAGMA synchronous = NORMAL;",
        )
        .map_err(|error| format!("Failed to configure database: {error}"))
}

#[cfg(unix)]
fn restrict_file_permissions(path: &Path) -> Result<(), String> {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).map_err(|error| {
        format!(
            "Failed to restrict database permissions '{}': {error}",
            path.display()
        )
    })
}

#[cfg(not(unix))]
fn restrict_file_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_enables_foreign_keys() {
        let database = Database::open_in_memory().expect("open database");
        let enabled: i64 = database
            .read(|connection| {
                connection
                    .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
                    .map_err(|error| error.to_string())
            })
            .expect("read pragma");
        assert_eq!(enabled, 1);
    }

    #[test]
    fn failed_write_rolls_back() {
        let database = Database::open_in_memory().expect("open database");
        let result: Result<(), String> = database.write(|transaction| {
            transaction
                .execute(
                    "INSERT INTO profile_groups (id, name) VALUES ('ops', 'ops')",
                    [],
                )
                .map_err(|error| error.to_string())?;
            Err("boom".to_string())
        });
        assert!(result.is_err());
        let count: i64 = database
            .read(|connection| {
                connection
                    .query_row("SELECT COUNT(*) FROM profile_groups", [], |row| row.get(0))
                    .map_err(|error| error.to_string())
            })
            .expect("count groups");
        assert_eq!(count, 0);
    }
}
