//! The SFTP drawer state one tab keeps between renders.
//!
//! Every transition here is synchronous and pure: the controller starts a
//! load and hands its result back, so a view never waits on the network while
//! it holds this state.

use std::collections::HashSet;

use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteMethod, DeleteProgressEvent,
};
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::ConflictReport;
use tterm_core::sftp::internal::types::SftpDirectoryListing;
use tterm_core::sftp::view::history::{
    EMPTY_SFTP_HISTORY, SftpHistory, SftpHistoryStep, drop_sftp_history_entry, land_sftp_history,
    record_sftp_visit, sftp_history_target,
};
use tterm_core::sftp::view::paths::{SftpBreadcrumb, sftp_breadcrumbs};
use tterm_core::sftp::view::sort::{
    DEFAULT_SFTP_VIEW_PREFERENCES, SftpSortColumn, SftpViewPreferences, apply_sftp_view,
    next_sftp_sort,
};

use super::column_widths::SftpColumnWidths;
use super::dialog_state::{SftpConflictDirection, SftpContextMenuState, SftpDialogState};
use super::external_state::SftpExternalEditsState;
use super::search_state::SftpSearchState;
use super::selection::{SftpSelection, is_deleted_entry_path};
use super::transfers::{PendingTransfer, SftpTransferItem};

/// The width a drawer starts at.
pub const DEFAULT_SFTP_DRAWER_WIDTH: f32 = 420.0;
/// The narrowest a drawer may be dragged.
pub const MIN_SFTP_DRAWER_WIDTH: f32 = 280.0;
/// The widest a drawer may be dragged.
pub const MAX_SFTP_DRAWER_WIDTH: f32 = 900.0;

/// One tab's drawer: what it shows, where it has been and how it is arranged.
#[derive(Debug, Clone)]
pub struct SftpDrawerState {
    /// Whether the drawer is in sight.
    pub open: bool,
    /// The drawer's width in logical pixels.
    pub width: f32,
    /// Whether a directory request is in flight.
    pub loading: bool,
    /// The last request's failure, while it is still current.
    pub error: Option<String>,
    /// The directory on screen, as the server resolved it.
    pub current_path: String,
    /// The folder holding `current_path`, when there is one.
    pub parent_path: Option<String>,
    /// The listing as the server returned it.
    pub raw_entries: Vec<SftpDirectoryEntry>,
    /// The rows to draw: `raw_entries` hidden-filtered and sorted.
    pub visible_entries: Vec<SftpDirectoryEntry>,
    /// The directories this drawer has shown.
    pub history: SftpHistory,
    /// The sort order and hidden-file rule.
    pub preferences: SftpViewPreferences,
    /// The rows selected, the focused row and the range anchor.
    pub selection: SftpSelection,
    /// Whether the drawer is in the multi-select mode its selection bar
    /// belongs to.
    pub selection_mode: bool,
    /// The open row context menu, if any.
    pub context_menu: Option<SftpContextMenuState>,
    /// The dialog the drawer shows, if any.
    pub dialog: SftpDialogState,
    /// The conflict policy chosen last time, which the next prompt preselects.
    pub last_conflict_policy: ConflictPolicy,
    /// The uploads and downloads this drawer follows, oldest first.
    pub transfers: Vec<SftpTransferItem>,
    /// The transfer a conflict prompt is holding back, if any.
    pub pending_transfer: Option<PendingTransfer>,
    /// Whether a conflict pre-flight check is in flight.
    pub checking_conflicts: bool,
    /// The newest report about a deletion or a transfer, while it is current.
    pub status_notice: Option<SftpStatusNotice>,
    /// The reports the view has not shown as window toasts yet, oldest first.
    pub pending_notices: Vec<SftpStatusNotice>,
    /// Whether a deletion batch is running for this drawer.
    pub is_deleting: bool,
    /// The deletion batch whose events this drawer follows.
    pub active_delete_batch_id: Option<String>,
    /// The newest progress sample of the active deletion batch.
    pub delete_progress: Option<DeleteProgressEvent>,
    /// Whether the path bar shows its input.
    pub path_editing: bool,
    /// The generation of the newest request; older answers are discarded.
    pub load_generation: u64,
    /// The history index a back or forward request is loading.
    pub pending_history_target: Option<i32>,
    /// Whether the drawer works on the host as root, through sudo.
    pub sudo_mode: bool,
    /// The folder the last failed request tried to open, which "Open as
    /// root" reopens as root instead of the folder on screen.
    pub failed_path: Option<String>,
    /// Whether the drawer follows the directory the terminal's shell reports.
    pub follows_terminal: bool,
    /// The terminal directory the drawer last followed, so a repeated report
    /// does not list the same folder twice.
    pub last_followed_cwd: Option<String>,
    /// The header's search field, its filter and the search of subfolders.
    pub search: SftpSearchState,
    /// The files the user keeps open in other programs.
    pub external: SftpExternalEditsState,
    /// The file table's column weights.
    pub column_widths: SftpColumnWidths,
    /// The folder the request in flight asks for, which a failure reports.
    pending_load_path: Option<String>,
    /// Whether the request in flight switches the drawer to root, which a
    /// failure turns back off.
    revert_sudo_on_failure: bool,
    /// The entry the next listing highlights once it arrives.
    pending_reveal: Option<String>,
}

