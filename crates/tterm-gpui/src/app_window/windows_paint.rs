//! A missed compositor tick should not strand a pending terminal frame.
//! Use the next output wake as the clock, so idle panes need no timer.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, App, PowerMode, ThermalState, Window};
use windows::Win32::Graphics::Gdi::{GetUpdateRect, InvalidateRect};

use super::windows_backdrop::window_hwnd;

/// One chance per window frame to recover a late Windows paint.
#[derive(Default)]
pub(crate) struct LatePaint {
    pending: Cell<Option<(Instant, AnyWindowHandle)>>,
}

impl LatePaint {
    /// Only track foreground high-refresh windows. The terminal already
    /// coalesces output at a lower rate on slower and inactive displays.
    pub(crate) fn arm(&self, window: &Window, cx: &App) {
        let delay = recovery_delay(window.is_window_active(), window.refresh_interval(cx));
        self.pending
            .set(delay.map(|delay| (Instant::now() + delay, window.window_handle())));
    }

    /// Keep the first output wake after this instant available for recovery.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.pending.get().map(|(deadline, _)| deadline)
    }

    /// A normal frame consumes the opportunity even if no new data arrived.
    pub(crate) fn cancel(&self) {
        self.pending.set(None);
    }

    /// Recheck the current window just before invalidating it. A move, a
    /// close or a power transition may have occurred since the previous draw.
    pub(crate) fn on_output(&self, cx: &mut App, visible: impl FnOnce(&App) -> bool) {
        let Some((deadline, handle)) = self.pending.get() else {
            return;
        };
        if Instant::now() < deadline || !visible(cx) {
            return;
        }
        self.cancel();
        let _ = handle.update(cx, |_, window, cx| {
            if window.is_visible()
                && recovery_delay(window.is_window_active(), window.refresh_interval(cx)).is_some()
                && cx.power_mode() != PowerMode::LowPower
                && !matches!(
                    cx.thermal_state(),
                    ThermalState::Serious | ThermalState::Critical
                )
            {
                request_paint(window);
            }
        });
    }
}

fn recovery_delay(active: bool, interval: Option<Duration>) -> Option<Duration> {
    // Leave some slack at 120 Hz so ordinary scheduling jitter does not
    // compete with the compositor. Faster displays share the 120 Hz budget.
    const BUDGET: Duration = Duration::from_nanos(8_333_334);
    let period = interval?;
    (active && !period.is_zero() && period <= BUDGET)
        .then(|| BUDGET.max(period + Duration::from_millis(1)))
}

fn request_paint(window: &Window) {
    let Some(hwnd) = window_hwnd(window) else {
        return;
    };
    // SAFETY: The HWND is borrowed from the live window on its own UI
    // thread. Neither call retains a pointer or forces a synchronous draw.
    // GPUI still decides whether the callback has work and owns Present.
    unsafe {
        if !GetUpdateRect(hwnd, None, false).as_bool() {
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn only_the_first_visible_wake_after_the_deadline_consumes_the_request(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let window = cx.add_window(|_, _| gpui_kit::Empty);
        let paint = LatePaint::default();
        cx.update(|cx| {
            let later = Instant::now() + Duration::from_secs(60);
            paint.pending.set(Some((later, *window)));
            paint.on_output(cx, |_| panic!("early wake queried the view"));
            assert!(paint.pending.get().is_some());
            paint.pending.set(Some((Instant::now(), *window)));
            paint.on_output(cx, |_| false);
            assert!(paint.pending.get().is_some());
            paint.on_output(cx, |_| true);
            assert!(paint.pending.get().is_none());
            paint.on_output(cx, |_| panic!("a second pane retried the same frame"));
        });
    }

    #[gpui_kit::test]
    fn delivering_the_normal_frame_cancels_the_fallback(cx: &mut gpui_kit::TestAppContext) {
        let window = cx.add_window(|_, _| gpui_kit::Empty);
        let paint = LatePaint::default();
        paint.pending.set(Some((Instant::now(), *window)));
        paint.cancel();
        cx.update(|cx| paint.on_output(cx, |_| panic!("stale wake requested a paint")));
    }

    #[test]
    fn inactive_slow_and_unknown_displays_rely_on_normal_callbacks() {
        assert_eq!(recovery_delay(false, Some(Duration::from_millis(5))), None);
        assert_eq!(recovery_delay(true, None), None);
        assert_eq!(recovery_delay(true, Some(Duration::ZERO)), None);
        for hz in [60, 75, 90, 100] {
            assert_eq!(
                recovery_delay(true, Some(Duration::from_secs(1) / hz)),
                None
            );
        }
    }

    #[test]
    fn high_refresh_recovery_waits_for_the_frame_budget_and_jitter_margin() {
        for hz in [120, 144, 170, 240] {
            let period = Duration::from_secs(1) / hz;
            let delay = recovery_delay(true, Some(period)).unwrap();
            assert!(delay >= period + Duration::from_millis(1));
            assert!(delay >= Duration::from_secs(1) / 120);
            assert!(delay < period * 3);
        }
    }
}
