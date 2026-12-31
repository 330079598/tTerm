//! The modal layer above the security page: the confirmation dialog and the
//! verification prompt.
//!
//! Each dialog traps focus and captures the keyboard, so Escape closes it and
//! Enter runs the action on its primary button. A dialog whose write is still
//! running stays open until the write reports back.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground, modal_scrim,
    modal_shadow, modal_surface, modal_viewport_frame,
};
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
/// The confirmation width Tauri's `sm:max-w-md` resolves to.
const CONFIRM_CARD_WIDTH: f32 = 448.0;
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
    let ModalParts {
        id,
        trap_id,
        title,
        description,
        body,
        footer,
        focus,
    } = parts;
    let header = dialog_header(theme, title, description, false);
    let card = div()
        .id(id)
        .debug_selector(move || id.to_string())
        .relative()
        .w(px(CARD_WIDTH))
        .max_w_full()
        .max_h(px(CARD_MAX_HEIGHT))
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, false))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .child(header)
        .child(
            // Only the body scrolls, so a dialog whose fields do not fit
            // keeps its action buttons inside the card.
            ScrollContainer::with_vertical_scrollbar(
                "settings-security-dialog-body-scroll",
                div()
                    .id("settings-security-dialog-body")
                    .flex()
                    .flex_col()
                    .min_h(px(0.0))
                    .flex_1()
                    .gap(px(14.0))
                    .child(body),
            ),
        )
        .child(div().flex().justify_end().gap(px(8.0)).child(footer));
    let trapped = card.focus_trap(trap_id, focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
            on_key(this, event, window, cx)
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

/// The destructive change waiting for confirmation.
fn confirm_dialog(page: &mut SecuritySetting, cx: &mut Context<SecuritySetting>) -> AnyElement {
    let theme = page.theme.with_card_alpha(1.0);
    let (title, description) = confirm_text(page, cx);
    let close_label = page.text(cx, keys::COMMON_CLOSE);
    let footer = confirm_footer(page, cx);
    let focus = page.focus.clone();
    let header = dialog_header(theme, title, description, true);
    let close_id = format!("{CONFIRM_DIALOG_ID}-close");
    let close = close_button(
        theme,
        close_id,
        close_label,
        cx.listener(|this, _, _, cx| {
            if !this.state.busy() {
                this.dismiss_confirm(cx);
            }
        }),
    );
    let card = div()
        .id(CONFIRM_DIALOG_ID)
        .debug_selector(|| CONFIRM_DIALOG_ID.to_string())
        .relative()
        .w(px(CONFIRM_CARD_WIDTH))
        .max_w_full()
        .max_h_full()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(modal_border(theme, true))
        .bg(modal_surface(theme))
        .text_color(modal_foreground(theme))
        .shadow(modal_shadow(theme))
        .p(px(24.0))
        .gap(px(16.0))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header)
        .child(div().flex().justify_end().gap(px(8.0)).child(footer))
        .child(close);
    let trapped = card.focus_trap(CONFIRM_TRAP_ID, &focus);
    div()
        .absolute()
        .inset_0()
        .occlude()
        .bg(modal_scrim(theme))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if !this.state.busy() {
                    this.dismiss_confirm(cx);
                }
            }),
        )
        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
            this.confirm_key(event, window, cx);
        }))
        .child(modal_viewport_frame(trapped))
        .into_any_element()
}

fn dialog_header(theme: Theme, title: String, description: String, destructive: bool) -> Div {
    let colors = theme.colors;
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(FontWeight(600.0));
    if destructive {
        title_row = title_row.child(
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0)),
        );
    }
    let mut header = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(title_row.child(title));
    if !description.is_empty() {
        header = header.child(description_block(theme, description));
    }
    header
}

fn description_block(theme: Theme, description: String) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in description.split('\n') {
        block = block.child(
            div()
                .min_h(px(20.0))
                .whitespace_normal()
                .child(line.to_owned()),
        );
    }
    block
}

fn close_button(
    theme: Theme,
    id: String,
    label: String,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let selector = id.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .p(px(4.0))
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .hover(move |style| style.opacity(1.0).bg(modal_close_hover(theme)))
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
        .on_click(on_click)
        .action_icon(X, hsla(colors.foreground, 1.0), 16.0)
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
    let theme = page.theme.with_card_alpha(1.0);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let accept = confirm_action_label(page, cx);
    let cancel_button = button(
        CONFIRM_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Default,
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
        ButtonSize::Default,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| CONFIRM_ACCEPT_ID.to_string())
    .role(gpui_kit::Role::Button)
    .aria_label(accept)
    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)));
    div()
        .flex()
        .gap(px(8.0))
        .child(cancel_button)
        .child(accept_button)
}

