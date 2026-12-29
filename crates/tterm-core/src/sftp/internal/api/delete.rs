use crate::config::limits::{
    DEFAULT_SFTP_DELETE_COMMAND_THRESHOLD, SFTP_DELETE_COMMAND_THRESHOLD_RANGE,
};
use crate::events::sftp::SftpEvent;
use crate::events::sftp::delete::{DeleteBatchCompleteEvent, DeleteMethod, DeleteProgressEvent};
use crate::events::{AppEvent, EventSink};
use crate::sftp::internal::connection::map_sftp_error;
use crate::sftp::internal::exec::shell_quote;
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
/// One selected entry to delete.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteEntryRequest {
    /// The remote path to remove, which may sit below the listing on screen.
    pub path: String,
    /// The entry's own name, as the table shows it.
    pub name: String,
    /// Whether the path is a folder and must be removed recursively.
    pub is_dir: bool,
}

/// How a deletion batch removes the entries it was given.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOptions {
    /// The remote command to run when command deletion is chosen.
    pub command: Option<String>,
    /// Whether the batch runs `command` instead of deleting over SFTP.
    pub use_command_delete: bool,
}

/// What a deletion would remove, before the user confirms it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePreviewResult {
    /// The command a command deletion would run.
    pub command: String,
    /// Whether the tree is large enough that the UI should offer the command.
    pub should_prompt_for_command: bool,
    /// Folders counted by the bounded pre-scan, including selected roots.
    pub total_directories: usize,
    /// Files and folders counted by the bounded pre-scan.
    pub total_entries: usize,
    /// Files counted by the bounded pre-scan.
    pub total_files: usize,
    /// The pre-scan reached its limit, so the totals may be incomplete.
    pub total_truncated: bool,
}

/// The id a started deletion batch reports its progress under.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteBatchStartResult {
    /// Correlates the start, progress and completion events of the batch.
    pub batch_id: String,
}

/// Counts gathered by the bounded pre-scan that the preview and the batch share.
#[derive(Default)]
pub(crate) struct DeleteStats {
    directories: usize,
    entries: usize,
    files: usize,
    truncated: bool,
}

#[derive(Default)]
struct DeleteProgress {
    deleted_directories: usize,
    deleted_files: usize,
    failed: usize,
}

struct DeletePlan {
    method: DeleteMethod,
    stats: DeleteStats,
}

/// The configured delete queue size, kept within the range settings accepts.
pub(crate) fn clamp_delete_command_threshold(value: u32) -> usize {
    value.clamp(
        *SFTP_DELETE_COMMAND_THRESHOLD_RANGE.start(),
        *SFTP_DELETE_COMMAND_THRESHOLD_RANGE.end(),
    ) as usize
}

/// How many entries the bounded pre-scan counts before it stops. One past the
/// threshold tells whether the tree grew beyond it.
pub(crate) fn delete_stats_limit(threshold: usize) -> usize {
    threshold.saturating_add(1)
}

/// Whether the tree is large enough that one recursive command saves work.
pub(crate) fn should_prompt_for_delete_command(stats: &DeleteStats, threshold: usize) -> bool {
    stats.truncated || stats.entries > threshold
}

/// The queue size that switches a delete to one recursive command: the
/// configured value, or the default when the config cannot be read.
pub fn resolve_delete_command_threshold() -> usize {
    let value = crate::config::load_config_file()
        .ok()
        .map(|config| config.sftp_delete_command_threshold)
        .unwrap_or(DEFAULT_SFTP_DELETE_COMMAND_THRESHOLD);
    clamp_delete_command_threshold(value)
}

fn next_delete_batch_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn should_emit_delete_progress(progress: &DeleteProgress) -> bool {
    let total = progress.deleted_directories + progress.deleted_files + progress.failed;
    total == 0 || total.is_multiple_of(25)
}

fn add_delete_entry_stats(stats: &mut DeleteStats, is_dir: bool) {
    if is_dir {
        stats.directories += 1;
    } else {
        stats.files += 1;
    }
    stats.entries += 1;
}

pub(crate) fn is_dangerous_delete_path(path: &str) -> bool {
    let normalized = crate::sftp::internal::paths::normalize_remote_path(path);
    normalized.is_empty() || normalized == "/" || normalized == "." || normalized == ".."
}

fn command_delete_script(paths: &[String]) -> String {
    let quoted_paths = paths
        .iter()
        .map(|path| shell_quote(path))
        .collect::<Vec<_>>()
        .join(" ");

    format!("rm -rf -- {quoted_paths}")
}

fn build_delete_complete_event(
    batch_id: String,
    method: DeleteMethod,
    stats: &DeleteStats,
    progress: &DeleteProgress,
    cancelled: bool,
    error: Option<String>,
) -> DeleteBatchCompleteEvent {
    DeleteBatchCompleteEvent {
        batch_id,
        cancelled,
        deleted_directories: progress.deleted_directories,
        deleted_files: progress.deleted_files,
        error,
        failed: progress.failed,
        method,
        total_directories: stats.directories,
        total_entries: stats.entries,
        total_files: stats.files,
        total_truncated: stats.truncated,
    }
}

fn emit_delete_progress(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    batch_id: &str,
    method: DeleteMethod,
    stats: &DeleteStats,
    progress: &DeleteProgress,
    current_path: String,
) {
    let _ = events.emit(AppEvent::Sftp(SftpEvent::DeleteProgress {
        tab_id: tab_id.to_string(),
        payload: DeleteProgressEvent {
            batch_id: batch_id.to_string(),
            current_path,
            deleted_directories: progress.deleted_directories,
            deleted_files: progress.deleted_files,
            failed: progress.failed,
            method,
            total_directories: stats.directories,
            total_entries: stats.entries,
            total_files: stats.files,
            total_truncated: stats.truncated,
        },
    }));
}

fn collect_delete_stats<'a>(
    sftp: &'a SftpSession,
    path: String,
    is_dir: bool,
    stats: &'a mut DeleteStats,
    limit: usize,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
    Box::pin(async move {
        if stats.truncated {
            return Ok(());
        }

        add_delete_entry_stats(stats, is_dir);
        if stats.entries >= limit {
            stats.truncated = true;
            return Ok(());
        }

        if !is_dir {
            return Ok(());
        }

        let entries = sftp.read_dir(&path).await.map_err(map_sftp_error)?;
        for entry in entries {
            let name = entry.file_name();
            let entry_path = crate::sftp::internal::paths::join_remote_path(&path, &name);
            collect_delete_stats(sftp, entry_path, entry.metadata().is_dir(), stats, limit).await?;
            if stats.truncated {
                break;
            }
        }

        Ok(())
    })
}

mod batch;
pub mod operations;

#[cfg(test)]
mod container_tests;
