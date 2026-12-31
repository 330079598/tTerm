//! One-shot hover feedback for buttons and rows with an icon.

use std::cell::{Cell, OnceCell};
use std::collections::HashMap;
use std::f32::consts::PI;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::animation::cubic_bezier;
use gpui_kit::{
    App, BorrowAppContext as _, EntityId, Global, Hsla, IntoElement, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, Svg, Transformation, Window, WindowId, point, px, radians,
    size,
};

use super::icons::{self, icon};

/// A small paint-only movement. Distances are logical pixels and angles are degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IconMotion {
    /// Turn through a symmetry of the icon, such as one tooth of a gear.
    Turn(f32),
    /// Tilt and return to the original orientation.
    Tilt(f32),
    /// Move in the direction of an arrow and return.
    Shift(f32, f32),
    /// Enlarge briefly about the centre.
    Pulse,
    /// Expand a plus sign without turning it into a cross.
    GentlePulse,
    /// Swing once and make a small, damped return.
    Ring,
    /// Close and reopen an eye.
    Blink,
}

impl IconMotion {
    fn for_glyph(data: &[u8]) -> Self {
        use icons::*;
        match data {
            PLUS => Self::GentlePulse,
            BELL | BELL_RING => Self::Ring,
            PALETTE => Self::Tilt(-14.0),
            SPLIT_RIGHT | HIGHLIGHTER => Self::Shift(1.25, 0.0),
            SPLIT_DOWN => Self::Shift(0.0, 1.25),
            PLUG => Self::Shift(0.0, -1.25),
            COPY => Self::Shift(1.0, 1.0),
            PENCIL | FILE_PEN => Self::Shift(1.0, -1.0),
            SETTINGS => Self::Turn(60.0),
            REFRESH_CW => Self::Turn(360.0),
            ROTATE_CCW | REFRESH_CCW => Self::Turn(-360.0),
            EYE | EYE_OFF => Self::Blink,
            KEYBOARD => Self::Shift(0.0, 1.0),
            ARROW_LEFT | CHEVRON_LEFT => Self::Shift(-2.0, 0.0),
            ARROW_RIGHT | CHEVRON_RIGHT => Self::Shift(2.0, 0.0),
            ARROW_DOWN | CHEVRON_DOWN | ARROW_DOWN_TO_LINE | DOWNLOAD | FILE_DOWN
            | HARD_DRIVE_DOWNLOAD => Self::Shift(0.0, 2.0),
            ARROW_UP
            | CHEVRON_UP
            | ARROW_UP_FROM_LINE
            | UPLOAD
            | FILE_UP
            | FOLDER_UP
            | CIRCLE_FADING_ARROW_UP => Self::Shift(0.0, -2.0),
            ARROW_UP_RIGHT | EXTERNAL_LINK => Self::Shift(1.5, -1.5),
            TRASH_2 => Self::Tilt(-10.0),
            CLOCK | CLOCK_3 => Self::Tilt(-40.0),
            PIN | PIN_OFF => Self::Tilt(-18.0),
            TIMER => Self::Tilt(18.0),
            _ => Self::Pulse,
        }
    }

    fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Turn(degrees) if degrees.abs() >= 180.0 => 620,
            Self::Turn(_) | Self::Shift(..) => 420,
            Self::Tilt(_) => 460,
            Self::Ring => 480,
            Self::Pulse => 320,
            Self::GentlePulse => 280,
            Self::Blink => 240,
        })
    }

    fn transform(self, progress: f32) -> Transformation {
        if progress >= 1.0 {
            return Transformation::default();
        }
        match self {
            Self::Turn(degrees) => {
                // The initial angle is visually identical to the resting glyph.
                let t = cubic_bezier(0.33, 0.0, 0.1, 1.0)(progress);
                Transformation::rotate(radians(degrees.to_radians() * (t - 1.0)))
            }
            Self::Tilt(degrees) => {
                Transformation::rotate(radians(degrees.to_radians() * excursion(progress)))
            }
            Self::Shift(x, y) => {
                let offset = excursion(progress);
                Transformation::translate(point(px(x * offset), px(y * offset)))
            }
            Self::Pulse => {
                let factor = 1.0 + 0.14 * excursion(progress);
                Transformation::scale(size(factor, factor))
            }
            Self::GentlePulse => {
                // Symmetric easing avoids an abrupt kick at the start.
                let factor = 1.0 + 0.05 * (PI * progress).sin().powi(2);
                Transformation::scale(size(factor, factor))
            }
            Self::Ring => {
                // A single oscillation with a quadratic decay keeps the return below two degrees.
                let angle =
                    -16_f32.to_radians() * (2.0 * PI * progress).sin() * (1.0 - progress).powi(2);
                Transformation::rotate(radians(angle))
            }
            Self::Blink => Transformation::scale(size(1.0, 1.0 - 0.82 * (PI * progress).sin())),
        }
    }
}

/// Peak early so the glyph has time to settle without a second bounce.
fn excursion(progress: f32) -> f32 {
    (PI * cubic_bezier(0.33, 1.0, 0.68, 1.0)(progress)).sin()
}

/// Adds one animated glyph to an enabled, uniquely identified button.
/// The button owns the hover listener so its entire hit area triggers the icon.
pub trait AnimatedIconExt: StatefulInteractiveElement + ParentElement {
    /// Attaches an action glyph to the whole hit target, including label and padding.
    fn action_icon(self, data: &'static [u8], color: Hsla, side: f32) -> Self {
        self.action_icon_if(true, data, color, side)
    }

