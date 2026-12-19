//! Downloading folders, and several remote paths as one transfer.

use crate::events::sftp::SftpEvent;
use crate::events::{AppEvent, EventSink};
use crate::sftp::internal::api::conflict;
use crate::sftp::internal::api::conflict::CandidateDecision;
use crate::sftp::internal::api::conflict::SourceStat;
use crate::sftp::internal::api::download::is_cancelled;
use crate::sftp::internal::api::download::transfer_options;
use crate::sftp::internal::api::download::transfer_outcome;
use crate::sftp::internal::connection::map_sftp_error;
use crate::sftp::internal::transfer;
use crate::sftp::internal::transfer::ProgressSink;
use crate::sftp::internal::transfer::RemoteChannels;
use crate::sftp::internal::transfer::TransferProgress;
use crate::sftp::internal::types::TransferCancelMap;
use russh_sftp::client::SftpSession;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::events::sftp::download::{DownloadBatchCompleteEvent, DownloadProgressEvent};
use crate::sftp::conflict::ConflictPolicy;
use tokio::sync::watch;

/// Where a remote file should land locally under `policy`, or `None` to
/// skip it.
///
/// `skip_existing` is set by a directory-download retry, so files an earlier
/// attempt already finished are passed over instead of fetched again (see
/// [`conflict::decide_candidate`]).
pub(super) async fn resolve_download_target(
    local_path: &Path,
    item: &DirectoryDownloadItem,
    policy: ConflictPolicy,
    skip_existing: bool,
) -> Result<Option<PathBuf>, String> {
    // The historical behaviour needs no stat at all.
    if policy == ConflictPolicy::Overwrite && !skip_existing {
        return Ok(Some(local_path.to_path_buf()));
    }

    let source = SourceStat {
        size: item.size,
        mtime: item.mtime,
    };
    let local_dir = local_path.parent().unwrap_or_else(|| Path::new(""));

    for attempt in 0..=conflict::MAX_RENAME_ATTEMPTS {
        let candidate = if attempt == 0 {
            local_path.to_path_buf()
        } else {
            local_dir.join(conflict::candidate_file_name(&item.file_name, attempt))
        };
        let target = conflict::local_target_stat(&candidate).await;
        match conflict::decide_candidate(policy, source, target, skip_existing) {
            CandidateDecision::Use => return Ok(Some(candidate)),
            CandidateDecision::Skip => return Ok(None),
            CandidateDecision::NextName => {}
        }
    }

    Err(format!(
        "No free name left for '{}' in '{}'",
        item.file_name,
        local_dir.display()
    ))
}

pub(super) struct DirectoryDownloadItem {
    pub(super) remote_path: String,
    pub(super) relative_path: PathBuf,
    pub(super) file_name: String,
    pub(super) size: u64,
    pub(super) mtime: Option<i64>,
}

pub(super) struct DirectoryDownloadPlan {
    pub(super) directories: Vec<PathBuf>,
    pub(super) files: Vec<DirectoryDownloadItem>,
    pub(super) total_size: u64,
}

pub(super) fn remote_basename(path: &str) -> Result<String, String> {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|name| !name.is_empty() && *name != "." && *name != "..")
        .map(ToString::to_string)
        .ok_or_else(|| format!("Failed to determine the name of remote path '{path}'"))
}

fn push_local_path_component(path: &mut PathBuf, component: &str) -> Result<(), String> {
    if component.is_empty()
        || component == "."
        || component == ".."
        || component.contains('/')
        || component.contains('\\')
    {
        return Err(format!("Unsupported remote path component '{component}'"));
    }

    path.push(component);
    Ok(())
}

/// Plans one download of every remote root into the same local folder: a
/// folder brings its whole tree, a file just itself.
pub(super) async fn collect_download_plan(
    sftp: &SftpSession,
    remote_roots: &[String],
) -> Result<DirectoryDownloadPlan, String> {
    let mut plan = DirectoryDownloadPlan {
        directories: Vec::new(),
        files: Vec::new(),
        total_size: 0,
    };

    for remote_root in remote_roots {
        let root_name = remote_basename(remote_root)?;
        let metadata = sftp.metadata(remote_root).await.map_err(map_sftp_error)?;
        if metadata.is_dir() {
            collect_directory_download_plan(sftp, remote_root, &root_name, &mut plan).await?;
        } else {
            let size = metadata.size.unwrap_or(0);
            plan.total_size = plan.total_size.saturating_add(size);
            plan.files.push(DirectoryDownloadItem {
                remote_path: remote_root.clone(),
                relative_path: PathBuf::from(&root_name),
                file_name: root_name,
                size,
                mtime: metadata.mtime.map(|mtime| mtime as i64),
            });
        }
    }

    Ok(plan)
}

