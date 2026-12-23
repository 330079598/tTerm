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
            apply,
        )
    }

    fn with_runner(
        runtime: Handle,
        alive: Arc<AtomicBool>,
        initial_rows: u16,
        initial_cols: u16,
        settle: Duration,
        apply: ResizeFn,
    ) -> Self {
        let (requests, receiver) = watch::channel(None);
        let task = runtime.spawn(resize_worker(receiver, Arc::clone(&alive), settle, apply));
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
            tokio::time::sleep(settle).await;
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

    fn test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("build test tokio runtime")
    }

    #[test]
    fn unchanged_dimensions_skip_pty_resize() {
        let runtime = test_runtime();
        let alive = Arc::new(AtomicBool::new(true));
        let (tx, rx) = mpsc::channel();
        let relay = ResizeRelay::with_runner(
            runtime.handle().clone(),
            alive,
            24,
            80,
            Duration::from_millis(20),
            Arc::new(move |rows, cols| {
                let _ = tx.send((rows, cols));
            }),
        );

        relay.request(24, 80);
        assert!(
            rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "matching initial size must not trigger a PTY resize"
        );

        relay.request(40, 120);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2))
                .expect("first resize"),
            (40, 120)
        );

        relay.request(40, 120);
        assert!(
            rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "repeating the active size must not trigger another PTY resize"
        );
    }

    #[test]
    fn rapid_resizes_wait_until_stable_and_deliver_only_the_latest_size() {
        let runtime = test_runtime();
        let alive = Arc::new(AtomicBool::new(true));
        let caller_thread = std::thread::current().id();
        let applied = Arc::new(Mutex::new(Vec::new()));
        let applied_for_worker = Arc::clone(&applied);
        let (tx, rx) = mpsc::channel();

        let relay = ResizeRelay::with_runner(
            runtime.handle().clone(),
            alive,
            24,
            80,
            Duration::from_millis(150),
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
        relay.request(32, 105);
        relay.request(34, 110);
        relay.request(36, 120);
        assert!(
            rx.recv_timeout(Duration::from_millis(50)).is_err(),
            "intermediate drag sizes must not reach the PTY"
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2))
                .expect("settled final resize"),
            (36, 120)
        );
        let log = applied.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(*log, vec![(36, 120)]);
    }

    #[test]
    fn a_change_during_an_apply_waits_for_its_own_settle_time() {
        let runtime = test_runtime();
        let alive = Arc::new(AtomicBool::new(true));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let (done_tx, done_rx) = mpsc::channel();
        let apply_count = Arc::new(Mutex::new(0_u8));

        let relay = ResizeRelay::with_runner(
            runtime.handle().clone(),
            alive,
            24,
            80,
            Duration::from_millis(20),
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
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("the first settled size starts applying");
        relay.request(32, 110);
        let _ = release_tx.send(());

        assert_eq!(
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("the size requested during the first apply"),
            (32, 110)
        );
    }

    #[test]
    fn closed_session_drops_new_resize_requests() {
        let runtime = test_runtime();
        let alive = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let relay = ResizeRelay::with_runner(
            runtime.handle().clone(),
            alive,
            24,
            80,
            Duration::from_millis(20),
            Arc::new(move |rows, cols| {
                let _ = tx.send((rows, cols));
            }),
        );

        relay.request(40, 120);
        assert!(
            rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "dead sessions must not dispatch PTY resizes"
        );
    }
}
