//! Pause, resume, and priority queue controls for [`super::TransferStore`].
//!
//! Pausing an SFTP transfer stops the active backend task through its cancel
//! signal while recording the pause intent here. Because `tterm-core` flushes
//! its checkpoint sidecar on stop, the paused row keeps its progress and
//! resumes from the saved checkpoint when the user clicks Resume.

use std::collections::HashSet;

use tterm_core::sftp::view::transfer::{TransferDirection, TransferPriority, TransferStatus};

use super::cancel::CancelTarget;
use super::{TransferRetry, TransferStore, TransferTask, is_cancellation};

/// Batch events and service outcomes travel through separate queues.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DownloadNotice {
    Service,
    Batch,
}

#[cfg(test)]
mod tests;

/// A resume or retry requested while the backend stop was still pending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct DeferredResume {
    pub(super) id: String,
    pub(super) automatic: bool,
}

/// Side effects produced when the user prioritizes one specific transfer.
pub struct PrioritizePlan {
    /// Other active SFTP transfers paused to yield bandwidth/slots immediately.
    pub preempted: Vec<(String, CancelTarget)>,
    /// Resume target when the prioritized transfer itself was paused.
    pub resume: Option<TransferRetry>,
}

/// One cancelled SFTP file transfer whose `.tterm.part` checkpoint files
/// should be removed once the backend has stopped writing to them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckpointDiscardTarget {
    /// Tab that owns the SSH connection (needed for remote upload cleanup).
    pub tab_id: String,
    /// Transfer id whose cleanup ticket owns the checkpoint.
    pub transfer_id: String,
    /// Upload (remote cleanup) or download (local cleanup).
    pub direction: TransferDirection,
    /// Local file path (for download cleanup).
    pub local_path: String,
    /// Remote file path (for upload cleanup).
    pub remote_path: String,
}

impl TransferStore {
    /// Whether a backend stop was requested for `id` and not acknowledged yet.
    pub fn is_stopping(&self, id: &str) -> bool {
        self.stopping_ids.contains(id)
    }

    /// Whether `id` is waiting for a backend stop or has a paused or cancelled intent.
    pub(super) fn is_late_update_blocked(&self, id: &str) -> bool {
        self.stopping_ids.contains(id)
            || self.paused_ids.contains(id)
            || self.discard_on_cancel_ids.contains(id)
            || self.task(id).is_some_and(|task| {
                matches!(
                    task.status,
                    TransferStatus::Paused
                        | TransferStatus::Cancelled
                        | TransferStatus::Completed
                        | TransferStatus::Failed
                )
            })
    }

    fn is_batch_boundary_blocked(&self, id: &str) -> bool {
        self.stopping_ids.contains(id)
            || self.paused_ids.contains(id)
            || self.discard_on_cancel_ids.contains(id)
            || self.task(id).is_some_and(|task| {
                matches!(
                    task.status,
                    TransferStatus::Paused | TransferStatus::Cancelled | TransferStatus::Completed
                )
            })
    }

    /// Whether a progress update must be ignored because the row or its batch stopped.
    pub(super) fn is_progress_blocked(&self, id: &str) -> bool {
        if self.is_late_update_blocked(id) {
            return true;
        }
        self.task(id)
            .and_then(|task| task.batch_id.as_deref())
            .is_some_and(|batch_id| self.is_batch_boundary_blocked(batch_id))
    }

    /// Whether starting `id` would overwrite a paused or cancelled row or batch.
    pub(super) fn is_item_start_blocked(&self, id: &str, batch_id: Option<&str>) -> bool {
        self.is_late_update_blocked(id)
            || batch_id.is_some_and(|batch_id| self.is_batch_boundary_blocked(batch_id))
    }

    /// Whether `id` is a download row that has no parent batch.
    pub(super) fn is_top_level_download(&self, id: &str) -> bool {
        self.task(id).is_some_and(|task| {
            task.batch_id.is_none() && task.direction == TransferDirection::Download
        })
    }

