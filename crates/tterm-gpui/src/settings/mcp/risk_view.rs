//! The shared destructive confirmation dialog and the MCP risk prompt.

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

type DialogAction = fn(&mut McpSetting, &mut Context<McpSetting>);

/// Everything one confirmation dialog shows and the actions it runs.
pub(super) struct ConfirmationSpec {
    pub(super) dialog_id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) cancel_id: &'static str,
    pub(super) confirm_id: &'static str,
    pub(super) scroll_id: &'static str,
    pub(super) body_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) cancel_label: String,
    pub(super) confirm_label: String,
    pub(super) confirm_variant: Variant,
    pub(super) on_cancel: DialogAction,
    pub(super) on_confirm: DialogAction,
}

pub(super) fn render(
    page: &mut McpSetting,
    window: &Window,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let spec = ConfirmationSpec {
        dialog_id: RISK_DIALOG_ID,
        trap_id: RISK_TRAP_ID,
        cancel_id: RISK_CANCEL_ID,
        confirm_id: RISK_CONFIRM_ID,
        scroll_id: "settings-mcp-risk-body-scroll",
        body_id: "settings-mcp-risk-body",
        title: page.text(cx, keys::mcp::RISK_TITLE),
        description: page.text(cx, keys::mcp::RISK_DESCRIPTION),
        cancel_label: page.text(cx, keys::mcp::RISK_CANCEL),
        confirm_label: page.text(cx, keys::mcp::RISK_CONFIRM),
        confirm_variant: Variant::Default,
        on_cancel: McpSetting::cancel_risk,
        on_confirm: McpSetting::confirm_enable,
    };
    render_confirmation(page, window, spec, cx)
}

/// Renders one centred confirmation over a scrim, dismissing on Escape or a
/// click outside the card.
pub(super) fn render_confirmation(
    page: &mut McpSetting,
    window: &Window,
    spec: ConfirmationSpec,
    cx: &mut Context<McpSetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let colors = theme.colors;
    let ConfirmationSpec {
        dialog_id,
        trap_id,
        cancel_id,
        confirm_id,
        scroll_id,
        body_id,
        title,
        description,
        cancel_label,
        confirm_label,
        confirm_variant,
        on_cancel,
        on_confirm,
    } = spec;
    let cancel = button(
        cancel_id,
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || cancel_id.to_string())
    .role(Role::Button)
    .aria_label(cancel_label)
    .on_click(cx.listener(move |this, _, _, cx| on_cancel(this, cx)));
    let confirm = button(
        confirm_id,
        confirm_label.clone(),
        confirm_variant,
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(move || confirm_id.to_string())
    .role(Role::Button)
    .aria_label(confirm_label)
    .on_click(cx.listener(move |this, _, _, cx| on_confirm(this, cx)));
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
        .id(dialog_id)
        .debug_selector(move || dialog_id.to_string())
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
            scroll_id,
            div()
                .id(body_id)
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
    let trapped = card.focus_trap(trap_id, &page.focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| on_cancel(this, cx)),
        )
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key.as_str() == "escape" {
                window.prevent_default();
                cx.stop_propagation();
                on_cancel(this, cx);
            }
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}