async fn collect_directory_download_plan(
    sftp: &SftpSession,
    remote_root: &str,
    root_name: &str,
    plan: &mut DirectoryDownloadPlan,
) -> Result<(), String> {
    let DirectoryDownloadPlan {
        directories,
        files,
        total_size,
    } = plan;
    let mut stack = vec![(remote_root.to_string(), PathBuf::from(root_name))];

    while let Some((remote_dir, relative_dir)) = stack.pop() {
        directories.push(relative_dir.clone());

        let entries = sftp.read_dir(&remote_dir).await.map_err(map_sftp_error)?;
        for entry in entries {
            let name = entry.file_name();
            let metadata = entry.metadata();
            let remote_path = crate::sftp::internal::paths::join_remote_path(&remote_dir, &name);
            let mut relative_path = relative_dir.clone();
            push_local_path_component(&mut relative_path, &name)?;

            if metadata.is_dir() {
                stack.push((remote_path, relative_path));
            } else {
                let size = metadata.size.unwrap_or(0);
                *total_size = total_size.saturating_add(size);
                files.push(DirectoryDownloadItem {
                    remote_path,
                    relative_path,
                    file_name: name,
                    size,
                    mtime: metadata.mtime.map(|mtime| mtime as i64),
                });
            }
        }
    }

    Ok(())
}

/// Where a download reports: the tab's events and the transfer cancel map.
#[derive(Clone, Copy)]
pub(super) struct DownloadTarget<'a> {
    pub events: &'a Arc<dyn EventSink>,
    pub tab_id: &'a str,
    pub cancel_map: &'a TransferCancelMap,
}

/// What to download into a local directory, and how to treat files that
/// already exist there.
pub(super) struct DirectoryDownloadRequest<'a> {
    pub transfer_id: &'a str,
    pub remote_paths: &'a [String],
    pub local_parent_path: &'a str,
    pub skip_existing: Option<bool>,
    pub policy: ConflictPolicy,
}

/// Where one file of a batch sits in the batch's aggregate progress.
#[derive(Clone, Copy)]
pub(super) struct BatchProgress<'a> {
    pub batch_transfer_id: &'a str,
    pub total_size: u64,
    pub aggregate_base: u64,
    /// Bytes already on disk before this item started (earlier skipped files
    /// plus resumed bytes of earlier files). Reported as part of the aggregate
    /// event's `resumed_from` so the UI measures throughput from the bytes
    /// this run actually fetched.
    pub existing_base: u64,
}

/// Registers `item_id` as a child of the running `batch_id` batch.
///
/// The child shares the batch's cancellation channel instead of owning one, so
/// a batch cancel reaches a running child immediately and a child cancel stops
/// the batch.
pub(super) async fn register_download_child(
    cancel_map: &TransferCancelMap,
    batch_id: &str,
    item_id: &str,
) -> Result<(), String> {
    let mut map = cancel_map.write().await;
    let parent = match map.get(batch_id) {
        Some(parent) if !parent.is_closed() => parent.clone(),
        Some(_) => return Err(format!("Download batch '{batch_id}' is no longer running")),
        None => return Err(format!("Download batch '{batch_id}' is not registered")),
    };
    map.insert(item_id.to_string(), parent);
    Ok(())
}

pub(super) async fn download_file_into_directory(
    target: DownloadTarget<'_>,
    channels: RemoteChannels,
    cancel_rx: watch::Receiver<bool>,
    batch: BatchProgress<'_>,
    item_transfer_id: &str,
    item: &DirectoryDownloadItem,
    local_path: &Path,
) -> Result<u64, String> {
    let DownloadTarget { events, tab_id, .. } = target;
    let BatchProgress {
        batch_transfer_id,
        total_size,
        aggregate_base,
        existing_base,
    } = batch;

    let events_for_progress = events.clone();
    let tab_id_for_progress = tab_id.to_string();
    let item_transfer_id_for_progress = item_transfer_id.to_string();
    let batch_transfer_id_for_progress = batch_transfer_id.to_string();
    let local_path_for_progress = local_path.display().to_string();
    let remote_path_for_progress = item.remote_path.clone();
    let item_size = item.size;
    let progress: ProgressSink = Arc::new(move |update: TransferProgress| {
        let item_progress = if item_size > 0 {
            ((update.transferred as f64 / item_size as f64) * 100.0).min(100.0) as u32
        } else {
            100
        };
        let _ = events_for_progress.emit(AppEvent::Sftp(SftpEvent::DownloadProgress {
            tab_id: tab_id_for_progress.to_string(),
            payload: DownloadProgressEvent {
                transfer_id: item_transfer_id_for_progress.clone(),
                local_path: local_path_for_progress.clone(),
                remote_path: remote_path_for_progress.clone(),
                transferred: update.transferred,
                total: item_size,
                progress: item_progress,
                resumed_from: update.resumed_from,
                parallelism: update.parallelism as u32,
                completed_chunks: update.completed_chunks,
                chunk_count: update.chunk_count,
            },
        }));

        let aggregate = aggregate_base.saturating_add(update.transferred);
        let aggregate_progress = if total_size > 0 {
            ((aggregate as f64 / total_size as f64) * 100.0).min(100.0) as u32
        } else {
            0
        };
        let _ = events_for_progress.emit(AppEvent::Sftp(SftpEvent::DownloadProgress {
            tab_id: tab_id_for_progress.to_string(),
            payload: DownloadProgressEvent {
                transfer_id: batch_transfer_id_for_progress.clone(),
                local_path: local_path_for_progress.clone(),
                remote_path: remote_path_for_progress.clone(),
                transferred: aggregate,
                total: total_size,
                progress: aggregate_progress,
                // Skipped bytes and this item's resumed bytes moved nothing in
                // this run; the UI derives the batch's throughput from
                // `transferred - resumed_from`.
                resumed_from: existing_base.saturating_add(update.resumed_from),
                parallelism: update.parallelism as u32,
                completed_chunks: update.completed_chunks,
                chunk_count: update.chunk_count,
            },
        }));
    });

    if *cancel_rx.borrow() {
        return Err("Download cancelled by user".to_string());
    }

    let destination = local_path.to_string_lossy().into_owned();
    let result = transfer::owner::run_owned(
        transfer::TransferDirection::Download,
        None,
        tab_id,
        item_transfer_id,
        &destination,
        cancel_rx.clone(),
        transfer::download_file(
            channels,
            local_path.to_path_buf(),
            item.remote_path.clone(),
            transfer_options(),
            cancel_rx,
            progress,
        ),
    )
    .await;

    // The item's resumed bytes are handed back so the caller can keep the
    // aggregate speed honest: they were already on disk before this run.
    transfer_outcome(result).map(|outcome| outcome.resumed_from)
}

