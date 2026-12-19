//! The built-in remote file editor, from `src/components/RemoteFileEditor.tsx`.
//!
//! The editor loads a remote text file, keeps the version it came from and
//! saves over that version, which is how the server notices that someone else
//! changed the file first. A close asks before unsaved changes are dropped.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::edit::{SftpEditableFile, SftpSaveEditedFileResult};
use tterm_core::sftp::view::paths::parent_remote_path;

use super::super::dialog_state::SftpDialogState;
use super::super::edit_state::{LoadedRemoteFile, RemoteFileEditState, SavedFileVersion};
use super::super::loader::SftpDirectoryLoader;
use super::super::operations::extra::{SftpOpenFileForEditRequest, SftpSaveEditedFileRequest};
use super::super::state::SftpStatusNotice;
use super::actions::refresh_listing;
use super::{SftpDrawerController, Shared, begin_refresh};

/// Reads a remote file for an editor tab that keeps its own state.
pub type RemoteFileEditorLoad = Arc<
    dyn Fn(
            SftpOpenFileForEditRequest,
        ) -> Pin<Box<dyn Future<Output = Result<LoadedRemoteFile, String>> + Send>>
        + Send
        + Sync,
>;

/// Writes an editor tab's text over its remote file.
pub type RemoteFileEditorSave = Arc<
    dyn Fn(
            SftpSaveEditedFileRequest,
        ) -> Pin<Box<dyn Future<Output = Result<SavedFileVersion, String>> + Send>>
        + Send
        + Sync,
>;

/// The two requests one editor tab runs, and the runtime they run on.
///
/// An editor tab keeps the file's text itself, so the drawer hands it these
/// operations instead of owning a dialog for it.
#[derive(Clone)]
pub struct RemoteFileEditorOperations {
    /// Reads the file the tab shows.
    pub load: RemoteFileEditorLoad,
    /// Writes the tab's text back.
    pub save: RemoteFileEditorSave,
    /// The runtime both requests run on.
    pub runtime: Handle,
}

