//! The editor's sign-in column.
//!
//! The four methods the profile model accepts each own a block: a password
//! that can be remembered, a private key with a passphrase and a certificate,
//! the local SSH agent, or the server's own prompts. Agent forwarding and the
//! sudo autofill box sit below the method because they apply to all four.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

use super::super::profile::AuthKind;
use super::super::{
    EDITOR_AUTH_KEY_ID, EDITOR_AUTH_PASSWORD_ID, EDITOR_KEY_PATH_ID, SavedConnectionsUi,
};
use super::view::{field_hint, labeled_control, section_label, toggle_row};
use super::{
    EDITOR_AGENT_FORWARD_ID, EDITOR_AGENT_HINT_ID, EDITOR_AUTH_AGENT_ID,
    EDITOR_AUTH_INTERACTIVE_ID, EDITOR_BROWSE_CERTIFICATE_ID, EDITOR_BROWSE_KEY_ID,
    EDITOR_CERTIFICATE_PATH_HINT_ID, EDITOR_CERTIFICATE_PATH_ID, EDITOR_INTERACTIVE_HINT_ID,
    EDITOR_KEY_PASSPHRASE_ID, EDITOR_PASSWORD_ID, EDITOR_REMEMBER_PASSWORD_ID,
    EDITOR_SAVED_PASSWORD_HINT_ID, EDITOR_SAVED_PASSWORD_ID, EDITOR_SUDO_AUTOFILL_ID,
    EDITOR_SUDO_HINT_ID, EDITOR_SUDO_PASSWORD_BADGE_ID, EDITOR_SUDO_PASSWORD_CLEAR_ID,
    EDITOR_SUDO_PASSWORD_ID, Editor, EditorField,
};

/// The methods the picker offers, in the order the dialog shows them.
const AUTH_METHODS: [(AuthKind, TranslationKey, &str); 4] = [
    (
        AuthKind::Password,
        keys::CONNECTION_PASSWORD,
        EDITOR_AUTH_PASSWORD_ID,
    ),
    (AuthKind::Key, keys::CONNECTION_SSH_KEY, EDITOR_AUTH_KEY_ID),
    (AuthKind::Agent, keys::SSH_SSH_AGENT, EDITOR_AUTH_AGENT_ID),
    (
        AuthKind::Interactive,
        keys::SSH_INTERACTIVE,
        EDITOR_AUTH_INTERACTIVE_ID,
    ),
];

impl SavedConnectionsUi {
    /// The sign-in method, its credentials, agent forwarding and sudo autofill.
    pub(super) fn editor_auth_column(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .child(self.auth_method_picker(cx, editor))
            .child(self.auth_details(cx, editor))
            .child(self.agent_forward_row(cx, editor))
            .child(self.sudo_box(cx, editor))
    }

