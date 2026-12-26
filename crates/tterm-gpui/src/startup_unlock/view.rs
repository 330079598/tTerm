//! Rendering for the startup unlock prompt: the header, the masked field and
//! the two footer buttons.
//!
//! The card follows `VaultStartupUnlockDialog.tsx`: the description explains
//! what the password is for, the primary button says whether it unlocks or
//! migrates, and a failed attempt leaves its reason inside the card.

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Div, FontWeight, MouseButton, ParentElement, Role, StatefulInteractiveElement,
    Styled, TestSupportExt as _, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_scrim, modal_shadow, modal_surface,
    modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::state::StartupUnlockVariant;
use super::{
    CANCEL_ID, DESCRIPTION_ID, DIALOG_ID, ERROR_ID, OVERLAY_ID, PASSWORD_ID, PASSWORD_LABEL_ID,
    SPINNER_ID, SUBMIT_ID, StartupUnlockDialog, TITLE_ID, TRAP_ID,
};

/// The card's width, Tauri's `sm:max-w-md` (28rem).
const CARD_WIDTH: f32 = 448.0;
const CARD_PADDING: f32 = 24.0;
const CARD_RADIUS: f32 = 8.0;
/// The spinner beside a running button's label.
const SPINNER_SIZE: f32 = 14.0;

/// The centred scrim and card.
pub(super) fn render(dialog: &StartupUnlockDialog, window: &Window, cx: &App) -> AnyElement {
    let title = dialog.text(keys::security::STARTUP_UNLOCK_TITLE);
    let description = dialog.text(description_key(dialog));
    let viewport = window.viewport_size();
    let card = div()
        .id(DIALOG_ID)
        .debug_selector(|| DIALOG_ID.to_string())
        .role(Role::Dialog)
        .relative()
        .flex()
        .flex_col()
        .w(modal_width(viewport, CARD_WIDTH))
        .max_h(modal_max_height(viewport, f32::from(viewport.height)))
        .gap(px(16.0))
        .p(px(CARD_PADDING))
        .rounded(px(CARD_RADIUS))
        .border(px(1.0))
        .border_color(modal_border(dialog.theme, false))
        .bg(modal_surface(dialog.theme))
        .text_color(modal_foreground(dialog.theme))
        .shadow(modal_shadow(dialog.theme))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(header(dialog.theme, title, description))
        .child(field(dialog, window, cx))
        .child(footer(dialog, window, cx))
        .test_support();
    // The trap is the card's parent so the card keeps its own place in the
    // element tree, which is what the layout tests find it by.
    let trapped = div().child(card).focus_trap(TRAP_ID, &dialog.focus);
    div()
        .id(OVERLAY_ID)
        .debug_selector(|| OVERLAY_ID.to_string())
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(modal_scrim(dialog.theme))
        // The React dialog prevents its interact-outside handler, so a click
        // on the scrim keeps the question rather than dropping it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(trapped)
        .into_any_element()
}

/// The title and the line explaining what the password is for.
fn header(theme: Theme, title: String, description: String) -> Div {
    let colors = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .id(TITLE_ID)
                .debug_selector(|| TITLE_ID.to_string())
                .aria_label(title.clone())
                .text_size(px(16.0))
                .line_height(px(20.0))
                .font_weight(FontWeight(600.0))
                .child(title)
                .test_support(),
        )
        .child(
            div()
                .id(DESCRIPTION_ID)
                .debug_selector(|| DESCRIPTION_ID.to_string())
                .aria_label(description.clone())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description)
                .test_support(),
        )
}

