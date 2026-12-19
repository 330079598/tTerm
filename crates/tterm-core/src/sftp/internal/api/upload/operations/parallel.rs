use std::future::Future;
use std::sync::Arc;

use indexmap::IndexMap;
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::core::session::types::SessionPlan;
use crate::events::EventSink;
use crate::prompts::PromptBroker;
use crate::sftp::conflict::ConflictPolicy;
use crate::sftp::internal::api::upload::UploadBatchResult;
use crate::sftp::internal::api::upload::UploadFilePlanItem;
use crate::sftp::internal::api::upload::UploadPlan;
use crate::sftp::internal::api::upload::next_transfer_id;
use crate::sftp::internal::connection::SftpContext;
use crate::sftp::internal::transfer::scheduler::MAX_CONCURRENT_TRANSFERS;
use crate::sftp::internal::types::SftpConnectionPool;
use crate::sftp::internal::types::TransferCancelMap;

/// One pre-registered plain-file upload waiting for a scheduler slot.
type QueuedUploadFile = (UploadFilePlanItem, String, watch::Receiver<bool>);

#[cfg(test)]
mod tests;

/// Owned state a parallel upload shares between the tasks it spawns.
pub(super) struct ParallelUploadContext {
    pub(super) context: SftpContext,
    pub(super) prompts: Arc<PromptBroker>,
    pub(super) pool: SftpConnectionPool,
    pub(super) cancel: TransferCancelMap,
    pub(super) events: Arc<dyn EventSink>,
    pub(super) plan: SessionPlan,
    pub(super) tab_id: String,
    pub(super) policy: ConflictPolicy,
    pub(super) skip_existing: Option<bool>,
}

/// Uploads multi-selected plain files, one task per destination path.
///
/// Files that would land on the same path run in order inside one task; files
/// heading to different paths run concurrently, at most
/// `MAX_CONCURRENT_TRANSFERS` tasks at a time. Every task is drained before the
/// accumulated result, or the first error, is returned.
pub(super) async fn run(
    context: ParallelUploadContext,
    files: Vec<UploadFilePlanItem>,
) -> Result<UploadBatchResult, String> {
    let groups = group_by_remote_path(files);
    let context = Arc::new(context);
    let slot = super::UploadSlotRequest {
        has_directories: false,
        conflict_policy: context.policy,
        skip_existing: context.skip_existing,
    };
    let queued = queue_groups(
        groups,
        &context.events,
        &context.cancel,
        &context.tab_id,
        &slot,
    )
    .await;
    let upload = move |_index, group| upload_group(Arc::clone(&context), group);
    let outcome = schedule_groups(queued, upload).await;
    outcome.finish()
}

/// Groups files by destination path, keeping the order paths and files first
/// appear in.
fn group_by_remote_path(files: Vec<UploadFilePlanItem>) -> Vec<Vec<UploadFilePlanItem>> {
    let mut groups: IndexMap<String, Vec<UploadFilePlanItem>> = IndexMap::new();
    for file in files {
        groups
            .entry(file.remote_path.clone())
            .or_default()
            .push(file);
    }
    groups.into_values().collect()
}

/// Registers and emits a queued row for every file before any group is
/// scheduled, so the whole selection is visible and cancellable up front.
async fn queue_groups(
    groups: Vec<Vec<UploadFilePlanItem>>,
    events: &Arc<dyn EventSink>,
    cancel: &TransferCancelMap,
    tab_id: &str,
    slot: &super::UploadSlotRequest,
) -> Vec<Vec<QueuedUploadFile>> {
    let mut queued = Vec::with_capacity(groups.len());
    for group in groups {
        let mut queued_group = Vec::with_capacity(group.len());
        for item in group {
            let transfer_id = next_transfer_id();
            let rx =
                super::queue_upload_item(events, cancel, tab_id, &transfer_id, &item, slot).await;
            queued_group.push((item, transfer_id, rx));
        }
        queued.push(queued_group);
    }
    queued
}

