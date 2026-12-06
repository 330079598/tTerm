//! Non-blocking, deduplicated PTY resize relay for a GPUI terminal session.
//!
//! Calling `services.resize_pty` synchronously on the UI thread acquires the
//! core session locks and, on Windows ConPTY, invokes `ResizePseudoConsole`
//! inline. This relay skips unchanged dimensions and serializes genuine size
//! changes onto the core runtime's blocking pool so the UI thread never stalls
//! and rapid resizes coalesce to the latest geometry in order.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::runtime::Handle;
use tterm_core::prompts::SessionKey;
use tterm_core::services::AppServices;

/// Runs a single PTY resize on the blocking pool.
type ResizeFn = Arc<dyn Fn(u16, u16) + Send + Sync>;

struct ResizeState {
    /// The dimensions most recently accepted by the PTY or queued for it.
    last_requested: (u16, u16),
    /// The latest dimensions waiting for the single worker loop to apply.
    pending: Option<(u16, u16)>,
    /// Whether a blocking-pool worker is currently draining `pending`.
    in_flight: bool,
}

/// Coalesces and offloads PTY resize requests for one live session generation.
#[derive(Clone)]
pub(super) struct ResizeRelay {
    runtime: Handle,
    alive: Arc<AtomicBool>,
    state: Arc<Mutex<ResizeState>>,
    apply: ResizeFn,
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
        Self::with_runner(runtime, alive, initial_rows, initial_cols, apply)
    }

    fn with_runner(
        runtime: Handle,
        alive: Arc<AtomicBool>,
        initial_rows: u16,
        initial_cols: u16,
        apply: ResizeFn,
    ) -> Self {
        Self {
            runtime,
            alive,
            state: Arc::new(Mutex::new(ResizeState {
                last_requested: (initial_rows, initial_cols),
                pending: None,
                in_flight: false,
            })),
            apply,
        }
    }

    /// Queues a PTY resize when `(rows, cols)` differs from the last requested
    /// size and the session is still live.
    pub(super) fn request(&self, rows: u16, cols: u16) {
        if !self.alive.load(Ordering::Acquire) {
            return;
        }
        let target = (rows, cols);
        let should_spawn = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.last_requested == target {
                return;
            }
            guard.last_requested = target;
            guard.pending = Some(target);
            if guard.in_flight {
                false
            } else {
                guard.in_flight = true;
                true
            }
        };
        if !should_spawn {
            return;
        }
        let state = Arc::clone(&self.state);
        let alive = Arc::clone(&self.alive);
        let apply = Arc::clone(&self.apply);
        self.runtime.spawn_blocking(move || {
            loop {
                let next = {
                    let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
                    if !alive.load(Ordering::Acquire) {
                        guard.pending = None;
                        guard.in_flight = false;
                        break;
                    }
                    match guard.pending.take() {
                        Some(dims) => dims,
                        None => {
                            guard.in_flight = false;
                            break;
                        }
                    }
                };
                apply(next.0, next.1);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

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
            Arc::new(move |rows, cols| {
                let _ = tx.send((rows, cols));
            }),
        );

        relay.request(24, 80);
        assert!(
            rx.recv_timeout(Duration::from_millis(80)).is_err(),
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
            rx.recv_timeout(Duration::from_millis(80)).is_err(),
            "repeating the active size must not trigger another PTY resize"
        );
    }

    #[test]
    fn rapid_resizes_coalesce_and_deliver_the_latest_size_off_the_caller_thread() {
        let runtime = test_runtime();
        let alive = Arc::new(AtomicBool::new(true));
        let caller_thread = std::thread::current().id();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let applied = Arc::new(Mutex::new(Vec::new()));
        let applied_for_worker = Arc::clone(&applied);
        let (done_tx, done_rx) = mpsc::channel();

        let relay = ResizeRelay::with_runner(
            runtime.handle().clone(),
            alive,
            24,
            80,
            Arc::new(move |rows, cols| {
                assert_ne!(
                    std::thread::current().id(),
                    caller_thread,
                    "PTY resize must run off the caller thread"
                );
                let first = {
                    let mut log = applied_for_worker
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    log.push((rows, cols));
                    log.len() == 1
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
            .expect("first resize started");

        // Rapid updates while the first resize is in flight coalesce to the last one.
        relay.request(32, 105);
        relay.request(34, 110);
        relay.request(36, 120);
        let _ = release_tx.send(());

        assert_eq!(
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("coalesced final resize"),
            (36, 120)
        );
        let log = applied.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(*log, vec![(30, 100), (36, 120)]);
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
            Arc::new(move |rows, cols| {
                let _ = tx.send((rows, cols));
            }),
        );

        relay.request(40, 120);
        assert!(
            rx.recv_timeout(Duration::from_millis(80)).is_err(),
            "dead sessions must not dispatch PTY resizes"
        );
    }
}
