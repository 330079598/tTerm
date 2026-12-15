//! The recent-command list kept in `app_meta`, for the clients that have no
//! `localStorage`.
//!
//! The row holds the same camelCase JSON array the WebView writes, under the
//! `frontend.recent_commands` key of the shared frontend-state contract, so an
//! upgraded Tauri client reads what a native client recorded and the backup
//! and sync code keeps working. A row written under the old
//! [`RECENT_COMMANDS_STORAGE_KEY`] is read until the first new write replaces
//! it.

use super::recent::{
    ExecutedCommand, RECENT_COMMANDS_STORAGE_KEY, RecentCommand, add_recent_command,
    parse_recent_commands,
};
use crate::db::Database;
use crate::db::meta;
use crate::frontend_state::FRONTEND_RECENT_COMMANDS_KEY;
use rusqlite::Connection;

/// Reads the recent commands as the database keeps them.
pub fn load_recent_commands_from_db(database: &Database) -> Result<Vec<RecentCommand>, String> {
    database.read(read_recent_commands)
}

/// Records a run and returns the list as it now stands, newest first.
///
/// The read, the update and the write share one transaction, so two runs
/// recorded at once cannot drop each other's entry.
pub fn record_recent_command_in_db(
    database: &Database,
    executed: ExecutedCommand,
) -> Result<Vec<RecentCommand>, String> {
    database.write(|transaction| record_recent_command_at(transaction, &executed))
}

/// Reads the recent commands the app database keeps.
///
/// This is synchronous and reads the shared database, so callers on the UI
/// thread must move it to a blocking worker; [`load_recent_commands`] does.
fn read_recent_commands(connection: &Connection) -> Result<Vec<RecentCommand>, String> {
    let raw = match meta::get_raw(connection, FRONTEND_RECENT_COMMANDS_KEY)? {
        Some(raw) => Some(raw),
        // A row an older native client wrote stays readable until the next
        // write moves the list to the shared key.
        None => meta::get_raw(connection, RECENT_COMMANDS_STORAGE_KEY)?,
    };
    Ok(parse_recent_commands(raw.as_deref()))
}

/// Records a run in the open app database.
///
/// This is synchronous and reads the shared database, so callers on the UI
/// thread must move it to a blocking worker; [`record_recent_command`] does.
fn record_recent_command_at(
    connection: &Connection,
    executed: &ExecutedCommand,
) -> Result<Vec<RecentCommand>, String> {
    let current = read_recent_commands(connection)?;
    let next = add_recent_command(&current, executed);
    // A run without a command text leaves the stored list alone, as the
    // WebView's version does.
    if next != current {
        let value = serde_json::to_value(&next)
            .map_err(|error| format!("Failed to encode recent commands: {error}"))?;
        crate::frontend_state::write_value(connection, "recentCommands", &value)?;
    }
    Ok(next)
}

/// Reads the last commands the app ran, newest first.
pub async fn load_recent_commands() -> Result<Vec<RecentCommand>, String> {
    crate::core::blocking::run_blocking(|| load_recent_commands_from_db(crate::db::get()?)).await
}

