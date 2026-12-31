//! The SSH key vault: importing a private key, and renaming, exporting or
//! deleting the keys the vault already holds.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::ssh::key_vault::VaultKeySummary;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::PLUS;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::file_picker::short_fingerprint;
use super::view_common::{
    CheckboxProps, action_button, badge, card, card_heading, checkbox, hint, search_field,
};
use super::{
    SSH_KEY_CERT_PREFIX, SSH_KEY_COPY_PUBLIC_PREFIX, SSH_KEY_DELETE_PREFIX, SSH_KEY_EXPORT_PREFIX,
    SSH_KEY_REMOVE_CERT_PREFIX, SSH_KEY_RENAME_PREFIX, SSH_KEY_ROW_PREFIX, SSH_KEY_TOGGLE_PREFIX,
    SSH_KEYS_CARD_ID, SSH_KEYS_COUNT_ID, SSH_KEYS_DELETE_SELECTED_ID, SSH_KEYS_EMPTY_ID,
    SSH_KEYS_ERROR_ID, SSH_KEYS_IMPORT_ID, SSH_KEYS_NO_MATCHES_ID, SSH_KEYS_NOTICE_ID,
    SSH_KEYS_SEARCH_CLEAR_ID, SSH_KEYS_SEARCH_ID, SSH_KEYS_SELECT_ALL_ID, SecuritySetting,
};

