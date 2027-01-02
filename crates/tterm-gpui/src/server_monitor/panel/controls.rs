//! Temporary controls apply to this tab only, plus shared compact primitives
//! for every detail tab in the monitor panel.
use gpui_kit::base::Button;
use gpui_kit::prelude::*;
use gpui_kit::{Div, ElementId, FontWeight, Hsla, MouseButton, div, px};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

/// A 16 px line box has six pixels of clearance on either side.
pub(in crate::server_monitor) const BUTTON_HEIGHT: f32 = 28.0;

/// A subtle rounded surface used to group related monitor figures or controls.
pub(in crate::server_monitor) fn panel_card(theme: Theme) -> Div {
    let colors = theme.colors;
    div()
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(colors.border, 0.55))
        .bg(hsla(colors.muted, 0.09))
        .px(px(12.0))
        .py(px(10.0))
}

/// Adjacent options share a surface without adding height to the toolbar.
pub(in crate::server_monitor) fn segment_track(theme: Theme) -> Div {
    div()
        .flex()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap(px(2.0))
        .rounded(px(5.0))
        .bg(hsla(theme.colors.muted, 0.48))
}

/// Mouse clicks must leave the terminal as the focus target for Escape after
/// maximizing. Keyboard users can still tab to the button and activate it.
pub(super) fn panel_button(id: impl Into<ElementId>) -> Button {
    Button::new(id).on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
}

/// Keep border widths and text metrics stable when the selection changes.
pub(super) fn text_button(
    id: impl Into<ElementId>,
    selector: String,
    label: String,
    theme: Theme,
) -> Button {
    let colors = theme.colors;
    panel_button(id)
        .debug_selector(move || selector.clone())
        .accessibility_label(label.clone())
        .flex_none()
        .h(px(BUTTON_HEIGHT))
        .px(px(9.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(hsla(colors.border, 0.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .focus_visible(move |s| s.border_color(hsla(colors.ring, 1.0)))
        .child(label)
}

/// One centered option inside a segmented control.
pub(in crate::server_monitor) fn segment_button(
    id: impl Into<ElementId>,
    selector: String,
    label: String,
    active: bool,
    theme: Theme,
) -> Button {
    let colors = theme.colors;
    text_button(id, selector, label, theme)
        .selected(active)
        .when(active, |b| {
            b.border_color(hsla(colors.primary, 0.26))
                .bg(hsla(colors.primary, 0.12))
                .text_color(hsla(colors.primary, 1.0))
        })
        .when(!active, |b| {
            b.text_color(hsla(colors.muted_foreground, 1.0))
                .hover(move |s| {
                    s.bg(hsla(colors.muted, 0.85))
                        .text_color(hsla(colors.foreground, 1.0))
                })
        })
}

/// A standalone action or filter outside a segment track.
pub(in crate::server_monitor) fn action_chip(
    id: impl Into<ElementId>,
    selector: String,
    label: String,
    active: bool,
    theme: Theme,
) -> Button {
    let colors = theme.colors;
    let tint = if active { colors.primary } else { colors.muted };
    text_button(id, selector, label, theme)
        .border_color(hsla(
            if active { tint } else { colors.border },
            if active { 0.3 } else { 0.65 },
        ))
        .bg(hsla(tint, if active { 0.1 } else { 0.18 }))
        .text_color(hsla(if active { tint } else { colors.foreground }, 1.0))
        .hover(move |s| s.bg(hsla(tint, if active { 0.19 } else { 0.8 })))
}

/// Emphasize a destructive action only while awaiting confirmation.
pub(in crate::server_monitor) fn destructive_chip(
    id: impl Into<ElementId>,
    selector: String,
    label: String,
    emphasized: bool,
    theme: Theme,
) -> Button {
    let color = theme.colors.destructive;
    text_button(id, selector, label, theme)
        .text_color(hsla(color, 1.0))
        .when(emphasized, |b| {
            b.border_color(hsla(color, 0.4)).bg(hsla(color, 0.1))
        })
        .hover(move |s| s.bg(hsla(color, 0.18)))
}

/// A muted heading bar placed at the top of a detail section card.
pub(in crate::server_monitor) fn section_header(title: String, theme: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(600.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(title)
}

/// A small circular legend swatch.
pub(in crate::server_monitor) fn color_dot(color: Hsla) -> Div {
    div().flex_none().size(px(7.0)).rounded(px(99.0)).bg(color)
}
