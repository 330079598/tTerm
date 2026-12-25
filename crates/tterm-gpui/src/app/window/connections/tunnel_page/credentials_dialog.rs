//! The credentials dialog a tunnel start opens when a secret is missing.
//!
//! One masked field per request, keyed by host and secret kind, so a second
//! round that re-asks a single wrong passphrase keeps every other answer.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, Stateful, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::tunnel::credentials::CredentialKind;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::tokens::gpui::hsla;

use super::modal::{ModalParts, alert, modal};
use super::view::TunnelPageView;

/// The credentials dialog, its masked fields and its actions.
pub(crate) const CREDENTIALS_DIALOG_ID: &str = "tunnel-credentials-dialog";
pub(crate) const CREDENTIALS_TRAP_ID: &str = "tunnel-credentials-focus-trap";
pub(crate) const CREDENTIALS_INPUT_PREFIX: &str = "tunnel-credential-";
pub(crate) const CREDENTIALS_REMEMBER_ID: &str = "tunnel-credentials-remember";
pub(crate) const CREDENTIALS_CANCEL_ID: &str = "tunnel-credentials-cancel";
pub(crate) const CREDENTIALS_SUBMIT_ID: &str = "tunnel-credentials-submit";

pub(super) fn render(
    page: &TunnelPageView,
    window: &Window,
    cx: &mut Context<TunnelPageView>,
) -> AnyElement {
    let theme = page.theme;
    let Some(state) = page.credentials.as_ref() else {
        return div().into_any_element();
    };
    let title = page.text(cx, keys::tunnels::CREDENTIALS_TITLE);
    let description = page.text_arg(
        cx,
        keys::tunnels::CREDENTIALS_DESCRIPTION,
        "name",
        state.flow.rule.name.as_str(),
    );
    let body = body(page, window, cx);
    let footer = footer(page, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: CREDENTIALS_DIALOG_ID,
            trap_id: CREDENTIALS_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        TunnelPageView::credentials_key,
    )
}

impl TunnelPageView {
    /// Escape cancels the flow, Enter connects when every field has an answer.
    fn credentials_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .credentials
            .as_ref()
            .is_some_and(|state| state.flow.busy)
        {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.cancel_credentials(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_credentials(window, cx);
            }
            _ => {}
        }
    }
}

fn body(page: &TunnelPageView, window: &Window, cx: &mut Context<TunnelPageView>) -> Div {
    let theme = page.theme;
    let Some(state) = page.credentials.as_ref() else {
        return div();
    };
    let busy = state.flow.busy;
    let mut column = div().flex().flex_col().gap(px(12.0));
    for (index, request) in state.flow.requests.iter().enumerate() {
        let key = super::credentials::credential_field_key(request);
        let Some(input) = state.inputs.get(&key) else {
            continue;
        };
        let label_key = match request.kind {
            CredentialKind::Password => keys::tunnels::CREDENTIALS_PASSWORD,
            CredentialKind::Passphrase => keys::tunnels::CREDENTIALS_PASSPHRASE,
        };
        let label = page.text_arg(cx, label_key, "label", request.label.as_str());
        let input_id = format!("{CREDENTIALS_INPUT_PREFIX}{index}");
        let mut field = div()
            .id(input_id.clone())
            .debug_selector(move || input_id.clone())
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(5.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(FontWeight(500.0))
                    .child(label.clone()),
            )
            .child(div().child(password_input(
                format!("{CREDENTIALS_INPUT_PREFIX}{index}-reveal"),
                input,
                PasswordOptions {
                    theme: Some(theme),
                    disabled: busy,
                    ..PasswordOptions::default()
                },
                window,
                cx,
            )));
        if request.incorrect {
            field = field.child(alert(
                theme,
                format!("{CREDENTIALS_INPUT_PREFIX}{index}-incorrect"),
                &page.text(cx, keys::tunnels::CREDENTIALS_INCORRECT),
            ));
        }
        column = column.child(field);
    }
    if state.flow.has_password() {
        column = column.child(remember_choice(page, state.remember, busy, cx));
    }
    column
}

fn remember_choice(
    page: &TunnelPageView,
    checked: bool,
    busy: bool,
    cx: &mut Context<TunnelPageView>,
) -> Stateful<Div> {
    let colors = page.theme.colors;
    let label = page.text(cx, keys::tunnels::CREDENTIALS_REMEMBER);
    div()
        .id(CREDENTIALS_REMEMBER_ID)
        .debug_selector(|| CREDENTIALS_REMEMBER_ID.to_string())
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if checked {
            gpui_kit::Toggled::True
        } else {
            gpui_kit::Toggled::False
        })
        .flex()
        .items_start()
        .gap(px(8.0))
        .cursor_pointer()
        .when(busy, |choice| choice.opacity(0.5))
        .on_click(cx.listener(move |this, _, _, cx| {
            if !this
                .credentials
                .as_ref()
                .is_some_and(|state| state.flow.busy)
            {
                this.toggle_credentials_remember(cx);
            }
        }))
        .child(
            div()
                .mt(px(1.0))
                .size(px(16.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .when(checked, |checkbox| {
                    checkbox
                        .bg(hsla(colors.primary, 1.0))
                        .text_color(hsla(colors.primary_foreground, 1.0))
                        .child("✓")
                }),
        )
        .child(
            div()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .child(label),
        )
}

fn footer(page: &TunnelPageView, cx: &mut Context<TunnelPageView>) -> Div {
    let theme = page.theme;
    let Some(state) = page.credentials.as_ref() else {
        return div();
    };
    let busy = state.flow.busy;
    let complete = state.is_complete(cx);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let connect = page.text(cx, keys::tunnels::CREDENTIALS_CONNECT);
    let mut cancel_button = button(
        CREDENTIALS_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState {
            disabled: busy,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| CREDENTIALS_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel);
    if !busy {
        cancel_button = cancel_button
            .on_click(cx.listener(|this, _, window, cx| this.cancel_credentials(window, cx)));
    }
    let disabled = !complete || busy;
    let mut connect_button = button(
        CREDENTIALS_SUBMIT_ID,
        connect.clone(),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| CREDENTIALS_SUBMIT_ID.to_string())
    .role(Role::Button)
    .aria_label(connect);
    if !disabled {
        connect_button = connect_button
            .on_click(cx.listener(|this, _, window, cx| this.submit_credentials(window, cx)));
    }
    div()
        .flex()
        .gap(px(6.0))
        .child(cancel_button)
        .child(connect_button)
}
