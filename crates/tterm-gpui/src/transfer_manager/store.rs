//! The window-scoped transfer list, as a pure state machine.
//!
//! The SFTP service reports uploads, downloads and deletions as separate
//! events; commands that run on the server, such as compress and extract,
//! report nothing until they finish. This store folds every event into the
//! rows the transfer panel draws and keeps the timestamp injection explicit,
//! so progress throttling and speed calculation are testable without a
//! runtime.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub mod cancel;
mod controls;
mod events;
pub mod jobs;
mod removal;
mod zmodem;

pub use self::controls::CheckpointDiscardTarget;
pub use self::jobs::TransferJobChange;

use self::cancel::CancelTarget;
use self::controls::{DeferredResume, DownloadNotice, is_top_level_download_batch};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_core::sftp::view::transfer::{
    TransferDirection, TransferPriority, TransferStatus, TransferSummary, TransferSummaryItem,
    is_remote_operation, summarize_transfers,
};

/// Why a finished transfer can be run again.
///
/// The inputs are kept as plain data rather than closures, so the store can be
/// cloned, compared and tested. The window turns one into the matching service
/// call when the user presses Retry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransferRetry {
    /// Upload one file to the destination it already resolved.
    UploadFile {
        /// The tab that owns the connection.
        tab_id: String,
        /// The local source path.
        local_path: String,
        /// The remote destination.
        remote_path: String,
    },
    /// Re-run a whole upload batch, skipping files an earlier attempt finished.
    UploadBatch {
        /// The tab that owns the connection.
        tab_id: String,
        /// Every path the batch was started with.
        local_paths: Vec<String>,
        /// The remote directory the paths land in.
        remote_base_path: String,
        /// The policy the batch was started under.
        conflict_policy: ConflictPolicy,
        /// Whether an existing destination should be skipped on the retry.
        skip_existing: Option<bool>,
    },
    /// Download one file to the destination it already resolved.
    DownloadFile {
        /// The tab that owns the connection.
        tab_id: String,
        /// The remote source path.
        remote_path: String,
        /// The local destination.
        local_path: String,
    },
    /// Re-run a whole download batch, skipping files already present.
    DownloadBatch {
        /// The tab that owns the connection.
        tab_id: String,
        /// Every remote path the batch was started with.
        remote_paths: Vec<String>,
        /// The local directory the paths land in.
        local_parent_path: String,
        /// The policy the batch was started under, when the caller chose one.
        conflict_policy: Option<ConflictPolicy>,
    },
}

/// The inputs for a manual download batch registration.
///
/// A download batch has no start event: the caller registers its row before
/// asking the service to fetch the paths. The fields are grouped so the
/// registration stays within the function-argument limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadBatchRegistration {
    /// The batch id the service reports under.
    pub id: String,
    /// The tab that owns the connection.
    pub tab_id: String,
    /// The label the panel shows.
    pub display_name: String,
    /// Every remote path in the batch.
    pub remote_paths: Vec<String>,
    /// The local directory the paths land in.
    pub local_parent_path: String,
    /// The policy the batch runs under, when the caller chose one.
    pub conflict_policy: Option<ConflictPolicy>,
}

