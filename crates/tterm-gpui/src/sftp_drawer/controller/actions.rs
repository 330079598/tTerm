//! The drawer's create, rename, delete and permission requests.
//!
//! Each method returns as soon as its request is on its way. The answer is
//! applied on the runtime that runs it: a failure goes back into the dialog
//! that asked for it, and a success closes the dialog and lists the directory
//! again. Deletions are the exception: the service reports their progress and
//! completion as events, which [`SftpDrawerController::handle_sftp_event`]
//! routes back to the drawer.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::api::delete::{
    DeleteBatchStartResult, DeleteOptions, DeletePreviewResult,
};
use tterm_core::sftp::view::paths::{join_remote_path, parent_remote_path};

use super::super::dialog_state::{SftpConflictDirection, SftpDialogState};
use super::super::loader::{SftpDirectoryLoader, SftpListRequest};
use super::super::operations::{
    SftpCreateDirectoryRequest, SftpDeleteBatch, SftpDeleteBatchRequest, SftpDeletePreviewRequest,
    SftpRenameRequest, SftpSetPermissionsRequest, delete_entry_requests,
};
use super::{SftpDrawerController, SftpWake, Shared, apply_outcome, begin_refresh};

impl SftpDrawerController {
    /// Creates `name` inside the directory the tab's drawer shows.
    ///
    /// An empty name is refused before anything is sent, and the folder name
    /// is trimmed so a stray space does not become part of the path. Returns
    /// whether a request was started.
    pub fn create_directory(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        name: &str,
    ) -> bool {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(current_path) = self.with_state(tab_id, |state| state.current_path.clone()) else {
            return false;
        };
        let _ = self.with_state_mut(tab_id, |state| {
            state.dialog.set_busy(true);
            state.dialog.set_error(None);
        });
        let request = SftpCreateDirectoryRequest {
            tab_id: tab_id.to_owned(),
            connection: connection.clone(),
            path: join_remote_path(&current_path, trimmed),
        };
        let operation = self.operations_snapshot().create_directory;
        self.spawn_dialog_operation(
            tab_id,
            connection,
            async move { (operation)(request).await },
        );
        true
    }

