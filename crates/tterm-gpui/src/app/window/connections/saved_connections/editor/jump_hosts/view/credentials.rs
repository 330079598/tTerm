//! The manual address, sign-in methods and credential fields of a hop.
//!
//! These controls sit inside the hop card that [`super`] builds; they only
//! report changes back to the picker and read the row they belong to.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::super::super::SavedConnectionsUi;
use super::super::super::super::profile::AuthKind;
use super::super::super::state::Editor;
use super::super::super::view::section_label;
use super::super::state::{JumpHostPathField, JumpHostRowState};
use super::{jump_field_hint, jump_host_field_id, jump_labeled_control, jump_labeled_input};

const PORT_WIDTH: f32 = 96.0;

/// The sign-in methods a hop offers, in the order the card shows them.
const JUMP_AUTH_METHODS: [(AuthKind, TranslationKey); 4] = [
    (AuthKind::Password, keys::CONNECTION_PASSWORD),
    (AuthKind::Key, keys::CONNECTION_SSH_KEY),
    (AuthKind::Agent, keys::SSH_SSH_AGENT),
    (AuthKind::Interactive, keys::SSH_INTERACTIVE),
];

impl SavedConnectionsUi {
    /// The address, sign-in method and credentials of a typed-in hop.
    pub(super) fn jump_host_manual(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        row: &JumpHostRowState,
        editor: &Editor,
        window: &Window,
    ) -> Div {
        let theme = self.theme;
        let disabled = editor.saving;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(div().min_w_0().flex_1().child(jump_labeled_input(
                        jump_host_field_id(index, "host"),
                        self.text(cx, keys::CONNECTION_HOST),
                        &row.host,
                        theme,
                    )))
                    .child(div().w(px(PORT_WIDTH)).child(jump_labeled_input(
                        jump_host_field_id(index, "port"),
                        self.text(cx, keys::CONNECTION_PORT),
                        &row.port,
                        theme,
                    ))),
            )
            .child(jump_labeled_input(
                jump_host_field_id(index, "username"),
                self.text(cx, keys::CONNECTION_USERNAME),
                &row.username,
                theme,
            ))
            .child(self.jump_host_auth_picker(cx, index, row, disabled))
            .child(self.jump_host_auth_details(cx, index, row, editor, window))
    }

    /// The four sign-in methods a hop can use.
    fn jump_host_auth_picker(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        row: &JumpHostRowState,
        disabled: bool,
    ) -> Div {
        let theme = self.theme;
        let mut methods = div().flex().flex_wrap().gap(px(6.0));
        for (auth, key) in JUMP_AUTH_METHODS {
            let label = self.text(cx, key);
            let selected = row.draft.auth == auth;
            let id = jump_host_field_id(index, &format!("auth-{}", auth.as_str()));
            let selector = id.clone();
            methods = methods.child(
                button(
                    id,
                    label.clone(),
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
                .aria_label(label)
                .aria_selected(selected)
                .when(!disabled, |control| {
                    control.on_click(cx.listener(move |this, _, _, cx| {
                        this.set_editor_jump_host_auth(index, auth, cx);
                    }))
                }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(
                theme,
                self.text(cx, keys::CONNECTION_AUTH_METHOD),
            ))
            .child(methods)
    }

    /// The fields the hop's sign-in method owns.
    fn jump_host_auth_details(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        row: &JumpHostRowState,
        editor: &Editor,
        window: &Window,
    ) -> AnyElement {
        match row.draft.auth {
            AuthKind::Password => self
                .jump_host_password_field(cx, index, row, editor, window)
                .into_any_element(),
            AuthKind::Key => self
                .jump_host_key_fields(cx, index, row, editor.saving, window)
                .into_any_element(),
            AuthKind::Agent => jump_hint_box(
                jump_host_field_id(index, "agent-hint"),
                self.text(cx, keys::SSH_SSH_AGENT_HINT),
                self.theme,
            ),
            AuthKind::Interactive => jump_hint_box(
                jump_host_field_id(index, "interactive-hint"),
                self.text(cx, keys::SSH_INTERACTIVE_HINT),
                self.theme,
            ),
        }
    }

    /// A hop's password, the badge that says the vault already has it and the
    /// hint that explains leaving the field empty. Any typed value replaces
    /// the stored one on the next save.
    fn jump_host_password_field(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        row: &JumpHostRowState,
        editor: &Editor,
        window: &Window,
    ) -> Div {
        let theme = self.theme;
        let label = self.text(cx, keys::CONNECTION_PASSWORD);
        let saved = row.saved_password_available
            && editor.remember_password
            && row.password.read(cx).value().is_empty();
        let mut label_row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(section_label(theme, label.clone()));
        if saved {
            label_row =
                label_row.child(self.saved_badge(cx, jump_host_field_id(index, "saved-password")));
        }
        let field_id = jump_host_field_id(index, "password");
        let selector = field_id.clone();
        let mut column = div().flex().flex_col().gap(px(6.0)).child(label_row).child(
            div()
                .id(field_id)
                .debug_selector(move || selector.clone())
                .aria_label(label)
                .child(password_input(
                    format!("{}-reveal", jump_host_field_id(index, "password")),
                    &row.password,
                    PasswordOptions {
                        disabled: editor.saving,
                        theme: Some(theme),
                        ..PasswordOptions::default()
                    },
                    window,
                    cx,
                )),
        );
        if saved {
            column = column.child(jump_field_hint(
                jump_host_field_id(index, "saved-password-hint"),
                self.text(cx, keys::CONNECTION_SAVED_PASSWORD_HINT),
                theme,
            ));
        }
        column
    }

    /// A hop's key file, its passphrase and its certificate.
    fn jump_host_key_fields(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        row: &JumpHostRowState,
        disabled: bool,
        window: &Window,
    ) -> Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.jump_private_key_field(
                cx,
                index,
                row.key_path_input(),
                row.vault_chosen(),
                disabled,
            ))
            .child(jump_labeled_control(
                jump_host_field_id(index, "key-passphrase"),
                self.text(cx, keys::SSH_PRIVATE_KEY_PASSPHRASE),
                password_input(
                    format!("{}-reveal", jump_host_field_id(index, "key-passphrase")),
                    &row.key_passphrase,
                    PasswordOptions {
                        disabled,
                        theme: Some(theme),
                        ..PasswordOptions::default()
                    },
                    window,
                    cx,
                )
                .into_any_element(),
                theme,
            ))
            .child(self.jump_path_field(
                cx,
                index,
                JumpHostPathField::CertificatePath,
                self.text(cx, keys::SSH_CERTIFICATE_PATH),
                &row.certificate_path,
                disabled,
            ))
            .child(jump_field_hint(
                jump_host_field_id(index, "certificate-hint"),
                self.text(cx, keys::SSH_CERTIFICATE_PATH_HINT),
                theme,
            ))
    }

    /// A hop path field with the button that opens the native picker.
    fn jump_path_field(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        field: JumpHostPathField,
        label: String,
        state: &Entity<InputState>,
        disabled: bool,
    ) -> Div {
        let theme = self.theme;
        let (field_id, browse_id) = match field {
            JumpHostPathField::KeyPath => (
                jump_host_field_id(index, "key-path"),
                jump_host_field_id(index, "browse-key"),
            ),
            JumpHostPathField::CertificatePath => (
                jump_host_field_id(index, "certificate-path"),
                jump_host_field_id(index, "browse-certificate"),
            ),
        };
        let browse_label = self.text(cx, keys::SSH_BROWSE_KEY);
        let selector = browse_id.clone();
        let browse = button(
            browse_id,
            browse_label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .flex_shrink_0()
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(browse_label)
        .when(!disabled, |control| {
            control.on_click(cx.listener(move |this, _, window, cx| {
                this.browse_editor_jump_host_path(index, field, window, cx);
            }))
        });
        jump_labeled_control(
            field_id,
            label,
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(input(
                    state,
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
}

fn jump_hint_box(id: String, text: String, theme: Theme) -> AnyElement {
    let selector = id.clone();
    let aria_label = text.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .aria_label(aria_label)
        .p(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0))
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
        .into_any_element()
}
