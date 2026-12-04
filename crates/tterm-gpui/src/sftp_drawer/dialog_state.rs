//! The SFTP drawer's dialogs and the row context menu, from
//! `src/components/SftpDrawer/sftpDialogReducer.ts` and `SftpDialogs.tsx`.
//!
//! Every dialog the drawer can show lives in one enum, so opening a dialog
//! replaces whatever was open and closing it needs no bookkeeping. The input
//! each dialog holds (a folder name, an octal mode, a conflict policy) is
//! part of the state rather than of the view, which keeps the transitions
//! testable without a window.

use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_core::sftp::internal::api::delete::DeletePreviewResult;
use tterm_core::sftp::view::sort::{format_octal_mode, parse_octal_mode};

/// The setuid, setgid and sticky bits a permissions edit must not drop.
pub const PERMISSION_SPECIAL_BITS: u32 = 0o7000;

/// The mode the permissions dialog starts from when an entry has none.
pub const DEFAULT_PERMISSION_MODE: u32 = 0o644;

/// The longest octal mode the field accepts: three or four digits.
const MAX_OCTAL_DIGITS: usize = 4;

/// Where the row context menu opened, in window coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct SftpContextMenuState {
    /// The menu's left edge, in logical pixels.
    pub x: f32,
    /// The menu's top edge, in logical pixels.
    pub y: f32,
    /// The row the menu was opened on.
    pub entry_path: String,
}

/// Which way a conflicted transfer moves its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpConflictDirection {
    /// Local files replacing remote ones.
    Upload,
    /// Remote files replacing local ones.
    Download,
}

/// The dialog the drawer shows, with the input it holds while open.
#[derive(Debug, Clone, Default)]
pub enum SftpDialogState {
    /// No dialog.
    #[default]
    None,
    /// The new-folder prompt.
    CreateFolder {
        /// The name being typed.
        folder_name: String,
        /// Whether the create request is in flight.
        submitting: bool,
        /// The last failure, shown under the field.
        error: Option<String>,
    },
    /// The rename prompt for one entry.
    Rename {
        /// The entry whose name is being changed.
        entry: SftpDirectoryEntry,
        /// The name being typed.
        new_name: String,
        /// Whether the rename request is in flight.
        submitting: bool,
        /// The last failure, shown under the field.
        error: Option<String>,
    },
    /// The confirmation before deleting entries.
    Delete {
        /// The entries the confirmation would remove.
        entries: Vec<SftpDirectoryEntry>,
        /// Whether the pre-scan that decides on command deletion is running.
        previewing: bool,
        /// The last failure, shown in the dialog.
        error: Option<String>,
    },
    /// The confirmation for a tree large enough to offer remote command
    /// deletion.
    CommandDelete {
        /// The entries the confirmation would remove.
        entries: Vec<SftpDirectoryEntry>,
        /// The command to run, as the pre-scan wrote it and the user may edit it.
        command: String,
        /// Files and folders counted by the bounded pre-scan.
        total_entries: usize,
        /// Files counted by the bounded pre-scan.
        total_files: usize,
        /// Folders counted by the bounded pre-scan.
        total_directories: usize,
        /// The pre-scan reached its limit, so the totals may be incomplete.
        total_truncated: bool,
        /// Whether the deletion is in flight.
        submitting: bool,
        /// The last failure, shown in the dialog.
        error: Option<String>,
    },
    /// The permission editor for one or more entries.
    Permissions {
        /// The entries whose mode would change.
        entries: Vec<SftpDirectoryEntry>,
        /// The octal mode being edited, three or four digits.
        octal: String,
        /// Whether the chmod request is in flight.
        applying: bool,
        /// The last failure, shown under the field.
        error: Option<String>,
    },
    /// The prompt that resolves an upload's or a download's name conflicts.
    Conflict {
        /// Which way the conflicted transfer moves its files.
        direction: SftpConflictDirection,
        /// What the pre-flight check found.
        report: ConflictReport,
        /// The policy the user has highlighted.
        policy: ConflictPolicy,
    },
}

/// Which side of a conflict was modified more recently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpNewerSide {
    /// The incoming file is newer.
    Source,
    /// The file already at the destination is newer.
    Target,
}

