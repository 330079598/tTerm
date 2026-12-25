//! Short, time-based upward smoothing for automatic output on the main screen.
//!
//! A frame that only advances a few lines is painted from the previous frame's
//! position and caught up over about 50 ms. The state keeps at most six rows
//! from the old top, so a burst cannot grow an unbounded queue; anything
//! larger snaps to the newest frame instead of animating.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Context, Pixels, Window, px};
use tterm_terminal::mode::Modes;

use super::TerminalView;
use super::frame::FrameData;
use super::row::RowLayout;

/// The largest automatic scroll distance that is smoothed in one animation.
pub(super) const MAX_SCROLL_LINES: usize = 6;

/// The time a smooth catch-up takes, independent of how many frames arrive.
const SCROLL_DURATION: Duration = Duration::from_millis(50);

/// The rows and offset one prepared frame paints while smoothing.
pub struct SmoothPaint {
    pub(super) offset: Pixels,
    pub(super) top_rows: Vec<Arc<RowLayout>>,
}

#[derive(Clone, Copy)]
struct Animation {
    started: Instant,
    from_lines: f32,
}

/// The view-local smooth scroll state.
#[derive(Default)]
pub(super) struct SmoothScroll {
    animation: Option<Animation>,
    top_rows: Vec<Arc<RowLayout>>,
    painted_offset: f32,
    last_shift: Option<usize>,
}

/// The inputs one output frame needs to start or continue smoothing.
pub(super) struct SmoothFrameRequest<'a> {
    pub(super) previous: Option<&'a FrameData>,
    pub(super) data: &'a FrameData,
    pub(super) output_pending: bool,
    pub(super) bounds_changed: bool,
    pub(super) now: Instant,
    pub(super) scale_factor: f32,
    pub(super) window: &'a Window,
}

impl SmoothScroll {
    /// Whether a continuation frame still belongs to an animation.
    pub(super) fn is_animating(&self) -> bool {
        self.animation.is_some()
    }

    /// The device-pixel-snapped downward offset painted by the last frame.
    pub(super) fn offset(&self) -> Pixels {
        px(self.painted_offset)
    }

    /// The number of rows retained above the current frame.
    pub(super) fn top_len(&self) -> usize {
        self.top_rows.len()
    }

    /// The clean output scroll distance detected on the last data frame.
    pub(super) fn last_shift(&self) -> Option<usize> {
        self.last_shift
    }

    /// Drops the animation, its retained rows and the painted offset.
    pub(super) fn cancel(&mut self) -> bool {
        let was_active = self.animation.take().is_some()
            || !self.top_rows.is_empty()
            || self.painted_offset != 0.0;
        self.top_rows.clear();
        self.painted_offset = 0.0;
        self.last_shift = None;
        was_active
    }

    /// Starts or extends an animation by `shift` lines from `old_rows`.
    ///
    /// The current remaining offset is added to the new movement. Exceeding
    /// the six-line budget catches up immediately instead of queueing more.
    pub(super) fn extend(
        &mut self,
        shift: usize,
        old_rows: &[Arc<RowLayout>],
        now: Instant,
    ) -> bool {
        if shift == 0 || shift > MAX_SCROLL_LINES || shift >= old_rows.len() {
            self.cancel();
            return false;
        }
        let current = match self.remaining(now) {
            Some(lines) => lines,
            None => {
                self.cancel();
                0.0
            }
        };
        let total = (current + shift as f32).min(MAX_SCROLL_LINES as f32);
        let needed = (total.ceil() as usize).clamp(1, MAX_SCROLL_LINES);
        let mut combined = Vec::with_capacity(self.top_rows.len() + shift);
        combined.append(&mut self.top_rows);
        combined.extend(old_rows.iter().take(shift).cloned());
        if combined.len() < needed {
            self.cancel();
            return false;
        }
        let start = combined.len() - needed;
        self.top_rows = combined.split_off(start);
        self.animation = Some(Animation {
            started: now,
            from_lines: total,
        });
        true
    }

    /// Advances the animation to `now` and snaps its offset to device pixels.
    ///
    /// Returns `None` once the time is up and resets the state to exactly zero.
    pub(super) fn animate(
        &mut self,
        now: Instant,
        cell_height: f32,
        scale_factor: f32,
    ) -> Option<SmoothPaint> {
        let Some(remaining) = self.remaining(now) else {
            self.cancel();
            return None;
        };
        if !cell_height.is_finite() || cell_height <= 0.0 {
            self.cancel();
            return None;
        }
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        let snapped = ((remaining * cell_height * scale).round() / scale).max(0.0);
        self.painted_offset = snapped;
        Some(SmoothPaint {
            offset: px(snapped),
            top_rows: self.top_rows.clone(),
        })
    }

