//! The tabs put away from the tab bar to be opened again later, kept across
//! launches. The frontend owns their shape; the backend only stores them and
//! drops any secret a tab carries, as it does for the session.
//!
//! What each terminal showed when it was put away is kept as a gzip file in
//! `collapsed-scrollback/`, apart from the session's `scrollback/`, whose
//! files go with the tabs of the session and with its setting.

use super::scrollback::{self, SavedScrollback, ScrollbackSnapshot};
use crate::core::blocking::run_blocking;
use crate::db::meta;
use crate::workspace::collapsed_tabs::{self, CollapsedSet};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tterm_terminal::terminal::Terminal;

const COLLAPSED_TABS_KEY: &str = "collapsed_tabs";
const CONTENT_DIR_NAME: &str = "collapsed-scrollback";

fn content_dir() -> Result<PathBuf, String> {
    Ok(crate::config::paths::get_config_path()?.join(CONTENT_DIR_NAME))
}

/// The keys of the terminal content the sets still refer to.
fn content_keys(sets: &Value) -> HashSet<String> {
    sets.as_array()
        .into_iter()
        .flatten()
        .filter_map(|set| set.get("groups")?.as_array())
        .flatten()
        .filter_map(|group| group.get("contentKeys")?.as_array())
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Drops the secrets of every tab of every set, wherever the sets keep them.
fn sanitize_sets(sets: Value) -> Value {
    let Value::Array(sets) = sets else {
        return Value::Array(Vec::new());
    };
    Value::Array(
        sets.into_iter()
            .map(|mut set| {
                if let Some(Value::Array(groups)) = set.get_mut("groups") {
                    for group in groups.iter_mut() {
                        if let Some(tabs) = group.get_mut("tabs") {
                            *tabs = super::sanitize_session_tabs(std::mem::take(tabs));
                        }
                    }
                }
                set
            })
            .collect(),
    )
}

fn read(connection: &Connection) -> Result<Value, String> {
    Ok(meta::get::<Value>(connection, COLLAPSED_TABS_KEY)?
        .map(sanitize_sets)
        .unwrap_or_else(|| Value::Array(Vec::new())))
}

fn write(connection: &Connection, sets: Value) -> Result<(), String> {
    let sets = sanitize_sets(sets);
    match &sets {
        Value::Array(entries) if entries.is_empty() => meta::remove(connection, COLLAPSED_TABS_KEY),
        _ => meta::set(connection, COLLAPSED_TABS_KEY, &sets),
    }
}

/// The sets a stored value holds, with whatever no longer makes sense left out.
pub fn read_collapsed_tabs(value: &Value) -> Vec<CollapsedSet> {
    collapsed_tabs::parse_collapsed_sets(value)
}

/// The value stored for `sets`, in the JSON shape both clients read.
pub fn write_collapsed_tabs(sets: &[CollapsedSet]) -> Value {
    serde_json::to_value(sets).unwrap_or_else(|_| Value::Array(Vec::new()))
}

/// The stored sets as typed values, read from a database connection.
pub(crate) fn read_sets_from_db(connection: &Connection) -> Result<Vec<CollapsedSet>, String> {
    Ok(read_collapsed_tabs(&read(connection)?))
}

/// Replaces the stored sets from a database connection.
pub(crate) fn write_sets_to_db(
    connection: &Connection,
    sets: &[CollapsedSet],
) -> Result<(), String> {
    write(connection, write_collapsed_tabs(sets))
}

/// Deletes collapsed content that none of `sets` still names.
pub(crate) fn prune_orphaned_content(sets: &[CollapsedSet]) -> Result<(), String> {
    let keep = sets
        .iter()
        .flat_map(|set| crate::workspace::collapsed_tabs::content_keys_of(&set.groups))
        .collect::<HashSet<_>>();
    scrollback::prune(&content_dir()?, &keep)
}

/// The tabs put away, the newest set first; an empty list when there are none.
pub async fn load_collapsed_tabs_service() -> Result<Value, String> {
    run_blocking(|| crate::db::read(read)).await
}

/// The tabs put away as typed sets, the newest set first; empty when there are
/// none, and without the sets that no longer make sense.
pub async fn load_collapsed_sets_service() -> Result<Vec<CollapsedSet>, String> {
    Ok(read_collapsed_tabs(&load_collapsed_tabs_service().await?))
}

/// Replaces the tabs put away with `sets`, and deletes the terminal content
/// of the tabs no longer among them.
pub async fn save_collapsed_tabs_service(sets: Value) -> Result<(), String> {
    run_blocking(move || {
        let keep = content_keys(&sets);
        crate::db::write(|transaction| write(transaction, sets))?;
        scrollback::prune(&content_dir()?, &keep)
    })
    .await
}

/// Replaces the tabs put away with `sets`, and deletes the terminal content
/// of the tabs no longer among them.
pub async fn save_collapsed_sets_service(sets: Vec<CollapsedSet>) -> Result<(), String> {
    save_collapsed_tabs_service(write_collapsed_tabs(&sets)).await
}

/// Keeps what the terminals of tabs being put away showed, each under its key.
pub async fn save_collapsed_content_service(
    snapshots: Vec<ScrollbackSnapshot>,
) -> Result<(), String> {
    run_blocking(move || scrollback::write_snapshots(&content_dir()?, &snapshots)).await
}

/// Serializes the live models and keeps only the content that showed something.
fn capture_collapsed_snapshots(targets: Vec<(String, Arc<Terminal>)>) -> Vec<ScrollbackSnapshot> {
    targets
        .into_iter()
        .filter_map(|(tab_id, model)| {
            let content = model.scrollback_snapshot_ansi();
            (!content.trim().is_empty()).then_some(ScrollbackSnapshot { tab_id, content })
        })
        .collect()
}

/// Writes captured snapshots, leaving the folder untouched when none were kept.
fn write_collapsed_snapshots(dir: &Path, snapshots: &[ScrollbackSnapshot]) -> Result<(), String> {
    if snapshots.is_empty() {
        return Ok(());
    }
    scrollback::write_snapshots(dir, snapshots)
}

/// Serializes the live models on a blocking worker and writes their non-empty
/// content under each content key.
pub async fn capture_collapsed_content_service(
    targets: Vec<(String, Arc<Terminal>)>,
) -> Result<(), String> {
    run_blocking(move || {
        let snapshots = capture_collapsed_snapshots(targets);
        write_collapsed_snapshots(&content_dir()?, &snapshots)
    })
    .await
}

/// The content kept under `keys`, for tabs opened again; it is deleted as it is read.
pub async fn take_collapsed_content_service(
    keys: Vec<String>,
) -> Result<Vec<SavedScrollback>, String> {
    run_blocking(move || scrollback::take_snapshots(&content_dir()?, &keys)).await
}

/// The content kept under `keys`, for tabs opened again; the files stay so a
/// pinned set can replay them again.
pub async fn read_collapsed_content_service(
    keys: Vec<String>,
) -> Result<Vec<SavedScrollback>, String> {
    run_blocking(move || scrollback::read_snapshots_by_keys(&content_dir()?, &keys)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use serde_json::json;

    #[test]
    fn sets_round_trip_without_secrets() {
        let database = Database::open_in_memory().unwrap();
        database
            .write(|connection| {
                assert_eq!(read(connection)?, json!([]));
                let sets = json!([{
                    "id": "s",
                    "collapsedAt": 3,
                    "groups": [{
                        "id": "g",
                        "shape": { "type": "pane" },
                        "activeIndex": 0,
                        "tabs": [{
                            "type": "ssh",
                            "connection": {
                                "host": "h",
                                "password": "secret",
                                "jumpHosts": [{ "host": "j", "privateKeyPassphrase": "p" }]
                            }
                        }]
                    }]
                }]);
                write(connection, sets)?;
                let saved = read(connection)?;
                let tab = &saved[0]["groups"][0]["tabs"][0];
                assert_eq!(tab["connection"]["host"], "h");
                assert!(tab["connection"].get("password").is_none());
                assert!(
                    tab["connection"]["jumpHosts"][0]
                        .get("privateKeyPassphrase")
                        .is_none()
                );
                assert_eq!(saved[0]["collapsedAt"], 3);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn content_keys_are_read_from_every_group() {
        let sets = json!([
            { "groups": [{ "contentKeys": ["a", null] }, { "contentKeys": ["b"] }] },
            { "groups": [{ "tabs": [] }] },
        ]);
        let keys = content_keys(&sets);
        assert_eq!(keys.len(), 2);
        assert!(keys.contains("a") && keys.contains("b"));
    }

    #[test]
    fn typed_sets_read_and_write_the_stored_shape() {
        let saved = json!([{
            "id": "s",
            "collapsedAt": 3,
            "groups": [{
                "id": "g",
                "tabs": [{ "type": "terminal", "title": "a" }],
                "contentKeys": [null],
                "shape": { "type": "pane" },
                "activeIndex": 0,
            }],
        }]);
        let sets = read_collapsed_tabs(&saved);
        assert_eq!(sets.len(), 1);
        assert_eq!(write_collapsed_tabs(&sets), saved);
        assert_eq!(read_collapsed_tabs(&json!("not a list")), Vec::new());
    }

    #[test]
    fn captured_content_skips_empty_and_alt_screen_terminals_and_writes_the_rest() {
        use tterm_terminal::grid::{CellSize, GridSize};
        use tterm_terminal::terminal::{Config, Terminal};

        let model = |columns, lines| {
            Terminal::new(
                Config::default(),
                GridSize::new(columns, lines),
                CellSize::new(8, 16),
            )
        };
        let written = model(20, 4);
        written.write(b"kept-marker\r\n");
        let empty = model(20, 4);
        let alternate = model(20, 4);
        alternate.write(b"primary\r\n\x1b[?1049h\x1b[H\x1b[2Jalternate");

        let snapshots = capture_collapsed_snapshots(vec![
            ("kept".to_string(), Arc::new(written)),
            ("empty".to_string(), Arc::new(empty)),
            ("alternate".to_string(), Arc::new(alternate)),
        ]);
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].tab_id, "kept");
        assert!(snapshots[0].content.contains("kept-marker"));

        let dir =
            std::env::temp_dir().join(format!("tterm-collapsed-capture-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        write_collapsed_snapshots(&dir, &snapshots).unwrap();
        let keys = vec![
            "kept".to_string(),
            "empty".to_string(),
            "alternate".to_string(),
        ];
        let taken = scrollback::take_snapshots(&dir, &keys).unwrap();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].tab_id, "kept");
        assert!(taken[0].content.contains("kept-marker"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_no_sets_clears_them() {
        let database = Database::open_in_memory().unwrap();
        database
            .write(|connection| {
                write(connection, json!([{ "id": "s", "groups": [] }]))?;
                write(connection, json!([]))?;
                assert!(!meta::contains(connection, COLLAPSED_TABS_KEY)?);
                write(connection, json!("not a list"))?;
                assert_eq!(read(connection)?, json!([]));
                Ok(())
            })
            .unwrap();
    }
}
