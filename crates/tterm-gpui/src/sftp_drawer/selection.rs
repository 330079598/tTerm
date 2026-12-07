//! Which rows of the SFTP table are selected, from
//! `src/components/SftpDrawer/useSftpSelection.ts`.
//!
//! The model is pure and ordered: `selected_paths` keeps the order the user
//! added paths in, `active_path` is the row the keyboard and a plain click
//! focus, and `anchor_path` is where a Shift-click range starts. Every entry
//! point takes the listing the rows were drawn from, so a path that is no
//! longer visible can never stay selected.

use std::collections::HashSet;

use tterm_core::sftp::entry::SftpDirectoryEntry;

/// The rows one drawer has selected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SftpSelection {
    /// The row with the focus: the last clicked row, or where the keyboard is.
    pub active_path: Option<String>,
    /// The selected paths, in the order they were selected, without repeats.
    pub selected_paths: Vec<String>,
    /// The row a Shift-click range extends from.
    pub anchor_path: Option<String>,
}

impl SftpSelection {
    /// An empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.selected_paths.is_empty()
    }

    /// How many rows are selected.
    pub fn len(&self) -> usize {
        self.selected_paths.len()
    }

    /// Whether `path` is one of the selected rows.
    pub fn contains(&self, path: &str) -> bool {
        self.selected_paths.iter().any(|selected| selected == path)
    }

    /// Moves the focus and the range anchor to `path` without touching what
    /// is selected.
    ///
    /// A press on a row runs this before its click decides the selection, so
    /// pressing a row in selection mode keeps the rows already checked.
    pub fn focus(&mut self, path: &str) {
        self.active_path = Some(path.to_owned());
        self.anchor_path = Some(path.to_owned());
    }

    /// Focuses `path` and drops every selected row, as a plain click outside
    /// selection mode does.
    ///
    /// The WebView's plain click only moves `activePath`, and its selection
    /// is empty whenever selection mode is off; clearing here keeps that
    /// invariant even when a path outlives the mode that selected it.
    pub fn click(&mut self, path: &str) {
        self.selected_paths.clear();
        self.focus(path);
    }

    /// Focuses `path` and keeps it as the only selected row.
    ///
    /// A Shift-click without an anchor in the listing selects the clicked
    /// row alone, as it does in the WebView.
    fn select_only(&mut self, path: &str) {
        self.selected_paths.clear();
        self.selected_paths.push(path.to_owned());
        self.focus(path);
    }

    /// Adds `path` to the selection, or removes it when it is already there.
    ///
    /// This is a Cmd-click on macOS and a Ctrl-click elsewhere. The clicked
    /// row becomes the focus and the anchor, so a following Shift-click
    /// ranges from it.
    pub fn toggle(&mut self, path: &str) {
        match self
            .selected_paths
            .iter()
            .position(|selected| selected == path)
        {
            Some(index) => {
                self.selected_paths.remove(index);
            }
            None => self.selected_paths.push(path.to_owned()),
        }
        self.active_path = Some(path.to_owned());
        self.anchor_path = Some(path.to_owned());
    }

    /// Selects every row from the anchor to `target_path`, inclusive.
    ///
    /// The range follows the order of `entries`, so it works from the last
    /// row back to the first as well as forward. Without an anchor in the
    /// listing, `target_path` becomes both the anchor and the whole
    /// selection, as a Shift-click from nowhere does.
    pub fn select_range(&mut self, entries: &[SftpDirectoryEntry], target_path: &str) {
        let Some(anchor) = self.anchor_path.clone() else {
            self.select_only(target_path);
            return;
        };
        let Some(from) = entries.iter().position(|entry| entry.path == anchor) else {
            self.select_only(target_path);
            return;
        };
        let Some(to) = entries.iter().position(|entry| entry.path == target_path) else {
            // A row that is not in the listing cannot form a range; the click
            // still selects the row itself.
            self.select_only(target_path);
            return;
        };
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        self.selected_paths = entries[start..=end]
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        self.active_path = Some(target_path.to_owned());
        self.anchor_path = Some(anchor);
    }

    /// Selects every row from `anchor_path` to `target_path`, inclusive.
    ///
    /// A pointer sweep keeps its anchor in the view rather than in this
    /// model, because a press below the rows starts with no anchor at all.
    /// This sets the anchor before ranging so the next move still starts from
    /// the row the sweep reached first.
    pub fn select_range_from(
        &mut self,
        entries: &[SftpDirectoryEntry],
        anchor_path: &str,
        target_path: &str,
    ) {
        self.anchor_path = Some(anchor_path.to_owned());
        self.select_range(entries, target_path);
    }

    /// Selects every row of `entries`.
    ///
    /// The focus stays on its row when the listing still holds it, so the
    /// table does not jump; otherwise it moves to the first row.
    pub fn select_all(&mut self, entries: &[SftpDirectoryEntry]) {
        self.selected_paths = entries.iter().map(|entry| entry.path.clone()).collect();
        if self
            .active_path
            .as_deref()
            .is_none_or(|path| !entries.iter().any(|entry| entry.path == path))
        {
            self.active_path = entries.first().map(|entry| entry.path.clone());
        }
        self.anchor_path = self.active_path.clone();
    }

    /// Clears the selection and the focus.
    pub fn clear(&mut self) {
        self.selected_paths.clear();
        self.active_path = None;
        self.anchor_path = None;
    }

    /// Drops every selected path that is no longer in `entries`.
    ///
    /// Hiding dotfiles and a finished listing both shrink the table; the
    /// focus and the anchor go with the paths they named.
    pub fn prune(&mut self, entries: &[SftpDirectoryEntry]) {
        let visible: HashSet<&str> = entries.iter().map(|entry| entry.path.as_str()).collect();
        self.selected_paths
            .retain(|path| visible.contains(path.as_str()));
        if self
            .active_path
            .as_deref()
            .is_some_and(|path| !visible.contains(path))
        {
            self.active_path = None;
        }
        if self
            .anchor_path
            .as_deref()
            .is_some_and(|path| !visible.contains(path))
        {
            self.anchor_path = None;
        }
    }

    /// Drops the paths a deletion removed: each deleted folder and everything
    /// that sat beneath it.
    pub fn remove_deleted(&mut self, deleted_paths: &[String]) {
        let deleted: HashSet<String> = deleted_paths.iter().cloned().collect();
        self.selected_paths
            .retain(|path| !is_deleted_entry_path(path, &deleted));
        if self
            .active_path
            .as_deref()
            .is_some_and(|path| is_deleted_entry_path(path, &deleted))
        {
            self.active_path = None;
        }
        if self
            .anchor_path
            .as_deref()
            .is_some_and(|path| is_deleted_entry_path(path, &deleted))
        {
            self.anchor_path = None;
        }
    }

    /// The entries a context menu or a toolbar button acts on.
    ///
    /// A menu opened on a selected row acts on the whole selection, one
    /// opened on another row acts on that row alone, and without a menu the
    /// focused row is the target.
    pub fn target_entries<'a>(
        &self,
        entries: &'a [SftpDirectoryEntry],
        context_menu_path: Option<&str>,
    ) -> Vec<&'a SftpDirectoryEntry> {
        let menu_entry =
            context_menu_path.and_then(|path| entries.iter().find(|entry| entry.path == path));
        match menu_entry {
            Some(entry) if !self.is_empty() && self.contains(&entry.path) => self
                .selected_paths
                .iter()
                .filter_map(|path| entries.iter().find(|entry| &entry.path == path))
                .collect(),
            Some(entry) => vec![entry],
            None => self.active_entry(entries).into_iter().collect(),
        }
    }

    /// How many rows a context menu opened on `context_menu_path` acts on.
    ///
    /// The same rule as [`Self::target_entries`], as a count the menu's
    /// header can print.
    pub fn context_selection_count(&self, context_menu_path: Option<&str>) -> usize {
        match context_menu_path {
            Some(path) if !self.contains(path) => 1,
            _ => self.len(),
        }
    }

    /// The focused row, when the listing still holds it.
    pub fn active_entry<'a>(
        &self,
        entries: &'a [SftpDirectoryEntry],
    ) -> Option<&'a SftpDirectoryEntry> {
        let path = self.active_path.as_deref()?;
        entries.iter().find(|entry| entry.path == path)
    }
}

/// Whether `path` is one of `deleted_paths` or sits inside one of them.
///
/// A deleted folder takes every row beneath it, so each ancestor of `path` is
/// looked up too. That is a handful of hash lookups per row, which keeps a
/// deletion of ten thousand selected rows linear.
pub fn is_deleted_entry_path(path: &str, deleted_paths: &HashSet<String>) -> bool {
    if deleted_paths.contains(path) {
        return true;
    }
    let mut cursor = path;
    while let Some(slash) = cursor.rfind('/') {
        if slash == 0 {
            return false;
        }
        cursor = &cursor[..slash];
        if deleted_paths.contains(cursor) {
            return true;
        }
    }
    false
}
