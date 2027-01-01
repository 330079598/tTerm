//! Debounced and final workspace writes on one FIFO task.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use tterm_core::session_restore::scrollback::ScrollbackSnapshot;
use tterm_core::session_restore::workspace::WorkspaceSnapshot;

use super::{WorkspaceFuture, shared_slot, write_global, write_scrollback_global};

/// Matches the Tauri client's one-second save debounce.
pub(super) const SAVE_DEBOUNCE: Duration = Duration::from_millis(1000);

type Writer = Arc<dyn Fn(WorkspaceSnapshot) -> WorkspaceFuture + Send + Sync>;
type ScrollbackWriter = Arc<dyn Fn(Vec<ScrollbackSnapshot>) -> WorkspaceFuture + Send + Sync>;

/// One workspace write: the layout metadata and the scrollback taken with it.
#[derive(Clone)]
pub(in crate::app::window) struct WorkspaceSave {
    pub(in crate::app::window) snapshot: WorkspaceSnapshot,
    pub(in crate::app::window) scrollback: Vec<ScrollbackSnapshot>,
}

/// Owns the latest save and the serialized writer. A disabled instance keeps
/// the save in memory but never writes a session it cannot safely replace.
#[derive(Clone)]
pub(in crate::app::window) struct WorkspacePersistence {
    shared: Arc<Mutex<Option<WorkspaceSave>>>,
    queue: Option<WorkspaceQueue>,
    /// Shares a barrier with imports so an in-flight save completes before
    /// the restore, and the quit fallback cannot overwrite the imported data.
    pub(in crate::app::window) imported: Arc<tokio::sync::Mutex<bool>>,
    can_save: bool,
    #[cfg(test)]
    publishes: Arc<std::sync::atomic::AtomicUsize>,
}

impl WorkspacePersistence {
    pub(super) fn start(runtime: &Handle, can_save: bool) -> Self {
        Self::start_with_writers(
            runtime,
            can_save,
            Arc::new(write_global),
            Arc::new(write_scrollback_global),
        )
    }

