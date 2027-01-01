//! The files a drawer keeps open in other programs, and the Open With list
//! that opens them, from `src/components/SftpDrawer/externalEdit.ts`,
//! `useSftpExternalEdits.tsx` and `useSftpOpenWith.ts`.
//!
//! The backend downloads a copy of every such file, watches it, and reports
//! each state change. The drawer turns those reports into the list its menu
//! shows, asks before it uploads over a remote change or stops on unsaved
//! work, and asks before it downloads a very large file at all. The
//! decisions are pure, so they are tested without a server or a dialog.

use serde::Deserialize;

use tterm_core::events::sftp::external::{EditStatus, ExternalEdit};
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::internal::api::external::{OpenIn, OpenWithChoices as CoreOpenWithChoices};

/// Files larger than this are only downloaded to open once the user agrees.
pub const LARGE_EXTERNAL_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Files larger than this download through the transfer list, where their
/// progress shows and they can be cancelled.
pub const SLOW_EXTERNAL_FILE_BYTES: u64 = 1024 * 1024;

/// One application the Open With list offers for a file.
///
/// This mirrors `AppChoice` in the core, which exists there only on macOS and
/// keeps its fields to itself, so the list arrives through the JSON the
/// backend sends.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppChoice {
    /// The name the list shows.
    pub name: String,
    /// The program file that opens the entry.
    pub path: String,
    /// Whether the system opens this kind of file with it anyway.
    pub is_default: bool,
    /// The PNG data URL of its icon, until it is drawn.
    pub icon: Option<String>,
}

/// The programs that could open a file, as the backend lists them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenWithChoices {
    /// The applications macOS offers for the file's kind.
    #[serde(default)]
    pub apps: Vec<AppChoice>,
    /// Whether the system has an Open With dialog of its own.
    pub system_chooser: bool,
}

impl OpenWithChoices {
    /// Reads the core's answer through the JSON it serializes to. `None`
    /// means the answer did not have the shape this window expects.
    pub fn from_core(choices: &CoreOpenWithChoices) -> Option<Self> {
        serde_json::to_value(choices)
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
    }
}

/// Whether any file needs the user's attention: a change that is not on the
/// server.
pub fn needs_attention(edits: &[ExternalEdit]) -> bool {
    edits
        .iter()
        .any(|edit| matches!(edit.status, EditStatus::Modified | EditStatus::Failed))
}

/// Whether the local copy holds changes the server does not have, and so
/// would be lost if the copy were dropped.
pub fn has_local_changes(edit: &ExternalEdit) -> bool {
    edit.status != EditStatus::Synced
}

/// Whether a file of `size` bytes downloads through the transfer list rather
/// than straight to the program that opens it.
pub fn downloads_through_transfers(size: Option<u64>) -> bool {
    size.unwrap_or(0) > SLOW_EXTERNAL_FILE_BYTES
}

/// The question a very large file raises before it is downloaded to open.
pub fn large_file_confirm(
    entry: &SftpDirectoryEntry,
    open_in: OpenIn,
) -> Option<ExternalEditConfirmKind> {
    if entry.size.unwrap_or(0) <= LARGE_EXTERNAL_FILE_BYTES {
        return None;
    }
    Some(ExternalEditConfirmKind::LargeFile {
        entry: entry.clone(),
        open_in,
    })
}

/// The question an upload raises when the remote file changed since it was
/// downloaded.
pub fn remote_changed_confirm(edit: &ExternalEdit) -> ExternalEditConfirmKind {
    ExternalEditConfirmKind::RemoteChanged { edit: edit.clone() }
}

/// The question stopping a file raises when its copy holds changes, or
/// `None` when nothing would be lost.
pub fn stop_confirm(edit: &ExternalEdit) -> Option<ExternalEditConfirmKind> {
    if !has_local_changes(edit) {
        return None;
    }
    Some(ExternalEditConfirmKind::StopUnsaved { edit: edit.clone() })
}

