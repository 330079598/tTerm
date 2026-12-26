//! The add/edit proxy dialog.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, KeyDownEvent, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::proxy::ProxyKind;
use tterm_core::proxy::forms::ProxyDraftError;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::tokens::theme::Theme;

use super::ProxySetting;
use super::dialog::{ModalParts, modal};
use super::view::{alert, field_error, hint, label, option_chip, state_badge};
use super::{
    CANCEL_ID, CLEAR_PASSWORD_ID, COMMAND_FIELD_ID, EDITOR_ERROR_ID, EDITOR_ID, EDITOR_TRAP_ID,
    HOST_FIELD_ID, KIND_CHOICES_ID, KIND_OPTION_PREFIX, NAME_FIELD_ID, PASSWORD_FIELD_ID,
    PASSWORD_SAVED_BADGE_ID, PORT_FIELD_ID, SAVE_ID, USERNAME_FIELD_ID,
};

/// The protocols in the order the editor offers them.
const KINDS: [ProxyKind; 3] = [ProxyKind::Socks5, ProxyKind::Http, ProxyKind::Command];

const ERROR_NAME_ID: &str = "settings-proxies-error-name";
const ERROR_HOST_ID: &str = "settings-proxies-error-host";
const ERROR_PORT_ID: &str = "settings-proxies-error-port";
const ERROR_COMMAND_ID: &str = "settings-proxies-error-command";
const ERROR_TOKEN_ID: &str = "settings-proxies-error-command-token";

pub(super) fn render(
    page: &mut ProxySetting,
    window: &Window,
    cx: &mut Context<ProxySetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let editing = page
        .editor
        .as_ref()
        .is_some_and(|editor| editor.draft.editing_id.is_some());
    let title = page.text(
        cx,
        if editing {
            keys::proxies::EDIT_TITLE
        } else {
            keys::proxies::NEW_TITLE
        },
    );
    let description = page.text(cx, keys::proxies::DIALOG_DESCRIPTION);
    let body = editor_body(page, window, cx);
    let footer = editor_footer(page, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: EDITOR_ID,
            trap_id: EDITOR_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        ProxySetting::editor_key,
    )
}

impl ProxySetting {
    /// Escape closes the editor, Enter saves it; both wait for a running save.
    fn editor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.saving {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_editor(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_editor(window, cx);
            }
            _ => {}
        }
    }
}

/// The inputs of the open editor, cloned so the body can translate labels
/// while it still borrows the page.
struct EditorInputs {
    name: Entity<InputState>,
    host: Entity<InputState>,
    port: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    command: Entity<InputState>,
    is_command: bool,
    has_saved_password: bool,
    shows_saved_badge: bool,
    password_disabled: bool,
}

fn editor_inputs(page: &ProxySetting) -> Option<EditorInputs> {
    let editor = page.editor.as_ref()?;
    Some(EditorInputs {
        name: editor.inputs.name.clone(),
        host: editor.inputs.host.clone(),
        port: editor.inputs.port.clone(),
        username: editor.inputs.username.clone(),
        password: editor.inputs.password.clone(),
        command: editor.inputs.command.clone(),
        is_command: editor.draft.kind == ProxyKind::Command,
        has_saved_password: editor.draft.saved_password,
        shows_saved_badge: editor.draft.saved_password && !editor.draft.clear_password,
        password_disabled: editor.draft.username.trim().is_empty(),
    })
}

fn editor_body(page: &mut ProxySetting, window: &Window, cx: &mut Context<ProxySetting>) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let Some(inputs) = editor_inputs(page) else {
        return div();
    };
    let error = page.state.editor_validation_error;
    let name_error = error == Some(ProxyDraftError::Name);
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(field(
            theme,
            NAME_FIELD_ID,
            page.text(cx, keys::proxies::FORM_NAME),
            text_input(theme, &inputs.name),
            name_error.then(|| {
                field_error(
                    theme,
                    ERROR_NAME_ID,
                    page.text(cx, keys::proxies::ERROR_NAME),
                )
            }),
        ))
        .child(kind_choices(page, cx));
    if inputs.is_command {
        body = body.child(command_field(page, &inputs, error, cx));
    } else {
        body = body.child(network_fields(page, &inputs, error, window, cx));
        if inputs.has_saved_password {
            body = body.child(clear_password_button(page, cx));
        }
    }
    if let Some(message) = page.state.editor_error.clone() {
        body = body.child(alert(theme, EDITOR_ERROR_ID, &message));
    }
    body
}