    /// Whether `id` is a top-level manual single-file download.
    pub(super) fn is_manual_top_level_download(&self, id: &str) -> bool {
        self.task(id).is_some_and(|task| {
            task.batch_id.is_none()
                && task.direction == TransferDirection::Download
                && matches!(task.retry, Some(TransferRetry::DownloadFile { .. }))
        })
    }

    pub(super) fn remove_deferred_resume(&mut self, id: &str) {
        self.deferred_resumes.retain(|request| request.id != id);
    }

    /// Queues a resume or retry click until the current stop is acknowledged.
    pub fn queue_resume(&mut self, id: &str) {
        self.enqueue_resume(id, false);
    }

    fn enqueue_resume(&mut self, id: &str, automatic: bool) {
        if self.task(id).is_none() {
            return;
        }
        if let Some(existing) = self
            .deferred_resumes
            .iter_mut()
            .find(|request| request.id == id)
        {
            if !automatic {
                existing.automatic = false;
            }
            return;
        }
        self.deferred_resumes.push(DeferredResume {
            id: id.to_owned(),
            automatic,
        });
    }

    /// Clears one stop acknowledgement and flushes any delayed checkpoint discard.
    pub(super) fn confirm_stopped(&mut self, id: &str) {
        if self.stopping_ids.remove(id) {
            self.queue_discard_if_cancelled(id);
        }
    }

    /// A batch cannot restart until its child writers have stopped.
    pub(super) fn confirm_batch_stopped(&mut self, batch_id: &str) {
        self.confirm_stopped(batch_id);
        let children = self.child_ids(batch_id);
        for child_id in &children {
            self.confirm_stopped(child_id);
        }
    }

    /// The second notice closes the old attempt. Both orders are possible.
    pub(super) fn acknowledge_download(&mut self, id: &str, notice: DownloadNotice) {
        if !self.is_stopping(id) {
            return;
        }
        if self.task(id).is_some_and(is_top_level_download_batch) {
            let first = self.download_notices.entry(id.to_owned()).or_insert(notice);
            if *first == notice {
                return;
            }
            self.download_notices.remove(id);
        }
        self.confirm_batch_stopped(id);
    }

    /// Drains resume and retry clicks whose backend stop is now acknowledged.
    pub fn take_ready_resume_targets(&mut self, now_ms: u64) -> Vec<(String, TransferRetry)> {
        let pending = std::mem::take(&mut self.deferred_resumes);
        let mut ready = Vec::new();
        let mut blocked = Vec::new();
        for request in pending {
            if self.stopping_ids.contains(&request.id) {
                blocked.push(request);
                continue;
            }
            let Some(status) = self.task(&request.id).map(|task| task.status) else {
                continue;
            };
            let target = match status {
                TransferStatus::Paused => {
                    let retry = self.resume_target(&request.id);
                    if retry.is_some() {
                        self.prepare_resume(&request.id, now_ms);
                    }
                    retry
                }
                TransferStatus::Failed | TransferStatus::Cancelled => {
                    let retry = self.retry_target(&request.id);
                    if retry.is_some() {
                        self.prepare_retry(&request.id, now_ms);
                    }
                    retry
                }
                _ => None,
            };
            if let Some(retry) = target {
                ready.push((request.id, retry));
            }
        }
        self.deferred_resumes = blocked;
        ready
    }

