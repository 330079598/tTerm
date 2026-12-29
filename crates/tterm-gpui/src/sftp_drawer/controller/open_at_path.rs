//! Opening a tab's drawer directly at a remote directory or file path.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::internal::paths::{normalize_remote_path, parent_remote_path};
use tterm_core::sftp::internal::types::SftpDirectoryListing;

use super::super::super::dialog_state::SftpDialogState;
use super::super::super::loader::SftpListRequest;
use super::super::super::state::SftpDrawerState;
use super::super::{SftpDrawerController, Shared};

impl SftpDrawerController {
    /// Opens `tab_id`'s drawer at a remote path.
    ///
    /// A directory path is listed directly. When the requested path is a file
    /// (or cannot be listed as a directory), its parent directory is opened
    /// and the file is selected once that listing arrives.
    pub fn open_at_path(&self, tab_id: &str, connection: PtyConnectionOptions, path: &str) -> bool {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return false;
        }
        let target = normalize_remote_path(trimmed);
        let (generation, connection) = {
            let mut shared = self.shared();
            let preferences = shared.preferences;
            let column_widths = shared.column_widths;
            let seed = shared.next_generation;
            let (generation, connection) = {
                let state = shared.tabs.entry(tab_id.to_owned()).or_insert_with(|| {
                    let mut state = SftpDrawerState::with_generation(preferences, seed);
                    state.column_widths = column_widths;
                    state
                });
                state.open = true;
                state.dialog = SftpDialogState::None;
                state.context_menu = None;
                state.select(None);
                let connection = state.effective_connection(&connection);
                let generation = state.begin_load_at(None, Some(target.clone()));
                (generation, connection)
            };
            shared.next_generation = generation;
            (generation, connection)
        };
        self.spawn_open_at(tab_id.to_owned(), connection, target, generation);
        true
    }

    fn spawn_open_at(
        &self,
        tab_id: String,
        connection: PtyConnectionOptions,
        target: String,
        generation: u64,
    ) {
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        self.runtime.spawn(async move {
            let request = SftpListRequest {
                tab_id: tab_id.clone(),
                connection: connection.clone(),
                path: Some(target.clone()),
            };
            let (outcome, reveal) = match (loader)(request).await {
                Ok(listing) => (Ok(listing), None),
                Err(error) => match parent_remote_path(&target) {
                    Some(parent) if parent != target => {
                        let request = SftpListRequest {
                            tab_id: tab_id.clone(),
                            connection,
                            path: Some(parent),
                        };
                        match (loader)(request).await {
                            Ok(listing) => (Ok(listing), Some(target.clone())),
                            Err(_) => (Err(error), None),
                        }
                    }
                    _ => (Err(error), None),
                },
            };
            if apply_open_outcome(&shared, &tab_id, generation, outcome, reveal) {
                (wake)();
            }
        });
    }
}

fn apply_open_outcome(
    shared: &Mutex<Shared>,
    tab_id: &str,
    generation: u64,
    outcome: Result<SftpDirectoryListing, String>,
    reveal: Option<String>,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    if state.load_generation != generation {
        return false;
    }
    if let Some(path) = reveal {
        state.reveal_on_next_listing(&path);
    }
    match outcome {
        Ok(listing) => state.apply_listing(generation, listing),
        Err(error) => state.apply_error(generation, error),
    }
}
