//! Upload and download transfers, from `useUploadEvents.ts`,
//! `downloadEvents.ts` and `useSftpDownloads.ts`.
//!
//! The drawer keeps one flat list of transfers. The service announces a batch
//! and each file it moves as separate events, so every event either starts a
//! row or advances the one it names. The model is pure, which lets an event's
//! effect be tested without a runtime or a server.

use tterm_core::events::sftp::SftpEvent;

use super::state::SftpDrawerState;

/// Which way a transfer moves its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpTransferDirection {
    /// A local file landing on the server.
    Upload,
    /// A remote file landing locally.
    Download,
}

/// Where a transfer is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SftpTransferStatus {
    /// Accepted but not moving yet, as a batch waiting for its files.
    Pending,
    /// Moving bytes.
    Transferring,
    /// Finished with every byte it planned to move.
    Completed,
    /// Stopped with an error, or with files it could not move.
    Failed,
    /// Stopped because the user asked it to.
    Canceled,
}

impl SftpTransferStatus {
    /// Whether the transfer is still waiting or moving.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Pending | Self::Transferring)
    }
}

/// One row of the drawer's transfer list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpTransferItem {
    /// The transfer or batch id the service reports under.
    pub id: String,
    /// Which way the bytes move.
    pub direction: SftpTransferDirection,
    /// The label the list shows.
    pub file_name: String,
    /// The destination path the service resolved, or the batch's base path.
    pub remote_path: String,
    /// Bytes accounted for so far, including bytes kept from an earlier run.
    pub transferred: u64,
    /// The planned size in bytes, or zero while a batch has not reported one.
    pub total: u64,
    /// Where the transfer is in its life.
    pub status: SftpTransferStatus,
    /// The failure the service reported, while the transfer is failed.
    pub error: Option<String>,
}

/// The transfer a conflict prompt is holding back.
///
/// The prompt can only resolve the transfer it was opened for, so the inputs
/// are kept here rather than in the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingTransfer {
    /// Local paths waiting to be uploaded under a chosen policy.
    Upload {
        /// The files and folders the upload was started with.
        local_paths: Vec<String>,
        /// The remote directory they land in.
        remote_base_path: String,
    },
    /// Remote paths waiting to be downloaded under a chosen policy.
    Download {
        /// The remote files and folders the download was started with.
        remote_paths: Vec<String>,
        /// The local directory they land in.
        local_parent_path: String,
        /// Whether the drop target must be refreshed once the download ends.
        refresh_drop_folder: bool,
    },
}

impl SftpDrawerState {
    /// The transfer `id` names, when the list still holds it.
    pub fn transfer(&self, id: &str) -> Option<&SftpTransferItem> {
        self.transfers.iter().find(|item| item.id == id)
    }

    /// Whether any upload or download is still waiting or moving.
    pub fn has_active_transfers(&self) -> bool {
        self.transfers.iter().any(|item| item.status.is_active())
    }

    /// Drops every transfer that finished, keeping the running ones.
    pub fn clear_finished_transfers(&mut self) {
        self.transfers.retain(|item| item.status.is_active());
    }

    /// Starts a row for a transfer the drawer is about to ask for.
    ///
    /// A row that already carries this id is replaced, so a retry starts from
    /// a clean status instead of keeping the failed attempt's error.
    pub fn register_transfer(&mut self, item: SftpTransferItem) {
        match self.transfers.iter_mut().find(|held| held.id == item.id) {
            Some(held) => *held = item,
            None => self.transfers.push(item),
        }
    }

