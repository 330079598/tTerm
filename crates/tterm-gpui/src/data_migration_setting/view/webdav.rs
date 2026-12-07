use super::common::*;
use super::*;
use crate::data_migration_setting::webdav_form::{
    confirmation_disabled, is_insecure_url, server_actions_disabled, webdav_location,
};
use crate::data_migration_setting::{
    BusyAction, PendingConfirmation, WEBDAV_ENCRYPTION_ID, WEBDAV_INSECURE_URL_ID,
    WEBDAV_LAST_BACKUP_ID, WEBDAV_LAST_FAILED_ID, WEBDAV_LOCATION_ID, WEBDAV_RETENTION_HINT_ID,
    WEBDAV_TOGGLE_PASSWORD_BUTTON_ID,
};
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use tterm_ui::components::button::{ButtonSize, ButtonState, button};
use tterm_ui::components::icons::{EYE, EYE_OFF, INFO, TRIANGLE_ALERT, icon};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

impl DataMigrationSetting {
    pub(super) fn webdav_view(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let configured = self
            .webdav
            .as_ref()
            .is_some_and(|status| !status.settings.url.trim().is_empty() && status.has_password);
        let mut view = div()
            .id(WEBDAV_VIEW_ID)
            .debug_selector(|| WEBDAV_VIEW_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(self.confirmation_card(cx))
            .child(self.webdav_server_card(cx));
        if configured {
            view = view.child(self.sync_card(cx));
        }
        view.child(self.remote_backups_card(cx))
    }

    fn webdav_server_card(&mut self, cx: &mut Context<Self>) -> Div {
        let title = self.text(cx, keys::DATA_MIGRATION_WEBDAV_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_WEBDAV_DESCRIPTION);
        let mut card = card(self.theme)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(card_heading(self.theme, title, description))
            .children(self.vault_banner(cx));
        if self.inputs.is_none() {
            return card.child(loading_text(self.theme));
        }
        card = card
            .child(self.webdav_server_fields(cx))
            .child(self.webdav_encryption_alert(cx))
            .child(self.webdav_backup_options(cx))
            .child(self.webdav_categories(cx));
        if let Some(status) = self.webdav_status_line(cx) {
            card = card.child(status);
        }
        card.child(self.webdav_actions(cx))
    }

    /// The server URL, its warning and location preview, and the account.
    fn webdav_server_fields(&mut self, cx: &mut Context<Self>) -> Div {
        let Some((url, username, password, remote_directory)) =
            self.inputs.as_ref().map(|inputs| {
                (
                    inputs.webdav_url.clone(),
                    inputs.webdav_username.clone(),
                    inputs.webdav_password.clone(),
                    inputs.webdav_remote_directory.clone(),
                )
            })
        else {
            return div();
        };
        let busy = self.busy.is_some();
        let url_value = url.read(cx).value().to_string();
        let directory_value = remote_directory.read(cx).value().to_string();
        let mut fields = div().flex().flex_col().gap(px(10.0));
        fields = fields.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(label(
                    self.theme,
                    self.text(cx, keys::DATA_MIGRATION_WEBDAV_URL),
                ))
                .child(text_input(self.theme, &url, busy))
                .child(hint(
                    self.theme,
                    self.text(cx, keys::DATA_MIGRATION_WEBDAV_URL_HINT),
                )),
        );
        if is_insecure_url(&url_value) {
            fields = fields.child(self.webdav_alert(
                WEBDAV_INSECURE_URL_ID,
                TRIANGLE_ALERT,
                None,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_INSECURE_URL),
                false,
            ));
        }
        let mut account = div().grid().grid_cols(2).gap(px(10.0));
        account = account.child(field(
            self.theme,
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_USERNAME),
            text_input(self.theme, &username, busy),
        ));
        account = account.child(self.webdav_password_field(&password, busy, cx));
        fields = fields.child(account);
        let mut directory = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(label(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_REMOTE_DIRECTORY),
            ))
            .child(text_input(self.theme, &remote_directory, busy));
        if let Some(location) = webdav_location(&url_value, &directory_value) {
            directory = directory.child(
                div()
                    .id(WEBDAV_LOCATION_ID)
                    .debug_selector(|| WEBDAV_LOCATION_ID.to_string())
                    .child(hint(
                        self.theme,
                        self.translated(
                            cx,
                            keys::DATA_MIGRATION_WEBDAV_LOCATION_PREVIEW,
                            &[("location", ArgumentValue::Text(&location))],
                        ),
                    )),
            );
        }
        fields.child(directory)
    }

    /// The password field with the reveal control shared by every secret on
    /// the card.
    fn webdav_password_field(
        &self,
        state: &Entity<InputState>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let muted = hsla(colors.muted_foreground, 1.0);
        let toggle = button(
            WEBDAV_TOGGLE_PASSWORD_BUTTON_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: busy,
                ..ButtonState::default()
            },
            self.theme,
        )
        .text_color(muted)
        .aria_label(self.text(cx, keys::DATA_MIGRATION_TOGGLE_PASSWORD))
        .child(icon(
            if self.webdav_passwords_visible {
                EYE_OFF
            } else {
                EYE
            },
            muted,
            16.0,
        ));
        let toggle = if busy {
            toggle
        } else {
            toggle.on_click(
                cx.listener(|this, _, window, cx| this.toggle_webdav_passwords(window, cx)),
            )
        };
        let label_text = self.text(cx, keys::DATA_MIGRATION_WEBDAV_PASSWORD);
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(label(self.theme, label_text))
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(input(
                        state,
                        InputOptions {
                            theme: Some(self.theme),
                            disabled: busy,
                            padding_right: 36.0,
                            ..InputOptions::default()
                        },
                    ))
                    .child(div().absolute().right(px(4.0)).top(px(2.0)).child(toggle)),
            )
    }

    fn webdav_encryption_alert(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        self.webdav_alert(
            WEBDAV_ENCRYPTION_ID,
            INFO,
            Some(self.text(cx, keys::DATA_MIGRATION_WEBDAV_ENCRYPTION_TITLE)),
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_ENCRYPTION_DESCRIPTION),
            false,
        )
    }

    /// The encryption passwords, schedule and categories of the backup.
    fn webdav_backup_options(&mut self, cx: &mut Context<Self>) -> Div {
        let Some((backup_password, confirmation, retention)) = self.inputs.as_ref().map(|inputs| {
            (
                inputs.webdav_backup_password.clone(),
                inputs.webdav_confirm_password.clone(),
                inputs.webdav_retention.clone(),
            )
        }) else {
            return div();
        };
        let busy = self.busy.is_some();
        let backup_value = backup_password.read(cx).value().to_string();
        let mut options = div().flex().flex_col().gap(px(10.0));
        let mut passwords = div().grid().grid_cols(2).gap(px(10.0));
        passwords = passwords.child(field(
            self.theme,
            self.text(cx, keys::DATA_MIGRATION_BACKUP_PASSWORD),
            text_input(self.theme, &backup_password, busy),
        ));
        passwords = passwords.child(field(
            self.theme,
            self.text(cx, keys::DATA_MIGRATION_CONFIRM_PASSWORD),
            text_input(
                self.theme,
                &confirmation,
                confirmation_disabled(busy, &backup_value),
            ),
        ));
        options = options.child(passwords);
        let frequency = self
            .webdav
            .as_ref()
            .map(|status| status.settings.frequency.clone())
            .unwrap_or_else(|| "off".to_string());
        let frequency_labels = [
            ("off", self.text(cx, keys::DATA_MIGRATION_FREQUENCY_OFF)),
            ("daily", self.text(cx, keys::DATA_MIGRATION_FREQUENCY_DAILY)),
            (
                "weekly",
                self.text(cx, keys::DATA_MIGRATION_FREQUENCY_WEEKLY),
            ),
        ];
        let current_label = frequency_labels
            .iter()
            .find(|(value, _)| *value == frequency)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| self.text(cx, keys::DATA_MIGRATION_FREQUENCY_OFF));
        let frequency_picker =
            Button::new(crate::data_migration_setting::WEBDAV_FREQUENCY_SELECT_ID)
                .debug_selector(|| {
                    crate::data_migration_setting::WEBDAV_FREQUENCY_SELECT_ID.to_string()
                })
                .outline()
                .w_full()
                .justify_between()
                .label(current_label.clone())
                .accessibility_label(current_label)
                .dropdown_caret(true)
                .disabled(busy);
        let frequency_picker: AnyElement = if busy {
            frequency_picker.into_any_element()
        } else {
            let selected = frequency.clone();
            let owner = cx.entity().downgrade();
            frequency_picker
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, label) in frequency_labels.iter() {
                        let value = *value;
                        let label = label.clone();
                        let owner = owner.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label)
                                .checked(value == selected)
                                .on_click(move |_, _, app| {
                                    let _ = owner.update(app, |this, cx| {
                                        this.set_webdav_frequency(value, cx)
                                    });
                                }),
                        );
                    }
                    menu
                })
                .into_any_element()
        };
        let mut schedule = div().grid().grid_cols(2).gap(px(10.0));
        schedule = schedule
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_AUTOMATIC_FREQUENCY),
                frequency_picker,
            ))
            .child(field(
                self.theme,
                self.text(cx, keys::DATA_MIGRATION_RETENTION_COUNT),
                text_input(self.theme, &retention, busy),
            ));
        options = options.child(schedule);
        let device = self
            .webdav
            .as_ref()
            .map(|status| status.device_name.clone())
            .unwrap_or_default();
        let retention_hint = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_RETENTION_HINT,
            &[("device", ArgumentValue::Text(&device))],
        );
        options.child(
            div()
                .id(WEBDAV_RETENTION_HINT_ID)
                .debug_selector(|| WEBDAV_RETENTION_HINT_ID.to_string())
                .child(hint(self.theme, retention_hint)),
        )
    }

    fn webdav_categories(&mut self, cx: &mut Context<Self>) -> Div {
        let mut categories = div().grid().grid_cols(2).gap(px(6.0));
        for category in BackupCategory::ALL {
            let checked = self
                .webdav
                .as_ref()
                .is_some_and(|status| category.value(&status.settings.selection));
            let label = self.text(cx, category.label_key());
            categories = categories.child(category_chip(
                self.theme,
                format!("settings-data-migration-webdav-{category:?}"),
                label,
                checked,
                self.busy.is_some(),
                cx,
                move |this, _, cx| this.toggle_webdav_category(category, cx),
            ));
        }
        categories
    }

    /// The last upload time, or why the last upload failed.
    fn webdav_status_line(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let status = self.webdav.as_ref()?;
        let last_error = status
            .settings
            .last_error
            .clone()
            .filter(|error| !error.is_empty());
        let last_backup_at = status.settings.last_backup_at;
        if let Some(error) = last_error {
            return Some(self.webdav_alert(
                WEBDAV_LAST_FAILED_ID,
                TRIANGLE_ALERT,
                Some(self.text(cx, keys::DATA_MIGRATION_WEBDAV_LAST_FAILED)),
                error,
                true,
            ));
        }
        let time = format_timestamp(last_backup_at?);
        Some(
            div()
                .id(WEBDAV_LAST_BACKUP_ID)
                .debug_selector(|| WEBDAV_LAST_BACKUP_ID.to_string())
                .child(hint(
                    self.theme,
                    self.translated(
                        cx,
                        keys::DATA_MIGRATION_WEBDAV_LAST_BACKUP_AT,
                        &[("time", ArgumentValue::Text(&time))],
                    ),
                )),
        )
    }

    fn webdav_actions(&self, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let server_disabled = match self.inputs.as_ref() {
            Some(inputs) => server_actions_disabled(busy, &inputs.webdav_url.read(cx).value()),
            None => true,
        };
        let configured = self
            .webdav
            .as_ref()
            .is_some_and(|status| !status.settings.url.trim().is_empty() && status.has_password);
        let test_label = if self.busy == Some(BusyAction::TestWebDav) {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_TESTING)
        } else {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_TEST)
        };
        let upload_label = if self.busy == Some(BusyAction::UploadWebDav) {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_UPLOADING)
        } else {
            self.text(cx, keys::DATA_MIGRATION_WEBDAV_UPLOAD)
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(action_button(
                self.theme,
                WEBDAV_SAVE_BUTTON_ID,
                self.text(cx, keys::COMMON_SAVE),
                Variant::Default,
                busy,
                cx,
                |this, window, cx| this.save_webdav(window, cx),
            ))
            .child(action_button(
                self.theme,
                WEBDAV_TEST_BUTTON_ID,
                test_label,
                Variant::Outline,
                server_disabled,
                cx,
                |this, window, cx| this.test_webdav(window, cx),
            ))
            .child(action_button(
                self.theme,
                WEBDAV_UPLOAD_BUTTON_ID,
                upload_label,
                Variant::Outline,
                server_disabled,
                cx,
                |this, window, cx| this.upload_webdav(window, cx),
            ));
        if configured {
            actions = actions.child(
                action_button(
                    self.theme,
                    "settings-data-migration-webdav-clear",
                    self.text(cx, keys::DATA_MIGRATION_WEBDAV_CLEAR),
                    Variant::Ghost,
                    busy,
                    cx,
                    |this, _, cx| this.request_confirmation(PendingConfirmation::ClearWebDav, cx),
                )
                .text_color(hsla(self.theme.colors.destructive, 1.0))
                .ml_auto(),
            );
        }
        actions
    }

    fn webdav_alert(
        &self,
        id: &'static str,
        icon_data: &'static [u8],
        title: Option<String>,
        description: String,
        destructive: bool,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let accent = if destructive {
            colors.destructive
        } else {
            colors.warning
        };
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .p(px(10.0))
            .flex()
            .items_start()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(accent, 0.4))
            .bg(hsla(accent, 0.1))
            .role(Role::Alert)
            .child(icon(icon_data, hsla(accent, 1.0), 16.0))
            .child(
                div()
                    .flex()
                    .min_w(px(0.0))
                    .flex_1()
                    .flex_col()
                    .gap(px(2.0))
                    .children(title.map(|title| {
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .font_weight(FontWeight(600.0))
                            .child(title)
                    }))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(description),
                    ),
            )
    }
}
