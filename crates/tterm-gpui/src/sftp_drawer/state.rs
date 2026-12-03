//! The SFTP drawer state one tab keeps between renders.
//!
//! Every transition here is synchronous and pure: the controller starts a
//! load and hands its result back, so a view never waits on the network while
//! it holds this state.

use tterm_core::sftp::entry::SftpDirectoryEntry;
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
    /// The highlighted row's path, for keyboard navigation.
    pub selected_path: Option<String>,
    /// Whether the path bar shows its input.
    pub path_editing: bool,
    /// The generation of the newest request; older answers are discarded.
    pub load_generation: u64,
    /// The history index a back or forward request is loading.
    pub pending_history_target: Option<i32>,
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
            selected_path: None,
            path_editing: false,
            load_generation: 0,
            pending_history_target: None,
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
        self.pending_history_target = history_target;
        self.load_generation
    }

    /// Shows a finished listing, when it is the newest request's answer.
    ///
    /// Returns whether the listing was applied.
    pub fn apply_listing(&mut self, generation: u64, listing: SftpDirectoryListing) -> bool {
        if generation != self.load_generation {
            return false;
        }
        self.loading = false;
        self.error = None;
        self.current_path = listing.current_path;
        self.parent_path = listing.parent_path;
        self.raw_entries = listing.entries;
        self.visible_entries = apply_sftp_view(&self.raw_entries, self.preferences);
        self.history = match self.pending_history_target.take() {
            Some(index) => land_sftp_history(&self.history, index, &self.current_path),
            None => record_sftp_visit(&self.history, &self.current_path),
        };
        self.selected_path = None;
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
    /// a backward step at the last.
    pub fn move_selection(&mut self, delta: isize) {
        if self.visible_entries.is_empty() {
            self.selected_path = None;
            return;
        }
        let last = self.visible_entries.len() as isize - 1;
        let current = self
            .selected_path
            .as_deref()
            .and_then(|path| self.visible_entries.iter().position(|row| row.path == path))
            .map(|index| index as isize);
        let next = match current {
            Some(index) => (index + delta).clamp(0, last),
            None if delta < 0 => last,
            None => 0,
        };
        self.selected_path = self
            .visible_entries
            .get(next as usize)
            .map(|row| row.path.clone());
    }

    /// Highlights `path`, or clears the highlight when no row has it.
    pub fn select(&mut self, path: Option<String>) {
        self.selected_path =
            path.filter(|path| self.visible_entries.iter().any(|row| &row.path == path));
    }

    /// The highlighted row, when the table still shows it.
    pub fn selected_entry(&self) -> Option<&SftpDirectoryEntry> {
        let path = self.selected_path.as_deref()?;
        self.visible_entries.iter().find(|row| row.path == path)
    }

    fn history_target(&self, step: SftpHistoryStep) -> Option<(i32, String)> {
        let index = sftp_history_target(&self.history, step)?;
        let path = self.history.paths.get(index as usize)?.clone();
        Some((index, path))
    }

    fn recompute_visible(&mut self) {
        self.visible_entries = apply_sftp_view(&self.raw_entries, self.preferences);
        if let Some(path) = &self.selected_path
            && !self.visible_entries.iter().any(|row| &row.path == path)
        {
            self.selected_path = None;
        }
    }
}

impl Default for SftpDrawerState {
    fn default() -> Self {
        Self::new(DEFAULT_SFTP_VIEW_PREFERENCES)
    }
}
