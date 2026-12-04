//! The modal shell and the small pieces every drawer dialog shares.
//!
//! Every dialog draws the same scrim and centred card and owns Escape and
//! Enter through one key handler. The card's focus handle is registered by a
//! zero-sized anchor, so the dialog stays operable without a text field while
//! a field keeps the keyboard when it has one.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Role, Stateful,
    Window, div, px,
};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::panel::SftpDrawerView;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
pub(super) const CARD_WIDTH: f32 = 512.0;
/// Taller dialogs scroll their body instead of growing past the window.
pub(super) const CARD_MAX_HEIGHT: f32 = 560.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    /// The card's id, which the tests also find it by.
    pub(super) id: &'static str,
    /// The focus trap that bounds the dialog's tab cycle.
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
    /// Whether the card bounds the tab cycle. A dialog with a text field
    /// leaves the trap off, because the trap's own focus handle would take
    /// the keyboard on every click inside the card, including the field.
    pub(super) trap: bool,
}

/// Draws the scrim and a centred card, trapping focus and keyboard handling.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<SftpDrawerView>,
    on_key: fn(&mut SftpDrawerView, &KeyDownEvent, &mut Window, &mut Context<SftpDrawerView>),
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
    // The zero-sized anchor registers the dialog's focus handle in the
    // frame, so Escape and Enter dispatch through this overlay even when the
    // dialog has no text field to hold the keyboard.
    let card = card
        .child(
            div()
                .id(format!("{id}-focus-anchor"))
                .size(px(0.0))
                .flex_none()
                .track_focus(parts.focus),
        )
        .into_any_element();
    let card = if parts.trap {
        div()
            .child(card)
            .focus_trap(parts.trap_id, parts.focus)
            .into_any_element()
    } else {
        card
    };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx);
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
        .into_any_element()
}

/// One translated field label above its control.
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

/// A bordered destructive message for a failed request.
pub(super) fn alert(theme: Theme, id: String, text: &str) -> Stateful<Div> {
    let colors = theme.colors;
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
        .child(text.to_owned())
}

/// A field wrapper that gives one text field a stable test id.
pub(super) fn field(id: &'static str, control: Div) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .child(control)
}

/// One text field over a gpui-component input state.
pub(super) fn text_input(theme: Theme, state: &Entity<InputState>, disabled: bool) -> Div {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            disabled,
            ..InputOptions::default()
        },
    )
}

/// One footer button. The caller attaches its click handler; a disabled
/// button gets none.
pub(super) fn footer_button(
    id: &'static str,
    label: &str,
    variant: Variant,
    disabled: bool,
    theme: Theme,
) -> Stateful<Div> {
    button(
        id,
        label.to_owned(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.to_owned())
    .opacity(if disabled { 0.5 } else { 1.0 })
    .when(!disabled, |button| button.cursor_pointer())
}