/// The private keys kept in the vault.
pub(super) fn render(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let memory = page.state.storage_mode() == "memory";
    let unlocked = page.state.status.unlocked;
    let usable = !memory && unlocked;
    let busy = page.state.busy();
    let title = page.text(cx, keys::security::KEYS_TITLE);
    let description = page.text(cx, keys::security::KEYS_DESCRIPTION);
    let import = page.text(cx, keys::security::KEYS_IMPORT);
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::security::KEYS_COUNT)
            .count(page.state.vault_keys.len() as f64),
    );
    let import_button = button(
        SSH_KEYS_IMPORT_ID,
        import.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled: !usable || busy,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| SSH_KEYS_IMPORT_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(import)
    .action_icon_if(usable && !busy, PLUS, hsla(colors.foreground, 1.0), 14.0)
    .when(usable && !busy, |button| {
        button.on_click(cx.listener(|this, _, window, cx| {
            this.open_import_key(window, cx);
        }))
    });
    let mut body = div().flex().flex_col().gap(px(8.0)).child(
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .child(card_heading(theme, title, description))
            .child(
                div()
                    .flex()
                    .flex_shrink(0.0)
                    .items_center()
                    .gap(px(8.0))
                    .child(badge(theme, SSH_KEYS_COUNT_ID.to_string(), count, false))
                    .child(import_button),
            ),
    );
    if memory {
        body = body.child(notice(
            page,
            SSH_KEYS_NOTICE_ID,
            keys::security::KEYS_UNAVAILABLE_IN_MEMORY,
            cx,
        ));
    } else if !unlocked {
        body = body.child(notice(
            page,
            SSH_KEYS_NOTICE_ID,
            keys::security::KEYS_LOCKED,
            cx,
        ));
    }
    let search = page.input(|inputs| &inputs.vault_keys_query);
    let visible = page.state.filtered_vault_keys().len();
    let selected = page.state.selected_vault_key_ids.len();
    if usable && let Some(search) = search {
        body = body.child(search_toolbar(page, &search, visible, selected, busy, cx));
    }
    if let Some(error) = page.state.vault_keys_error.clone() {
        let message = page.translated(
            cx,
            TranslationRequest::new(keys::security::KEYS_LOAD_FAILED)
                .arguments(&[("error", ArgumentValue::Text(&error))]),
        );
        body = body.child(
            div()
                .id(SSH_KEYS_ERROR_ID)
                .debug_selector(|| SSH_KEYS_ERROR_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message),
        );
    } else if usable && page.state.vault_keys.is_empty() {
        body = body.child(
            div()
                .id(SSH_KEYS_EMPTY_ID)
                .debug_selector(|| SSH_KEYS_EMPTY_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(page.text(cx, keys::security::KEYS_EMPTY)),
        );
    } else if usable && visible == 0 {
        body = body.child(
            div()
                .id(SSH_KEYS_NO_MATCHES_ID)
                .debug_selector(|| SSH_KEYS_NO_MATCHES_ID.to_string())
                .child(hint(theme, page.text(cx, keys::security::KEYS_NO_MATCHES))),
        );
    } else if usable {
        let keys: Vec<VaultKeySummary> = page
            .state
            .filtered_vault_keys()
            .into_iter()
            .cloned()
            .collect();
        let last = keys.len().saturating_sub(1);
        let mut rows = div()
            .id("ssh-keys-rows")
            .w_full()
            .flex()
            .flex_col()
            .max_h(px(320.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        for (index, key) in keys.iter().enumerate() {
            rows = rows.child(key_row(page, key, index < last, busy, cx));
        }
        body = body.child(
            ScrollContainer::with_vertical_scrollbar("ssh-keys-rows-scroll", rows)
                .stop_scroll_propagation(),
        );
    }
    card(theme)
        .id(SSH_KEYS_CARD_ID)
        .debug_selector(|| SSH_KEYS_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(body)
}

/// The search field, the select-all toggle and the bulk delete button above
/// the key list.
fn search_toolbar(
    page: &SecuritySetting,
    search: &Entity<InputState>,
    visible: usize,
    selected: usize,
    busy: bool,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme;
    let clear_only = visible == 0 && selected > 0;
    let select_label = page.text(
        cx,
        if clear_only || page.state.all_filtered_vault_keys_selected() {
            keys::security::KEYS_CLEAR_SELECTION
        } else {
            keys::security::KEYS_SELECT_ALL
        },
    );
    let delete_label = page.text(cx, keys::security::KEYS_DELETE_SELECTED);
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().flex().min_w(px(0.0)).flex_1().child(search_field(
            page,
            SSH_KEYS_SEARCH_ID,
            SSH_KEYS_SEARCH_CLEAR_ID,
            search,
            cx,
        )))
        .child(action_button(
            theme,
            SSH_KEYS_SELECT_ALL_ID.to_string(),
            select_label,
            Variant::Outline,
            busy || (visible == 0 && selected == 0),
            cx,
            move |this, _, cx| {
                if clear_only {
                    this.clear_vault_key_selection(cx);
                } else {
                    this.select_all_filtered_vault_keys(cx);
                }
            },
        ))
        .children((selected > 0).then(|| {
            action_button(
                theme,
                SSH_KEYS_DELETE_SELECTED_ID.to_string(),
                format!("{delete_label} ({selected})"),
                Variant::Destructive,
                busy,
                cx,
                |this, _, cx| this.request_delete_selected_vault_keys(cx),
            )
        }))
}

/// A muted line explaining why the list is not shown.
fn notice(
    page: &SecuritySetting,
    id: &'static str,
    key: TranslationKey,
    cx: &App,
) -> Stateful<Div> {
    let text = page.text(cx, key);
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .child(hint(page.theme, text))
}

/// One key: its name, its fingerprints and badges, and its row actions.
fn key_row(
    page: &mut SecuritySetting,
    key: &VaultKeySummary,
    divided: bool,
    busy: bool,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let row_id = format!("{SSH_KEY_ROW_PREFIX}{}", key.id);
    let selector = row_id.clone();
    let name = key.name.clone();
    let checked = page.state.selected_vault_key_ids.contains(&key.id);
    let toggle_id = format!("{SSH_KEY_TOGGLE_PREFIX}{}", key.id);
    let toggle_key = key.id.clone();
    let details = key_details(page, key, &row_id, cx);
    let actions = key_actions(page, key, busy, cx);
    div()
        .id(row_id)
        .debug_selector(move || selector.clone())
        .flex()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(8.0))
        .when(divided, |row| {
            row.border_b(px(1.0)).border_color(hsla(colors.border, 1.0))
        })
        .child(
            div()
                .min_w(px(0.0))
                .flex()
                .flex_1()
                .items_start()
                .gap(px(8.0))
                .child(checkbox(
                    page.theme,
                    CheckboxProps {
                        id: toggle_id,
                        checked,
                        disabled: busy,
                        label: key.name.clone(),
                    },
                    cx,
                    move |this, _, cx| this.toggle_vault_key(toggle_key.clone(), cx),
                ))
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex()
                        .flex_1()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .child(name),
                        )
                        .child(details),
                ),
        )
        .child(actions)
}

