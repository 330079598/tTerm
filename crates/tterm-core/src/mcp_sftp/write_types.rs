//! Public request and outcome types of the MCP SFTP write operations.

use serde::{Deserialize, Serialize};

/// The remote state captured before approval and re-checked before writing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpWriteBaseline {
    /// Whether the path existed when the preview was prepared.
    pub exists: bool,
    /// The existing file size in bytes.
    pub size: u64,
    /// The existing modification time in Unix seconds.
    pub modified_at: Option<u64>,
}

/// Result of preparing a write preview before approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpPrepareWriteOutcome {
    /// The trimmed remote path.
    pub path: String,
    /// The baseline to re-check before writing.
    pub baseline: SftpWriteBaseline,
    /// Existing text when the target is a previewable regular text file.
    pub previous_text: Option<String>,
}

/// Input for one `sftp_write` commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpWriteInput {
    /// The trimmed remote file path.
    pub path: String,
    /// The new text content.
    pub content: String,
    /// Whether an existing path must be refused.
    pub create_only: bool,
    /// The expected modification time when the file exists.
    pub expected_mtime: Option<u64>,
    /// The baseline captured during preview.
    pub baseline: SftpWriteBaseline,
}

/// Result of writing one remote text file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpWriteOutcome {
    /// The written path.
    pub path: String,
    /// How many content bytes were written.
    pub bytes_written: u64,
    /// Whether a new file was created.
    pub created: bool,
    /// The resulting file size in bytes.
    pub size: u64,
    /// The resulting modification time in Unix seconds.
    pub modified_at: Option<u64>,
}

/// Result of creating one remote directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpMkdirOutcome {
    /// The created directory path.
    pub path: String,
}

/// Result of removing one file or empty directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRemoveOutcome {
    /// The removed path.
    pub path: String,
}

/// Result of renaming or moving one path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpRenameOutcome {
    /// The original path.
    pub source: String,
    /// The new path.
    pub destination: String,
}
