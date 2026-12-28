//! The mark a tab shows for an AI agent, matching `src/components/TabAttentionDot.tsx`
//! and the badge rules in `src/components/TabBar/TabItem.css`.
//!
//! While the agent works the mark is the spinner style the appearance settings
//! pick, drawn at 8 points, or at 18 for the crabs that are drawn half as wide
//! again. While it waits on the user the mark says so: pause bars or a hollow
//! ring that ripple a few times, still pause bars, a crab knocking, or the app
//! logo's crab waving. The ripple, the knock and the wave play three times and
//! stop asking for frames, because a waiting agent may sit for hours.

use std::time::Duration;

use gpui_kit::{
    Animation, AnyElement, Bounds, ElementId, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Point, Role, SharedString, Size, StatefulInteractiveElement as _,
    Styled as _, div, point, px,
};

use super::crab::{self, CrabMotion};
use super::keyframes::{Easing, repeat};
use super::logo_crab::{self, LogoCrabMotion};
use super::paint::{self, Shape};
use super::spinner::{self, WorkingStyle};
use super::tab_icons::parse_hex_color;
use crate::components::paint::paint_all;

/// The mark's edge while the agent works or waits: the stylesheet's 8 px dot.
const MARK: f32 = 8.0;
/// The crab's height on a tab, the smallest at which its eyes and claws still
/// read at 100 % scaling.
const CRAB_HEIGHT: f32 = 18.0;
/// One ripple, and how many times it plays before the badge holds still.
const RIPPLE_SECONDS: f32 = 1.4;
const RIPPLE_ROUNDS: f32 = 3.0;
/// The ripple's circle grows to 2.8 times its box and fades from 0.7.
const RIPPLE_GROWTH: f32 = 2.8;
const RIPPLE_ALPHA: f32 = 0.7;
/// The pause bars: two 2.5 px bars across the 8 px mark, 3 px apart.
const BAR: f32 = 2.5;
const BAR_GAP: f32 = 3.0;
/// The hollow ring's border, drawn inside the 8 px mark.
const RING_BORDER: f32 = 2.0;

/// The marks a tab can show while its agent waits on the user, from
/// `src/lib/tabAgentIndicator.ts`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitingStyle {
    /// Pause bars that ripple three times.
    Bars,
    /// A hollow ring that ripples three times.
    Ring,
    /// Pause bars that hold still.
    Still,
    /// A crab that knocks three times and then rests.
    Crab,
    /// The app logo's crab, which waves three times and then rests.
    Logo,
}

impl WaitingStyle {
    /// Every style, in the order the settings list them.
    pub const ALL: [Self; 5] = [Self::Bars, Self::Ring, Self::Still, Self::Crab, Self::Logo];

    /// The style an id names, or the bars for another id.
    pub fn from_id(id: &str) -> Self {
        match id {
            "ring" => Self::Ring,
            "still" => Self::Still,
            "crab" => Self::Crab,
            "logo" => Self::Logo,
            _ => Self::Bars,
        }
    }

    /// The id `tterm-core` stores this style under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bars => "bars",
            Self::Ring => "ring",
            Self::Still => "still",
            Self::Crab => "crab",
            Self::Logo => "logo",
        }
    }

    /// The radius of the circle the ripple starts from, which is the same for
    /// both styles that ripple.
    ///
    /// The ripple is an absolutely positioned pseudo-element, so its `inset`
    /// counts from the mark's padding box: `inset: -1px` on the 8 px bars grow
    /// them to 10 px, and the ring's 2 px border shrinks its padding box to
    /// 4 px, where `inset: -3px` (-2 px for the border and -1 px more) also
    /// draws 10 px. Both therefore start at a 5 px radius.
    fn ripple_radius(self) -> f32 {
        MARK / 2.0 + 1.0
    }

    /// Whether the style ripples, which only the bars and the ring do.
    fn ripples(self) -> bool {
        matches!(self, Self::Bars | Self::Ring)
    }
}

/// What an AI agent in a tab is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentActivity {
    /// Working: the tab shows the working spinner.
    Processing,
    /// Waiting on the user: the tab shows the waiting mark.
    Waiting,
}

impl AgentActivity {
    /// The activity an id names, or processing for another id.
    pub fn from_id(id: &str) -> Self {
        match id {
            "waiting" => Self::Waiting,
            _ => Self::Processing,
        }
    }

    /// The id `tterm-core` stores this activity under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Processing => "processing",
            Self::Waiting => "waiting",
        }
    }
}

/// Everything a [`tab_agent_badge`] needs.
pub struct TabAgentBadgeProps<'a> {
    /// The element identity, which every part of the badge derives from; two
    /// badges on screen therefore need different ids to animate separately.
    pub id: ElementId,
    pub activity: AgentActivity,
    /// The animation to show while processing.
    pub working_style: WorkingStyle,
    /// The mark to show while waiting.
    pub waiting_style: WaitingStyle,
    /// A `#rrggbb` colour, or `""` for the theme's primary or warning colour.
    pub color: &'a str,
    /// The theme's primary colour, which a working badge falls back to.
    pub primary_color: Hsla,
    /// The theme's warning colour, which a waiting badge falls back to.
    pub warning_color: Hsla,
    /// The accessible name: what the agent is doing, and which agent it is.
    pub label: SharedString,
    /// A counter the caller bumps to replay the waiting animation, as the
    /// settings page does when the chosen colour changes.
    pub replay_nonce: u64,
}

