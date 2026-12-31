//! tTerm's logo crab, drawn from `scripts/app-icon/art.mjs`.
//!
//! The logo is a solid crab whose body is a terminal window with its `>_`
//! prompt cut out. Here it is drawn in the badge's colour rather than black,
//! with the prompt and pupils left transparent, so it sits on any tab. It types
//! while an agent works, tapping with one claw and then the other, and waves
//! while an agent waits on the user. Like the logo's small icon sizes, it has
//! no legs, and below [`PUPILS_FROM`] no pupils, which would only blur.
//!
//! A motion is a set of keyframes over that drawing, sampled in [`motion`] and
//! drawn in [`figure`].

mod figure;
mod motion;

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, ElementId, Hsla, IntoElement, Styled as _, canvas, px,
};

use self::motion::{Phases, Slot};
use crate::components::paint::paint_all;

/// From this height up the eyes have pupils; below it they are solid. The
/// 18 pt crab on a tab sits above it, so it looks at the user like the tray
/// crab does.
pub const PUPILS_FROM: f32 = 16.0;

/// What the logo crab does: type while something works, wave while the user
/// is asked for something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoCrabMotion {
    /// An endless typing loop, for a spinner.
    Type,
    /// Three waves and then rest, for a waiting agent that may sit for hours.
    Wave,
}

/// The logo crab's width over its height.
pub const LOGO_CRAB_RATIO: f32 = figure::RATIO;

/// The drawing box and arm proportions for a particular icon shape.
#[derive(Clone, Copy)]
pub struct LogoCrabLayout {
    width: f32,
    height: f32,
    top: f32,
    shoulder: (f32, f32),
    arm_half: f32,
    claw: (f32, f32),
    claw_radius: f32,
}

/// One frame of the logo crab, for drawing it outside GPUI, such as in a tray
/// icon that has to be rasterised by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct LogoCrabStill {
    /// The width over the height of the fixed box shared by all frames.
    pub ratio: f32,
    /// Every part in paint order, each a list of contours filled even-odd,
    /// so a contour inside another is a hole. Points are in units of the
    /// crab's height: x runs from 0 to [`Self::ratio`] and y from 0 at the
    /// top to 1 at the bottom.
    pub parts: Vec<Vec<Vec<[f32; 2]>>>,
}

/// The width the logo crab takes at `height` points; it is wider than it is
/// tall.
pub fn logo_crab_width(height: f32) -> f32 {
    (height.max(1.0) * LOGO_CRAB_RATIO).round()
}

/// How many seconds `motion` plays before it settles into the rest pose, or
/// `None` when it loops for as long as it is shown.
pub fn logo_crab_duration(motion: LogoCrabMotion) -> Option<f32> {
    motion::duration(motion)
}

impl LogoCrabLayout {
    /// The logo crab `seconds` into `motion`, with pupils when `pupils`.
    pub fn still(self, motion: LogoCrabMotion, seconds: f32, pupils: bool) -> LogoCrabStill {
        let pose = motion::pose(motion, motion::phases_at(motion, seconds));
        let parts = figure::parts(&pose, pupils, self)
            .into_iter()
            .map(|part| {
                part.into_iter()
                    .map(|contour| contour.into_iter().map(|at| self.normalized(at)).collect())
                    .collect()
            })
            .collect();
        LogoCrabStill {
            ratio: self.width / self.height,
            parts,
        }
    }

    /// The logo crab standing still with its cursor lit, as the logo draws it.
    pub fn rest(self, pupils: bool) -> LogoCrabStill {
        // A finished wave settles exactly on the logo's pose.
        let motion = LogoCrabMotion::Wave;
        let settled = motion::duration(motion).unwrap_or_default();
        self.still(motion, settled, pupils)
    }
}

/// The logo crab at `height` points, typing or waving, in `color`.
///
/// `id` gives the element its animation state, so two crabs on screen animate
/// independently; its two clocks derive their own ids from it.
pub fn logo_crab(
    id: impl Into<ElementId>,
    motion: LogoCrabMotion,
    height: f32,
    color: Hsla,
) -> AnyElement {
    let height = height.max(1.0);
    let pupils = height >= PUPILS_FROM;
    let phases = Rc::new(Cell::new(Phases::rest()));
    let id: ElementId = id.into();

    let painted = phases.clone();
    let drawing = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let pose = motion::pose(motion, painted.get());
            paint_all(figure::shapes(bounds, &pose, pupils, color), window);
        },
    )
    .flex_none()
    .w(px(logo_crab_width(height)))
    .h(px(height));

    let mut element: AnyElement = drawing.into_any_element();
    for (slot, clock) in Slot::ALL.into_iter().zip(motion::clocks(motion)) {
        let animation = Animation::new(Duration::from_secs_f32(clock.seconds));
        let animation = if clock.repeats {
            animation.repeat_synced()
        } else {
            animation
        };
        let cell = phases.clone();
        element = element
            .with_animation(
                ElementId::from((id.clone(), slot.name())),
                animation,
                move |element, progress| {
                    let mut current = cell.get();
                    current.set(slot, progress);
                    cell.set(current);
                    element
                },
            )
            .into_any_element();
    }
    element
}