/// What the user is being asked before an external edit goes ahead.
#[derive(Debug, Clone)]
pub enum ExternalEditConfirmKind {
    /// An external editor saved a local copy while automatic upload was off.
    UploadModified { edit: ExternalEdit },
    /// A file too large to download without asking.
    LargeFile {
        /// The entry that would be downloaded.
        entry: SftpDirectoryEntry,
        /// Where it would open.
        open_in: OpenIn,
    },
    /// A local copy whose upload would replace a remote file that changed
    /// since it was downloaded.
    RemoteChanged {
        /// The copy that would be uploaded.
        edit: ExternalEdit,
    },
    /// A local copy with changes that stopping would drop.
    StopUnsaved {
        /// The copy that would be dropped.
        edit: ExternalEdit,
    },
}

/// The Open With list on screen: the file, and the applications for it.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenWithDialogState {
    /// The entry the user is choosing a program for.
    pub entry: SftpDirectoryEntry,
    /// The applications the list offers.
    pub apps: Vec<AppChoice>,
    /// Whether the chosen program becomes the external editor as well. It
    /// starts off, since remembering it is the user's choice.
    pub use_as_editor: bool,
    /// Whether the applications are still being listed.
    pub loading: bool,
    /// Why the applications could not be listed.
    pub error: Option<String>,
}

impl OpenWithDialogState {
    /// Opens the list for `entry`, with nothing in it yet.
    pub fn new(entry: SftpDirectoryEntry) -> Self {
        Self {
            entry,
            apps: Vec::new(),
            use_as_editor: false,
            loading: true,
            error: None,
        }
    }

    /// Shows the applications the system listed for the file.
    pub fn apply_apps(&mut self, apps: Vec<AppChoice>) {
        self.apps = apps;
        self.loading = false;
        self.error = None;
    }

    /// Records why the applications could not be listed.
    pub fn apply_error(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }

    /// Remembers the chosen program as the editor, or stops remembering it.
    pub fn toggle_use_as_editor(&mut self) {
        self.use_as_editor = !self.use_as_editor;
    }

    /// The applications whose icons are not drawn yet, which the system
    /// answers for separately.
    pub fn missing_icon_paths(&self) -> Vec<String> {
        self.apps
            .iter()
            .filter(|app| app.icon.is_none())
            .map(|app| app.path.clone())
            .collect()
    }

    /// Fills in the icons the system drew later, keyed by program file.
    pub fn fill_icons(&mut self, icons: &[(String, Option<String>)]) {
        for app in &mut self.apps {
            if app.icon.is_some() {
                continue;
            }
            if let Some((_, icon)) = icons.iter().find(|(path, _)| *path == app.path) {
                app.icon.clone_from(icon);
            }
        }
    }
}

/// The drawer's files open in other programs, and whether its menu of them
/// is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SftpExternalEditsState {
    /// The open copies, in path order.
    pub edits: Vec<ExternalEdit>,
    /// Whether the files button's menu shows the copies.
    pub menu_open: bool,
}

impl SftpExternalEditsState {
    /// Replaces one copy's state, or adds it, keeping the list in path order.
    pub fn upsert(&mut self, edit: ExternalEdit) {
        self.edits.retain(|existing| existing.id != edit.id);
        self.edits.push(edit);
        self.sort_by_path();
    }

    /// Drops the copy `id` names. `false` means the list did not hold it.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.edits.len();
        self.edits.retain(|existing| existing.id != id);
        self.edits.len() != before
    }

    /// Replaces the whole list, as the answer to a request for it does.
    pub fn replace_all(&mut self, edits: Vec<ExternalEdit>) {
        self.edits = edits;
        self.sort_by_path();
    }

    /// Whether any copy needs attention: a change that is not on the server.
    pub fn needs_attention(&self) -> bool {
        needs_attention(&self.edits)
    }

    /// The copy `id` names, when the list holds it.
    pub fn find(&self, id: &str) -> Option<&ExternalEdit> {
        self.edits.iter().find(|edit| edit.id == id)
    }

    /// Shows or hides the menu of copies.
    pub fn toggle_menu(&mut self) {
        self.menu_open = !self.menu_open;
    }

    /// Keeps the list in the order the backend reports it, so a save does not
    /// move its row.
    fn sort_by_path(&mut self) {
        self.edits
            .sort_by(|left, right| left.remote_path.cmp(&right.remote_path));
    }
}
