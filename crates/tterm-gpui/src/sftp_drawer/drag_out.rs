//! The timing and state behind a drag out of the SFTP list.
//!
//! A press on a row becomes a native drag only after the pointer moves far
//! enough, and the click that ends the press must not act on the row again.
//! The drawer also counts the drag sessions in flight, because the window's
//! own file drop can see a drag pass over it, and a file manager can report a
//! drop just after the native session returns.

use std::time::{Duration, Instant};

use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_platform::drag::DragOutItem;

/// How far a press must move before it becomes a drag, as in the browser.
pub const DRAG_THRESHOLD_PX: f32 = 4.0;

/// How long a finished drag still counts as active.
///
/// A drop can reach the window a moment after the native session returns, so
/// the window must keep ignoring its own drop for that long.
pub const SELF_DROP_SETTLE_MS: u64 = 500;

/// Whether a press that started at `origin` has moved far enough to drag.
pub fn exceeds_drag_threshold(origin: (f32, f32), current: (f32, f32)) -> bool {
    (current.0 - origin.0).hypot(current.1 - origin.1) >= DRAG_THRESHOLD_PX
}

/// The metadata the native drag shows for `entries`.
pub fn drag_out_items(entries: &[SftpDirectoryEntry]) -> Vec<DragOutItem> {
    entries
        .iter()
        .map(|entry| DragOutItem {
            name: entry.name.clone(),
            is_dir: entry.is_dir,
        })
        .collect()
}

/// One press that may still become a drag.
#[derive(Debug)]
pub struct DragOutPress {
    /// Where the press started, in window pixels.
    pub origin: (f32, f32),
    /// The rows the drag would carry.
    pub entries: Vec<SftpDirectoryEntry>,
}

/// The press in progress and whether it already became a drag.
///
/// `started` outlives the press because the click that ends it arrives after
/// the mouse-up, so the drawer reads and then consumes the flag.
#[derive(Debug, Default)]
pub struct DragOutPressState {
    pending: Option<DragOutPress>,
    started: bool,
}

impl DragOutPressState {
    /// Watches a press that started at `origin` and would drag `entries`.
    pub fn begin(&mut self, origin: (f32, f32), entries: Vec<SftpDirectoryEntry>) {
        self.started = false;
        self.pending = (!entries.is_empty()).then_some(DragOutPress { origin, entries });
    }

    /// Whether a press is still waiting to move far enough.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether the current press has already become a drag.
    pub fn started(&self) -> bool {
        self.started
    }

    /// Advances the pending press, returning the rows once it becomes a drag.
    pub fn advance(&mut self, position: (f32, f32)) -> Option<Vec<SftpDirectoryEntry>> {
        let press = self.pending.as_ref()?;
        if !exceeds_drag_threshold(press.origin, position) {
            return None;
        }
        let press = self.pending.take()?;
        self.started = true;
        Some(press.entries)
    }

    /// Ends the press, keeping `started` for the trailing click to read.
    pub fn end_press(&mut self) {
        self.pending = None;
    }

    /// Consumes the flag a drag sets, so its trailing click is ignored once.
    pub fn take_click_suppression(&mut self) -> bool {
        std::mem::take(&mut self.started)
    }

    /// Clears the flag when the trailing click never arrives.
    pub fn clear_suppression(&mut self) {
        self.started = false;
    }

    /// Drops the press and its suppression, as losing focus does.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.started = false;
    }
}

/// The drag sessions in flight and the settle window after the last one.
#[derive(Debug, Default)]
pub struct DragOutActivity {
    active_count: usize,
    settle_until: Option<Instant>,
}

impl DragOutActivity {
    /// Counts a drag session that is about to start.
    pub fn begin(&mut self) {
        self.active_count = self.active_count.saturating_add(1);
    }

    /// Ends a drag session, extending the settle window from `now`.
    pub fn end_at(&mut self, now: Instant) {
        self.active_count = self.active_count.saturating_sub(1);
        let until = now + Duration::from_millis(SELF_DROP_SETTLE_MS);
        self.settle_until = Some(match self.settle_until {
            Some(existing) => existing.max(until),
            None => until,
        });
    }

    /// Ends a drag session at the current time.
    pub fn end(&mut self) {
        self.end_at(Instant::now());
    }

