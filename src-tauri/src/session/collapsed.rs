//! The Tauri commands for the tabs put away from the tab bar; the sets and
//! their content live in [`tterm_core::session_restore::collapsed`].

use serde_json::Value;
use tterm_core::session_restore::scrollback::{SavedScrollback, ScrollbackSnapshot};

/// The tabs put away, the newest set first; an empty list when there are none.
#[tauri::command]
pub async fn load_collapsed_tabs() -> Result<Value, String> {
    tterm_core::session_restore::collapsed::load_collapsed_tabs_service().await
}

/// Replaces the tabs put away with `sets`, and deletes the terminal content
/// of the tabs no longer among them.
#[tauri::command]
pub async fn save_collapsed_tabs(sets: Value) -> Result<(), String> {
    tterm_core::session_restore::collapsed::save_collapsed_tabs_service(sets).await
}

/// Keeps what the terminals of tabs being put away showed, each under its key.
#[tauri::command]
pub async fn save_collapsed_content(snapshots: Vec<ScrollbackSnapshot>) -> Result<(), String> {
    tterm_core::session_restore::collapsed::save_collapsed_content_service(snapshots).await
}

/// The content kept under `keys`, for tabs opened again; it is deleted as it is read.
#[tauri::command]
pub async fn take_collapsed_content(keys: Vec<String>) -> Result<Vec<SavedScrollback>, String> {
    tterm_core::session_restore::collapsed::take_collapsed_content_service(keys).await
}
