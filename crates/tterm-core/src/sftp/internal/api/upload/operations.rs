use crate::core::session::types::PtyConnectionOptions;
use crate::events::sftp::{
    SftpEvent,
    upload::{
        QueuedUploadRequest, UploadBatchCompleteEvent, UploadBatchStartEvent,
        UploadItemCompleteEvent, UploadItemStartEvent,
    },
};
use crate::events::{AppEvent, EventSink};
use crate::prompts::PromptBroker;
use crate::sftp::conflict::ConflictPolicy;
use crate::sftp::internal::api::conflict::ConflictReport;
use crate::sftp::internal::api::prepare_transfer_with_parallelism;
use crate::sftp::internal::api::transfer_scheduler;
use crate::sftp::internal::api::upload::UploadBatchResult;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::api::upload::collect_upload_plan;
use crate::sftp::internal::api::upload::inspect_upload_roots;
use crate::sftp::internal::api::upload::next_transfer_id;
use crate::sftp::internal::api::upload::targets::collect_upload_conflicts;
use crate::sftp::internal::api::upload::upload_single_file_with_progress;
use crate::sftp::internal::connection::SftpContext;
use crate::sftp::internal::connection::ensure_ssh_plan;
use crate::sftp::internal::transfer::TransferDirection;
use crate::sftp::internal::transfer::scheduler::{AcquireRequest, TransferPermit};
use crate::sftp::internal::types::SftpConnectionPool;
use crate::sftp::internal::types::TransferCancelMap;
use crate::sftp::view::transfer::TransferPriority;
use crate::ssh::secret_store::types::SecretStoreState;
use std::sync::Arc;
use tokio::sync::watch;

mod parallel;
mod validation;

pub struct SftpCheckUploadConflictsInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub local_paths: Vec<String>,
    pub remote_base_path: String,
}
pub struct SftpCheckUploadConflictsDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
}
pub async fn sftp_check_upload_conflicts_service(
    dependencies: SftpCheckUploadConflictsDependencies,
    input: SftpCheckUploadConflictsInput,
) -> Result<ConflictReport, String> {
    let SftpCheckUploadConflictsDependencies {
        context,
        prompts,
        secrets,
        pool,
    } = dependencies;
    let SftpCheckUploadConflictsInput {
        tab_id,
        connection,
        local_paths,
        remote_base_path,
    } = input;

    let plan = ensure_ssh_plan(&secrets, connection)?;
    let upload_plan = collect_upload_plan(&local_paths, &remote_base_path, None).await?;

    with_sftp!(&context, &tab_id, &plan, prompts, &pool, sftp => {
        Ok(collect_upload_conflicts(sftp, &upload_plan).await)
    })
}

pub struct SftpUploadFileInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub local_path: String,
    pub remote_path: String,
    pub transfer_id: String,
}
pub struct SftpUploadFileDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
    pub cancel: TransferCancelMap,
    pub events: Arc<dyn EventSink>,
}
pub async fn sftp_upload_file_service(
    dependencies: SftpUploadFileDependencies,
    input: SftpUploadFileInput,
) -> Result<(), String> {
    let SftpUploadFileDependencies {
        context,
        prompts,
        secrets,
        pool,
        cancel,
        events,
    } = dependencies;
    let (tab_id, transfer_id, plan, plan_item) =
        validation::prepare_file(&events, &secrets, input).await?;

    let (cancel_tx, mut cancel_rx) = watch::channel(false);
    cancel.write().await.insert(transfer_id.clone(), cancel_tx);

    let permit = match transfer_scheduler()
        .acquire(
            AcquireRequest {
                tab_id: &tab_id,
                id: &transfer_id,
                batch_id: None,
                direction: TransferDirection::Upload,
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
                "Upload cancelled by user".to_string()
            } else {
                error.message()
            };
            emit_upload_item_outcome(
                &events,
                &tab_id,
                &transfer_id,
                &plan_item,
                cancelled,
                Some(message.clone()),
            );
            return Err(message);
        }
    };

    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemStart {
        tab_id: tab_id.to_string(),
        payload: UploadItemStartEvent {
            transfer_id: transfer_id.clone(),
            batch_id: None,
            file_name: plan_item.file_name.clone(),
            file_size: plan_item.file_size,
            local_path: plan_item.local_path.clone(),
            remote_path: plan_item.remote_path.clone(),
            queued: false,
            queued_request: None,
        },
    }));

    // Open parallel SFTP channels using the tab's dynamic channel budget only
    // after acquiring a scheduler slot, and drop `channels` before `permit`.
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
                emit_upload_item_outcome(
                    &events,
                    &tab_id,
                    &transfer_id,
                    &plan_item,
                    false,
                    Some(error.clone()),
                );
                return Err(error);
            }
        };

        upload_single_file_with_progress(
            &events,
            &tab_id,
            channels,
            &cancel,
            Some(cancel_rx),
            &plan_item,
            &transfer_id,
        )
        .await
    };
    drop(permit);
    emit_upload_file_result(&events, &tab_id, &transfer_id, &plan_item, &result);
    result
}