/// The confirmation's title and the question it asks.
pub(super) fn confirm_text(page: &SecuritySetting, cx: &App) -> (String, String) {
    let Some(confirm) = page.state.confirm.as_ref() else {
        return (String::new(), String::new());
    };
    let title = page.text(
        cx,
        match confirm {
            SecurityConfirmKind::ResetSavedPasswords => keys::security::RESET_TITLE,
            SecurityConfirmKind::RemoveRecoveryPassword => keys::security::REMOVE_RECOVERY,
            SecurityConfirmKind::DeleteSavedSecret { .. } => keys::security::DELETE_SAVED_SECRET,
            SecurityConfirmKind::DeleteSavedSecrets { keys: selected } => {
                if selected.len() == 1 {
                    keys::security::DELETE_SAVED_SECRET
                } else {
                    keys::security::DELETE_SAVED_SECRETS_TITLE
                }
            }
            SecurityConfirmKind::DeleteVaultKey { .. } => keys::security::KEYS_DELETE_TITLE,
            SecurityConfirmKind::DeleteVaultKeys { ids, .. } => {
                if ids.len() == 1 {
                    keys::security::KEYS_DELETE_TITLE
                } else {
                    keys::security::KEYS_DELETE_SELECTED_TITLE
                }
            }
            SecurityConfirmKind::DeleteKnownHosts { .. } => {
                keys::security::KNOWN_HOSTS_DELETE_TITLE
            }
        },
    );
    let description = match confirm {
        SecurityConfirmKind::ResetSavedPasswords => page.text(cx, keys::security::RESET_CONFIRM),
        SecurityConfirmKind::RemoveRecoveryPassword => {
            page.text(cx, keys::security::REMOVE_RECOVERY_CONFIRM)
        }
        SecurityConfirmKind::DeleteSavedSecret { label, .. } => page.translated(
            cx,
            TranslationRequest::new(keys::security::DELETE_SAVED_SECRET_CONFIRM)
                .arguments(&[("label", ArgumentValue::Text(label))]),
        ),
        SecurityConfirmKind::DeleteSavedSecrets { keys } => saved_secrets_question(page, keys, cx),
        SecurityConfirmKind::DeleteVaultKey { name, used_by, .. } => {
            delete_vault_key_question(page, name, used_by, cx)
        }
        SecurityConfirmKind::DeleteVaultKeys { ids, used_by } => {
            vault_keys_question(page, ids, used_by, cx)
        }
        SecurityConfirmKind::DeleteKnownHosts { ids, count } => {
            known_hosts_question(page, ids, *count, cx)
        }
    };
    (title, description)
}

/// The question for one saved password or for the whole selection.
fn saved_secrets_question(page: &SecuritySetting, keys: &[String], cx: &App) -> String {
    if keys.len() == 1
        && let Some(entry) = page
            .state
            .saved_secrets
            .iter()
            .find(|entry| entry.key == keys[0])
    {
        return page.translated(
            cx,
            TranslationRequest::new(keys::security::DELETE_SAVED_SECRET_CONFIRM)
                .arguments(&[("label", ArgumentValue::Text(&entry.label))]),
        );
    }
    page.translated(
        cx,
        TranslationRequest::new(keys::security::DELETE_SAVED_SECRETS_CONFIRM)
            .count(keys.len() as f64),
    )
}

/// The question for one key that may still be used by connections.
fn delete_vault_key_question(
    page: &SecuritySetting,
    name: &str,
    used_by: &[String],
    cx: &App,
) -> String {
    if used_by.is_empty() {
        return page.translated(
            cx,
            TranslationRequest::new(keys::security::KEYS_DELETE_CONFIRM)
                .arguments(&[("name", ArgumentValue::Text(name))]),
        );
    }
    let names = used_by.join(", ");
    page.translated(
        cx,
        TranslationRequest::new(keys::security::KEYS_DELETE_CONFIRM_USED).arguments(&[
            ("name", ArgumentValue::Text(name)),
            ("names", ArgumentValue::Text(&names)),
        ]),
    )
}

/// The question for one vault key or for the whole selection.
fn vault_keys_question(
    page: &SecuritySetting,
    ids: &[String],
    used_by: &[String],
    cx: &App,
) -> String {
    if ids.len() == 1
        && let Some(key) = page.state.vault_keys.iter().find(|key| key.id == ids[0])
    {
        return delete_vault_key_question(page, &key.name, &key.used_by, cx);
    }
    if used_by.is_empty() {
        return page.translated(
            cx,
            TranslationRequest::new(keys::security::KEYS_DELETE_SELECTED_CONFIRM)
                .count(ids.len() as f64),
        );
    }
    let names = used_by.join(", ");
    page.translated(
        cx,
        TranslationRequest::new(keys::security::KEYS_DELETE_SELECTED_CONFIRM_USED)
            .count(ids.len() as f64)
            .arguments(&[("names", ArgumentValue::Text(&names))]),
    )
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
