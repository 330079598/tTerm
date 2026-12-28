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

/// From this height up the eyes have pupils; below it they are solid.
pub const PUPILS_FROM: f32 = 24.0;

/// What the logo crab does: type while something works, wave while the user
/// is asked for something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoCrabMotion {
    /// An endless typing loop, for a spinner.
    Type,
    /// Three waves and then rest, for a waiting agent that may sit for hours.
    Wave,
}

/// The width the logo crab takes at `height` points; it is wider than it is
/// tall.
pub fn logo_crab_width(height: f32) -> f32 {
    (height.max(1.0) * figure::RATIO).round()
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
