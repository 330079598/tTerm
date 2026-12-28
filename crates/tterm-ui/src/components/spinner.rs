//! The loading spinner, matching `src/components/ui/spinner.tsx`.
//!
//! One spinner is a box of `size` points in the text colour. The React client
//! draws seven of its styles in CSS and the eighth with the crab; here every
//! style is a canvas of tessellated paths, so an arc keeps its middle
//! transparent instead of being an opaque wedge. The ninth style, the app
//! logo's crab typing at its terminal, has no React counterpart.
//!
//! The styles are the animations an AI agent at work can show, which is why
//! they are named after that setting rather than after a loading spinner.

use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, Bounds, Div, ElementId, Hsla, IntoElement as _,
    ParentElement as _, Pixels, Point, Size, Styled as _, div, point, px,
};

use super::crab::{self, CrabMotion};
use super::keyframes::{Easing, Keyframe, key, sample, wrap};
use super::logo_crab::{self, LogoCrabMotion};
use super::paint::{self, Shape};
use crate::components::paint::paint_all;

/// The braille frames, in the order the stylesheet steps through them.
const BRAILLE: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
/// The dots run wider than the box they sit in: `width: 1.375em`.
const DOTS_WIDTH: f32 = 1.375;
/// One dot's diameter in `em`.
const DOT: f32 = 0.3125;
/// The distance between two dot centres in `em`: three dots of [`DOT`] spread
/// across the `1.375em` row by `justify-content: space-between`.
const DOT_STEP: f32 = 0.531_25;
/// The comet's tail: how many arcs its fading sweep is cut into.
const COMET_SEGMENTS: usize = 36;

/// The pulse's scale, `spinner-pulse`.
const PULSE_SCALE: &[Keyframe] = &[
    key(0.0, 0.55, Easing::EaseInOut),
    key(0.5, 1.0, Easing::EaseInOut),
    key(1.0, 0.55, Easing::EaseInOut),
];

/// The pulse's opacity, which breathes with its scale.
const PULSE_ALPHA: &[Keyframe] = &[
    key(0.0, 0.45, Easing::EaseInOut),
    key(0.5, 1.0, Easing::EaseInOut),
    key(1.0, 0.45, Easing::EaseInOut),
];

/// One dot's bounce, `spinner-bounce`, in `em` from the row's middle.
const BOUNCE: &[Keyframe] = &[
    key(0.0, 0.125, Easing::EaseInOut),
    key(0.3, -0.25, Easing::EaseInOut),
    key(0.6, 0.125, Easing::EaseInOut),
    key(1.0, 0.125, Easing::EaseInOut),
];

/// One dot's opacity while it bounces.
const BOUNCE_ALPHA: &[Keyframe] = &[
    key(0.0, 0.4, Easing::EaseInOut),
    key(0.3, 1.0, Easing::EaseInOut),
    key(0.6, 0.4, Easing::EaseInOut),
    key(1.0, 0.4, Easing::EaseInOut),
];

/// The animations a tab can show while an AI agent works, from
/// `src/lib/tabAgentIndicator.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkingStyle {
    /// A ring with one lit quarter turning.
    Ring,
    /// A half-lit disc turning.
    Disc,
    /// A fading tail chasing its head around the ring.
    Comet,
    /// A dot circling a faint one.
    Orbit,
    /// A mark breathing in and out.
    Pulse,
    /// Three dots bouncing in turn.
    Dots,
    /// The braille spinner terminal programs draw.
    Braille,
    /// The crab, pinching.
    Crab,
    /// The app logo's crab, typing at the terminal it carries.
    Logo,
}

impl WorkingStyle {
    /// Every style, in the order the settings list them.
    pub const ALL: [Self; 9] = [
        Self::Ring,
        Self::Disc,
        Self::Comet,
        Self::Orbit,
        Self::Pulse,
        Self::Dots,
        Self::Braille,
        Self::Crab,
        Self::Logo,
    ];

    /// The style an id names, or the ring for another id.
    pub fn from_id(id: &str) -> Self {
        match id {
            "disc" => Self::Disc,
            "comet" => Self::Comet,
            "orbit" => Self::Orbit,
            "pulse" => Self::Pulse,
            "dots" => Self::Dots,
            "braille" => Self::Braille,
            "crab" => Self::Crab,
            "logo" => Self::Logo,
            _ => Self::Ring,
        }
    }