fn emit_upload_file_result(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    transfer_id: &str,
    item: &UploadFilePlanItem,
    result: &Result<(), String>,
) {
    match result {
        Ok(()) => {
            let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
                tab_id: tab_id.to_string(),
                payload: UploadItemCompleteEvent {
                    transfer_id: transfer_id.to_string(),
                    error: None,
                    local_path: item.local_path.clone(),
                    remote_path: item.remote_path.clone(),
                    cancelled: false,
                    success: true,
                    skipped: false,
                },
            }));
        }
        Err(error) => {
            let cancelled = error.contains("cancelled");
            emit_upload_item_outcome(
                events,
                tab_id,
                transfer_id,
                item,
                cancelled,
                Some(error.clone()),
            );
        }
    }
}

pub struct SftpUploadPathsInput {
    pub tab_id: String,
    pub connection: Option<PtyConnectionOptions>,
    pub local_paths: Vec<String>,
    pub remote_base_path: String,
    /// The transfer id to report under, reused when a retried batch runs.
    /// `None` asks the service for a new id.
    pub transfer_id: Option<String>,
    pub skip_existing: Option<bool>,
    pub conflict_policy: Option<ConflictPolicy>,
}
pub struct SftpUploadPathsDependencies {
    pub context: SftpContext,
    pub prompts: Arc<PromptBroker>,
    pub secrets: SecretStoreState,
    pub pool: SftpConnectionPool,
    pub cancel: TransferCancelMap,
    pub events: Arc<dyn EventSink>,
}

/// The slot inputs a batch or single-file upload carries to its request.
struct UploadSlotRequest {
    has_directories: bool,
    conflict_policy: ConflictPolicy,
    skip_existing: Option<bool>,
}

struct AcquiredUploadPaths {
    permit: TransferPermit,
    pre_transfer_id: Option<String>,
    cancel_rx: Option<watch::Receiver<bool>>,
    registered_cancel_id: Option<String>,
}

fn emit_upload_batch_complete(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    batch_id: &str,
    result: &Result<UploadBatchResult, String>,
) {
    let event = match result {
        Ok(batch_result) => UploadBatchCompleteEvent {
            batch_id: batch_id.to_string(),
            cancelled: batch_result.cancelled,
            error: None,
            failed: batch_result.failed,
            succeeded: batch_result.succeeded,
        },
        Err(error) => UploadBatchCompleteEvent {
            batch_id: batch_id.to_string(),
            cancelled: false,
            error: Some(error.clone()),
            failed: 0,
            succeeded: 0,
        },
    };
    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadBatchComplete {
        tab_id: tab_id.to_string(),
        payload: event,
    }));
}

/// Emits the single completion event that ends a transfer row, including rows
/// that never reached the remote host.
pub(super) fn emit_upload_item_outcome(
    events: &Arc<dyn EventSink>,
    tab_id: &str,
    transfer_id: &str,
    item: &UploadFilePlanItem,
    cancelled: bool,
    error: Option<String>,
) {
    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemComplete {
        tab_id: tab_id.to_string(),
        payload: UploadItemCompleteEvent {
            transfer_id: transfer_id.to_string(),
            error,
            local_path: item.local_path.clone(),
            remote_path: item.remote_path.clone(),
            cancelled,
            success: false,
            skipped: false,
        },
    }));
}