    /// Renames `entry` to `new_name` within the folder that holds it.
    ///
    /// An empty name, or the name the entry already has, closes the dialog
    /// without sending anything. The new path is built from the entry's own
    /// parent, so a row that sits outside the directory on screen still moves
    /// within its own folder. Returns whether a request was started.
    pub fn rename_entry(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entry: SftpDirectoryEntry,
        new_name: &str,
    ) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() || trimmed == entry.name {
            self.close_dialog(tab_id);
            return false;
        }
        let _ = self.with_state_mut(tab_id, |state| {
            state.dialog.set_busy(true);
            state.dialog.set_error(None);
        });
        let request = SftpRenameRequest {
            tab_id: tab_id.to_owned(),
            connection: connection.clone(),
            old_path: entry.path.clone(),
            new_path: join_remote_path(&parent_remote_path(&entry.path), trimmed),
        };
        let operation = self.operations_snapshot().rename;
        self.spawn_dialog_operation(
            tab_id,
            connection,
            async move { (operation)(request).await },
        );
        true
    }

    /// Counts what deleting `entries` would remove and opens the confirmation.
    ///
    /// Below the command-delete threshold the confirmation keeps its plain
    /// Delete button and starts nothing until the user confirms. Above it the
    /// confirmation becomes a [`SftpDialogState::CommandDelete`] holding the
    /// pre-scan's totals and command, so the user can switch methods.
    /// Returns whether the pre-scan was started.
    pub fn preview_and_delete(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entries: Vec<SftpDirectoryEntry>,
    ) -> bool {
        if entries.is_empty() {
            return false;
        }
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::delete(entries.clone());
                state.context_menu = None;
            })
            .is_some();
        if !opened {
            return false;
        }
        let preview = self.operations_snapshot().preview_delete;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let request = SftpDeletePreviewRequest {
            tab_id: tab_id.to_owned(),
            connection: connection.clone(),
            entries: delete_entry_requests(&entries),
        };
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            match (preview)(request).await {
                Ok(result) if result.should_prompt_for_command => {
                    show_command_delete(&shared, &tab, &entries, &result);
                    (wake)();
                }
                Ok(_) => {
                    finish_preview_confirmed(&shared, &tab);
                    (wake)();
                }
                Err(error) => {
                    finish_preview(&shared, &tab, error);
                    (wake)();
                }
            }
        });
        true
    }

    /// Starts a deletion batch with `options`, as a confirmed dialog does.
    ///
    /// The rows disappear at once and the batch's events report the rest.
    /// Returns whether the batch was started; a batch already running on the
    /// tab refuses a second one.
    pub fn start_delete_batch(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entries: Vec<SftpDirectoryEntry>,
        options: DeleteOptions,
    ) -> bool {
        if entries.is_empty() {
            return false;
        }
        let delete = self.operations_snapshot().delete_entries;
        start_delete_request(
            &self.runtime,
            &self.shared,
            &self.wake,
            &delete,
            DeleteBatchDispatch {
                tab_id: tab_id.to_owned(),
                connection,
                entries,
                use_command_delete: options.use_command_delete,
                command: options.command,
            },
        )
    }

    /// Sets `mode` on every entry, in one request.
    ///
    /// Returns whether a request was started.
    pub fn apply_permissions(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entries: Vec<SftpDirectoryEntry>,
        mode: u32,
    ) -> bool {
        if entries.is_empty() {
            return false;
        }
        let started = self
            .with_state_mut(tab_id, |state| {
                state.dialog.set_busy(true);
                state.dialog.set_error(None);
            })
            .is_some();
        if !started {
            return false;
        }
        let request = SftpSetPermissionsRequest {
            tab_id: tab_id.to_owned(),
            connection: connection.clone(),
            paths: entries.iter().map(|entry| entry.path.clone()).collect(),
            mode,
        };
        let operation = self.operations_snapshot().set_permissions;
        self.spawn_dialog_operation(
            tab_id,
            connection,
            async move { (operation)(request).await },
        );
        true
    }

    /// Routes one SFTP event to the drawer of the tab it names.
    ///
    /// Only deletion events concern the drawer. Returns whether the drawer
    /// should list its directory again, which a finished batch asks for so
    /// the rows it could not delete come back.
    pub fn handle_sftp_event(&self, event: &SftpEvent) -> bool {
        let tab_id = match event {
            SftpEvent::DeleteBatchStart { tab_id, .. }
            | SftpEvent::DeleteProgress { tab_id, .. }
            | SftpEvent::DeleteBatchComplete { tab_id, .. } => tab_id,
            _ => return false,
        };
        let finished = matches!(event, SftpEvent::DeleteBatchComplete { .. });
        let applied = self
            .with_state_mut(tab_id, |state| state.apply_delete_event(event))
            .unwrap_or(false);
        if applied {
            (self.wake)();
        }
        applied && finished
    }

    /// Opens the conflict prompt for `report` with the last policy chosen.
    pub fn open_conflict(
        &self,
        tab_id: &str,
        direction: SftpConflictDirection,
        report: ConflictReport,
    ) -> bool {
        self.with_state_mut(tab_id, |state| state.open_conflict(direction, report))
            .is_some()
    }

    /// Remembers `chosen` as the next prompt's default and closes the prompt.
    ///
    /// `None` is a cancelled transfer, which keeps the previous policy.
    /// Returns the answer the waiting transfer acts on.
    pub fn resolve_conflict(
        &self,
        tab_id: &str,
        chosen: Option<ConflictPolicy>,
    ) -> Option<ConflictPolicy> {
        self.with_state_mut(tab_id, |state| {
            if let Some(policy) = chosen {
                state.last_conflict_policy = policy;
            }
            state.dialog = SftpDialogState::None;
            chosen
        })
        .flatten()
    }

    /// Runs one create, rename or chmod request off the UI thread.
    fn spawn_dialog_operation<F>(&self, tab_id: &str, connection: PtyConnectionOptions, request: F)
    where
        F: Future<Output = Result<(), String>> + Send + 'static,
    {
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let loader = self.loader_snapshot();
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let refresh = finish_dialog_operation(&shared, &tab, request.await);
            if let Some((generation, path)) = refresh {
                refresh_listing(&loader, &shared, &tab, connection, generation, path).await;
            }
            (wake)();
        });
    }
}

/// One deletion batch that is ready to run.
struct DeleteBatchDispatch {
    /// The tab whose drawer asked for the deletion.
    tab_id: String,
    /// The connection options the tab was opened with.
    connection: PtyConnectionOptions,
    /// The rows to remove.
    entries: Vec<SftpDirectoryEntry>,
    /// Whether the batch runs the remote command instead of SFTP deletes.
    use_command_delete: bool,
    /// The command to run when `use_command_delete` is set.
    command: Option<String>,
}

