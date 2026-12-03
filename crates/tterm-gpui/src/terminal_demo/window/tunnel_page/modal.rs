//! The modal shell and small form pieces the tunnel dialogs share.
//!
//! Every dialog draws the same scrim and centred card, traps Tab inside it and
//! owns Escape and Enter through one key handler per dialog.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Role, Stateful,
    Window, div, px,
};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::view::TunnelPageView;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
const CARD_WIDTH: f32 = 512.0;
/// Taller dialogs scroll their body instead of growing past the window.
const CARD_MAX_HEIGHT: f32 = 600.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
}

/// Draws the scrim and a centred card, trapping focus and keyboard handling.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<TunnelPageView>,
    on_key: fn(&mut TunnelPageView, &KeyDownEvent, &mut Window, &mut Context<TunnelPageView>),
) -> AnyElement {
    let colors = theme.colors;
    let id = parts.id;
    let body_id = format!("{id}-body");
    let title = parts.title;
    let description = parts.description;
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_h(px(CARD_MAX_HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(20.0))
                .py(px(16.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(20.0))
                        .font_weight(FontWeight(600.0))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description),
                ),
        )
        .child(
            // Only the body scrolls, so a long form never pushes the footer
            // out of reach.
            div()
                .id(body_id)
                .min_h(px(0.0))
                .flex_1()
                .overflow_y_scroll()
                .px(px(20.0))
                .py(px(16.0))
                .child(parts.body),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .px(px(20.0))
                .py(px(12.0))
                .border_t(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(parts.footer),
        );
    let trapped = card.focus_trap(parts.trap_id, parts.focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(trapped),
        )
        .into_any_element()
}

/// One text field over a gpui-component input state.
pub(super) fn text_input(theme: Theme, state: &Entity<InputState>) -> Div {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            ..InputOptions::default()
        },
    )
}

/// A field label above its control.
pub(super) fn field_label(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mb(px(5.0))
        .text_size(px(12.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(text)
}

/// A muted explanatory line under a control.
pub(super) fn hint(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .mt(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

/// One labelled field with an optional inline validation message.
pub(super) fn field(
    theme: Theme,
    id: &'static str,
    label_text: String,
    control: Div,
    error: Option<Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .child(field_label(theme, label_text))
        .child(control)
        .children(error)
}

/// An inline validation message under one field.
pub(super) fn field_error(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .mt(px(4.0))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

/// A bordered destructive message for a save or connect failure.
pub(super) fn alert(theme: Theme, id: impl Into<String>, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
    let id = id.into();
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .role(Role::Alert)
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.5))
        .bg(hsla(colors.destructive, 0.1))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(colors.destructive, 1.0))
        .child(text.to_string())
}

/// A bordered warning message for a choice worth a second look.
pub(super) fn warning(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.warning, 0.4))
        .bg(hsla(colors.warning, 0.1))
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.warning, 1.0))
        .child(text)
}

/// One single-choice option, drawn as a bordered chip.
pub(super) fn option_chip(
    theme: Theme,
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    cx: &mut Context<TunnelPageView>,
    on_click: impl Fn(&mut TunnelPageView, &mut Window, &mut Context<TunnelPageView>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .child(label)
}