async fn queue_upload_item(
    events: &Arc<dyn EventSink>,
    cancel: &TransferCancelMap,
    tab_id: &str,
    single_id: &str,
    only_item: &UploadFilePlanItem,
    slot: &UploadSlotRequest,
) -> watch::Receiver<bool> {
    // A fresh attempt may start while an earlier one is still cleaning up.
    let (tx, rx) = watch::channel(false);
    cancel.write().await.insert(single_id.to_owned(), tx);
    // Emit start as queued before waiting so the transfer appears
    // immediately in the Transfer Manager as Pending until it gets a slot.
    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadItemStart {
        tab_id: tab_id.to_string(),
        payload: UploadItemStartEvent {
            transfer_id: single_id.to_string(),
            batch_id: None,
            file_name: only_item.file_name.clone(),
            file_size: only_item.file_size,
            local_path: only_item.local_path.clone(),
            remote_path: only_item.remote_path.clone(),
            queued: true,
            queued_request: Some(QueuedUploadRequest {
                remote_base_path: only_item.remote_dir.clone(),
                conflict_policy: slot.conflict_policy,
                skip_existing: slot.skip_existing,
            }),
        },
    }));
    rx
}

async fn acquire_upload_paths_slot(
    events: &Arc<dyn EventSink>,
    cancel: &TransferCancelMap,
    tab_id: &str,
    batch_id: &str,
    slot: UploadSlotRequest,
    files: &[UploadFilePlanItem],
    queued_rx: Option<watch::Receiver<bool>>,
) -> Result<AcquiredUploadPaths, Result<UploadBatchResult, String>> {
    if !slot.has_directories
        && let [only_item] = files
    {
        // A single file reports under the batch id it was given, so a retried
        // upload keeps the row the transfer manager already shows.
        let single_id = batch_id.to_owned();
        let mut rx = match queued_rx {
            Some(rx) => rx,
            None => queue_upload_item(events, cancel, tab_id, &single_id, only_item, &slot).await,
        };
        match transfer_scheduler()
            .acquire(
                AcquireRequest {
                    tab_id,
                    id: &single_id,
                    batch_id: None,
                    direction: TransferDirection::Upload,
                    priority: TransferPriority::Normal,
                },
                &mut rx,
            )
            .await
        {
            Ok(permit) => Ok(AcquiredUploadPaths {
                permit,
                pre_transfer_id: Some(single_id.clone()),
                cancel_rx: Some(rx),
                registered_cancel_id: Some(single_id),
            }),
            Err(error) => {
                cancel.write().await.remove(&single_id);
                let cancelled = error.is_cancelled();
                let message = if cancelled {
                    "Upload cancelled by user".to_string()
                } else {
                    error.message()
                };
                emit_upload_item_outcome(
                    events,
                    tab_id,
                    &single_id,
                    only_item,
                    cancelled,
                    Some(message.clone()),
                );
                Err(Ok(UploadBatchResult {
                    cancelled,
                    failed: usize::from(!cancelled),
                    succeeded: 0,
                }))
            }
        }
    } else {
        let (mut rx, registered_cancel_id) = match queued_rx {
            Some(rx) => (rx, None),
            None => {
                let (tx, rx) = watch::channel(false);
                cancel.write().await.insert(batch_id.to_string(), tx);
                (rx, Some(batch_id.to_string()))
            }
        };
        match transfer_scheduler()
            .acquire(
                AcquireRequest {
                    tab_id,
                    id: batch_id,
                    batch_id: Some(batch_id),
                    direction: TransferDirection::Upload,
                    priority: TransferPriority::Normal,
                },
                &mut rx,
            )
            .await
        {
            Ok(permit) => Ok(AcquiredUploadPaths {
                permit,
                pre_transfer_id: None,
                cancel_rx: Some(rx),
                registered_cancel_id,
            }),
            Err(error) => {
                if let Some(id) = registered_cancel_id {
                    cancel.write().await.remove(&id);
                }
                if error.is_cancelled() {
                    Err(Ok(UploadBatchResult {
                        cancelled: true,
                        failed: 0,
                        succeeded: 0,
                    }))
                } else {
                    Err(Err(error.message()))
                }
            }
        }
    }
}

