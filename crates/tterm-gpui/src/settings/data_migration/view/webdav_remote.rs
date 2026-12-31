//! The card listing backups on the WebDAV server and the actions on each row.

use gpui_kit::{Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::backup::remote::RemoteBackupEntry;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::IconMotion;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{ARROW_DOWN, ROTATE_CCW, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::common::*;
use super::*;
use crate::settings::data_migration::{
    BusyAction, REMOTE_BACKUPS_CARD_ID, REMOTE_DELETE_PREFIX, REMOTE_DELETE_SELECTED_ID,
    REMOTE_DOWNLOAD_PREFIX, REMOTE_EMPTY_ID, REMOTE_LIST_ERROR_ID, REMOTE_LIST_ID,
    REMOTE_LOADING_ID, REMOTE_LOCKED_ID, REMOTE_REFRESH_ID, REMOTE_RESTORE_PREFIX,
    REMOTE_ROW_PREFIX, REMOTE_SELECT_ALL_ID, REMOTE_SELECT_PREFIX, REMOTE_UNCONFIGURED_ID,
    RemoteRowActionKind,
};

impl DataMigrationSetting {
    /// The server list card. It stays visible before WebDAV is configured so
    /// the page explains how to fill it.
    pub(super) fn remote_backups_card(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let configured = self
            .webdav
            .as_ref()
            .is_some_and(|status| !status.settings.url.trim().is_empty() && status.has_password);
        let busy = self.busy.is_some();
        let card = card(self.theme)
            .id(REMOTE_BACKUPS_CARD_ID)
            .debug_selector(|| REMOTE_BACKUPS_CARD_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.remote_card_header(configured, busy, cx));
        if !configured {
            return card.child(remote_message(
                self.theme,
                REMOTE_UNCONFIGURED_ID,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_NOT_CONFIGURED),
            ));
        }
        if self.remote_vault_locked && self.remote_backups.is_none() {
            return card.child(remote_message(
                self.theme,
                REMOTE_LOCKED_ID,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_LOCKED_LIST),
            ));
        }
        if let Some(error) = self.remote_list_error.clone() {
            return card.child(
                div()
                    .id(REMOTE_LIST_ERROR_ID)
                    .debug_selector(|| REMOTE_LIST_ERROR_ID.to_string())
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(self.theme.colors.destructive, 1.0))
                    .child(error),
            );
        }
        let Some(entries) = self.remote_backups.as_ref() else {
            return card.child(remote_message(
                self.theme,
                REMOTE_LOADING_ID,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_LOADING),
            ));
        };
        if entries.is_empty() {
            return card.child(remote_message(
                self.theme,
                REMOTE_EMPTY_ID,
                self.text(cx, keys::DATA_MIGRATION_WEBDAV_EMPTY),
            ));
        }

        let selection_bar = self.remote_selection_bar(entries, busy, cx);
        let mut list = div()
            .id(REMOTE_LIST_ID)
            .debug_selector(|| REMOTE_LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .max_h(px(320.0));
        for entry in entries {
            list = list.child(self.remote_backup_row(entry, cx));
        }
        card.child(selection_bar).child(
            ScrollContainer::with_vertical_scrollbar("data-migration-webdav-list-scroll", list)
                .stop_scroll_propagation(),
        )
    }

    /// The card title, its description and the refresh button.
    fn remote_card_header(&self, configured: bool, busy: bool, cx: &mut Context<Self>) -> Div {
        let refresh_disabled = busy || !configured;
        let title = self.text(cx, keys::DATA_MIGRATION_WEBDAV_REMOTE_TITLE);
        let description = self.text(cx, keys::DATA_MIGRATION_WEBDAV_REMOTE_DESCRIPTION);
        let refresh_label = self.text(cx, keys::DATA_MIGRATION_WEBDAV_REFRESH);
        let refreshing = self.busy == Some(BusyAction::ListWebDav);
        let refresh = button(
            REMOTE_REFRESH_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: refresh_disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| REMOTE_REFRESH_ID.to_string())
        .role(Role::Button)
        .aria_label(refresh_label);
        let glyph = if refreshing {
            BackupIcon::Busy
        } else {
            BackupIcon::Refresh
        };
        let mut refresh = glyph.attach(refresh, self.theme, refresh_disabled);
        if !refresh_disabled {
            refresh = refresh
                .on_click(cx.listener(|this, _, window, cx| this.load_remote_backups(window, cx)));
        }
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .child(card_heading(self.theme, title, description))
            .child(refresh)
    }

    /// Select-all, the selected count of the visible rows and the count-aware
    /// delete action.
    fn remote_selection_bar(
        &self,
        entries: &[RemoteBackupEntry],
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        // Only rows on screen can be deleted, so the count and the button
        // ignore checked names the current listing no longer contains.
        let selected_count = entries
            .iter()
            .filter(|entry| self.remote_selection.contains(&entry.file_name))
            .count();
        let total = entries.len();
        let all_selected = self.all_remote_selected();
        let select_all_label = self.text(cx, keys::DATA_MIGRATION_WEBDAV_SELECT_ALL);
        let select_all = remote_checkbox(
            self.theme,
            REMOTE_SELECT_ALL_ID.to_string(),
            select_all_label,
            all_selected,
            busy,
            cx,
            |this, cx| {
                let checked = !this.all_remote_selected();
                this.toggle_all_remote_selection(checked, cx);
            },
        );
        let count_label = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_SELECTED_COUNT,
            &[
                ("selected", ArgumentValue::Number(selected_count as f64)),
                ("total", ArgumentValue::Number(total as f64)),
            ],
        );
        let delete_label = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_DELETE_SELECTED,
            &[("count", ArgumentValue::Number(selected_count as f64))],
        );
        let delete_disabled = busy || selected_count == 0;
        let destructive = hsla(self.theme.colors.destructive, 1.0);
        let mut delete_selected = button(
            REMOTE_DELETE_SELECTED_ID,
            "",
            Variant::Ghost,
            ButtonSize::Sm,
            ButtonState {
                disabled: delete_disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| REMOTE_DELETE_SELECTED_ID.to_string())
        .role(Role::Button)
        .aria_label(delete_label.clone())
        .text_color(destructive)
        .action_icon_if(!delete_disabled, X, destructive, 14.0)
        .child(delete_label);
        if !delete_disabled {
            delete_selected = delete_selected
                .on_click(cx.listener(|this, _, _, cx| this.request_delete_selected_remote(cx)));
        }
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(select_all)
                    .child(hint(self.theme, count_label)),
            )
            .child(delete_selected)
    }

    /// One listed backup with its checkbox and download, restore and delete
    /// actions.
    fn remote_backup_row(
        &self,
        entry: &RemoteBackupEntry,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let file_name = entry.file_name.clone();
        let row_id = format!("{REMOTE_ROW_PREFIX}{file_name}");
        let row_debug = row_id.clone();
        let detail = self.remote_row_detail(entry);
        div()
            .id(row_id)
            .debug_selector(move || row_debug.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .flex_1()
                    .child(self.remote_row_checkbox(&file_name, cx))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(self.remote_row_name(entry, cx))
                            .child(hint(self.theme, detail)),
                    ),
            )
            .child(self.remote_row_actions(&file_name, cx))
    }

    fn remote_row_checkbox(&self, file_name: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_SELECT_BACKUP,
            &[("name", ArgumentValue::Text(file_name))],
        );
        let select_name = file_name.to_string();
        let checked = self.remote_selection.contains(file_name);
        remote_checkbox(
            self.theme,
            format!("{REMOTE_SELECT_PREFIX}{file_name}"),
            label,
            checked,
            self.busy.is_some(),
            cx,
            move |this, cx| {
                let next = !this.remote_selection.contains(&select_name);
                this.toggle_remote_selection(&select_name, next, cx);
            },
        )
    }

    fn remote_row_name(&self, entry: &RemoteBackupEntry, cx: &mut Context<Self>) -> Div {
        let file_name = entry.file_name.clone();
        let mut name_line = div().flex().items_center().gap(px(6.0)).child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(FontWeight(500.0))
                .child(file_name.clone()),
        );
        let device = if entry.current_device {
            Some(self.text(cx, keys::DATA_MIGRATION_WEBDAV_THIS_DEVICE))
        } else {
            entry.device.clone().filter(|device| !device.is_empty())
        };
        if let Some(device) = device {
            name_line = name_line.child(remote_badge(
                self.theme,
                device,
                format!("{REMOTE_ROW_PREFIX}{file_name}-device"),
            ));
        }
        name_line
    }

    fn remote_row_detail(&self, entry: &RemoteBackupEntry) -> String {
        let size = format_size(entry.size_bytes);
        match entry
            .created_at
            .map(format_timestamp)
            .filter(|time| !time.is_empty())
        {
            Some(time) => format!("{time} · {size}"),
            None => size,
        }
    }

    /// Download, restore and delete, in the order the Tauri row shows them.
    fn remote_row_actions(&self, file_name: &str, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let download_name = file_name.to_string();
        let download_label = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_DOWNLOAD_BACKUP,
            &[("name", ArgumentValue::Text(file_name))],
        );
        let download_active = self.remote_row_action.as_ref().is_some_and(|action| {
            action.file_name == file_name && action.kind == RemoteRowActionKind::Download
        });
        let download = remote_icon_action(
            self.theme,
            format!("{REMOTE_DOWNLOAD_PREFIX}{file_name}"),
            download_label,
            if download_active {
                BackupIcon::Busy
            } else {
                BackupIcon::Download
            },
            busy,
            cx,
            move |this, window, cx| {
                this.choose_remote_download_or_unlock(download_name.clone(), window, cx);
            },
        );

        let restore_name = file_name.to_string();
        let restore_label = self.translated(
            cx,
            keys::DATA_MIGRATION_WEBDAV_RESTORE_BACKUP,
            &[("name", ArgumentValue::Text(file_name))],
        );
        let restore_active = self.remote_row_action.as_ref().is_some_and(|action| {
            action.file_name == file_name && action.kind == RemoteRowActionKind::Restore
        });
        let restore = remote_icon_action(
            self.theme,
            format!("{REMOTE_RESTORE_PREFIX}{file_name}"),
            restore_label,
            if restore_active {
                BackupIcon::Busy
            } else {
                BackupIcon::Restore
            },
            busy,
            cx,
            move |this, window, cx| {
                this.restore_remote_backup_or_unlock(restore_name.clone(), window, cx);
            },
        );

        let delete_name = file_name.to_string();
        let delete_label = self.translated(
            cx,
            keys::DATA_MIGRATION_DELETE_BACKUP,
            &[("name", ArgumentValue::Text(file_name))],
        );
        let delete = remote_icon_action(
            self.theme,
            format!("{REMOTE_DELETE_PREFIX}{file_name}"),
            delete_label,
            BackupIcon::Delete,
            busy,
            cx,
            move |this, _, cx| this.request_delete_remote(delete_name.clone(), cx),
        );

        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(download)
            .child(restore)
            .child(delete)
    }
}

