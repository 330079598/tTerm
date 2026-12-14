//! The files a drawer keeps open in other programs, from
//! `useSftpExternalEdits.tsx` and `useSftpOpenWith.ts`.
//!
//! The backend downloads a copy of every such file, watches it and reports
//! each state change. The drawer turns those reports into the list its menu
//! shows, asks before it uploads over a remote change or stops on unsaved
//! work, and asks before it downloads a very large file at all.

use std::sync::{Arc, Mutex, PoisonError};

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::external::{OpenIn, OpenWithChoices, UploadOutcome};
use tterm_core::sftp::view::paths::parent_remote_path;

use super::super::dialog_state::SftpDialogState;
use super::super::external_state::{
    OpenWithChoices as DrawerOpenWithChoices, large_file_confirm, remote_changed_confirm,
    stop_confirm,
};
use super::super::loader::SftpDirectoryLoader;
use super::super::operations::extra::{
    SftpExternalEditListRequest, SftpExternalEditOpenRequest, SftpExternalEditRevealRequest,
    SftpExternalEditStopRequest, SftpExternalEditUploadRequest, SftpExternalOpenWithChoicesRequest,
};
use super::super::state::SftpStatusNotice;
use super::actions::refresh_listing;
use super::{SftpDrawerController, Shared, begin_refresh};

/// Why the Open With list could not be read: the backend's answer did not
/// have the shape this window expects.
const UNREADABLE_OPEN_WITH: &str =
    "The programs that could open this file arrived in a shape this window cannot read.";

/// Why an upload could not ask about a remote change: the copy it belongs to
/// left the drawer's list while the request was on its way.
const UNKNOWN_EXTERNAL_EDIT: &str = "That file is no longer open in another program.";

impl SftpDrawerController {
    /// Opens `entry` in a program on this computer.
    ///
    /// A file large enough to cost minutes of transfer asks first unless
    /// `confirmed_large` says the user already agreed. The copy the backend
    /// returns joins the drawer's list of open files. Returns whether a
    /// request was started, or the question was raised.
    pub fn open_external(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        entry: SftpDirectoryEntry,
        open_in: OpenIn,
        confirmed_large: bool,
    ) -> bool {
        if !confirmed_large && let Some(kind) = large_file_confirm(&entry, open_in.clone()) {
            let opened = self
                .with_state_mut(tab_id, |state| {
                    state.dialog = SftpDialogState::external_confirm(kind);
                    state.context_menu = None;
                    true
                })
                .unwrap_or(false);
            if opened {
                (self.wake)();
            }
            return opened;
        }
        let connection = self.connection_for(tab_id, &connection);
        let open = self.operations_snapshot().extra.external_edit_open;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let request = SftpExternalEditOpenRequest {
            tab_id: tab.clone(),
            connection,
            path: entry.path,
            open_in,
            transfer_id: None,
        };
        self.runtime.spawn(async move {
            let changed = match (open)(request).await {
                Ok(Some(edit)) => upsert_external_edit(&shared, &tab, edit),
                Ok(None) => false,
                Err(error) => report_external_error(&shared, &tab, error),
            };
            if changed {
                (wake)();
            }
        });
        true
    }

