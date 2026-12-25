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

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{Bounds, ContentMask, Context, PathBuilder, Pixels, Window, point, px, size};
use tterm_terminal::grid::GridSize;
use tterm_terminal::palette::Rgba;
use tterm_terminal::snapshot::CursorShape;

use super::TerminalView;
use super::font::CellGeometry;
use super::frame::FrameData;
use super::paint::{CursorPaint, PaintContext};
use super::row::{PlacedGlyph, RowLayout};
use super::style::{block_cursor_accent, hsla};

/// How long one smooth cursor glide takes.
pub(super) const CURSOR_DURATION: Duration = Duration::from_millis(80);
/// How long the optional cursor trail takes to catch up with the cursor.
pub(super) const TRAIL_DURATION: Duration = Duration::from_millis(125);
/// How long after explicit user input `Explicit` mode keeps animating.
pub(super) const EXPLICIT_INPUT_WINDOW: Duration = Duration::from_millis(200);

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
    from_trail: CursorRect,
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
    last_explicit_input: Option<Instant>,
}

impl SmoothCursor {
    /// Creates the state around a starting configuration.
    pub(super) fn new(config: CursorAnimationConfig) -> Self {
        Self {
            config,
            animation: None,
            anchor: None,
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
        was_active
    }

    /// Records a user-initiated input that starts the explicit-mode grace window.
    pub(super) fn note_explicit_input(&mut self, now: Instant) {
        self.last_explicit_input = Some(now);
    }

    /// Advances the animation and returns the paint for this frame.
    pub(super) fn update(&mut self, request: SmoothCursorRequest) -> Option<SmoothCursorPaint> {
        let Some(cursor) = request.cursor else {
            self.animation = None;
            self.anchor = None;
            return None;
        };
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
                animation.from_trail.y -= dy;
                self.animation = Some(animation);
            }
            let now = request.now;
            // Let an already-approved glide finish even if the explicit-input
            // grace window elapses before the cursor settles.
            if rect_approx_eq(animation.to, target) {
                let elapsed = now.saturating_duration_since(animation.started);
                if elapsed >= self.duration() {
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
            let (cursor_pos, trail_pos) = sample_animation(&animation, elapsed);
            let retarget = Animation {
                started: now,
                from_cursor: cursor_pos,
                to: target,
                from_trail: trail_pos,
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
        let animation = Animation {
            started: request.now,
            from_cursor: previous.rect,
            to: target,
            from_trail: previous.rect,
        };
        self.animation = Some(animation);
        self.anchor = Some(metadata);
        Some(self.paint_animation(&animation, &cursor, Duration::ZERO, request.scale_factor))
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
    fn duration(&self) -> Duration {
        if self.config.trail {
            TRAIL_DURATION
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
        let (cursor_pos, trail_pos) = sample_animation(animation, elapsed);
        let rect = snap_rect(cursor_pos, scale_factor);
        let trail = if self.config.trail {
            trail_paint(trail_pos, rect, cursor, elapsed, scale_factor)
        } else {
            None
        };
        SmoothCursorPaint { rect, trail }
    }
}

/// Builds the optional trail polygon and its fading opacity.
fn trail_paint(
    trail_pos: CursorRect,
    rect: CursorRect,
    cursor: &CursorPaint,
    elapsed: Duration,
    scale_factor: f32,
) -> Option<CursorTrailPaint> {
    let trail_progress = progress(elapsed, TRAIL_DURATION);
    if trail_progress >= 1.0 {
        return None;
    }
    let trail_rect = snap_rect(trail_pos, scale_factor);
    let trail_shape = shape_rect(trail_rect, cursor.shape);
    let current_shape = shape_rect(rect, cursor.shape);
    if geometry_distance(trail_shape, current_shape) <= 1.0 {
        return None;
    }
    let base = if cursor.focused { 0.28 } else { 0.14 };
    let opacity = (base * (1.0 - ease_out_cubic(trail_progress))).clamp(0.0, 1.0);
    if opacity < 0.01 {
        return None;
    }
    let polygon = convex_hull_for(trail_shape, current_shape);
    if polygon.len() < 3 {
        return None;
    }
    Some(CursorTrailPaint { polygon, opacity })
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

/// The visual geometry of a cursor shape inside `rect`.
pub(super) fn shape_rect(rect: CursorRect, shape: CursorShape) -> CursorRect {
    match shape {
        CursorShape::Beam => CursorRect { width: 2.0, ..rect },
        CursorShape::Underline => CursorRect {
            y: rect.y + rect.height - 2.0,
            height: 2.0,
            ..rect
        },
        CursorShape::Block | CursorShape::HollowBlock | CursorShape::Hidden => rect,
    }
}

/// Cubic ease-out, so motion starts quickly and settles gently.
pub(super) fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

fn progress(elapsed: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

fn lerp_rect(a: CursorRect, b: CursorRect, t: f32) -> CursorRect {
    CursorRect {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
        width: a.width + (b.width - a.width) * t,
        height: a.height + (b.height - a.height) * t,
    }
}

fn sample_animation(animation: &Animation, elapsed: Duration) -> (CursorRect, CursorRect) {
    let cursor_t = ease_out_cubic(progress(elapsed, CURSOR_DURATION));
    let trail_t = ease_out_cubic(progress(elapsed, TRAIL_DURATION));
    (
        lerp_rect(animation.from_cursor, animation.to, cursor_t),
        lerp_rect(animation.from_trail, animation.to, trail_t),
    )
}

fn rect_approx_eq(a: CursorRect, b: CursorRect) -> bool {
    (a.x - b.x).abs() < 0.01
        && (a.y - b.y).abs() < 0.01
        && (a.width - b.width).abs() < 0.01
        && (a.height - b.height).abs() < 0.01
}

fn snap_rect(rect: CursorRect, scale_factor: f32) -> CursorRect {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let snap = |value: f32| (value * scale).round() / scale;
    CursorRect {
        x: snap(rect.x),
        y: snap(rect.y),
        width: snap(rect.width),
        height: snap(rect.height),
    }
}

/// The farthest matching corner or center distance between two rectangles.
fn geometry_distance(a: CursorRect, b: CursorRect) -> f32 {
    let distance =
        |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
    let center = |r: CursorRect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut max = distance(center(a), center(b));
    let corners_a = corners(a);
    let corners_b = corners(b);
    for index in 0..4 {
        max = max.max(distance(corners_a[index], corners_b[index]));
    }
    max
}

fn corners(rect: CursorRect) -> [(f32, f32); 4] {
    let right = rect.x + rect.width;
    let bottom = rect.y + rect.height;
    [
        (rect.x, rect.y),
        (right, rect.y),
        (right, bottom),
        (rect.x, bottom),
    ]
}

fn convex_hull_for(trail: CursorRect, current: CursorRect) -> Vec<(f32, f32)> {
    let mut points = Vec::with_capacity(8);
    points.extend(corners(trail));
    points.extend(corners(current));
    convex_hull(points)
}

/// A 2D monotone chain convex hull, returning counter-clockwise vertices.
pub(super) fn convex_hull(mut points: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    if points.len() < 3 {
        return points;
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    points.dedup_by(|a, b| (a.0 - b.0).abs() <= f32::EPSILON && (a.1 - b.1).abs() <= f32::EPSILON);
    if points.len() < 3 {
        return points;
    }
    let cross = |o: (f32, f32), p: (f32, f32), q: (f32, f32)| {
        (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0)
    };
    let mut lower: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for point in points.iter().copied() {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], point) <= 0.0
        {
            lower.pop();
        }
        lower.push(point);
    }
    let mut upper: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for point in points.iter().rev().copied() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], point) <= 0.0
        {
            upper.pop();
        }
        upper.push(point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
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

impl PaintContext<'_> {
    /// Paints the trailing polygon of a moving cursor.
    pub(super) fn paint_cursor_trail(&mut self, smooth: &SmoothCursorPaint) {
        let Some(trail) = &smooth.trail else {
            return;
        };
        if trail.polygon.len() < 3 || trail.opacity < 0.01 {
            return;
        }
        let mut builder = PathBuilder::fill();
        let first = trail.polygon[0];
        builder.move_to(point(
            self.origin.x + px(first.0),
            self.origin.y + px(first.1),
        ));
        for &(x, y) in &trail.polygon[1..] {
            builder.line_to(point(self.origin.x + px(x), self.origin.y + px(y)));
        }
        builder.close();
        if let Ok(path) = builder.build() {
            let color = hsla(self.palette.cursor).opacity(trail.opacity);
            self.window.paint_path(path, color);
        }
    }

    /// The screen bounds of a grid-relative cursor rectangle.
    fn smooth_cursor_bounds(&self, rect: CursorRect) -> Bounds<Pixels> {
        Bounds {
            origin: point(self.origin.x + px(rect.x), self.origin.y + px(rect.y)),
            size: size(px(rect.width), px(rect.height)),
        }
    }

    /// Paints the animated cursor, its trail and the masked block glyphs.
    pub(super) fn paint_smooth_cursor(
        &mut self,
        cursor: &CursorPaint,
        smooth: &SmoothCursorPaint,
        rows: &[Arc<RowLayout>],
    ) {
        if !self.show_cursor {
            return;
        }
        self.paint_cursor_trail(smooth);
        let bounds = self.smooth_cursor_bounds(smooth.rect);
        self.paint_cursor_shape(bounds, cursor);
        if cursor.is_filled_block() {
            let color = block_cursor_accent(self.palette);
            self.paint_masked_block_glyphs(bounds, smooth.rect, rows, color);
        }
    }

    /// Re-paints the cell glyphs clipped to a moving filled block cursor.
    pub(super) fn paint_masked_block_glyphs(
        &mut self,
        bounds: Bounds<Pixels>,
        rect: CursorRect,
        rows: &[Arc<RowLayout>],
        color: Rgba,
    ) {
        let origin = self.origin;
        let metrics = self.metrics;
        let palette = self.palette;
        let display_offset = self.display_offset;
        let window = &mut *self.window;
        window.with_content_mask(Some(ContentMask { bounds }), |masked_window| {
            let mut inner = PaintContext {
                window: masked_window,
                origin,
                metrics,
                palette,
                selection: None,
                display_offset,
                show_cursor: false,
                cursor: None,
                search: None,
                highlights: None,
                hovered_link: None,
                smooth_cursor: None,
            };
            inner.paint_block_glyph_region(rect, rows, color);
        });
    }

    fn paint_block_glyph_region(&mut self, rect: CursorRect, rows: &[Arc<RowLayout>], color: Rgba) {
        let cell_width = self.metrics.cell_width;
        let cell_height = self.metrics.cell_height;
        if cell_width <= 0.0 || cell_height <= 0.0 {
            return;
        }
        let start_row = (rect.y / cell_height).floor().max(0.0) as usize;
        let end_row = ((rect.y + rect.height) / cell_height).ceil().max(0.0) as usize;
        // Include one preceding column so a wide glyph whose trailing cell
        // overlaps the block still gets inverted inside the content mask.
        let start_column = ((rect.x / cell_width).floor().max(0.0) as usize).saturating_sub(1);
        let end_column = ((rect.x + rect.width) / cell_width).ceil().max(0.0) as usize;
        for row_index in start_row..end_row {
            let Some(row) = rows.get(row_index) else {
                continue;
            };
            let row_origin = self.row_origin(row_index);
            for glyph in &row.glyphs {
                if glyph.column >= start_column && glyph.column < end_column {
                    self.paint_glyph(row_origin, glyph, color);
                }
            }
            for builtin in &row.builtins {
                if builtin.column >= start_column && builtin.column < end_column {
                    self.paint_builtin(row_origin, builtin.column, &builtin.glyph, color);
                }
            }
        }
    }

    /// Paints an animated prediction cursor and its trail over the prediction.
    pub(super) fn paint_smooth_prediction_cursor(
        &mut self,
        cursor: &CursorPaint,
        smooth: &SmoothCursorPaint,
        glyphs: &[PlacedGlyph],
    ) {
        if !self.show_cursor {
            return;
        }
        self.paint_cursor_trail(smooth);
        let bounds = self.smooth_cursor_bounds(smooth.rect);
        self.paint_cursor_shape(bounds, cursor);
        if !cursor.is_filled_block() || glyphs.is_empty() {
            return;
        }
        let glyph_origin = bounds.origin;
        let origin = self.origin;
        let metrics = self.metrics;
        let palette = self.palette;
        let display_offset = self.display_offset;
        let window = &mut *self.window;
        window.with_content_mask(Some(ContentMask { bounds }), |masked_window| {
            let mut inner = PaintContext {
                window: masked_window,
                origin,
                metrics,
                palette,
                selection: None,
                display_offset,
                show_cursor: false,
                cursor: None,
                search: None,
                highlights: None,
                hovered_link: None,
                smooth_cursor: None,
            };
            for glyph in glyphs {
                inner.paint_glyph(glyph_origin, glyph, glyph.color);
            }
        });
    }
}