    fn start_with_writers(
        runtime: &Handle,
        can_save: bool,
        writer: Writer,
        scrollback_writer: ScrollbackWriter,
    ) -> Self {
        let imported = Arc::new(tokio::sync::Mutex::new(false));
        Self {
            shared: shared_slot(),
            queue: can_save.then(|| {
                WorkspaceQueue::start(runtime, writer, scrollback_writer, imported.clone())
            }),
            imported,
            can_save,
            #[cfg(test)]
            publishes: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    pub(super) fn can_save(&self) -> bool {
        self.can_save
    }

    /// Mirrors the latest layout without changing the scrollback beside it.
    #[cfg(test)]
    pub(super) fn publish(&self, snapshot: Option<WorkspaceSnapshot>) {
        self.publish_with_scrollback(snapshot, Vec::new());
    }

    /// Mirrors the latest layout and the scrollback taken with it.
    pub(super) fn publish_with_scrollback(
        &self,
        snapshot: Option<WorkspaceSnapshot>,
        scrollback: Vec<ScrollbackSnapshot>,
    ) {
        self.publish_save(snapshot.map(|snapshot| WorkspaceSave {
            snapshot,
            scrollback,
        }));
    }

    /// Mirrors the latest layout without recapturing any session's scrollback.
    pub(super) fn publish_snapshot_only(&self, snapshot: Option<WorkspaceSnapshot>) {
        if let Ok(mut shared) = self.shared.lock() {
            match snapshot {
                Some(snapshot) => match shared.as_mut() {
                    Some(save) => save.snapshot = snapshot,
                    None => {
                        *shared = Some(WorkspaceSave {
                            snapshot,
                            scrollback: Vec::new(),
                        });
                    }
                },
                None => *shared = None,
            }
            #[cfg(test)]
            self.publishes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn publish_save(&self, save: Option<WorkspaceSave>) {
        if let Ok(mut shared) = self.shared.lock() {
            *shared = save;
            #[cfg(test)]
            self.publishes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// How many times the latest workspace state was published, for tests.
    #[cfg(test)]
    pub(super) fn publish_count(&self) -> usize {
        self.publishes.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn latest(&self) -> Option<WorkspaceSnapshot> {
        self.latest_save().map(|save| save.snapshot)
    }

    fn latest_save(&self) -> Option<WorkspaceSave> {
        self.shared.lock().ok().and_then(|value| value.clone())
    }

    #[cfg(test)]
    pub(super) fn latest_scrollback(&self) -> Vec<ScrollbackSnapshot> {
        self.latest_save()
            .map_or_else(Vec::new, |save| save.scrollback)
    }

    pub(super) fn queue(&self) -> Option<WorkspaceQueue> {
        self.queue.clone()
    }

    /// Saves `snapshot` with the scrollback last published beside it.
    #[cfg(test)]
    pub(super) async fn flush(&self, snapshot: WorkspaceSnapshot) -> Result<(), String> {
        let scrollback = self.latest_scrollback();
        self.flush_with_scrollback(snapshot, scrollback).await
    }

    /// Saves `snapshot` and `scrollback` as one queued write.
    pub(super) async fn flush_with_scrollback(
        &self,
        snapshot: WorkspaceSnapshot,
        scrollback: Vec<ScrollbackSnapshot>,
    ) -> Result<(), String> {
        self.publish_with_scrollback(Some(snapshot.clone()), scrollback.clone());
        match &self.queue {
            Some(queue) => {
                queue
                    .flush(WorkspaceSave {
                        snapshot,
                        scrollback,
                    })
                    .await
            }
            None => Ok(()),
        }
    }

    #[cfg(test)]
    pub(super) async fn flush_latest(&self) -> Result<(), String> {
        match self.latest_save() {
            Some(save) => self.flush_save(save).await,
            None => Ok(()),
        }
    }

    /// The quit fallback refreshes the scrollback from the still-live sessions.
    pub(super) async fn flush_latest_with_scrollback(
        &self,
        scrollback: Vec<ScrollbackSnapshot>,
    ) -> Result<(), String> {
        match self.latest_save() {
            Some(mut save) => {
                save.scrollback = scrollback;
                self.flush_save(save).await
            }
            None => Ok(()),
        }
    }

    async fn flush_save(&self, save: WorkspaceSave) -> Result<(), String> {
        self.publish_save(Some(save.clone()));
        match &self.queue {
            Some(queue) => queue.flush(save).await,
            None => Ok(()),
        }
    }
}

struct SaveRequest {
    save: WorkspaceSave,
    acknowledge: oneshot::Sender<Result<(), String>>,
}

/// Serializes writes on one background task. A flush waits for its own write,
/// so earlier saves always finish first. Scrollback is written first; a
/// snapshot failure is reported and retried by the next save, but it never
/// stops the workspace metadata from being written.
#[derive(Clone)]
pub(super) struct WorkspaceQueue {
    sender: mpsc::UnboundedSender<SaveRequest>,
}

impl WorkspaceQueue {
    fn start(
        runtime: &Handle,
        writer: Writer,
        scrollback_writer: ScrollbackWriter,
        imported: Arc<tokio::sync::Mutex<bool>>,
    ) -> Self {
        let (sender, mut receiver) = mpsc::unbounded_channel::<SaveRequest>();
        runtime.spawn(async move {
            while let Some(request) = receiver.recv().await {
                let replaced = imported.lock().await;
                if *replaced {
                    let _ = request.acknowledge.send(Ok(()));
                    continue;
                }
                if let Err(error) = scrollback_writer(request.save.scrollback).await {
                    eprintln!("tterm-gpui: failed to save terminal content: {error}");
                }
                let result = writer(request.save.snapshot).await;
                let _ = request.acknowledge.send(result);
            }
        });
        Self { sender }
    }

    pub(super) async fn flush(&self, save: WorkspaceSave) -> Result<(), String> {
        let (acknowledge, outcome) = oneshot::channel();
        self.sender
            .send(SaveRequest { save, acknowledge })
            .map_err(|_| "The workspace saver has stopped".to_string())?;
        outcome
            .await
            .map_err(|_| "The workspace saver dropped the save".to_string())?
    }
}

#[cfg(test)]
pub(super) fn test_persistence(
    runtime: &Handle,
    can_save: bool,
    writer: impl Fn(WorkspaceSnapshot) -> WorkspaceFuture + Send + Sync + 'static,
) -> WorkspacePersistence {
    test_persistence_with_scrollback(runtime, can_save, writer, |_| Box::pin(async { Ok(()) }))
}

#[cfg(test)]
pub(super) fn test_persistence_with_scrollback(
    runtime: &Handle,
    can_save: bool,
    writer: impl Fn(WorkspaceSnapshot) -> WorkspaceFuture + Send + Sync + 'static,
    scrollback_writer: impl Fn(Vec<ScrollbackSnapshot>) -> WorkspaceFuture + Send + Sync + 'static,
) -> WorkspacePersistence {
    WorkspacePersistence::start_with_writers(
        runtime,
        can_save,
        Arc::new(writer),
        Arc::new(scrollback_writer),
    )
}
