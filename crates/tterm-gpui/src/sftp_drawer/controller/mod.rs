//! Owns every tab's drawer state and drives the asynchronous directory loads
//! and entry operations.
//!
//! A view calls the synchronous methods from the UI thread. Each load
//! carries a generation: only the newest one may change the state, so a
//! response that arrives late never replaces a directory the user has since
//! opened. The requests that change the server's files run in `actions.rs`.

mod actions;
mod archive;
mod drag_out;
pub mod edit;
mod external;
mod search;
mod sudo;
pub mod transfer_retry;
pub mod transfers;

#[cfg(test)]
mod extra_tests;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::runtime::Handle;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::services::AppServices;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::sort::{
    DEFAULT_SFTP_VIEW_PREFERENCES, SftpSortColumn, SftpViewPreferences,
};

use self::edit::{RemoteFileEditorLoad, RemoteFileEditorSave};
use self::transfer_retry::TransferObserver;
use super::column_widths::SftpColumnWidths;
use super::dialog_state::{SftpContextMenuState, SftpDialogState};
use super::drag_out::DragOutActivity;
use super::loader::{SftpDirectoryLoader, SftpListRequest, live_sftp_loader, release_tab_sftp};
use super::operations::SftpOperations;
use super::panel::SftpDrawerView;
use super::state::{SftpDrawerState, SftpStatusNotice};
use super::transfers::PendingTransfer;
use crate::frontend_state;

/// Notifies the view that a request finished, so it repaints.
pub type SftpWake = Arc<dyn Fn() + Send + Sync>;

/// What every tab of the window shares.
struct Shared {
    /// The preferences a new drawer starts with.
    preferences: SftpViewPreferences,
    /// The column widths a new drawer starts with.
    column_widths: SftpColumnWidths,
    /// One drawer per tab, kept while the tab is open.
    tabs: HashMap<String, SftpDrawerState>,
    /// The newest generation handed to any tab.
    next_generation: u64,
    /// Monotonic token per `(tab_id, dir)` used to debounce rapid refreshes.
    next_refresh_token: u64,
    /// Pending debounced directory refresh tokens keyed by `(tab_id, dir)`.
    pending_dir_refreshes: HashMap<(String, String), u64>,
    /// Upload transfer ids that have already triggered their initial start refresh.
    upload_started_refreshed: HashSet<String>,
    /// Who hears about every transfer the drawer starts, once the window
    /// installs its transfer manager.
    observer: Option<TransferObserver>,
    /// The drag sessions in flight and the settle windows after them.
    drag_out: DragOutActivity,
}

/// The SFTP drawers of one window.
pub struct SftpDrawerController {
    /// The directory request every tab runs; window tests replace it with an
    /// in-memory answer so no server is involved.
    loader: Mutex<SftpDirectoryLoader>,
    /// The requests that change the server's files; tests replace them the
    /// same way.
    operations: Mutex<SftpOperations>,
    /// The two requests editor tabs run, when a window test answers them
    /// from memory instead of the operation set above.
    editor_operations: Mutex<Option<(RemoteFileEditorLoad, RemoteFileEditorSave)>>,
    runtime: Handle,
    /// The services whose pool a closed drawer releases; `None` when the
    /// loader is injected from memory.
    services: Option<Arc<AppServices>>,
    wake: SftpWake,
    shared: Arc<Mutex<Shared>>,
}

impl SftpDrawerController {
    /// Builds the controller for a running window.
    pub fn live(services: Arc<AppServices>, wake: SftpWake) -> Self {
        let loader = live_sftp_loader(Arc::clone(&services));
        let operations = SftpOperations::live(Arc::clone(&services));
        let runtime = services.shared.runtime.clone();
        Self::create(
            loader,
            operations,
            runtime,
            Some(services),
            wake,
            frontend_state::load_sftp_view(),
            frontend_state::load_sftp_column_widths(),
        )
    }

    /// Builds a controller whose directory requests use `loader`, as tests
    /// and previews do.
    ///
    /// Its entry operations fail with a plain message, since no server is
    /// configured; `set_operations` installs the ones a test needs.
    pub fn with_loader(loader: SftpDirectoryLoader, runtime: Handle, wake: SftpWake) -> Self {
        Self::create(
            loader,
            SftpOperations::unavailable(),
            runtime,
            None,
            wake,
            DEFAULT_SFTP_VIEW_PREFERENCES,
            SftpColumnWidths::default(),
        )
    }

