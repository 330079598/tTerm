//! The modal layer above the security page: the confirmation dialog and the
//! verification prompt.
//!
//! Each dialog traps focus and captures the keyboard, so Escape closes it and
//! Enter runs the action on its primary button. A dialog whose write is still
//! running stays open until the write reports back.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FocusHandle, FontWeight, KeyDownEvent, Role, Stateful, Window,
    div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::import_dialog;
use super::rename_dialog;
use super::state::SecurityConfirmKind;
use super::verification_dialog;
use super::{
    CONFIRM_ACCEPT_ID, CONFIRM_CANCEL_ID, CONFIRM_DIALOG_ID, CONFIRM_TRAP_ID, SecuritySetting,
};

/// The dialog width Tauri's `sm:max-w-lg` resolves to.
const CARD_WIDTH: f32 = 512.0;
/// Taller dialogs scroll their body instead of growing past the window.
const CARD_MAX_HEIGHT: f32 = 560.0;

/// One dialog's header, body and footer.
pub(super) struct ModalParts<'a> {
    pub(super) id: &'static str,
    pub(super) trap_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) body: AnyElement,
    pub(super) footer: Div,
    pub(super) focus: &'a FocusHandle,
}

/// The dialog that is open, if any, in the order the page checks them.
pub(super) fn render(
    page: &mut SecuritySetting,
    window: &Window,
    cx: &mut Context<SecuritySetting>,
) -> Option<AnyElement> {
    if page.state.confirm.is_some() {
        return Some(confirm_dialog(page, cx));
    }
    if page.state.verification.is_some() {
        return Some(verification_dialog::render(page, window, cx));
    }
    if page.state.import_key.is_some() {
        return Some(import_dialog::render(page, window, cx));
    }
    if page.state.rename_key.is_some() {
        return Some(rename_dialog::render(page, window, cx));
    }
    None
}

/// Draws the scrim and a centred card, trapping focus and keyboard shortcuts.
pub(super) fn modal(
    theme: Theme,
    parts: ModalParts<'_>,
    cx: &mut Context<SecuritySetting>,
    on_key: fn(&mut SecuritySetting, &KeyDownEvent, &mut Window, &mut Context<SecuritySetting>),
) -> AnyElement {
    let colors = theme.colors;
    let id = parts.id;
    let title = parts.title;
    let description = parts.description;
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_h(px(CARD_MAX_HEIGHT))
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .bg(hsla(colors.background, 1.0))
        .text_color(hsla(colors.foreground, 1.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .px(px(20.0))
                .py(px(16.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(20.0))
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
        .child(
            // Only the body scrolls, so a dialog whose fields do not fit
            // keeps its action buttons inside the card.
            div()
                .id("settings-security-dialog-body")
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .flex_1()
                .overflow_y_scroll()
                .gap(px(14.0))
                .px(px(20.0))
                .py(px(16.0))
                .child(parts.body),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.0))
                .px(px(20.0))
                .py(px(12.0))
                .border_t(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .child(parts.footer),
        );
    let trapped = card.focus_trap(parts.trap_id, parts.focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(trapped),
        )
        .into_any_element()
}

/// The destructive change waiting for confirmation.
fn confirm_dialog(page: &mut SecuritySetting, cx: &mut Context<SecuritySetting>) -> AnyElement {
    let theme = page.theme;
    let (title, description) = confirm_text(page, cx);
    let footer = confirm_footer(page, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: CONFIRM_DIALOG_ID,
            trap_id: CONFIRM_TRAP_ID,
            title,
            description,
            body: div().into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        SecuritySetting::confirm_key,
    )
}

impl SecuritySetting {
    /// Escape keeps the change from happening, Enter runs it.
    fn confirm_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.dismiss_confirm(cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.confirm(cx);
            }
            _ => {}
        }
    }
}

fn confirm_footer(page: &SecuritySetting, cx: &mut Context<SecuritySetting>) -> Div {
    let theme = page.theme;
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let accept = confirm_action_label(page, cx);
    let cancel_button = button(
        CONFIRM_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| CONFIRM_CANCEL_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(cancel)
    .on_click(cx.listener(|this, _, _, cx| this.dismiss_confirm(cx)));
    let accept_button = button(
        CONFIRM_ACCEPT_ID,
        accept.clone(),
        Variant::Destructive,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| CONFIRM_ACCEPT_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(accept)
    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)));
    div()
        .flex()
        .gap(px(6.0))
        .child(cancel_button)
        .child(accept_button)
}

