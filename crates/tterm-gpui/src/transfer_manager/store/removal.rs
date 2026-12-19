//! Removing transfers and their per-row state.
//!
//! One removal path clears every side map and core bookkeeping entry, so
//! batches and their children leave together until the backend acknowledges a
//! cancelled parent's stop.

use std::collections::HashSet;

use tterm_core::sftp::internal::api::transfer_scheduler;
use tterm_core::sftp::internal::transfer::owner::forget_stopped;

use super::TransferStore;

impl TransferStore {
    /// Removes one transfer, and every child when it is a batch.
    pub fn remove(&mut self, id: &str) -> bool {
        let parent_id = self.batch_id_of(id);
        let retained = self
            .task(id)
            .is_some_and(|task| self.is_retained_until_stopped(task))
            || parent_id
                .as_deref()
                .and_then(|parent_id| self.task(parent_id))
                .is_some_and(|task| self.is_retained_until_stopped(task));
        if retained {
            return false;
        }
        let mut ids = self.child_ids(id);
        ids.push(id.to_owned());
        let removed = self.remove_ids(ids.into_iter().collect());
        if removed && let Some(parent_id) = parent_id {
            self.sync_batch(&parent_id, None);
        }
        removed
    }

    /// Drops every finished top-level transfer and its children.
    ///
    /// A batch that is still active, paused, or waiting for a cancelled stop
    /// acknowledgement keeps all of its children.
    pub fn clear_completed(&mut self) -> bool {
        let kept_batches: HashSet<String> = self
            .transfers
            .iter()
            .filter(|task| {
                task.batch_id.is_none()
                    && (task.status.is_unfinished() || self.is_retained_until_stopped(task))
            })
            .map(|task| task.id.clone())
            .collect();
        let ids: HashSet<String> = self
            .transfers
            .iter()
            .filter(|task| {
                let keep = self.is_retained_until_stopped(task)
                    || match &task.batch_id {
                        Some(batch_id) => kept_batches.contains(batch_id),
                        None => task.status.is_unfinished(),
                    };
                !keep
            })
            .map(|task| task.id.clone())
            .collect();
        self.remove_ids(ids)
    }

    /// Removes every child of `batch_id` and drops its core bookkeeping.
    pub(super) fn clear_batch_children(&mut self, batch_id: &str) {
        if self
            .task(batch_id)
            .is_some_and(|task| self.is_retained_until_stopped(task))
        {
            return;
        }
        let ids: HashSet<String> = self
            .transfers
            .iter()
            .filter(|task| {
                task.batch_id.as_deref() == Some(batch_id) && !self.is_retained_until_stopped(task)
            })
            .map(|task| task.id.clone())
            .collect();
        self.remove_ids(ids);
    }

    fn remove_ids(&mut self, ids: HashSet<String>) -> bool {
        if ids.is_empty() {
            return false;
        }
        let mut removed = HashSet::new();
        self.transfers.retain(|task| {
            if ids.contains(&task.id) {
                forget_stopped(&task.tab_id, &task.id);
                transfer_scheduler().discard_pending_priority(&task.id);
                removed.insert(task.id.clone());
                false
            } else {
                true
            }
        });
        if removed.is_empty() {
            return false;
        }
        self.last_progress_ms.retain(|id, _| !removed.contains(id));
        self.paused_ids.retain(|id| !removed.contains(id));
        self.preempted_ids.retain(|id| !removed.contains(id));
        self.stopping_ids.retain(|id| !removed.contains(id));
        self.discard_on_cancel_ids
            .retain(|id| !removed.contains(id));
        self.download_notices.retain(|id, _| !removed.contains(id));
        self.deferred_resumes
            .retain(|request| !removed.contains(&request.id));
        self.expanded_batches.retain(|id| !removed.contains(id));
        self.record_jobs_removed(&removed);
        true
    }
}