    /// Whether a drag is in flight or its settle window is still open at
    /// `now`.
    pub fn is_active_at(&self, now: Instant) -> bool {
        self.active_count > 0 || self.settle_until.is_some_and(|until| now < until)
    }

    /// Whether a drag is in flight or its settle window is still open.
    pub fn is_active(&self) -> bool {
        self.is_active_at(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::entry;
    use super::*;

    #[test]
    fn the_threshold_matches_the_browser_drag_distance() {
        assert!(!exceeds_drag_threshold((10.0, 10.0), (13.9, 10.0)));
        assert!(exceeds_drag_threshold((10.0, 10.0), (14.0, 10.0)));
        assert!(exceeds_drag_threshold((0.0, 0.0), (3.0, 4.0)));
    }

    #[test]
    fn drag_items_carry_the_name_and_kind() {
        let items = drag_out_items(&[
            entry("/home/user", "logs", true),
            entry("/home/user", "app.log", false),
        ]);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "logs");
        assert!(items[0].is_dir);
        assert_eq!(items[1].name, "app.log");
        assert!(!items[1].is_dir);
    }

    #[test]
    fn a_press_becomes_a_drag_only_after_moving_far_enough() {
        let mut state = DragOutPressState::default();
        state.begin((10.0, 10.0), vec![entry("/home/user", "app.log", false)]);
        assert!(state.has_pending());
        assert!(!state.started());

        assert_eq!(state.advance((12.0, 12.0)), None);
        assert!(state.has_pending());
        assert!(!state.started());

        let dragged = state
            .advance((15.0, 10.0))
            .expect("the press became a drag");
        assert_eq!(dragged, vec![entry("/home/user", "app.log", false)]);
        assert!(state.started());
        assert!(!state.has_pending());
    }

    #[test]
    fn a_drag_suppresses_its_trailing_click_once() {
        let mut state = DragOutPressState::default();
        state.begin((0.0, 0.0), vec![entry("/home/user", "app.log", false)]);
        assert!(state.advance((8.0, 0.0)).is_some());

        state.end_press();
        assert!(state.take_click_suppression());
        assert!(!state.take_click_suppression());
    }

    #[test]
    fn clearing_the_suppression_lets_the_next_click_through() {
        let mut state = DragOutPressState::default();
        state.begin((0.0, 0.0), vec![entry("/home/user", "app.log", false)]);
        assert!(state.advance((8.0, 0.0)).is_some());

        state.clear_suppression();
        assert!(!state.take_click_suppression());
    }

    #[test]
    fn cancelling_a_press_drops_it_and_its_suppression() {
        let mut state = DragOutPressState::default();
        state.begin((0.0, 0.0), vec![entry("/home/user", "app.log", false)]);
        assert!(state.advance((8.0, 0.0)).is_some());

        state.cancel();
        assert!(!state.has_pending());
        assert!(!state.started());
        assert!(!state.take_click_suppression());
    }

    #[test]
    fn an_empty_selection_never_becomes_a_press() {
        let mut state = DragOutPressState::default();
        state.begin((0.0, 0.0), Vec::new());
        assert!(!state.has_pending());
        assert_eq!(state.advance((10.0, 10.0)), None);
    }

    #[test]
    fn a_finished_drag_stays_active_for_the_settle_window() {
        let mut activity = DragOutActivity::default();
        let now = Instant::now();
        assert!(!activity.is_active_at(now));

        activity.begin();
        assert!(activity.is_active_at(now + Duration::from_secs(30)));

        activity.end_at(now);
        assert!(activity.is_active_at(now));
        assert!(activity.is_active_at(now + Duration::from_millis(499)));
        assert!(!activity.is_active_at(now + Duration::from_millis(500)));
    }

    #[test]
    fn overlapping_drags_settle_from_the_last_one() {
        let mut activity = DragOutActivity::default();
        let now = Instant::now();
        activity.begin();
        activity.begin();
        activity.end_at(now);
        assert!(activity.is_active_at(now + Duration::from_millis(400)));

        activity.end_at(now + Duration::from_millis(100));
        assert!(activity.is_active_at(now + Duration::from_millis(599)));
        assert!(!activity.is_active_at(now + Duration::from_millis(600)));
    }
}
