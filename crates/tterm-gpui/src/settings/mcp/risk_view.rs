//! The one-time risk explanation shown before MCP is first turned on.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, KeyDownEvent, MouseButton, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_destructive_badge_bg, modal_foreground, modal_max_height, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame, modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use super::McpSetting;
use super::{RISK_CANCEL_ID, RISK_CONFIRM_ID, RISK_DIALOG_ID, RISK_TRAP_ID};

const DIALOG_WIDTH: f32 = 480.0;
const DIALOG_MAX_HEIGHT: f32 = 560.0;

pub(super) fn render(
    page: &mut McpSetting,
    window: &Window,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let colors = theme.colors;
    let title = page.text(cx, keys::mcp::RISK_TITLE);
    let description = page.text(cx, keys::mcp::RISK_DESCRIPTION);
    let confirm_label = page.text(cx, keys::mcp::RISK_CONFIRM);
    let cancel_label = page.text(cx, keys::mcp::RISK_CANCEL);
    let cancel = button(
        RISK_CANCEL_ID,
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| RISK_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel_label)
    .on_click(cx.listener(|this, _, _, cx| this.cancel_risk(cx)));
    let confirm = button(
        RISK_CONFIRM_ID,
        confirm_label.clone(),
        Variant::Default,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| RISK_CONFIRM_ID.to_string())
    .role(Role::Button)
    .aria_label(confirm_label)
    .on_click(cx.listener(|this, _, _, cx| this.confirm_enable(cx)));
    let header = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(18.0))
                .line_height(px(22.0))
                .font_weight(FontWeight(600.0))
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
                .child(title),
        )
        .child(
            div()
                .whitespace_normal()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        );
    let card = div()
        .id(RISK_DIALOG_ID)
        .debug_selector(|| RISK_DIALOG_ID.to_string())
        .relative()
        .w(modal_width(window.viewport_size(), DIALOG_WIDTH))
        .max_w_full()
        .max_h(modal_max_height(window.viewport_size(), DIALOG_MAX_HEIGHT))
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
        .child(ScrollContainer::with_vertical_scrollbar(
            "settings-mcp-risk-body-scroll",
            div()
                .id("settings-mcp-risk-body")
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .flex_1()
                .child(header),
        ))
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .child(cancel)
                .child(confirm),
        );
    let trapped = card.focus_trap(RISK_TRAP_ID, &page.focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| this.cancel_risk(cx)),
        )
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key.as_str() == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                this.cancel_risk(cx);
            }
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}
