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
use tterm_core::sftp::internal::api::archive::ArchiveFormat;
use tterm_core::sftp::internal::api::conflict::{ConflictReport, TransferConflict};
use tterm_core::sftp::internal::api::delete::DeletePreviewResult;
use tterm_core::sftp::view::archive::with_archive_extension;
use tterm_core::sftp::view::sort::{format_octal_mode, parse_octal_mode};

use super::edit_state::RemoteFileEditState;
use super::external_state::{ExternalEditConfirmKind, OpenWithDialogState};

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
#[derive(Clone, Default)]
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
    /// The prompt that names a new archive of `entries` in `directory`.
    ArchiveCompress {
        /// The rows the archive would pack.
        entries: Vec<SftpDirectoryEntry>,
        /// The folder holding them, where the archive is made.
        directory: String,
        /// The archive's name, as the user may edit it.
        name: String,
        /// The format the archive is made in.
        format: ArchiveFormat,
        /// Whether the compress request is in flight.
        submitting: bool,
        /// The last failure, shown under the field.
        error: Option<String>,
    },
    /// The prompt that unpacks one archive into a folder.
    ArchiveExtract {
        /// The archive to unpack.
        entry: SftpDirectoryEntry,
        /// The folder it unpacks into.
        destination: String,
        /// Whether existing files are replaced.
        overwrite: bool,
        /// Whether the extract request is in flight.
        submitting: bool,
        /// The last failure, shown under the field.
        error: Option<String>,
    },
    /// The list of programs that could open one file.
    OpenWith(OpenWithDialogState),
    /// The question raised before a file is opened elsewhere or a copy is
    /// uploaded or dropped.
    ExternalEditConfirm {
        /// What the user is being asked.
        kind: ExternalEditConfirmKind,
        /// Whether the request the answer allows is in flight.
        submitting: bool,
        /// The last failure, shown in the dialog.
        error: Option<String>,
    },
    /// The built-in editor for one remote file.
    RemoteFileEdit(RemoteFileEditState),
}

impl std::fmt::Debug for SftpDialogState {
    /// Prints a dialog by name.
    ///
    /// The remote editor keeps the file's text and has no `Debug` of its own,
    /// so this impl summarizes it and every other dialog by its variant.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RemoteFileEdit(edit) => formatter
                .debug_struct("RemoteFileEdit")
                .field("path", &edit.path)
                .field("status", &edit.status())
                .finish_non_exhaustive(),
            other => formatter.write_str(dialog_name(other)),
        }
    }
}

