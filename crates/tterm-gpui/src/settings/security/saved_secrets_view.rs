//! The saved-password list: showing one for a moment, copying it or deleting
//! it, with the row stating which connection it belongs to.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, ClipboardItem, Context, Div, Entity, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::ssh::secret_store::saved::SavedSecretEntry;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{EYE, EYE_OFF, X};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;

use super::view_common::{
    CheckboxProps, action_button, badge, card, card_heading, checkbox, hint, icon_button,
    search_field,
};
use super::{
    SAVED_SECRET_COPY_PREFIX, SAVED_SECRET_DELETE_PREFIX, SAVED_SECRET_REVEAL_ERROR_ID,
    SAVED_SECRET_REVEAL_PREFIX, SAVED_SECRET_ROW_PREFIX, SAVED_SECRET_TOGGLE_PREFIX,
    SAVED_SECRET_VALUE_PREFIX, SAVED_SECRETS_CARD_ID, SAVED_SECRETS_COUNT_ID,
    SAVED_SECRETS_DELETE_SELECTED_ID, SAVED_SECRETS_EMPTY_ID, SAVED_SECRETS_NO_MATCHES_ID,
    SAVED_SECRETS_SEARCH_CLEAR_ID, SAVED_SECRETS_SEARCH_ID, SAVED_SECRETS_SELECT_ALL_ID,
    SAVED_SECRETS_VERIFICATION_METHOD_ID, SecuritySetting,
};

/// The catalogue key explaining how showing or exporting a saved password is
/// confirmed on this device.
pub(super) fn verification_method_key(method: &str) -> TranslationKey {
    match method {
        "system" if cfg!(target_os = "macos") => keys::security::VERIFY_METHOD_SYSTEM_MAC,
        "system" => keys::security::VERIFY_METHOD_SYSTEM,
        "masterPassword" => keys::security::VERIFY_METHOD_MASTER_PASSWORD,
        _ => keys::security::VERIFY_METHOD_NONE,
    }
}

