//! Coalesce terminal output at the frame boundary shared by all panes.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui_kit::{Context, EntityId, Window};

use super::Prototype;

#[derive(Default)]
pub(super) struct OutputFrames {
    armed: Cell<bool>,
    pending: Vec<EntityId>,
    clock: Cell<Option<Deadline>>,
    #[cfg(windows)]
    coverage: Cell<Option<(Instant, bool)>>,
    #[cfg(windows)]
    pub(super) late_paint: crate::app_window::windows_paint::LatePaint,
}

#[derive(Clone, Copy)]
struct Deadline {
    at: Instant,
    period: Duration,
}

impl Deadline {
    fn period(refresh: Option<Duration>) -> Option<Duration> {
        // Windows can report a 59.94 Hz mode as 59 Hz. The compositor
        // callback may instead run at the much faster primary display rate.
        match refresh? {
            d if d < Duration::from_micros(16_500) => None,
            d if d <= Duration::from_micros(17_100) => Some(Duration::from_nanos(16_666_667)),
            d => Some(d),
        }
    }

    fn next(self, now: Instant) -> Self {
        // Preserve phase across fractional frame ratios. After a stall,
        // discard missed frames so there is no burst of catch-up paints.
        let next = self.at + self.period;
        Self {
            at: if next > now { next } else { now + self.period },
            ..self
        }
    }

    fn early(self, now: Instant) -> bool {
        // Allow normal scheduling jitter on a native 60 Hz callback.
        self.at.saturating_duration_since(now) > Duration::from_millis(1)
    }
}

impl OutputFrames {
    /// Keep the keyboard pane and interactive feedback on the normal watch
    /// path. Sibling panes can share the scheduled window callback.
    pub(super) fn check_pane_on_frame(
        &self,
        tab: &super::WindowTab,
        active: bool,
        cx: &Context<Prototype>,
    ) {
        if !active
            && self.armed.get()
            && let Some(deadline) = self.wake_deadline()
            && tab.view.read(cx).is_visible()
            && !tab.password_prompt.has_prompt()
            && !tab.predictive_echo.observes_output()
            && let Some(session) = tab.binding.as_ref().and_then(|binding| binding.session())
        {
            session.check_output_on_frame(deadline);
        }
    }

    /// Reopen the wake path in time for a paced frame or a late paint.
    pub(super) fn wake_deadline(&self) -> Option<Instant> {
        #[cfg(windows)]
        if let Some(deadline) = self.late_paint.deadline() {
            return Some(deadline);
        }
        self.clock.get().map(|deadline| deadline.at)
    }

    fn period(&self, window: &Window, cx: &Context<Prototype>) -> Option<Duration> {
        let refresh = window.refresh_interval(cx)?;
        if let Some(period) = Deadline::period(Some(refresh)) {
            return Some(period);
        }
        if window.is_window_active() {
            #[cfg(windows)]
            self.coverage.set(None);
            return None;
        }
        #[cfg(windows)]
        if self.covered(window) {
            return Some(Duration::from_nanos(16_666_667));
        }
        // Keep visible output on fast secondary windows responsive without
        // paying for every 170 or 240 Hz tick after focus moves away.
        (refresh < Duration::from_millis(8)).then_some(Duration::from_nanos(8_333_333))
    }

    #[cfg(windows)]
    fn covered(&self, window: &Window) -> bool {
        let now = Instant::now();
        if let Some((last, covered)) = self.coverage.get()
            && now.duration_since(last) < Duration::from_millis(100)
        {
            return covered;
        }
        let covered = crate::app_window::windows_coverage::covered(window);
        self.coverage.set(Some((now, covered)));
        covered
    }

    /// The first wake after an idle period still redraws immediately.
    pub(super) fn defer(&mut self, view: EntityId) -> bool {
        if !self.armed.get() {
            return false;
        }
        if !self.pending.contains(&view) {
            self.pending.push(view);
        }
        true
    }
}

