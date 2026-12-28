//! tTerm's crab, matching `src/components/Crab/index.tsx`.
//!
//! The crab pinches its claws while something loads and knocks for an answer
//! while an agent waits on the user. It is decorative: the text beside it says
//! what is loading or what is asked.
//!
//! Two drawings are stacked at one size, as the React client stacks the images
//! from `src/assets/crab`: the full one from 32 px up and a small one below
//! that, where the full drawing's lines and jaws would blur. A motion is a set
//! of keyframes over that drawing, drawn through [`geometry`] and [`figure`];
//! the CSS each one comes from is named beside it in [`motion`].

mod figure;
pub(crate) mod geometry;
mod motion;

#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, ElementId, IntoElement, Styled as _, canvas, px,
};

use self::geometry::{CrabGeometry, CrabSize};
use self::motion::Phases;
use crate::components::paint::paint_all;

/// Below this height the full drawing's lines and jaws blur, so the small one
/// is drawn.
pub const SMALL_BELOW: f32 = 32.0;

/// What the crab does: pinch while something loads, knock while the user is
/// asked for something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrabMotion {
    /// An endless pinch, for a spinner.
    Pinch,
    /// Three knocks and then rest, for a waiting agent that may sit for hours.
    Knock,
}

impl CrabMotion {
    /// The motion an id names, or a pinch for another id.
    pub fn from_id(id: &str) -> Self {
        match id {
            "knock" => Self::Knock,
            _ => Self::Pinch,
        }
    }

    /// The id `tterm-core` stores this motion under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pinch => "pinch",
            Self::Knock => "knock",
        }
    }
}

/// The width the crab takes at `height` points; it is wider than it is tall.
pub fn crab_width(height: f32) -> f32 {
    let height = height.max(1.0);
    CrabSize::for_height(height).width(height)
}

/// tTerm's crab at `height` points, pinching or knocking.
///
/// `id` gives the element its animation state, so two crabs on screen animate
/// independently; the three parts of one crab derive their own ids from it.
pub fn crab(id: impl Into<ElementId>, motion: CrabMotion, height: f32) -> AnyElement {
    let height = height.max(1.0);
    let size = CrabSize::for_height(height);
    let phases = Rc::new(Cell::new(Phases::rest()));
    let id: ElementId = id.into();

    let painted = phases.clone();
    let figure = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let geometry = CrabGeometry::new(size, bounds);
            paint_all(figure::shapes(&geometry, motion, painted.get()), window);
        },
    )
    .flex_none()
    .w(px(size.width(height)))
    .h(px(height));

    let mut element: AnyElement = figure.into_any_element();
    for (slot, clock) in motion::Slot::ALL
        .into_iter()
        .zip(motion::clocks(motion, size))
    {
        let Some(clock) = clock else {
            continue;
        };
        let animation = Animation::new(Duration::from_secs_f32(clock.seconds));
        let animation = if clock.repeats {
            // Phase-locked to the shared clock, so every pinch on screen closes
            // its claws in step instead of each starting when it appeared.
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