    /// Builds a controller whose directory requests and entry operations are
    /// both injected, as tests do.
    pub fn with_loader_and_operations(
        loader: SftpDirectoryLoader,
        operations: SftpOperations,
        runtime: Handle,
        wake: SftpWake,
    ) -> Self {
        Self::create(
            loader,
            operations,
            runtime,
            None,
            wake,
            DEFAULT_SFTP_VIEW_PREFERENCES,
            SftpColumnWidths::default(),
        )
    }

    fn create(
        loader: SftpDirectoryLoader,
        operations: SftpOperations,
        runtime: Handle,
        services: Option<Arc<AppServices>>,
        wake: SftpWake,
        preferences: SftpViewPreferences,
        column_widths: SftpColumnWidths,
    ) -> Self {
        Self {
            loader: Mutex::new(loader),
            operations: Mutex::new(operations),
            editor_operations: Mutex::new(None),
            runtime,
            services,
            wake,
            shared: Arc::new(Mutex::new(Shared {
                preferences,
                column_widths,
                tabs: HashMap::new(),
                next_generation: 0,
                next_refresh_token: 0,
                pending_dir_refreshes: HashMap::new(),
                upload_started_refreshed: HashSet::new(),
                observer: None,
                drag_out: DragOutActivity::default(),
            })),
        }
    }

    /// Opens or closes a tab's drawer.
    ///
    /// Opening a drawer that has never loaded a directory starts the initial
    /// request. Closing keeps the directory and its history, so reopening the
    /// drawer shows them again without a round trip.
    /// Returns whether the drawer is open afterwards.
    pub fn toggle(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let (open, load) = {
            let mut shared = self.shared();
            let preferences = shared.preferences;
            let column_widths = shared.column_widths;
            let seed = shared.next_generation;
            let (open, load) = {
                let state = shared.tabs.entry(tab_id.to_owned()).or_insert_with(|| {
                    let mut state = SftpDrawerState::with_generation(preferences, seed);
                    state.column_widths = column_widths;
                    state
                });
                state.open = !state.open;
                let open = state.open;
                let load =
                    (open && state.history.index < 0).then(|| state.begin_load_at(None, None));
                (open, load)
            };
            if let Some(generation) = load {
                shared.next_generation = generation;
            }
            (open, load)
        };
        if let Some(generation) = load {
            let connection = self.connection_for(tab_id, &connection);
            self.spawn_load(tab_id.to_owned(), connection, None, generation);
        }
        open
    }

    /// Opens `path`, or the configured start directory when it is `None`.
    ///
    /// A drawer that is closed does not navigate.
    pub fn navigate(&self, tab_id: &str, connection: PtyConnectionOptions, path: Option<String>) {
        self.start_load(tab_id, connection, path, None);
    }

    /// Opens the directory before the current one.
    ///
    /// Returns whether a request was started.
    pub fn go_back(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((index, path)) = self
            .with_state(tab_id, SftpDrawerState::back_target)
            .flatten()
        else {
            return false;
        };
        self.start_load(tab_id, connection, Some(path), Some(index))
    }

    /// Opens the directory after the current one.
    ///
    /// Returns whether a request was started.
    pub fn go_forward(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some((index, path)) = self
            .with_state(tab_id, SftpDrawerState::forward_target)
            .flatten()
        else {
            return false;
        };
        self.start_load(tab_id, connection, Some(path), Some(index))
    }

    /// Opens the folder that holds the current one.
    ///
    /// Returns whether a request was started.
    pub fn go_up(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some(parent) = self
            .with_state(tab_id, |state| state.parent_path.clone())
            .flatten()
        else {
            return false;
        };
        self.start_load(tab_id, connection, Some(parent), None)
    }

    /// Fetches the current directory again.
    ///
    /// Returns whether a request was started.
    pub fn refresh(&self, tab_id: &str, connection: PtyConnectionOptions) -> bool {
        let Some(path) = self.with_state(tab_id, |state| {
            (state.history.index >= 0).then(|| state.current_path.clone())
        }) else {
            return false;
        };
        self.start_load(tab_id, connection, path, None)
    }

    /// Forgets a closed tab's drawer and releases its pooled SFTP channels.
    pub fn remove_tab(&self, tab_id: &str) {
        let removed = self.shared().tabs.remove(tab_id);
        let abandoned = removed
            .as_ref()
            .and_then(|state| match &state.pending_transfer {
                Some(PendingTransfer::Download {
                    local_parent_path,
                    refresh_drop_folder: true,
                    ..
                }) => Some(PathBuf::from(local_parent_path)),
                _ => None,
            });
        if let Some(directory) = abandoned {
            self.spawn_refresh_drop_folder(directory);
        }
        let Some(services) = self.services.clone() else {
            return;
        };
        if removed.is_some() {
            let tab_id = tab_id.to_owned();
            self.runtime.spawn(async move {
                release_tab_sftp(services, tab_id).await;
            });
        }
    }