impl SftpDrawerState {
    /// A drawer that has shown nothing yet.
    pub fn new(preferences: SftpViewPreferences) -> Self {
        Self {
            open: false,
            width: DEFAULT_SFTP_DRAWER_WIDTH,
            loading: false,
            error: None,
            current_path: "/".to_owned(),
            parent_path: None,
            raw_entries: Vec::new(),
            visible_entries: Vec::new(),
            history: EMPTY_SFTP_HISTORY,
            preferences,
            selection: SftpSelection::new(),
            selection_mode: false,
            context_menu: None,
            dialog: SftpDialogState::None,
            last_conflict_policy: ConflictPolicy::OverwriteIfNewer,
            transfers: Vec::new(),
            pending_transfer: None,
            checking_conflicts: false,
            status_notice: None,
            pending_notices: Vec::new(),
            is_deleting: false,
            active_delete_batch_id: None,
            delete_progress: None,
            path_editing: false,
            load_generation: 0,
            pending_history_target: None,
            sudo_mode: false,
            failed_path: None,
            follows_terminal: false,
            last_followed_cwd: None,
            search: SftpSearchState::default(),
            external: SftpExternalEditsState::default(),
            column_widths: SftpColumnWidths::default(),
            pending_load_path: None,
            revert_sudo_on_failure: false,
            pending_reveal: None,
        }
    }

    /// A drawer whose first request uses a generation above every one the
    /// controller has already issued.
    ///
    /// A tab id can be reused after its drawer was removed. Seeding the
    /// counter keeps a response for the old drawer from landing in the new
    /// one, whose own counter would otherwise start again at zero.
    pub fn with_generation(preferences: SftpViewPreferences, generation: u64) -> Self {
        Self {
            load_generation: generation,
            ..Self::new(preferences)
        }
    }

    /// Marks a request as current and returns the generation it must answer
    /// with.
    pub fn begin_load(&mut self, history_target: Option<i32>) -> u64 {
        self.load_generation = self.load_generation.wrapping_add(1);
        self.loading = true;
        self.error = None;
        self.failed_path = None;
        self.pending_history_target = history_target;
        self.pending_load_path = None;
        self.revert_sudo_on_failure = false;
        self.load_generation
    }

    /// Marks a request for `path` as current, as [`Self::begin_load`] does
    /// while remembering the folder it asks for.
    pub fn begin_load_at(&mut self, history_target: Option<i32>, path: Option<String>) -> u64 {
        let generation = self.begin_load(history_target);
        self.pending_load_path = path;
        generation
    }

    /// Marks the request that switches the drawer to root as current.
    ///
    /// A failure turns sudo back off, so the drawer never stays as root on a
    /// host that refused, and the error stays in view beside the listing the
    /// user already had.
    pub fn begin_sudo_load(&mut self, path: Option<String>) -> u64 {
        let generation = self.begin_load_at(None, path);
        self.revert_sudo_on_failure = true;
        generation
    }

    /// Asks the next listing to highlight `path`, which is how a search
    /// result is revealed once its folder has loaded.
    pub fn reveal_on_next_listing(&mut self, path: &str) {
        self.pending_reveal = Some(path.to_owned());
    }

