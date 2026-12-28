//! A saturation and lightness plane over a hue strip, the drag surface every
//! custom colour picker shares.
//!
//! Clicking or dragging the plane picks saturation across and lightness down;
//! the strip below it picks the hue. With either focused, the arrow keys
//! nudge by one step and Shift by ten. The area holds no state: its owner
//! keeps the `[hue, saturation, lightness]` position, passes it in on every
//! render and receives each new position through the change handler. The
//! position is kept apart from any hex value so a handle never jumps when it
//! rounds to the same 8-bit colour as its neighbour, and so the hue survives
//! a drag through grey, black or white.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, Div, ElementId, Hsla, InteractiveElement as _, KeyDownEvent, ParentElement as _, Rgba,
    Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    div, px,
};

use self::pad::{ColorPad, PadChange, PadKind};
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;

mod pad;

#[cfg(test)]
mod tests;

/// The hue strip's height.
const HUE_HEIGHT: f32 = 14.0;
/// The gap between the plane and the strip.
const GAP: f32 = 8.0;

/// A colour position: hue in degrees `0..=360`, saturation and lightness in
/// percent `0..=100`.
pub type Hsl = [i32; 3];

/// Reports the position the user moved a handle to, already clamped.
pub type HslChange = Rc<dyn Fn(Hsl, &mut Window, &mut App)>;

/// The words assistive technology reads for the two surfaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HslAreaLabels {
    pub hue: SharedString,
    /// Names the plane that picks saturation and lightness together.
    pub saturation_lightness: SharedString,
}

/// Everything one area paints.
pub struct HslAreaSpec {
    /// The prefix of the `{id}-plane` and `{id}-hue` selectors.
    pub id: SharedString,
    pub hsl: Hsl,
    pub labels: HslAreaLabels,
    pub theme: Theme,
    pub plane_height: f32,
    /// A disabled area still shows the colour but ignores the pointer and the
    /// keyboard.
    pub disabled: bool,
}

/// The plane and the strip, stacked.
pub fn hsl_area(spec: HslAreaSpec, on_change: HslChange) -> Div {
    let [hue, saturation, lightness] = spec.hsl;
    let ring = hsla(spec.theme.colors.ring, 1.0);
    let frame = |id: String, label: SharedString, value: String| {
        let selector = id.clone();
        let frame = div()
            .id(ElementId::Name(id.into()))
            .debug_selector(move || selector)
            .role(Role::Slider)
            .aria_label(label)
            .aria_value(value)
            .w_full()
            .rounded(px(7.0))
            .border(px(1.0))
            .border_color(gpui_kit::transparent_black());
        if spec.disabled {
            frame
        } else {
            frame
                .focusable()
                .focus(move |style| style.border_color(ring))
        }
    };
    let enabled = !spec.disabled;
    let plane_change: PadChange = {
        let on_change = on_change.clone();
        Rc::new(move |x, y, window, cx| {
            let next = [
                hue,
                (x * 100.0).round() as i32,
                ((1.0 - y) * 100.0).round() as i32,
            ];
            on_change(clamp(next), window, cx);
        })
    };
    let hue_change: PadChange = {
        let on_change = on_change.clone();
        Rc::new(move |x, _, window, cx| {
            on_change(
                clamp([(x * 360.0).round() as i32, saturation, lightness]),
                window,
                cx,
            );
        })
    };
    let plane_id = format!("{}-plane", spec.id);
    let hue_id = format!("{}-hue", spec.id);
    let plane = frame(
        plane_id.clone(),
        spec.labels.saturation_lightness.clone(),
        format!("{saturation}%, {lightness}%"),
    )
    .h(px(spec.plane_height))
    .when(enabled, |this| {
        let on_change = on_change.clone();
        this.on_key_down(move |event: &KeyDownEvent, window, cx| {
            let step = nudge_step(event);
            let next = match event.keystroke.key.as_str() {
                "left" => [hue, saturation - step, lightness],
                "right" => [hue, saturation + step, lightness],
                "up" => [hue, saturation, lightness + step],
                "down" => [hue, saturation, lightness - step],
                _ => return,
            };
            cx.stop_propagation();
            on_change(clamp(next), window, cx);
        })
    })
    .child(
        ColorPad::new(
            plane_id.into(),
            PadKind::Plane { hue: hue as f32 },
            (saturation as f32 / 100.0, 1.0 - lightness as f32 / 100.0),
            color_of_hsl(spec.hsl),
            enabled.then_some(plane_change),
        )
        .size_full(),
    )
    .test_support();
    let strip = frame(hue_id.clone(), spec.labels.hue.clone(), format!("{hue}°"))
        .h(px(HUE_HEIGHT))
        .when(enabled, |this| {
            this.on_key_down(move |event: &KeyDownEvent, window, cx| {
                let step = nudge_step(event);
                let next = match event.keystroke.key.as_str() {
                    "left" => hue - step,
                    "right" => hue + step,
                    _ => return,
                };
                cx.stop_propagation();
                on_change(clamp([next, saturation, lightness]), window, cx);
            })
        })
        .child(
            ColorPad::new(
                hue_id.into(),
                PadKind::Hue,
                (hue as f32 / 360.0, 0.5),
                color_of_hsl([hue, 100, 50]),
                enabled.then_some(hue_change),
            )
            .size_full(),
        )
        .test_support();
    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .w_full()
        .child(plane)
        .child(strip)
}