    /// Records a top-level or manually started download outcome with duplicate protection.
    pub(super) fn finish_download_impl(
        &mut self,
        id: &str,
        outcome: Result<(), String>,
        now_ms: u64,
    ) {
        let Some((status, batch_id, was_stopping, ended, explicit_cancel)) =
            self.task(id).map(|task| {
                (
                    task.status,
                    task.batch_id.clone(),
                    self.stopping_ids.contains(id),
                    task.end_ms.is_some(),
                    self.discard_on_cancel_ids.contains(id),
                )
            })
        else {
            return;
        };
        if !was_stopping && ended {
            return;
        }
        let paused = self.is_paused_intent(id);
        let preserve_cancel =
            explicit_cancel || (was_stopping && status == TransferStatus::Cancelled);
        let mut clear_pause = false;
        let mut cancelled_outcome = false;
        if let Some(task) = self.task_mut(id) {
            task.end_ms = Some(now_ms);
            task.speed = 0.0;
            match outcome {
                Ok(()) => {
                    if preserve_cancel {
                        task.status = TransferStatus::Cancelled;
                        task.error = None;
                        cancelled_outcome = true;
                    } else {
                        let size = if task.file_size > 0 {
                            task.file_size
                        } else {
                            task.transferred
                        };
                        task.file_size = size;
                        task.transferred = size;
                        task.status = TransferStatus::Completed;
                        task.error = None;
                        clear_pause = true;
                    }
                }
                Err(error) => {
                    if is_cancellation(&error) {
                        if paused && !preserve_cancel {
                            task.status = TransferStatus::Paused;
                            task.error = None;
                        } else {
                            task.status = TransferStatus::Cancelled;
                            task.error = None;
                            cancelled_outcome = true;
                        }
                    } else if preserve_cancel {
                        task.status = TransferStatus::Cancelled;
                        task.error = None;
                        cancelled_outcome = true;
                    } else {
                        task.status = TransferStatus::Failed;
                        task.error = Some(error);
                        clear_pause = true;
                    }
                }
            }
        }
        if clear_pause {
            self.paused_ids.remove(id);
        }
        self.acknowledge_download(id, DownloadNotice::Service);
        if cancelled_outcome {
            self.queue_discard_if_cancelled(id);
        } else {
            self.discard_on_cancel_ids.remove(id);
        }
        self.last_progress_ms.remove(id);
        if let Some(batch_id) = batch_id {
            self.sync_batch(&batch_id, None);
            self.record_job_change(&batch_id, now_ms);
        }
        self.record_job_change(id, now_ms);
    }

    /// Queues pending-stop paused rows and returns those that can resume now.
    pub fn request_all_paused_resumes(&mut self) -> Vec<(String, TransferRetry)> {
        let paused: Vec<(String, TransferRetry)> = self
            .visible_top_level()
            .into_iter()
            .filter(|task| task.status == TransferStatus::Paused)
            .filter_map(|task| task.retry.clone().map(|retry| (task.id.clone(), retry)))
            .collect();
        let mut ready = Vec::new();
        for (id, retry) in paused {
            if self.stopping_ids.contains(&id) {
                self.enqueue_resume(&id, false);
            } else {
                ready.push((id, retry));
            }
        }
        ready
    }

    /// Whether `id` is an SFTP file or batch transfer that supports pausing.
    pub fn can_pause(&self, id: &str) -> bool {
        self.task(id).is_some_and(is_pausable_task)
    }

    /// Whether the user can prioritize `id` right now.
    ///
    /// Any queued or paused SFTP upload/download can be prioritized; an
    /// already-transferring one can also be prioritized when another active
    /// SFTP transfer is competing with it.
    pub fn can_prioritize(&self, id: &str) -> bool {
        if self.is_stopping(id) {
            return false;
        }
        let Some(task) = self.task(id) else {
            return false;
        };
        if task.batch_id.is_some() {
            return false;
        }
        if !is_prioritizable_sftp(task) {
            return false;
        }
        match task.status {
            TransferStatus::Pending | TransferStatus::Paused => true,
            TransferStatus::Transferring => {
                if task.priority == TransferPriority::High {
                    return false;
                }
                let tab_id = task.tab_id.as_str();
                self.visible_top_level().into_iter().any(|other| {
                    other.id != id
                        && other.tab_id == tab_id
                        && other.status.is_active()
                        && is_pausable_task(other)
                })
            }
            _ => false,
        }
    }

    /// Whether `id` (or its parent batch) is currently stopped because the
    /// user paused it rather than cancelled it.
    pub(super) fn is_paused_intent(&self, id: &str) -> bool {
        if self.paused_ids.contains(id) {
            return true;
        }
        self.batch_id_of(id)
            .is_some_and(|batch_id| self.paused_ids.contains(&batch_id))
    }

    /// Whether any top-level transfer can currently be paused.
    pub fn has_pausable(&self) -> bool {
        self.visible_top_level().into_iter().any(is_pausable_task)
    }

    /// Whether any top-level transfer is paused and can be resumed.
    pub fn has_paused(&self) -> bool {
        self.visible_top_level()
            .into_iter()
            .any(|task| task.status == TransferStatus::Paused && task.retry.is_some())
    }