    /// Applies one upload or download event to the transfer list.
    ///
    /// Events that name another tab reach this drawer only through a
    /// controller routing mistake; events that name a row the list no longer
    /// holds are ignored rather than resurrected. Returns whether the event
    /// was a transfer event at all.
    pub fn apply_transfer_event(&mut self, event: &SftpEvent) -> bool {
        match event {
            SftpEvent::UploadBatchStart { payload, .. } => {
                self.register_transfer(SftpTransferItem {
                    id: payload.batch_id.clone(),
                    direction: SftpTransferDirection::Upload,
                    file_name: payload.display_name.clone(),
                    remote_path: payload.remote_base_path.clone(),
                    transferred: 0,
                    total: 0,
                    status: SftpTransferStatus::Pending,
                    error: None,
                });
                true
            }
            SftpEvent::UploadItemStart { payload, .. } => {
                self.register_transfer(SftpTransferItem {
                    id: payload.transfer_id.clone(),
                    direction: SftpTransferDirection::Upload,
                    file_name: payload.file_name.clone(),
                    remote_path: payload.remote_path.clone(),
                    transferred: 0,
                    total: payload.file_size,
                    status: if payload.queued {
                        SftpTransferStatus::Pending
                    } else {
                        SftpTransferStatus::Transferring
                    },
                    error: None,
                });
                true
            }
            SftpEvent::UploadProgress { payload, .. } => {
                self.update_transfer(&payload.transfer_id, |item| {
                    item.transferred = payload.transferred;
                    item.total = payload.total;
                    item.status = SftpTransferStatus::Transferring;
                });
                true
            }
            SftpEvent::UploadItemComplete { payload, .. } => {
                self.finish_item(
                    &payload.transfer_id,
                    payload.success,
                    payload.cancelled,
                    payload.error.clone(),
                );
                true
            }
            SftpEvent::UploadBatchComplete { payload, .. } => {
                self.finish_batch(
                    &payload.batch_id,
                    payload.cancelled,
                    payload.error.clone(),
                    payload.failed,
                );
                true
            }
            SftpEvent::DownloadItemStart { payload, .. } => {
                self.register_transfer(SftpTransferItem {
                    id: payload.transfer_id.clone(),
                    direction: SftpTransferDirection::Download,
                    file_name: payload.file_name.clone(),
                    remote_path: payload.remote_path.clone(),
                    transferred: 0,
                    total: payload.file_size,
                    status: SftpTransferStatus::Transferring,
                    error: None,
                });
                true
            }
            SftpEvent::DownloadProgress { payload, .. } => {
                self.update_transfer(&payload.transfer_id, |item| {
                    item.transferred = payload.transferred;
                    item.total = payload.total;
                    item.status = SftpTransferStatus::Transferring;
                });
                true
            }
            SftpEvent::DownloadItemComplete { payload, .. } => {
                self.finish_item(
                    &payload.transfer_id,
                    payload.success,
                    payload.cancelled,
                    payload.error.clone(),
                );
                true
            }
            SftpEvent::DownloadBatchComplete { payload, .. } => {
                self.update_transfer(&payload.batch_id, |item| {
                    item.total = payload.total;
                    item.transferred = payload.transferred;
                });
                self.finish_batch(
                    &payload.batch_id,
                    payload.cancelled,
                    payload.error.clone(),
                    0,
                );
                true
            }
            _ => false,
        }
    }

    /// Advances the row `id` names, if the list still holds it.
    fn update_transfer(&mut self, id: &str, update: impl FnOnce(&mut SftpTransferItem)) {
        if let Some(item) = self.transfers.iter_mut().find(|item| item.id == id) {
            update(item);
        }
    }

    /// Records one file's outcome on its row.
    ///
    /// A skipped item moved nothing in this run but holds the destination's
    /// bytes, so it counts as completed.
    fn finish_item(&mut self, id: &str, success: bool, cancelled: bool, error: Option<String>) {
        self.update_transfer(id, |item| {
            if success {
                item.status = SftpTransferStatus::Completed;
                item.transferred = item.total;
                item.error = None;
            } else if cancelled {
                item.status = SftpTransferStatus::Canceled;
                item.error = None;
            } else {
                item.status = SftpTransferStatus::Failed;
                item.error = error;
            }
        });
    }

    /// Records a batch's final counters and error on its row.
    fn finish_batch(&mut self, id: &str, cancelled: bool, error: Option<String>, failed: usize) {
        self.update_transfer(id, |item| {
            if cancelled {
                item.status = SftpTransferStatus::Canceled;
                item.error = None;
            } else if let Some(error) = error {
                item.status = SftpTransferStatus::Failed;
                item.error = Some(error);
            } else if failed > 0 {
                item.status = SftpTransferStatus::Failed;
                item.error = Some(batch_failure_message(item.direction, failed));
            } else {
                item.status = SftpTransferStatus::Completed;
                item.transferred = item.total;
                item.error = None;
            }
        });
    }
}

/// The message a batch that left items behind reports.
///
/// The drawer state holds no catalogue, so these fall back to plain English;
/// a batch that carries the server's own message uses that instead.
fn batch_failure_message(direction: SftpTransferDirection, failed: usize) -> String {
    match direction {
        SftpTransferDirection::Upload => format!("{failed} upload(s) failed"),
        SftpTransferDirection::Download => format!("{failed} download(s) failed"),
    }
}
