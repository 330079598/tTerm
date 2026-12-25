//! VS Code-style smooth cursor movement and an optional subtle cursor trail.
//!
//! The cursor glides between cell positions over [`CURSOR_DURATION`] with a
//! cubic ease-out curve. The animation is driven by the view's own frames: a
//! continuation frame reuses the previous snapshot and rows, and the animation
//! ends by dropping back to the exact crisp cursor path so an idle view stops
//! asking for frames.
//!
//! While a filled block cursor is in flight the rows beneath it keep painting
//! their glyphs. The block is painted at the interpolated position and the
//! glyphs under it are re-drawn through a content mask in the cursor accent,
//! which makes the inverted text slide with the block instead of flickering.
//!
//! The optional trail is an elastic four-corner smear: each corner of the
//! cursor shape catches up on its own schedule, so leading corners arrive
//! first and trailing corners stretch the polygon behind them.

use std::time::{Duration, Instant};

use gpui_kit::{Context, Window};
use tterm_terminal::grid::GridSize;
use tterm_terminal::snapshot::CursorShape;

use super::TerminalView;
use super::font::CellGeometry;
use super::frame::FrameData;
use super::paint::CursorPaint;
use trail::{
    TrailAnimation, centroid, corners, distance_in_cells, ease_out_cubic, progress, shape_rect,
    snap_rect, trail_paint,
};

mod paint;
pub(in crate::view) mod trail;

/// How long one smooth cursor glide takes.
pub(super) const CURSOR_DURATION: Duration = Duration::from_millis(80);
/// How long leading trail corners take to catch up with the cursor.
pub(super) const TRAIL_FAST_DURATION: Duration = Duration::from_millis(80);
/// How long trailing trail corners take to catch up with the cursor.
pub(super) const TRAIL_SLOW_DURATION: Duration = Duration::from_millis(200);
/// Minimum cursor jump distance, in cells, before a trail is shown.
pub(super) const TRAIL_MIN_DISTANCE_CELLS: f32 = 1.5;
/// How long after explicit user input `Explicit` mode keeps animating.
pub(super) const EXPLICIT_INPUT_WINDOW: Duration = Duration::from_millis(200);
/// How long a hidden cursor keeps its anchor so a flicker glides smoothly.
pub(super) const TRANSIENT_HIDE_WINDOW: Duration = Duration::from_millis(100);

/// When the cursor animates between cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SmoothCursorMode {
    /// Never animate; the cursor jumps immediately.
    #[default]
    Off,
    /// Animate only moves caused by the user's own typing or input.
    Explicit,
    /// Animate every cursor move that is not a discontinuity.
    On,
}

impl SmoothCursorMode {
    /// Reads the shared config's cursor animation mode name.
    pub fn from_config(value: &str) -> Self {
        match value {
            "explicit" => Self::Explicit,
            "on" => Self::On,
            _ => Self::Off,
        }
    }
}

/// The cursor animation settings one view starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorAnimationConfig {
    /// When cursor moves animate.
    pub mode: SmoothCursorMode,
    /// Whether a subtle trailing polygon follows the cursor.
    pub trail: bool,
}

/// A cursor rectangle in grid-relative logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CursorRect {
    /// Distance from the grid's left edge.
    pub x: f32,
    /// Distance from the grid's top edge.
    pub y: f32,
    /// Width of the rectangle.
    pub width: f32,
    /// Height of the rectangle.
    pub height: f32,
}

/// The interpolated cursor and its optional trail for one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct SmoothCursorPaint {
    /// The interpolated cursor rectangle, relative to the grid origin.
    pub rect: CursorRect,
    /// The trailing polygon, when the trail is visible.
    pub trail: Option<CursorTrailPaint>,
}