/// The badge for an AI agent at work or waiting.
pub fn tab_agent_badge(props: TabAgentBadgeProps<'_>) -> AnyElement {
    let id = base_id(&props);
    let tint = tint(
        props.activity,
        props.color,
        props.primary_color,
        props.warning_color,
    );
    let content = match props.activity {
        AgentActivity::Processing => {
            let size = if props.working_style.is_crab() {
                CRAB_HEIGHT
            } else {
                MARK
            };
            spinner::spinner(id.clone(), props.working_style, size, tint)
        }
        AgentActivity::Waiting => waiting(&props, id, tint),
    };
    div()
        .id(props.id.clone())
        .flex_none()
        .role(Role::Image)
        .aria_label(props.label.clone())
        .child(content)
        .into_any_element()
}

/// The colour the badge draws in: the caller's `#rrggbb` when it parses, and
/// otherwise the theme's primary colour while working or its warning colour
/// while waiting.
fn tint(activity: AgentActivity, color: &str, primary_color: Hsla, warning_color: Hsla) -> Hsla {
    parse_hex_color(color).unwrap_or(match activity {
        AgentActivity::Processing => primary_color,
        AgentActivity::Waiting => warning_color,
    })
}

/// The ids of one badge, told apart only by its replay counter.
///
/// The animation state lives under these ids, so bumping the counter starts
/// the waiting animation over rather than leaving it where it stopped.
fn base_id(props: &TabAgentBadgeProps<'_>) -> ElementId {
    ElementId::from((props.id.clone(), format!("replay-{}", props.replay_nonce)))
}

/// The waiting mark, which is a static shape, a ripple or the crab.
fn waiting(props: &TabAgentBadgeProps<'_>, id: ElementId, tint: Hsla) -> AnyElement {
    match props.waiting_style {
        WaitingStyle::Crab => crab::crab(id, CrabMotion::Knock, CRAB_HEIGHT),
        WaitingStyle::Logo => logo_crab::logo_crab(id, LogoCrabMotion::Wave, CRAB_HEIGHT, tint),
        // A still mark never asks for a frame, so it has no animation at all.
        WaitingStyle::Still => paint::still_canvas(square(), move |bounds, window| {
            paint_all(
                waiting_shapes(bounds, WaitingStyle::Still, None, tint),
                window,
            );
        }),
        style => paint::animated_canvas(
            id,
            square(),
            // Three ripples and then nothing: the badge settles instead of
            // repainting a waiting tab for hours.
            Animation::new(Duration::from_secs_f32(RIPPLE_SECONDS * RIPPLE_ROUNDS)),
            move |bounds, progress, window| {
                paint_all(waiting_shapes(bounds, style, Some(progress), tint), window);
            },
        ),
    }
}

/// The 8 by 8 box of a waiting mark.
fn square() -> Size<Pixels> {
    Size {
        width: px(MARK),
        height: px(MARK),
    }
}

/// The mark and, on a frame where one is playing, the ripple it sends out.
///
/// `progress` is `None` for the style that never animates and `Some` while a
/// ripple plays; a finished one-shot reports `1.0`, which is the still frame.
fn waiting_shapes(
    bounds: Bounds<Pixels>,
    style: WaitingStyle,
    progress: Option<f32>,
    tint: Hsla,
) -> Vec<Shape> {
    let centre = paint::centre(bounds);
    let mut shapes = match style {
        WaitingStyle::Ring => vec![paint::ring(centre, px(3.0), px(RING_BORDER), tint)],
        _ => pause_bars(bounds, tint),
    };
    let Some(progress) = progress else {
        return shapes;
    };
    if progress < 1.0 && style.ripples() {
        shapes.push(ripple(centre, style, repeat(progress, RIPPLE_ROUNDS), tint));
    }
    shapes
}

/// The two pause bars of an 8 px mark.
fn pause_bars(bounds: Bounds<Pixels>, tint: Hsla) -> Vec<Shape> {
    let (x, y) = (bounds.origin.x, bounds.origin.y);
    let bar = Size {
        width: px(BAR),
        height: px(MARK),
    };
    vec![
        paint::rect(point(x, y), bar, tint),
        paint::rect(point(px(f32::from(x) + BAR + BAR_GAP), y), bar, tint),
    ]
}

/// One frame of the ripple: a circle growing from the mark's own size while it
/// fades out, `cubic-bezier(0, 0, 0.2, 1)` as the stylesheet asks.
fn ripple(centre: Point<Pixels>, style: WaitingStyle, phase: f32, tint: Hsla) -> Shape {
    let eased = Easing::Decelerate.apply(phase);
    let radius = px(style.ripple_radius() * (1.0 + (RIPPLE_GROWTH - 1.0) * eased));
    paint::disc(centre, radius, tint.opacity(RIPPLE_ALPHA * (1.0 - eased)))
}

#[cfg(test)]
mod tests;