/// The labelled password field and, after a failed attempt, its reason.
fn field(dialog: &StartupUnlockDialog, window: &Window, cx: &App) -> AnyElement {
    let colors = dialog.theme.colors;
    let label = dialog.text(keys::security::MASTER_PASSWORD);
    let mut body = div()
        .id(PASSWORD_ID)
        .debug_selector(|| PASSWORD_ID.to_string())
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .id(PASSWORD_LABEL_ID)
                .debug_selector(|| PASSWORD_LABEL_ID.to_string())
                .aria_label(label.clone())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(500.0))
                .child(label)
                .test_support(),
        );
    if let Some(input) = &dialog.input {
        body = body.child(password_input(
            format!("{PASSWORD_ID}-reveal"),
            input,
            PasswordOptions {
                disabled: dialog.busy,
                theme: Some(dialog.theme),
                ..PasswordOptions::default()
            },
            window,
            cx,
        ));
    }
    if let Some(error) = dialog.error.as_deref() {
        body = body.child(
            div()
                .id(ERROR_ID)
                .debug_selector(|| ERROR_ID.to_string())
                .role(Role::Alert)
                .aria_label(error.to_string())
                .p(px(10.0))
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(colors.destructive, 0.4))
                .bg(hsla(colors.destructive, 0.1))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(error.to_string())
                .test_support(),
        );
    }
    body.into_any_element()
}

/// Skip or Cancel on the left, Migrate or Unlock on the right.
fn footer(dialog: &StartupUnlockDialog, window: &Window, cx: &App) -> Div {
    let theme = dialog.theme;
    let busy = dialog.busy;
    let can_submit = !busy && !dialog.typed_password(cx).is_empty();
    let cancel_label = dialog.text(cancel_key(dialog.variant));
    let submit_label = dialog.text(submit_key(dialog.is_migrating(), busy));

    let mut cancel = button(
        CANCEL_ID,
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled: busy,
            focused: dialog.cancel_focus.is_focused(window),
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel_label)
    .test_support()
    .track_focus(&dialog.cancel_focus)
    .tab_index(0);
    if !busy {
        // A running unlock owns the prompt, so Skip and Cancel do nothing
        // until it reports back.
        cancel = cancel.on_click({
            let this = dialog.this.clone();
            move |_, window, cx| {
                let _ = this.update(cx, |dialog, cx| dialog.close(window, cx));
            }
        });
    }

    let mut submit = button(
        SUBMIT_ID,
        "",
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled: !can_submit,
            focused: dialog.submit_focus.is_focused(window),
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| SUBMIT_ID.to_string())
    .role(Role::Button)
    .aria_label(submit_label.clone())
    .test_support()
    .track_focus(&dialog.submit_focus)
    .tab_index(1);
    if busy {
        submit = submit.child(spinner(
            SPINNER_ID,
            WorkingStyle::Ring,
            SPINNER_SIZE,
            hsla(theme.colors.primary_foreground, 1.0),
        ));
    }
    submit = submit.child(submit_label);
    if can_submit {
        submit = submit.on_click({
            let this = dialog.this.clone();
            move |_, window, cx| {
                let _ = this.update(cx, |dialog, cx| dialog.submit(window, cx));
            }
        });
    }

    div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(cancel)
        .child(submit)
}

/// The line under the title, which names what the password is for.
fn description_key(dialog: &StartupUnlockDialog) -> TranslationKey {
    match dialog.status.as_ref() {
        Some(status) if status.migration_pending => keys::security::MIGRATION_DESCRIPTION,
        Some(status) if status.storage_mode == "system" => {
            keys::security::STARTUP_RECOVERY_DESCRIPTION
        }
        _ if dialog.variant == StartupUnlockVariant::Action => keys::security::UNLOCK_DESCRIPTION,
        _ => keys::security::STARTUP_UNLOCK_DESCRIPTION,
    }
}

/// The word on the secondary button: a startup prompt skips, an action
/// prompt cancels the action.
fn cancel_key(variant: StartupUnlockVariant) -> TranslationKey {
    match variant {
        StartupUnlockVariant::Startup => keys::security::SKIP_STARTUP_UNLOCK,
        StartupUnlockVariant::Action => keys::COMMON_CANCEL,
    }
}

/// The word on the primary button, which also says what is running.
fn submit_key(migrating: bool, busy: bool) -> TranslationKey {
    match (migrating, busy) {
        (true, true) => keys::security::MIGRATING,
        (true, false) => keys::security::MIGRATE,
        (false, true) => keys::security::UNLOCKING,
        (false, false) => keys::security::UNLOCK,
    }
}
