//! Reading the theme file a picked path names.
//!
//! The platform's file dialog answers on the UI thread, but the file itself is
//! read on a worker thread: a Windows Terminal `settings.json` can be several
//! hundred kilobytes, and the dialog must not stall while it is read. The
//! reader is behind [`ThemeFilePicker`] so a test can answer a pick without
//! touching the disk, the way the local shell picker does.

use std::path::Path;
use std::sync::Arc;

/// The largest theme file the importer reads; anything bigger is refused
/// before it is loaded.
pub(crate) const MAX_THEME_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Reads one selected theme file.
pub(crate) type ThemeFileReader = Arc<dyn Fn(&Path) -> Result<String, String> + Send + Sync>;

/// The file dialog's answer reader.
#[derive(Clone)]
pub(crate) struct ThemeFilePicker {
    reader: ThemeFileReader,
}

impl ThemeFilePicker {
    /// The picker that reads the file the platform dialog returns.
    pub(crate) fn system() -> Self {
        Self {
            reader: Arc::new(read_theme_file),
        }
    }

    /// A picker whose reading a test controls.
    #[cfg(test)]
    pub(crate) fn with_reader(reader: ThemeFileReader) -> Self {
        Self { reader }
    }

    /// Reads one file through the seam.
    pub(crate) fn read(&self, path: &Path) -> Result<String, String> {
        (self.reader)(path)
    }
}

/// The scheme-name fallback for a picked file: its name without the directory.
pub(crate) fn fallback_file_name(path: &Path) -> Option<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

/// Reads `path` as UTF-8 text, refusing a file that is too large.
pub(crate) fn read_theme_file(path: &Path) -> Result<String, String> {
    let metadata = std::fs::metadata(path).map_err(|error| unreadable(path, &error))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a file.", path.display()));
    }
    if metadata.len() > MAX_THEME_FILE_BYTES {
        return Err(format!(
            "{} is larger than {} MiB.",
            path.display(),
            MAX_THEME_FILE_BYTES / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|error| unreadable(path, &error))?;
    String::from_utf8(bytes).map_err(|_| format!("{} is not UTF-8 text.", path.display()))
}

fn unreadable(path: &Path, error: &std::io::Error) -> String {
    format!("Could not read {}: {error}", path.display())
}