/// The saved passwords linked to current profiles.
pub(super) fn render(
    page: &mut SecuritySetting,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let title = page.text(cx, keys::security::SAVED_PASSWORDS);
    let description = page.text(cx, keys::security::SAVED_PASSWORDS_DESCRIPTION);
    let method = (page.state.storage_mode() != "memory").then(|| {
        let key = verification_method_key(&page.state.status.verification_method);
        page.text(cx, key)
    });
    let count = page.translated(
        cx,
        TranslationRequest::new(keys::security::SAVED_PASSWORD_COUNT)
            .count(page.state.saved_secrets.len() as f64),
    );
    let mut heading = card_heading(theme, title, description);
    if let Some(method) = method {
        heading = heading.child(
            div()
                .id(SAVED_SECRETS_VERIFICATION_METHOD_ID)
                .debug_selector(|| SAVED_SECRETS_VERIFICATION_METHOD_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(method),
        );
    }
    let mut body = div().flex().flex_col().gap(px(12.0)).child(
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(12.0))
            .child(heading)
            .child(div().flex_shrink(0.0).child(badge(
                theme,
                SAVED_SECRETS_COUNT_ID.to_string(),
                count,
                false,
            ))),
    );
    let search = page.input(|inputs| &inputs.saved_secrets_query);
    let visible = matching_saved_secrets(page, cx).len();
    let selected = page.state.selected_saved_secret_keys.len();
    let busy = page.state.busy();
    if let Some(search) = search {
        body = body.child(search_toolbar(page, &search, visible, selected, busy, cx));
    }
    if page.state.saved_secrets.is_empty() {
        body = body.child(
            div()
                .id(SAVED_SECRETS_EMPTY_ID)
                .debug_selector(|| SAVED_SECRETS_EMPTY_ID.to_string())
                .child(hint(
                    theme,
                    page.text(cx, keys::security::NO_SAVED_PASSWORDS),
                )),
        );
    } else if visible == 0 {
        body = body.child(
            div()
                .id(SAVED_SECRETS_NO_MATCHES_ID)
                .debug_selector(|| SAVED_SECRETS_NO_MATCHES_ID.to_string())
                .child(hint(
                    theme,
                    page.text(cx, keys::security::SAVED_PASSWORDS_NO_MATCHES),
                )),
        );
    } else {
        let entries: Vec<SavedSecretEntry> = matching_saved_secrets(page, cx)
            .into_iter()
            .cloned()
            .collect();
        let last = entries.len().saturating_sub(1);
        let mut rows = div()
            .id("saved-secrets-rows")
            .w_full()
            .flex()
            .flex_col()
            .max_h(px(320.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0));
        for (index, entry) in entries.iter().enumerate() {
            rows = rows.child(secret_row(page, entry, index < last, cx));
        }
        body = body.child(
            ScrollContainer::with_vertical_scrollbar("saved-secrets-rows-scroll", rows)
                .stop_scroll_propagation(),
        );
    }
    if let Some(error) = page.state.reveal_error.clone() {
        body = body.child(
            div()
                .id(SAVED_SECRET_REVEAL_ERROR_ID)
                .debug_selector(|| SAVED_SECRET_REVEAL_ERROR_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(error),
        );
    }
    card(theme)
        .id(SAVED_SECRETS_CARD_ID)
        .debug_selector(|| SAVED_SECRETS_CARD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(body)
}

/// The search field, the select-all toggle and the bulk delete button above
/// the saved-password list.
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
    let all_selected = page
        .state
        .all_filtered_saved_secrets_selected_matching(|kind| page.text(cx, kind_key(kind)));
    let select_label = page.text(
        cx,
        if clear_only || all_selected {
            keys::security::SAVED_PASSWORDS_CLEAR_SELECTION
        } else {
            keys::security::SAVED_PASSWORDS_SELECT_ALL
        },
    );
    let delete_label = page.text(cx, keys::security::SAVED_PASSWORDS_DELETE_SELECTED);
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(div().flex().min_w(px(0.0)).flex_1().child(search_field(
            page,
            SAVED_SECRETS_SEARCH_ID,
            SAVED_SECRETS_SEARCH_CLEAR_ID,
            search,
            cx,
        )))
        .child(action_button(
            theme,
            SAVED_SECRETS_SELECT_ALL_ID.to_string(),
            select_label,
            Variant::Outline,
            busy || (visible == 0 && selected == 0),
            cx,
            move |this, _, cx| {
                if clear_only {
                    this.clear_saved_secret_selection(cx);
                } else {
                    this.select_all_filtered_saved_secrets(cx);
                }
            },
        ))
        .children((selected > 0).then(|| {
            action_button(
                theme,
                SAVED_SECRETS_DELETE_SELECTED_ID.to_string(),
                format!("{delete_label} ({selected})"),
                Variant::Destructive,
                busy,
                cx,
                |this, _, cx| this.request_delete_selected_saved_secrets(cx),
            )
        }))
}

/// One saved password: the profile it belongs to, its kind and its actions.
fn secret_row(
    page: &mut SecuritySetting,
    entry: &SavedSecretEntry,
    divided: bool,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let key = entry.key.clone();
    let checked = page.state.selected_saved_secret_keys.contains(&key);
    let toggle_id = format!("{SAVED_SECRET_TOGGLE_PREFIX}{key}");
    let toggle_key = key.clone();
    let revealed = page.state.revealed_secret_key.as_deref() == Some(key.as_str());
    let password = if revealed {
        page.state.revealed_password.clone()
    } else {
        None
    };
    let has_password = password.is_some();
    let busy = page.state.busy();
    let kind = page.text(cx, kind_key(&entry.kind));
    let profile = entry.profile_name.clone();
    let row_id = format!("{SAVED_SECRET_ROW_PREFIX}{key}");
    let selector = row_id.clone();
    let value_id = format!("{SAVED_SECRET_VALUE_PREFIX}{key}");
    let value_selector = value_id.clone();
    let mut details = div()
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
                .child(entry.label.clone()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(profile),
                )
                .child(badge(theme, format!("{row_id}-kind"), kind, false)),
        );
    if let Some(password) = password {
        details = details.child(
            div()
                .id(value_id)
                .debug_selector(move || value_selector.clone())
                .mt(px(2.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(hsla(colors.muted, 1.0))
                .font_family("monospace")
                .text_size(px(11.0))
                .line_height(px(16.0))
                .child(password),
        );
    }
    let actions = secret_actions(page, entry, &key, revealed, has_password, busy, cx);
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
                    theme,
                    CheckboxProps {
                        id: toggle_id,
                        checked,
                        disabled: busy,
                        label: entry.label.clone(),
                    },
                    cx,
                    move |this, _, cx| this.toggle_saved_secret(toggle_key.clone(), cx),
                ))
                .child(details),
        )
        .child(actions)
}