    /// Whether the tab's drawer is in sight.
    pub fn is_open(&self, tab_id: &str) -> bool {
        self.with_state(tab_id, |state| state.open).unwrap_or(false)
    }

    /// Reads one tab's drawer without copying its listing.
    pub fn with_state<R>(
        &self,
        tab_id: &str,
        read: impl FnOnce(&SftpDrawerState) -> R,
    ) -> Option<R> {
        self.shared().tabs.get(tab_id).map(read)
    }

    /// Changes one tab's drawer and returns `update`'s answer.
    pub fn with_state_mut<R>(
        &self,
        tab_id: &str,
        update: impl FnOnce(&mut SftpDrawerState) -> R,
    ) -> Option<R> {
        let mut shared = self.shared();
        let state = shared.tabs.get_mut(tab_id)?;
        Some(update(state))
    }

    /// The preferences new drawers start with.
    pub fn preferences(&self) -> SftpViewPreferences {
        self.shared().preferences
    }

    /// Sets the drawer's width, clamped to the range the view allows.
    pub fn set_width(&self, tab_id: &str, width: f32) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.set_width(width);
        }
    }

    /// Sorts the table and remembers the choice for drawers opened later.
    pub fn toggle_sort(&self, tab_id: &str, column: SftpSortColumn) {
        let preferences = {
            let mut shared = self.shared();
            let Some(state) = shared.tabs.get_mut(tab_id) else {
                return;
            };
            state.toggle_sort(column);
            shared.preferences = state.preferences;
            shared.preferences
        };
        self.persist_view_preferences(preferences);
    }

    /// Shows or hides dotfiles and remembers the choice for drawers opened
    /// later.
    pub fn toggle_show_hidden(&self, tab_id: &str) {
        let preferences = {
            let mut shared = self.shared();
            let Some(state) = shared.tabs.get_mut(tab_id) else {
                return;
            };
            state.toggle_show_hidden();
            shared.preferences = state.preferences;
            shared.preferences
        };
        self.persist_view_preferences(preferences);
    }

    /// Moves the highlighted row by `delta` rows.
    pub fn move_selection(&self, tab_id: &str, delta: isize) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.move_selection(delta);
        }
    }

    /// Moves the highlighted row and returns its index in `visible_entries`,
    /// so the view can scroll it into sight.
    pub fn move_selection_to(&self, tab_id: &str, delta: isize) -> Option<usize> {
        let mut shared = self.shared();
        let state = shared.tabs.get_mut(tab_id)?;
        state.move_selection(delta);
        let path = state.selected_path()?;
        state
            .visible_entries
            .iter()
            .position(|entry| entry.path == path)
    }

    /// Highlights one row, or clears the highlight.
    pub fn select(&self, tab_id: &str, path: Option<String>) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.select(path);
        }
    }

    /// Selects one row alone, as a plain click does.
    pub fn select_row(&self, tab_id: &str, path: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.click_row(path);
        }
    }

    /// Moves the focus to one row without changing the selected rows.
    pub fn activate_row(&self, tab_id: &str, path: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.activate_row(path);
        }
    }

    /// Adds a row to the selection or removes it, as a Cmd- or Ctrl-click
    /// does.
    pub fn toggle_row(&self, tab_id: &str, path: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.toggle_row(path);
        }
    }

    /// Extends the selection from the anchor to `path`, as a Shift-click
    /// does.
    pub fn select_range(&self, tab_id: &str, path: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.select_range_to(path);
        }
    }

    /// Extends the selection from an explicit anchor, as a pointer sweep
    /// does.
    pub fn select_range_from(&self, tab_id: &str, anchor: &str, path: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.select_range_from(anchor, path);
        }
    }

    /// Selects every visible row, entering selection mode.
    pub fn select_all(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.select_all();
        }
    }

    /// Enters selection mode, where a click adds rows instead of replacing
    /// the selection.
    pub fn enter_selection_mode(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.enter_selection_mode();
        }
    }

    /// Leaves selection mode and drops what it had selected.
    pub fn exit_selection_mode(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.exit_selection_mode();
        }
    }

    /// Enters selection mode, or leaves it when it is already on.
    pub fn toggle_selection_mode(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.toggle_selection_mode();
        }
    }

    /// Clears the selection and the focus.
    pub fn clear_selection(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.clear_selection();
        }
    }

    /// Opens `menu` over the tab's table, replacing any other menu.
    pub fn open_context_menu(&self, tab_id: &str, menu: SftpContextMenuState) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.context_menu = Some(menu);
        }
    }

    /// Closes the tab's context menu.
    pub fn close_context_menu(&self, tab_id: &str) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.context_menu = None;
        }
    }

    /// Opens `dialog` on the tab's drawer, replacing whatever was open.
    pub fn open_dialog(&self, tab_id: &str, dialog: SftpDialogState) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.dialog = dialog;
            state.context_menu = None;
        }
    }

    /// Changes the open dialog through `update`.
    pub fn update_dialog(&self, tab_id: &str, update: impl FnOnce(&mut SftpDialogState)) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            update(&mut state.dialog);
        }
    }

    /// Closes the tab's dialog.
    pub fn close_dialog(&self, tab_id: &str) {
        let abandoned = self
            .with_state_mut(tab_id, |state| {
                let was_conflict = matches!(state.dialog, SftpDialogState::Conflict { .. });
                state.dialog = SftpDialogState::None;
                if was_conflict {
                    state.pending_transfer.take()
                } else {
                    None
                }
            })
            .flatten();
        if let Some(PendingTransfer::Download {
            local_parent_path,
            refresh_drop_folder: true,
            ..
        }) = abandoned
        {
            self.spawn_refresh_drop_folder(PathBuf::from(local_parent_path));
        }
    }

    /// Shows or clears the tab's status notice.
    ///
    /// A new notice is also queued as a window toast, so every report reaches
    /// the toast stack whether the drawer is open, on a background tab or
    /// already closed.
    pub fn set_status_notice(&self, tab_id: &str, notice: Option<SftpStatusNotice>) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            match notice {
                Some(notice) => state.push_status_notice(notice),
                None => state.status_notice = None,
            }
        }
    }

    /// Drains the notices every tab queued for the window's toast stack.
    ///
    /// Reading every tab, not only the one on screen, is what lets a finished
    /// deletion on a background tab surface in ToastCenter.
    pub fn take_pending_notices(&self) -> Vec<SftpStatusNotice> {
        let mut shared = self.shared();
        let mut notices = Vec::new();
        for state in shared.tabs.values_mut() {
            notices.append(&mut state.pending_notices);
        }
        notices
    }

    /// Shows or hides the path bar's input.
    pub fn set_path_editing(&self, tab_id: &str, editing: bool) {
        if let Some(state) = self.shared().tabs.get_mut(tab_id) {
            state.path_editing = editing;
        }
    }

    /// How many of `tab_ids` keep a remote file with unsaved changes open.
    pub fn unsaved_remote_edit_count_for_tabs(&self, tab_ids: &[String]) -> usize {
        self.unsaved_remote_edit_entries_for_tabs(tab_ids).len()
    }

    /// The `(tab, path)` of every remote file with unsaved changes that one
    /// of `tab_ids` keeps open in its drawer dialog.
    ///
    /// The close guard counts these pairs together with the editor tabs' own,
    /// so a file open in both places is still one file.
    pub fn unsaved_remote_edit_entries_for_tabs(
        &self,
        tab_ids: &[String],
    ) -> Vec<(String, String)> {
        let shared = self.shared();
        tab_ids
            .iter()
            .filter_map(|tab_id| {
                let state = shared.tabs.get(tab_id)?;
                let SftpDialogState::RemoteFileEdit(edit) = &state.dialog else {
                    return None;
                };
                edit.is_dirty().then(|| (tab_id.clone(), edit.path.clone()))
            })
            .collect()
    }

    /// The names of every remote file with unsaved changes this window holds.
    ///
    /// The application's quit guard names the files a quit would discard.
    pub fn unsaved_remote_edit_filenames(&self) -> Vec<String> {
        let shared = self.shared();
        let mut names = shared
            .tabs
            .values()
            .filter_map(|state| match &state.dialog {
                SftpDialogState::RemoteFileEdit(edit) if edit.is_dirty() => {
                    let name = edit.file_name.trim();
                    (!name.is_empty()).then(|| name.to_owned())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        names.sort();
        names.dedup();
        names
    }

    fn start_load(
        &self,
        tab_id: &str,
        connection: PtyConnectionOptions,
        path: Option<String>,
        history_target: Option<i32>,
    ) -> bool {
        let generation = {
            let mut shared = self.shared();
            let Some(state) = shared.tabs.get_mut(tab_id) else {
                return false;
            };
            if !state.open {
                return false;
            }
            let generation = state.begin_load_at(history_target, path.clone());
            shared.next_generation = generation;
            generation
        };
        let connection = self.connection_for(tab_id, &connection);
        self.spawn_load(tab_id.to_owned(), connection, path, generation);
        true
    }

    /// The connection options a tab's requests carry: the ones the window
    /// passed, with sudo when its drawer works as root.
    pub fn connection_for(
        &self,
        tab_id: &str,
        connection: &PtyConnectionOptions,
    ) -> PtyConnectionOptions {
        self.with_state(tab_id, |state| state.effective_connection(connection))
            .unwrap_or_else(|| connection.clone())
    }

    /// Replaces the loader that answers directory requests, for window tests.
    #[cfg(test)]
    pub fn set_loader(&self, loader: SftpDirectoryLoader) {
        *self.loader.lock().unwrap_or_else(PoisonError::into_inner) = loader;
    }

    /// Replaces the entry operations, for tests that never reach a server.
    #[cfg(test)]
    pub fn set_operations(&self, operations: SftpOperations) {
        *self
            .operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = operations;
    }

    /// The loader the next request runs, cloned out of its lock.
    fn loader_snapshot(&self) -> SftpDirectoryLoader {
        self.loader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The entry operations the next request runs, cloned out of their lock.
    fn operations_snapshot(&self) -> SftpOperations {
        self.operations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn spawn_load(
        &self,
        tab_id: String,
        connection: PtyConnectionOptions,
        path: Option<String>,
        generation: u64,
    ) {
        let loader = self.loader_snapshot();
        let wake = Arc::clone(&self.wake);
        let shared = Arc::clone(&self.shared);
        self.runtime.spawn(async move {
            let request = SftpListRequest {
                tab_id: tab_id.clone(),
                connection,
                path,
            };
            let outcome = (loader)(request).await;
            if apply_outcome(&shared, &tab_id, generation, outcome) {
                (wake)();
            }
        });
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saves the listing preferences without blocking the window.
    fn persist_view_preferences(&self, preferences: SftpViewPreferences) {
        if self.services.is_none() {
            return;
        }
        drop(self.runtime.spawn_blocking(move || {
            if let Err(error) = frontend_state::save_sftp_view(preferences) {
                eprintln!("tterm-gpui: failed to save the SFTP view: {error}");
            }
        }));
    }

    /// Saves the column widths without blocking the window.
    fn persist_column_widths(&self, widths: SftpColumnWidths) {
        if self.services.is_none() {
            return;
        }
        drop(self.runtime.spawn_blocking(move || {
            if let Err(error) = frontend_state::save_sftp_column_widths(widths) {
                eprintln!("tterm-gpui: failed to save the SFTP column widths: {error}");
            }
        }));
    }
}

fn apply_outcome(
    shared: &Mutex<Shared>,
    tab_id: &str,
    generation: u64,
    outcome: Result<SftpDirectoryListing, String>,
) -> bool {
    let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(state) = shared.tabs.get_mut(tab_id) else {
        return false;
    };
    match outcome {
        Ok(listing) => state.apply_listing(generation, listing),
        Err(error) => state.apply_error(generation, error),
    }
}

/// Starts a fresh load of the tab's current directory after an operation.
///
/// Returns the generation and path of the request the caller must run, or
/// `None` when the drawer is closed or has never loaded a directory.
fn begin_refresh(shared: &mut Shared, tab_id: &str) -> Option<(u64, String)> {
    let state = shared.tabs.get_mut(tab_id)?;
    if !state.open || state.history.index < 0 {
        return None;
    }
    let path = state.current_path.clone();
    let generation = state.begin_load_at(None, Some(path.clone()));
    shared.next_generation = generation;
    Some((generation, path))
}

// The view's forwarding methods live beside the controller they read, so the
// drawer's layout file stays a layout.
impl SftpDrawerView {
    /// How many of `tab_ids` keep a remote file with unsaved changes open.
    pub fn unsaved_remote_edit_count_for_tabs(&self, tab_ids: &[String]) -> usize {
        self.controller.unsaved_remote_edit_count_for_tabs(tab_ids)
    }

    /// The `(tab, path)` of every remote file with unsaved changes that one
    /// of `tab_ids` keeps open.
    pub fn unsaved_remote_edit_entries_for_tabs(
        &self,
        tab_ids: &[String],
    ) -> Vec<(String, String)> {
        self.controller
            .unsaved_remote_edit_entries_for_tabs(tab_ids)
    }

    /// The names of every remote file with unsaved changes this window holds.
    pub fn unsaved_remote_edit_filenames(&self) -> Vec<String> {
        self.controller.unsaved_remote_edit_filenames()
    }
}