/// Which side carries the strictly newer modification time, when both are
/// known and differ.
///
/// The conflict list marks the newer side; an unknown or equal mtime leaves
/// both unmarked, because "newer" cannot be shown.
pub fn newer_side(conflict: &TransferConflict) -> Option<SftpNewerSide> {
    let source = conflict.source_mtime?;
    let target = conflict.target_mtime?;
    match source.cmp(&target) {
        std::cmp::Ordering::Greater => Some(SftpNewerSide::Source),
        std::cmp::Ordering::Less => Some(SftpNewerSide::Target),
        std::cmp::Ordering::Equal => None,
    }
}

impl SftpDialogState {
    /// An empty new-folder prompt.
    pub fn create_folder() -> Self {
        Self::CreateFolder {
            folder_name: String::new(),
            submitting: false,
            error: None,
        }
    }

    /// A rename prompt for `entry`, filled with its current name.
    pub fn rename(entry: SftpDirectoryEntry) -> Self {
        Self::Rename {
            new_name: entry.name.clone(),
            entry,
            submitting: false,
            error: None,
        }
    }

    /// The confirmation for `entries`, before the pre-scan runs.
    ///
    /// The scan starts when the user confirms, so opening the confirmation
    /// never walks the tree.
    pub fn delete(entries: Vec<SftpDirectoryEntry>) -> Self {
        Self::Delete {
            entries,
            previewing: false,
            error: None,
        }
    }

    /// The command-delete confirmation the pre-scan's answer calls for.
    pub fn command_delete(entries: Vec<SftpDirectoryEntry>, preview: &DeletePreviewResult) -> Self {
        Self::CommandDelete {
            entries,
            command: preview.command.clone(),
            total_entries: preview.total_entries,
            total_files: preview.total_files,
            total_directories: preview.total_directories,
            total_truncated: preview.total_truncated,
            submitting: false,
            error: None,
        }
    }

    /// The permission editor for `entries`, starting from the first entry's
    /// mode.
    pub fn permissions(entries: Vec<SftpDirectoryEntry>) -> Self {
        let mode = entries
            .first()
            .and_then(|entry| entry.mode)
            .unwrap_or(DEFAULT_PERMISSION_MODE);
        Self::Permissions {
            entries,
            octal: format_octal_mode(mode),
            applying: false,
            error: None,
        }
    }

    /// The conflict prompt with `policy` preselected.
    pub fn conflict(
        direction: SftpConflictDirection,
        report: ConflictReport,
        policy: ConflictPolicy,
    ) -> Self {
        Self::Conflict {
            direction,
            report,
            policy,
        }
    }

    /// Whether no dialog is open.
    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    /// The entries the dialog acts on, if any.
    pub fn entries(&self) -> &[SftpDirectoryEntry] {
        match self {
            Self::Delete { entries, .. }
            | Self::CommandDelete { entries, .. }
            | Self::Permissions { entries, .. } => entries,
            Self::Rename { entry, .. } => std::slice::from_ref(entry),
            Self::None | Self::CreateFolder { .. } | Self::Conflict { .. } => &[],
        }
    }

    /// The new-folder name being typed, or an empty string.
    pub fn folder_name(&self) -> &str {
        match self {
            Self::CreateFolder { folder_name, .. } => folder_name,
            _ => "",
        }
    }

    /// Replaces the new-folder name.
    pub fn set_folder_name(&mut self, name: &str) {
        if let Self::CreateFolder { folder_name, .. } = self {
            *folder_name = name.to_owned();
        }
    }

    /// The name the rename prompt would apply, or an empty string.
    pub fn rename_new_name(&self) -> &str {
        match self {
            Self::Rename { new_name, .. } => new_name,
            _ => "",
        }
    }

    /// Replaces the rename prompt's name.
    pub fn set_rename_name(&mut self, name: &str) {
        if let Self::Rename { new_name, .. } = self {
            *new_name = name.to_owned();
        }
    }

    /// The remote command the command-delete prompt would run.
    pub fn command(&self) -> &str {
        match self {
            Self::CommandDelete { command, .. } => command,
            _ => "",
        }
    }