    /// The id `tterm-core` stores this style under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ring => "ring",
            Self::Disc => "disc",
            Self::Comet => "comet",
            Self::Orbit => "orbit",
            Self::Pulse => "pulse",
            Self::Dots => "dots",
            Self::Braille => "braille",
            Self::Crab => "crab",
            Self::Logo => "logo",
        }
    }

    /// How long one cycle takes, from `src/components/ui/spinner.css`.
    pub fn seconds(self) -> f32 {
        match self {
            Self::Ring => 0.8,
            Self::Disc => 1.2,
            Self::Comet => 0.9,
            Self::Orbit => 1.1,
            Self::Pulse => 1.4,
            Self::Dots => 1.0,
            Self::Braille => 0.8,
            Self::Crab => 1.2,
            Self::Logo => 1.2,
        }
    }

    /// Whether the style draws one of the crabs instead of a mark in the box.
    pub fn is_crab(self) -> bool {
        matches!(self, Self::Crab | Self::Logo)
    }
}

/// A spinner of `size` points in `color`, drawing `style`.
///
/// `id` gives the element its animation state, so several spinners on screen
/// animate independently. The crabs are drawn half as wide again as the other
/// styles, and the dots a little wider, exactly as the stylesheet sizes them.
/// The pinching crab keeps its own colours; the logo's crab draws in `color`.
pub fn spinner(
    id: impl Into<ElementId>,
    style: WorkingStyle,
    size: f32,
    color: Hsla,
) -> AnyElement {
    let size = size.max(1.0);
    match style {
        WorkingStyle::Crab => crab::crab(id, CrabMotion::Pinch, size),
        WorkingStyle::Logo => logo_crab::logo_crab(id, LogoCrabMotion::Type, size, color),
        WorkingStyle::Braille => braille(id, size, color),
        WorkingStyle::Dots => dots(id, size, color),
        _ => mark(id, style, size, color),
    }
}

/// A spinner that spins its whole mark, as the ring, disc, comet, orbit and
/// pulse do.
fn spinning(seconds: f32) -> Animation {
    Animation::new(Duration::from_secs_f32(seconds)).repeat_synced()
}

/// One of the marks drawn inside a square box.
fn mark(id: impl Into<ElementId>, style: WorkingStyle, size: f32, color: Hsla) -> AnyElement {
    paint::animated_canvas(
        id,
        Size {
            width: px(size),
            height: px(size),
        },
        spinning(style.seconds()),
        move |bounds, progress, window| {
            paint_all(mark_shapes(bounds, style, progress, color), window);
        },
    )
}

/// The shapes of one mark at `progress`, in paint order.
fn mark_shapes(
    bounds: Bounds<Pixels>,
    style: WorkingStyle,
    progress: f32,
    color: Hsla,
) -> Vec<Shape> {
    let centre = paint::centre(bounds);
    let half = f32::from(paint::half_extent(bounds));
    match style {
        WorkingStyle::Ring => ring_shapes(centre, half, progress, color),
        WorkingStyle::Disc => disc_shapes(centre, half, progress, color),
        WorkingStyle::Comet => comet_shapes(centre, half, progress, color),
        WorkingStyle::Orbit => orbit_shapes(centre, half, progress, color),
        WorkingStyle::Pulse => pulse_shapes(centre, half, progress, color),
        _ => Vec::new(),
    }
}

/// The faint full ring and the lit quarter turning over it.
///
/// The stylesheet cancels the ring element's own `0.1875em` border: its
/// `::after` grows back out over that border with `inset: -0.1875em`, so the
/// faint ring lands on the same centreline radius as the lit arc, directly
/// under it, instead of just outside it. The arc starts where CSS lights
/// `border-top-color`, the quarter from `-45` to `+45` degrees around twelve
/// o'clock, so a ring at rest shows its lit top.
fn ring_shapes(centre: Point<Pixels>, half: f32, progress: f32, color: Hsla) -> Vec<Shape> {
    let border = half * 0.375;
    vec![
        paint::ring(
            centre,
            px(half - border / 2.0),
            px(border),
            color.opacity(0.22),
        ),
        paint::arc(
            centre,
            px(half - border / 2.0),
            progress * 360.0 - 45.0,
            90.0,
            px(border),
            color,
        ),
    ]
}

/// The faint disc with a half-lit disc turning over it.
fn disc_shapes(centre: Point<Pixels>, half: f32, progress: f32, color: Hsla) -> Vec<Shape> {
    vec![
        paint::disc(centre, px(half), color.opacity(0.22)),
        paint::pie(centre, px(half), progress * 360.0, -180.0, color),
    ]
}