    /// Marks an active SFTP transfer paused and returns the backend cancel
    /// target that stops its in-flight lanes while preserving the checkpoint.
    pub fn mark_paused(&mut self, id: &str, now_ms: u64) -> Option<(String, CancelTarget)> {
        let (cancel, batch_id) = {
            let task = self.task(id)?;
            if !is_pausable_task(task) {
                return None;
            }
            (task.cancel.clone(), task.batch_id.clone())
        };
        self.paused_ids.insert(id.to_owned());
        self.preempted_ids.remove(id);
        self.stopping_ids.insert(id.to_owned());
        if let Some(task) = self.task_mut(id) {
            task.status = TransferStatus::Paused;
            task.end_ms = Some(now_ms);
            task.error = None;
            task.speed = 0.0;
        }
        self.last_progress_ms.remove(id);
        let children = self.child_ids(id);
        for child_id in &children {
            let child_pausable = self.task(child_id).is_some_and(is_pausable_task);
            let mut paused_child = false;
            if let Some(child) = self.task_mut(child_id)
                && child.status.is_active()
            {
                child.status = TransferStatus::Paused;
                child.end_ms = Some(now_ms);
                child.error = None;
                child.speed = 0.0;
                paused_child = true;
            }
            if paused_child {
                self.paused_ids.insert(child_id.clone());
                if child_pausable {
                    self.stopping_ids.insert(child_id.clone());
                }
            }
            self.last_progress_ms.remove(child_id);
        }
        if let Some(parent_id) = batch_id {
            self.sync_batch(&parent_id, None);
            self.record_job_change(&parent_id, now_ms);
        }
        self.record_job_change_for_family(id, now_ms);
        Some((id.to_owned(), cancel))
    }

