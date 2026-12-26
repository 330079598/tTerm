//! The import-key dialog: choosing a private key from a file or a pasted
//! block, with its passphrase and optional certificate.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, KeyDownEvent, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::state::{ImportKeyDraft, ImportKeySource};
use super::view_common::{alert, field, hint, password_field, text_input};
use super::{
    IMPORT_CANCEL_ID, IMPORT_CERTIFICATE_BROWSE_ID, IMPORT_CERTIFICATE_ID, IMPORT_DIALOG_ID,
    IMPORT_ERROR_ID, IMPORT_NAME_ID, IMPORT_PASSPHRASE_ID, IMPORT_PATH_BROWSE_ID, IMPORT_PATH_ID,
    IMPORT_PEM_ID, IMPORT_REMEMBER_ID, IMPORT_SOURCE_FILE_ID, IMPORT_SOURCE_PASTE_ID,
    IMPORT_SUBMIT_ID, IMPORT_TRAP_ID, SecuritySetting,
};

use super::dialogs::{ModalParts, dialog_button, modal};

/// The import-key dialog, over whichever fields its source needs.
pub(super) fn render(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let Some(draft) = page.state.import_key.clone() else {
        return div().into_any_element();
    };
    let title = page.text(cx, keys::security::IMPORT_KEY_TITLE);
    let description = page.text(cx, keys::security::IMPORT_KEY_DESCRIPTION);
    let submitting = draft.submitting;
    let body = import_body(page, &draft, submitting, window, cx);
    let footer = import_footer(page, submitting, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: IMPORT_DIALOG_ID,
            trap_id: IMPORT_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        SecuritySetting::import_key,
    )
}

impl SecuritySetting {
    /// Escape closes the import dialog, Enter imports what it holds.
    fn import_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .state
            .import_key
            .as_ref()
            .is_some_and(|draft| draft.submitting)
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_import_key(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_typed_import(cx);
            }
            _ => {}
        }
    }
}

fn import_body(
    page: &mut SecuritySetting,
    draft: &ImportKeyDraft,
    submitting: bool,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let pasting = draft.source == ImportKeySource::Paste;
    let file_label = page.text(cx, keys::security::IMPORT_KEY_FILE);
    let paste_chip = page.text(cx, keys::security::IMPORT_KEY_PASTE);
    let paste_label = page.text(cx, keys::security::IMPORT_KEY_PASTE_LABEL);
    let browse = page.text(cx, keys::security::IMPORT_KEY_BROWSE);
    let name_label = page.text(cx, keys::security::IMPORT_KEY_NAME);
    let passphrase_label = page.text(cx, keys::security::IMPORT_KEY_PASSPHRASE);
    let passphrase_hint = page.text(cx, keys::security::IMPORT_KEY_PASSPHRASE_HINT);
    let remember_label = page.text(cx, keys::security::IMPORT_KEY_REMEMBER_PASSPHRASE);
    let certificate_label = page.text(cx, keys::security::IMPORT_KEY_CERTIFICATE);
    let certificate_hint = page.text(cx, keys::security::IMPORT_KEY_CERTIFICATE_HINT);
    let passphrase_text = page.input_text(cx, |inputs| &inputs.import_passphrase);
    let mut body = div().flex().flex_col().gap(px(12.0)).child(
        div()
            .flex()
            .gap(px(6.0))
            .child(source_chip(
                theme,
                IMPORT_SOURCE_FILE_ID,
                file_label.clone(),
                !pasting,
                submitting,
                ImportKeySource::File,
                cx,
            ))
            .child(source_chip(
                theme,
                IMPORT_SOURCE_PASTE_ID,
                paste_chip,
                pasting,
                submitting,
                ImportKeySource::Paste,
                cx,
            )),
    );
    if pasting {
        if let Some(input) = page.input(|inputs| &inputs.import_pem) {
            body = body.child(field(
                theme,
                paste_label.clone(),
                text_input(theme, IMPORT_PEM_ID, &input, submitting).into_any_element(),
            ));
        }
    } else if let Some(input) = page.input(|inputs| &inputs.import_path) {
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(div().flex().min_w(px(0.0)).flex_1().child(text_input(
                theme,
                IMPORT_PATH_ID,
                &input,
                submitting,
            )))
            .child(action_button(
                theme,
                IMPORT_PATH_BROWSE_ID,
                &browse,
                submitting,
                cx,
                |this, window, cx| this.browse_import_file(false, window, cx),
            ));
        body = body.child(field(theme, file_label, row.into_any_element()));
    }
    if let Some(input) = page.input(|inputs| &inputs.import_name) {
        body = body.child(field(
            theme,
            name_label,
            text_input(theme, IMPORT_NAME_ID, &input, submitting).into_any_element(),
        ));
    }
    if let Some(input) = page.input(|inputs| &inputs.import_passphrase) {
        body = body.child(field(
            theme,
            passphrase_label,
            password_field(theme, IMPORT_PASSPHRASE_ID, &input, submitting, window, cx)
                .into_any_element(),
        ));
        body = body.child(hint(theme, passphrase_hint));
        body = body.child(remember_row(
            page,
            &passphrase_text,
            submitting,
            remember_label,
            cx,
        ));
    }
    if let Some(input) = page.input(|inputs| &inputs.import_certificate) {
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(div().flex().min_w(px(0.0)).flex_1().child(text_input(
                theme,
                IMPORT_CERTIFICATE_ID,
                &input,
                submitting,
            )))
            .child(action_button(
                theme,
                IMPORT_CERTIFICATE_BROWSE_ID,
                &browse,
                submitting,
                cx,
                |this, window, cx| this.browse_import_file(true, window, cx),
            ));
        body = body
            .child(field(theme, certificate_label, row.into_any_element()))
            .child(hint(theme, certificate_hint));
    }
    if let Some(error) = draft.error.clone() {
        body = body.child(alert(theme, IMPORT_ERROR_ID, &error));
    }
    div().flex().flex_col().gap(px(10.0)).child(body)
}