/// The confirmation's title and the question it asks.
fn confirm_text(page: &SecuritySetting, cx: &App) -> (String, String) {
    let Some(confirm) = page.state.confirm.as_ref() else {
        return (String::new(), String::new());
    };
    let title = page.text(
        cx,
        match confirm {
            SecurityConfirmKind::SwitchToMemory => keys::security::MODE_MEMORY,
            SecurityConfirmKind::SwitchToSystem => keys::security::MODE_SYSTEM,
            SecurityConfirmKind::ResetSavedPasswords => keys::security::RESET_TITLE,
            SecurityConfirmKind::RemoveRecoveryPassword => keys::security::REMOVE_RECOVERY,
            SecurityConfirmKind::DeleteSavedSecret { .. } => keys::security::DELETE_SAVED_SECRET,
            SecurityConfirmKind::DeleteVaultKey { .. } => keys::security::KEYS_DELETE_TITLE,
            SecurityConfirmKind::DeleteKnownHosts { .. } => {
                keys::security::KNOWN_HOSTS_DELETE_TITLE
            }
        },
    );
    let description = match confirm {
        SecurityConfirmKind::SwitchToMemory => {
            page.text(cx, keys::security::MODE_DESCRIPTION_MEMORY)
        }
        SecurityConfirmKind::SwitchToSystem => {
            page.text(cx, keys::security::MODE_DESCRIPTION_SYSTEM)
        }
        SecurityConfirmKind::ResetSavedPasswords => page.text(cx, keys::security::RESET_CONFIRM),
        SecurityConfirmKind::RemoveRecoveryPassword => {
            page.text(cx, keys::security::REMOVE_RECOVERY_CONFIRM)
        }
        SecurityConfirmKind::DeleteSavedSecret { label, .. } => page.translated(
            cx,
            TranslationRequest::new(keys::security::DELETE_SAVED_SECRET_CONFIRM)
                .arguments(&[("label", ArgumentValue::Text(label))]),
        ),
        SecurityConfirmKind::DeleteVaultKey { name, .. } => page.translated(
            cx,
            TranslationRequest::new(keys::security::KEYS_DELETE_CONFIRM)
                .arguments(&[("name", ArgumentValue::Text(name))]),
        ),
        SecurityConfirmKind::DeleteKnownHosts { ids, count } => {
            known_hosts_question(page, ids, *count, cx)
        }
    };
    (title, description)
}

/// The question for one host key or for the whole selection.
fn known_hosts_question(page: &SecuritySetting, ids: &[i64], count: usize, cx: &App) -> String {
    if count == 1
        && let Some(entry) = page
            .state
            .known_hosts
            .iter()
            .find(|entry| ids.contains(&entry.id))
    {
        let host = format!("{}:{}", entry.host, entry.port);
        return page.translated(
            cx,
            TranslationRequest::new(keys::security::KNOWN_HOSTS_DELETE_CONFIRM)
                .arguments(&[("host", ArgumentValue::Text(&host))]),
        );
    }
    page.translated(
        cx,
        TranslationRequest::new(keys::security::KNOWN_HOSTS_DELETE_SELECTED_CONFIRM)
            .count(count as f64),
    )
}

/// The word on the confirmation's primary button.
fn confirm_action_label(page: &SecuritySetting, cx: &App) -> String {
    let key = match page.state.confirm.as_ref() {
        Some(SecurityConfirmKind::SwitchToMemory | SecurityConfirmKind::SwitchToSystem) => {
            keys::COMMON_OK
        }
        Some(SecurityConfirmKind::ResetSavedPasswords) => keys::security::RESET,
        Some(SecurityConfirmKind::RemoveRecoveryPassword) => keys::security::REMOVE_RECOVERY,
        _ => keys::COMMON_DELETE,
    };
    page.text(cx, key)
}

/// A footer button that is only clickable while its write is not running.
pub(super) fn dialog_button(
    theme: Theme,
    id: &'static str,
    label: String,
    variant: Variant,
    disabled: bool,
) -> Stateful<Div> {
    button(
        id,
        label.clone(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || id.to_string())
    .role(Role::Button)
    .aria_label(label)
}