    /// Opens the list of programs that could open `entry` and asks the system
    /// for them.
    ///
    /// Returns whether the list is open; its programs arrive afterwards.
    pub fn open_with_dialog(&self, tab_id: &str, entry: SftpDirectoryEntry) -> bool {
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::open_with(entry.clone());
                state.context_menu = None;
                true
            })
            .unwrap_or(false);
        if !opened {
            return false;
        }
        let choices = self.operations_snapshot().extra.external_open_with_choices;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let entry_path = entry.path;
        let request = SftpExternalOpenWithChoicesRequest {
            file_name: entry.name,
        };
        self.runtime.spawn(async move {
            let answer = (choices)(request).await;
            let applied = apply_open_with_choices(&shared, &tab, &entry_path, answer);
            if applied {
                (wake)();
            }
        });
        (self.wake)();
        true
    }

    /// Uploads the local copy `id` names over its remote file.
    ///
    /// A remote file someone changed since it was downloaded raises the
    /// question [`remote_changed_confirm`] asks instead of being replaced, and
    /// asking again with `overwrite` replaces it. Returns whether a request
    /// was started.
    pub fn upload_external_edit(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        id: String,
        overwrite: bool,
    ) -> bool {
        let known = self
            .with_state(tab_id, |state| state.external.find(&id).is_some())
            .unwrap_or(false);
        if !known {
            return false;
        }
        let connection = self.connection_for(tab_id, &connection);
        let upload = self.operations_snapshot().extra.external_edit_upload;
        let loader = self.loader_snapshot();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpExternalEditUploadRequest {
                tab_id: tab.clone(),
                connection: connection.clone(),
                id: id.clone(),
                overwrite,
            };
            let outcome = (upload)(request).await;
            let refresh = apply_upload_outcome(&shared, &tab, &id, outcome);
            if refresh {
                refresh_current_directory(&loader, &shared, &tab, connection).await;
            }
            (wake)();
        });
        true
    }

    /// Opens the local copy `id` names in its program again, after the user
    /// closed the program.
    ///
    /// Returns whether a request was started.
    pub fn reopen_external_edit(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        id: &str,
    ) -> bool {
        let Some(edit) = self
            .with_state(tab_id, |state| state.external.find(id).cloned())
            .flatten()
        else {
            return false;
        };
        let connection = self.connection_for(tab_id, &connection);
        let open = self.operations_snapshot().extra.external_edit_open;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let request = SftpExternalEditOpenRequest {
            tab_id: tab.clone(),
            connection,
            path: edit.remote_path,
            open_in: OpenIn::Default,
            transfer_id: None,
        };
        self.runtime.spawn(async move {
            let changed = match (open)(request).await {
                Ok(Some(edit)) => upsert_external_edit(&shared, &tab, edit),
                Ok(None) => false,
                Err(error) => report_external_error(&shared, &tab, error),
            };
            if changed {
                (wake)();
            }
        });
        true
    }

    /// Shows the local copy `id` names in the file manager.
    ///
    /// Returns whether a request was started.
    pub fn reveal_external_edit(&self, tab_id: &str, id: &str) -> bool {
        let known = self
            .with_state(tab_id, |state| state.external.find(id).is_some())
            .unwrap_or(false);
        if !known {
            return false;
        }
        let reveal = self.operations_snapshot().extra.external_edit_reveal;
        let reveal_id = id.to_owned();
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpExternalEditRevealRequest { id: reveal_id };
            if let Err(error) = (reveal)(request).await {
                report_external_error(&shared, &tab, error);
                (wake)();
            }
        });
        true
    }

    /// Stops watching the local copy `id` names, asking first when it holds
    /// changes the server does not have.
    ///
    /// Returns whether a request was started, or the question was raised.
    pub fn request_stop_external_edit(&self, tab_id: &str, id: &str) -> bool {
        let Some(edit) = self
            .with_state(tab_id, |state| state.external.find(id).cloned())
            .flatten()
        else {
            return false;
        };
        let Some(kind) = stop_confirm(&edit) else {
            return self.stop_external_edit(tab_id, id);
        };
        let opened = self
            .with_state_mut(tab_id, |state| {
                state.dialog = SftpDialogState::external_confirm(kind);
                true
            })
            .unwrap_or(false);
        if opened {
            (self.wake)();
        }
        opened
    }

    /// Stops watching the local copy `id` names and drops it from the list.
    ///
    /// Returns whether a request was started.
    pub fn stop_external_edit(&self, tab_id: &str, id: &str) -> bool {
        let known = self
            .with_state(tab_id, |state| state.external.find(id).is_some())
            .unwrap_or(false);
        if !known {
            return false;
        }
        let stop = self.operations_snapshot().extra.external_edit_stop;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        let stop_id = id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpExternalEditStopRequest {
                id: stop_id.clone(),
            };
            let changed = match (stop)(request).await {
                Ok(()) => remove_external_edit(&shared, &tab, &stop_id),
                Err(error) => report_external_error(&shared, &tab, error),
            };
            if changed {
                (wake)();
            }
        });
        true
    }

    /// Asks the backend for the tab's open copies and replaces the list.
    ///
    /// Returns whether a request was started.
    pub fn refresh_external_edits(&self, tab_id: &str) -> bool {
        let open = self.with_state(tab_id, |state| state.open).unwrap_or(false);
        if !open {
            return false;
        }
        let list = self.operations_snapshot().extra.external_edit_list;
        let shared = Arc::clone(&self.shared);
        let wake = Arc::clone(&self.wake);
        let tab = tab_id.to_owned();
        self.runtime.spawn(async move {
            let request = SftpExternalEditListRequest {
                tab_id: tab.clone(),
            };
            let edits = (list)(request).await;
            let changed = {
                let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
                match shared.tabs.get_mut(&tab) {
                    Some(state) => {
                        state.external.replace_all(edits);
                        true
                    }
                    None => false,
                }
            };
            if changed {
                (wake)();
            }
        });
        true
    }

    /// Opens or closes the files button's menu of open copies.
    pub fn toggle_external_edits_menu(&self, tab_id: &str) {
        let changed = self
            .with_state_mut(tab_id, |state| state.external.toggle_menu())
            .is_some();
        if changed {
            (self.wake)();
        }
    }

    /// Closes the files button's menu, keeping the list of copies.
    pub fn close_external_edits_menu(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.external.menu_open = false;
        }
    }

    /// Applies one open copy's new state, as the backend reports it.
    ///
    /// The event names the tab that owns the connection, so it lands in that
    /// tab's drawer even while another tab is on screen. Returns whether a
    /// drawer took it.
    pub(super) fn apply_external_edit_event(&self, edit: &ExternalEdit) -> bool {
        let applied = self
            .with_state_mut(&edit.tab_id, |state| {
                state.external.upsert(edit.clone());
                true
            })
            .unwrap_or(false);
        if applied {
            (self.wake)();
        }
        applied
    }
}