fn command_field(
    page: &ProxySetting,
    inputs: &EditorInputs,
    error: Option<ProxyDraftError>,
    cx: &App,
) -> Stateful<Div> {
    let theme = page.theme.with_card_alpha(1.0);
    let shows_error = matches!(
        error,
        Some(ProxyDraftError::Command | ProxyDraftError::CommandToken)
    );
    let mut field = field(
        theme,
        COMMAND_FIELD_ID,
        page.text(cx, keys::proxies::FORM_COMMAND),
        div()
            .font_family("monospace")
            .child(text_input(theme, &inputs.command)),
        shows_error.then(|| {
            let message = match error {
                Some(ProxyDraftError::CommandToken) => {
                    page.text(cx, keys::proxies::ERROR_COMMAND_TOKEN)
                }
                _ => page.text(cx, keys::proxies::ERROR_COMMAND),
            };
            let id = if Some(ProxyDraftError::CommandToken) == error {
                ERROR_TOKEN_ID
            } else {
                ERROR_COMMAND_ID
            };
            field_error(theme, id, message)
        }),
    );
    field = field.child(hint(theme, page.text(cx, keys::proxies::FORM_COMMAND_HINT)));
    field
}

/// The address and sign-in fields of an HTTP or SOCKS5 proxy.
fn network_fields(
    page: &ProxySetting,
    inputs: &EditorInputs,
    error: Option<ProxyDraftError>,
    window: &Window,
    cx: &mut Context<ProxySetting>,
) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let host_error = error == Some(ProxyDraftError::Host);
    let port_error = error == Some(ProxyDraftError::Port);
    let address = div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .child(div().flex_1().min_w(px(0.0)).child(field(
            theme,
            HOST_FIELD_ID,
            page.text(cx, keys::proxies::FORM_HOST),
            text_input(theme, &inputs.host),
            host_error.then(|| {
                field_error(
                    theme,
                    ERROR_HOST_ID,
                    page.text(cx, keys::proxies::ERROR_HOST),
                )
            }),
        )))
        .child(div().w(px(112.0)).child(field(
            theme,
            PORT_FIELD_ID,
            page.text(cx, keys::proxies::FORM_PORT),
            text_input(theme, &inputs.port),
            port_error.then(|| {
                field_error(
                    theme,
                    ERROR_PORT_ID,
                    page.text(cx, keys::proxies::ERROR_PORT),
                )
            }),
        )));
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(address)
        .child(sign_in_fields(page, inputs, window, cx))
}

fn sign_in_fields(
    page: &ProxySetting,
    inputs: &EditorInputs,
    window: &Window,
    cx: &mut Context<ProxySetting>,
) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let username = field(
        theme,
        USERNAME_FIELD_ID,
        page.text(cx, keys::proxies::FORM_USERNAME),
        text_input(theme, &inputs.username),
        None,
    );
    let password = password_input(
        format!("{PASSWORD_FIELD_ID}-reveal"),
        &inputs.password,
        PasswordOptions {
            theme: Some(theme),
            disabled: inputs.password_disabled,
            ..PasswordOptions::default()
        },
        window,
        cx,
    );
    let mut password_header = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(label(theme, page.text(cx, keys::proxies::FORM_PASSWORD)));
    if inputs.shows_saved_badge {
        password_header = password_header.child(state_badge(
            theme,
            PASSWORD_SAVED_BADGE_ID.to_string(),
            page.text(cx, keys::CONNECTION_SAVED_PASSWORD_BADGE),
        ));
    }
    div()
        .flex()
        .flex_1()
        .min_w(px(0.0))
        .items_start()
        .gap(px(12.0))
        .child(div().flex_1().min_w(px(0.0)).child(username))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .id(PASSWORD_FIELD_ID)
                .debug_selector(|| PASSWORD_FIELD_ID.to_string())
                .child(password_header)
                .child(password),
        )
}