/// One of the two key sources, drawn as a bordered chip.
fn source_chip(
    theme: Theme,
    id: &'static str,
    label: String,
    selected: bool,
    disabled: bool,
    source: ImportKeySource,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(28.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(label.clone())
        .on_click(cx.listener(move |this, _, _, cx| {
            if !disabled {
                this.set_import_source(source, cx);
            }
        }))
        .child(label)
}

/// The "keep the passphrase" switch, disabled until one is typed.
fn remember_row(
    page: &SecuritySetting,
    passphrase: &str,
    submitting: bool,
    label: String,
    cx: &mut Context<SecuritySetting>,
) -> Stateful<Div> {
    let theme = page.theme.with_card_alpha(1.0);
    let colors = theme.colors;
    let checked = page
        .state
        .import_key
        .as_ref()
        .is_some_and(|draft| draft.remember_passphrase)
        && !passphrase.is_empty();
    let disabled = submitting || passphrase.is_empty();
    let entity = cx.entity().downgrade();
    let control = switch(
        IMPORT_REMEMBER_ID,
        SwitchState {
            checked,
            disabled,
            ..SwitchState::default()
        },
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| this.set_import_remember(next, cx));
        },
    )
    .flex_shrink_0()
    .debug_selector(|| IMPORT_REMEMBER_ID.to_string())
    .accessibility_label(label.clone());
    div()
        .id(IMPORT_REMEMBER_ID)
        .debug_selector(|| IMPORT_REMEMBER_ID.to_string())
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(control)
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(label),
        )
}

fn import_footer(
    page: &SecuritySetting,
    submitting: bool,
    cx: &mut Context<SecuritySetting>,
) -> Div {
    let theme = page.theme.with_card_alpha(1.0);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let submit = page.text(cx, keys::security::IMPORT_KEY_SUBMIT);
    let cancel_button = dialog_button(
        theme,
        IMPORT_CANCEL_ID,
        cancel,
        Variant::Outline,
        submitting,
    );
    let submit_button = dialog_button(
        theme,
        IMPORT_SUBMIT_ID,
        submit,
        Variant::Default,
        submitting,
    );
    let footer = div().flex().gap(px(6.0));
    if submitting {
        return footer.child(cancel_button).child(submit_button);
    }
    footer
        .child(cancel_button.on_click(cx.listener(|this, _, window, cx| {
            this.close_import_key(window, cx);
        })))
        .child(submit_button.on_click(cx.listener(|this, _, _, cx| this.submit_typed_import(cx))))
}

/// The bordered action the import and rename bodies share.
fn action_button(
    theme: Theme,
    id: &'static str,
    label: &str,
    disabled: bool,
    cx: &mut Context<SecuritySetting>,
    on_click: impl Fn(&mut SecuritySetting, &mut Window, &mut Context<SecuritySetting>) + 'static,
) -> Stateful<Div> {
    let state = ButtonState {
        disabled,
        ..ButtonState::default()
    };
    let button = button(
        id,
        label.to_string(),
        Variant::Outline,
        ButtonSize::Sm,
        state,
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label.to_string());
    if disabled {
        return button;
    }
    button.on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
}
