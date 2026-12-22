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
        self.visible.store(false, Ordering::Release);
        self.input_open.store(false, Ordering::Release);
        self.flow.close();
        if let Ok(mut queue) = self.queue.lock() {
            queue.take();
        }
        if let Ok(mut parser) = self.parser.lock()
            && let Some(parser) = parser.take()
        {
            std::thread::spawn(move || {
                let _ = parser.join();
            });
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}
