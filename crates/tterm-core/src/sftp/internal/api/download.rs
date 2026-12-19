pub mod operations;
use crate::events::sftp::SftpEvent;
use crate::events::{AppEvent, EventSink};
mod items;
use crate::events::sftp::download::DownloadProgressEvent;
use crate::sftp::internal::transfer;
use crate::sftp::internal::transfer::ProgressSink;
use crate::sftp::internal::transfer::RemoteChannels;
use crate::sftp::internal::transfer::TransferError;
use crate::sftp::internal::transfer::TransferOptions;
use crate::sftp::internal::transfer::TransferProgress;
use crate::sftp::internal::types::TransferCancelMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

mod directory;

fn is_cancelled(cancel_rx: &mut watch::Receiver<bool>) -> bool {
    *cancel_rx.borrow_and_update()
}

fn next_transfer_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn transfer_options() -> TransferOptions {
    TransferOptions {
        parallelism: crate::sftp::internal::api::resolve_transfer_parallelism(),
        chunk_size: transfer::DEFAULT_CHUNK_SIZE,
        progress_interval: transfer::DEFAULT_PROGRESS_INTERVAL,
        pipeline_window: transfer::PIPELINE_WINDOW,
        rate_limiter: Some(crate::sftp::internal::api::transfer_rate_limiter(
            transfer::TransferDirection::Download,
        )),
    }
}

fn transfer_outcome(
    result: Result<transfer::TransferOutcome, TransferError>,
) -> Result<transfer::TransferOutcome, String> {
    match result {
        Ok(outcome) => Ok(outcome),
        Err(error) if error.is_cancelled() => Err("Download cancelled by user".to_string()),
        Err(error) => Err(error.message()),
    }
}

fn transfer_result_message(
    result: Result<transfer::TransferOutcome, TransferError>,
) -> Result<(), String> {
    transfer_outcome(result).map(|_| ())
}

/// Claims `transfer_id` for cancellation and returns the signal the transfer
/// watches.
///
/// A live entry under the same id means another transfer still runs, so the id
/// is refused; a stale entry whose receiver is gone is replaced.
pub(crate) async fn register_download(
    cancel_map: &TransferCancelMap,
    transfer_id: &str,
) -> Result<watch::Receiver<bool>, String> {
    let mut map = cancel_map.write().await;
    if map
        .get(transfer_id)
        .is_some_and(|sender| !sender.is_closed())
    {
        return Err(format!("Download '{transfer_id}' is already running"));
    }

    let (cancel_tx, cancel_rx) = watch::channel(false);
    map.insert(transfer_id.to_string(), cancel_tx);
    Ok(cancel_rx)
}

/// Downloads one file through the transfer engine, registering cancellation
/// for it so a transfer started outside the directory pipeline can be
/// cancelled by its own id.
pub(crate) async fn download_file_with_progress(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    channels: RemoteChannels,
    cancel_map: &TransferCancelMap,
    transfer_id: &str,
    remote_path: &str,
    local_path: &str,
) -> Result<(), String> {
    let cancel_rx = register_download(cancel_map, transfer_id).await?;
    let result = download_registered_file(
        events,
        tab_id,
        channels,
        cancel_rx.clone(),
        transfer_id,
        remote_path,
        local_path,
    )
    .await;
    cancel_map.write().await.remove(transfer_id);
    result
}

/// Downloads one file whose cancellation is already registered; the caller
/// owns the registration.
pub(crate) async fn download_registered_file(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    channels: RemoteChannels,
    cancel_rx: watch::Receiver<bool>,
    transfer_id: &str,
    remote_path: &str,
    local_path: &str,
) -> Result<(), String> {
    let events_for_progress = events.clone();
    let tab_id_for_progress = tab_id.to_string();
    let transfer_id_for_progress = transfer_id.to_string();
    let local_path_for_progress = local_path.to_string();
    let remote_path_for_progress = remote_path.to_string();
    let progress: ProgressSink = Arc::new(move |update: TransferProgress| {
        let progress = if update.total > 0 {
            ((update.transferred as f64 / update.total as f64) * 100.0).min(100.0) as u32
        } else {
            100
        };
        let _ = events_for_progress.emit(AppEvent::Sftp(SftpEvent::DownloadProgress {
            tab_id: tab_id_for_progress.to_string(),
            payload: DownloadProgressEvent {
                transfer_id: transfer_id_for_progress.clone(),
                local_path: local_path_for_progress.clone(),
                remote_path: remote_path_for_progress.clone(),
                transferred: update.transferred,
                total: update.total,
                progress,
                resumed_from: update.resumed_from,
                parallelism: update.parallelism as u32,
                completed_chunks: update.completed_chunks,
                chunk_count: update.chunk_count,
            },
        }));
    });

    let result = transfer::owner::run_owned(
        transfer::TransferDirection::Download,
        None,
        tab_id,
        transfer_id,
        local_path,
        cancel_rx.clone(),
        transfer::download_file(
            channels,
            PathBuf::from(local_path),
            remote_path.to_string(),
            transfer_options(),
            cancel_rx,
            progress,
        ),
    )
    .await;

    transfer_result_message(result)
}