    /// The four method buttons, with the selected one filled.
    fn auth_method_picker(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::CONNECTION_AUTH_METHOD);
        let disabled = editor.saving;
        let mut row = div().flex().gap(px(8.0));
        for (auth, key, id) in AUTH_METHODS {
            let chip_label = self.text(cx, key);
            let selected = editor.auth == auth;
            row = row.child(
                button(
                    id,
                    chip_label.clone(),
                    if selected {
                        Variant::Default
                    } else {
                        Variant::Outline
                    },
                    ButtonSize::Default,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .flex_1()
                .debug_selector(move || id.to_string())
                .role(Role::Button)
                .aria_label(chip_label)
                .aria_selected(selected)
                .when(!disabled, |control| {
                    control.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_editor_auth(auth, cx);
                    }))
                }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, label))
            .child(row)
    }

    /// The fields the selected method owns.
    fn auth_details(&self, cx: &mut Context<Self>, editor: &Editor) -> AnyElement {
        match editor.auth {
            AuthKind::Password => self.password_fields(cx, editor).into_any_element(),
            AuthKind::Key => self.key_fields(cx, editor).into_any_element(),
            AuthKind::Agent => self.hint_box(cx, EDITOR_AGENT_HINT_ID, keys::SSH_SSH_AGENT_HINT),
            AuthKind::Interactive => {
                self.hint_box(cx, EDITOR_INTERACTIVE_HINT_ID, keys::SSH_INTERACTIVE_HINT)
            }
        }
    }

    /// The typed password, the saved-password badge and the remember switch.
    fn password_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::CONNECTION_PASSWORD);
        let mut label_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(section_label(theme, label.clone()));
        if editor.saved_password_available {
            label_row = label_row.child(self.saved_badge(cx, EDITOR_SAVED_PASSWORD_ID));
        }
        let mut column = div().flex().flex_col().gap(px(6.0)).child(label_row).child(
            div()
                .id(EDITOR_PASSWORD_ID)
                .debug_selector(|| EDITOR_PASSWORD_ID.to_string())
                .aria_label(label)
                .child(input(
                    editor.field_input(EditorField::Password),
                    InputOptions {
                        theme: Some(theme),
                        ..InputOptions::default()
                    },
                )),
        );
        if editor.saved_password_available {
            column = column.child(field_hint(
                EDITOR_SAVED_PASSWORD_HINT_ID,
                self.text(cx, keys::CONNECTION_SAVED_PASSWORD_HINT),
                theme,
            ));
        }
        column.child(self.remember_row(cx, editor))
    }

    /// Whether the typed password is kept in the vault.
    fn remember_row(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        toggle_row(
            EDITOR_REMEMBER_PASSWORD_ID,
            self.text(cx, keys::CONNECTION_REMEMBER_CREDENTIALS),
            self.text(cx, keys::CONNECTION_REMEMBER_CREDENTIALS_DESC),
            editor.remember_password,
            editor.saving,
            self.theme,
            on_switch(cx, |this, remember, cx| {
                this.set_editor_remember_password(remember, cx)
            }),
        )
    }

    /// The private key file, its passphrase and its certificate.
    fn key_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let key_label = self.text(cx, keys::CONNECTION_PRIVATE_KEY_PATH);
        let passphrase_label = self.text(cx, keys::SSH_PRIVATE_KEY_PASSPHRASE);
        let certificate_label = self.text(cx, keys::SSH_CERTIFICATE_PATH);
        let certificate_hint = self.text(cx, keys::SSH_CERTIFICATE_PATH_HINT);
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.path_field(
                cx,
                editor,
                EditorField::KeyPath,
                EDITOR_KEY_PATH_ID,
                EDITOR_BROWSE_KEY_ID,
                key_label,
            ))
            .child(labeled_control(
                EDITOR_KEY_PASSPHRASE_ID,
                passphrase_label,
                input(
                    editor.field_input(EditorField::KeyPassphrase),
                    InputOptions {
                        theme: Some(theme),
                        ..InputOptions::default()
                    },
                )
                .into_any_element(),
                theme,
            ))
            .child(self.path_field(
                cx,
                editor,
                EditorField::CertificatePath,
                EDITOR_CERTIFICATE_PATH_ID,
                EDITOR_BROWSE_CERTIFICATE_ID,
                certificate_label,
            ))
            .child(field_hint(
                EDITOR_CERTIFICATE_PATH_HINT_ID,
                certificate_hint,
                theme,
            ))
    }

    /// A path field with the button that opens the native file picker.
    fn path_field(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        field: EditorField,
        id: &'static str,
        browse_id: &'static str,
        label: String,
    ) -> Div {
        let theme = self.theme;
        let browse_label = self.text(cx, keys::SSH_BROWSE_KEY);
        let disabled = editor.saving;
        let browse = button(
            browse_id,
            browse_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .flex_shrink_0()
        .debug_selector(move || browse_id.to_string())
        .role(Role::Button)
        .aria_label(browse_label)
        .when(!disabled, |control| {
            control.on_click(cx.listener(move |this, _, window, cx| {
                this.browse_editor_path(field, window, cx);
            }))
        });
        labeled_control(
            id,
            label,
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(input(
                    editor.field_input(field),
                    InputOptions {
                        theme: Some(theme),
                        ..InputOptions::default()
                    },
                )))
                .child(browse)
                .into_any_element(),
            theme,
        )
    }

    /// The explanation an agent or interactive login shows instead of fields.
    fn hint_box(
        &self,
        cx: &mut Context<Self>,
        id: &'static str,
        key: TranslationKey,
    ) -> AnyElement {
        let theme = self.theme;
        let text = self.text(cx, key);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .aria_label(text.clone())
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(theme.colors.border, 1.0))
            .text_size(px(12.0))
            .text_color(hsla(theme.colors.muted_foreground, 1.0))
            .child(text)
            .into_any_element()
    }

    /// The switch that forwards the local SSH agent to the target.
    fn agent_forward_row(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        toggle_row(
            EDITOR_AGENT_FORWARD_ID,
            self.text(cx, keys::SSH_AGENT_FORWARD),
            self.text(cx, keys::SSH_AGENT_FORWARD_DESC),
            editor.agent_forward,
            editor.saving,
            self.theme,
            on_switch(cx, |this, forward, cx| {
                this.set_editor_agent_forward(forward, cx)
            }),
        )
    }

    /// The sudo autofill switch and the password it may send.
    fn sudo_box(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let mut column = div().flex().flex_col().gap(px(8.0)).child(toggle_row(
            EDITOR_SUDO_AUTOFILL_ID,
            self.text(cx, keys::CONNECTION_SUDO_AUTOFILL_OFFER),
            self.text(cx, keys::CONNECTION_SUDO_AUTOFILL_OFFER_DESC),
            editor.sudo_autofill,
            editor.saving,
            self.theme,
            on_switch(cx, |this, autofill, cx| {
                this.set_editor_sudo_autofill(autofill, cx)
            }),
        ));
        if editor.sudo_autofill {
            column = column.child(self.sudo_password_fields(cx, editor));
        }
        column
    }

    /// The sudo password, its saved badge, the clear button and its hint.
    fn sudo_password_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::CONNECTION_SUDO_PASSWORD);
        let stored = editor.saved_sudo_password_available && !editor.clear_sudo_password;
        let mut label_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(section_label(theme, label.clone()));
        if stored {
            label_row = label_row.child(self.saved_badge(cx, EDITOR_SUDO_PASSWORD_BADGE_ID));
        }
        let mut field_row = div().flex().items_center().gap(px(8.0)).child(
            div()
                .id(EDITOR_SUDO_PASSWORD_ID)
                .debug_selector(|| EDITOR_SUDO_PASSWORD_ID.to_string())
                .aria_label(label)
                .flex_1()
                .min_w_0()
                .child(input(
                    editor.field_input(EditorField::SudoPassword),
                    InputOptions {
                        theme: Some(theme),
                        ..InputOptions::default()
                    },
                )),
        );
        if editor.saved_sudo_password_available {
            field_row = field_row.child(self.clear_sudo_button(cx, editor));
        }
        let hint = if editor.clear_sudo_password {
            self.text(cx, keys::CONNECTION_SUDO_PASSWORD_CLEAR_HINT)
        } else {
            self.text(cx, keys::CONNECTION_SUDO_PASSWORD_HINT)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(label_row)
            .child(field_row)
            .child(field_hint(EDITOR_SUDO_HINT_ID, hint, theme))
    }

    /// Marks the vault's sudo password for removal, or keeps it after all.
    fn clear_sudo_button(&self, cx: &mut Context<Self>, editor: &Editor) -> Stateful<Div> {
        let theme = self.theme;
        let clear_label = self.text(cx, keys::CONNECTION_SUDO_PASSWORD_CLEAR);
        let marked = editor.clear_sudo_password;
        let disabled = editor.saving;
        button(
            EDITOR_SUDO_PASSWORD_CLEAR_ID,
            clear_label.clone(),
            if marked {
                Variant::Default
            } else {
                Variant::Outline
            },
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .flex_shrink_0()
        .debug_selector(|| EDITOR_SUDO_PASSWORD_CLEAR_ID.to_string())
        .role(Role::Button)
        .aria_label(clear_label)
        .aria_selected(marked)
        .when(!disabled, |control| {
            control.on_click(cx.listener(move |this, _, window, cx| {
                this.set_editor_clear_sudo_password(!marked, window, cx);
            }))
        })
    }

    /// A short badge that marks a field whose value is already in the vault.
    fn saved_badge(&self, cx: &App, id: &'static str) -> Stateful<Div> {
        let theme = self.theme;
        let text = self.text(cx, keys::CONNECTION_SAVED_PASSWORD_BADGE);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .aria_label(text.clone())
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(hsla(theme.colors.secondary, 1.0))
            .text_color(hsla(theme.colors.secondary_foreground, 1.0))
            .text_size(px(10.0))
            .child(text)
    }
}

/// Routes a switch's callback back to the picker that owns the editor.
fn on_switch<F>(
    cx: &Context<SavedConnectionsUi>,
    change: F,
) -> impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut SavedConnectionsUi, bool, &mut Context<SavedConnectionsUi>) + 'static,
{
    let entity = cx.entity().downgrade();
    move |next, _, _, app| {
        let _ = entity.update(app, |this, cx| change(this, next, cx));
    }
}