    /// Pauses every active top-level SFTP transfer and returns the backend
    /// stop targets to dispatch.
    pub fn mark_all_paused(&mut self, now_ms: u64) -> Vec<(String, CancelTarget)> {
        self.preempted_ids.clear();
        self.deferred_resumes.retain(|request| !request.automatic);
        let ids: Vec<String> = self
            .visible_top_level()
            .into_iter()
            .filter(|task| is_pausable_task(task))
            .map(|task| task.id.clone())
            .collect();
        let mut stopped = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(target) = self.mark_paused(&id, now_ms) {
                stopped.push(target);
            }
        }
        stopped
    }

    /// What Resume should run again for a paused row.
    pub fn resume_target(&self, id: &str) -> Option<TransferRetry> {
        if self.stopping_ids.contains(id) {
            return None;
        }
        let task = self.task(id)?;
        if task.status != TransferStatus::Paused {
            return None;
        }
        task.retry.clone()
    }

    /// Resets a paused row back to queued state before Resume restarts it.
    pub fn prepare_resume(&mut self, id: &str, now_ms: u64) {
        if self.stopping_ids.contains(id) {
            return;
        }
        self.remove_deferred_resume(id);
        self.paused_ids.remove(id);
        self.preempted_ids.remove(id);
        self.discard_on_cancel_ids.remove(id);
        if self.task(id).is_some_and(is_top_level_download_batch) {
            self.clear_batch_children(id);
        } else {
            let children = self.child_ids(id);
            for child_id in &children {
                self.paused_ids.remove(child_id);
                self.preempted_ids.remove(child_id);
                self.stopping_ids.remove(child_id);
                self.discard_on_cancel_ids.remove(child_id);
                self.last_progress_ms.remove(child_id);
                self.remove_deferred_resume(child_id);
            }
        }
        if let Some(task) = self.task_mut(id) {
            task.status = TransferStatus::Pending;
            task.error = None;
            task.end_ms = None;
            task.start_ms = now_ms;
            task.speed = 0.0;
        }
        self.last_progress_ms.remove(id);
        self.record_job_change_for_family(id, now_ms);
        if let Some(parent_id) = self.batch_id_of(id) {
            self.record_job_change(&parent_id, now_ms);
        }
    }

    /// Promotes `id` to high priority, pausing at most one competing active
    /// SFTP transfer when the scheduler has no free slot and `id` is queued or
    /// paused, and prepares `id` to resume if it was paused.
    pub fn prioritize_transfer(
        &mut self,
        id: &str,
        now_ms: u64,
        has_capacity: bool,
    ) -> Option<PrioritizePlan> {
        if !self.can_prioritize(id) {
            return None;
        }
        let (tab_id, target_status, already_high) = {
            let task = self.task(id)?;
            (
                task.tab_id.clone(),
                task.status,
                task.priority == TransferPriority::High,
            )
        };

        let should_preempt = !has_capacity
            && !already_high
            && matches!(
                target_status,
                TransferStatus::Pending | TransferStatus::Paused
            );
        let mut preempted = Vec::new();
        if should_preempt {
            let victim = self
                .visible_top_level()
                .into_iter()
                .filter(|task| {
                    task.id != id
                        && task.tab_id == tab_id
                        && task.status == TransferStatus::Transferring
                        && task.priority == TransferPriority::Normal
                        && is_pausable_task(task)
                })
                .max_by_key(|task| task.start_ms)
                .map(|task| task.id.clone());
            if let Some(other_id) = victim
                && let Some(stop) = self.mark_paused(&other_id, now_ms)
            {
                self.preempted_ids.insert(other_id);
                preempted.push(stop);
            }
        }

        if let Some(task) = self.task_mut(id) {
            task.priority = TransferPriority::High;
        }

        let resume = if let Some(retry) = self.resume_target(id) {
            self.prepare_resume(id, now_ms);
            Some(retry)
        } else {
            None
        };

        Some(PrioritizePlan { preempted, resume })
    }

    /// Returns any preempted transfers whose tab no longer has an active
    /// high-priority transfer, so they automatically resume per tab.
    pub fn take_auto_resume_targets(&mut self) -> Vec<(String, TransferRetry)> {
        if self.preempted_ids.is_empty() {
            return Vec::new();
        }
        let active_high_tabs: HashSet<&str> = self
            .transfers
            .iter()
            .filter(|task| task.priority == TransferPriority::High && task.status.is_active())
            .map(|task| task.tab_id.as_str())
            .collect();
        let ready_ids: Vec<String> = self
            .transfers
            .iter()
            .rev()
            .filter(|task| self.preempted_ids.contains(&task.id))
            .filter(|task| !active_high_tabs.contains(task.tab_id.as_str()))
            .map(|task| task.id.clone())
            .collect();
        let mut targets = Vec::new();
        for id in ready_ids {
            self.preempted_ids.remove(&id);
            if self.stopping_ids.contains(&id) {
                self.enqueue_resume(&id, true);
                continue;
            }
            if let Some(retry) = self.resume_target(&id) {
                targets.push((id, retry));
            }
        }
        targets
    }

    /// Drains checkpoint files that are safe to delete after cancellation.
    pub fn take_pending_discards(&mut self) -> Vec<CheckpointDiscardTarget> {
        std::mem::take(&mut self.pending_discards)
    }

    /// Queues checkpoint deletion for `id` if the user explicitly cancelled it.
    pub(super) fn queue_discard_if_cancelled(&mut self, id: &str) {
        if self.discard_on_cancel_ids.remove(id)
            && let Some(target) = self.task(id).and_then(discard_target_from_task)
        {
            self.pending_discards.push(target);
        }
    }

    /// Marks an unfinished transfer cancelled and reports what the window
    /// should ask the service to cancel: its id and which service owns it.
    ///
    /// A batch marks its unfinished children cancelled too, so a cancelled
    /// folder never leaves files that look like they are still moving.
    /// Cancelling an already-paused row updates the state locally, queues its
    /// checkpoint for deletion immediately, and returns `None` because the
    /// backend task has already stopped.
    pub fn mark_cancelled(&mut self, id: &str, now_ms: u64) -> Option<(String, CancelTarget)> {
        let (cancel, batch_id, was_paused, discard_target, was_stopping, stop_ack) = {
            let task = self.task(id)?;
            if !task.status.is_unfinished() {
                return None;
            }
            (
                task.cancel.clone(),
                task.batch_id.clone(),
                task.status == TransferStatus::Paused,
                discard_target_from_task(task),
                self.stopping_ids.contains(id),
                is_prioritizable_sftp(task),
            )
        };
        self.remove_deferred_resume(id);
        self.paused_ids.remove(id);
        self.preempted_ids.remove(id);
        if let Some(task) = self.task_mut(id) {
            task.status = TransferStatus::Cancelled;
            task.end_ms = Some(now_ms);
            task.error = None;
            task.speed = 0.0;
        }
        let return_cancel = !was_paused && !was_stopping;
        if let Some(target) = discard_target {
            if was_paused && !was_stopping {
                self.pending_discards.push(target);
            } else {
                self.discard_on_cancel_ids.insert(id.to_owned());
                if return_cancel && stop_ack {
                    self.stopping_ids.insert(id.to_owned());
                }
            }
        } else if return_cancel && stop_ack {
            self.stopping_ids.insert(id.to_owned());
        }
        self.last_progress_ms.remove(id);
        let children = self.child_ids(id);
        for child_id in &children {
            self.cancel_child(child_id, now_ms);
        }
        if let Some(parent_id) = batch_id {
            self.sync_batch(&parent_id, None);
            self.record_job_change(&parent_id, now_ms);
        }
        self.record_job_change_for_family(id, now_ms);
        if return_cancel {
            Some((id.to_owned(), cancel))
        } else {
            None
        }
    }

    fn cancel_child(&mut self, child_id: &str, now_ms: u64) {
        let Some((unfinished, was_paused, was_stopping, target, stop_ack)) =
            self.task(child_id).map(|child| {
                (
                    child.status.is_unfinished(),
                    child.status == TransferStatus::Paused,
                    self.stopping_ids.contains(child_id),
                    discard_target_from_task(child),
                    is_prioritizable_sftp(child),
                )
            })
        else {
            return;
        };
        if !unfinished {
            return;
        }
        self.remove_deferred_resume(child_id);
        self.paused_ids.remove(child_id);
        self.preempted_ids.remove(child_id);
        if let Some(child) = self.task_mut(child_id) {
            child.status = TransferStatus::Cancelled;
            child.end_ms = Some(now_ms);
            child.error = None;
            child.speed = 0.0;
        }
        if let Some(target) = target {
            if was_paused && !was_stopping {
                self.pending_discards.push(target);
            } else {
                self.discard_on_cancel_ids.insert(child_id.to_owned());
                if !was_paused && !was_stopping && stop_ack {
                    self.stopping_ids.insert(child_id.to_owned());
                }
            }
        } else if !was_paused && !was_stopping && stop_ack {
            self.stopping_ids.insert(child_id.to_owned());
        }
        self.last_progress_ms.remove(child_id);
    }
}

