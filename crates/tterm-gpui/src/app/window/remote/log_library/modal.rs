//! The library's window-level card, its header, and the delete confirmation.
//!
//! The list and the text pane live next to this file; this module owns the
//! scrim, the title and the buttons that belong to neither.

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, MouseButton, Role, SharedString, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{LOG_LINES, ROTATE_CCW, TRIANGLE_ALERT, X, icon};
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground,
    modal_panel_size, modal_scrim, modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::data::format_size;
use super::model::LogConfirm;
use super::{
    CLOSE_ID, CONFIRM_ACCEPT_ID, CONFIRM_CANCEL_ID, CONFIRM_CARD_ID, CONFIRM_ID, DIALOG_ID,
    LogLibrary, REFRESH_ID, TRAP_ID, list_pane, text_pane,
};

/// The list column's width, as the WebView's `w-80` resolves to.
const LIST_WIDTH: f32 = 320.0;

/// The list column's width inside a card of `width`.
pub(super) fn list_width(width: gpui_kit::Pixels) -> f32 {
    (f32::from(width) * 0.30)
        .clamp(200.0, LIST_WIDTH)
        .min(f32::from(width) * 0.45)
}

/// The library card: header, list and text pane.
pub(super) fn card(
    library: &mut LogLibrary,
    window: &mut Window,
    cx: &mut Context<LogLibrary>,
) -> AnyElement {
    let theme = library.theme;
    let (width, height) = modal_panel_size(window.viewport_size(), 1240.0, 860.0, 24.0);
    let list_width = list_width(width);
    let list = list_pane::render(library, window, cx);
    let text = text_pane::render(library, window, cx);
    let body = div()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(list_width))
                .flex_none()
                .min_h(px(0.0))
                .border_r(px(1.0))
                .border_color(hsla(theme.colors.border, 0.8))
                .child(list),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .child(text),
        );
    let card = div()
        .id(DIALOG_ID)
        .debug_selector(|| DIALOG_ID.to_string())
        .role(Role::Dialog)
        .flex()
        .flex_col()
        .w(width)
        .h(height)
        .overflow_hidden()
        .rounded(px(10.0))
        .border(px(1.0))
        .border_color(modal_border(theme, false))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .occlude()
        .child(header(library, cx))
        .child(body);
    card.focus_trap(TRAP_ID, &library.focus).into_any_element()
}