fn remote_message(theme: Theme, id: &'static str, text: String) -> Stateful<Div> {
    hint(theme, text)
        .id(id)
        .debug_selector(move || id.to_string())
}

/// A square checkbox that can also clear the checked set with one click.
fn remote_checkbox(
    theme: Theme,
    selector: String,
    label: String,
    checked: bool,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(&mut DataMigrationSetting, &mut Context<DataMigrationSetting>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let debug_selector = selector.clone();
    div()
        .id(selector)
        .debug_selector(move || debug_selector.clone())
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(checked)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(18.0))
        .h(px(18.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .text_size(px(12.0))
        .cursor_pointer()
        .when(checked, |toggle| {
            toggle
                .bg(hsla(colors.accent, 1.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child("✓")
        })
        .when(disabled, |toggle| toggle.opacity(0.5))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !disabled {
                cx.stop_propagation();
                on_click(this, cx);
            }
        }))
}

/// A compact row action whose icon carries the action and whose accessible
/// label names it.
fn remote_icon_action(
    theme: Theme,
    selector: String,
    label: String,
    glyph: BackupIcon,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(
        &mut DataMigrationSetting,
        &mut gpui_kit::Window,
        &mut Context<DataMigrationSetting>,
    ) + 'static,
) -> Stateful<Div> {
    let debug_selector = selector.clone();
    let action = button(
        selector,
        "",
        Variant::Ghost,
        ButtonSize::IconXs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || debug_selector.clone())
    .role(Role::Button)
    .aria_label(label);
    glyph
        .attach(action, theme, disabled)
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
}

/// Refresh and restore share the same arrow but have different gestures.
enum BackupIcon {
    Refresh,
    Restore,
    Download,
    Delete,
    Busy,
}

impl BackupIcon {
    fn attach(self, button: Stateful<Div>, theme: Theme, disabled: bool) -> Stateful<Div> {
        let color = hsla(theme.colors.foreground, 1.0);
        let data = match self {
            Self::Busy => {
                return button.child(div().text_size(px(14.0)).line_height(px(14.0)).child("…"));
            }
            Self::Restore if !disabled => {
                return button
                    .animated_icon(icon(ROTATE_CCW, color, 14.0), IconMotion::Tilt(-40.0));
            }
            Self::Refresh | Self::Restore => ROTATE_CCW,
            Self::Download => ARROW_DOWN,
            Self::Delete => X,
        };
        button.action_icon_if(!disabled, data, color, 14.0)
    }
}

fn remote_badge(theme: Theme, label: String, selector: String) -> Stateful<Div> {
    div()
        .id(selector.clone())
        .debug_selector(move || selector.clone())
        .aria_label(label.clone())
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .text_size(px(11.0))
        .line_height(px(14.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(label)
}
