//! The built-in remote file editor's state, from
//! `src/components/RemoteFileEditor.tsx`.
//!
//! The editor loads a remote text file, keeps the content the server last
//! sent so it can tell an unsaved change from a saved one, and saves over
//! the version it loaded, which is how the server notices that someone else
//! changed the file first. Every transition is pure and lives here.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use tterm_core::sftp::internal::api::edit::{
    SftpEditBaseline, SftpEditableFile, SftpSaveEditedFileResult,
};

/// The answer a load gave could not be read as a file the editor shows.
const UNREADABLE_FILE: &str =
    "The remote file could not be read: the answer was not one this editor understands.";

/// The answer a save gave could not be read as a version of the file.
const UNREADABLE_SAVE: &str =
    "The save could not be confirmed: the answer was not one this editor understands.";

/// A file the backend loaded, as the editor keeps it.
///
/// The core's `SftpEditableFile` keeps its fields to itself, so the editor
/// reads the same values through the JSON it serializes to.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedRemoteFile {
    /// The remote file's path, as the server normalized it.
    pub path: String,
    /// The file's own name, without its folder.
    pub file_name: String,
    /// The text the editor shows and saves.
    pub content: String,
    /// When the server last changed the file, in milliseconds.
    pub modified_at: Option<i64>,
    /// The file's size in bytes, which with the time detects a remote change.
    pub size: u64,
}

/// The version of the file a save wrote, which the next save is made over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFileVersion {
    /// When the server last changed the file, in milliseconds.
    pub modified_at: Option<i64>,
    /// The file's size in bytes.
    pub size: u64,
}

/// The highlight language an editor is opened with, judged by the file's
/// suffix, the way the WebView's `CodeMirrorEditor` judges it. An unknown or
/// absent suffix leaves the text unhighlighted.
pub fn language_for(file_name: &str) -> &'static str {
    let lower = file_name.to_lowercase();
    let Some((_, extension)) = lower.rsplit_once('.') else {
        return "";
    };
    match extension {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "py" => "python",
        "md" | "markdown" => "markdown",
        "html" | "htm" | "xml" => "html",
        "css" | "scss" | "sass" | "less" => "css",
        _ => "",
    }
}

/// What the editor's status line says about its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteFileEditStatus {
    /// The file is still being read.
    Loading,
    /// The content is on its way to the server.
    Saving,
    /// The content has changes the server does not have.
    Dirty,
    /// The content matches the server.
    Saved,
}

/// One remote file open in the built-in editor.
#[derive(Clone)]
pub struct RemoteFileEditState {
    /// The file's path on the server.
    pub path: String,
    /// The file's own name, without its folder.
    pub file_name: String,
    /// The text the editor shows.
    pub content: String,
    /// The text the server last confirmed, which a change is measured from.
    pub saved_content: String,
    /// The version the file was loaded from, which a save is made over.
    pub baseline: Option<SftpEditBaseline>,
    /// Whether the file is being read.
    pub loading: bool,
    /// Whether the content is being written.
    pub saving: bool,
    /// Why the last load or save failed.
    pub error: Option<String>,
    /// Whether the file is read and saved as root, through sudo.
    pub as_root: bool,
    /// Whether closing the tab asked about changes that are not saved yet.
    pub confirm_close: bool,
    /// The content a save under way sent, which is what the server will hold
    /// when it answers, whatever the user typed meanwhile.
    sent_content: Option<String>,
}

impl RemoteFileEditState {
    /// An editor that is about to load `path` into a tab titled `file_name`.
    pub fn loading(path: String, file_name: String, as_root: bool) -> Self {
        Self {
            path,
            file_name,
            content: String::new(),
            saved_content: String::new(),
            baseline: None,
            loading: true,
            saving: false,
            error: None,
            as_root,
            confirm_close: false,
            sent_content: None,
        }
    }

    /// What the status line says, in the order the WebView chooses it.
    pub fn status(&self) -> RemoteFileEditStatus {
        if self.saving {
            RemoteFileEditStatus::Saving
        } else if self.loading {
            RemoteFileEditStatus::Loading
        } else if self.is_dirty() {
            RemoteFileEditStatus::Dirty
        } else {
            RemoteFileEditStatus::Saved
        }
    }

    /// Takes the file the backend loaded: its content becomes what the
    /// server holds, and the version it came from becomes the baseline.
    pub fn apply_loaded(&mut self, file: SftpEditableFile) {
        match read_answer(&file) {
            Some(loaded) => self.apply_loaded_file(loaded),
            None => self.apply_load_error(UNREADABLE_FILE.to_owned()),
        }
    }

    /// Takes a loaded file already read into this state's own fields.
    pub fn apply_loaded_file(&mut self, file: LoadedRemoteFile) {
        self.path = file.path;
        self.file_name = file.file_name;
        self.content.clone_from(&file.content);
        self.saved_content = file.content;
        let version = SavedFileVersion {
            modified_at: file.modified_at,
            size: file.size,
        };
        self.baseline = baseline_from(version);
        self.loading = false;
        self.saving = false;
        self.error = None;
        self.confirm_close = false;
        self.sent_content = None;
    }

