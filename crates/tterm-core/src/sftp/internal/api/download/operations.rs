use crate::core::session::types::{PtyConnectionOptions, SessionPlan};
use crate::events::sftp::SftpEvent;
use crate::events::sftp::download::DownloadBatchCompleteEvent;
use crate::events::{AppEvent, EventSink};
use crate::prompts::PromptBroker;
use crate::sftp::conflict::ConflictPolicy;
use crate::sftp::internal::api::conflict;
use crate::sftp::internal::api::conflict::ConflictReport;
use crate::sftp::internal::api::conflict::TransferConflict;
use crate::sftp::internal::api::download::directory::DirectoryDownloadRequest;
use crate::sftp::internal::api::download::directory::DownloadTarget;
use crate::sftp::internal::api::download::directory::collect_download_plan;
use crate::sftp::internal::api::download::directory::download_directory_with_progress;
use crate::sftp::internal::api::download::directory::remote_basename;
use crate::sftp::internal::api::download::download_registered_file;
use crate::sftp::internal::api::download::register_download;
use crate::sftp::internal::api::prepare_transfer_with_parallelism;
use crate::sftp::internal::api::transfer_scheduler;
use crate::sftp::internal::connection::SftpContext;
use crate::sftp::internal::connection::ensure_ssh_plan;
use crate::sftp::internal::transfer::TransferDirection;
use crate::sftp::internal::transfer::scheduler::AcquireRequest;
use crate::sftp::internal::types::SftpConnectionPool;
use crate::sftp::internal::types::TransferCancelMap;
use crate::sftp::view::transfer::TransferPriority;
use crate::ssh::secret_store::types::SecretStoreState;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;

fn emit_download_batch_aborted(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    transfer_id: &str,
    cancelled: bool,
    error: Option<String>,
) {
    let _ = events.emit(AppEvent::Sftp(SftpEvent::DownloadBatchComplete {
        tab_id: tab_id.to_string(),
        payload: DownloadBatchCompleteEvent {
            batch_id: transfer_id.to_string(),
            cancelled,
            error,
            transferred: 0,
            total: 0,
            skipped: 0,
            resumed: 0,
        },
    }));
}

pub struct SftpDownloadFileInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub transfer_id: String,
    pub remote_path: String,
    pub local_path: String,
}
pub struct SftpDownloadFileDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
    pub cancel: TransferCancelMap,
    pub events: Arc<dyn EventSink>,
}
pub async fn sftp_download_file_service(
    dependencies: SftpDownloadFileDependencies,
    input: SftpDownloadFileInput,
) -> Result<(), String> {
    let SftpDownloadFileDependencies {
        context,
        prompts,
        secrets,
        pool,
        cancel,
        events,
    } = dependencies;
    let SftpDownloadFileInput {
        tab_id,
        connection,
        transfer_id,
        remote_path,
        local_path,
    } = input;

    let plan = ensure_ssh_plan(&secrets, connection)?;

    let mut cancel_rx = register_download(&cancel, &transfer_id).await?;

    let permit = match transfer_scheduler()
        .acquire(
            AcquireRequest {
                tab_id: &tab_id,
                id: &transfer_id,
                batch_id: None,
                direction: TransferDirection::Download,
                priority: TransferPriority::Normal,
            },
            &mut cancel_rx,
        )
        .await
    {
        Ok(permit) => permit,
        Err(error) => {
            cancel.write().await.remove(&transfer_id);
            return if error.is_cancelled() {
                Err("Download cancelled by user".to_string())
            } else {
                Err(error.message())
            };
        }
    };

    let result = {
        let (_sftp, channels) = match prepare_transfer_with_parallelism(
            &context,
            &tab_id,
            &plan,
            prompts,
            &pool,
            permit.channels(),
        )
        .await
        {
            Ok(pair) => pair,
            Err(error) => {
                cancel.write().await.remove(&transfer_id);
                return Err(error);
            }
        };

        if *cancel_rx.borrow_and_update() {
            cancel.write().await.remove(&transfer_id);
            return Err("Download cancelled by user".to_string());
        }

        download_registered_file(
            &events,
            &tab_id,
            channels,
            cancel_rx.clone(),
            &transfer_id,
            &remote_path,
            &local_path,
        )
        .await
    };
    cancel.write().await.remove(&transfer_id);
    drop(permit);
    result
}

/// The panel waits for both the service result and the batch notification
/// before reusing the id, even if setup fails during a stop request.
async fn prepare_download_batch(
    events: &Arc<dyn EventSink>,
    secrets: &SecretStoreState,
    cancel: &TransferCancelMap,
    tab_id: &str,
    transfer_id: &str,
    connection: Option<PtyConnectionOptions>,
) -> Result<(SessionPlan, watch::Receiver<bool>), String> {
    let report_failure = |error: &String| {
        emit_download_batch_aborted(events, tab_id, transfer_id, false, Some(error.clone()));
    };
    let plan = ensure_ssh_plan(secrets, connection).inspect_err(report_failure)?;
    let signal = register_download(cancel, transfer_id)
        .await
        .inspect_err(report_failure)?;
    Ok((plan, signal))
}