struct UploadPathsRunContext<'a> {
    context: &'a SftpContext,
    prompts: Arc<PromptBroker>,
    pool: &'a SftpConnectionPool,
    cancel: &'a TransferCancelMap,
    events: &'a Arc<dyn EventSink>,
    plan: &'a crate::core::session::types::SessionPlan,
    tab_id: &'a str,
    batch_id: &'a str,
    upload_plan: &'a crate::sftp::internal::api::upload::UploadPlan,
    has_directories: bool,
    policy: ConflictPolicy,
    skip_existing: Option<bool>,
}

async fn run_acquired_upload_paths(
    run: UploadPathsRunContext<'_>,
    acquired: AcquiredUploadPaths,
) -> Result<UploadBatchResult, String> {
    let AcquiredUploadPaths {
        permit,
        pre_transfer_id,
        cancel_rx,
        registered_cancel_id,
    } = acquired;
    // Keep this attempt's receiver so the cleanup below can tell its own sender
    // apart from one a newer attempt installed under the same id.
    let registered_signal = cancel_rx.clone();

    // Hold `permit` across `prepare_transfer` + `batch::run` and drop
    // `sftp`/`channels` before `permit` so queued transfers never open
    // parallel SFTP channels while another transfer is still using them.
    let result: Result<UploadBatchResult, String> = {
        match prepare_transfer_with_parallelism(
            run.context,
            run.tab_id,
            run.plan,
            run.prompts,
            run.pool,
            permit.channels(),
        )
        .await
        {
            Ok((sftp, channels)) => {
                if let Some(single_id) = pre_transfer_id.as_deref()
                    && cancel_rx.as_ref().is_some_and(|rx| *rx.borrow())
                {
                    if let Some(only_item) = run.upload_plan.files.first() {
                        emit_upload_item_outcome(
                            run.events,
                            run.tab_id,
                            single_id,
                            only_item,
                            true,
                            Some("Upload cancelled by user".to_string()),
                        );
                    }
                    Ok(UploadBatchResult {
                        cancelled: true,
                        failed: 0,
                        succeeded: 0,
                    })
                } else {
                    crate::sftp::internal::api::upload::batch::run(
                        crate::sftp::internal::api::upload::batch::UploadBatch {
                            cancel_map: run.cancel.clone(),
                            events: run.events.clone(),
                            tab_id: run.tab_id.to_string(),
                            batch_id: run.batch_id.to_string(),
                            pre_transfer_id,
                            directories: run.upload_plan.directories.clone(),
                            files: run.upload_plan.files.clone(),
                            batch_cancel_rx: cancel_rx,
                            batch_enabled: run.has_directories,
                            policy: run.policy,
                            skip_existing: run.skip_existing,
                        },
                        &sftp,
                        &channels,
                    )
                    .await
                }
            }
            Err(error) => {
                if let (Some(single_id), Some(only_item)) =
                    (pre_transfer_id.as_deref(), run.upload_plan.files.first())
                {
                    emit_upload_item_outcome(
                        run.events,
                        run.tab_id,
                        single_id,
                        only_item,
                        false,
                        Some(error.clone()),
                    );
                }
                Err(error)
            }
        }
    };
    drop(permit);

    if let (Some(id), Some(signal)) = (registered_cancel_id, registered_signal) {
        let mut map = run.cancel.write().await;
        // Only drop the entry this attempt registered: a newer attempt for the
        // same row may have replaced it before this one finished.
        if map
            .get(&id)
            .is_some_and(|tx| tx.subscribe().same_channel(&signal))
        {
            map.remove(&id);
        }
    }

    result
}

