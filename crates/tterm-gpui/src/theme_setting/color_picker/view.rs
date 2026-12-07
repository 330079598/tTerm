//! The row and panel the colour picker paints.

use gpui_kit::prelude::*;
use gpui_kit::{
    Context, Div, FontWeight, Hsla, IntoElement, KeyDownEvent, Render, Role, Stateful, Window, div,
    px, relative,
};
use tterm_core::theme::editor_colors::readable_text_hex;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input as text_input};
use tterm_ui::components::slider::{SliderSpec, slider};
use tterm_ui::tokens::gpui::hsla;

use super::{ColorPicker, HslPart, SUGGESTION_LIMIT};

/// `size-10` on the swatch, its radius and the `h-2` stripe along the bottom.
const SWATCH_SIZE: f32 = 40.0;
const SWATCH_RADIUS: f32 = 8.0;
const SWATCH_STRIPE: f32 = 8.0;
/// The row's padding and the gap between the swatch and the text column.
const ROW_PADDING: f32 = 8.0;
const ROW_RADIUS: f32 = 8.0;
const ROW_GAP: f32 = 12.0;
/// The panel is `w-[min(20rem,calc(100vw-3rem))]` in the reference; the
/// editor's column is narrower than a viewport minus 3rem, so it uses 20rem.
const PANEL_WIDTH: f32 = 320.0;
const PANEL_RADIUS: f32 = 12.0;
const PANEL_PADDING: f32 = 12.0;
const PANEL_GAP: f32 = 12.0;
/// `top-full mt-2`.
const PANEL_OFFSET: f32 = 8.0;
/// `h-8` for both fields, and `size-5` for the suggestion swatches.
const FIELD_HEIGHT: f32 = 28.0;
const SUGGESTION_SIZE: f32 = 20.0;
const SUGGESTION_RADIUS: f32 = 4.0;
const SUGGESTION_GAP: f32 = 6.0;
/// `text-[10px]` on the meta lines.
const META_SIZE: f32 = 10.0;
const META_LINE: f32 = 13.0;

impl Render for ColorPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.flush_inputs(window, cx);
        let colors = self.props.theme.colors;
        let row_id = self.row_id();
        let selector = row_id.clone();
        let invalid = self.invalid;
        let panel = self.is_open().then(|| self.panel(cx));
        div()
            .id(row_id)
            .debug_selector(move || selector.clone())
            .relative()
            .flex()
            .flex_col()
            .p(px(ROW_PADDING))
            .rounded(px(ROW_RADIUS))
            .border(px(1.0))
            .border_color(if invalid {
                hsla(colors.destructive, 1.0)
            } else {
                gpui_kit::transparent_black()
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.cancel(cx);
                }
            }))
            .child(self.row_body(cx))
            .children(panel)
    }
}

