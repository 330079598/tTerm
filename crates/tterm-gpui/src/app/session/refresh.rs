//! A waiting UI task must never keep its own notification sender alive.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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

    /// Check both sides of the wait. A late subscriber can already have
    /// seen the close notification, and a queued refresh can race a close.
    pub async fn changed(&mut self) -> bool {
        self.alive.load(Ordering::Acquire)
            && self.receiver.changed().await.is_ok()
            && self.alive.load(Ordering::Acquire)
    }

    /// Marks the current refresh as handled so the next batch can wake the view.
    pub fn acknowledge(&self) {
        if let Some(refresh) = self.refresh.upgrade() {
            refresh.acknowledge();
        }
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
        watch.acknowledge();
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
