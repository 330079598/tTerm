//! The editor's key field controls: the source toggle, file row and vault options.
//!
//! The field shows either a key file on this device or a key kept in the key
//! vault. The controls only report changes to the picker; the state and the
//! asynchronous reads live in [`super`].

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{Div, Entity, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::ssh::key_vault::{is_vault_key_path, reference_id, short_fingerprint};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::super::{EDITOR_KEY_PATH_ID, SavedConnectionsUi};
use super::super::EDITOR_BROWSE_KEY_ID;
use super::super::jump_hosts::jump_host_field_id;
use super::super::state::Editor;
use super::super::view::section_label;
use super::super::{
    EDITOR_KEY_SOURCE_FILE_ID, EDITOR_KEY_SOURCE_VAULT_ID, EDITOR_SAVE_KEY_TO_VAULT_ID,
    EDITOR_VAULT_KEY_HINT_ID, EDITOR_VAULT_KEY_OPTION_PREFIX,
};
use super::{KeySource, KeyVaultTarget, VaultKeysEditorState, VaultSaveFeedback, vault_hint};

impl SavedConnectionsUi {
    /// The connection's key file, its passphrase and its certificate.
    pub(crate) fn main_private_key_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let target = KeyVaultTarget::Main;
        self.private_key_field(
            cx,
            KeyFieldRender {
                ids: main_key_field_ids(),
                target,
                source: editor.main_key_source(cx),
                current_path: editor.key_path.read(cx).value().trim().to_string(),
                key_path: &editor.key_path,
                vault: &editor.vault_keys,
                feedback: editor.vault_keys.feedback(target).cloned(),
                disabled: editor.saving,
                saving: editor.vault_keys.saving_target() == Some(target),
                compact: false,
            },
        )
    }

    /// One manual hop's key file and the vault choice for it.
    pub(crate) fn jump_private_key_field(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        key_path: &Entity<InputState>,
        vault_chosen: bool,
        disabled: bool,
    ) -> Div {
        let target = KeyVaultTarget::JumpHost(index);
        let value = key_path.read(cx).value().to_string();
        let source = if is_vault_key_path(&value) || vault_chosen {
            KeySource::Vault
        } else {
            KeySource::File
        };
        let Some(editor) = self.editor.as_ref() else {
            return div();
        };
        self.private_key_field(
            cx,
            KeyFieldRender {
                ids: jump_key_field_ids(index),
                target,
                source,
                current_path: value.trim().to_string(),
                key_path,
                vault: &editor.vault_keys,
                feedback: editor.vault_keys.feedback(target).cloned(),
                disabled,
                saving: editor.vault_keys.saving_target() == Some(target),
                compact: true,
            },
        )
    }

    /// The label, source toggle and the controls of the chosen source.
    fn private_key_field(&self, cx: &mut Context<Self>, field: KeyFieldRender<'_>) -> Div {
        let theme = self.theme;
        let label = if field.source.is_vault() {
            self.text(cx, keys::security::KEY_VAULT_FIELD_VAULT_KEY)
        } else {
            self.text(cx, keys::CONNECTION_PRIVATE_KEY_PATH)
        };
        let mut column = div().flex().flex_col().gap(px(6.0)).child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(section_label(theme, label.clone()))
                .child(self.key_source_toggle(cx, &field)),
        );
        if field.source.is_vault() {
            column = column
                .child(self.key_vault_options(cx, &field))
                .child(self.key_vault_hint(cx, &field, theme));
        } else {
            column = column
                .child(self.key_file_row(cx, &field, label, theme))
                .when_some(field.feedback.clone(), |column, feedback| {
                    column.child(vault_hint_line(
                        field.ids.hint.clone(),
                        feedback.text().to_string(),
                        feedback.is_error(),
                        theme,
                    ))
                });
        }
        column
    }

    /// The two buttons that choose a key file or the vault.
    fn key_source_toggle(
        &self,
        cx: &mut Context<Self>,
        field: &KeyFieldRender<'_>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let source_label = self.text(cx, keys::security::KEY_VAULT_FIELD_SOURCE);
        let mut toggle = div()
            .id(field.ids.source_group.clone())
            .flex()
            .gap(px(4.0))
            .aria_label(source_label)
            .role(Role::Group);
        for (id, label, source) in [
            (
                field.ids.source_file.clone(),
                self.text(cx, keys::security::KEY_VAULT_FIELD_FILE),
                KeySource::File,
            ),
            (
                field.ids.source_vault.clone(),
                self.text(cx, keys::security::KEY_VAULT_FIELD_VAULT),
                KeySource::Vault,
            ),
        ] {
            let active = field.source == source;
            let target = field.target;
            let disabled = field.disabled;
            let selector = id.clone();
            let aria_label = label.clone();
            toggle = toggle.child(
                button(
                    id,
                    label,
                    if active {
                        Variant::Secondary
                    } else {
                        Variant::Ghost
                    },
                    ButtonSize::Xs,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(aria_label)
                .aria_selected(active)
                .when(!disabled, |control| {
                    control.on_click(cx.listener(move |this, _, window, cx| {
                        this.set_editor_key_source(target, source, window, cx);
                    }))
                }),
            );
        }
        toggle
    }

    /// The key file input, the native picker and the import button.
    fn key_file_row(
        &self,
        cx: &mut Context<Self>,
        field: &KeyFieldRender<'_>,
        label: String,
        theme: Theme,
    ) -> Stateful<Div> {
        let browse_label = self.text(cx, keys::SSH_BROWSE_KEY);
        let save_label = self.text(cx, keys::security::KEY_VAULT_FIELD_SAVE_TO_VAULT);
        let save_hint = self.text(cx, keys::security::KEY_VAULT_FIELD_SAVE_TO_VAULT_HINT);
        let size = if field.compact {
            ButtonSize::Xs
        } else {
            ButtonSize::Default
        };
        let target = field.target;
        let browsing = field.disabled;
        let saving = field.saving || field.current_path.is_empty();
        let browse_id = field.ids.browse.clone();
        let browse_selector = browse_id.clone();
        let save_id = field.ids.save.clone();
        let save_selector = save_id.clone();
        let save_aria = save_label.clone();
        div()
            .id(field.ids.field.clone())
            .debug_selector({
                let selector = field.ids.field.clone();
                move || selector.clone()
            })
            .aria_label(label)
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().min_w_0().child(input(
                field.key_path,
                InputOptions {
                    theme: Some(theme),
                    ..InputOptions::default()
                },
            )))
            .child(
                button(
                    browse_id,
                    browse_label.clone(),
                    Variant::Outline,
                    size,
                    ButtonState {
                        disabled: browsing,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .flex_shrink_0()
                .debug_selector(move || browse_selector.clone())
                .role(Role::Button)
                .aria_label(browse_label)
                .when(!browsing, |control| {
                    control.on_click(cx.listener(move |this, _, window, cx| {
                        this.browse_editor_key_path(target, window, cx);
                    }))
                }),
            )
            .child(
                button(
                    save_id,
                    save_label,
                    Variant::Outline,
                    size,
                    ButtonState {
                        disabled: field.disabled || saving,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .flex_shrink_0()
                .debug_selector(move || save_selector.clone())
                .role(Role::Button)
                .aria_label(save_aria)
                .aria_description(save_hint)
                .when(!field.disabled && !saving, |control| {
                    control.on_click(cx.listener(move |this, _, window, cx| {
                        this.save_editor_key_to_vault(target, window, cx);
                    }))
                }),
            )
    }

    /// One option per key in the vault, plus an unknown-key marker.
    fn key_vault_options(
        &self,
        cx: &mut Context<Self>,
        field: &KeyFieldRender<'_>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let selected_id = reference_id(&field.current_path);
        let missing =
            selected_id.is_some() && selected_id.and_then(|id| field.vault.key(id)).is_none();
        let disabled = field.disabled || field.saving;
        let mut options = div()
            .id(format!("{}options", field.ids.option_prefix))
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .aria_label(self.text(cx, keys::security::KEY_VAULT_FIELD_CHOOSE_KEY));
        if selected_id.is_none() {
            let id = format!("{}choose", field.ids.option_prefix);
            let label = self.text(cx, keys::security::KEY_VAULT_FIELD_CHOOSE_KEY);
            let selector = id.clone();
            let aria_label = label.clone();
            options = options.child(
                button(
                    id,
                    label,
                    Variant::Ghost,
                    ButtonSize::Xs,
                    ButtonState {
                        disabled: true,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(aria_label),
            );
        }
        for key in field.vault.keys() {
            let id = format!("{}{}", field.ids.option_prefix, key.id);
            let label = format!(
                "{} · {} · {}",
                key.name,
                key.algorithm,
                short_fingerprint(&key.fingerprint)
            );
            let selected = selected_id == Some(key.id.as_str());
            let target = field.target;
            let key_id = key.id.clone();
            let selector = id.clone();
            let aria_label = label.clone();
            options = options.child(
                button(
                    id,
                    label,
                    if selected {
                        Variant::Default
                    } else {
                        Variant::Outline
                    },
                    ButtonSize::Xs,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(aria_label)
                .aria_selected(selected)
                .when(!disabled, |control| {
                    control.on_click(cx.listener(move |this, _, window, cx| {
                        this.select_editor_vault_key(target, key_id.clone(), window, cx);
                    }))
                }),
            );
        }
        if missing {
            let id = format!("{}unknown", field.ids.option_prefix);
            let label = self.text(cx, keys::security::KEY_VAULT_FIELD_UNKNOWN_KEY);
            let selector = id.clone();
            let aria_label = label.clone();
            options = options.child(
                button(
                    id,
                    label,
                    Variant::Destructive,
                    ButtonSize::Xs,
                    ButtonState {
                        disabled: true,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(move || selector.clone())
                .role(Role::Button)
                .aria_label(aria_label)
                .aria_selected(true),
            );
        }
        options
    }

    /// The hint under the vault options, in the reference form's order.
    fn key_vault_hint(
        &self,
        cx: &mut Context<Self>,
        field: &KeyFieldRender<'_>,
        theme: Theme,
    ) -> Stateful<Div> {
        match vault_hint(
            self,
            cx,
            field.vault,
            &field.current_path,
            field.feedback.as_ref(),
        ) {
            Some(hint) => {
                vault_hint_line(field.ids.hint.clone(), hint.text, hint.destructive, theme)
            }
            None => empty_hint(field.ids.hint.clone(), theme),
        }
    }
}

/// The controls of one key field.
struct KeyFieldRender<'a> {
    ids: KeyFieldIds,
    target: KeyVaultTarget,
    source: KeySource,
    current_path: String,
    key_path: &'a Entity<InputState>,
    vault: &'a VaultKeysEditorState,
    feedback: Option<VaultSaveFeedback>,
    disabled: bool,
    saving: bool,
    compact: bool,
}

/// The debug selectors of one key field.
struct KeyFieldIds {
    field: String,
    browse: String,
    save: String,
    source_file: String,
    source_vault: String,
    source_group: String,
    hint: String,
    option_prefix: String,
}

fn main_key_field_ids() -> KeyFieldIds {
    KeyFieldIds {
        field: EDITOR_KEY_PATH_ID.to_string(),
        browse: EDITOR_BROWSE_KEY_ID.to_string(),
        save: EDITOR_SAVE_KEY_TO_VAULT_ID.to_string(),
        source_file: EDITOR_KEY_SOURCE_FILE_ID.to_string(),
        source_vault: EDITOR_KEY_SOURCE_VAULT_ID.to_string(),
        source_group: format!("{EDITOR_VAULT_KEY_HINT_ID}-source"),
        hint: EDITOR_VAULT_KEY_HINT_ID.to_string(),
        option_prefix: EDITOR_VAULT_KEY_OPTION_PREFIX.to_string(),
    }
}

fn jump_key_field_ids(index: usize) -> KeyFieldIds {
    KeyFieldIds {
        field: jump_host_field_id(index, "key-path"),
        browse: jump_host_field_id(index, "browse-key"),
        save: jump_host_field_id(index, "save-key-to-vault"),
        source_file: jump_host_field_id(index, "key-source-file"),
        source_vault: jump_host_field_id(index, "key-source-vault"),
        source_group: jump_host_field_id(index, "key-source"),
        hint: jump_host_field_id(index, "vault-key-hint"),
        option_prefix: jump_host_field_id(index, "vault-key-"),
    }
}

/// A muted or destructive hint under a key field.
fn vault_hint_line(id: String, text: String, destructive: bool, theme: Theme) -> Stateful<Div> {
    let selector = id.clone();
    let aria_label = text.clone();
    let mut line = div()
        .id(id)
        .debug_selector(move || selector.clone())
        .aria_label(aria_label)
        .text_size(px(12.0))
        .text_color(hsla(
            if destructive {
                theme.colors.destructive
            } else {
                theme.colors.muted_foreground
            },
            1.0,
        ))
        .child(text);
    if destructive {
        line = line.role(Role::Alert);
    }
    line
}

/// A hint node that takes no space while there is nothing to say.
fn empty_hint(id: String, theme: Theme) -> Stateful<Div> {
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
}