pub(super) async fn download_directory_with_progress(
    target: DownloadTarget<'_>,
    sftp: &SftpSession,
    channels: &RemoteChannels,
    request: DirectoryDownloadRequest<'_>,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    let DownloadTarget { events, tab_id, .. } = target;
    let DirectoryDownloadRequest {
        transfer_id,
        remote_paths,
        local_parent_path,
        skip_existing,
        policy,
    } = request;

    let mut final_transferred = 0u64;
    let mut final_total = 0u64;
    // Bytes of files this run skipped because the local copy was already
    // current: tracked across the loop so the batch-complete event can report
    // them even when the run is cancelled partway.
    let mut counts = super::items::DownloadCounts::default();
    // Bytes of files this run resumed from a previous partial attempt: like
    // the skipped ones they are part of the final size but moved no bytes.

    let result = async {
        let plan = collect_download_plan(sftp, remote_paths).await?;
        final_total = plan.total_size;
        let local_parent = PathBuf::from(local_parent_path);

        for directory in &plan.directories {
            if is_cancelled(&mut cancel_rx) {
                return Err("Download cancelled by user".to_string());
            }

            let local_dir = local_parent.join(directory);
            tokio::fs::create_dir_all(&local_dir).await.map_err(|err| {
                format!(
                    "Failed to create local directory '{}': {err}",
                    local_dir.display()
                )
            })?;
        }

        for item in &plan.files {
            if is_cancelled(&mut cancel_rx) {
                return Err("Download cancelled by user".to_string());
            }

            super::items::download_item(
                super::items::DownloadItemContext {
                    target,
                    channels,
                    cancel_rx: &cancel_rx,
                    transfer_id,
                    local_parent: &local_parent,
                    policy,
                    skip_existing,
                    total_size: plan.total_size,
                },
                item,
                &mut counts,
            )
            .await?;
        }
        final_transferred = counts.aggregate_transferred;

        let (root_local_path, root_remote_path) = match remote_paths {
            [only] => (local_parent.join(remote_basename(only)?), only.clone()),
            _ => (local_parent.clone(), remote_paths.join(", ")),
        };
        let _ = events.emit(AppEvent::Sftp(SftpEvent::DownloadProgress {
            tab_id: tab_id.to_string(),
            payload: DownloadProgressEvent {
                transfer_id: transfer_id.to_string(),
                local_path: root_local_path.display().to_string(),
                remote_path: root_remote_path,
                transferred: counts.aggregate_transferred,
                total: plan.total_size,
                progress: 100,
                // Same accounting as the aggregate events: everything skipped
                // or resumed is already on disk, only the rest was fetched.
                resumed_from: counts.skipped_bytes.saturating_add(counts.resumed_bytes),
                parallelism: 0,
                completed_chunks: 0,
                chunk_count: 0,
            },
        }));

        Ok(())
    }
    .await;

    let _ = events.emit(AppEvent::Sftp(SftpEvent::DownloadBatchComplete {
        tab_id: tab_id.to_string(),
        payload: DownloadBatchCompleteEvent {
            batch_id: transfer_id.to_string(),
            cancelled: result
                .as_ref()
                .err()
                .map(|error| error.contains("cancelled"))
                .unwrap_or(false),
            error: result.as_ref().err().and_then(|error| {
                if error.contains("cancelled") {
                    None
                } else {
                    Some(error.clone())
                }
            }),
            transferred: final_transferred,
            total: final_total,
            skipped: counts.skipped_bytes,
            resumed: counts.resumed_bytes,
        },
    }));

    result
}

#[cfg(test)]
mod tests;
