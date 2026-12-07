use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::{
    AUTO_SAVE_BUTTON_ID, BACKUP_NOW_BUTTON_ID, BACKUP_VIEW_ID, BackupCategory, CONFIRMATION_ID,
    DataMigrationSetting, ERROR_ID, EXPORT_BUTTON_ID, HISTORY_VIEW_ID, IMPORT_BUTTON_ID,
    IMPORT_VIEW_ID, MigrationView, NOTICE_ID, PAGE_ID, SYNC_NOW_BUTTON_ID, SYNC_RESET_BUTTON_ID,
    SyncCategory, WEBDAV_SAVE_BUTTON_ID, WEBDAV_TEST_BUTTON_ID, WEBDAV_UPLOAD_BUTTON_ID,
    WEBDAV_VIEW_ID,
};

pub(super) fn render(
    page: &mut DataMigrationSetting,
    cx: &mut Context<DataMigrationSetting>,
) -> AnyElement {
    let colors = page.theme.colors;
    let title = page.text(cx, keys::DATA_MIGRATION_TITLE);
    let description = page.text(cx, keys::DATA_MIGRATION_DESCRIPTION);
    let verification = page.verification_card(cx);
    let body = match page.active_view {
        MigrationView::Backup => page.backup_view(cx).into_any_element(),
        MigrationView::WebDav => page.webdav_view(cx).into_any_element(),
        MigrationView::Import => page.import_view(cx).into_any_element(),
        MigrationView::History => page.history_view(cx).into_any_element(),
    };
    div()
        .id(PAGE_ID)
        .debug_selector(|| PAGE_ID.to_string())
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
        .child(page.view_tabs(cx))
        .children(page.notice(cx))
        .children(verification)
        .child(body)
        .into_any_element()
}

impl DataMigrationSetting {
    fn view_tabs(&mut self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let mut tabs = div().flex().flex_wrap().gap(px(4.0));
        for view in MigrationView::ALL {
            let selected = self.active_view == view;
            let label = self.text(cx, view.label_key());
            let id = view.id();
            tabs = tabs.child(
                div()
                    .id(id)
                    .debug_selector(move || id.to_string())
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_label(label.clone())
                    .text_size(px(12.0))
                    .font_weight(FontWeight(if selected { 600.0 } else { 400.0 }))
                    .text_color(hsla(
                        if selected {
                            colors.foreground
                        } else {
                            colors.muted_foreground
                        },
                        1.0,
                    ))
                    .when(selected, |tab| tab.bg(hsla(colors.muted, 1.0)))
                    .when(!selected, |tab| {
                        tab.hover(|style| style.bg(hsla(colors.muted, 0.6)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_view(view, window, cx);
                    }))
                    .child(label),
            );
        }
        tabs
    }

    fn notice(&mut self, _cx: &mut Context<Self>) -> Option<Div> {
        if self.error.is_none() && self.notice.is_none() {
            return None;
        }
        let colors = self.theme.colors;
        let mut messages = div().flex().flex_col().gap(px(8.0));
        if let Some(error) = &self.error {
            messages = messages.child(
                div()
                    .id(ERROR_ID)
                    .debug_selector(|| ERROR_ID.to_string())
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.destructive, 0.5))
                    .bg(hsla(colors.destructive, 0.1))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        if let Some(notice) = &self.notice {
            messages = messages.child(
                div()
                    .id(NOTICE_ID)
                    .debug_selector(|| NOTICE_ID.to_string())
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.success, 0.5))
                    .bg(hsla(colors.success, 0.1))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.success_foreground, 1.0))
                    .child(notice.clone()),
            );
        }
        Some(messages)
    }

    fn verification_card(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let method = self.pending_verification.as_ref()?.method;
        if method != super::VerificationMethod::MasterPassword {
            return None;
        }
        let input = self
            .inputs
            .as_ref()
            .map(|inputs| inputs.verification_password.clone())?;
        let colors = self.theme.colors;
        Some(
            card(self.theme)
                .id("settings-data-migration-verification")
                .border_color(hsla(colors.warning, 0.6))
                .bg(hsla(colors.warning, 0.08))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight(600.0))
                        .child(self.text(cx, keys::USER_VERIFICATION_TITLE)),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(self.text(cx, keys::USER_VERIFICATION_SENSITIVE_DESC)),
                )
                .child(field(
                    self.theme,
                    self.text(cx, keys::SECRET_STORAGE_MASTER_PASSWORD),
                    text_input(self.theme, &input, self.busy.is_some()),
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(6.0))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-verification-cancel",
                            self.text(cx, keys::COMMON_CANCEL),
                            Variant::Outline,
                            self.busy.is_some(),
                            cx,
                            |this, window, cx| this.cancel_verification(window, cx),
                        ))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-verification-submit",
                            self.text(cx, keys::USER_VERIFICATION_VERIFY),
                            Variant::Default,
                            self.busy.is_some() || input.read(cx).value().is_empty(),
                            cx,
                            |this, window, cx| this.submit_verification(window, cx),
                        )),
                ),
        )
    }
}

mod backup;
mod common;
mod history;
mod import;
mod sync;
mod vault;
mod webdav;
mod webdav_remote;

use self::common::*;

impl DataMigrationSetting {
    fn confirmation_card(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let message = self.confirmation_text(cx)?;
        let colors = self.theme.colors;
        Some(
            card(self.theme)
                .id(CONFIRMATION_ID)
                .debug_selector(|| CONFIRMATION_ID.to_string())
                .border_color(hsla(colors.warning, 0.6))
                .bg(hsla(colors.warning, 0.08))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(hsla(colors.warning_foreground, 1.0))
                        .child(message),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-confirm-cancel",
                            self.text(cx, keys::COMMON_CANCEL),
                            Variant::Outline,
                            false,
                            cx,
                            |this, _, cx| this.cancel_confirmation(cx),
                        ))
                        .child(action_button(
                            self.theme,
                            "settings-data-migration-confirm-ok",
                            self.text(cx, keys::COMMON_OK),
                            Variant::Destructive,
                            false,
                            cx,
                            |this, window, cx| this.confirm_pending(window, cx),
                        )),
                ),
        )
    }

    fn confirmation_text(&self, cx: &App) -> Option<String> {
        self.import_confirmation_text(cx)
            .or_else(|| self.history_confirmation_text(cx))
            .or_else(|| self.remote_confirmation_text(cx))
            .or_else(|| self.sync_confirmation_text(cx))
    }
}