fn discard_target_from_task(task: &TransferTask) -> Option<CheckpointDiscardTarget> {
    if task.cancel != CancelTarget::Sftp
        || !matches!(
            task.direction,
            TransferDirection::Upload | TransferDirection::Download
        )
    {
        return None;
    }
    if matches!(
        task.retry,
        Some(TransferRetry::UploadBatch { .. } | TransferRetry::DownloadBatch { .. })
    ) {
        return None;
    }
    if task.local_path.is_empty() && task.remote_path.is_empty() {
        return None;
    }
    Some(CheckpointDiscardTarget {
        tab_id: task.tab_id.clone(),
        transfer_id: task.id.clone(),
        direction: task.direction,
        local_path: task.local_path.clone(),
        remote_path: task.remote_path.clone(),
    })
}

pub(super) fn is_top_level_download_batch(task: &TransferTask) -> bool {
    task.batch_id.is_none()
        && task.direction == TransferDirection::Download
        && matches!(task.retry, Some(TransferRetry::DownloadBatch { .. }))
}

fn is_prioritizable_sftp(task: &TransferTask) -> bool {
    task.cancel == CancelTarget::Sftp
        && matches!(
            task.direction,
            TransferDirection::Upload | TransferDirection::Download
        )
        && task.retry.is_some()
}

fn is_pausable_task(task: &TransferTask) -> bool {
    task.status.is_active() && is_prioritizable_sftp(task)
}