    /// Records why the file could not be read. What the editor showed stays,
    /// so a reload that fails does not throw the user's text away.
    pub fn apply_load_error(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
    }

    /// Replaces the content, as typing does.
    pub fn set_content(&mut self, content: String) {
        self.content = content;
    }

    /// Whether the content has changes the server does not have.
    pub fn is_dirty(&self) -> bool {
        self.content != self.saved_content
    }

    /// Starts a save and answers the version to save over. `None` means the
    /// editor may not save: no version has loaded yet, or one is on its way.
    pub fn begin_save(&mut self) -> Option<SftpEditBaseline> {
        if self.loading || self.saving {
            return None;
        }
        let baseline = self.baseline.clone()?;
        self.saving = true;
        self.error = None;
        self.sent_content = Some(self.content.clone());
        Some(baseline)
    }

    /// Takes the version a save wrote: what it sent becomes what the server
    /// holds, and the new version becomes the baseline.
    pub fn apply_saved(&mut self, result: SftpSaveEditedFileResult) {
        match read_answer(&result) {
            Some(version) => self.apply_saved_version(version),
            None => self.apply_save_error(UNREADABLE_SAVE.to_owned()),
        }
    }

    /// Takes a written version already read into this state's own fields.
    pub fn apply_saved_version(&mut self, version: SavedFileVersion) {
        self.saved_content = self
            .sent_content
            .take()
            .unwrap_or_else(|| self.content.clone());
        if let Some(baseline) = baseline_from(version) {
            self.baseline = Some(baseline);
        }
        self.saving = false;
        self.error = None;
    }

    /// Records why a save failed. The changes stay unsaved, so the next save
    /// sends them again.
    pub fn apply_save_error(&mut self, error: String) {
        self.saving = false;
        self.error = Some(error);
        self.sent_content = None;
    }

    /// Asks to close the tab: `true` when it may go, `false` when the
    /// unsaved changes raised the question [`Self::cancel_close`] drops.
    pub fn request_close(&mut self) -> bool {
        if !self.is_dirty() {
            return true;
        }
        self.confirm_close = true;
        false
    }

    /// Drops the question a close raised, so the tab and its changes stay.
    pub fn cancel_close(&mut self) {
        self.confirm_close = false;
    }
}

/// Reads an answer the backend serialized into this state's own fields, or
/// `None` when it did not have the shape the editor expects.
fn read_answer<T, R>(answer: &T) -> Option<R>
where
    T: Serialize,
    R: DeserializeOwned,
{
    serde_json::to_value(answer)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
}

/// Builds the baseline a save is made over. The core keeps its fields to
/// itself, so the version reaches it through the JSON the backend sends.
fn baseline_from(version: SavedFileVersion) -> Option<SftpEditBaseline> {
    serde_json::from_value(serde_json::json!({
        "modifiedAt": version.modified_at,
        "size": version.size,
    }))
    .ok()
}

#[cfg(test)]
mod tests {
    use super::language_for;

    #[test]
    fn the_editor_opens_files_in_the_language_their_suffix_names() {
        assert_eq!(language_for("main.rs"), "rust");
        assert_eq!(language_for("App.TSX"), "typescript");
        assert_eq!(language_for("index.jsx"), "javascript");
        assert_eq!(language_for("package.json"), "json");
        assert_eq!(language_for("Cargo.toml"), "toml");
        assert_eq!(language_for("compose.yml"), "yaml");
        assert_eq!(language_for("deploy.zsh"), "bash");
        assert_eq!(language_for("README.md"), "markdown");
    }

    #[test]
    fn the_editor_highlights_every_suffix_the_web_view_does() {
        assert_eq!(language_for("tsconfig.jsonc"), "json");
        assert_eq!(language_for("layout.html"), "html");
        assert_eq!(language_for("view.htm"), "html");
        assert_eq!(language_for("page.xml"), "html");
        assert_eq!(language_for("site.css"), "css");
        assert_eq!(language_for("theme.scss"), "css");
        assert_eq!(language_for("theme.sass"), "css");
        assert_eq!(language_for("theme.less"), "css");
    }

    #[test]
    fn a_suffix_is_read_regardless_of_its_case() {
        assert_eq!(language_for("page.XML"), "html");
        assert_eq!(language_for("theme.SCSS"), "css");
        assert_eq!(language_for("theme.LESS"), "css");
    }

    #[test]
    fn a_name_without_a_known_suffix_stays_unhighlighted() {
        assert_eq!(language_for("Makefile"), "");
        assert_eq!(language_for("notes.txt"), "");
        assert_eq!(language_for(".bashrc"), "");
    }
}