/// The step one arrow key moves, ten times larger with Shift.
fn nudge_step(event: &KeyDownEvent) -> i32 {
    if event.keystroke.modifiers.shift {
        10
    } else {
        1
    }
}

/// `position` with every part inside its range.
pub fn clamp([hue, saturation, lightness]: Hsl) -> Hsl {
    [
        hue.clamp(0, 360),
        saturation.clamp(0, 100),
        lightness.clamp(0, 100),
    ]
}

/// `#rgb` or `#rrggbb`, with or without its hash and surrounding spaces, as
/// a lowercase `#rrggbb`; `None` for anything else.
pub fn normalize_hex(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digits = digits.to_ascii_lowercase();
    match digits.len() {
        6 => Some(format!("#{digits}")),
        3 => Some(digits.chars().fold(String::from("#"), |mut hex, digit| {
            hex.push(digit);
            hex.push(digit);
            hex
        })),
        _ => None,
    }
}

/// The position of a `#rgb` or `#rrggbb` colour, or `None` for anything else.
pub fn hsl_of_hex(hex: &str) -> Option<Hsl> {
    let color = Hsla::from(Rgba::try_from(normalize_hex(hex)?.as_str()).ok()?);
    Some([
        (color.h * 360.0).round() as i32 % 360,
        (color.s * 100.0).round() as i32,
        (color.l * 100.0).round() as i32,
    ])
}

/// The lowercase `#rrggbb` colour of a position.
pub fn hex_of_hsl(position: Hsl) -> String {
    let rgba = Rgba::from(color_of_hsl(position));
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}",
        channel(rgba.r),
        channel(rgba.g),
        channel(rgba.b)
    )
}

/// The opaque colour of a position.
pub fn color_of_hsl(position: Hsl) -> Hsla {
    let [hue, saturation, lightness] = clamp(position);
    Hsla {
        h: (hue % 360) as f32 / 360.0,
        s: saturation as f32 / 100.0,
        l: lightness as f32 / 100.0,
        a: 1.0,
    }
}

/// Black or white, whichever reads better on `fill`.
pub fn readable_ink(fill: Hsla) -> Hsla {
    let rgba = Rgba::from(fill);
    let luminance = 0.2126 * rgba.r + 0.7152 * rgba.g + 0.0722 * rgba.b;
    Hsla {
        h: 0.0,
        s: 0.0,
        l: if luminance > 0.55 { 0.0 } else { 1.0 },
        a: 1.0,
    }
}