impl SftpDrawerController {
    /// The load and save a remote file editor tab runs, with the runtime they
    /// run on.
    ///
    /// The answer is read into the editor's own fields here, so a tab never
    /// sees the backend's types and a test can inject the text it shows.
    pub fn editor_operations(&self) -> RemoteFileEditorOperations {
        if let Some((load, save)) = self
            .editor_operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return RemoteFileEditorOperations {
                load,
                save,
                runtime: self.runtime.clone(),
            };
        }
        let extra = self.operations_snapshot().extra;
        let open = extra.open_file_for_edit;
        let write = extra.save_edited_file;
        RemoteFileEditorOperations {
            load: Arc::new(move |request| {
                let open = Arc::clone(&open);
                Box::pin(async move { (open)(request).await.and_then(|file| loaded_file(&file)) })
            }),
            save: Arc::new(move |request| {
                let write = Arc::clone(&write);
                Box::pin(async move {
                    (write)(request)
                        .await
                        .and_then(|result| saved_version(&result))
                })
            }),
            runtime: self.runtime.clone(),
        }
    }

    /// Replaces the requests editor tabs run, for window tests that answer
    /// them from memory.
    #[cfg(test)]
    pub fn set_editor_operations(&self, load: RemoteFileEditorLoad, save: RemoteFileEditorSave) {
        *self
            .editor_operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some((load, save));
    }

    /// Opens `entry` in the built-in editor, which reads it as the drawer's
    /// current identity.
    ///
    /// Returns whether the editor is open; its text arrives afterwards.
    pub fn open_remote_file_edit(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entry: SftpDirectoryEntry,
    ) -> bool {
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::remote_file_edit(RemoteFileEditState::loading(
                    entry.path.clone(),
                    entry.name.clone(),
                    state.sudo_mode,
                ));
                state.context_menu = None;
                true
            })
            .unwrap_or(false);
        if !opened {
            return false;
        }
        let path = entry.path;
        let connection = self.connection_for(tab_id, &connection);
        let open = self.operations_snapshot().extra.open_file_for_edit;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpOpenFileForEditRequest {
                tab_id: tab.clone(),
                connection,
                path: path.clone(),
            };
            let outcome = (open)(request).await.and_then(|file| loaded_file(&file));
            let applied = apply_loaded_file(&shared, &tab, &path, outcome);
            if applied {
                (wake)();
            }
        });
        (self.wake)();
        true
    }

    /// Reads the open file again, keeping whatever the editor shows until the
    /// answer arrives.
    ///
    /// Returns whether a request was started.
    pub fn reload_remote_file_edit(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some(path) = self
            .with_state_mut(tab_id, |state| match &mut state.dialog {
                SftpDialogState::RemoteFileEdit(edit) => {
                    edit.loading = true;
                    edit.error = None;
                    Some(edit.path.clone())
                }
                _ => None,
            })
            .flatten()
        else {
            return false;
        };
        let connection = self.connection_for(tab_id, &connection);
        let open = self.operations_snapshot().extra.open_file_for_edit;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpOpenFileForEditRequest {
                tab_id: tab.clone(),
                connection,
                path: path.clone(),
            };
            let outcome = (open)(request).await.and_then(|file| loaded_file(&file));
            let applied = apply_loaded_file(&shared, &tab, &path, outcome);
            if applied {
                (wake)();
            }
        });
        (self.wake)();
        true
    }

    /// Writes the open editor's text over its remote file.
    ///
    /// A success reports the file and lists its folder again, since the
    /// file's size and time changed. A failure keeps the changes unsaved so
    /// the next save sends them again. Returns whether a request was started.
    pub fn save_remote_file_edit(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((path, content, baseline, file_name)) = self
            .with_state_mut(tab_id, |state| {
                let SftpDialogState::RemoteFileEdit(edit) = &mut state.dialog else {
                    return None;
                };
                let baseline = edit.begin_save()?;
                Some((
                    edit.path.clone(),
                    edit.content.clone(),
                    baseline,
                    edit.file_name.clone(),
                ))
            })
            .flatten()
        else {
            return false;
        };
        let connection = self.connection_for(tab_id, &connection);
        let save = self.operations_snapshot().extra.save_edited_file;
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpSaveEditedFileRequest {
                tab_id: tab.clone(),
                connection: connection.clone(),
                path: path.clone(),
                content,
                baseline,
            };
            let outcome = (save)(request)
                .await
                .and_then(|result| saved_version(&result));
            let refresh = apply_save_outcome(&shared, &tab, &path, outcome, &file_name);
            if refresh {
                refresh_current_directory(&loader, &shared, &tab, connection).await;
            }
            (wake)();
        });
        (self.wake)();
        true
    }

    /// Lists the tab's directory again after an editor tab saved one of its
    /// files, so the row's size and time follow the write.
    ///
    /// Nothing is listed when the drawer moved away in the meantime: the save
    /// belongs to the folder the file was in, not to wherever the drawer now
    /// looks.
    pub fn refresh_directory_for_saved_file(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        saved_path: &str,
    ) {
        let target_dir = parent_remote_path(saved_path);
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let connection = self.connection_for(tab_id, &connection);
        let request = {
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            let showing = shared
                .tabs
                .get(&tab)
                .is_some_and(|state| state.open && state.current_path == target_dir);
            if !showing {
                return;
            }
            begin_refresh(&mut shared, &tab)
        };
        let Some((generation, path)) = request else {
            return;
        };
        self.runtime.spawn(async move {
            refresh_listing(&loader, &shared, &tab, connection, generation, path).await;
            (wake)();
        });
        (self.wake)();
    }

    /// Schedules a debounced directory refresh (150 ms) for `target_dir` so
    /// rapid back-to-back events in the same folder (such as cancelling a
    /// batch or finishing multiple uploads) coalesce into a single listing.
    ///
    /// Nothing is listed if the drawer is closed or has navigated away from
    /// `target_dir` by the time the debounce window fires.
    pub fn schedule_directory_refresh(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        target_dir: &str,
    ) {
        let dir = normalize_remote_dir(target_dir);
        let key = (tab_id.to_owned(), dir.clone());
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let connection = self.connection_for(tab_id, &connection);
        let token = {
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            let showing = shared
                .tabs
                .get(&tab)
                .is_some_and(|state| state.open && same_remote_dir(&state.current_path, &dir));
            if !showing {
                return;
            }
            shared.next_refresh_token = shared.next_refresh_token.wrapping_add(1);
            let token = shared.next_refresh_token;
            shared.pending_dir_refreshes.insert(key.clone(), token);
            token
        };
        self.runtime.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            let request = {
                let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                if shared.pending_dir_refreshes.get(&key).copied() != Some(token) {
                    return;
                }
                shared.pending_dir_refreshes.remove(&key);
                let showing = shared
                    .tabs
                    .get(&tab)
                    .is_some_and(|state| state.open && same_remote_dir(&state.current_path, &dir));
                if !showing {
                    return;
                }
                begin_refresh(&mut shared, &tab)
            };
            let Some((generation, path)) = request else {
                return;
            };
            refresh_listing(&loader, &shared, &tab, connection, generation, path).await;
            (wake)();
        });
    }

    /// Schedules a debounced directory refresh for the parent folder of
    /// `remote_path`.
    pub fn schedule_directory_refresh_for_path(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        remote_path: &str,
    ) {
        let target_dir = parent_remote_path(remote_path);
        self.schedule_directory_refresh(tab_id, connection, &target_dir);
    }

    /// Triggers one debounced directory refresh when an upload starts writing
    /// its `.tterm.part` file, if the drawer is showing hidden files in that
    /// directory.
    pub fn refresh_on_upload_started(
        &self,
        tab_id: &str,
        connection: impl FnOnce() -> Option<PtyConnectionOptions>,
        transfer_id: &str,
        remote_path: &str,
    ) {
        let target_dir = parent_remote_path(remote_path);
        let should_refresh = {
            let mut shared = self.shared();
            if !shared
                .upload_started_refreshed
                .insert(transfer_id.to_owned())
            {
                return;
            }
            shared.tabs.get(tab_id).is_some_and(|state| {
                state.open
                    && state.preferences.show_hidden
                    && same_remote_dir(&state.current_path, &target_dir)
            })
        };
        if should_refresh {
            let Some(connection) = connection() else {
                return;
            };
            self.schedule_directory_refresh(tab_id, connection, &target_dir);
        }
    }

    /// Clears the start-refresh guard when an upload finishes, pauses, or is
    /// cancelled so a subsequent resume or retry refreshes again.
    pub fn clear_upload_started_refresh(&self, transfer_id: &str) {
        self.shared().upload_started_refreshed.remove(transfer_id);
    }

    /// Asks to close the editor: `true` when it may close, `false` when
    /// unsaved changes raised the question [`Self::cancel_close_remote_file_edit`]
    /// drops.
    pub fn request_close_remote_file_edit(&self, tab_id: &str) -> bool {
        let may_close = self
            .with_state_mut(tab_id, |state| {
                let SftpDialogState::RemoteFileEdit(edit) = &mut state.dialog else {
                    return true;
                };
                if !edit.request_close() {
                    return false;
                }
                state.dialog = SftpDialogState::None;
                true
            })
            .unwrap_or(true);
        if may_close {
            (self.wake)();
        }
        may_close
    }

    /// Closes the editor and drops the changes it held.
    ///
    /// Returns whether an editor was open.
    pub fn force_close_remote_file_edit(&self, tab_id: &str) -> bool {
        let closed = self
            .with_state_mut(tab_id, |state| {
                if !matches!(state.dialog, SftpDialogState::RemoteFileEdit(_)) {
                    return false;
                }
                state.dialog = SftpDialogState::None;
                true
            })
            .unwrap_or(false);
        if closed {
            (self.wake)();
        }
        closed
    }

    /// Drops the question a close raised, so the editor and its changes stay.
    ///
    /// Returns whether an editor was waiting for the answer.
    pub fn cancel_close_remote_file_edit(&self, tab_id: &str) -> bool {
        let cancelled = self
            .with_state_mut(tab_id, |state| match &mut state.dialog {
                SftpDialogState::RemoteFileEdit(edit) => {
                    edit.cancel_close();
                    true
                }
                _ => false,
            })
            .unwrap_or(false);
        if cancelled {
            (self.wake)();
        }
        cancelled
    }
}