    /// Disabled buttons and live status indicators have no animation listener.
    fn action_icon_if(self, enabled: bool, data: &'static [u8], color: Hsla, side: f32) -> Self {
        let glyph = icon(data, color, side).flex_none();
        if enabled {
            self.action_glyph(glyph, data)
        } else {
            self.child(glyph)
        }
    }

    /// Preserves a button's own hover colour and other SVG styling during playback.
    fn action_glyph(self, glyph: Svg, data: &'static [u8]) -> Self {
        attach_motion(self, glyph, move || IconMotion::for_glyph(data))
    }

    /// Uses a specific motion for an action that shares its glyph with another command.
    fn animated_icon(self, glyph: Svg, motion: IconMotion) -> Self {
        attach_motion(self, glyph, move || motion)
    }

    /// Animates a composite child, such as a full-color logo and its label, together.
    /// The value rises from zero to one and returns to zero on pointer entry.
    fn hover_pulse<E: IntoElement + 'static>(self, build: impl FnOnce(f32) -> E + 'static) -> Self {
        animated_child(
            self,
            || IconMotion::Pulse,
            move |frame| build(frame.map_or(0.0, |(_, progress)| excursion(progress))),
        )
    }
}

impl<T: StatefulInteractiveElement + ParentElement> AnimatedIconExt for T {}

fn attach_motion<T: AnimatedIconExt>(
    button: T,
    glyph: Svg,
    resolve: impl Fn() -> IconMotion + 'static,
) -> T {
    animated_child(button, resolve, move |frame| match frame {
        Some((motion, progress)) => glyph.with_transformation(motion.transform(progress)),
        None => glyph,
    })
}

/// Resolve the motion once on pointer entry so idle renders never compare SVG data.
fn animated_child<T: AnimatedIconExt, E: IntoElement + 'static>(
    button: T,
    resolve: impl Fn() -> IconMotion + 'static,
    build: impl FnOnce(Option<(IconMotion, f32)>) -> E + 'static,
) -> T {
    let binding = Rc::new(OnceCell::<HoverTarget>::new());
    let listener = binding.clone();
    button
        .on_hover(move |inside, _, cx| {
            if *inside
                && !cx.reduce_motion()
                && let Some(target) = listener.get()
            {
                let now = cx.background_executor().now();
                if target
                    .playback
                    .get()
                    .is_some_and(|play| play.progress(now) < 1.0)
                {
                    return;
                }
                target.playback.set(Some(Playback {
                    started: now,
                    motion: resolve(),
                }));
                cx.notify(target.view);
            }
        })
        .child(AnimatedChild { build, binding })
}

#[derive(Clone, Copy)]
struct Playback {
    started: Instant,
    motion: IconMotion,
}

impl Playback {
    fn progress(self, now: Instant) -> f32 {
        now.saturating_duration_since(self.started).as_secs_f32()
            / self.motion.duration().as_secs_f32()
    }
}

/// The button listener is created before its child can resolve the current view.
struct HoverTarget {
    view: EntityId,
    playback: Rc<Cell<Option<Playback>>>,
}

#[derive(IntoElement)]
struct AnimatedChild<E: IntoElement + 'static, F: FnOnce(Option<(IconMotion, f32)>) -> E + 'static>
{
    build: F,
    binding: Rc<OnceCell<HoverTarget>>,
}

impl<E: IntoElement + 'static, F: FnOnce(Option<(IconMotion, f32)>) -> E + 'static> RenderOnce
    for AnimatedChild<E, F>
{
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if cx.reduce_motion() {
            return (self.build)(None);
        }

        // Element state lives only while the button is present. It needs neither
        // a view entity nor an observer for each icon on a long toolbar.
        let target = self.binding.get_or_init(|| HoverTarget {
            view: window.current_view(),
            playback: window.with_global_id("icon-hover".into(), |id, window| {
                window.with_element_state(id, |previous: Option<Rc<Cell<Option<Playback>>>>, _| {
                    let playback = previous.unwrap_or_default();
                    (playback.clone(), playback)
                })
            }),
        });
        let Some(play) = target.playback.get() else {
            return (self.build)(None);
        };
        let progress = play.progress(cx.background_executor().now());
        if progress >= 1.0 {
            target.playback.set(None);
            return (self.build)(None);
        }
        IconFrames::request(target.view, window, cx);
        (self.build)(Some((play.motion, progress)))
    }
}

/// Each window follows its display's refresh rate. All icons in a window
/// share a single callback, even when a pointer sweeps across several rows.
#[derive(Default)]
struct IconFrames(HashMap<WindowId, Vec<EntityId>>);

impl Global for IconFrames {}

impl IconFrames {
    fn request(view: EntityId, window: &Window, cx: &mut App) {
        let id = window.window_handle().window_id();
        if !cx.has_global::<Self>() {
            // A closed window can drop a callback before it runs.
            cx.on_window_closed(|cx, id| {
                cx.default_global::<Self>().0.remove(&id);
            })
            .detach();
        }
        let views = cx.default_global::<Self>().0.entry(id).or_default();
        if views.contains(&view) {
            return;
        }
        views.push(view);
        if views.len() > 1 {
            return;
        }

        window.on_next_frame(move |_, cx| {
            cx.update_default_global::<Self, _>(|pending, cx| {
                let Some(views) = pending.0.get_mut(&id) else {
                    return;
                };
                if cx.reduce_motion() {
                    views.clear();
                    return;
                }
                for view in views.drain(..) {
                    cx.notify(view);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests;