fn clear_password_button(page: &ProxySetting, cx: &mut Context<ProxySetting>) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let clear = page.text(cx, keys::proxies::FORM_CLEAR_PASSWORD);
    let state = ButtonState {
        disabled: page
            .editor
            .as_ref()
            .is_some_and(|editor| editor.draft.clear_password),
        ..ButtonState::default()
    };
    let disabled = state.disabled;
    let mut button = button(
        CLEAR_PASSWORD_ID,
        clear.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        state,
        theme,
    )
    .debug_selector(|| CLEAR_PASSWORD_ID.to_string())
    .role(Role::Button)
    .aria_label(clear);
    if !disabled {
        button = button.on_click(cx.listener(|this, _, window, cx| {
            this.clear_saved_password(window, cx);
        }));
    }
    div().flex().child(button)
}

fn kind_choices(page: &ProxySetting, cx: &mut Context<ProxySetting>) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let selected = page
        .editor
        .as_ref()
        .map(|editor| editor.draft.kind)
        .unwrap_or(ProxyKind::Socks5);
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for kind in KINDS {
        chips = chips.child(option_chip(
            theme,
            format!("{KIND_OPTION_PREFIX}{}", kind_suffix(kind)),
            page.text(cx, kind_label(kind)),
            kind == selected,
            false,
            cx,
            move |this, window, cx| this.set_editor_kind(kind, window, cx),
        ));
    }
    div()
        .flex()
        .flex_col()
        .child(label(theme, page.text(cx, keys::proxies::FORM_KIND)))
        .child(
            div()
                .id(KIND_CHOICES_ID)
                .debug_selector(|| KIND_CHOICES_ID.to_string())
                .child(chips),
        )
}

fn kind_suffix(kind: ProxyKind) -> &'static str {
    match kind {
        ProxyKind::Socks5 => "socks5",
        ProxyKind::Http => "http",
        ProxyKind::Command => "command",
    }
}

fn kind_label(kind: ProxyKind) -> TranslationKey {
    match kind {
        ProxyKind::Socks5 => keys::proxies::KIND_SOCKS5,
        ProxyKind::Http => keys::proxies::KIND_HTTP,
        ProxyKind::Command => keys::proxies::KIND_COMMAND,
    }
}

fn editor_footer(page: &ProxySetting, cx: &mut Context<ProxySetting>) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let saving = page.state.saving;
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let save = page.text(cx, keys::COMMON_SAVE);
    let cancel_button = button(
        CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel)
    .on_click(cx.listener(|this, _, window, cx| this.cancel_editor(window, cx)));
    let save_state = ButtonState {
        disabled: saving,
        ..ButtonState::default()
    };
    let mut save_button = button(
        SAVE_ID,
        save.clone(),
        Variant::Default,
        ButtonSize::Sm,
        save_state,
        theme,
    )
    .debug_selector(|| SAVE_ID.to_string())
    .role(Role::Button)
    .aria_label(save);
    if !saving {
        save_button =
            save_button.on_click(cx.listener(|this, _, window, cx| this.submit_editor(window, cx)));
    }
    div()
        .flex()
        .gap(px(6.0))
        .child(cancel_button)
        .child(save_button)
}

fn text_input(theme: Theme, state: &Entity<InputState>) -> Div {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            ..InputOptions::default()
        },
    )
}

/// One labelled field with an optional inline validation message.
fn field(
    theme: Theme,
    id: &'static str,
    label_text: String,
    control: Div,
    error: Option<Stateful<Div>>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .flex_col()
        .child(label(theme, label_text))
        .child(control)
        .children(error)
}