/// Reads the file the backend sent through the JSON it serializes to, which
/// is how the editor keeps its own fields.
fn loaded_file(file: &SftpEditableFile) -> Result<LoadedRemoteFile, String> {
    serde_json::to_value(file)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| {
            "The remote file could not be read: the answer was not one this editor understands."
                .to_owned()
        })
}

/// Reads the version a save wrote through the JSON the backend serializes it
/// to.
fn saved_version(result: &SftpSaveEditedFileResult) -> Result<SavedFileVersion, String> {
    serde_json::to_value(result)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| {
            "The save could not be confirmed: the answer was not one this editor understands."
                .to_owned()
        })
}

/// Applies the file the editor asked for to the drawer that asked for it.
///
/// A failure keeps whatever the editor shows, so a reload that fails does not
/// throw the user's text away. Returns whether a drawer took the answer.
pub(super) fn apply_loaded_file(
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    path: &str,
    outcome: Result<LoadedRemoteFile, String>,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    let SftpDialogState::RemoteFileEdit(edit) = &mut state.dialog else {
        return false;
    };
    // An editor the user already closed keeps a late answer out.
    if edit.path != path {
        return false;
    }
    match outcome {
        Ok(file) => edit.apply_loaded_file(file),
        Err(error) => edit.apply_load_error(error),
    }
    true
}

