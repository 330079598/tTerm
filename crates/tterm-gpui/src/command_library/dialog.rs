//! The modal layer the library and its nested dialogs draw on.
//!
//! A dialog traps focus and captures the keyboard, so Escape closes it and the
//! buttons around it keep the keyboard inside. The scrim is painted with the
//! same opacity the WebView's dialog portal uses, and a press on it closes the
//! topmost dialog.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FocusHandle, KeyDownEvent, Stateful, Window, div, px,
};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

/// The card width of a dialog that does not pass its own.
pub(super) const CARD_WIDTH: f32 = 520.0;
/// The tallest a dialog may grow before it scrolls.
const CARD_MAX_HEIGHT: f32 = 640.0;

/// What one dialog draws: its title, its body and the buttons along the
/// bottom.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) width: f32,
    pub(super) max_height: f32,
    pub(super) focus: &'a FocusHandle,
}

impl<'a> ModalParts<'a> {
    /// Builds one dialog with the default size.
    pub(super) fn new(
        id: &'static str,
        trap_id: &'static str,
        title: String,
        body: AnyElement,
        footer: Div,
        focus: &'a FocusHandle,
    ) -> Self {
        Self {
            id,
            trap_id,
            title,
            description: None,
            body,
            footer,
            width: CARD_WIDTH,
            max_height: CARD_MAX_HEIGHT,
            focus,
        }
    }
}

/// The handler the dialog's capture layer calls for every key.
pub(super) type KeyHandler<F> = fn(&mut F, &KeyDownEvent, &mut Window, &mut Context<F>);

/// Draws the scrim under a caller-built card, trapping focus and the keyboard.
pub(super) fn modal_with_card<F: 'static>(
    theme: Theme,
    card: Stateful<Div>,
    trap_id: &'static str,
    focus: &FocusHandle,
    cx: &mut Context<F>,
    on_key: KeyHandler<F>,
) -> AnyElement {
    let colors = theme.colors;
    let trapped = card.focus_trap(trap_id, focus);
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
                .child(trapped),
        )
        .into_any_element()
}

/// Draws the scrim and the centred card, trapping focus and the keyboard.
pub(super) fn modal<F: 'static>(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<F>,
    on_key: KeyHandler<F>,
) -> AnyElement {
    let colors = theme.colors;
    let id = parts.id;
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(parts.width))
        .max_h(px(parts.max_height))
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
                        .font_weight(gpui_kit::FontWeight(600.0))
                        .child(parts.title),
                )
                .children(parts.description.map(|description| {
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description)
                })),
        )
        .child(
            div()
                .id("command-library-dialog-body")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .gap(px(14.0))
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
            on_key(this, event, window, cx);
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

/// A form field's caption above its control.
pub(super) fn caption(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(gpui_kit::FontWeight(500.0))
        .text_color(hsla(theme.colors.foreground, 1.0))
        .child(text)
}

/// A validation message under the field it belongs to.
pub(super) fn field_error(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}

/// A muted hint under a field.
pub(super) fn hint(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// A single-line field over a caller-created input state.
pub(super) fn text_field(
    state: &Entity<gpui_kit::component::input::InputState>,
    theme: Theme,
    height: f32,
) -> Div {
    div().w_full().child(input(
        state,
        InputOptions {
            theme: Some(theme),
            height,
            ..InputOptions::default()
        },
    ))
}

/// A multi-line field over a caller-created textarea state.
pub(super) fn textarea_field(state: &Entity<TextareaState>, theme: Theme, height: f32) -> Div {
    let colors = theme.colors;
    div()
        .h(px(height))
        .w_full()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.input, 1.0))
        .bg(hsla(
            colors.input,
            if theme.uses_dark_variant() { 0.3 } else { 0.0 },
        ))
        .child(
            Textarea::new(state)
                .appearance(false)
                .bordered(false)
                .size_full()
                .p(px(8.0))
                .text_size(px(12.0))
                .text_color(hsla(colors.foreground, 1.0)),
        )
}