/// Marks the batch as running and sends it.
///
/// Returns whether the batch was started; a tab that is already deleting
/// refuses a second batch.
fn start_delete_request(
    runtime: &Handle,
    shared: &Arc<Mutex<Shared>>,
    wake: &SftpWake,
    delete: &SftpDeleteBatch,
    dispatch: DeleteBatchDispatch,
) -> bool {
    let tab_id = dispatch.tab_id.clone();
    if !begin_delete_batch(shared, &tab_id) {
        return false;
    }
    let request = SftpDeleteBatchRequest {
        tab_id: tab_id.clone(),
        connection: dispatch.connection,
        entries: delete_entry_requests(&dispatch.entries),
        options: DeleteOptions {
            command: dispatch.command,
            use_command_delete: dispatch.use_command_delete,
        },
    };
    let delete = Arc::clone(delete);
    let shared = Arc::clone(shared);
    let wake = Arc::clone(wake);
    runtime.spawn(async move {
        let outcome = (delete)(request).await;
        finish_delete_start(&shared, &tab_id, &dispatch.entries, outcome);
        (wake)();
    });
    true
}

/// Applies an answer to a create, rename or chmod request.
///
/// Returns the load to run afterwards: a success lists the directory again,
/// while a failure stays in the dialog with the server's message.
fn finish_dialog_operation(
    shared: &Mutex<Shared>,
    tab_id: &str,
    outcome: Result<(), String>,
) -> Option<(u64, String)> {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let state = shared.tabs.get_mut(tab_id)?;
    match outcome {
        Ok(()) => {
            state.dialog = SftpDialogState::None;
            state.context_menu = None;
        }
        Err(error) => {
            state.dialog.set_busy(false);
            state.dialog.set_error(Some(error));
            return None;
        }
    }
    begin_refresh(&mut shared, tab_id)
}

/// Lists the tab's directory again and hands the answer to its drawer.
async fn refresh_listing(
    loader: &SftpDirectoryLoader,
    shared: &Mutex<Shared>,
    tab_id: &str,
    connection: PtyConnectionOptions,
    generation: u64,
    path: String,
) {
    let request = SftpListRequest {
        tab_id: tab_id.to_owned(),
        connection,
        path: Some(path),
    };
    let outcome = (loader)(request).await;
    apply_outcome(shared, tab_id, generation, outcome);
}

/// Turns the delete confirmation into the command-delete one.
fn show_command_delete(
    shared: &Mutex<Shared>,
    tab_id: &str,
    entries: &[SftpDirectoryEntry],
    preview: &DeletePreviewResult,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    // A prompt the user already cancelled keeps the late answer out.
    if !matches!(state.dialog, SftpDialogState::Delete { .. }) {
        return;
    }
    state.dialog = SftpDialogState::command_delete(entries.to_vec(), preview);
}

/// Reports a finished pre-scan that asks for no command deletion.
///
/// The confirmation stays open with a live Delete button, so the batch starts
/// only once the user confirms it rather than as a side effect of the scan.
fn finish_preview_confirmed(shared: &Mutex<Shared>, tab_id: &str) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    if !matches!(state.dialog, SftpDialogState::Delete { .. }) {
        return;
    }
    state.dialog.set_previewing(false);
}

/// Reports a failed pre-scan in the confirmation that asked for it.
fn finish_preview(shared: &Mutex<Shared>, tab_id: &str, error: String) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    if !matches!(state.dialog, SftpDialogState::Delete { .. }) {
        return;
    }
    state.dialog.set_previewing(false);
    state.dialog.set_error(Some(error));
}

/// Marks a deletion batch as running and closes the dialogs that offered it.
fn begin_delete_batch(shared: &Mutex<Shared>, tab_id: &str) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    if state.is_deleting {
        return false;
    }
    state.is_deleting = true;
    state.error = None;
    state.dialog = SftpDialogState::None;
    state.context_menu = None;
    true
}

/// Applies the answer to a started deletion batch.
///
/// The batch's own events report progress and completion; this call only
/// sees whether it started at all, and drops the deleted rows so the table
/// never shows an entry the user just removed.
fn finish_delete_start(
    shared: &Mutex<Shared>,
    tab_id: &str,
    entries: &[SftpDirectoryEntry],
    outcome: Result<DeleteBatchStartResult, String>,
) {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return;
    };
    match outcome {
        Ok(started) => {
            state.active_delete_batch_id = Some(started.batch_id);
            state.delete_progress = None;
            let deleted: Vec<String> = entries.iter().map(|entry| entry.path.clone()).collect();
            state.optimistically_remove_deleted(&deleted);
        }
        Err(error) => {
            state.is_deleting = false;
            state.active_delete_batch_id = None;
            state.error = Some(error);
        }
    }
}