/// Applies a finished save to the drawer that asked for it.
///
/// Returns whether the file's folder is the one on screen, and so should be
/// listed again.
pub(super) fn apply_save_outcome(
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    path: &str,
    outcome: Result<SavedFileVersion, String>,
    file_name: &str,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    let directory = state.current_path.clone();
    let mut failure = None;
    {
        let SftpDialogState::RemoteFileEdit(edit) = &mut state.dialog else {
            return false;
        };
        if edit.path != path {
            return false;
        }
        match outcome {
            Ok(version) => edit.apply_saved_version(version),
            Err(error) => {
                edit.apply_save_error(error.clone());
                failure = Some(error);
            }
        }
    }
    match failure {
        Some(error) => {
            state.error = Some(error.clone());
            state.push_status_notice(SftpStatusNotice::error(error));
            false
        }
        None => {
            state.error = None;
            state.push_status_notice(SftpStatusNotice::info(format!("Saved {file_name}.")));
            parent_remote_path(path) == directory
        }
    }
}

/// Lists the tab's directory again after a save changed one of its files.
async fn refresh_current_directory(
    loader: &SftpDirectoryLoader,
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    connection: PtyConnectionOptions,
) {
    let request = {
        let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
        begin_refresh(&mut shared, tab_id)
    };
    let Some((generation, path)) = request else {
        return;
    };
    refresh_listing(loader, shared, tab_id, connection, generation, path).await;
}

/// Normalizes a remote directory path by trimming trailing slashes while
/// preserving `"/"`.
fn normalize_remote_dir(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Whether two remote directory paths refer to the same folder regardless of
/// trailing slashes.
fn same_remote_dir(left: &str, right: &str) -> bool {
    normalize_remote_dir(left) == normalize_remote_dir(right)
}
