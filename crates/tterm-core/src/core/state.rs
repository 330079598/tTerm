use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex as StdMutex, RwLock as StdRwLock};
use tokio::sync::{Mutex as TokioMutex, RwLock, mpsc, watch};

pub type PtyMap = Arc<RwLock<HashMap<String, PtySession>>>;
/// A plain `std::sync::RwLock`, not `tokio::sync::RwLock`: this map is
/// touched from both a genuine OS thread (the local-PTY reader thread,
/// which can't `.await`) and async tasks (the SSH connection task, where
/// `tokio::sync::RwLock::blocking_*` would panic — "cannot block the
/// current thread from within a runtime"). Every access here is a brief,
/// never-held-across-`.await` map operation, exactly the case `std::sync`
/// primitives are for.
pub type ZmodemMap = Arc<StdRwLock<HashMap<String, ZmodemTabHandle>>>;

/// Published while a ZMODEM transfer is in flight for a tab. The actual
/// protocol engine and file I/O live entirely on whichever thread/task
/// drives that channel's bytes (the local-PTY reader thread, or the async
/// SSH connection task) — never here — so this handle stays deliberately
/// thin: just enough for `write_pty` to know to suppress keystrokes, and
/// for a cancel request from any thread to reach an in-progress transfer.
pub struct ZmodemTabHandle {
    pub session_nonce: u32,
    pub transfer_id: String,
    pub cancel_requested: Arc<AtomicBool>,
}

/// A `rz`-style (send-direction) trigger was detected but the user hasn't
/// picked local files to send yet. `zmodem_start_send` takes this out of the
/// map (there is at most one per tab) and moves it onto a dedicated OS
/// thread that drives the whole upload — because ZMODEM's send side streams
/// data without waiting for a peer ack per chunk, that thread can't just
/// react to incoming bytes the way the receive side does; it needs to keep
/// pushing chunks on its own, so it needs a thread of its own regardless of
/// whether the channel underneath is a local PTY or an SSH channel.
/// `incoming_rx` is fed by whichever thread/task owns that channel's reads
/// (the PTY reader thread, or the SSH connection task) once it recognizes
/// this tab is now piped to a send session instead of processed inline;
/// `active` is the same write-back handle `write_pty` already uses, valid
/// for every kind of `ActiveSession`.
pub struct ZmodemArmedSend {
    pub session_nonce: u32,
    pub incoming_rx: std::sync::mpsc::Receiver<Vec<u8>>,
    pub active: Arc<TokioMutex<Option<ActiveSession>>>,
}
pub type ZmodemArmedSendMap = Arc<StdMutex<HashMap<String, ZmodemArmedSend>>>;

/// One entry per tab for as long as the tab exists (unlike `ZmodemMap`,
/// which only holds an entry while a transfer is actually in flight):
/// lets the manual "Send/Receive Files via ZMODEM" keymap actions force
/// detection on for this tab's next `rz`/`sz` invite even when the global
/// `zmodem_auto_detect_enabled` setting is off, without needing to touch
/// the already-running reader thread/task's own state directly (the only
/// way to reach it is through shared state like this).
pub type ZmodemManualDetectMap = Arc<StdMutex<HashMap<String, Arc<AtomicBool>>>>;

/// Tracks every thread and task that belongs to one terminal session.
///
/// Closing a session only requests that its work stops. This tracker lets a
/// caller wait until that request has actually completed before dropping the
/// client or test runtime.
#[derive(Clone, Default)]
pub struct SessionTasks {
    inner: Arc<SessionTaskState>,
}

#[derive(Default)]
struct SessionTaskState {
    pending: StdMutex<usize>,
    idle: Condvar,
}

impl SessionTasks {
    /// Counts one newly spawned session thread or task.
    pub fn begin(&self) -> SessionTaskGuard {
        *self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
        SessionTaskGuard {
            tasks: self.clone(),
        }
    }

