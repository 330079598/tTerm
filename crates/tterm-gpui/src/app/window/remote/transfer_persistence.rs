//! Transfer job persistence off the UI thread.
//!
//! The window reads unfinished jobs once when its transfer manager is built
//! and writes every queued [`TransferJobChange`] in order on a blocking
//! worker. The database stays behind the shared connection, and failures are
//! reported without breaking the transfer panel.

use std::sync::Arc;

use tterm_core::core::blocking::run_blocking;
use tterm_core::db::{self, Database};
use tterm_core::sftp::internal::transfer::TransferDirection as CoreTransferDirection;
use tterm_core::sftp::internal::transfer::owner::register_recovered;
use tterm_core::transfer_jobs::TransferJob;
use tterm_core::transfer_jobs::repository::TransferJobsRepository;

use crate::transfer_manager::store::TransferJobChange;

/// Reads and writes transfer jobs through a database.
pub(in crate::app::window) trait TransferJobPersistence:
    Send + Sync + 'static
{
    /// Loads every unfinished saved job.
    fn load_unfinished(&self) -> Result<Vec<TransferJob>, String>;
    /// Applies one queued job change.
    fn apply_change(&self, change: &TransferJobChange) -> Result<(), String>;
}

/// Registers stopped ownership for unfinished jobs before their rows appear.
///
/// Restored jobs do not persist credentials or routing secrets, so the
/// optional server identity is omitted here; destination, tab id, transfer id
/// and generation still guard cleanup. A destination already owned by a
/// running transfer is left alone so cancelling the stale row cannot delete
/// the live transfer's checkpoint files.
pub(in crate::app::window) async fn register_restored_jobs(jobs: &[TransferJob]) {
    for job in jobs {
        if !job.is_unfinished() {
            continue;
        }
        let Some((tab_id, direction, destination)) = restored_job_identity(job) else {
            continue;
        };
        if let Err(error) =
            register_recovered(&tab_id, &job.job_id, direction, &destination, None).await
        {
            eprintln!(
                "tterm-gpui: Failed to register recovered transfer '{}': {error}",
                job.job_id
            );
        }
    }
}

fn restored_job_identity(job: &TransferJob) -> Option<(String, CoreTransferDirection, String)> {
    let parse_direction = |value: &str| {
        let lower = value.trim().to_ascii_lowercase();
        if lower.contains("upload") {
            Some(CoreTransferDirection::Upload)
        } else if lower.contains("download") {
            Some(CoreTransferDirection::Download)
        } else {
            None
        }
    };
    let payload = job.payload().ok();
    let source = payload.as_ref().map(|payload| {
        payload
            .get("resume")
            .or_else(|| payload.get("retry"))
            .unwrap_or(payload)
    });
    let direction = parse_direction(&job.kind)
        .or_else(|| {
            source
                .and_then(|source| source.get("kind"))
                .and_then(serde_json::Value::as_str)
                .and_then(parse_direction)
        })
        .or_else(|| {
            payload
                .as_ref()
                .and_then(|payload| payload.get("direction"))
                .and_then(serde_json::Value::as_str)
                .and_then(parse_direction)
        })?;
    let tab_id = source
        .and_then(|source| source.get("tab_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(job.connection_ref.trim())
        .to_owned();
    if tab_id.is_empty() {
        return None;
    }
    let destination = match direction {
        CoreTransferDirection::Upload => job.remote_path.trim(),
        CoreTransferDirection::Download => job.local_path.trim(),
    };
    if destination.is_empty() {
        return None;
    }
    Some((tab_id, direction, destination.to_owned()))
}

/// The live backend over the application's shared database.
struct LiveTransferJobs;

impl TransferJobPersistence for LiveTransferJobs {
    fn load_unfinished(&self) -> Result<Vec<TransferJob>, String> {
        load_unfinished_in(db::get()?)
    }

    fn apply_change(&self, change: &TransferJobChange) -> Result<(), String> {
        apply_change_in(db::get()?, change)
    }
}

/// Loads unfinished jobs from `database` through the repository.
pub(in crate::app::window) fn load_unfinished_in(
    database: &Database,
) -> Result<Vec<TransferJob>, String> {
    TransferJobsRepository::new(database).load_unfinished()
}

/// Applies one queued change to `database` through the repository.
pub(in crate::app::window) fn apply_change_in(
    database: &Database,
    change: &TransferJobChange,
) -> Result<(), String> {
    let repository = TransferJobsRepository::new(database);
    match change {
        TransferJobChange::Upsert(job) => repository.upsert(job),
        TransferJobChange::Update(job) => repository.update(job),
        TransferJobChange::Delete(job_id) => repository.delete(job_id),
    }
}

#[cfg(test)]
thread_local! {
    /// A test window installs an isolated backend before it is built.
    static TEST_BACKEND: std::cell::RefCell<Option<Arc<dyn TransferJobPersistence>>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(in crate::app::window) struct TestBackendGuard {
    previous: Option<Arc<dyn TransferJobPersistence>>,
}

#[cfg(test)]
impl Drop for TestBackendGuard {
    fn drop(&mut self) {
        TEST_BACKEND.with(|slot| {
            *slot.borrow_mut() = self.previous.take();
        });
    }
}

/// Installs a test backend for windows created on this thread.
#[cfg(test)]
pub(in crate::app::window) fn install_test_backend(
    backend: Arc<dyn TransferJobPersistence>,
) -> TestBackendGuard {
    let previous = TEST_BACKEND.with(|slot| slot.borrow_mut().replace(backend));
    TestBackendGuard { previous }
}

/// Whether this thread already installed an isolated transfer backend.
#[cfg(test)]
pub(in crate::app::window) fn has_test_backend() -> bool {
    TEST_BACKEND.with(|slot| slot.borrow().is_some())
}

/// The backend a new window uses for its transfer jobs.
pub(in crate::app::window) fn active_backend() -> Arc<dyn TransferJobPersistence> {
    #[cfg(test)]
    if let Some(backend) = TEST_BACKEND.with(|slot| slot.borrow().clone()) {
        return backend;
    }
    Arc::new(LiveTransferJobs)
}

/// Loads unfinished jobs on a blocking worker.
pub(in crate::app::window) async fn load_unfinished(
    backend: Arc<dyn TransferJobPersistence>,
) -> Result<Vec<TransferJob>, String> {
    run_blocking(move || backend.load_unfinished()).await
}

/// Applies a batch of changes in order, continuing past one failed row.
pub(in crate::app::window) async fn persist_changes(
    backend: Arc<dyn TransferJobPersistence>,
    changes: Vec<TransferJobChange>,
) -> Result<(), String> {
    run_blocking(move || {
        let mut first_error = None;
        for change in changes {
            if let Err(error) = backend.apply_change(&change)
                && first_error.is_none()
            {
                first_error = Some(format!(
                    "Failed to persist transfer job '{}': {error}",
                    change.job_id()
                ));
            }
        }
        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    })
    .await
}