/// One row of the transfer panel.
#[derive(Clone, Debug, PartialEq)]
pub struct TransferTask {
    /// The transfer or batch id the service reports under.
    pub id: String,
    /// The tab that owns the connection.
    pub tab_id: String,
    /// The containing batch, for a file that belongs to one.
    pub batch_id: Option<String>,
    /// What the transfer moves, or which command it runs.
    pub direction: TransferDirection,
    /// The label the panel shows.
    pub file_name: String,
    /// The local path, used as the subtitle of a download.
    pub local_path: String,
    /// The remote path, used as the subtitle of everything else.
    pub remote_path: String,
    /// The planned size in bytes, or items for a delete.
    pub file_size: u64,
    /// The bytes or items accounted for so far.
    pub transferred: u64,
    /// Where the transfer is in its life.
    pub status: TransferStatus,
    /// When the transfer started, in Unix milliseconds.
    pub start_ms: u64,
    /// When the transfer stopped, in Unix milliseconds.
    pub end_ms: Option<u64>,
    /// Bytes per second, or items per second for a delete.
    pub speed: f64,
    /// The failure the service reported.
    pub error: Option<String>,
    /// The destination already held the source, so no bytes moved this run.
    pub skipped: bool,
    /// The total size is not known yet, as for a folder before it is walked.
    pub size_unknown: bool,
    /// Bytes retained from an earlier attempt, excluded from this run's speed.
    pub resumed_from: u64,
    /// The transfer lanes the engine selected.
    pub parallelism: u32,
    /// Queue scheduling priority for this transfer.
    pub priority: TransferPriority,
    /// What to run again after a failure or a cancellation.
    pub retry: Option<TransferRetry>,
    /// Which service call cancelling this row makes.
    pub cancel: CancelTarget,
}

/// The section a flattened panel row belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSection {
    /// Transfers that are pending, moving, or paused.
    Active,
    /// Transfers that finished, failed or were cancelled.
    History,
}

/// One row of the flat panel list, in paint order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PanelRow {
    /// A section title with the number of top-level transfers below it.
    Section {
        /// Which section this title starts.
        section: PanelSection,
        /// How many top-level transfers it contains.
        count: usize,
    },
    /// One transfer card; `nested` marks a file inside an expanded batch.
    Task {
        /// The task id the row draws.
        id: String,
        /// Whether the row is indented under its batch.
        nested: bool,
    },
}

/// The transfer panel's state for one window.
#[derive(Debug, Default)]
pub struct TransferStore {
    transfers: Vec<TransferTask>,
    expanded_batches: HashSet<String>,
    last_progress_ms: HashMap<String, u64>,
    paused_ids: HashSet<String>,
    /// Transfers temporarily paused so a prioritized transfer can run first.
    preempted_ids: HashSet<String>,
    /// Cancelled transfers waiting for backend stop before deleting `.tterm.part`.
    discard_on_cancel_ids: HashSet<String>,
    /// Checkpoints ready to be deleted by the window hook.
    pending_discards: Vec<CheckpointDiscardTarget>,
    /// Transfers whose backend stop was requested and not acknowledged yet.
    stopping_ids: HashSet<String>,
    /// Ordered resume or retry clicks waiting for a stop acknowledgement.
    deferred_resumes: Vec<DeferredResume>,
    /// The first of two independent notices for a stopping directory download.
    download_notices: HashMap<String, DownloadNotice>,
    /// Job ids already queued or restored for persistence.
    job_ids: HashSet<String>,
    /// Persistence changes waiting for the window to apply.
    job_changes: Vec<TransferJobChange>,
}

impl TransferStore {
    /// The minimum gap between two sampled progress updates for one transfer.
    ///
    /// This matches the WebView's guard against bursts; an update at 100%
    /// always passes so a transfer never stops just short of the bar's end.
    pub const PROGRESS_THROTTLE_MS: u64 = 50;

