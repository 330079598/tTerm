//! The recording hooks the controller's tests apply their decisions to.
//!
//! Nothing here ships: it records the toast, the system notification, the
//! badge, the bell, the poll and the repaint instead of showing them, so a
//! decision is asserted without a window.

use std::cell::RefCell;
use std::rc::Rc;

use tterm_ui::components::toast::ToastVariant;

use super::{Announcement, NotificationHooks};

/// Everything the controller asked the window to do.
#[derive(Default)]
pub(super) struct Recorded {
    pub system: Vec<Announcement>,
    pub toasts: Vec<(Announcement, ToastVariant)>,
    pub dismissed: Vec<String>,
    pub badges: Vec<u32>,
    pub flashed: Vec<String>,
    pub bells: usize,
    pub polls: Vec<(String, u64)>,
    pub repaints: usize,
}

/// A hook that records instead of drawing, for the controller's tests.
#[derive(Default, Clone)]
pub(super) struct RecordingHooks {
    inner: Rc<RefCell<Recorded>>,
}

impl RecordingHooks {
    pub(super) fn recorded(&self) -> std::cell::Ref<'_, Recorded> {
        self.inner.borrow()
    }
}

impl NotificationHooks for RecordingHooks {
    fn show_system(&mut self, announcement: Announcement) {
        self.inner.borrow_mut().system.push(announcement);
    }

    fn show_toast(&mut self, announcement: Announcement, variant: ToastVariant) {
        self.inner.borrow_mut().toasts.push((announcement, variant));
    }

    fn dismiss_toast(&mut self, tab_id: &str) {
        self.inner.borrow_mut().dismissed.push(tab_id.to_owned());
    }

    fn set_badge(&mut self, count: u32) {
        self.inner.borrow_mut().badges.push(count);
    }

    fn flash_bell(&mut self, tab_id: String) {
        self.inner.borrow_mut().flashed.push(tab_id);
    }

    fn play_bell(&mut self) {
        self.inner.borrow_mut().bells += 1;
    }

    fn schedule_poll(&mut self, tab_id: String, at_ms: u64) {
        self.inner.borrow_mut().polls.push((tab_id, at_ms));
    }

    fn request_repaint(&mut self) {
        self.inner.borrow_mut().repaints += 1;
    }
}
