use crate::core::session::types::{PtyConnectionOptions, SessionPlan};
use crate::events::sftp::SftpEvent;
use crate::events::sftp::upload::UploadItemCompleteEvent;
use crate::events::{AppEvent, EventSink};
use crate::sftp::internal::api::upload::UploadBatchResult;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::api::upload::file_name_from_path;
use crate::sftp::internal::connection::ensure_ssh_plan;
use crate::ssh::secret_store::types::SecretStoreState;
use std::path::Path;
use std::sync::Arc;
use tokio::fs;

use super::SftpUploadFileInput;
use super::emit_upload_batch_complete;

/// Validates a single-file upload before it joins the transfer scheduler.
///
/// A rejected precheck emits one failed item completion because no start event
/// went out yet, so the transfer manager has no other way to show the error.
pub(super) async fn prepare_file(
    events: &Arc<dyn EventSink>,
    secrets: &SecretStoreState,
    input: SftpUploadFileInput,
) -> Result<(String, String, SessionPlan, UploadFilePlanItem), String> {
    let SftpUploadFileInput {
        tab_id,
        connection,
        local_path,
        remote_path,
        transfer_id,
    } = input;

    match prepare_file_plan(secrets, connection, &local_path, &remote_path).await {
        Ok((plan, item)) => Ok((tab_id, transfer_id, plan, item)),
        Err(error) => {
            let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
                tab_id,
                payload: UploadItemCompleteEvent {
                    transfer_id,
                    error: Some(error.clone()),
                    local_path,
                    remote_path,
                    cancelled: false,
                    success: false,
                    skipped: false,
                },
            }));
            Err(error)
        }
    }
}

/// Builds the session plan and plan item an upload starts from.
async fn prepare_file_plan(
    secrets: &SecretStoreState,
    connection: Option<PtyConnectionOptions>,
    local_path: &str,
    remote_path: &str,
) -> Result<(SessionPlan, UploadFilePlanItem), String> {
    let plan = ensure_ssh_plan(secrets, connection)?;
    let metadata = fs::metadata(local_path)
        .await
        .map_err(|err| format!("Failed to get file metadata '{local_path}': {err}"))?;
    if !metadata.is_file() {
        return Err(format!("'{local_path}' is not a regular file"));
    }
    let item = UploadFilePlanItem {
        file_name: file_name_from_path(Path::new(local_path))?,
        file_size: metadata.len(),
        local_path: local_path.to_string(),
        remote_dir: crate::sftp::internal::paths::parent_remote_path(remote_path)
            .unwrap_or_default(),
        remote_path: remote_path.to_string(),
    };
    Ok((plan, item))
}

/// Emits the failure completion of a batch whose precheck rejected the upload.
///
/// A retried batch already has a row in the transfer manager, so its failure
/// must reach the same completion event a running batch would have emitted.
pub(super) fn emit_batch_precheck_failure(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    batch_id: &str,
    error: &str,
) {
    let failed: Result<UploadBatchResult, String> = Err(error.to_string());
    emit_upload_batch_complete(events, tab_id, batch_id, &failed);
}

#[cfg(test)]
mod tests;
