use crate::events::sftp::SftpEvent;
use crate::events::sftp::upload::{
    QueuedUploadRequest, UploadItemCompleteEvent, UploadItemStartEvent,
};
use crate::events::{AppEvent, EventSink};
use crate::sftp::conflict::ConflictPolicy;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::api::upload::next_transfer_id;
use crate::sftp::internal::api::upload::register_upload_signal;
use crate::sftp::internal::api::upload::targets::resolve_upload_target;
use crate::sftp::internal::api::upload::upload_single_file_with_progress;
use crate::sftp::internal::transfer::RemoteChannels;
use crate::sftp::internal::types::TransferCancelMap;
use russh_sftp::client::SftpSession;
use std::sync::Arc;
use tokio::sync::watch;

pub(super) struct UploadItems<'a> {
    pub events: &'a Arc<dyn EventSink>,
    pub tab_id: &'a str,
    pub sftp: &'a SftpSession,
    pub channels: &'a RemoteChannels,
    pub cancel_map: &'a TransferCancelMap,
    pub batch_id: &'a str,
    pub batch_enabled: bool,
    pub policy: ConflictPolicy,
    pub skip_existing: bool,
}

pub(super) enum ItemOutcome {
    Succeeded,
    Failed,
    Cancelled,
}

pub(super) async fn upload_item(
    context: &UploadItems<'_>,
    plan_item: UploadFilePlanItem,
    pre_transfer_id: Option<String>,
    batch_cancel_rx: Option<watch::Receiver<bool>>,
) -> ItemOutcome {
    let UploadItems {
        events,
        tab_id,
        sftp,
        channels,
        cancel_map,
        batch_id,
        batch_enabled,
        policy,
        skip_existing,
    } = *context;
    let transfer_id = pre_transfer_id.unwrap_or_else(next_transfer_id);
    let resolved = resolve_upload_target(sftp, &plan_item, policy, skip_existing).await;
    // The start event already carries the resolved name, so
    // the transfer list and a per-item retry both use the
    // path the file actually lands on.
    let plan_item = match &resolved {
        Ok(Some(remote_path)) => UploadFilePlanItem {
            remote_path: remote_path.clone(),
            ..plan_item
        },
        _ => plan_item,
    };
    let _registration = match &resolved {
        Ok(Some(_)) => Some(register_upload_signal(cancel_map, &transfer_id).await),
        _ => None,
    };
    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemStart {
        tab_id: tab_id.to_string(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.clone(),
            batch_id: if batch_enabled {
                Some(batch_id.to_string())
            } else {
                None
            },
            file_name: plan_item.file_name.clone(),
            file_size: plan_item.file_size,
            local_path: plan_item.local_path.clone(),
            remote_path: plan_item.remote_path.clone(),
            queued: false,
            queued_request: resolved.is_err().then(|| QueuedUploadRequest {
                remote_base_path: plan_item.remote_dir.clone(),
                conflict_policy: policy,
                skip_existing: Some(skip_existing),
            }),
        },
    }));

    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(error) => {
            let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
                tab_id: tab_id.to_string(),
                payload: UploadItemCompleteEvent {
                    transfer_id,
                    error: Some(error),
                    local_path: plan_item.local_path,
                    remote_path: plan_item.remote_path,
                    cancelled: false,
                    success: false,
                    skipped: false,
                },
            }));
            return ItemOutcome::Failed;
        }
    };

    if resolved.is_none() {
        let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
            tab_id: tab_id.to_string(),
            payload: UploadItemCompleteEvent {
                transfer_id,
                error: None,
                local_path: plan_item.local_path.clone(),
                remote_path: plan_item.remote_path.clone(),
                cancelled: false,
                success: true,
                skipped: true,
            },
        }));
        return ItemOutcome::Succeeded;
    }

    let result = upload_single_file_with_progress(
        events,
        tab_id,
        channels.instance(),
        cancel_map,
        batch_cancel_rx.clone(),
        &plan_item,
        &transfer_id,
    )
    .await;

    match result {
        Ok(()) => {
            let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
                tab_id: tab_id.to_string(),
                payload: UploadItemCompleteEvent {
                    transfer_id,
                    error: None,
                    local_path: plan_item.local_path,
                    remote_path: plan_item.remote_path,
                    cancelled: false,
                    success: true,
                    skipped: false,
                },
            }));
        }
        Err(error) => {
            let item_cancelled = error.contains("cancelled");

            let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
                tab_id: tab_id.to_string(),
                payload: UploadItemCompleteEvent {
                    transfer_id,
                    error: Some(error),
                    local_path: plan_item.local_path,
                    remote_path: plan_item.remote_path,
                    cancelled: item_cancelled,
                    success: false,
                    skipped: false,
                },
            }));

            return if item_cancelled {
                ItemOutcome::Cancelled
            } else {
                ItemOutcome::Failed
            };
        }
    }
    ItemOutcome::Succeeded
}