    /// Builds an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one SFTP event with an explicit timestamp.
    ///
    /// Returns whether the event was a transfer event this store handles.
    /// Events that name a row the store no longer holds are still reported as
    /// handled, matching the WebView's listeners, which ignore stale ids.
    pub fn apply_sftp_event_at(&mut self, event: &SftpEvent, now_ms: u64) -> bool {
        match event {
            SftpEvent::UploadBatchStart { tab_id, payload } => {
                self.start_upload_batch(tab_id, payload, now_ms);
                true
            }
            SftpEvent::UploadItemStart { tab_id, payload } => {
                self.start_upload_item(tab_id, payload, now_ms);
                true
            }
            SftpEvent::UploadProgress { payload, .. } => {
                self.upload_progress(payload, now_ms);
                true
            }
            SftpEvent::UploadItemComplete { payload, .. } => {
                self.finish_upload_item(payload, now_ms);
                true
            }
            SftpEvent::UploadBatchComplete { payload, .. } => {
                self.finish_upload_batch(payload, now_ms);
                true
            }
            SftpEvent::DownloadItemStart { tab_id, payload } => {
                self.start_download_item(tab_id, payload, now_ms);
                true
            }
            SftpEvent::DownloadProgress { payload, .. } => {
                self.download_progress(payload, now_ms);
                true
            }
            SftpEvent::DownloadItemComplete { payload, .. } => {
                self.finish_download_item(payload, now_ms);
                true
            }
            SftpEvent::DownloadBatchComplete { payload, .. } => {
                self.finish_download_batch(payload, now_ms);
                true
            }
            SftpEvent::DeleteBatchStart { tab_id, payload } => {
                self.start_delete_batch(tab_id, payload, now_ms);
                true
            }
            SftpEvent::DeleteProgress { payload, .. } => {
                self.delete_progress(payload, now_ms);
                true
            }
            SftpEvent::DeleteBatchComplete { payload, .. } => {
                self.finish_delete_batch(payload, now_ms);
                true
            }
            SftpEvent::ExternalEditChanged(_) => false,
        }
    }

    /// Applies one SFTP event using the current Unix time.
    pub fn apply_sftp_event(&mut self, event: &SftpEvent) -> bool {
        self.apply_sftp_event_at(event, now_unix_ms())
    }

