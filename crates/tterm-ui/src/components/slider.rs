//! The stepped slider the settings pages use for numeric ranges.
//!
//! React renders a native `<input type="range">`; GPUI draws the control so
//! the progress fill and thumb use the theme's colours on every platform. The
//! value stays with the caller, so `on_change` reports the next value and the
//! owner re-renders.

use crate::components::surface::css_opacity;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, FontWeight, InteractiveElement, KeyDownEvent, ParentElement, Role,
    Stateful, StatefulInteractiveElement, Styled, Window, div, px, relative,
};

/// The bar height and the thumb diameter; the thumb overhangs the bar.
const TRACK_HEIGHT: f32 = 6.0;
const THUMB_SIZE: f32 = 14.0;
/// The `-`/`+` buttons and the value column (`w-12`).
const BUTTON_SIZE: f32 = 24.0;
const BUTTON_RADIUS: f32 = 6.0;
const VALUE_WIDTH: f32 = 48.0;
/// `gap-3` between the track and its neighbours.
const GAP: f32 = 8.0;

/// One slider: its range, its controlled value and the text shown on the right.
pub struct SliderSpec {
    /// The element identity, and the prefix of every child's debug selector.
    pub id: &'static str,
    /// The accessible name, which the settings row already shows visually.
    pub label: String,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    /// The current value, owned by the caller.
    pub value: i32,
    pub disabled: bool,
    pub value_text: String,
    pub theme: Theme,
    pub typography: UiTypography,
}

/// Where `value` sits between `min` and `max`, clamped to `0.0..=1.0`.
///
/// A degenerate or reversed range reports `0.0`, which draws an empty track
/// instead of a division by zero.
pub fn slider_ratio(value: i32, min: i32, max: i32) -> f32 {
    if max <= min {
        return 0.0;
    }
    let span = f64::from(max) - f64::from(min);
    ((f64::from(value) - f64::from(min)) / span).clamp(0.0, 1.0) as f32
}

/// The next value one step from `value` in `direction`, clamped to the range.
///
/// The value keeps its offset from `min`, so an off-grid value stays off-grid
/// rather than jumping to a step boundary.
pub fn step_slider_value(value: i32, direction: i32, min: i32, max: i32, step: i32) -> i32 {
    let (low, high) = bounds(min, max);
    let step = i64::from(step.abs().max(1));
    let next = i64::from(value) + i64::from(direction.signum()) * step;
    clamp(next, low, high)
}

/// The nearest step-aligned value for `ratio`, clamped to the range.
///
/// The grid starts at `min`, matching the `step` attribute of a range input:
/// a ratio of `1.0` reports the largest grid value at or below `max`.
pub fn slider_value_from_ratio(ratio: f32, min: i32, max: i32, step: i32) -> i32 {
    let (low, high) = bounds(min, max);
    if high == low {
        return low;
    }
    let step = i64::from(step.abs().max(1));
    let steps = (i64::from(high) - i64::from(low)) / step;
    let offset = (f64::from(ratio.clamp(0.0, 1.0)) * steps as f64).round() as i64;
    clamp(i64::from(low) + offset * step, low, high)
}

fn bounds(min: i32, max: i32) -> (i32, i32) {
    if min <= max { (min, max) } else { (max, min) }
}

fn clamp(value: i64, low: i32, high: i32) -> i32 {
    value.clamp(i64::from(low), i64::from(high)) as i32
}

/// A stepped slider with `-`/`+` buttons and keyboard support.
///
/// Left and Right step the value, Home and End jump to the ends, and the value
/// label stays right-aligned so the control does not reflow as it changes.
pub fn slider(
    spec: SliderSpec,
    on_change: impl Fn(i32, &mut Window, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let SliderSpec {
        id,
        label,
        min,
        max,
        step,
        value,
        disabled,
        value_text,
        theme,
        typography,
    } = spec;
    let colors = theme.colors;
    let (font_size, line_height) = typography.sm();
    let (low, high) = bounds(min, max);
    let ratio = slider_ratio(value, low, high);
    let decrement = step_slider_value(value, -1, low, high, step);
    let increment = step_slider_value(value, 1, low, high, step);
    let dec_change = on_change.clone();
    let inc_change = on_change.clone();
    let key_change = on_change;
    let value_selector = format!("{id}-value");
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .gap(px(GAP))
        .h(px(BUTTON_SIZE))
        .text_size(font_size)
        .line_height(line_height)
        .text_color(hsla(colors.foreground, 1.0))
        .role(Role::Slider)
        .aria_label(label)
        .aria_value(value_text.clone())
        .when(disabled, |this| this.opacity(css_opacity(0.5)))
        .when(!disabled, |this| {
            this.focusable()
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    let next = match event.keystroke.key.as_str() {
                        "left" => step_slider_value(value, -1, low, high, step),
                        "right" => step_slider_value(value, 1, low, high, step),
                        "home" => low,
                        // Native range inputs stop End on the last step that
                        // does not exceed the maximum.
                        "end" => slider_value_from_ratio(1.0, low, high, step),
                        _ => return,
                    };
                    window.prevent_default();
                    cx.stop_propagation();
                    if next != value {
                        key_change(next, window, cx);
                    }
                })
        })
        .child(step_button(
            format!("{id}-dec"),
            "-",
            !disabled && decrement != value,
            theme,
            typography,
            move |_, window, cx| dec_change(decrement, window, cx),
        ))
        .child(track(theme, ratio))
        .child(step_button(
            format!("{id}-inc"),
            "+",
            !disabled && increment != value,
            theme,
            typography,
            move |_, window, cx| inc_change(increment, window, cx),
        ))
        .child(
            div()
                .id(format!("{id}-value"))
                .debug_selector(move || value_selector.clone())
                .flex_none()
                .w(px(VALUE_WIDTH))
                .text_right()
                .font_weight(FontWeight(500.0))
                .child(value_text),
        )
}

