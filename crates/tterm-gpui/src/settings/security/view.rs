//! The security panel: every saved-password card, the key vault and the
//! trusted hosts, in the order the reference settings tab shows them.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::Variant;
use tterm_ui::tokens::gpui::hsla;

use super::state::SecurityNotice;
use super::view_common::action_button;
use super::{
    PAGE_ID, SECURITY_NOTICE_DISMISS_ID, SECURITY_NOTICE_ID, SecuritySetting, known_hosts_view,
    saved_secrets_view, ssh_keys_view, vault_cards, vault_forms, vault_unlock,
};

pub(super) fn render(
    page: &mut SecuritySetting,
    window: &mut Window,
    cx: &mut Context<SecuritySetting>,
) -> AnyElement {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::security::SIDEBAR);
    let description = page.text(cx, keys::security::VAULT_DESCRIPTION);
    let mut panel = div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
        // The page root owns the keyboard whenever no field does, so a closed
        // dialog and a search result both return keys here.
        .track_focus(&page.focus)
        .flex()
        .flex_col()
        .gap(px(16.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(18.0))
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
        .child(vault_cards::secret_storage_section(page, cx));
    if let Some(notice) = page.state.notice.clone() {
        panel = panel.child(notice_banner(page, notice, cx));
    }
    if !page.state.status.keyring_available {
        panel = panel.child(vault_cards::keyring_alert(page, cx));
    }
    if page.state.choosing_password_mode {
        panel = panel.child(vault_cards::choose_password_card(page, window, cx));
    }
    if let Some(unlock) = vault_unlock::unlock_card(page, window, cx) {
        panel = panel.child(unlock);
    }
    if page.state.system_unlock_failed() {
        panel = panel.child(vault_unlock::system_unlock_failed_card(page, cx));
    }
    let mode = page.state.storage_mode().to_string();
    let has_master_password = page.state.status.has_master_password;
    let show_master = page.state.show_master_password_card();
    if show_master && mode == "password" {
        panel = panel.child(vault_forms::lock_card(page, cx));
    }
    if show_master && (has_master_password || mode == "system") {
        panel = panel.child(vault_forms::master_password_card(page, window, cx));
    }
    if mode == "password" && has_master_password && !page.state.status.migration_pending {
        panel = panel.child(vault_forms::startup_prompt_card(page, cx));
    }
    if let Some(error) = page.state.error.clone() {
        panel = panel.child(vault_unlock::vault_error_alert(page, &error, cx));
    }
    panel
        .child(saved_secrets_view::render(page, cx))
        .child(ssh_keys_view::render(page, cx))
        .child(known_hosts_view::render(page, cx))
        .into_any_element()
}

/// The green banner confirming the last action, with a button to dismiss it.
fn notice_banner(
    page: &mut SecuritySetting,
    notice: SecurityNotice,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let dismiss_label = page.text(cx, keys::COMMON_CLOSE);
    let mut details = div()
        .flex()
        .min_w(px(0.0))
        .flex_1()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(600.0))
                .child(notice.title),
        );
    if let Some(description) = notice.description {
        details = details.child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .child(description),
        );
    }
    div()
        .id(SECURITY_NOTICE_ID)
        .debug_selector(|| SECURITY_NOTICE_ID.to_string())
        .p(px(10.0))
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.success, 0.5))
        .bg(hsla(colors.success, 0.1))
        .text_color(tterm_ui::tinted_status_foreground(
            theme,
            colors.success,
            colors.success_foreground,
        ))
        .child(details)
        .child(action_button(
            theme,
            SECURITY_NOTICE_DISMISS_ID.to_string(),
            dismiss_label,
            Variant::Ghost,
            false,
            cx,
            |this, _, cx| this.dismiss_notice(cx),
        ))
}
