//! Non-blocking, debounced PTY resize relay for a GPUI terminal session.
//!
//! Calling `services.resize_pty` synchronously on the UI thread acquires the
//! core session locks and, on Windows ConPTY, invokes `ResizePseudoConsole`
//! inline. This relay skips unchanged dimensions, waits for a window drag to
//! settle, and serializes the final size onto the core runtime's blocking pool
//! so the UI thread never stalls. Sending every intermediate width makes zsh
//! redraw its prompt dozens of times while the local grid is already at a
//! different width, which leaves stale prompt fragments behind.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tterm_core::prompts::SessionKey;
use tterm_core::services::AppServices;

/// How long the dimensions must stay unchanged before the PTY is resized.
///
/// The Tauri client uses the same delay after two stable layout frames. It
/// keeps a drag from producing one `SIGWINCH` per intermediate column count.
const RESIZE_SETTLE: Duration = Duration::from_millis(80);

/// Runs a single PTY resize on the blocking pool.
type ResizeFn = Arc<dyn Fn(u16, u16) + Send + Sync>;

/// Source of the debounce delay the worker waits before rechecking the size.
///
/// Live sessions wait on Tokio's timer; tests replace it with a manual gate so
/// the debounce is deterministic instead of racing wall-clock scheduling.
enum SettleWait {
    Tokio,
    #[cfg(test)]
    Manual(Arc<SettleGate>),
}

impl SettleWait {
    async fn wait(&self, duration: Duration) {
        #[cfg(test)]
        if let Self::Manual(gate) = self {
            gate.wait().await;
            return;
        }
        tokio::time::sleep(duration).await;
    }
}

/// Test-only gate that keeps the worker parked until the test releases it.
#[cfg(test)]
struct SettleGate {
    started: tokio::sync::mpsc::UnboundedSender<()>,
    release: tokio::sync::Mutex<tokio::sync::mpsc::UnboundedReceiver<()>>,
}

#[cfg(test)]
impl SettleGate {
    async fn wait(&self) {
        let _ = self.started.send(());
        let mut release = self.release.lock().await;
        let _ = release.recv().await;
    }
}

struct ResizeState {
    /// The dimensions most recently accepted for a debounced PTY resize.
    last_requested: (u16, u16),
}

/// Stops the relay's worker task when the last relay clone is dropped.
struct ResizeWorker {
    task: JoinHandle<()>,
}

impl Drop for ResizeWorker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Debounces and offloads PTY resize requests for one live session generation.
#[derive(Clone)]
pub(super) struct ResizeRelay {
    alive: Arc<AtomicBool>,
    state: Arc<Mutex<ResizeState>>,
    requests: watch::Sender<Option<(u16, u16)>>,
    _worker: Arc<ResizeWorker>,
}

impl ResizeRelay {
    /// Builds a relay backed by `services.resize_pty`, seeded with the initial
    /// `(rows, cols)` the PTY was created with.
    pub(super) fn for_session(
        services: Arc<AppServices>,
        key: SessionKey,
        alive: Arc<AtomicBool>,
        initial_rows: u16,
        initial_cols: u16,
    ) -> Self {
        let runtime = services.shared.runtime.clone();
        let apply: ResizeFn = Arc::new(move |rows, cols| {
            let _ = services.resize_pty(&key, rows, cols);
        });
        Self::with_runner(
            runtime,
            alive,
            initial_rows,
            initial_cols,
            RESIZE_SETTLE,
            SettleWait::Tokio,
            apply,
        )
    }

    fn with_runner(
        runtime: Handle,
        alive: Arc<AtomicBool>,
        initial_rows: u16,
        initial_cols: u16,
        settle: Duration,
        settle_wait: SettleWait,
        apply: ResizeFn,
    ) -> Self {
        let (requests, receiver) = watch::channel(None);
        let task = runtime.spawn(resize_worker(
            receiver,
            Arc::clone(&alive),
            settle,
            settle_wait,
            apply,
        ));
        Self {
            alive,
            state: Arc::new(Mutex::new(ResizeState {
                last_requested: (initial_rows, initial_cols),
            })),
            requests,
            _worker: Arc::new(ResizeWorker { task }),
        }
    }