fn step_button(
    id: String,
    glyph: &'static str,
    enabled: bool,
    theme: Theme,
    typography: UiTypography,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let (font_size, line_height) = typography.sm();
    let selector = id.clone();
    let mut button = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(BUTTON_SIZE))
        .rounded(px(BUTTON_RADIUS))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .text_size(font_size)
        .line_height(line_height)
        .text_color(hsla(colors.foreground, 1.0))
        .opacity(if enabled { 1.0 } else { css_opacity(0.5) })
        .role(Role::Button)
        .aria_label(glyph)
        .child(glyph);
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(hsla(colors.accent, 1.0)))
            .on_click(on_click);
    }
    button
}

fn track(theme: Theme, ratio: f32) -> Div {
    let colors = theme.colors;
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(TRACK_HEIGHT))
        .rounded_full()
        .bg(hsla(colors.muted, 1.0))
        .child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(relative(ratio))
                .rounded_full()
                .bg(hsla(colors.primary, 1.0)),
        )
        .child(
            div()
                .absolute()
                .top(px((TRACK_HEIGHT - THUMB_SIZE) / 2.0))
                .left(relative(ratio))
                .ml(px(-THUMB_SIZE / 2.0))
                .size(px(THUMB_SIZE))
                .rounded_full()
                .border(px(1.0))
                .border_color(hsla(colors.primary, 1.0))
                .bg(hsla(colors.background, 1.0)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::palette::DARK;
    use gpui_kit::{
        IntoElement, Keystroke, Modifiers, ParentElement, Render, TestAppContext,
        VisualTestContext, point,
    };
    use std::cell::RefCell;
    use std::rc::Rc;

    fn spec() -> SliderSpec {
        SliderSpec {
            id: "test-slider",
            label: "Interface font scale".into(),
            min: 80,
            max: 200,
            step: 10,
            value: 100,
            disabled: false,
            value_text: "100%".into(),
            theme: DARK,
            typography: UiTypography::default(),
        }
    }

    fn press(visual: &mut VisualTestContext, key: &'static str) {
        visual.simulate_event(KeyDownEvent {
            keystroke: Keystroke::parse(key).expect("keystroke"),
            is_held: false,
            prefer_character_input: false,
        });
    }

    struct Probe {
        changes: Rc<RefCell<Vec<i32>>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
            let changes = self.changes.clone();
            div().p(px(20.0)).child(slider(spec(), move |value, _, _| {
                changes.borrow_mut().push(value)
            }))
        }
    }

    #[test]
    fn ratio_and_steps_follow_the_range() {
        assert_eq!(slider_ratio(80, 80, 200), 0.0);
        assert_eq!(slider_ratio(140, 80, 200), 0.5);
        assert_eq!(slider_ratio(200, 80, 200), 1.0);
        assert_eq!(slider_ratio(0, 80, 200), 0.0);
        assert_eq!(slider_ratio(300, 80, 200), 1.0);
        assert_eq!(slider_ratio(150, 200, 200), 0.0);

        assert_eq!(step_slider_value(100, 1, 80, 200, 10), 110);
        assert_eq!(step_slider_value(100, -1, 80, 200, 10), 90);
        assert_eq!(step_slider_value(200, 1, 80, 200, 10), 200);
        assert_eq!(step_slider_value(80, -1, 80, 200, 10), 80);
        assert_eq!(step_slider_value(95, 1, 80, 200, 10), 105);
    }

    #[test]
    fn a_ratio_maps_to_the_nearest_step() {
        assert_eq!(slider_value_from_ratio(0.0, 80, 200, 10), 80);
        assert_eq!(slider_value_from_ratio(1.0, 80, 200, 10), 200);
        assert_eq!(slider_value_from_ratio(0.5, 80, 200, 10), 140);
        assert_eq!(slider_value_from_ratio(0.53, 80, 200, 10), 140);
        assert_eq!(slider_value_from_ratio(-1.0, 80, 200, 10), 80);
        assert_eq!(slider_value_from_ratio(2.0, 80, 200, 10), 200);
        // A range that does not end on a step stops at the last grid value.
        assert_eq!(slider_value_from_ratio(1.0, 0, 100, 30), 90);
    }

    #[gpui_kit::test]
    fn buttons_and_arrow_keys_report_the_next_value(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;

        cx.update(gpui_kit::init);
        let changes = Rc::new(RefCell::new(Vec::new()));
        let recorded = changes.clone();
        let (_, visual) = cx.add_window_view(move |_, _| Probe { changes: recorded });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(visual.debug_bounds("test-slider").is_some());

        // The decrement button starts at the padded origin and is 24 px wide.
        visual.simulate_click(point(px(32.0), px(32.0)), Modifiers::default());
        assert_eq!(changes.borrow().as_slice(), &[90]);
        // The click focused the control, so the arrow keys reach its handler.
        press(visual, "right");
        press(visual, "left");
        press(visual, "home");
        press(visual, "end");
        assert_eq!(changes.borrow().as_slice(), &[90, 110, 90, 80, 200]);

        visual.update(|window, cx| window.render_frame(cx));
        for selector in ["test-slider-dec", "test-slider-inc", "test-slider-value"] {
            assert!(
                visual.debug_bounds(selector).is_some(),
                "{selector} should be laid out"
            );
        }
    }
}