/// A ring of arcs whose opacity ramps from nothing at the tail to solid at the
/// head, turning as a whole.
fn comet_shapes(centre: Point<Pixels>, half: f32, progress: f32, color: Hsla) -> Vec<Shape> {
    // The mask is transparent inside 0.25em and solid from 0.3125em out to the
    // 0.5em rim, so the comet fills 0.28125em to 0.5em: an arc on the middle of
    // that band, 0.390625em out, and as wide as the band, 0.21875em.
    let radius = px(half * 0.78125);
    let width = px(half * 0.4375);
    let segment = 360.0 / COMET_SEGMENTS as f32;
    (0..COMET_SEGMENTS)
        .map(|index| {
            let alpha = (index as f32 + 0.5) / COMET_SEGMENTS as f32;
            let start = progress * 360.0 + index as f32 * segment;
            paint::arc(centre, radius, start, segment, width, color.opacity(alpha))
        })
        .collect()
}

/// A faint dot in the middle and a satellite dot on the rim, turning together.
fn orbit_shapes(centre: Point<Pixels>, half: f32, progress: f32, color: Hsla) -> Vec<Shape> {
    let satellite = paint::on_circle(centre, px(half * 0.6875), progress * 360.0);
    vec![
        paint::disc(centre, px(half * 0.25), color.opacity(0.22)),
        paint::disc(satellite, px(half * 0.3125), color),
    ]
}

/// The mark breathing in and out.
fn pulse_shapes(centre: Point<Pixels>, half: f32, progress: f32, color: Hsla) -> Vec<Shape> {
    let scale = sample(PULSE_SCALE, progress);
    let alpha = sample(PULSE_ALPHA, progress);
    vec![paint::disc(centre, px(half * scale), color.opacity(alpha))]
}

/// Three dots bouncing in turn, each a little behind the one before it.
fn dots(id: impl Into<ElementId>, size: f32, color: Hsla) -> AnyElement {
    paint::animated_canvas(
        id,
        Size {
            width: px(size * DOTS_WIDTH),
            height: px(size),
        },
        spinning(WorkingStyle::Dots.seconds()),
        move |bounds, progress, window| {
            paint_all(dot_shapes(bounds, progress, color), window);
        },
    )
}

/// The three dots at `progress`.
fn dot_shapes(bounds: Bounds<Pixels>, progress: f32, color: Hsla) -> Vec<Shape> {
    let centre = paint::centre(bounds);
    let half = f32::from(paint::half_extent(bounds));
    // The box is `1.375em` wide and `1em` tall, so half its height is half an
    // em and every stylesheet measurement scales from there.
    let em = half * 2.0;
    let radius = px(em * DOT / 2.0);
    (0..3)
        .map(|index| {
            // `animation-delay: 0.15s` per dot, out of a one-second cycle.
            let phase = wrap(progress - 0.15 * index as f32);
            let x = f32::from(bounds.origin.x) + em * (DOT / 2.0 + DOT_STEP * index as f32);
            let y = f32::from(centre.y) + em * sample(BOUNCE, phase);
            let alpha = sample(BOUNCE_ALPHA, phase);
            paint::disc(point(px(x), px(y)), radius, color.opacity(alpha))
        })
        .collect()
}

/// The braille spinner: the stylesheet stacks ten frames in a column and steps
/// up one line at a time, which here is one glyph per step.
fn braille(id: impl Into<ElementId>, size: f32, color: Hsla) -> AnyElement {
    div()
        .with_animation(
            id,
            Animation::new(Duration::from_secs_f32(WorkingStyle::Braille.seconds()))
                .repeat_synced(),
            move |_previous, progress| braille_frame(size, color, progress),
        )
        .into_any_element()
}

/// One frame of the braille spinner, built whole so the previous frame's glyph
/// is replaced rather than added to.
fn braille_frame(size: f32, color: Hsla, progress: f32) -> Div {
    let index = (wrap(progress) * BRAILLE.len() as f32) as usize;
    let glyph = BRAILLE[index.min(BRAILLE.len() - 1)];
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size))
        .h(px(size))
        // `font-size: 1.25em` on a `line-height: 0.8` box.
        .text_size(px(size * 1.25))
        .line_height(px(size * 1.25 * 0.8))
        .text_color(color)
        .child(glyph.to_string())
}

#[cfg(test)]
mod tests;