/// Runs the groups through `upload`, keeping at most `MAX_CONCURRENT_TRANSFERS`
/// groups in flight and refilling a slot as each group finishes.
async fn schedule_groups<G, F, Fut>(groups: Vec<G>, upload: F) -> GroupOutcome
where
    G: Send + 'static,
    F: Fn(usize, G) -> Fut,
    Fut: Future<Output = GroupOutcome> + Send + 'static,
{
    let mut pending = groups.into_iter().enumerate();
    let mut tasks = JoinSet::new();
    let mut outcome = GroupOutcome::default();

    for _ in 0..MAX_CONCURRENT_TRANSFERS {
        let Some((index, group)) = pending.next() else {
            break;
        };
        tasks.spawn(upload(index, group));
    }

    while let Some(joined) = tasks.join_next().await {
        outcome.merge_joined(joined);
        if let Some((index, group)) = pending.next() {
            tasks.spawn(upload(index, group));
        }
    }

    outcome
}

/// Uploads the files that share one destination path one after another.
async fn upload_group(
    context: Arc<ParallelUploadContext>,
    group: Vec<QueuedUploadFile>,
) -> GroupOutcome {
    let mut outcome = GroupOutcome::default();
    for (item, transfer_id, rx) in group {
        let plan = UploadPlan {
            directories: Vec::new(),
            files: vec![item],
        };
        let slot = super::UploadSlotRequest {
            has_directories: false,
            conflict_policy: context.policy,
            skip_existing: context.skip_existing,
        };
        let acquired_result = super::acquire_upload_paths_slot(
            &context.events,
            &context.cancel,
            &context.tab_id,
            &transfer_id,
            slot,
            &plan.files,
            Some(rx),
        )
        .await;
        let acquired = match acquired_result {
            Ok(acquired) => acquired,
            Err(early) => {
                outcome.absorb(early);
                continue;
            }
        };

        let result = super::run_acquired_upload_paths(
            super::UploadPathsRunContext {
                context: &context.context,
                prompts: context.prompts.clone(),
                pool: &context.pool,
                cancel: &context.cancel,
                events: &context.events,
                plan: &context.plan,
                tab_id: &context.tab_id,
                batch_id: &transfer_id,
                upload_plan: &plan,
                has_directories: false,
                policy: context.policy,
                skip_existing: context.skip_existing,
            },
            acquired,
        )
        .await;
        outcome.absorb(result);
    }
    outcome
}

/// What one destination path task reports back to the scheduler.
#[derive(Default)]
struct GroupOutcome {
    error: Option<String>,
    cancelled: bool,
    failed: usize,
    succeeded: usize,
}

impl GroupOutcome {
    fn add_batch(&mut self, batch: &UploadBatchResult) {
        self.cancelled |= batch.cancelled();
        self.failed += batch.failed();
        self.succeeded += batch.succeeded();
    }

    fn absorb(&mut self, result: Result<UploadBatchResult, String>) {
        match result {
            Ok(batch) => self.add_batch(&batch),
            Err(error) => self.record_error(error),
        }
    }

    fn record_error(&mut self, error: String) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }

    fn merge_joined(&mut self, joined: Result<GroupOutcome, tokio::task::JoinError>) {
        match joined {
            Ok(group) => self.merge(group),
            Err(error) => self.record_error(format!("Parallel upload task failed: {error}")),
        }
    }

    fn merge(&mut self, group: GroupOutcome) {
        self.cancelled |= group.cancelled;
        self.failed += group.failed;
        self.succeeded += group.succeeded;
        if let Some(error) = group.error {
            self.record_error(error);
        }
    }

    fn finish(self) -> Result<UploadBatchResult, String> {
        match self.error {
            Some(error) => Err(error),
            None => Ok(UploadBatchResult {
                cancelled: self.cancelled,
                failed: self.failed,
                succeeded: self.succeeded,
            }),
        }
    }
}