    /// The connection options this drawer's requests carry: the tab's own,
    /// with sudo when the drawer works as root.
    pub fn effective_connection(&self, base: &PtyConnectionOptions) -> PtyConnectionOptions {
        if !self.sudo_mode {
            return base.clone();
        }
        let mut connection = base.clone();
        connection.sftp_sudo = true;
        connection
    }

    /// Shows a finished listing, when it is the newest request's answer.
    ///
    /// A refresh of the directory on screen keeps whichever selected rows it
    /// still holds, and the query filtering it; opening another directory
    /// starts with nothing selected and drops the query and the matches a
    /// search of subfolders found. Returns whether the listing was applied.
    pub fn apply_listing(&mut self, generation: u64, listing: SftpDirectoryListing) -> bool {
        if generation != self.load_generation {
            return false;
        }
        let previous_path = std::mem::replace(&mut self.current_path, listing.current_path);
        self.loading = false;
        self.error = None;
        self.parent_path = listing.parent_path;
        self.raw_entries = listing.entries;
        self.history = match self.pending_history_target.take() {
            Some(index) => land_sftp_history(&self.history, index, &self.current_path),
            None => record_sftp_visit(&self.history, &self.current_path),
        };
        if previous_path == self.current_path {
            self.recompute_visible();
        } else {
            self.reset_search_for_navigation();
            self.recompute_visible();
            self.selection.clear();
            self.selection_mode = false;
        }
        if let Some(path) = self.pending_reveal.take() {
            self.select(Some(path));
        }
        self.context_menu = None;
        self.path_editing = false;
        true
    }

    /// Records a failed request, when it is the newest request's answer.
    ///
    /// The drawer keeps showing the directory it had. A failed back or
    /// forward target leaves the history, so the next step skips it.
    /// Returns whether the failure was applied.
    pub fn apply_error(&mut self, generation: u64, error: String) -> bool {
        if generation != self.load_generation {
            return false;
        }
        self.loading = false;
        self.error = Some(error);
        self.failed_path = self.pending_load_path.take();
        self.pending_reveal = None;
        if std::mem::take(&mut self.revert_sudo_on_failure) {
            self.sudo_mode = false;
        }
        if let Some(index) = self.pending_history_target.take() {
            self.history = drop_sftp_history_entry(&self.history, index);
        }
        true
    }

    /// Whether there is an earlier directory to go back to.
    pub fn can_go_back(&self) -> bool {
        sftp_history_target(&self.history, SftpHistoryStep::Back).is_some()
    }

    /// Whether there is a later directory to go forward to.
    pub fn can_go_forward(&self) -> bool {
        sftp_history_target(&self.history, SftpHistoryStep::Forward).is_some()
    }

    /// Whether the drawer can go to its parent folder.
    pub fn can_go_up(&self) -> bool {
        self.parent_path.is_some()
    }

    /// The history index and path a back step opens.
    pub fn back_target(&self) -> Option<(i32, String)> {
        self.history_target(SftpHistoryStep::Back)
    }

    /// The history index and path a forward step opens.
    pub fn forward_target(&self) -> Option<(i32, String)> {
        self.history_target(SftpHistoryStep::Forward)
    }

    /// The path bar's parts, from the root to the current directory.
    pub fn breadcrumbs(&self) -> Vec<SftpBreadcrumb> {
        sftp_breadcrumbs(&self.current_path)
    }

    /// Sets the drawer's width, clamped to the range the view allows.
    pub fn set_width(&mut self, width: f32) {
        if width.is_finite() {
            self.width = width.clamp(MIN_SFTP_DRAWER_WIDTH, MAX_SFTP_DRAWER_WIDTH);
        }
    }

    /// Sorts by `column`, flipping the direction when it already sorts.
    ///
    /// The rows are rearranged at once; the directory is not fetched again.
    pub fn toggle_sort(&mut self, column: SftpSortColumn) {
        self.preferences.sort = next_sftp_sort(self.preferences.sort, column);
        self.recompute_visible();
    }

    /// Shows or hides dotfiles, without fetching the directory again.
    pub fn toggle_show_hidden(&mut self) {
        self.preferences.show_hidden = !self.preferences.show_hidden;
        self.recompute_visible();
    }