/// The trail behind a moving cursor.
#[derive(Clone, Debug, PartialEq)]
pub struct CursorTrailPaint {
    /// Grid-relative vertices of the convex hull around the trail and cursor.
    pub polygon: Vec<(f32, f32)>,
    /// How opaque the trail is painted.
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CursorAnchor {
    rect: CursorRect,
    shape: CursorShape,
    grid: GridSize,
    metrics: CellGeometry,
    style_epoch: u64,
    alt_screen: bool,
    display_offset: usize,
    scrollback_generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Animation {
    started: Instant,
    from_cursor: CursorRect,
    to: CursorRect,
    trail: TrailAnimation,
}

/// The inputs one frame gives the smooth cursor state.
pub(super) struct SmoothCursorRequest {
    pub(super) cursor: Option<CursorPaint>,
    pub(super) is_prediction: bool,
    pub(super) grid: GridSize,
    pub(super) metrics: CellGeometry,
    pub(super) style_epoch: u64,
    pub(super) alt_screen: bool,
    pub(super) display_offset: usize,
    pub(super) scrollback_generation: u64,
    pub(super) bounds_changed: bool,
    pub(super) scroll_shift: Option<usize>,
    pub(super) focused: bool,
    pub(super) visible: bool,
    pub(super) reduce_motion: bool,
    pub(super) composition_active: bool,
    pub(super) preedit_active: bool,
    pub(super) now: Instant,
    pub(super) scale_factor: f32,
}

/// The view-local smooth cursor state.
pub(super) struct SmoothCursor {
    config: CursorAnimationConfig,
    animation: Option<Animation>,
    anchor: Option<CursorAnchor>,
    hidden_since: Option<Instant>,
    last_explicit_input: Option<Instant>,
}

impl SmoothCursor {
    /// Creates the state around a starting configuration.
    pub(super) fn new(config: CursorAnimationConfig) -> Self {
        Self {
            config,
            animation: None,
            anchor: None,
            hidden_since: None,
            last_explicit_input: None,
        }
    }

    /// The current configuration.
    pub(super) fn config(&self) -> CursorAnimationConfig {
        self.config
    }

    /// Replaces the configuration without cancelling an animation.
    pub(super) fn set_config(&mut self, config: CursorAnimationConfig) {
        self.config = config;
    }

    /// Whether a glide or trail decay is still in flight.
    pub(super) fn is_animating(&self) -> bool {
        self.animation.is_some()
    }

    /// Drops any animation and anchor, reporting whether one was active.
    pub(super) fn cancel(&mut self) -> bool {
        let was_active = self.animation.take().is_some();
        self.anchor = None;
        self.hidden_since = None;
        was_active
    }

    /// Records a user-initiated input that starts the explicit-mode grace window.
    pub(super) fn note_explicit_input(&mut self, now: Instant) {
        self.last_explicit_input = Some(now);
    }

    /// Advances the animation and returns the paint for this frame.
    pub(super) fn update(&mut self, request: SmoothCursorRequest) -> Option<SmoothCursorPaint> {
        let Some(cursor) = request.cursor else {
            return self.hide(request.now);
        };
        if cursor.shape == CursorShape::Hidden {
            return self.hide(request.now);
        }
        let hidden_since = self.hidden_since.take();
        let target = cursor_rect(&cursor, &request.metrics);
        let metadata = CursorAnchor {
            rect: target,
            shape: cursor.shape,
            grid: request.grid,
            metrics: request.metrics,
            style_epoch: request.style_epoch,
            alt_screen: request.alt_screen,
            display_offset: request.display_offset,
            scrollback_generation: request.scrollback_generation,
        };
        // A cursor that stayed hidden past the tolerance window has moved
        // somewhere unrelated, so snap to it instead of gliding from a stale
        // anchor.
        if hidden_since.is_some_and(|since| {
            request.now.saturating_duration_since(since) > TRANSIENT_HIDE_WINDOW
        }) {
            self.animation = None;
            self.anchor = Some(metadata);
            return None;
        }
        let previous = self.adjusted_anchor(&request);
        if self.must_snap(&request, previous.as_ref()) {
            self.animation = None;
            self.anchor = Some(metadata);
            return None;
        }
        let Some(previous) = previous else {
            self.animation = None;
            self.anchor = Some(metadata);
            return None;
        };
        if let Some(mut animation) = self.animation {
            if let Some(shift) = request.scroll_shift {
                let dy = shift as f32 * request.metrics.cell_height;
                animation.from_cursor.y -= dy;
                animation.to.y -= dy;
                animation.trail.shift_y(dy);
                self.animation = Some(animation);
            }
            let now = request.now;
            // Let an already-approved glide finish even if the explicit-input
            // grace window elapses before the cursor settles.
            if rect_approx_eq(animation.to, target) {
                let elapsed = now.saturating_duration_since(animation.started);
                if elapsed >= self.duration(&animation) {
                    self.animation = None;
                    self.anchor = Some(metadata);
                    return None;
                }
                self.anchor = Some(metadata);
                return Some(self.paint_animation(
                    &animation,
                    &cursor,
                    elapsed,
                    request.scale_factor,
                ));
            }
            if !self.mode_allows(&request) {
                self.animation = None;
                self.anchor = Some(metadata);
                return None;
            }
            let elapsed = now.saturating_duration_since(animation.started);
            let cursor_pos = sample_cursor(&animation, elapsed);
            let trail_corners = animation.trail.sample(elapsed);
            let to_corners = corners(shape_rect(target, cursor.shape));
            let distance = distance_in_cells(
                centroid(trail_corners),
                centroid(to_corners),
                &request.metrics,
            );
            let active = self.config.trail
                && (animation.trail.active || distance >= TRAIL_MIN_DISTANCE_CELLS);
            let retarget = Animation {
                started: now,
                from_cursor: cursor_pos,
                to: target,
                trail: TrailAnimation::new(trail_corners, to_corners, active),
            };
            self.animation = Some(retarget);
            self.anchor = Some(metadata);
            return Some(self.paint_animation(
                &retarget,
                &cursor,
                Duration::ZERO,
                request.scale_factor,
            ));
        }
        if rect_approx_eq(previous.rect, target) || !self.mode_allows(&request) {
            self.anchor = Some(metadata);
            return None;
        }
        let from_corners = corners(shape_rect(previous.rect, previous.shape));
        let to_corners = corners(shape_rect(target, cursor.shape));
        let distance = distance_in_cells(
            centroid(from_corners),
            centroid(to_corners),
            &request.metrics,
        );
        let active = self.config.trail && distance >= TRAIL_MIN_DISTANCE_CELLS;
        let animation = Animation {
            started: request.now,
            from_cursor: previous.rect,
            to: target,
            trail: TrailAnimation::new(from_corners, to_corners, active),
        };
        self.animation = Some(animation);
        self.anchor = Some(metadata);
        Some(self.paint_animation(&animation, &cursor, Duration::ZERO, request.scale_factor))
    }

    /// Drops the in-flight glide while keeping the last anchor alive for a
    /// brief cursor hide during terminal redraws (for example ConPTY or TUI
    /// DECTCEM sequences).
    fn hide(&mut self, now: Instant) -> Option<SmoothCursorPaint> {
        self.animation = None;
        self.hidden_since.get_or_insert(now);
        None
    }

    /// The previous anchor with this frame's scroll shift applied.
    ///
    /// The grid-relative anchor needs to move with the content when smooth
    /// scroll shifts every row up on the same frame, otherwise the cursor
    /// would glide vertically for movement that did not happen.
    fn adjusted_anchor(&self, request: &SmoothCursorRequest) -> Option<CursorAnchor> {
        let mut anchor = self.anchor?;
        if let Some(shift) = request.scroll_shift {
            anchor.rect.y -= shift as f32 * request.metrics.cell_height;
        }
        Some(anchor)
    }

    /// Whether this frame is a discontinuity that must snap to the target.
    fn must_snap(&self, request: &SmoothCursorRequest, previous: Option<&CursorAnchor>) -> bool {
        if self.config.mode == SmoothCursorMode::Off
            || request.reduce_motion
            || !request.focused
            || !request.visible
            || request.bounds_changed
            || request.composition_active
            || request.preedit_active
        {
            return true;
        }
        let Some(previous) = previous else {
            return true;
        };
        previous.shape == CursorShape::Hidden
            || previous.grid != request.grid
            || previous.metrics != request.metrics
            || previous.style_epoch != request.style_epoch
            || previous.alt_screen != request.alt_screen
            || previous.display_offset != request.display_offset
            || previous.scrollback_generation != request.scrollback_generation
    }

    /// Whether the mode permits animating this move.
    fn mode_allows(&self, request: &SmoothCursorRequest) -> bool {
        match self.config.mode {
            SmoothCursorMode::Off => false,
            SmoothCursorMode::On => true,
            SmoothCursorMode::Explicit => {
                request.is_prediction
                    || self.last_explicit_input.is_some_and(|at| {
                        request.now.saturating_duration_since(at) <= EXPLICIT_INPUT_WINDOW
                    })
            }
        }
    }

    /// How long this animation lasts before settling back to the plain cursor.
    fn duration(&self, animation: &Animation) -> Duration {
        if self.config.trail && animation.trail.active {
            TRAIL_SLOW_DURATION
        } else {
            CURSOR_DURATION
        }
    }

    /// Samples one animation into the paint the frame draws.
    fn paint_animation(
        &self,
        animation: &Animation,
        cursor: &CursorPaint,
        elapsed: Duration,
        scale_factor: f32,
    ) -> SmoothCursorPaint {
        let cursor_pos = sample_cursor(animation, elapsed);
        let rect = snap_rect(cursor_pos, scale_factor);
        let trail = if self.config.trail {
            trail_paint(&animation.trail, rect, cursor, elapsed, scale_factor)
        } else {
            None
        };
        SmoothCursorPaint { rect, trail }
    }
}

/// The rectangle of one cell cursor from its paint and cell metrics.
fn cursor_rect(cursor: &CursorPaint, metrics: &CellGeometry) -> CursorRect {
    CursorRect {
        x: cursor.column as f32 * metrics.cell_width,
        y: cursor.row as f32 * metrics.cell_height,
        width: cursor.width_cells as f32 * metrics.cell_width,
        height: metrics.cell_height,
    }
}

fn lerp_rect(a: CursorRect, b: CursorRect, t: f32) -> CursorRect {
    CursorRect {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        width: a.width + (b.width - a.width) * t,
        height: a.height + (b.height - a.height) * t,
    }
}

fn sample_cursor(animation: &Animation, elapsed: Duration) -> CursorRect {
    let cursor_t = ease_out_cubic(progress(elapsed, CURSOR_DURATION));
    lerp_rect(animation.from_cursor, animation.to, cursor_t)
}

fn rect_approx_eq(a: CursorRect, b: CursorRect) -> bool {
    (a.x - b.x).abs() < 0.01
        && (a.y - b.y).abs() < 0.01
        && (a.width - b.width).abs() < 0.01
        && (a.height - b.height).abs() < 0.01
}

/// One frame's smooth cursor inputs gathered by `prepare`.
pub(super) struct SmoothCursorFrameRequest<'a> {
    pub(super) data: &'a FrameData,
    pub(super) cursor: Option<CursorPaint>,
    pub(super) prediction_cursor: Option<CursorPaint>,
    pub(super) grid: GridSize,
    pub(super) bounds_changed: bool,
    pub(super) scroll_shift: Option<usize>,
    pub(super) focused: bool,
    pub(super) now: Instant,
    pub(super) scale_factor: f32,
}

impl TerminalView {
    /// Replaces the cursor animation mode and trail setting.
    ///
    /// Turning animation off while a glide is active cancels it and asks for a
    /// frame so the crisp cursor appears immediately. Changes that cannot
    /// affect an already-painted cursor leave the redraw counters untouched.
    pub fn set_cursor_animation(&mut self, config: CursorAnimationConfig, cx: &mut Context<Self>) {
        if self.smooth_cursor.config() == config {
            return;
        }
        self.smooth_cursor.set_config(config);
        if config.mode == SmoothCursorMode::Off {
            let was_active = self.smooth_cursor.cancel();
            if was_active && self.visible {
                self.request_redraw(cx);
            }
        }
    }