/// The name of the variant `dialog` holds, for its `Debug` output.
fn dialog_name(dialog: &SftpDialogState) -> &'static str {
    match dialog {
        SftpDialogState::None => "None",
        SftpDialogState::CreateFolder { .. } => "CreateFolder",
        SftpDialogState::Rename { .. } => "Rename",
        SftpDialogState::Delete { .. } => "Delete",
        SftpDialogState::CommandDelete { .. } => "CommandDelete",
        SftpDialogState::Permissions { .. } => "Permissions",
        SftpDialogState::Conflict { .. } => "Conflict",
        SftpDialogState::ArchiveCompress { .. } => "ArchiveCompress",
        SftpDialogState::ArchiveExtract { .. } => "ArchiveExtract",
        SftpDialogState::OpenWith(_) => "OpenWith",
        SftpDialogState::ExternalEditConfirm { .. } => "ExternalEditConfirm",
        SftpDialogState::RemoteFileEdit(_) => "RemoteFileEdit",
    }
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

    /// The compress prompt for `entries`, which all sit in `directory`.
    pub fn compress(
        entries: Vec<SftpDirectoryEntry>,
        directory: String,
        name: String,
        format: ArchiveFormat,
    ) -> Self {
        Self::ArchiveCompress {
            entries,
            directory,
            name,
            format,
            submitting: false,
            error: None,
        }
    }

    /// The extract prompt for `entry`, unpacking into `destination`.
    pub fn extract(entry: SftpDirectoryEntry, destination: String) -> Self {
        Self::ArchiveExtract {
            entry,
            destination,
            overwrite: false,
            submitting: false,
            error: None,
        }
    }

    /// The Open With list for `entry`, still listing its programs.
    pub fn open_with(entry: SftpDirectoryEntry) -> Self {
        Self::OpenWith(OpenWithDialogState::new(entry))
    }

    /// The question `kind` asks before the action it guards.
    pub fn external_confirm(kind: ExternalEditConfirmKind) -> Self {
        Self::ExternalEditConfirm {
            kind,
            submitting: false,
            error: None,
        }
    }

    /// The built-in editor for `state`'s file.
    pub fn remote_file_edit(state: RemoteFileEditState) -> Self {
        Self::RemoteFileEdit(state)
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
            | Self::Permissions { entries, .. }
            | Self::ArchiveCompress { entries, .. } => entries,
            Self::Rename { entry, .. } | Self::ArchiveExtract { entry, .. } => {
                std::slice::from_ref(entry)
            }
            Self::OpenWith(dialog) => std::slice::from_ref(&dialog.entry),
            Self::None
            | Self::CreateFolder { .. }
            | Self::Conflict { .. }
            | Self::ExternalEditConfirm { .. }
            | Self::RemoteFileEdit(_) => &[],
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
            | Self::Permissions { error, .. }
            | Self::ArchiveCompress { error, .. }
            | Self::ArchiveExtract { error, .. }
            | Self::ExternalEditConfirm { error, .. } => error.as_deref(),
            Self::OpenWith(dialog) => dialog.error.as_deref(),
            Self::RemoteFileEdit(edit) => edit.error.as_deref(),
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
            | Self::Permissions { error, .. }
            | Self::ArchiveCompress { error, .. }
            | Self::ArchiveExtract { error, .. }
            | Self::ExternalEditConfirm { error, .. } => *error = message,
            Self::OpenWith(dialog) => match message {
                Some(message) => dialog.apply_error(message),
                None => dialog.error = None,
            },
            Self::RemoteFileEdit(edit) => edit.error = message,
            Self::None | Self::Conflict { .. } => {}
        }
    }

    /// Whether the dialog reports a request in flight.
    pub fn is_busy(&self) -> bool {
        match self {
            Self::CreateFolder { submitting, .. }
            | Self::Rename { submitting, .. }
            | Self::CommandDelete { submitting, .. }
            | Self::ArchiveCompress { submitting, .. }
            | Self::ArchiveExtract { submitting, .. }
            | Self::ExternalEditConfirm { submitting, .. } => *submitting,
            Self::Delete { previewing, .. } => *previewing,
            Self::Permissions { applying, .. } => *applying,
            Self::OpenWith(dialog) => dialog.loading,
            Self::RemoteFileEdit(edit) => edit.loading || edit.saving,
            Self::None | Self::Conflict { .. } => false,
        }
    }

    /// Marks the dialog's request as started or finished.
    pub fn set_busy(&mut self, busy: bool) {
        match self {
            Self::CreateFolder { submitting, .. }
            | Self::Rename { submitting, .. }
            | Self::CommandDelete { submitting, .. }
            | Self::ArchiveCompress { submitting, .. }
            | Self::ArchiveExtract { submitting, .. }
            | Self::ExternalEditConfirm { submitting, .. } => *submitting = busy,
            Self::Delete { previewing, .. } => *previewing = busy,
            Self::Permissions { applying, .. } => *applying = busy,
            Self::None | Self::Conflict { .. } | Self::OpenWith(_) | Self::RemoteFileEdit(_) => {}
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

    /// The archive name the compress prompt would make, or an empty string.
    pub fn archive_name(&self) -> &str {
        match self {
            Self::ArchiveCompress { name, .. } => name,
            _ => "",
        }
    }

    /// Replaces the compress prompt's archive name.
    pub fn set_archive_name(&mut self, name: &str) {
        if let Self::ArchiveCompress { name: held, .. } = self {
            *held = name.to_owned();
        }
    }

    /// The format the compress prompt would make the archive in.
    pub fn archive_format(&self) -> Option<ArchiveFormat> {
        match self {
            Self::ArchiveCompress { format, .. } => Some(*format),
            _ => None,
        }
    }

    /// Switches the compress prompt to `format`, renaming the archive when its
    /// name still carries the previous format's suffix.
    pub fn set_archive_format(&mut self, format: ArchiveFormat) {
        if let Self::ArchiveCompress {
            name, format: held, ..
        } = self
        {
            *name = with_archive_extension(name, *held, format);
            *held = format;
        }
    }

    /// The folder the extract prompt would unpack into, or an empty string.
    pub fn extract_destination(&self) -> &str {
        match self {
            Self::ArchiveExtract { destination, .. } => destination,
            _ => "",
        }
    }

    /// Replaces the extract prompt's destination folder.
    pub fn set_extract_destination(&mut self, destination: &str) {
        if let Self::ArchiveExtract {
            destination: held, ..
        } = self
        {
            *held = destination.to_owned();
        }
    }

    /// Whether the extract prompt would replace existing files.
    pub fn extract_overwrite(&self) -> bool {
        match self {
            Self::ArchiveExtract { overwrite, .. } => *overwrite,
            _ => false,
        }
    }

    /// Sets or clears the extract prompt's replace rule.
    pub fn set_extract_overwrite(&mut self, overwrite: bool) {
        if let Self::ArchiveExtract {
            overwrite: held, ..
        } = self
        {
            *held = overwrite;
        }
    }

    /// The Open With list on screen, if that is the dialog.
    pub fn open_with_state(&self) -> Option<&OpenWithDialogState> {
        match self {
            Self::OpenWith(dialog) => Some(dialog),
            _ => None,
        }
    }

    /// Whether the Open With list would remember the chosen program as the
    /// external editor.
    pub fn open_with_use_as_editor(&self) -> bool {
        self.open_with_state()
            .is_some_and(|dialog| dialog.use_as_editor)
    }

    /// Sets or clears the Open With list's editor choice.
    pub fn set_open_with_use_as_editor(&mut self, use_as_editor: bool) {
        if let Self::OpenWith(dialog) = self {
            dialog.use_as_editor = use_as_editor;
        }
    }

    /// The question the external-edit confirmation asks, if that is the
    /// dialog.
    pub fn external_confirm_kind(&self) -> Option<&ExternalEditConfirmKind> {
        match self {
            Self::ExternalEditConfirm { kind, .. } => Some(kind),
            _ => None,
        }
    }

    /// The built-in editor's state, if that is the dialog.
    pub fn remote_edit(&self) -> Option<&RemoteFileEditState> {
        match self {
            Self::RemoteFileEdit(edit) => Some(edit),
            _ => None,
        }
    }

    /// The built-in editor's state for changes, if that is the dialog.
    pub fn remote_edit_mut(&mut self) -> Option<&mut RemoteFileEditState> {
        match self {
            Self::RemoteFileEdit(edit) => Some(edit),
            _ => None,
        }
    }

    /// Replaces the built-in editor's text, as typing does.
    pub fn set_remote_edit_content(&mut self, content: String) {
        if let Self::RemoteFileEdit(edit) = self {
            edit.set_content(content);
        }
    }
}