    /// Returns how many session threads and tasks are still running.
    pub fn pending(&self) -> usize {
        *self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Waits until every counted thread and task has finished.
    pub fn wait_idle(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut pending = self
            .inner
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        while *pending != 0 {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, _) = self
                .inner
                .idle
                .wait_timeout(pending, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            pending = next;
        }
        true
    }
}

/// Keeps one session thread or task counted until it is dropped.
pub struct SessionTaskGuard {
    tasks: SessionTasks,
}

impl Drop for SessionTaskGuard {
    fn drop(&mut self) {
        let mut pending = self
            .tasks
            .inner
            .pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *pending = pending.saturating_sub(1);
        if *pending == 0 {
            self.tasks.inner.idle.notify_all();
        }
    }
}

/// One tab's ZMODEM state, shared by every reader of its channel.
#[derive(Clone)]
pub struct TabZmodem {
    pub map: ZmodemMap,
    pub armed_send_map: ZmodemArmedSendMap,
    /// This tab's entry in `ZmodemManualDetectMap`.
    pub manual_override: Arc<AtomicBool>,
}

/// What the reader of one tab's channel needs: where it reports, the live
/// session it writes ZMODEM replies into, and the tab's ZMODEM state.
#[derive(Clone)]
pub struct ChannelContext {
    pub sink: Arc<dyn crate::session::sink::SessionSink>,
    pub tab_id: String,
    pub session_nonce: u32,
    pub active: Arc<TokioMutex<Option<ActiveSession>>>,
    pub zmodem: TabZmodem,
    pub tasks: SessionTasks,
}

/// Session plans use the same protocol identities as saved connections.
pub type SessionKind = crate::workspace::tab::ConnectionType;

pub enum ActiveSession {
    Local(crate::terminal::types::ActivePty),
    Ssh(ActiveSsh),
    Network(crate::network::ActiveNetwork),
    Serial(crate::serial::session::ActiveSerial),
}

pub struct ActiveSsh {
    /// Only this authentication attempt may publish a monitor channel source.
    pub(crate) monitor: crate::monitor::shared::Slot,
    pub input_tx: mpsc::UnboundedSender<Vec<u8>>,
    /// Typed and pasted input, paced and cancelled like a local shell's; it
    /// reaches `input_tx` in order, while ZMODEM writes there directly.
    pub input: crate::terminal::types::PtyInput,
    pub resize_tx: mpsc::UnboundedSender<(u16, u16)>,
    pub task: tokio::task::JoinHandle<()>,
    /// Recent output of this connection attempt, for saved-password writes.
    pub output_tail: Arc<crate::terminal::output_tail::OutputTail>,
    /// Charset typed text is encoded to before it is sent; ZMODEM bytes,
    /// which share `input_tx`, are sent as they are.
    pub encoding: crate::terminal::encoding::TerminalEncoding,
}

/// Lock-free atomic storage for terminal dimensions (rows, cols).
#[derive(Debug)]
pub struct AtomicTerminalSize(AtomicU32);

impl AtomicTerminalSize {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self(AtomicU32::new(((rows as u32) << 16) | (cols as u32)))
    }

    pub fn load(&self) -> (u16, u16) {
        let packed = self.0.load(Ordering::Relaxed);
        ((packed >> 16) as u16, packed as u16)
    }

    pub fn store(&self, rows: u16, cols: u16) {
        let packed = ((rows as u32) << 16) | (cols as u32);
        self.0.store(packed, Ordering::Relaxed);
    }
}

pub struct PtySession {
    pub pid: u32,
    pub session_nonce: u32,
    pub active: Arc<TokioMutex<Option<ActiveSession>>>,
    pub stop_tx: watch::Sender<bool>,
    pub supervisor: tokio::task::JoinHandle<()>,
    /// Latest terminal dimensions, kept so an automatic reconnect can re-open
    /// the SSH channel at the current size instead of the original one.
    pub size: Arc<AtomicTerminalSize>,
    /// The frontend's output channel. Its flow control is acknowledged by
    /// `ack_pty_output` as xterm.js parses.
    pub output: crate::terminal::output::TerminalOutput,
    /// Shares output flow and lifecycle delivery across this tab's attempts.
    pub sink: Arc<dyn crate::session::sink::SessionSink>,
    /// Threads and tasks that must finish after this session closes.
    pub tasks: SessionTasks,
    /// Serial: how the tab shows what it receives, which its bar can change
    /// while the device is away too.
    pub serial_view: Option<Arc<crate::serial::SerialView>>,
}

impl PtySession {
    /// Takes a running session over for a page that creates it again, as a
    /// reloaded page does with its restored tabs: resizes it and sends its
    /// output to the new page's channel. Returns its pid, or `None` when the
    /// session is a different one or has nothing running.
    pub fn reattach(
        &self,
        session_nonce: u32,
        rows: u16,
        cols: u16,
        output: &crate::terminal::output::TerminalOutput,
    ) -> Option<u32> {
        if self.session_nonce != session_nonce {
            return None;
        }
        self.size.store(rows, cols);
        let mut active_guard = self.active.blocking_lock();
        match active_guard.as_mut()? {
            ActiveSession::Local(local) => {
                let _ = local.master.resize(portable_pty::PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
            }
            ActiveSession::Ssh(ssh) => {
                let _ = ssh.resize_tx.send((rows, cols));
            }
            ActiveSession::Network(net) => net.resize(rows, cols),
            // A serial line has no terminal size.
            ActiveSession::Serial(_) => {}
        }
        self.output.move_to(output);
        Some(self.pid)
    }
}

pub enum SessionExitSignal {
    Terminated,
    Recoverable {
        reason: String,
        connected_duration: Option<std::time::Duration>,
    },
    NonRecoverable(String),
}