    /// The current cursor animation configuration.
    pub fn cursor_animation(&self) -> CursorAnimationConfig {
        self.smooth_cursor.config()
    }

    /// Records that the user performed an input that moves the cursor.
    pub(super) fn note_explicit_cursor_input(&mut self, now: Instant) {
        self.smooth_cursor.note_explicit_input(now);
    }

    /// Advances the smooth cursor for one prepared frame.
    pub(super) fn smooth_cursor_frame(
        &mut self,
        request: SmoothCursorFrameRequest<'_>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<SmoothCursorPaint> {
        let (cursor, is_prediction) = match request.prediction_cursor {
            Some(prediction_cursor) => (Some(prediction_cursor), true),
            None => (request.cursor, false),
        };
        let snapshot = &request.data.snapshot;
        let composition_active = self.composition.active();
        let preedit_active = self.preedit.is_some();
        let paint = self.smooth_cursor.update(SmoothCursorRequest {
            cursor,
            is_prediction,
            grid: request.grid,
            metrics: request.data.metrics,
            style_epoch: request.data.style_epoch,
            alt_screen: snapshot
                .modes()
                .contains(tterm_terminal::mode::Modes::ALT_SCREEN),
            display_offset: snapshot.display_offset(),
            scrollback_generation: snapshot.scrollback_generation(),
            bounds_changed: request.bounds_changed,
            scroll_shift: request.scroll_shift,
            focused: request.focused,
            visible: self.visible,
            reduce_motion: cx.reduce_motion(),
            composition_active,
            preedit_active,
            now: request.now,
            scale_factor: request.scale_factor,
        });
        if paint.is_some() {
            window.request_animation_frame();
        }
        paint
    }
}
