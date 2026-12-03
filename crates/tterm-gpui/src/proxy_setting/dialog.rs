//! The modal shell shared by the proxy editor and the delete confirmation.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Window, div, px};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::ProxySetting;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
const CARD_WIDTH: f32 = 512.0;
/// Taller dialogs scroll their body instead of growing past the window.
const CARD_MAX_HEIGHT: f32 = 560.0;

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

/// Draws the scrim and a centred card, trapping focus and keyboard shortcuts.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<ProxySetting>,
    on_key: fn(&mut ProxySetting, &KeyDownEvent, &mut Window, &mut Context<ProxySetting>),
) -> AnyElement {
    let colors = theme.colors;
    let id = parts.id;
    let title = parts.title;
    let description = parts.description;
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_h(px(CARD_MAX_HEIGHT))
        .overflow_y_scroll()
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
            div()
                .flex()
                .flex_col()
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
