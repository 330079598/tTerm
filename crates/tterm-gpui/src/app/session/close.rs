//! Stopping a session's local pipeline and its core-owned transport.

use std::sync::atomic::Ordering;

use super::Session;

impl Session {
    /// Stops the local pipeline without touching the core backend.
    ///
    /// The tab manager closes the backend itself, so calling this first keeps
    /// a close to one `PtyMap` write lock instead of two.
    pub(crate) fn close_without_backend_kill(&self) {
        if !self.alive.swap(false, Ordering::AcqRel) {
            return;
        }
        self.stop_local();
    }

    /// Stops the core session and the parser. Safe to call more than once.
    pub fn close(&self) {
        if !self.alive.swap(false, Ordering::AcqRel) {
            return;
        }
        let _ = self.services.kill_pty(&self.key);
        self.stop_local();
    }

    fn stop_local(&self) {
        // A detached view or a draining parser can outlive the generation.
        self.refresh.wake_on_close();
        self.state.prompt_refresh.wake_on_close();
        self.visible.store(false, Ordering::Release);
        self.input_open.store(false, Ordering::Release);
        self.flow.close();
        if let Ok(mut queue) = self.queue.lock() {
            queue.take();
        }
        if let Ok(mut parser) = self.parser.lock() {
            // Dropping the queue sender above disconnects the parser loop, so
            // the parser thread exits on its own. Detaching the handle avoids
            // spawning another OS thread just to join it from the UI thread.
            let _ = parser.take();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