    /// Registers a single-file download that the caller is about to start.
    ///
    /// A single-file download has no batch start event. The row is pending
    /// until `DownloadItemStart`, a progress event, or [`Self::finish_download`]
    /// reaches the store.
    pub fn register_download_file(
        &mut self,
        id: &str,
        tab_id: &str,
        file_name: &str,
        remote_path: &str,
        local_path: &str,
        now_ms: u64,
    ) -> bool {
        if self.is_late_update_blocked(id) {
            return false;
        }
        let task = TransferTask {
            id: id.to_owned(),
            tab_id: tab_id.to_owned(),
            batch_id: None,
            direction: TransferDirection::Download,
            file_name: file_name.to_owned(),
            local_path: local_path.to_owned(),
            remote_path: remote_path.to_owned(),
            file_size: 0,
            transferred: 0,
            status: TransferStatus::Pending,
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
                remote_path: remote_path.to_owned(),
                local_path: local_path.to_owned(),
            }),
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
        self.record_job_change(id, now_ms);
        true
    }

    /// Registers a download batch that the caller is about to start.
    ///
    /// Its size stays unknown until the aggregate progress or completion
    /// reports it, as a folder is walked only after the batch begins.
    pub fn register_download_batch(
        &mut self,
        registration: DownloadBatchRegistration,
        now_ms: u64,
    ) -> bool {
        if self.is_late_update_blocked(&registration.id) {
            return false;
        }
        let remote_path = registration.remote_paths.join(", ");
        let task = TransferTask {
            id: registration.id.clone(),
            tab_id: registration.tab_id.clone(),
            batch_id: None,
            direction: TransferDirection::Download,
            file_name: registration.display_name,
            local_path: registration.local_parent_path.clone(),
            remote_path,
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
            retry: Some(TransferRetry::DownloadBatch {
                tab_id: registration.tab_id,
                remote_paths: registration.remote_paths,
                local_parent_path: registration.local_parent_path,
                conflict_policy: registration.conflict_policy,
            }),
            cancel: CancelTarget::Sftp,
        };
        self.upsert(task);
        self.record_job_change(&registration.id, now_ms);
        true
    }

    /// Registers a server command that reports no start event of its own.
    ///
    /// Compress and extract run on the server and only announce their result,
    /// so the caller inserts the row before invoking the command.
    pub fn register_remote_operation(
        &mut self,
        id: &str,
        tab_id: &str,
        direction: TransferDirection,
        file_name: &str,
        remote_path: &str,
        now_ms: u64,
    ) -> bool {
        if self.is_late_update_blocked(id) {
            return false;
        }
        let task = TransferTask {
            id: id.to_owned(),
            tab_id: tab_id.to_owned(),
            batch_id: None,
            direction,
            file_name: file_name.to_owned(),
            local_path: String::new(),
            remote_path: remote_path.to_owned(),
            file_size: 0,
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
            retry: None,
            cancel: if is_remote_operation(direction) {
                CancelTarget::RemoteOperation
            } else {
                CancelTarget::Sftp
            },
        };
        self.upsert(task);
        true
    }

    /// Records the outcome of a download the caller started manually.
    pub fn finish_download(&mut self, id: &str, outcome: Result<(), String>, now_ms: u64) {
        self.finish_download_impl(id, outcome, now_ms);
    }

    /// Records the outcome of a server command.
    ///
    /// The inner `bool` of `Ok` is the service's cancelled flag; the outer
    /// error is a batch-level failure.
    pub fn finish_remote_operation(
        &mut self,
        id: &str,
        outcome: Result<bool, String>,
        now_ms: u64,
    ) {
        let Some(task) = self.task_mut(id) else {
            return;
        };
        if task.end_ms.is_some() {
            return;
        }
        task.end_ms = Some(now_ms);
        task.speed = 0.0;
        match outcome {
            Ok(true) => {
                task.status = TransferStatus::Cancelled;
                task.error = None;
            }
            Ok(false) => {
                task.status = TransferStatus::Completed;
                task.error = None;
            }
            Err(error) => {
                task.status = TransferStatus::Failed;
                task.error = Some(error);
            }
        }
        self.last_progress_ms.remove(id);
    }

    /// Opens or closes one batch's files in the panel.
    pub fn toggle_batch_expanded(&mut self, batch_id: &str) {
        if !self.expanded_batches.remove(batch_id) {
            self.expanded_batches.insert(batch_id.to_owned());
        }
    }

    /// Whether a batch's files are shown under it.
    pub fn is_batch_expanded(&self, batch_id: &str) -> bool {
        self.expanded_batches.contains(batch_id)
    }

    /// What Retry should run again, when the row can be retried.
    pub fn retry_target(&self, id: &str) -> Option<TransferRetry> {
        if self.stopping_ids.contains(id) {
            return None;
        }
        let task = self.task(id)?;
        if task.status.is_active()
            || !matches!(
                task.status,
                TransferStatus::Failed | TransferStatus::Cancelled
            )
        {
            return None;
        }
        task.retry.clone()
    }

    /// Resets a row before Retry runs it again.
    pub fn prepare_retry(&mut self, id: &str, now_ms: u64) {
        if self.stopping_ids.contains(id) {
            return;
        }
        self.remove_deferred_resume(id);
        self.paused_ids.remove(id);
        self.preempted_ids.remove(id);
        self.discard_on_cancel_ids.remove(id);
        let is_download_batch = self.task(id).is_some_and(is_top_level_download_batch);
        let children = self.child_ids(id);
        for child_id in &children {
            self.paused_ids.remove(child_id);
            self.preempted_ids.remove(child_id);
            self.discard_on_cancel_ids.remove(child_id);
            self.remove_deferred_resume(child_id);
        }
        if is_download_batch {
            self.clear_batch_children(id);
        }
        if let Some(task) = self.task_mut(id) {
            task.status = TransferStatus::Transferring;
            task.error = None;
            task.end_ms = None;
            task.start_ms = now_ms;
            task.speed = 0.0;
            if is_download_batch {
                task.file_size = 0;
                task.transferred = 0;
                task.skipped = false;
                task.size_unknown = true;
            }
        }
        self.last_progress_ms.remove(id);
        self.record_job_change(id, now_ms);
    }

    /// Marks a retry that could not reach its service as failed again, so the
    /// row keeps its retry target instead of hanging as pending.
    pub fn mark_retry_failed(&mut self, id: &str, error: String, now_ms: u64) {
        self.remove_deferred_resume(id);
        self.confirm_batch_stopped(id);
        self.stopping_ids.remove(id);
        self.paused_ids.remove(id);
        self.preempted_ids.remove(id);
        self.discard_on_cancel_ids.remove(id);
        let Some(task) = self.task_mut(id) else {
            return;
        };
        task.status = TransferStatus::Failed;
        task.error = Some(error);
        task.end_ms = Some(now_ms);
        task.speed = 0.0;
        self.last_progress_ms.remove(id);
        self.record_job_change(id, now_ms);
    }

    /// The task `id` names, when the store still holds it.
    pub fn task(&self, id: &str) -> Option<&TransferTask> {
        self.transfers.iter().find(|task| task.id == id)
    }

    /// Every top-level transfer, newest first.
    pub fn visible_top_level(&self) -> Vec<&TransferTask> {
        self.transfers
            .iter()
            .filter(|task| task.batch_id.is_none())
            .collect()
    }

    /// The files of `batch_id`, oldest first.
    pub fn children_of(&self, batch_id: &str) -> Vec<&TransferTask> {
        let mut children: Vec<&TransferTask> = self
            .transfers
            .iter()
            .filter(|task| task.batch_id.as_deref() == Some(batch_id))
            .collect();
        children.sort_by(|left, right| {
            left.start_ms
                .cmp(&right.start_ms)
                .then_with(|| left.id.cmp(&right.id))
        });
        children
    }

    /// The title-bar summary of the top-level transfers.
    pub fn summary(&self) -> TransferSummary {
        let items: Vec<TransferSummaryItem> = self
            .visible_top_level()
            .into_iter()
            .map(|task| TransferSummaryItem {
                direction: task.direction,
                status: task.status,
                file_size: task.file_size,
                transferred: task.transferred,
                size_unknown: task.size_unknown,
            })
            .collect();
        summarize_transfers(&items)
    }

    /// Whether any transfer, including a batch child, is still active.
    pub fn has_active(&self) -> bool {
        self.transfers.iter().any(|task| task.status.is_active())
    }

    /// Counts transfers a restart would interrupt, including hidden batch children.
    pub fn active_count(&self) -> usize {
        self.transfers
            .iter()
            .filter(|task| task.status.is_active())
            .count()
    }

    /// How many active transfers the tabs `tab_ids` own.
    ///
    /// Only top-level rows count: a batch and its files share one card, so
    /// closing the tab hides one progress entry, not each file's.
    pub fn active_count_for_tabs(&self, tab_ids: &[String]) -> usize {
        let owned = tab_ids
            .iter()
            .map(String::as_str)
            .collect::<HashSet<&str>>();
        self.visible_top_level()
            .into_iter()
            .filter(|task| task.status.is_active() && owned.contains(task.tab_id.as_str()))
            .count()
    }

    /// Whether a top-level transfer has finished.
    pub fn has_completed(&self) -> bool {
        self.visible_top_level()
            .into_iter()
            .any(|task| !task.status.is_unfinished())
    }

    /// The panel's rows in paint order: section titles, top-level cards, and
    /// the files of every expanded batch.
    pub fn flattened_rows(&self) -> Vec<PanelRow> {
        let mut rows = Vec::new();
        let visible: Vec<&TransferTask> = self.visible_top_level();
        let mut active: Vec<&TransferTask> = visible
            .iter()
            .copied()
            .filter(|task| task.status.is_unfinished())
            .collect();
        // Keep actively moving rows first, then high-priority queued rows.
        active.sort_by_key(|task| match (task.status, task.priority) {
            (TransferStatus::Transferring, _) => 0_u8,
            (TransferStatus::Pending, TransferPriority::High) => 1_u8,
            (TransferStatus::Pending, TransferPriority::Normal) => 2_u8,
            (TransferStatus::Paused, TransferPriority::High) => 3_u8,
            _ => 4_u8,
        });
        let history: Vec<&TransferTask> = visible
            .iter()
            .copied()
            .filter(|task| !task.status.is_unfinished())
            .collect();
        self.push_section(&mut rows, PanelSection::Active, &active);
        self.push_section(&mut rows, PanelSection::History, &history);
        rows
    }

    /// Appends one section title and its cards to `rows`.
    fn push_section(
        &self,
        rows: &mut Vec<PanelRow>,
        section: PanelSection,
        tasks: &[&TransferTask],
    ) {
        if tasks.is_empty() {
            return;
        }
        rows.push(PanelRow::Section {
            section,
            count: tasks.len(),
        });
        for task in tasks {
            rows.push(PanelRow::Task {
                id: task.id.clone(),
                nested: false,
            });
            if !self.expanded_batches.contains(&task.id) {
                continue;
            }
            for child in self.children_of(&task.id) {
                rows.push(PanelRow::Task {
                    id: child.id.clone(),
                    nested: true,
                });
            }
        }
    }

    /// Inserts a task, or replaces the fields of a row that already holds its
    /// id. A new row goes to the front, as the WebView prepends it.
    fn upsert(&mut self, task: TransferTask) {
        if let Some(existing) = self.transfers.iter_mut().find(|held| held.id == task.id) {
            let start_ms = existing.start_ms;
            let transferred = existing.transferred;
            let priority = existing.priority;
            *existing = task;
            existing.start_ms = start_ms;
            existing.transferred = transferred;
            existing.priority = priority;
            return;
        }
        self.transfers.insert(0, task);
    }

    /// The batch whose child `id` is, when it is a child.
    fn batch_id_of(&self, id: &str) -> Option<String> {
        self.task(id).and_then(|task| task.batch_id.clone())
    }

    /// The ids of every child of `batch_id`.
    fn child_ids(&self, batch_id: &str) -> Vec<String> {
        self.transfers
            .iter()
            .filter(|task| task.batch_id.as_deref() == Some(batch_id))
            .map(|task| task.id.clone())
            .collect()
    }

    /// A mutable task by id.
    fn task_mut(&mut self, id: &str) -> Option<&mut TransferTask> {
        self.transfers.iter_mut().find(|task| task.id == id)
    }

    /// Whether a cancelled SFTP row must stay until its backend stop is acknowledged.
    fn is_retained_until_stopped(&self, task: &TransferTask) -> bool {
        task.cancel == CancelTarget::Sftp
            && task.status == TransferStatus::Cancelled
            && self.stopping_ids.contains(&task.id)
    }

    /// Whether a progress sample for `id` should be applied.
    fn accept_progress(&mut self, id: &str, progress: u32, now_ms: u64) -> bool {
        if progress < 100
            && self
                .last_progress_ms
                .get(id)
                .is_some_and(|last| now_ms.saturating_sub(*last) < Self::PROGRESS_THROTTLE_MS)
        {
            return false;
        }
        self.last_progress_ms.insert(id.to_owned(), now_ms);
        true
    }
}

/// The current Unix time in milliseconds.
pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// A transfer's speed, excluding bytes retained from an earlier attempt.
fn measured_speed(transferred: u64, resumed_from: u64, start_ms: u64, now_ms: u64) -> f64 {
    let duration = now_ms.saturating_sub(start_ms);
    if duration == 0 {
        return 0.0;
    }
    let measured = transferred.saturating_sub(resumed_from);
    measured as f64 * 1000.0 / duration as f64
}

/// Whether an error message reports cancellation rather than failure.
fn is_cancellation(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("cancelled") || lower.contains("canceled")
}
