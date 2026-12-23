//! Working directory of local shells on macOS and Linux, read straight from
//! the shell process, so no shell needs changing and every shell is covered.
//! A shell started inside the first one (a nested shell, tmux, ssh) is not
//! followed: the outer shell's directory is what gets restored.

use crate::events::terminal::CwdPayload;
use crate::events::terminal::TerminalEvent;
use crate::events::{AppEvent, EventSink};

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::watch;

const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Wakes a parked watcher thread when its stop signal fires.
struct Unpark(thread::Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Emits `pty-cwd-<tab id>` whenever the shell's directory changes, until the
/// session stops or the shell exits.
pub fn spawn_cwd_watcher(
    events: Arc<dyn EventSink>,
    tab_id: String,
    session_nonce: u32,
    pid: u32,
    mut stop_rx: watch::Receiver<bool>,
) {
    if pid == 0 {
        return;
    }
    thread::spawn(move || {
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut last: Option<String> = None;
        loop {
            if *stop_rx.borrow() {
                break;
            }
            // Fails once the shell is gone.
            let Some(cwd) = process_cwd(pid) else {
                break;
            };
            emit_changed_cwd(events.as_ref(), &tab_id, session_nonce, &mut last, cwd);
            if wait_for_stop(&mut stop_rx, &mut context) {
                break;
            }
        }
    });
}

/// Waits until the session stops or `POLL_INTERVAL` passes, returning as soon
/// as the stop signal arrives so a closed session leaves no lingering thread.
fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>, context: &mut Context<'_>) -> bool {
    let deadline = Instant::now() + POLL_INTERVAL;
    loop {
        let stopped = *stop_rx.borrow_and_update();
        if stopped {
            return true;
        }
        let mut changed = pin!(stop_rx.changed());
        match changed.as_mut().poll(context) {
            Poll::Ready(Ok(())) => continue,
            // The sender is gone, so no further stop signal can arrive.
            Poll::Ready(Err(_)) => return true,
            Poll::Pending => {}
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        thread::park_timeout(remaining);
    }
}

fn emit_changed_cwd(
    events: &dyn EventSink,
    tab_id: &str,
    session_nonce: u32,
    last: &mut Option<String>,
    cwd: String,
) {
    if last.as_deref() != Some(cwd.as_str()) {
        let payload = CwdPayload {
            session_nonce,
            cwd: cwd.clone(),
        };
        let _ = events.emit(AppEvent::Terminal(TerminalEvent::Cwd {
            tab_id: tab_id.to_string(),
            payload,
        }));
        *last = Some(cwd);
    }
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()?
        .into_os_string()
        .into_string()
        .ok()
}

#[cfg(target_os = "macos")]
fn process_cwd(pid: u32) -> Option<String> {
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: the buffer is a zeroed `proc_vnodepathinfo` of exactly `size` bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            pid as libc::c_int,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        )
    };
    if written != size {
        return None;
    }
    // `vip_path` is a NUL-terminated MAXPATHLEN buffer, split into rows only
    // to suit old compilers.
    let bytes: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .iter()
        .flatten()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    String::from_utf8(bytes)
        .ok()
        .filter(|path| !path.is_empty())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_cwd(_pid: u32) -> Option<String> {
    None
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn reads_a_child_process_directory() {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("5")
            .current_dir(&dir)
            .spawn()
            .unwrap();
        let cwd = process_cwd(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(cwd.as_deref(), dir.to_str());
    }
}

#[cfg(test)]
#[path = "cwd_watch_legacy_tests.rs"]
mod legacy_contract_tests;
