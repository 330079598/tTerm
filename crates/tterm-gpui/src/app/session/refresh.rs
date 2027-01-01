//! A waiting UI task must never keep its own notification sender alive.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::RefreshWatch;
use crate::app::pipeline::RefreshSignal;

impl RefreshWatch {
    pub(super) fn new(refresh: &Arc<RefreshSignal>, alive: &Arc<AtomicBool>) -> Self {
        Self {
            receiver: refresh.subscribe(),
            refresh: Arc::downgrade(refresh),
            alive: Arc::clone(alive),
        }
    }

    /// Coalesce more output into this pane's queued paint until its deadline.
    pub(in crate::app) fn queued_until(&self, deadline: Instant) {
        if let Some(refresh) = self.refresh.upgrade() {
            refresh.queued_until(deadline);
        }
    }

    /// Check both sides of the wait. A late subscriber can already have
    /// seen the close notification, and a queued refresh can race a close.
    pub async fn changed(&mut self) -> bool {
        self.alive.load(Ordering::Acquire)
            && self.receiver.changed().await.is_ok()
            && self.alive.load(Ordering::Acquire)
    }

    /// The frame callback may have consumed the update before this task ran.
    pub fn acknowledge(&self) -> bool {
        self.refresh.upgrade().is_some_and(|r| r.acknowledge())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_idle_listener_does_not_keep_its_sender_alive() {
        let signal = Arc::new(RefreshSignal::new());
        let watch = RefreshWatch::new(&signal, &Arc::new(AtomicBool::new(true)));
        drop(signal);
        assert!(watch.receiver.has_changed().is_err());
        assert!(!watch.acknowledge());
        watch.queued_until(Instant::now());
    }

    #[test]
    fn close_wakes_a_listener_even_with_an_unacknowledged_frame() {
        let signal = Arc::new(RefreshSignal::new());
        let alive = Arc::new(AtomicBool::new(true));
        let mut watch = RefreshWatch::new(&signal, &alive);
        signal.notify();
        watch.receiver.borrow_and_update();
        assert!(!watch.receiver.has_changed().unwrap());
        alive.store(false, Ordering::Release);
        signal.wake_on_close();
        assert!(watch.receiver.has_changed().unwrap());
    }
}