pub async fn sftp_upload_paths_service(
    dependencies: SftpUploadPathsDependencies,
    input: SftpUploadPathsInput,
) -> Result<UploadBatchResult, String> {
    let SftpUploadPathsDependencies {
        context,
        prompts,
        secrets,
        pool,
        cancel,
        events,
    } = dependencies;
    let SftpUploadPathsInput {
        tab_id,
        connection,
        local_paths,
        remote_base_path,
        transfer_id,
        skip_existing,
        conflict_policy,
    } = input;

    let is_retry = transfer_id.is_some();
    let report = |error: &String| {
        if let Some(retry_id) = transfer_id.as_deref() {
            validation::emit_batch_precheck_failure(&events, &tab_id, retry_id, error);
        }
    };
    let plan = ensure_ssh_plan(&secrets, connection).inspect_err(report)?;
    let root_summary = inspect_upload_roots(&local_paths)
        .await
        .inspect_err(report)?;
    let batch_id = transfer_id.unwrap_or_else(next_transfer_id);

    let mut batch_cancel_rx = None;
    if root_summary.has_directories {
        let (batch_cancel_tx, next_batch_cancel_rx) = watch::channel(false);
        cancel
            .write()
            .await
            .insert(batch_id.clone(), batch_cancel_tx);
        batch_cancel_rx = Some(next_batch_cancel_rx);

        let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadBatchStart {
            tab_id: tab_id.to_string(),
            payload: UploadBatchStartEvent {
                batch_id: batch_id.clone(),
                display_name: root_summary.label.clone(),
                local_path: root_summary.local_path.clone(),
                local_paths: local_paths.clone(),
                remote_base_path: remote_base_path.clone(),
                conflict_policy: conflict_policy.unwrap_or_default(),
            },
        }));
    }

    let upload_plan =
        match collect_upload_plan(&local_paths, &remote_base_path, batch_cancel_rx.clone()).await {
            Ok(plan) => plan,
            Err(error) => {
                if root_summary.has_directories {
                    let cancelled = error.contains("cancelled");
                    cancel.write().await.remove(&batch_id);
                    let _ = events.emit(AppEvent::Sftp(SftpEvent::UploadBatchComplete {
                        tab_id: tab_id.to_string(),
                        payload: UploadBatchCompleteEvent {
                            batch_id: batch_id.clone(),
                            cancelled,
                            error: if cancelled { None } else { Some(error.clone()) },
                            failed: 0,
                            succeeded: 0,
                        },
                    }));

                    if cancelled {
                        return Ok(UploadBatchResult {
                            cancelled: true,
                            failed: 0,
                            succeeded: 0,
                        });
                    }
                } else if is_retry {
                    validation::emit_batch_precheck_failure(&events, &tab_id, &batch_id, &error);
                }

                return Err(error);
            }
        };

    if !root_summary.has_directories && upload_plan.files.len() > 1 {
        return parallel::run(
            parallel::ParallelUploadContext {
                context,
                prompts,
                pool,
                cancel,
                events,
                plan,
                tab_id,
                policy: conflict_policy.unwrap_or_default(),
                skip_existing,
            },
            upload_plan.files,
        )
        .await;
    }

    let acquired = match acquire_upload_paths_slot(
        &events,
        &cancel,
        &tab_id,
        &batch_id,
        UploadSlotRequest {
            has_directories: root_summary.has_directories,
            conflict_policy: conflict_policy.unwrap_or_default(),
            skip_existing,
        },
        &upload_plan.files,
        batch_cancel_rx.clone(),
    )
    .await
    {
        Ok(acquired) => acquired,
        Err(early_result) => {
            if root_summary.has_directories {
                cancel.write().await.remove(&batch_id);
                emit_upload_batch_complete(&events, &tab_id, &batch_id, &early_result);
            }
            return early_result;
        }
    };

    let result = run_acquired_upload_paths(
        UploadPathsRunContext {
            context: &context,
            prompts,
            pool: &pool,
            cancel: &cancel,
            events: &events,
            plan: &plan,
            tab_id: &tab_id,
            batch_id: &batch_id,
            upload_plan: &upload_plan,
            has_directories: root_summary.has_directories,
            policy: conflict_policy.unwrap_or_default(),
            skip_existing,
        },
        acquired,
    )
    .await;

    if root_summary.has_directories {
        cancel.write().await.remove(&batch_id);
        emit_upload_batch_complete(&events, &tab_id, &batch_id, &result);
    }

    result
}

pub struct SftpCancelUploadInput {
    pub transfer_id: String,
}
pub struct SftpCancelUploadDependencies {
    pub cancel: TransferCancelMap,
}
pub async fn sftp_cancel_upload_service(
    dependencies: SftpCancelUploadDependencies,
    input: SftpCancelUploadInput,
) -> Result<(), String> {
    let SftpCancelUploadDependencies { cancel } = dependencies;
    let SftpCancelUploadInput { transfer_id } = input;

    let map = cancel.read().await;
    if let Some(sender) = map.get(&transfer_id) {
        let _ = sender.send(true);
        Ok(())
    } else {
        Err("Transfer not found or already completed".to_string())
    }
}