/// The reveal, copy and delete buttons at the right of one saved-password row.
fn secret_actions(
    page: &mut SecuritySetting,
    entry: &SavedSecretEntry,
    key: &str,
    revealed: bool,
    has_password: bool,
    busy: bool,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme;
    let locked = !page.state.status.unlocked;
    let reveal_id = format!("{SAVED_SECRET_REVEAL_PREFIX}{key}");
    let copy_id = format!("{SAVED_SECRET_COPY_PREFIX}{key}");
    let delete_id = format!("{SAVED_SECRET_DELETE_PREFIX}{key}");
    let reveal_label = page.text(
        cx,
        if revealed {
            keys::security::HIDE_SAVED_SECRET
        } else {
            keys::security::SHOW_SAVED_SECRET
        },
    );
    let copy_label = page.text(cx, keys::security::COPY_SAVED_SECRET);
    let delete_label = page.text(cx, keys::security::DELETE_SAVED_SECRET);
    let copy_selector = copy_id.clone();
    let toggle_entry = entry.clone();
    let delete_entry = entry.clone();
    let mut actions = div()
        .flex()
        .flex_shrink(0.0)
        .items_center()
        .gap(px(2.0))
        .child(icon_button(
            theme,
            reveal_id,
            if revealed { EYE_OFF } else { EYE },
            reveal_label,
            busy || locked,
            cx,
            move |this, _, cx| this.toggle_reveal(toggle_entry.clone(), cx),
        ));
    if has_password {
        actions = actions.child(
            button(
                copy_id,
                copy_label.clone(),
                Variant::Ghost,
                ButtonSize::Xs,
                ButtonState {
                    disabled: busy,
                    ..ButtonState::default()
                },
                theme,
            )
            .debug_selector(move || copy_selector.clone())
            .role(gpui_kit::Role::Button)
            .aria_label(copy_label)
            .when(!busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.copy_revealed_password(cx)))
            }),
        );
    }
    actions.child(icon_button(
        theme,
        delete_id,
        X,
        delete_label,
        busy,
        cx,
        move |this, _, cx| this.request_delete_secret(delete_entry.clone(), cx),
    ))
}

impl SecuritySetting {
    /// Puts the revealed saved password on the system clipboard.
    pub fn copy_revealed_password(&mut self, cx: &mut Context<Self>) {
        let Some(password) = self.state.revealed_password.clone() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(password));
    }
}

/// The saved passwords the list shows, with each kind named in the page's
/// language so searching by type matches the badge.
fn matching_saved_secrets<'a>(page: &'a SecuritySetting, cx: &App) -> Vec<&'a SavedSecretEntry> {
    page.state
        .filtered_saved_secrets_matching(|kind| page.text(cx, kind_key(kind)))
}

/// The catalogue key naming one saved password's kind.
pub(super) fn kind_key(kind: &str) -> TranslationKey {
    if kind.contains("jump") {
        keys::security::SECRET_KIND_JUMP_HOST
    } else if kind == "sudo" {
        keys::security::SECRET_KIND_SUDO
    } else if kind == "proxy" {
        keys::security::SECRET_KIND_PROXY
    } else {
        keys::security::SECRET_KIND_SSH
    }
}
