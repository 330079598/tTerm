use crate::events::EventSink;
use crate::sftp::conflict::ConflictPolicy;
use crate::sftp::internal::api::upload::UploadBatchResult;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::api::upload::ensure_remote_dir_all;
use crate::sftp::internal::api::upload::is_cancelled;
use crate::sftp::internal::transfer::RemoteChannels;
use crate::sftp::internal::types::TransferCancelMap;
use russh_sftp::client::SftpSession;
use std::sync::Arc;
use tokio::sync::watch;

pub(super) struct UploadBatch {
    pub cancel_map: TransferCancelMap,
    pub events: Arc<dyn EventSink>,
    pub tab_id: String,
    pub batch_id: String,
    pub pre_transfer_id: Option<String>,
    pub directories: Vec<String>,
    pub files: Vec<UploadFilePlanItem>,
    pub batch_cancel_rx: Option<watch::Receiver<bool>>,
    pub batch_enabled: bool,
    pub policy: ConflictPolicy,
    pub skip_existing: Option<bool>,
}
pub(super) async fn run(
    batch: UploadBatch,
    sftp: &SftpSession,
    channels: &RemoteChannels,
) -> Result<UploadBatchResult, String> {
    let UploadBatch {
        cancel_map,
        events,
        tab_id,
        batch_id,
        mut pre_transfer_id,
        directories,
        files,
        mut batch_cancel_rx,
        batch_enabled,
        policy,
        skip_existing,
    } = batch;

    let mut succeeded = 0usize;
    let mut failed = 0usize;
    let mut cancelled = false;

    for directory in directories {
        if batch_cancel_rx.as_mut().map(is_cancelled).unwrap_or(false) {
            cancelled = true;
            break;
        }

        match ensure_remote_dir_all(sftp, &directory, batch_cancel_rx.clone()).await {
            Ok(()) => {}
            Err(error) => {
                if error.contains("cancelled") {
                    cancelled = true;
                    break;
                }
                return Err(error);
            }
        }
    }

    if !cancelled {
        for plan_item in files {
            if batch_cancel_rx.as_mut().map(is_cancelled).unwrap_or(false) {
                cancelled = true;
                // A single-file upload was announced under its own id, so its row
                // still needs the one event that ends it.
                if let Some(single_id) = pre_transfer_id.take() {
                    super::operations::emit_upload_item_outcome(
                        &events,
                        &tab_id,
                        &single_id,
                        &plan_item,
                        true,
                        Some("Upload cancelled by user".to_string()),
                    );
                }
                break;
            }

            match super::items::upload_item(
                &super::items::UploadItems {
                    events: &events,
                    tab_id: &tab_id,
                    sftp,
                    channels,
                    cancel_map: &cancel_map,
                    batch_id: &batch_id,
                    batch_enabled,
                    policy,
                    skip_existing: skip_existing.unwrap_or(false),
                },
                plan_item,
                pre_transfer_id.take(),
                batch_cancel_rx.clone(),
            )
            .await
            {
                super::items::ItemOutcome::Succeeded => succeeded += 1,
                super::items::ItemOutcome::Failed => failed += 1,
                super::items::ItemOutcome::Cancelled => {
                    cancelled = true;
                    break;
                }
            }
        }
    }

    Ok(UploadBatchResult {
        cancelled,
        failed,
        succeeded,
    })
}