impl ColorPicker {
    /// The swatch, the label column and the token field.
    fn row_body(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.props.theme.colors;
        let typography = self.props.typography;
        let (label_size, label_line) = typography.xs();
        let readout = self
            .hex()
            .map_or_else(|| "--".to_string(), |hex| hex.to_uppercase());
        let swatch_id = self.swatch_id();
        let selector = swatch_id.clone();
        let open_label = self.props.labels.open.clone();
        div()
            .flex()
            .items_center()
            .gap(px(ROW_GAP))
            .child(
                div()
                    .id(swatch_id)
                    .debug_selector(move || selector.clone())
                    .relative()
                    .flex_none()
                    .size(px(SWATCH_SIZE))
                    .overflow_hidden()
                    .rounded(px(SWATCH_RADIUS))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(swatch_fill(self.hex().as_deref()))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(open_label)
                    .aria_expanded(self.is_open())
                    .child(
                        div()
                            .absolute()
                            .bottom(px(0.0))
                            .left(px(0.0))
                            .right(px(0.0))
                            .h(px(SWATCH_STRIPE))
                            .bg(STRIPE),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle(cx);
                        this.focus.focus(window, cx);
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .text_size(label_size)
                                            .line_height(label_line)
                                            .font_weight(FontWeight(500.0))
                                            .text_color(hsla(colors.foreground, 1.0))
                                            .child(self.props.label.clone()),
                                    )
                                    .children(self.props.token.clone().map(|token| {
                                        div()
                                            .font_family("monospace")
                                            .text_size(px(META_SIZE))
                                            .line_height(px(META_LINE))
                                            .text_color(hsla(colors.muted_foreground, 1.0))
                                            .child(token)
                                    })),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family("monospace")
                                    .text_size(px(META_SIZE))
                                    .line_height(px(META_LINE))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(readout),
                            ),
                    )
                    .children(self.props.description.clone().map(|description| {
                        div()
                            .text_size(label_size)
                            .line_height(label_line)
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description)
                    }))
                    .child(
                        div()
                            .id(self.token_input_id())
                            .debug_selector({
                                let selector = self.token_input_id();
                                move || selector.clone()
                            })
                            .child(text_input(&self.token_input, self.input_options())),
                    ),
            )
    }

    /// The options both fields share.
    fn input_options(&self) -> InputOptions {
        InputOptions {
            theme: Some(self.props.theme),
            height: FIELD_HEIGHT,
            disabled: self.props.disabled,
            ..InputOptions::default()
        }
    }

    /// The popover under the row.
    fn panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.props.theme.colors;
        let panel_id = self.panel_id();
        let selector = panel_id.clone();
        let mut panel = div()
            .id(panel_id)
            .debug_selector(move || selector.clone())
            .absolute()
            .top(relative(1.0))
            .right(px(0.0))
            .mt(px(PANEL_OFFSET))
            .w(px(PANEL_WIDTH))
            .flex()
            .flex_col()
            .gap(px(PANEL_GAP))
            .p(px(PANEL_PADDING))
            .rounded(px(PANEL_RADIUS))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.popover, 1.0))
            .text_color(hsla(colors.popover_foreground, 1.0))
            .shadow_lg()
            .child(self.sliders(cx))
            .child(self.hex_field())
            .child(self.footer(cx));
        if !self.props.suggestions.is_empty() {
            panel = panel.child(self.suggestions(cx));
        }
        panel
    }

    /// The hue, saturation and lightness sliders.
    fn sliders(&self, cx: &mut Context<Self>) -> Div {
        let mut column = div().flex().flex_col().gap(px(8.0));
        for part in [HslPart::Hue, HslPart::Saturation, HslPart::Lightness] {
            column = column.child(self.hsl_slider(part, cx));
        }
        column
    }

    /// One slider of the picker.
    fn hsl_slider(&self, part: HslPart, cx: &mut Context<Self>) -> Stateful<Div> {
        let picker = cx.entity().downgrade();
        let label = match part {
            HslPart::Hue => &self.props.labels.hue,
            HslPart::Saturation => &self.props.labels.saturation,
            HslPart::Lightness => &self.props.labels.lightness,
        }
        .clone();
        let value = part.of(self.hsl);
        let value_text = if part == HslPart::Hue {
            value.to_string()
        } else {
            format!("{value}%")
        };
        slider(
            SliderSpec {
                id: part.slider_id(),
                label,
                min: 0,
                max: part.max(),
                step: 1,
                value,
                disabled: self.props.disabled,
                value_text,
                theme: self.props.theme,
                typography: self.props.typography,
            },
            move |next, _window, cx| {
                let _ = picker.update(cx, |picker, cx| picker.set_hsl_part(part, next, cx));
            },
        )
    }

    /// The `#rrggbb` field and the readable-text badge.
    fn hex_field(&self) -> Div {
        let hex = self
            .hex()
            .map_or_else(|| "#000000".to_string(), |hex| hex.to_lowercase());
        let readable = hsla_color(&readable_text_hex(&hex));
        let typography = self.props.typography;
        let font_size = typography.px(11.0);
        let line_height = typography.px(14.0);
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .id(self.hex_input_id())
                    .debug_selector({
                        let selector = self.hex_input_id();
                        move || selector.clone()
                    })
                    .child(text_input(&self.hex_input, self.input_options())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(FIELD_HEIGHT))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .bg(hsla_color(&hex))
                    .font_family("monospace")
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(readable)
                    .child(hex),
            )
    }

    /// The theme's own colours as pickable swatches.
    fn suggestions(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.props.theme.colors;
        let typography = self.props.typography;
        let mut grid = div().flex().flex_wrap().gap(px(SUGGESTION_GAP));
        for hex in self.props.suggestions.iter().take(SUGGESTION_LIMIT) {
            let id = self.suggestion_id(hex);
            let selector = id.clone();
            let value = hex.clone();
            let label = hex.clone();
            grid = grid.child(
                div()
                    .id(id)
                    .debug_selector(move || selector.clone())
                    .flex_none()
                    .size(px(SUGGESTION_SIZE))
                    .rounded(px(SUGGESTION_RADIUS))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(hsla_color(hex))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_hex(&value, cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .font_weight(FontWeight(500.0))
                    .text_size(typography.px(11.0))
                    .line_height(typography.px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.props.labels.theme_colors.clone()),
            )
            .child(grid)
    }

    /// The readable-text note and the two closing buttons.
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.props.theme.colors;
        let typography = self.props.typography;
        let theme = self.props.theme;
        let readable = self
            .hex()
            .map_or_else(|| "#000000".to_string(), |hex| hex.to_lowercase());
        let cancel_id = self.cancel_id();
        let done_id = self.done_id();
        let cancel_selector = cancel_id.clone();
        let done_selector = done_id.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(typography.px(11.0))
                            .line_height(typography.px(14.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.props.labels.text_on_color.clone()),
                    )
                    .child(
                        div()
                            .font_family("monospace")
                            .text_size(px(META_SIZE))
                            .line_height(px(META_LINE))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(readable),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        button(
                            cancel_id,
                            self.props.labels.cancel.clone(),
                            Variant::Outline,
                            ButtonSize::Sm,
                            ButtonState::default(),
                            theme,
                        )
                        .debug_selector(move || cancel_selector.clone())
                        .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                    )
                    .child(
                        button(
                            done_id,
                            self.props.labels.done.clone(),
                            Variant::Default,
                            ButtonSize::Sm,
                            ButtonState::default(),
                            theme,
                        )
                        .debug_selector(move || done_selector.clone())
                        .on_click(cx.listener(|this, _, _, cx| this.done(cx))),
                    ),
            )
    }
}

/// The translucent black stripe along the swatch's bottom edge, from
/// `bg-black/15`.
const STRIPE: Hsla = Hsla {
    h: 0.0,
    s: 0.0,
    l: 0.0,
    a: 0.15,
};

/// The fill of a stored colour, or a transparent swatch when it is not one.
fn swatch_fill(hex: Option<&str>) -> Hsla {
    hex.and_then(|hex| gpui_kit::Rgba::try_from(hex).ok())
        .map_or_else(gpui_kit::transparent_black, Hsla::from)
}

/// An opaque colour for a `#rrggbb` string.
fn hsla_color(hex: &str) -> Hsla {
    gpui_kit::Rgba::try_from(hex).map_or_else(|_| gpui_kit::transparent_black(), Hsla::from)
}