/// The badges, fingerprint and usage line under a key's name.
fn key_details(
    page: &SecuritySetting,
    key: &VaultKeySummary,
    row_id: &str,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme;
    let colors = theme.colors;
    let mut badges = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(badge(
            theme,
            format!("{row_id}-algorithm"),
            key.algorithm.clone(),
            false,
        ));
    if key.encrypted {
        let label = page.text(
            cx,
            if key.passphrase_saved {
                keys::security::KEYS_PASSPHRASE_SAVED
            } else {
                keys::security::KEYS_ENCRYPTED
            },
        );
        badges = badges.child(badge(theme, format!("{row_id}-passphrase"), label, false));
    }
    if key.has_certificate {
        let label = certificate_label(page, key, cx);
        badges = badges.child(badge(theme, format!("{row_id}-certificate"), label, false));
    }
    let used_by = if key.used_by.is_empty() {
        page.text(cx, keys::security::KEYS_NOT_USED)
    } else {
        let names = key.used_by.join(", ");
        page.translated(
            cx,
            TranslationRequest::new(keys::security::KEYS_USED_BY)
                .arguments(&[("names", ArgumentValue::Text(&names))]),
        )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(badges)
        .child(
            div()
                .truncate()
                .font_family("monospace")
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(short_fingerprint(&key.fingerprint)),
        )
        .child(
            div()
                .truncate()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(used_by),
        )
}

/// The certificate badge's text: its expiry, or that it never expires.
fn certificate_label(
    page: &SecuritySetting,
    key: &VaultKeySummary,
    cx: &mut Context<SecuritySetting>,
) -> String {
    let Some(seconds) = key.certificate_valid_before else {
        return page.text(cx, keys::security::KEYS_CERTIFICATE_FOREVER);
    };
    let date = chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|value| value.format("%Y-%m-%d").to_string())
        .unwrap_or_default();
    page.translated(
        cx,
        TranslationRequest::new(keys::security::KEYS_CERTIFICATE_VALID_UNTIL)
            .arguments(&[("date", ArgumentValue::Text(&date))]),
    )
}

/// A key's rename, certificate, export and delete buttons, and the copy of
/// its public half.
fn key_actions(
    page: &SecuritySetting,
    key: &VaultKeySummary,
    busy: bool,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme;
    let id = key.id.clone();
    let name = key.name.clone();
    let has_certificate = key.has_certificate;
    let copy_selector = format!("{SSH_KEY_COPY_PUBLIC_PREFIX}{id}");
    let rename_selector = format!("{SSH_KEY_RENAME_PREFIX}{id}");
    let cert_selector = format!("{SSH_KEY_CERT_PREFIX}{id}");
    let remove_cert_selector = format!("{SSH_KEY_REMOVE_CERT_PREFIX}{id}");
    let export_selector = format!("{SSH_KEY_EXPORT_PREFIX}{id}");
    let delete_selector = format!("{SSH_KEY_DELETE_PREFIX}{id}");
    let copy_label = page.text(cx, keys::security::KEYS_COPY_PUBLIC_KEY);
    let rename_label = page.text(cx, keys::security::KEYS_RENAME);
    let cert_label = page.text(
        cx,
        if has_certificate {
            keys::security::KEYS_REPLACE_CERTIFICATE
        } else {
            keys::security::KEYS_ADD_CERTIFICATE
        },
    );
    let remove_cert_label = page.text(cx, keys::security::KEYS_REMOVE_CERTIFICATE);
    let export_label = page.text(cx, keys::security::KEYS_EXPORT);
    let delete_label = page.text(cx, keys::security::KEYS_DELETE);
    let copy_target = id.clone();
    let rename_target = (id.clone(), name.clone());
    let cert_target = id.clone();
    let remove_cert_target = id.clone();
    let export_target = (id, name, has_certificate);
    let delete_target = key.clone();
    let mut actions = div()
        .flex()
        .flex_shrink(0.0)
        .items_center()
        .gap(px(2.0))
        .child(action_button(
            theme,
            copy_selector,
            copy_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, _, cx| this.copy_public_key(&copy_target, cx),
        ))
        .child(action_button(
            theme,
            rename_selector,
            rename_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, window, cx| {
                this.open_rename_key(rename_target.0.clone(), rename_target.1.clone(), window, cx);
            },
        ))
        .child(action_button(
            theme,
            cert_selector,
            cert_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, window, cx| {
                this.choose_certificate_dialog(cert_target.clone(), window, cx);
            },
        ));
    if has_certificate {
        actions = actions.child(action_button(
            theme,
            remove_cert_selector,
            remove_cert_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, _, cx| {
                this.set_key_certificate(remove_cert_target.clone(), None, cx);
            },
        ));
    }
    actions
        .child(action_button(
            theme,
            export_selector,
            export_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, window, cx| {
                this.export_key_dialog(
                    export_target.0.clone(),
                    export_target.1.clone(),
                    export_target.2,
                    window,
                    cx,
                );
            },
        ))
        .child(action_button(
            theme,
            delete_selector,
            delete_label,
            Variant::Ghost,
            busy,
            cx,
            move |this, _, cx| this.request_delete_key(delete_target.clone(), cx),
        ))
}