/// The title, description, Refresh and Close.
fn header(library: &LogLibrary, cx: &mut Context<LogLibrary>) -> Div {
    let theme = library.theme;
    let title = library.text(cx, keys::log_library::TITLE);
    let description = library.text(cx, keys::log_library::DESCRIPTION);
    let refresh = library.text(cx, keys::log_library::REFRESH);
    let close = library.text(cx, keys::log_library::CLOSE);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_b(px(1.0))
        .border_color(hsla(theme.colors.border, 0.8))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .min_w(px(0.0))
                .child(icon(
                    LOG_LINES,
                    hsla(theme.colors.muted_foreground, 1.0),
                    16.0,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .line_height(px(20.0))
                                .font_weight(gpui_kit::FontWeight(600.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(labeled_button(
                    REFRESH_ID,
                    refresh,
                    Some(ROTATE_CCW),
                    Variant::Outline,
                    theme,
                    cx,
                    |library, _, cx| library.refresh(cx),
                ))
                .child(icon_button(
                    CLOSE_ID,
                    close,
                    X,
                    Variant::Ghost,
                    theme,
                    cx,
                    |library, window, cx| library.close(window, cx),
                )),
        )
}

/// One header button with a leading icon and a visible label.
fn labeled_button(
    id: &'static str,
    label: String,
    leading: Option<&'static [u8]>,
    variant: Variant,
    theme: tterm_ui::tokens::theme::Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut Window, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    let mut view = button(
        id,
        "",
        variant,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(SharedString::from(label.clone()))
    .on_click(cx.listener(move |library, _, window, cx| on_click(library, window, cx)));
    if let Some(leading) = leading {
        view = view.action_icon(leading, button_icon_color(variant, theme), 14.0);
    }
    view.child(label)
}

/// One icon-only header button whose label is its accessible name.
fn icon_button(
    id: &'static str,
    label: String,
    leading: &'static [u8],
    variant: Variant,
    theme: tterm_ui::tokens::theme::Theme,
    cx: &mut Context<LogLibrary>,
    on_click: impl Fn(&mut LogLibrary, &mut Window, &mut Context<LogLibrary>) + 'static,
) -> Stateful<Div> {
    button(
        id,
        "",
        variant,
        ButtonSize::IconSm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(SharedString::from(label))
    .on_click(cx.listener(move |library, _, window, cx| on_click(library, window, cx)))
    .action_icon(leading, button_icon_color(variant, theme), 14.0)
}

/// The colour an icon draws in for a button variant.
fn button_icon_color(variant: Variant, theme: tterm_ui::tokens::theme::Theme) -> gpui_kit::Hsla {
    let colors = theme.colors;
    hsla(
        if variant == Variant::Default {
            colors.primary_foreground
        } else {
            colors.foreground
        },
        1.0,
    )
}

/// The delete confirmation above the card, while one is open.
pub(super) fn confirm(
    library: &mut LogLibrary,
    cx: &mut Context<LogLibrary>,
) -> Option<AnyElement> {
    let confirm = library.confirm.clone()?;
    let theme = library.theme;
    let local = library.text(cx, keys::log_library::LOCAL);
    let (title, description) = match confirm {
        LogConfirm::Delete(entry) => {
            let name = entry.title(&local);
            let title = library.text(cx, keys::log_library::DELETE_TITLE);
            let description = library.text_args(
                cx,
                keys::log_library::DELETE_DESCRIPTION,
                &[("name", ArgumentValue::Text(&name))],
            );
            (title, description)
        }
        LogConfirm::DeleteMany(entries) => {
            let count = entries.len();
            let total: u64 = entries
                .iter()
                .map(|entry| entry.size_bytes())
                .fold(0, u64::saturating_add);
            let size = format_size(total);
            let title = library.text_count(cx, keys::log_library::DELETE_MANY_TITLE, count, &[]);
            let description = library.text_args(
                cx,
                keys::log_library::DELETE_MANY_DESCRIPTION,
                &[("size", ArgumentValue::Text(&size))],
            );
            (title, description)
        }
    };
    let cancel = library.text(cx, keys::log_library::CANCEL);
    let delete = library.text(cx, keys::log_library::DELETE);
    let close_label = library.text(cx, keys::COMMON_CLOSE);
    let deleting = library.deleting;
    let buttons = confirm_buttons(library, &cancel, &delete, deleting, cx);
    let close = confirm_close_button(theme, close_label, cx);
    let card = div()
        .id(CONFIRM_CARD_ID)
        .debug_selector(|| CONFIRM_CARD_ID.to_string())
        .role(Role::AlertDialog)
        .relative()
        .w(px(448.0))
        .max_w_full()
        .min_w_0()
        .max_h_full()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .p(px(24.0))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, true))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(confirm_header(theme, title, description))
        .child(buttons)
        .child(close);
    Some(
        div()
            .id(CONFIRM_ID)
            .debug_selector(|| CONFIRM_ID.to_string())
            .absolute()
            .inset_0()
            .bg(modal_scrim(theme))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|library, _, _, cx| library.cancel_delete(cx)),
            )
            .child(modal_viewport_frame(card))
            .into_any_element(),
    )
}

/// The confirmation's warning title and multiline description.
fn confirm_header(theme: Theme, title: String, description: String) -> Div {
    let colors = theme.colors;
    let title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(gpui_kit::FontWeight(600.0))
        .child(
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        )
        .child(title);
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(title_row)
        .child(block)
}

/// The Cancel and Delete buttons of the confirmation.
fn confirm_buttons(
    library: &LogLibrary,
    cancel: &str,
    delete: &str,
    deleting: bool,
    cx: &mut Context<LogLibrary>,
) -> Div {
    let theme = library.theme;
    let state = ButtonState {
        disabled: deleting,
        ..ButtonState::default()
    };
    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(
            button(
                CONFIRM_CANCEL_ID,
                cancel.to_owned(),
                Variant::Outline,
                ButtonSize::Default,
                state,
                theme,
            )
            .debug_selector(|| CONFIRM_CANCEL_ID.to_string())
            .role(Role::Button)
            .aria_label(SharedString::from(cancel.to_owned()))
            .on_click(cx.listener(|library, _, _, cx| library.cancel_delete(cx))),
        )
        .child(
            button(
                CONFIRM_ACCEPT_ID,
                delete.to_owned(),
                Variant::Destructive,
                ButtonSize::Default,
                state,
                theme,
            )
            .debug_selector(|| CONFIRM_ACCEPT_ID.to_string())
            .role(Role::Button)
            .aria_label(SharedString::from(delete.to_owned()))
            .on_click(cx.listener(|library, _, _, cx| library.confirm_delete(cx))),
        )
}

/// The confirmation's top-right close button.
fn confirm_close_button(
    theme: Theme,
    label: String,
    cx: &mut Context<LogLibrary>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let hover = modal_close_hover(theme);
    let icon_color = hsla(colors.foreground, 1.0);
    let aria = label.clone();
    let tooltip = label;
    div()
        .id("log-library-confirm-close")
        .debug_selector(|| "log-library-confirm-close".to_string())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .hover(move |style| style.opacity(1.0).bg(hover))
        .role(Role::Button)
        .aria_label(aria)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(cx.listener(|library, _, _, cx| library.cancel_delete(cx)))
        .action_icon(X, icon_color, 16.0)
}
