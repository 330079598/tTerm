//! The proxy-command approval dialog, its keyboard operation and its focus.
//!
//! A proxy command from sync, a backup or an SSH config import runs on this
//! device only after the user allows it here. The dialog sits above the whole
//! window, including the settings and tunnel pages, because terminals, SFTP,
//! tunnels and monitoring all connect through proxies.

use std::sync::Arc;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, MouseButton, Role, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::proxy::approval::{
    RespondProxyCommandPromptInput, respond_proxy_command_prompt_service,
};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{SQUARE_TERMINAL, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_recessed_surface, modal_scrim,
    modal_shadow, modal_surface, modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use crate::app::window::Prototype;

const DIALOG_WIDTH: f32 = 520.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;
/// React's `max-h-40`: the command scrolls instead of growing the dialog.
const COMMAND_MAX_HEIGHT: f32 = 160.0;

pub(super) const PROXY_COMMAND_DIALOG_ID: &str = "proxy-command-dialog";
pub(super) const PROXY_COMMAND_OVERLAY_ID: &str = "proxy-command-overlay";
pub(super) const PROXY_COMMAND_TEXT_ID: &str = "proxy-command-text";
const PROXY_COMMAND_DESCRIPTION_ID: &str = "proxy-command-description";
const PROXY_COMMAND_REMEMBER_ID: &str = "proxy-command-remember";
pub(super) const PROXY_COMMAND_DENY_ID: &str = "proxy-command-deny";
pub(super) const PROXY_COMMAND_ALLOW_ID: &str = "proxy-command-allow";

/// The modal's focus handles. They stay stable across renders, so Tab, Enter
/// and Space operate the same buttons the pointer does.
pub(in crate::app::window) struct ProxyCommandModal {
    /// The dialog bounds the tab cycle; only its buttons are stops.
    pub(in crate::app::window) dialog: FocusHandle,
    pub(in crate::app::window) deny: FocusHandle,
    pub(in crate::app::window) allow: FocusHandle,
    /// The focus that belonged to the workspace before the first question.
    restore: Option<FocusHandle>,
    initialized: bool,
}

impl ProxyCommandModal {
    pub(super) fn new(cx: &mut Context<Prototype>) -> Self {
        Self {
            dialog: cx.focus_handle().tab_stop(false),
            deny: cx.focus_handle().tab_stop(true),
            allow: cx.focus_handle().tab_stop(true),
            restore: None,
            initialized: false,
        }
    }
}

impl Prototype {
    /// The proxy question above the workspace. The first frame that shows it
    /// captures the previous focus, and the frame after the last answer gives
    /// that focus back.
    pub(crate) fn proxy_command_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.ssh_prompts.proxy_prompt().is_none() {
            self.restore_proxy_command_focus(window, cx);
            return None;
        }
        self.prepare_proxy_command_focus(window, cx);
        Some(self.proxy_command_dialog(window, cx))
    }

    /// Consumes every key while the question is open, so no key reaches a PTY
    /// or a workspace shortcut. Escape refuses, Enter and Space operate the
    /// focused button, and Tab and Shift+Tab cycle only through the two.
    pub(crate) fn proxy_command_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ssh_prompts.proxy_prompt().is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.answer_proxy_command(false, cx),
            "enter" | "space" => {
                let allow = self.ssh_prompts.modal.allow.is_focused(window);
                self.answer_proxy_command(allow, cx);
            }
            "tab" => {
                self.cycle_proxy_command_focus(event.keystroke.modifiers.shift, window, cx);
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Answers the first question and shows the next one, if any. The broker
    /// persists an allowed command on the shared runtime, never on the window
    /// thread.
    fn answer_proxy_command(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(prompt) = self.ssh_prompts.proxy_prompt().cloned() else {
            return;
        };
        self.ssh_prompts.take_proxy(&prompt.request_id);
        let services = self.factory.sessions.services();
        let prompts = Arc::clone(&services.shared.prompts);
        let runtime = services.shared.runtime.clone();
        runtime.spawn(async move {
            let arguments = RespondProxyCommandPromptInput {
                request_id: prompt.request_id.clone(),
                allow,
            };
            if let Err(error) = respond_proxy_command_prompt_service(prompts, arguments).await {
                eprintln!(
                    "tterm-gpui: failed to answer the proxy command prompt {}: {error}",
                    prompt.request_id
                );
            }
        });
        cx.notify();
    }

    fn prepare_proxy_command_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_prompts.modal.initialized {
            return;
        }
        self.ssh_prompts.modal.initialized = true;
        self.ssh_prompts.modal.restore = window.focused(cx);
        self.ssh_prompts.modal.deny.focus(window, cx);
    }

    /// Gives the workspace its focus back once no question is left. A window
    /// that had none goes back to the active tab.
    fn restore_proxy_command_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ssh_prompts.modal.initialized {
            return;
        }
        self.ssh_prompts.modal.initialized = false;
        let restore = self.ssh_prompts.modal.restore.take();
        self.restore_prompt_focus(restore, window, cx);
    }

    fn cycle_proxy_command_focus(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &self.ssh_prompts.modal;
        let controls = [&modal.deny, &modal.allow];
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    fn proxy_command_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(prompt) = self.ssh_prompts.proxy_prompt().cloned() else {
            return div().into_any_element();
        };
        let theme = self.ui.theme;
        let viewport = window.viewport_size();
        let colors = theme.colors;
        let title = self.proxy_command_text(keys::PROXIES_COMMAND_PROMPT_TITLE, cx);
        let description = self.proxy_command_description(&prompt.proxy_name, cx);
        let remember = self.proxy_command_text(keys::PROXIES_COMMAND_PROMPT_REMEMBER, cx);
        let deny_label = self.proxy_command_text(keys::PROXIES_COMMAND_PROMPT_DENY, cx);
        let allow_label = self.proxy_command_text(keys::PROXIES_COMMAND_PROMPT_ALLOW, cx);
        let command = prompt.command;

        let deny = button(
            PROXY_COMMAND_DENY_ID,
            deny_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            proxy_button_state(&self.ssh_prompts.modal.deny, window),
            theme,
        )
        .debug_selector(|| PROXY_COMMAND_DENY_ID.to_string())
        .role(Role::Button)
        .aria_label(deny_label)
        .track_focus(&self.ssh_prompts.modal.deny)
        .tab_index(0)
        .on_click(cx.listener(|this, _, _, cx| this.answer_proxy_command(false, cx)));
        let allow = button(
            PROXY_COMMAND_ALLOW_ID,
            allow_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            proxy_button_state(&self.ssh_prompts.modal.allow, window),
            theme,
        )
        .debug_selector(|| PROXY_COMMAND_ALLOW_ID.to_string())
        .role(Role::Button)
        .aria_label(allow_label)
        .track_focus(&self.ssh_prompts.modal.allow)
        .tab_index(1)
        .on_click(cx.listener(|this, _, _, cx| this.answer_proxy_command(true, cx)));

        let dialog = div()
            .id(PROXY_COMMAND_DIALOG_ID)
            .debug_selector(|| PROXY_COMMAND_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, 720.0))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, false))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .w_full()
                    .min_w_0()
                    .text_size(px(16.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(icon(SQUARE_TERMINAL, hsla(colors.foreground, 1.0), 16.0))
                    .child(div().flex_1().min_w_0().whitespace_normal().child(title)),
            )
            .child(
                div()
                    .id(PROXY_COMMAND_DESCRIPTION_ID)
                    .debug_selector(|| PROXY_COMMAND_DESCRIPTION_ID.to_string())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(ScrollContainer::with_vertical_scrollbar(
                PROXY_COMMAND_TEXT_ID,
                div()
                    .id(PROXY_COMMAND_TEXT_ID)
                    .debug_selector(|| PROXY_COMMAND_TEXT_ID.to_string())
                    .w_full()
                    .min_w_0()
                    .max_h(px(COMMAND_MAX_HEIGHT))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(modal_recessed_surface(theme))
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .whitespace_normal()
                    .child(command),
            ))
            .child(
                div()
                    .id(PROXY_COMMAND_REMEMBER_ID)
                    .debug_selector(|| PROXY_COMMAND_REMEMBER_ID.to_string())
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(remember),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(deny)
                    .child(allow),
            );
        let trapped = dialog.focus_trap("proxy-command-focus-trap", &self.ssh_prompts.modal.dialog);
        // Clicking the scrim leaves the question open, like the React dialog's
        // prevented interact-outside.
        div()
            .id(PROXY_COMMAND_OVERLAY_ID)
            .debug_selector(|| PROXY_COMMAND_OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(theme))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(trapped)
            .into_any_element()
    }

    fn proxy_command_description(&self, proxy_name: &str, cx: &App) -> String {
        let arguments = [("name", ArgumentValue::Text(proxy_name))];
        let request =
            TranslationRequest::new(keys::PROXIES_COMMAND_PROMPT_DESCRIPTION).arguments(&arguments);
        self.proxy_command_translation(request, cx)
    }

    fn proxy_command_text(&self, key: TranslationKey, cx: &App) -> String {
        self.proxy_command_translation(TranslationRequest::new(key), cx)
    }

    fn proxy_command_translation(&self, request: TranslationRequest<'_>, cx: &App) -> String {
        self.ui
            .locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a proxy command prompt: {error}");
                request.key.as_str().to_string()
            })
    }
}

fn proxy_button_state(focus: &FocusHandle, window: &Window) -> ButtonState {
    ButtonState {
        focused: focus.is_focused(window),
        ..ButtonState::default()
    }
}