    /// Replaces the command-delete prompt's command.
    pub fn set_command(&mut self, command: &str) {
        if let Self::CommandDelete { command: held, .. } = self {
            *held = command.to_owned();
        }
    }

    /// The octal mode the permission editor holds.
    pub fn octal(&self) -> &str {
        match self {
            Self::Permissions { octal, .. } => octal,
            _ => "",
        }
    }

    /// Replaces the octal mode with the digits of `raw` that are valid octal.
    ///
    /// The field accepts at most four digits; anything else typed into it is
    /// dropped, exactly as the WebView's input filter does.
    pub fn set_octal(&mut self, raw: &str) {
        if let Self::Permissions { octal, .. } = self {
            *octal = raw
                .chars()
                .filter(|character| ('0'..='7').contains(character))
                .take(MAX_OCTAL_DIGITS)
                .collect();
        }
    }

    /// The permission editor's mode, when the octal text is valid.
    pub fn parsed_mode(&self) -> Option<u32> {
        parse_octal_mode(self.octal())
    }

    /// Sets or clears one rwx bit of the permission editor's mode.
    ///
    /// The special bits are carried over from the current mode, so toggling a
    /// checkbox never drops setuid, setgid or sticky.
    pub fn toggle_bit(&mut self, bit: u32, checked: bool) {
        let current = self.parsed_mode().unwrap_or(0);
        let next = if checked {
            current | bit
        } else {
            current & !bit
        };
        self.set_octal(&format_octal_mode(next));
    }

    /// Whether the permission editor's mode sets a setuid, setgid or sticky
    /// bit.
    pub fn has_special_bits(&self) -> bool {
        self.parsed_mode()
            .is_some_and(|mode| mode & PERMISSION_SPECIAL_BITS != 0)
    }

    /// The conflict prompt's highlighted policy.
    pub fn policy(&self) -> Option<ConflictPolicy> {
        match self {
            Self::Conflict { policy, .. } => Some(*policy),
            _ => None,
        }
    }

    /// Changes the conflict prompt's highlighted policy.
    pub fn set_conflict_policy(&mut self, chosen: ConflictPolicy) {
        if let Self::Conflict { policy, .. } = self {
            *policy = chosen;
        }
    }

    /// The dialog's failure message, if it has one.
    pub fn error(&self) -> Option<&str> {
        match self {
            Self::CreateFolder { error, .. }
            | Self::Rename { error, .. }
            | Self::Delete { error, .. }
            | Self::CommandDelete { error, .. }
            | Self::Permissions { error, .. } => error.as_deref(),
            Self::None | Self::Conflict { .. } => None,
        }
    }

    /// Shows or clears the dialog's failure message.
    pub fn set_error(&mut self, message: Option<String>) {
        match self {
            Self::CreateFolder { error, .. }
            | Self::Rename { error, .. }
            | Self::Delete { error, .. }
            | Self::CommandDelete { error, .. }
            | Self::Permissions { error, .. } => *error = message,
            Self::None | Self::Conflict { .. } => {}
        }
    }

    /// Whether the dialog reports a request in flight.
    pub fn is_busy(&self) -> bool {
        match self {
            Self::CreateFolder { submitting, .. }
            | Self::Rename { submitting, .. }
            | Self::CommandDelete { submitting, .. } => *submitting,
            Self::Delete { previewing, .. } => *previewing,
            Self::Permissions { applying, .. } => *applying,
            Self::None | Self::Conflict { .. } => false,
        }
    }

    /// Marks the dialog's request as started or finished.
    pub fn set_busy(&mut self, busy: bool) {
        match self {
            Self::CreateFolder { submitting, .. }
            | Self::Rename { submitting, .. }
            | Self::CommandDelete { submitting, .. } => *submitting = busy,
            Self::Delete { previewing, .. } => *previewing = busy,
            Self::Permissions { applying, .. } => *applying = busy,
            Self::None | Self::Conflict { .. } => {}
        }
    }

    /// Marks the delete confirmation's pre-scan as started or finished.
    pub fn set_previewing(&mut self, previewing: bool) {
        if let Self::Delete {
            previewing: held, ..
        } = self
        {
            *held = previewing;
        }
    }
}
