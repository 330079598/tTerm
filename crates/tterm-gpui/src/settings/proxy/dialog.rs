//! The modal shell shared by the proxy editor and the delete confirmation.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    Role, Stateful, Window, div, px,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::ProxySetting;

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
const CARD_WIDTH: f32 = 512.0;
/// The confirmation width Tauri's `sm:max-w-md` resolves to.
const CONFIRM_CARD_WIDTH: f32 = 448.0;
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

/// One confirmation's title, description and footer.
pub(super) struct ConfirmParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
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
    let ModalParts {
        id,
        trap_id,
        title,
        description,
        body,
        footer,
        focus,
    } = parts;
    let header = dialog_header(theme, title, description, false);
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h(px(CARD_MAX_HEIGHT))
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, false))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .child(header)
        .child(ScrollContainer::with_vertical_scrollbar(
            format!("{id}-body-scroll"),
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .min_h(px(0.0))
                .flex_1()
                .id(format!("{id}-body"))
                .child(body),
        ))
        .child(div().flex().justify_end().gap(px(8.0)).child(footer));
    let trapped = card.focus_trap(trap_id, focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

/// Draws a borderless destructive confirmation with no body wrapper.
pub(super) fn confirm_modal(
    theme: Theme,
    parts: ConfirmParts<'_>,
    close_label: String,
    cx: &mut Context<ProxySetting>,
    on_key: fn(&mut ProxySetting, &KeyDownEvent, &mut Window, &mut Context<ProxySetting>),
    on_close: fn(&mut ProxySetting, &mut Window, &mut Context<ProxySetting>),
) -> AnyElement {
    let ConfirmParts {
        id,
        trap_id,
        title,
        description,
        footer,
        focus,
    } = parts;
    let header = dialog_header(theme, title, description, true);
    let close_id = format!("{id}-close");
    let close = close_button(
        theme,
        close_id,
        close_label,
        cx.listener(move |this, _, window, cx| on_close(this, window, cx)),
    );
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CONFIRM_CARD_WIDTH))
        .max_w_full()
        .max_h_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, true))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(div().flex().justify_end().gap(px(8.0)).child(footer))
        .child(close);
    let trapped = card.focus_trap(trap_id, focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| on_close(this, window, cx)),
        )
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

fn dialog_header(theme: Theme, title: String, description: String, destructive: bool) -> Div {
    let colors = theme.colors;
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(FontWeight(600.0));
    if destructive {
        title_row = title_row.child(
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        );
    }
    let mut header = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(title_row.child(title));
    if !description.is_empty() {
        header = header.child(description_block(theme, description));
    }
    header
}

fn description_block(theme: Theme, description: String) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    block
}

fn close_button(
    theme: Theme,
    id: String,
    label: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .p(px(4.0))
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .hover(move |style| style.opacity(1.0).bg(modal_close_hover(theme)))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .on_click(on_click)
        .action_icon(X, hsla(colors.foreground, 1.0), 16.0)
}