    /// Moves the highlighted row by `delta` rows, clamped to the table.
    ///
    /// Without a highlighted row, a forward step starts at the first row and
    /// a backward step at the last. A step only moves the focus, the way an
    /// arrow key in the WebView's table does; it never changes the selected
    /// rows.
    pub fn move_selection(&mut self, delta: isize) {
        if self.visible_entries.is_empty() {
            self.selection.clear();
            return;
        }
        let last = self.visible_entries.len() as isize - 1;
        let current = self
            .selected_path()
            .and_then(|path| self.visible_entries.iter().position(|row| row.path == path))
            .map(|index| index as isize);
        let next = match current {
            Some(index) => (index + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        };
        match self
            .visible_entries
            .get(next as usize)
            .map(|row| row.path.clone())
        {
            Some(path) => self.selection.focus(&path),
            None => self.selection.clear(),
        }
    }

    /// Highlights `path`, or clears the highlight when no row has it.
    pub fn select(&mut self, path: Option<String>) {
        let path = path.filter(|path| self.visible_entries.iter().any(|row| &row.path == path));
        match path {
            Some(path) => self.selection.focus(&path),
            None => self.selection.clear(),
        }
    }

    /// Moves the focus to `path` without touching the selected rows.
    ///
    /// A press on a row runs this before its click decides the selection, so
    /// pressing a checked row keeps the other checked rows while it becomes
    /// the keyboard's target.
    pub fn activate_row(&mut self, path: &str) {
        if self.visible_entries.iter().any(|row| row.path == path) {
            self.selection.focus(path);
        }
    }

    /// The focused row's path, for keyboard navigation.
    pub fn selected_path(&self) -> Option<&str> {
        self.selection.active_path.as_deref()
    }

    /// Selects `path` alone, as a plain click does.
    pub fn click_row(&mut self, path: &str) {
        if self.visible_entries.iter().any(|row| row.path == path) {
            self.selection.click(path);
        }
    }

    /// Adds `path` to the selection or removes it, as a Cmd- or Ctrl-click
    /// does.
    ///
    /// Entering selection mode from a plain focus promotes that focused row
    /// into the selection first, so the row highlighted before the modifier
    /// click stays part of what the user is building.
    pub fn toggle_row(&mut self, path: &str) {
        if !self.visible_entries.iter().any(|row| row.path == path) {
            return;
        }
        if !self.selection_mode
            && let Some(active) = self.selection.active_path.clone()
            && active != path
            && !self.selection.contains(&active)
        {
            self.selection.toggle(&active);
        }
        self.selection_mode = true;
        self.selection.toggle(path);
        self.context_menu = None;
    }

    /// Extends the selection from the anchor to `path`, as a Shift-click does.
    pub fn select_range_to(&mut self, path: &str) {
        self.selection.select_range(&self.visible_entries, path);
    }

    /// Extends the selection from an explicit `anchor`, as a pointer sweep
    /// does; the sweep's anchor can sit outside the selection model.
    pub fn select_range_from(&mut self, anchor: &str, path: &str) {
        self.selection
            .select_range_from(&self.visible_entries, anchor, path);
    }

    /// Selects every visible row, entering selection mode.
    ///
    /// The focus stays on its row while the listing still holds it, so the
    /// table does not jump, and the row menu closes because its target is no
    /// longer one row.
    pub fn select_all(&mut self) {
        self.selection_mode = true;
        self.selection.select_all(&self.visible_entries);
        self.context_menu = None;
    }

    /// Enters selection mode, where a click adds rows instead of replacing
    /// the selection.
    pub fn enter_selection_mode(&mut self) {
        self.selection_mode = true;
    }

    /// Leaves selection mode and drops what it had selected.
    pub fn exit_selection_mode(&mut self) {
        self.selection_mode = false;
        self.selection.clear();
        self.context_menu = None;
    }

    /// Enters selection mode, or leaves it when it is already on.
    pub fn toggle_selection_mode(&mut self) {
        if self.selection_mode {
            self.exit_selection_mode();
        } else {
            self.enter_selection_mode();
        }
    }

    /// Clears the selection and the focus.
    pub fn clear_selection(&mut self) {
        self.selection.clear();
    }

    /// The focused row, when the table still shows it.
    pub fn selected_entry(&self) -> Option<&SftpDirectoryEntry> {
        self.selection.active_entry(&self.visible_entries)
    }

    /// The selected rows, copied out of the listing in selection order.
    ///
    /// The header's delete button and the Delete key act on these, while a
    /// context menu may narrow the target to the row it was opened on.
    pub fn selection_entries(&self) -> Vec<SftpDirectoryEntry> {
        self.selection
            .selected_paths
            .iter()
            .filter_map(|path| {
                self.visible_entries
                    .iter()
                    .find(|entry| &entry.path == path)
            })
            .cloned()
            .collect()
    }

    /// The entries an entry action would act on, copied out of the listing.
    ///
    /// A context menu opened on a selected row acts on the whole selection,
    /// one opened on another row acts on that row alone, and without a menu
    /// the focused row is the target. This is the same rule the context menu
    /// header prints as its count.
    pub fn target_entries(&self) -> Vec<SftpDirectoryEntry> {
        let menu_path = self
            .context_menu
            .as_ref()
            .map(|menu| menu.entry_path.as_str());
        self.selection
            .target_entries(&self.visible_entries, menu_path)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Opens the conflict prompt with the policy chosen last time.
    pub fn open_conflict(&mut self, direction: SftpConflictDirection, report: ConflictReport) {
        self.dialog = SftpDialogState::conflict(direction, report, self.last_conflict_policy);
    }

    /// Changes the conflict policy the open prompt highlights.
    ///
    /// The choice is remembered only when the prompt is resolved, so closing
    /// it without choosing keeps the previous one.
    pub fn set_conflict_policy(&mut self, policy: ConflictPolicy) {
        self.dialog.set_conflict_policy(policy);
    }

    /// Applies one deletion event to this drawer.
    ///
    /// The controller routes events by their tab, so a deletion event that
    /// reaches this drawer belongs to it. Progress and completion are ignored
    /// when they name another batch than the one this drawer started.
    /// Returns whether the state changed.
    pub fn apply_delete_event(&mut self, event: &SftpEvent) -> bool {
        match event {
            SftpEvent::DeleteBatchStart { payload, .. } => {
                self.is_deleting = true;
                self.error = None;
                self.active_delete_batch_id = Some(payload.batch_id.clone());
                self.delete_progress = None;
                true
            }
            SftpEvent::DeleteProgress { payload, .. } => {
                if !self.follows_delete_batch(&payload.batch_id) {
                    return false;
                }
                self.delete_progress = Some(payload.clone());
                true
            }
            SftpEvent::DeleteBatchComplete { payload, .. } => {
                if !self.follows_delete_batch(&payload.batch_id) {
                    return false;
                }
                self.is_deleting = false;
                self.active_delete_batch_id = None;
                self.delete_progress = None;
                let failed_count = (payload.failed > 0).then_some(payload.failed);
                let failure = payload
                    .error
                    .clone()
                    .or_else(|| failed_count.map(failed_delete_message));
                match failure {
                    Some(message) => {
                        self.error = Some(message.clone());
                        self.push_status_notice(SftpStatusNotice::error(message).with_kind(
                            SftpNoticeKind::DeleteFailure {
                                detail: payload.error.clone(),
                                failed_count,
                            },
                        ));
                    }
                    None => {
                        self.error = None;
                        self.push_status_notice(
                            SftpStatusNotice::info(delete_success_message(payload)).with_kind(
                                SftpNoticeKind::DeleteSuccess {
                                    count: payload.deleted_files + payload.deleted_directories,
                                    used_command: payload.method == DeleteMethod::Command,
                                },
                            ),
                        );
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// Shows `notice` as the newest report and queues it for the window's
    /// toast stack.
    ///
    /// The notice stays on the state for the tests that read it, while the
    /// view drains the queue into [`super::panel::SftpDrawerView`]'s toast
    /// hook, so a completion on a background tab still surfaces.
    pub fn push_status_notice(&mut self, notice: SftpStatusNotice) {
        self.status_notice = Some(notice.clone());
        self.pending_notices.push(notice);
    }

    /// Removes the entries a started deletion took, and everything beneath
    /// them, from the listing on screen.
    ///
    /// The server's own listing follows when the batch finishes, but the rows
    /// disappear as soon as the batch starts so the table never shows an entry
    /// the user just deleted.
    pub fn optimistically_remove_deleted(&mut self, deleted_paths: &[String]) {
        if deleted_paths.is_empty() {
            return;
        }
        let deleted: HashSet<String> = deleted_paths.iter().cloned().collect();
        self.raw_entries
            .retain(|entry| !is_deleted_entry_path(&entry.path, &deleted));
        self.recompute_visible();
        self.selection.remove_deleted(deleted_paths);
        if self
            .context_menu
            .as_ref()
            .is_some_and(|menu| is_deleted_entry_path(&menu.entry_path, &deleted))
        {
            self.context_menu = None;
        }
    }

    fn follows_delete_batch(&self, batch_id: &str) -> bool {
        self.active_delete_batch_id.as_deref() == Some(batch_id)
    }

    fn history_target(&self, step: SftpHistoryStep) -> Option<(i32, String)> {
        let index = sftp_history_target(&self.history, step)?;
        let path = self.history.paths.get(index as usize)?.clone();
        Some((index, path))
    }

    /// Recomputes the rows the table draws from the listing, the search and
    /// the sort order.
    ///
    /// A search of subfolders stands in for the listing: its matches are
    /// sorted and hidden-filtered like the folder on screen but not filtered
    /// by name again, since the server already matched them.
    pub fn recompute_visible(&mut self) {
        self.visible_entries = match &self.search.recursive {
            Some(recursive) => apply_sftp_view(&recursive.entries, self.preferences),
            None => {
                let matcher = self.search.matcher();
                apply_sftp_view(&self.raw_entries, self.preferences)
                    .into_iter()
                    .filter(|entry| matcher.matches(entry))
                    .collect()
            }
        };
        self.selection.prune(&self.visible_entries);
    }

    /// Drops the query and the search of subfolders that a newly opened folder
    /// replaces, as the WebView clears its search on every load.
    fn reset_search_for_navigation(&mut self) {
        self.search.query.clear();
        self.search.recursive = None;
        self.search.error = None;
    }
}

/// The message a batch that left entries behind reports.
///
/// The drawer state holds no catalogue, so the fallback for a batch that
/// reports failures without a reason of its own is plain English; a batch
/// that carries the server's message uses that instead.
fn failed_delete_message(failed: usize) -> String {
    format!("Failed to delete {failed} item(s).")
}

/// The message a finished batch reports, with the command hint when the
/// batch deleted over the remote host instead of SFTP.
///
/// Like [`failed_delete_message`], this is the drawer's fallback wording;
/// the view localizes what it renders.
fn delete_success_message(payload: &DeleteBatchCompleteEvent) -> String {
    let count = payload.deleted_files + payload.deleted_directories;
    let mut message = format!("Deleted {count} item(s).");
    if payload.method == DeleteMethod::Command {
        message.push_str(" Used remote command delete for a large folder.");
    }
    message
}

/// A short report about the last deletion or transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpStatusNotice {
    /// What happened, in the drawer's fallback wording.
    pub message: String,
    /// Whether the report describes a failure.
    pub is_error: bool,
    /// The structured detail a deletion carries, when there is one.
    pub kind: Option<SftpNoticeKind>,
}

impl SftpStatusNotice {
    /// A report about something that failed.
    pub fn error(message: String) -> Self {
        Self {
            message,
            is_error: true,
            kind: None,
        }
    }

    /// A report about something that worked.
    pub fn info(message: String) -> Self {
        Self {
            message,
            is_error: false,
            kind: None,
        }
    }

    /// Attaches the structured detail the localized view needs.
    pub fn with_kind(mut self, kind: SftpNoticeKind) -> Self {
        self.kind = Some(kind);
        self
    }
}

/// What a deletion notice says, before it is translated for the toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SftpNoticeKind {
    /// A finished batch deleted its entries.
    DeleteSuccess {
        /// How many files and folders the batch removed.
        count: usize,
        /// Whether the batch used the remote command instead of SFTP.
        used_command: bool,
    },
    /// A batch or its pre-scan failed.
    DeleteFailure {
        /// The server's own message, when it gave one.
        detail: Option<String>,
        /// How many entries a finished batch left behind.
        failed_count: Option<usize>,
    },
}

impl Default for SftpDrawerState {
    fn default() -> Self {
        Self::new(DEFAULT_SFTP_VIEW_PREFERENCES)
    }
}