/// Records a run in the last-commands list and returns the new list.
pub async fn record_recent_command(
    executed: ExecutedCommand,
) -> Result<Vec<RecentCommand>, String> {
    crate::core::blocking::run_blocking(move || {
        record_recent_command_in_db(crate::db::get()?, executed)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{
        FRONTEND_RECENT_COMMANDS_KEY, RECENT_COMMANDS_STORAGE_KEY, load_recent_commands_from_db,
        record_recent_command_in_db,
    };
    use crate::command_library::recent::{ExecutedCommand, RECENT_COMMANDS_LIMIT};
    use crate::db::Database;
    use crate::db::meta;

    fn database() -> Database {
        Database::open_in_memory().expect("open an in-memory database")
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tterm-recent-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn executed(command_text: &str, profile_id: Option<&str>, executed_at: i64) -> ExecutedCommand {
        ExecutedCommand {
            command_text: command_text.to_owned(),
            profile_id: profile_id.map(str::to_owned),
            profile_name: profile_id.map(|id| format!("profile {id}")),
            executed_at,
        }
    }

    #[test]
    fn a_recorded_command_round_trips_through_the_database() {
        let database = database();
        assert_eq!(load_recent_commands_from_db(&database).unwrap(), Vec::new());

        let saved = record_recent_command_in_db(
            &database,
            executed("  git status ", Some("one"), 1_700_000_000_000),
        )
        .unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].command_text, "git status");
        assert_eq!(saved[0].profile_id.as_deref(), Some("one"));
        assert_eq!(saved[0].profile_name.as_deref(), Some("profile one"));
        assert_eq!(saved[0].last_used_at, 1_700_000_000_000);
        assert_eq!(saved[0].use_count, 1);

        // A fresh read sees the same camelCase JSON the WebView writes.
        assert_eq!(load_recent_commands_from_db(&database).unwrap(), saved);
        let raw = database
            .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_COMMANDS_KEY))
            .unwrap()
            .expect("a stored list");
        assert!(raw.contains("\"commandText\":\"git status\""), "{raw}");
        assert!(raw.contains("\"profileId\":\"one\""), "{raw}");
    }

    #[test]
    fn a_recorded_command_survives_reopening_the_database() {
        let dir = temp_dir("reopen");
        let path = dir.join("recent.db");
        {
            let database = Database::open(&path).expect("open a temp database");
            record_recent_command_in_db(&database, executed("uptime", Some("one"), 10)).unwrap();
        }

        let database = Database::open(&path).expect("reopen the temp database");
        let commands = load_recent_commands_from_db(&database).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].command_text, "uptime");
        assert_eq!(commands[0].profile_id.as_deref(), Some("one"));
        drop(database);
        std::fs::remove_dir_all(dir).expect("remove the temp dir");
    }

    #[test]
    fn the_same_command_in_one_profile_moves_to_the_front() {
        let database = database();
        record_recent_command_in_db(&database, executed("uptime", Some("one"), 10)).unwrap();
        record_recent_command_in_db(&database, executed("whoami", Some("one"), 20)).unwrap();
        let commands =
            record_recent_command_in_db(&database, executed(" uptime ", Some("one"), 30)).unwrap();

        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].command_text, "uptime");
        assert_eq!(commands[0].use_count, 2);
        assert_eq!(commands[0].last_used_at, 30);
        assert_eq!(commands[1].command_text, "whoami");
        assert_eq!(
            load_recent_commands_from_db(&database).unwrap(),
            commands,
            "the deduplicated list is what the database keeps"
        );
    }

    #[test]
    fn identical_commands_from_different_profiles_stay_separate() {
        let database = database();
        record_recent_command_in_db(&database, executed("uptime", Some("one"), 10)).unwrap();
        let commands =
            record_recent_command_in_db(&database, executed("uptime", Some("two"), 20)).unwrap();

        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].profile_id.as_deref(), Some("two"));
        assert_eq!(commands[1].profile_id.as_deref(), Some("one"));
        assert!(commands.iter().all(|command| command.use_count == 1));
    }

    #[test]
    fn the_list_forgets_beyond_the_limit() {
        let database = database();
        for index in 0..=RECENT_COMMANDS_LIMIT {
            record_recent_command_in_db(
                &database,
                executed(&format!("run {index}"), None, index as i64),
            )
            .unwrap();
        }

        let commands = load_recent_commands_from_db(&database).unwrap();
        assert_eq!(commands.len(), RECENT_COMMANDS_LIMIT);
        assert_eq!(
            commands[0].command_text,
            format!("run {RECENT_COMMANDS_LIMIT}")
        );
        assert!(
            !commands
                .iter()
                .any(|command| command.command_text == "run 0"),
            "the oldest run is forgotten"
        );
    }

    #[test]
    fn a_run_without_a_command_text_leaves_the_stored_list_alone() {
        let database = database();
        record_recent_command_in_db(&database, executed("uptime", None, 10)).unwrap();

        let before = load_recent_commands_from_db(&database).unwrap();
        let after = record_recent_command_in_db(&database, executed("   ", None, 20)).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn a_legacy_row_is_read_until_the_next_write_moves_the_list() {
        let database = database();
        database
            .write(|connection| {
                meta::put_raw(
                    connection,
                    RECENT_COMMANDS_STORAGE_KEY,
                    Some(
                        r#"[{"id":"legacy","commandText":"uptime","lastUsedAt":10,"useCount":1}]"#,
                    ),
                )
            })
            .unwrap();

        let commands = load_recent_commands_from_db(&database).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].command_text, "uptime");

        let saved = record_recent_command_in_db(&database, executed("whoami", None, 20)).unwrap();
        assert_eq!(saved.len(), 2);
        assert_eq!(saved[0].command_text, "whoami");
        assert_eq!(saved[1].command_text, "uptime");

        let raw = database
            .read(|connection| meta::get_raw(connection, FRONTEND_RECENT_COMMANDS_KEY))
            .unwrap()
            .expect("the merged list is stored under the shared key");
        assert!(raw.contains("\"uptime\""), "{raw}");
        assert!(raw.contains("\"whoami\""), "{raw}");
    }

    #[test]
    fn the_shared_row_wins_over_the_legacy_row_even_when_it_is_empty() {
        let database = database();
        database
            .write(|connection| {
                meta::put_raw(
                    connection,
                    RECENT_COMMANDS_STORAGE_KEY,
                    Some(
                        r#"[{"id":"legacy","commandText":"uptime","lastUsedAt":10,"useCount":1}]"#,
                    ),
                )?;
                meta::put_raw(
                    connection,
                    FRONTEND_RECENT_COMMANDS_KEY,
                    Some(
                        r#"[{"id":"shared","commandText":"whoami","lastUsedAt":20,"useCount":1}]"#,
                    ),
                )
            })
            .unwrap();

        let commands = load_recent_commands_from_db(&database).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].command_text, "whoami");

        // An empty shared list is a deliberate clear, not a missing row, so
        // the legacy list must not come back.
        database
            .write(|connection| meta::put_raw(connection, FRONTEND_RECENT_COMMANDS_KEY, Some("[]")))
            .unwrap();
        assert_eq!(load_recent_commands_from_db(&database).unwrap(), Vec::new());
    }

    #[test]
    fn malformed_stored_json_reads_as_an_empty_list() {
        let database = database();
        database
            .write(|connection| {
                meta::put_raw(connection, RECENT_COMMANDS_STORAGE_KEY, Some("{ not json"))
            })
            .unwrap();
        assert_eq!(load_recent_commands_from_db(&database).unwrap(), Vec::new());

        // A well-formed write replaces the unusable value.
        let commands =
            record_recent_command_in_db(&database, executed("uptime", None, 10)).unwrap();
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].command_text, "uptime");
        assert_eq!(commands[0].profile_id, None);
        assert_eq!(commands[0].last_used_at, 10);
        assert_eq!(commands[0].use_count, 1);
    }
}