/// Replaces one copy in the drawer that owns it, or adds it.
fn upsert_external_edit(shared: &Arc<Mutex<Shared>>, tab_id: &str, edit: ExternalEdit) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    state.external.upsert(edit);
    true
}

/// Drops one copy from the drawer that owns it.
fn remove_external_edit(shared: &Arc<Mutex<Shared>>, tab_id: &str, id: &str) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    state.external.remove(id)
}

/// Shows a failed external-edit request in the drawer and in its notice.
fn report_external_error(shared: &Arc<Mutex<Shared>>, tab_id: &str, error: String) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    state.error = Some(error.clone());
    state.push_status_notice(SftpStatusNotice::error(error));
    true
}

/// Applies one upload's answer to the drawer that asked for it.
///
/// Returns whether the folder on screen holds the uploaded file, and so
/// should be listed again.
fn apply_upload_outcome(
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    id: &str,
    outcome: Result<UploadOutcome, String>,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    let directory = state.current_path.clone();
    match outcome {
        Ok(UploadOutcome::Uploaded { edit }) => {
            let in_directory = parent_remote_path(&edit.remote_path) == directory;
            state.error = None;
            state.push_status_notice(SftpStatusNotice::info(format!(
                "Saved {} to the server.",
                edit.file_name
            )));
            state.external.upsert(edit);
            in_directory
        }
        Ok(UploadOutcome::RemoteChanged) => {
            let edit = state.external.find(id).cloned();
            match edit {
                Some(edit) => {
                    state.dialog = SftpDialogState::external_confirm(remote_changed_confirm(&edit));
                    state.error = None;
                }
                None => {
                    state.error = Some(UNKNOWN_EXTERNAL_EDIT.to_owned());
                    state.push_status_notice(SftpStatusNotice::error(
                        UNKNOWN_EXTERNAL_EDIT.to_owned(),
                    ));
                }
            }
            false
        }
        Err(error) => {
            if let Some(edit) = state.external.edits.iter_mut().find(|edit| edit.id == id) {
                edit.status = EditStatus::Failed;
                edit.error = Some(error.clone());
            }
            state.error = Some(error.clone());
            state.push_status_notice(SftpStatusNotice::error(error));
            false
        }
    }
}

/// Applies the programs the system listed for an Open With dialog.
fn apply_open_with_choices(
    shared: &Arc<Mutex<Shared>>,
    tab_id: &str,
    entry_path: &str,
    answer: Result<OpenWithChoices, String>,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    let SftpDialogState::OpenWith(dialog) = &mut state.dialog else {
        return false;
    };
    // A list the user already closed keeps a late answer out.
    if dialog.entry.path != entry_path {
        return false;
    }
    match answer {
        Ok(choices) => match DrawerOpenWithChoices::from_core(&choices) {
            Some(choices) => dialog.apply_apps(choices.apps),
            None => dialog.apply_error(UNREADABLE_OPEN_WITH.to_owned()),
        },
        Err(error) => dialog.apply_error(error),
    }
    true
}

/// Lists the tab's directory again after an upload changed it.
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