    /// Queues a PTY resize when `(rows, cols)` differs from the last requested
    /// size and the session is still live.
    pub(super) fn request(&self, rows: u16, cols: u16) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let target = (rows, cols);
        {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.last_requested == target {
                return;
            }
            guard.last_requested = target;
        }
        let _ = self.requests.send(Some(target));
    }
}

/// Applies the latest size after the caller stops changing it.
async fn resize_worker(
    mut requests: watch::Receiver<Option<(u16, u16)>>,
    alive: Arc<AtomicBool>,
    settle: Duration,
    settle_wait: SettleWait,
    apply: ResizeFn,
) {
    loop {
        if !alive.load(Ordering::Acquire) || requests.changed().await.is_err() {
            return;
        }
        let target = loop {
            let latest = *requests.borrow_and_update();
            let Some(target) = latest else {
                break None;
            };
            settle_wait.wait(settle).await;
            if !alive.load(Ordering::Acquire) {
                return;
            }
            if *requests.borrow() == Some(target) {
                break Some(target);
            }
        };
        let Some((rows, cols)) = target else {
            continue;
        };
        let apply = Arc::clone(&apply);
        if tokio::task::spawn_blocking(move || apply(rows, cols))
            .await
            .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    type TokioSender<T> = tokio::sync::mpsc::UnboundedSender<T>;
    type TokioReceiver<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

    /// Test handle that drives the worker's settle gate deterministically.
    struct ManualSettle {
        gate: Arc<SettleGate>,
        started: TokioReceiver<()>,
        release: TokioSender<()>,
    }

    impl ManualSettle {
        fn new() -> Self {
            let (started, started_rx) = tokio::sync::mpsc::unbounded_channel();
            let (release, release_rx) = tokio::sync::mpsc::unbounded_channel();
            Self {
                gate: Arc::new(SettleGate {
                    started,
                    release: tokio::sync::Mutex::new(release_rx),
                }),
                started: started_rx,
                release,
            }
        }

        fn wait_handle(&self) -> SettleWait {
            SettleWait::Manual(Arc::clone(&self.gate))
        }

        async fn next_wait(&mut self) {
            let signal = tokio::time::timeout(Duration::from_secs(2), self.started.recv())
                .await
                .expect("worker must reach the settle wait");
            assert!(signal.is_some(), "worker must still be running");
        }

        fn release(&self) {
            let _ = self.release.send(());
        }

        fn assert_idle(&mut self) {
            assert!(
                self.started.try_recv().is_err(),
                "worker must not start a settle wait"
            );
        }
    }

    fn test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build test tokio runtime")
    }

    async fn yield_tasks() {
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn unchanged_dimensions_skip_pty_resize() {
        let runtime = test_runtime();
        runtime.block_on(async {
            let alive = Arc::new(AtomicBool::new(true));
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut settle = ManualSettle::new();
            let relay = ResizeRelay::with_runner(
                runtime.handle().clone(),
                alive,
                24,
                80,
                Duration::from_millis(20),
                settle.wait_handle(),
                Arc::new(move |rows, cols| {
                    let _ = tx.send((rows, cols));
                }),
            );

            relay.request(24, 80);
            yield_tasks().await;
            settle.assert_idle();
            assert!(
                rx.try_recv().is_err(),
                "matching initial size must not trigger a PTY resize"
            );

            relay.request(40, 120);
            settle.next_wait().await;
            assert!(rx.try_recv().is_err(), "resize must wait for the settle");
            settle.release();
            let delivered = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("timed out waiting for the first resize")
                .expect("first resize");
            assert_eq!(delivered, (40, 120));
            yield_tasks().await;

            relay.request(40, 120);
            yield_tasks().await;
            settle.assert_idle();
            assert!(
                rx.try_recv().is_err(),
                "repeating the active size must not trigger another PTY resize"
            );
        });
    }

    #[test]
    fn rapid_resizes_wait_until_stable_and_deliver_only_the_latest_size() {
        let runtime = test_runtime();
        runtime.block_on(async {
            let alive = Arc::new(AtomicBool::new(true));
            let caller_thread = std::thread::current().id();
            let applied = Arc::new(Mutex::new(Vec::new()));
            let applied_for_worker = Arc::clone(&applied);
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut settle = ManualSettle::new();

            let relay = ResizeRelay::with_runner(
                runtime.handle().clone(),
                alive,
                24,
                80,
                Duration::from_millis(150),
                settle.wait_handle(),
                Arc::new(move |rows, cols| {
                    assert_ne!(
                        std::thread::current().id(),
                        caller_thread,
                        "PTY resize must run off the caller thread"
                    );
                    applied_for_worker
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push((rows, cols));
                    let _ = tx.send((rows, cols));
                }),
            );

            relay.request(30, 100);
            settle.next_wait().await;
            relay.request(32, 105);
            relay.request(34, 110);
            relay.request(36, 120);
            yield_tasks().await;
            assert!(
                rx.try_recv().is_err(),
                "intermediate drag sizes must not reach the PTY"
            );

            // The stale wait finishes, but the latest size must serve a full
            // settle interval before it is allowed to apply.
            settle.release();
            settle.next_wait().await;
            assert!(
                rx.try_recv().is_err(),
                "intermediate drag sizes must not reach the PTY"
            );

            settle.release();
            let delivered = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .expect("timed out waiting for the settled resize")
                .expect("settled final resize");
            assert_eq!(delivered, (36, 120));
            let log = applied.lock().unwrap_or_else(PoisonError::into_inner);
            assert_eq!(*log, vec![(36, 120)]);
        });
    }

    #[test]
    fn a_change_during_an_apply_waits_for_its_own_settle_time() {
        let runtime = test_runtime();
        runtime.block_on(async {
            let alive = Arc::new(AtomicBool::new(true));
            let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release_rx = Arc::new(Mutex::new(release_rx));
            let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel();
            let apply_count = Arc::new(Mutex::new(0_u8));
            let mut settle = ManualSettle::new();

            let relay = ResizeRelay::with_runner(
                runtime.handle().clone(),
                alive,
                24,
                80,
                Duration::from_millis(20),
                settle.wait_handle(),
                Arc::new(move |rows, cols| {
                    let first = {
                        let mut count = apply_count.lock().unwrap_or_else(PoisonError::into_inner);
                        *count += 1;
                        *count == 1
                    };
                    if first {
                        let _ = started_tx.send(());
                        let _ = release_rx
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .recv_timeout(Duration::from_secs(2));
                    } else {
                        let _ = done_tx.send((rows, cols));
                    }
                }),
            );

            relay.request(30, 100);
            settle.next_wait().await;
            settle.release();
            tokio::time::timeout(Duration::from_secs(2), started_rx.recv())
                .await
                .expect("timed out waiting for the first apply")
                .expect("the first settled size starts applying");
            relay.request(32, 110);
            let _ = release_tx.send(());

            settle.next_wait().await;
            assert!(
                done_rx.try_recv().is_err(),
                "a size requested during an apply must wait for its own settle"
            );
            settle.release();
            let delivered = tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                .await
                .expect("timed out waiting for the size requested during the first apply")
                .expect("the size requested during the first apply");
            assert_eq!(delivered, (32, 110));
        });
    }

    #[test]
    fn closed_session_drops_new_resize_requests() {
        let runtime = test_runtime();
        runtime.block_on(async {
            let alive = Arc::new(AtomicBool::new(false));
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            let mut settle = ManualSettle::new();
            let relay = ResizeRelay::with_runner(
                runtime.handle().clone(),
                alive,
                24,
                80,
                Duration::from_millis(20),
                settle.wait_handle(),
                Arc::new(move |rows, cols| {
                    let _ = tx.send((rows, cols));
                }),
            );

            relay.request(40, 120);
            yield_tasks().await;
            settle.assert_idle();
            assert!(
                rx.try_recv().is_err(),
                "dead sessions must not dispatch PTY resizes"
            );
        });
    }
}