impl Prototype {
    pub(super) fn arm_output_frame(&self, window: &Window, cx: &Context<Self>) {
        let frames = &self.output_frames;
        if !cfg!(windows) || !window.is_visible() || frames.armed.replace(true) {
            return;
        }
        if frames.clock.get().is_none() {
            frames
                .clock
                .set(frames.period(window, cx).map(|period| Deadline {
                    at: Instant::now() + period,
                    period,
                }));
        }
        #[cfg(windows)]
        frames.late_paint.arm(window, cx);
        let root = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = root.update(cx, |root, cx| root.output_frame(window, cx));
        });
    }

    fn output_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        let frames = &mut self.output_frames;
        frames.armed.set(false);
        #[cfg(windows)]
        frames.late_paint.cancel();
        let deadline = frames.clock.take();
        if !window.is_visible() {
            frames.pending.clear();
            return;
        }

        let now = Instant::now();
        let period = frames.period(window, cx);
        let deadline = deadline.filter(|d| Some(d.period) == period);
        if deadline.is_some_and(|d| d.early(now)) {
            frames.clock.set(deadline);
            self.arm_output_frame(window, cx);
            return;
        }

        let mut updated = false;
        // A close, reconnect or tab switch may have replaced a pane. Resolve
        // the current bindings without keeping the old session or view alive.
        for id in self.visible_ids() {
            let Some(tab) = self.tabs.get(id) else {
                continue;
            };
            if !tab.view.read(cx).is_visible() {
                continue;
            }
            // Paint messages can overtake the async wake. Consume its bit
            // even if an earlier packet already queued this view.
            let fresh = tab
                .binding
                .as_ref()
                .and_then(|b| b.session())
                .is_some_and(|session| session.take_frame_refresh());
            if fresh || self.output_frames.pending.contains(&tab.view.entity_id()) {
                tab.view.update(cx, |view, cx| view.notify_output(cx));
                // Input can start between the first wake and this paint.
                // Reconcile it against the latest coalesced output, too.
                if tab.password_prompt.has_prompt() {
                    cx.notify();
                }
                if tab.predictive_echo.observes_output() {
                    self.observe_predictive_echo_output(id, cx);
                }
                updated = true;
            }
        }
        self.output_frames.pending.clear();
        if updated {
            self.output_frames.clock.set(deadline.map(|d| d.next(now)));
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext, TestAppContext};

    use super::*;

    #[test]
    fn only_slow_displays_need_an_output_deadline() {
        assert_eq!(Deadline::period(None), None);
        for hz in [75, 90, 120, 144, 170] {
            assert_eq!(Deadline::period(Some(Duration::from_secs(1) / hz)), None);
        }
        let slow = Duration::from_millis(25);
        assert_eq!(Deadline::period(Some(slow)), Some(slow));
    }

    #[test]
    fn a_sixty_hz_display_keeps_phase_on_both_frame_sources() {
        let start = Instant::now();
        for hz in [60, 170] {
            for reported in [59, 60] {
                let period = Deadline::period(Some(Duration::from_secs(1) / reported)).unwrap();
                let mut deadline = Deadline {
                    at: start + period,
                    period,
                };
                let mut count = 0;
                for tick in 1..=hz * 60 {
                    let now = start + Duration::from_secs(tick) / hz as u32;
                    if !deadline.early(now) {
                        count += 1;
                        deadline = deadline.next(now);
                    }
                }
                assert_eq!(count, 3600);
            }
        }
    }

    #[test]
    fn resuming_after_a_pause_skips_the_missed_frames() {
        let period = Duration::from_nanos(16_666_667);
        let at = Instant::now();
        let resumed = at + Duration::from_secs(2);
        let next = Deadline { at, period }.next(resumed);
        assert_eq!(next.at, resumed + period);
        assert!(next.early(resumed));
        assert!(!next.early(next.at - Duration::from_micros(500)));
    }

    #[gpui_kit::test]
    fn a_burst_queues_each_view_once_only_while_a_callback_is_armed(cx: &mut TestAppContext) {
        let first = cx.new(|_| ());
        let second = cx.new(|_| ());
        let mut frames = OutputFrames::default();
        assert!(!frames.defer(first.entity_id()));
        frames.armed.set(true);
        assert!(frames.defer(first.entity_id()));
        assert!(frames.defer(second.entity_id()));
        assert!(frames.defer(first.entity_id()));
        assert_eq!(frames.pending, [first.entity_id(), second.entity_id()]);
    }
}