    /// The remaining offset in lines at `now`, or `None` when no animation is live.
    fn remaining(&self, now: Instant) -> Option<f32> {
        let animation = self.animation?;
        let elapsed = now.saturating_duration_since(animation.started);
        if elapsed >= SCROLL_DURATION {
            return None;
        }
        let progress = elapsed.as_secs_f32() / SCROLL_DURATION.as_secs_f32();
        Some(animation.from_lines * (1.0 - progress))
    }
}

/// Returns the number of whole lines the screen scrolled up, if it is a clean
/// automatic output scroll on the ordinary bottom-anchored screen.
pub(super) fn scroll_shift(previous: &FrameData, current: &FrameData) -> Option<usize> {
    if previous.grid() != current.grid()
        || previous.style_epoch != current.style_epoch
        || previous.metrics != current.metrics
        || previous.rows.len() != current.rows.len()
    {
        return None;
    }
    let old = &previous.snapshot;
    let new = &current.snapshot;
    let alt_screen = Modes::ALT_SCREEN;
    if old.modes().contains(alt_screen)
        || new.modes().contains(alt_screen)
        || !old.is_scrolled_to_bottom()
        || !new.is_scrolled_to_bottom()
        || old.selection().is_some()
        || new.selection().is_some()
        || same_position(&previous.rows, &current.rows)
    {
        return None;
    }
    let old_history = old.history_size();
    let new_history = new.history_size();
    if new_history > old_history {
        let shift = new_history - old_history;
        if shift > MAX_SCROLL_LINES || !overlaps(&previous.rows, &current.rows, shift) {
            return None;
        }
        return Some(shift);
    }
    if new_history != old_history || !new.damage().is_full() {
        return None;
    }
    let mut found = None;
    for shift in 1..=MAX_SCROLL_LINES {
        if overlaps(&previous.rows, &current.rows, shift) {
            if found.is_some() {
                return None;
            }
            found = Some(shift);
        }
    }
    found
}

/// Whether two unchanged rows still share the same shaped layout.
fn overlaps(old: &[Arc<RowLayout>], new: &[Arc<RowLayout>], shift: usize) -> bool {
    if old.len() != new.len() || shift == 0 || shift + 1 >= old.len() {
        return false;
    }
    let last_old = old.len() - 1;
    for (offset, new_row) in new.iter().enumerate().take(old.len() - shift) {
        let old_index = offset + shift;
        // The old bottom line may still be written by output while it moves.
        if old_index == last_old {
            continue;
        }
        if !Arc::ptr_eq(&old[old_index], new_row) {
            return false;
        }
    }
    true
}

/// Rejects a frame that only edited a line in place instead of moving rows.
fn same_position(old: &[Arc<RowLayout>], new: &[Arc<RowLayout>]) -> bool {
    let checked = old.len().saturating_sub(1);
    checked > 0
        && old[..checked]
            .iter()
            .zip(&new[..checked])
            .all(|(left, right)| Arc::ptr_eq(left, right))
}

/// Whether a frame only rewrote the last line or repeated the previous frame.
fn only_appended_last_line(previous: &FrameData, current: &FrameData) -> bool {
    previous.grid() == current.grid()
        && previous.style_epoch == current.style_epoch
        && previous.metrics == current.metrics
        && previous.rows.len() == current.rows.len()
        && previous.snapshot.history_size() == current.snapshot.history_size()
        && same_position(&previous.rows, &current.rows)
}

impl TerminalView {
    /// Whether view state forbids starting or continuing smooth output scroll.
    pub(super) fn smooth_blocked(
        &self,
        frame: &FrameData,
        cx: &Context<Self>,
        bounds_changed: bool,
    ) -> bool {
        let snapshot = &frame.snapshot;
        cx.reduce_motion()
            || bounds_changed
            || !self.visible
            || self.pointer.is_pressed()
            || self.pointer.is_dragging_scrollbar()
            || self.composition.active()
            || self.ime_confirm
            || self.preedit.is_some()
            || self.predictive_echo.is_some()
            || self.link.hovered().is_some()
            || self.link.has_pending()
            || !self.search_overlay.is_empty()
            || self.keyword_highlight.has_rules()
            || snapshot.modes().contains(Modes::ALT_SCREEN)
            || !snapshot.is_scrolled_to_bottom()
            || snapshot.selection().is_some()
    }

    /// Cancels a live animation and asks for a frame when anything was visible.
    pub(super) fn cancel_smooth(&mut self, cx: &mut Context<Self>) {
        if self.smooth.cancel() {
            self.invalidate(cx);
        }
    }

