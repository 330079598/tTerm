//! The SFTP event handlers of [`super::TransferStore`].
//!
//! Uploads, downloads and deletions each have their own start, progress and
//! completion payloads; these handlers fold one payload into the rows the
//! store already holds. The pure query and lifecycle methods stay in the
//! parent module.

use tterm_core::events::sftp::delete::{
    DeleteBatchCompleteEvent, DeleteBatchStartEvent, DeleteProgressEvent,
};
use tterm_core::events::sftp::download::{
    DownloadBatchCompleteEvent, DownloadItemCompleteEvent, DownloadItemStartEvent,
    DownloadProgressEvent,
};
use tterm_core::events::sftp::upload::{
    UploadBatchCompleteEvent, UploadBatchStartEvent, UploadItemCompleteEvent,
    UploadItemProgressEvent, UploadItemStartEvent,
};
use tterm_core::sftp::view::transfer::{TransferDirection, TransferPriority, TransferStatus};

use super::cancel::CancelTarget;
use super::controls::DownloadNotice;
use super::{TransferRetry, TransferStore, TransferTask, measured_speed};

impl TransferStore {
    /// Starts or refreshes a top-level upload batch.
    pub(super) fn start_upload_batch(
        &mut self,
        tab_id: &str,
        payload: &UploadBatchStartEvent,
        now_ms: u64,
    ) {
        if self.is_late_update_blocked(&payload.batch_id) {
            return;
        }
        if let Some(batch) = self.task_mut(&payload.batch_id) {
            batch.transferred = 0;
        }
        // A retried batch reuses its id, so the previous attempt's items must
        // leave before the new ones arrive or they are counted twice.
        self.clear_batch_children(&payload.batch_id);
        self.last_progress_ms.remove(&payload.batch_id);
        let task = TransferTask {
            id: payload.batch_id.clone(),
            tab_id: tab_id.to_owned(),
            batch_id: None,
            direction: TransferDirection::Upload,
            file_name: payload.display_name.clone(),
            local_path: payload.local_path.clone(),
            remote_path: payload.remote_base_path.clone(),
            file_size: 0,
            transferred: 0,
            status: TransferStatus::Pending,
            start_ms: now_ms,
            end_ms: None,
            speed: 0.0,
            error: None,
            skipped: false,
            size_unknown: true,
            resumed_from: 0,
            parallelism: 0,
            priority: TransferPriority::Normal,
            retry: Some(TransferRetry::UploadBatch {
                tab_id: tab_id.to_owned(),
                local_paths: payload.local_paths.clone(),
                remote_base_path: payload.remote_base_path.clone(),
                conflict_policy: payload.conflict_policy,
                skip_existing: Some(true),
            }),
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
        self.record_job_change(&payload.batch_id, now_ms);
    }

    /// Starts or refreshes one upload item and its batch aggregate.
    pub(super) fn start_upload_item(
        &mut self,
        tab_id: &str,
        payload: &UploadItemStartEvent,
        now_ms: u64,
    ) {
        if self.is_item_start_blocked(&payload.transfer_id, payload.batch_id.as_deref()) {
            return;
        }
        let priority = self
            .task(&payload.transfer_id)
            .map_or(TransferPriority::Normal, |task| task.priority);
        let task = TransferTask {
            id: payload.transfer_id.clone(),
            tab_id: tab_id.to_owned(),
            batch_id: payload.batch_id.clone(),
            direction: TransferDirection::Upload,
            file_name: payload.file_name.clone(),
            local_path: payload.local_path.clone(),
            remote_path: payload.remote_path.clone(),
            file_size: payload.file_size,
            transferred: 0,
            status: if payload.queued {
                TransferStatus::Pending
            } else {
                TransferStatus::Transferring
            },
            start_ms: now_ms,
            end_ms: None,
            speed: 0.0,
            error: None,
            skipped: false,
            size_unknown: false,
            resumed_from: 0,
            parallelism: 0,
            priority,
            // A queued file has no resolved destination yet, so its retry
            // re-runs the batch under the policy it was started with.
            retry: Some(match &payload.queued_request {
                Some(queued) => TransferRetry::UploadBatch {
                    tab_id: tab_id.to_owned(),
                    local_paths: vec![payload.local_path.clone()],
                    remote_base_path: queued.remote_base_path.clone(),
                    conflict_policy: queued.conflict_policy,
                    skip_existing: queued.skip_existing,
                },
                None => TransferRetry::UploadFile {
                    tab_id: tab_id.to_owned(),
                    local_path: payload.local_path.clone(),
                    remote_path: payload.remote_path.clone(),
                },
            }),
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
        if !payload.queued
            && let Some(batch_id) = &payload.batch_id
        {
            self.sync_batch(batch_id, Some(TransferStatus::Transferring));
            self.record_job_change(batch_id, now_ms);
        }
        self.record_job_change(&payload.transfer_id, now_ms);
    }

    /// Applies one sampled upload progress snapshot.
    pub(super) fn upload_progress(&mut self, payload: &UploadItemProgressEvent, now_ms: u64) {
        if self.is_progress_blocked(&payload.transfer_id) {
            return;
        }
        if !self.accept_progress(&payload.transfer_id, payload.progress, now_ms) {
            return;
        }
        let Some(task) = self.task_mut(&payload.transfer_id) else {
            self.last_progress_ms.remove(&payload.transfer_id);
            return;
        };
        task.transferred = payload.transferred;
        task.file_size = payload.total;
        task.status = TransferStatus::Transferring;
        task.size_unknown = false;
        task.resumed_from = payload.resumed_from;
        task.parallelism = payload.parallelism;
        task.speed = measured_speed(
            payload.transferred,
            payload.resumed_from,
            task.start_ms,
            now_ms,
        );
        let batch_id = task.batch_id.clone();
        if let Some(batch_id) = batch_id {
            self.sync_batch(&batch_id, Some(TransferStatus::Transferring));
        }
    }

    /// Records one upload item's outcome.
    pub(super) fn finish_upload_item(&mut self, payload: &UploadItemCompleteEvent, now_ms: u64) {
        self.finish_item(
            &payload.transfer_id,
            payload.success,
            payload.cancelled,
            payload.error.clone(),
            payload.skipped,
            now_ms,
        );
    }

    /// Records an upload batch's final counters.
    pub(super) fn finish_upload_batch(&mut self, payload: &UploadBatchCompleteEvent, now_ms: u64) {
        let Some((status_before, was_stopping, ended)) = self.task(&payload.batch_id).map(|task| {
            (
                task.status,
                self.stopping_ids.contains(&task.id),
                task.end_ms.is_some(),
            )
        }) else {
            return;
        };
        if !was_stopping && ended {
            return;
        }
        let paused = self.is_paused_intent(&payload.batch_id);
        let explicit_cancel = was_stopping && status_before == TransferStatus::Cancelled;
        if payload.cancelled && !paused {
            self.cancel_children(&payload.batch_id, now_ms);
        }
        let any_child_failed = self
            .children_of(&payload.batch_id)
            .into_iter()
            .any(|child| child.status == TransferStatus::Failed);
        if let Some(batch) = self.task_mut(&payload.batch_id) {
            batch.end_ms = Some(now_ms);
            batch.speed = 0.0;
            if explicit_cancel {
                batch.status = TransferStatus::Cancelled;
                batch.error = None;
            } else if payload.cancelled {
                batch.status = if paused {
                    TransferStatus::Paused
                } else {
                    TransferStatus::Cancelled
                };
                batch.error = None;
            } else if let Some(error) = payload.error.clone() {
                batch.status = TransferStatus::Failed;
                batch.error = Some(error);
            } else if payload.failed > 0 || any_child_failed {
                batch.status = TransferStatus::Failed;
                batch.error = None;
            } else {
                batch.status = TransferStatus::Completed;
                batch.error = None;
                batch.transferred = batch.file_size;
            }
        }
        self.last_progress_ms.remove(&payload.batch_id);
        self.clear_child_progress(&payload.batch_id);
        self.confirm_batch_stopped(&payload.batch_id);
        self.record_job_change(&payload.batch_id, now_ms);
    }

    /// Replaces an upload batch's failure with the message the view localized.
    ///
    /// The view owns the catalogue, so only a batch that already failed may
    /// receive the text; a cancelled or successful batch keeps its empty error.
    pub(in crate::transfer_manager) fn set_upload_batch_error(
        &mut self,
        batch_id: &str,
        error: String,
    ) {
        if let Some(batch) = self.task_mut(batch_id)
            && batch.status == TransferStatus::Failed
        {
            batch.error = Some(error);
        }
    }

    /// Starts or refreshes one download item and its batch aggregate.
    pub(super) fn start_download_item(
        &mut self,
        tab_id: &str,
        payload: &DownloadItemStartEvent,
        now_ms: u64,
    ) {
        if self.is_item_start_blocked(&payload.transfer_id, Some(&payload.batch_id)) {
            return;
        }
        let task = TransferTask {
            id: payload.transfer_id.clone(),
            tab_id: tab_id.to_owned(),
            batch_id: Some(payload.batch_id.clone()),
            direction: TransferDirection::Download,
            file_name: payload.file_name.clone(),
            local_path: payload.local_path.clone(),
            remote_path: payload.remote_path.clone(),
            file_size: payload.file_size,
            transferred: 0,
            status: TransferStatus::Transferring,
            start_ms: now_ms,
            end_ms: None,
            speed: 0.0,
            error: None,
            skipped: false,
            size_unknown: false,
            resumed_from: 0,
            parallelism: 0,
            priority: TransferPriority::Normal,
            retry: Some(TransferRetry::DownloadFile {
                tab_id: tab_id.to_owned(),
                remote_path: payload.remote_path.clone(),
                local_path: payload.local_path.clone(),
            }),
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
        self.sync_batch(&payload.batch_id, Some(TransferStatus::Transferring));
        self.record_job_change(&payload.batch_id, now_ms);
        self.record_job_change(&payload.transfer_id, now_ms);
    }

    /// Applies one sampled download progress snapshot.
    pub(super) fn download_progress(&mut self, payload: &DownloadProgressEvent, now_ms: u64) {
        if self.is_progress_blocked(&payload.transfer_id) {
            return;
        }
        if !self.accept_progress(&payload.transfer_id, payload.progress, now_ms) {
            return;
        }
        let Some(task) = self.task_mut(&payload.transfer_id) else {
            self.last_progress_ms.remove(&payload.transfer_id);
            return;
        };
        task.transferred = payload.transferred;
        task.file_size = payload.total;
        task.local_path = payload.local_path.clone();
        task.remote_path = payload.remote_path.clone();
        task.status = TransferStatus::Transferring;
        task.size_unknown = false;
        task.resumed_from = payload.resumed_from;
        task.parallelism = payload.parallelism;
        task.speed = measured_speed(
            payload.transferred,
            payload.resumed_from,
            task.start_ms,
            now_ms,
        );
        let batch_id = task.batch_id.clone();
        if let Some(batch_id) = batch_id {
            self.sync_batch(&batch_id, Some(TransferStatus::Transferring));
        }
    }

    /// Records one download item's outcome.
    pub(super) fn finish_download_item(
        &mut self,
        payload: &DownloadItemCompleteEvent,
        now_ms: u64,
    ) {
        self.finish_item(
            &payload.transfer_id,
            payload.success,
            payload.cancelled,
            payload.error.clone(),
            payload.skipped,
            now_ms,
        );
    }

    /// Records a download batch's final totals.
    pub(super) fn finish_download_batch(
        &mut self,
        payload: &DownloadBatchCompleteEvent,
        now_ms: u64,
    ) {
        if self.is_manual_top_level_download(&payload.batch_id) {
            return;
        }
        let Some((status_before, was_stopping, start_ms, ended)) =
            self.task(&payload.batch_id).map(|task| {
                (
                    task.status,
                    self.stopping_ids.contains(&task.id),
                    task.start_ms,
                    task.end_ms.is_some(),
                )
            })
        else {
            return;
        };
        if !was_stopping && ended {
            return;
        }
        let paused = self.is_paused_intent(&payload.batch_id);
        let explicit_cancel = was_stopping && status_before == TransferStatus::Cancelled;
        if payload.cancelled && !paused {
            self.cancel_transferring_children(&payload.batch_id, now_ms);
        }
        let duration = now_ms.saturating_sub(start_ms);
        let measured = payload
            .transferred
            .saturating_sub(payload.skipped)
            .saturating_sub(payload.resumed);
        let Some(batch) = self.task_mut(&payload.batch_id) else {
            return;
        };
        batch.file_size = payload.total;
        batch.transferred = payload.transferred;
        batch.end_ms = Some(now_ms);
        batch.size_unknown = false;
        batch.skipped = payload.total > 0 && payload.skipped >= payload.total;
        if explicit_cancel {
            batch.status = TransferStatus::Cancelled;
            batch.error = None;
            batch.speed = 0.0;
        } else if payload.cancelled {
            batch.status = if paused {
                TransferStatus::Paused
            } else {
                TransferStatus::Cancelled
            };
            batch.error = None;
            batch.speed = 0.0;
        } else if let Some(error) = payload.error.clone() {
            batch.status = TransferStatus::Failed;
            batch.error = Some(error);
            batch.speed = 0.0;
        } else {
            batch.status = TransferStatus::Completed;
            batch.error = None;
            batch.speed = if duration > 0 {
                measured as f64 * 1000.0 / duration as f64
            } else {
                0.0
            };
        }
        self.last_progress_ms.remove(&payload.batch_id);
        self.clear_child_progress(&payload.batch_id);
        self.acknowledge_download(&payload.batch_id, DownloadNotice::Batch);
        self.record_job_change(&payload.batch_id, now_ms);
    }

    /// Starts a deletion row from its bounded pre-scan totals.
    pub(super) fn start_delete_batch(
        &mut self,
        tab_id: &str,
        payload: &DeleteBatchStartEvent,
        now_ms: u64,
    ) {
        if self.is_late_update_blocked(&payload.batch_id) {
            return;
        }
        let label = if payload.entries.is_empty() {
            "Delete".to_owned()
        } else {
            payload.entries.join(", ")
        };
        let task = TransferTask {
            id: payload.batch_id.clone(),
            tab_id: tab_id.to_owned(),
            batch_id: None,
            direction: TransferDirection::Delete,
            file_name: label.clone(),
            local_path: String::new(),
            remote_path: label,
            file_size: payload.total_entries as u64,
            transferred: 0,
            status: TransferStatus::Transferring,
            start_ms: now_ms,
            end_ms: None,
            speed: 0.0,
            error: None,
            skipped: false,
            size_unknown: payload.total_truncated,
            resumed_from: 0,
            parallelism: 0,
            priority: TransferPriority::Normal,
            retry: None,
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
    }

    /// Applies one sampled deletion snapshot.
    pub(super) fn delete_progress(&mut self, payload: &DeleteProgressEvent, now_ms: u64) {
        if self.is_late_update_blocked(&payload.batch_id) {
            return;
        }
        let Some(task) = self.task_mut(&payload.batch_id) else {
            return;
        };
        let transferred = (payload.deleted_directories + payload.deleted_files) as u64;
        let duration = now_ms.saturating_sub(task.start_ms);
        task.file_size = payload.total_entries as u64;
        task.transferred = transferred;
        task.status = TransferStatus::Transferring;
        task.size_unknown = payload.total_truncated;
        if !payload.current_path.is_empty() {
            task.remote_path.clone_from(&payload.current_path);
        }
        task.speed = if duration > 0 {
            transferred as f64 * 1000.0 / duration as f64
        } else {
            0.0
        };
    }

    /// Records a deletion's final counters.
    pub(super) fn finish_delete_batch(&mut self, payload: &DeleteBatchCompleteEvent, now_ms: u64) {
        let Some(task) = self.task_mut(&payload.batch_id) else {
            return;
        };
        if task.end_ms.is_some() {
            return;
        }
        let transferred = (payload.deleted_directories + payload.deleted_files) as u64;
        task.end_ms = Some(now_ms);
        task.file_size = payload.total_entries as u64;
        task.transferred = transferred;
        task.size_unknown = payload.total_truncated;
        if payload.cancelled {
            task.status = TransferStatus::Cancelled;
            task.error = None;
            task.speed = 0.0;
        } else if payload.error.is_some() || payload.failed > 0 {
            task.status = TransferStatus::Failed;
            task.error.clone_from(&payload.error);
        } else {
            task.status = TransferStatus::Completed;
            task.error = None;
            task.transferred = payload.total_entries as u64;
            task.speed = 0.0;
        }
    }

    /// Records one item's outcome and refreshes its batch.
    fn finish_item(
        &mut self,
        id: &str,
        success: bool,
        cancelled: bool,
        error: Option<String>,
        skipped: bool,
        now_ms: u64,
    ) {
        if self.is_top_level_download(id) {
            return;
        }
        let Some((
            status,
            batch_id,
            file_size,
            transferred,
            resumed_from,
            start_ms,
            was_stopping,
            ended,
        )) = self.task(id).map(|task| {
            (
                task.status,
                task.batch_id.clone(),
                task.file_size,
                task.transferred,
                task.resumed_from,
                task.start_ms,
                self.stopping_ids.contains(id),
                task.end_ms.is_some(),
            )
        })
        else {
            return;
        };
        if !was_stopping && ended {
            return;
        }
        let paused = self.is_paused_intent(id);
        let explicit_cancel = self.discard_on_cancel_ids.contains(id)
            || (was_stopping && status == TransferStatus::Cancelled);
        let duration = now_ms.saturating_sub(start_ms);
        let completed_size = if file_size > 0 {
            file_size
        } else {
            transferred
        };
        let mut clear_pause = false;
        let mut cancelled_outcome = false;
        if let Some(task) = self.task_mut(id) {
            task.end_ms = Some(now_ms);
            if success {
                if explicit_cancel {
                    task.status = TransferStatus::Cancelled;
                    task.error = None;
                    task.speed = 0.0;
                    cancelled_outcome = true;
                } else {
                    let actual = if skipped {
                        0
                    } else {
                        completed_size.saturating_sub(resumed_from)
                    };
                    task.status = TransferStatus::Completed;
                    task.file_size = completed_size;
                    task.transferred = completed_size;
                    task.skipped = skipped;
                    task.error = None;
                    task.speed = if duration > 0 {
                        actual as f64 * 1000.0 / duration as f64
                    } else {
                        0.0
                    };
                    clear_pause = true;
                }
            } else if cancelled {
                if paused && !explicit_cancel {
                    task.status = TransferStatus::Paused;
                    task.error = None;
                    task.speed = 0.0;
                } else {
                    task.status = TransferStatus::Cancelled;
                    task.error = None;
                    task.speed = 0.0;
                    cancelled_outcome = true;
                }
            } else if explicit_cancel {
                task.status = TransferStatus::Cancelled;
                task.error = None;
                task.speed = 0.0;
                cancelled_outcome = true;
            } else {
                task.status = TransferStatus::Failed;
                task.error = error;
                task.speed = 0.0;
                clear_pause = true;
            }
        }
        if clear_pause {
            self.paused_ids.remove(id);
        }
        self.confirm_stopped(id);
        if cancelled_outcome || (cancelled && !paused) {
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

    /// Recomputes a batch's total size, transferred bytes, speed and status
    /// from its children.
    pub(super) fn sync_batch(&mut self, batch_id: &str, fallback: Option<TransferStatus>) {
        let mut file_size = 0_u64;
        let mut transferred = 0_u64;
        let mut speed = 0.0_f64;
        let mut has_failed = false;
        let mut has_active = false;
        let mut has_paused = false;
        for child in self
            .transfers
            .iter()
            .filter(|task| task.batch_id.as_deref() == Some(batch_id))
        {
            file_size = file_size.saturating_add(child.file_size);
            transferred = transferred.saturating_add(child.transferred);
            speed += child.speed;
            has_failed |= child.status == TransferStatus::Failed;
            has_active |= child.status.is_active();
            has_paused |= child.status == TransferStatus::Paused;
        }
        let batch_paused = self.paused_ids.contains(batch_id);
        let batch_status = self.task(batch_id).map(|task| task.status);
        let Some(batch) = self.task_mut(batch_id) else {
            return;
        };
        batch.file_size = file_size;
        batch.transferred = transferred;
        batch.speed = speed;
        if file_size > 0 {
            batch.size_unknown = false;
        }
        if batch_status == Some(TransferStatus::Cancelled) {
            batch.status = TransferStatus::Cancelled;
            return;
        }
        batch.status = fallback.unwrap_or(if has_failed {
            TransferStatus::Failed
        } else if has_active {
            TransferStatus::Transferring
        } else if has_paused || batch_paused {
            TransferStatus::Paused
        } else {
            TransferStatus::Pending
        });
    }

    /// Marks every child of `batch_id` cancelled, as a cancelled upload batch
    /// reports that the whole batch stopped rather than which files it had
    /// already finished.
    fn cancel_children(&mut self, batch_id: &str, now_ms: u64) {
        for child_id in self.child_ids(batch_id) {
            if let Some(child) = self.task_mut(&child_id) {
                child.status = TransferStatus::Cancelled;
                child.end_ms = Some(now_ms);
                child.error = None;
                child.speed = 0.0;
            }
            if !self.stopping_ids.contains(&child_id) {
                self.queue_discard_if_cancelled(&child_id);
            }
            self.last_progress_ms.remove(&child_id);
            self.record_job_change(&child_id, now_ms);
        }
    }

    /// Marks every transferring child of `batch_id` cancelled, as the
    /// download batch completion does.
    fn cancel_transferring_children(&mut self, batch_id: &str, now_ms: u64) {
        for child_id in self.child_ids(batch_id) {
            if let Some(child) = self.task_mut(&child_id)
                && child.status == TransferStatus::Transferring
            {
                child.status = TransferStatus::Cancelled;
                child.end_ms = Some(now_ms);
                child.error = None;
                child.speed = 0.0;
            }
            self.last_progress_ms.remove(&child_id);
            self.record_job_change(&child_id, now_ms);
        }
    }

    /// Forgets the throttle entry of every child of `batch_id`.
    fn clear_child_progress(&mut self, batch_id: &str) {
        for child in self
            .transfers
            .iter()
            .filter(|task| task.batch_id.as_deref() == Some(batch_id))
        {
            self.last_progress_ms.remove(&child.id);
        }
    }
}