pub struct SftpDownloadPathsInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub transfer_id: String,
    pub remote_paths: Vec<String>,
    pub local_parent_path: String,
    pub skip_existing: Option<bool>,
    pub conflict_policy: Option<ConflictPolicy>,
}
pub struct SftpDownloadPathsDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
    pub cancel: TransferCancelMap,
    pub events: Arc<dyn EventSink>,
}
pub async fn sftp_download_paths_service(
    dependencies: SftpDownloadPathsDependencies,
    input: SftpDownloadPathsInput,
) -> Result<(), String> {
    let SftpDownloadPathsDependencies {
        context,
        prompts,
        secrets,
        pool,
        cancel,
        events,
    } = dependencies;
    let SftpDownloadPathsInput {
        tab_id,
        connection,
        transfer_id,
        remote_paths,
        local_parent_path,
        skip_existing,
        conflict_policy,
    } = input;

    let (plan, mut cancel_rx) = prepare_download_batch(
        &events,
        &secrets,
        &cancel,
        &tab_id,
        &transfer_id,
        connection,
    )
    .await?;

    let permit = match transfer_scheduler()
        .acquire(
            AcquireRequest {
                tab_id: &tab_id,
                id: &transfer_id,
                batch_id: Some(&transfer_id),
                direction: TransferDirection::Download,
                priority: TransferPriority::Normal,
            },
            &mut cancel_rx,
        )
        .await
    {
        Ok(permit) => permit,
        Err(error) => {
            cancel.write().await.remove(&transfer_id);
            let cancelled = error.is_cancelled();
            let message = if cancelled {
                "Download cancelled by user".to_string()
            } else {
                error.message()
            };
            emit_download_batch_aborted(
                &events,
                &tab_id,
                &transfer_id,
                cancelled,
                if cancelled {
                    None
                } else {
                    Some(message.clone())
                },
            );
            return Err(message);
        }
    };

    let result = {
        let (sftp, channels) = match prepare_transfer_with_parallelism(
            &context,
            &tab_id,
            &plan,
            prompts,
            &pool,
            permit.channels(),
        )
        .await
        {
            Ok(pair) => pair,
            Err(error) => {
                cancel.write().await.remove(&transfer_id);
                emit_download_batch_aborted(
                    &events,
                    &tab_id,
                    &transfer_id,
                    false,
                    Some(error.clone()),
                );
                return Err(error);
            }
        };

        if *cancel_rx.borrow_and_update() {
            cancel.write().await.remove(&transfer_id);
            emit_download_batch_aborted(&events, &tab_id, &transfer_id, true, None);
            return Err("Download cancelled by user".to_string());
        }

        download_directory_with_progress(
            DownloadTarget {
                events: &events,
                tab_id: &tab_id,
                cancel_map: &cancel,
            },
            &sftp,
            &channels,
            DirectoryDownloadRequest {
                transfer_id: &transfer_id,
                remote_paths: &remote_paths,
                local_parent_path: &local_parent_path,
                skip_existing,
                policy: conflict_policy.unwrap_or_default(),
            },
            cancel_rx.clone(),
        )
        .await
    };
    cancel.write().await.remove(&transfer_id);
    drop(permit);
    result
}

pub struct SftpCheckDownloadConflictsInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub remote_paths: Vec<String>,
    pub local_parent_path: String,
}
pub struct SftpCheckDownloadConflictsDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
}
pub async fn sftp_check_download_conflicts_service(
    dependencies: SftpCheckDownloadConflictsDependencies,
    input: SftpCheckDownloadConflictsInput,
) -> Result<ConflictReport, String> {
    let SftpCheckDownloadConflictsDependencies {
        context,
        prompts,
        secrets,
        pool,
    } = dependencies;
    let SftpCheckDownloadConflictsInput {
        tab_id,
        connection,
        remote_paths,
        local_parent_path,
    } = input;

    let local_parent = PathBuf::from(&local_parent_path);
    let mut any_root_exists = false;
    for remote_path in &remote_paths {
        let root_name = remote_basename(remote_path)?;
        if tokio::fs::metadata(local_parent.join(&root_name))
            .await
            .is_ok()
        {
            any_root_exists = true;
            break;
        }
    }
    if !any_root_exists {
        return Ok(ConflictReport::default());
    }

    let plan = ensure_ssh_plan(&secrets, connection)?;
    with_sftp!(&context, &tab_id, &plan, prompts, &pool, sftp => {
        let download_plan = collect_download_plan(sftp, &remote_paths).await?;
        let mut report = ConflictReport {
            file_count: download_plan.files.len(),
            ..ConflictReport::default()
        };

        for item in &download_plan.files {
            let local_path = local_parent.join(&item.relative_path);
            let Some(target) = conflict::local_target_stat(&local_path).await else {
                continue;
            };
            report.push(TransferConflict {
                source_path: item.remote_path.clone(),
                target_path: local_path.display().to_string(),
                source_size: item.size,
                source_mtime: item.mtime,
                target_size: target.size,
                target_mtime: target.mtime,
                target_is_dir: target.is_dir,
            });
        }

        Ok(report)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::recording::RecordingEventSink;

    #[tokio::test]
    async fn setup_failure_closes_the_download_batch_once() {
        let sink = RecordingEventSink::default();
        let events: Arc<dyn EventSink> = Arc::new(sink.clone());
        let cancel = TransferCancelMap::default();
        let result = prepare_download_batch(
            &events,
            &SecretStoreState::new(),
            &cancel,
            "tab",
            "batch",
            None,
        )
        .await;
        let Err(error) = result else {
            panic!("a download needs an SSH connection");
        };
        let recorded = sink.events();
        let [AppEvent::Sftp(SftpEvent::DownloadBatchComplete { tab_id, payload })] =
            recorded.as_slice()
        else {
            panic!("expected exactly one batch completion");
        };
        assert_eq!(tab_id, "tab");
        assert_eq!(payload.batch_id, "batch");
        assert_eq!(payload.error.as_deref(), Some(error.as_str()));
        assert!(!payload.cancelled);
        assert!(cancel.read().await.is_empty());
    }
}