    /// Continues an animation-only frame without taking a new snapshot.
    pub(super) fn smooth_continue(
        &mut self,
        data: &FrameData,
        now: Instant,
        scale_factor: f32,
        window: &Window,
    ) -> Option<SmoothPaint> {
        self.smooth.last_shift = None;
        let paint = self
            .smooth
            .animate(now, data.metrics.cell_height, scale_factor);
        if paint.is_some() {
            window.request_animation_frame();
        }
        paint
    }

    /// Starts, extends or clears smoothing after a freshly built output frame.
    pub(super) fn smooth_after_data(
        &mut self,
        request: SmoothFrameRequest<'_>,
        cx: &Context<Self>,
    ) -> Option<SmoothPaint> {
        if !request.output_pending {
            self.smooth.cancel();
            return None;
        }
        let blocked = self.smooth_blocked(request.data, cx, request.bounds_changed);
        let mut shift = None;
        match request.previous {
            Some(previous) if !blocked => {
                if let Some(found) = scroll_shift(previous, request.data) {
                    shift = Some(found);
                    self.smooth.extend(found, &previous.rows, request.now);
                } else if !(self.smooth.is_animating()
                    && only_appended_last_line(previous, request.data))
                {
                    self.smooth.cancel();
                }
            }
            _ => {
                self.smooth.cancel();
            }
        }
        self.smooth.last_shift = shift;
        let paint = self.smooth.animate(
            request.now,
            request.data.metrics.cell_height,
            request.scale_factor,
        );
        if paint.is_some() {
            request.window.request_animation_frame();
        }
        paint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(count: usize) -> Vec<Arc<RowLayout>> {
        (0..count).map(|_| Arc::new(RowLayout::empty(1))).collect()
    }

    #[test]
    fn animation_follows_time_and_finishes_at_zero() {
        let start = Instant::now();
        let rows = rows(10);
        let mut smooth = SmoothScroll::default();
        assert!(smooth.extend(2, &rows, start));
        let first = smooth.animate(start, 20.0, 1.0).unwrap();
        assert_eq!(first.offset, px(40.0));
        let middle = smooth
            .animate(start + Duration::from_millis(25), 20.0, 1.0)
            .unwrap();
        assert_eq!(middle.offset, px(20.0), "motion is linear over 50 ms");
        let later = smooth
            .animate(start + Duration::from_millis(40), 20.0, 1.0)
            .unwrap();
        assert!(
            later.offset < middle.offset,
            "continuation keeps progressing"
        );
        assert!(smooth.animate(start + SCROLL_DURATION, 20.0, 1.0).is_none());
        assert_eq!(smooth.offset(), px(0.0));
        assert!(!smooth.is_animating());
    }

    #[test]
    fn continuous_output_stays_bounded_and_clamps_to_six_lines() {
        let start = Instant::now();
        let rows = rows(10);
        let mut smooth = SmoothScroll::default();
        assert!(smooth.extend(3, &rows, start));
        let later = start + Duration::from_millis(1);
        assert!(smooth.extend(3, &rows, later));
        let paint = smooth.animate(later, 20.0, 1.0).unwrap();
        assert!(paint.top_rows.len() <= MAX_SCROLL_LINES);
        assert!(paint.offset <= px(MAX_SCROLL_LINES as f32 * 20.0));
        assert!(smooth.extend(1, &rows, later));
        let clamped = smooth.animate(later, 20.0, 1.0).unwrap();
        assert_eq!(clamped.offset, px(MAX_SCROLL_LINES as f32 * 20.0));
        assert_eq!(clamped.top_rows.len(), MAX_SCROLL_LINES);
        assert_eq!(
            smooth.top_rows.len(),
            MAX_SCROLL_LINES,
            "only the newest six rows are retained"
        );
        assert!(smooth.is_animating());
        assert!(!smooth.extend(7, &rows, later));
        assert!(!smooth.is_animating());
        assert!(smooth.animate(later, 20.0, 1.0).is_none());
        assert_eq!(smooth.offset(), px(0.0));
    }

    #[test]
    fn cancel_clears_the_offset_and_retained_rows() {
        let start = Instant::now();
        let rows = rows(10);
        let mut smooth = SmoothScroll::default();
        assert!(smooth.extend(1, &rows, start));
        assert!(smooth.animate(start, 20.0, 1.0).is_some());
        assert!(smooth.cancel());
        assert_eq!(smooth.offset(), px(0.0));
        assert!(smooth.top_rows.is_empty());
        assert!(!smooth.cancel());
    }
}
