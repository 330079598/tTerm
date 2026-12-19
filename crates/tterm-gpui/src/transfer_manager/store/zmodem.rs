//! The ZMODEM events of [`super::TransferStore`].
//!
//! ZMODEM reports three typed updates per file, the same shape the SFTP
//! service uses for one item, but its start event carries the display name
//! instead of a resolved remote path and its progress carries the speed the
//! protocol measured. The receive direction is driven entirely by the backend,
//! so these handlers are the only place the panel learns about it.

use tterm_core::events::zmodem::{
    TransferCompletePayload, TransferEvent, TransferProgressPayload, TransferStartPayload,
};
use tterm_core::sftp::view::transfer::{TransferDirection, TransferPriority, TransferStatus};

use super::cancel::CancelTarget;
use super::{TransferStore, TransferTask, now_unix_ms};

impl TransferStore {
    /// Applies one ZMODEM transfer event with an explicit timestamp.
    pub fn apply_zmodem_event_at(&mut self, tab_id: &str, event: &TransferEvent, now_ms: u64) {
        match event {
            TransferEvent::Start(payload) => self.start_zmodem(tab_id, payload, now_ms),
            TransferEvent::Progress(payload) => self.zmodem_progress(payload, now_ms),
            TransferEvent::Complete(payload) => self.finish_zmodem(payload, now_ms),
        }
    }

    /// Applies one ZMODEM transfer event using the current Unix time.
    pub fn apply_zmodem_event(&mut self, tab_id: &str, event: &TransferEvent) {
        self.apply_zmodem_event_at(tab_id, event, now_unix_ms());
    }

    /// Adds the row a ZMODEM transfer starts with.
    ///
    /// The panel shows the file name where an SFTP row shows its remote path,
    /// as `useZmodemTransfers.ts` does, because a ZMODEM peer never reports a
    /// full path. A transfer cannot be retried: the peer's `rz`/`sz` invite is
    /// long gone by the time the row exists.
    fn start_zmodem(&mut self, tab_id: &str, payload: &TransferStartPayload, now_ms: u64) {
        let direction = if payload.direction == "download" {
            TransferDirection::Download
        } else {
            TransferDirection::Upload
        };
        let task = TransferTask {
            id: payload.transfer_id.clone(),
            tab_id: tab_id.to_owned(),
            batch_id: None,
            direction,
            file_name: payload.file_name.clone(),
            local_path: payload.local_path.clone(),
            remote_path: payload.file_name.clone(),
            file_size: payload.file_size,
            transferred: 0,
            status: TransferStatus::Transferring,
            start_ms: now_ms,
            end_ms: None,
            speed: 0.0,
            error: None,
            skipped: false,
            size_unknown: payload.size_unknown,
            resumed_from: 0,
            parallelism: 0,
            priority: TransferPriority::Normal,
            retry: None,
            cancel: CancelTarget::Zmodem {
                tab_id: tab_id.to_owned(),
            },
        };
        self.upsert(task);
    }

    /// Applies one ZMODEM progress sample.
    ///
    /// The protocol reports the speed it measured, so the row shows that
    /// instead of the elapsed-time estimate the SFTP rows use. A sample is
    /// throttled like an SFTP one; only the last bytes of a known size always
    /// pass, so the bar reaches its end.
    fn zmodem_progress(&mut self, payload: &TransferProgressPayload, now_ms: u64) {
        let Some(task) = self.task(&payload.transfer_id) else {
            return;
        };
        let progress = percent_of(task.file_size, payload.transferred);
        if !self.accept_progress(&payload.transfer_id, progress, now_ms) {
            return;
        }
        let Some(task) = self.task_mut(&payload.transfer_id) else {
            self.last_progress_ms.remove(&payload.transfer_id);
            return;
        };
        task.transferred = payload.transferred;
        task.speed = payload.speed as f64;
        task.status = TransferStatus::Transferring;
    }

    /// Records where a ZMODEM transfer ended.
    fn finish_zmodem(&mut self, payload: &TransferCompletePayload, now_ms: u64) {
        let Some(task) = self.task_mut(&payload.transfer_id) else {
            return;
        };
        task.end_ms = Some(now_ms);
        task.speed = 0.0;
        if payload.cancelled {
            task.status = TransferStatus::Cancelled;
            task.error = None;
        } else if payload.success {
            // A sender that reported no size keeps the byte count it reached,
            // so the row still shows how much arrived.
            if task.file_size > 0 {
                task.transferred = task.file_size;
            }
            task.status = TransferStatus::Completed;
            task.error = None;
        } else {
            task.status = TransferStatus::Failed;
            task.error.clone_from(&payload.error);
        }
        self.last_progress_ms.remove(&payload.transfer_id);
    }
}

/// How far `transferred` has got towards `file_size`, or zero when the sender
/// reported no size at all.
fn percent_of(file_size: u64, transferred: u64) -> u32 {
    if file_size == 0 {
        return 0;
    }
    (u128::from(transferred.min(file_size)) * 100 / u128::from(file_size)) as u32
}
