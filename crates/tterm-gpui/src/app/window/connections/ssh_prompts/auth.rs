//! The SSH authentication question, its fields, its keyboard operation and
//! its focus.
//!
//! The server may ask for one password or for several keyboard-interactive
//! answers. Each field is a real input state created for one request, so a
//! secret typed at a question that expired or was replaced never lingers in
//! the next dialog.

use gpui_kit::Focusable as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Role, Subscription,
    Window, div, px,
};
use tterm_core::events::ssh::{AuthPromptField, AuthPromptPayload};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::password_input::{PasswordOptions, password_input};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_recessed_surface, modal_scrim,
    modal_shadow, modal_surface, modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use crate::app::binding::TabBinding;
use crate::app::window::Prototype;

const DIALOG_WIDTH: f32 = 480.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;

pub(crate) const SSH_AUTH_DIALOG_ID: &str = "ssh-auth-dialog";
pub(crate) const SSH_AUTH_OVERLAY_ID: &str = "ssh-auth-overlay";
pub(crate) const SSH_AUTH_TITLE_ID: &str = "ssh-auth-title";
pub(crate) const SSH_AUTH_ENDPOINT_ID: &str = "ssh-auth-endpoint";
pub(crate) const SSH_AUTH_RETRY_ID: &str = "ssh-auth-retry";
pub(crate) const SSH_AUTH_FIELD_PREFIX: &str = "ssh-auth-field";
pub(crate) const SSH_AUTH_CANCEL_ID: &str = "ssh-auth-cancel";
pub(crate) const SSH_AUTH_SUBMIT_ID: &str = "ssh-auth-submit";

/// The authentication dialog's focus handles, fields and the focus that
/// belonged to the workspace before the dialog opened.
pub(in crate::app::window) struct AuthModal {
    pub(in crate::app::window) dialog: FocusHandle,
    pub(in crate::app::window) cancel: FocusHandle,
    pub(in crate::app::window) submit: FocusHandle,
    /// One input per server field, in the order the server asked.
    pub(in crate::app::window) inputs: Vec<Entity<InputState>>,
    /// The request the fields belong to, so a new request gets new fields.
    request_id: Option<String>,
    events: Vec<Subscription>,
    restore: Option<FocusHandle>,
    initialized: bool,
}

impl AuthModal {
    pub(super) fn new(cx: &mut Context<Prototype>) -> Self {
        Self {
            dialog: cx.focus_handle().tab_stop(false),
            cancel: cx.focus_handle().tab_stop(true),
            submit: cx.focus_handle().tab_stop(true),
            inputs: Vec::new(),
            request_id: None,
            events: Vec::new(),
            restore: None,
            initialized: false,
        }
    }

    /// The value of every field, in the order the server asked.
    fn answers(&self, cx: &App) -> Vec<String> {
        self.inputs
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect()
    }

    /// Wipes what the user typed and drops the field entities.
    fn clear_inputs(&mut self, window: &mut Window, cx: &mut Context<Prototype>) {
        for input in &self.inputs {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.inputs.clear();
        self.events.clear();
        self.request_id = None;
    }
}

impl Prototype {
    /// The authentication question for the tab in sight, if its session asked
    /// one.
    pub(crate) fn auth_prompt(
        &mut self,
        binding: &TabBinding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.ssh_prompts.active_auth(binding.tab_id()).cloned()?;
        self.prepare_auth_focus(&prompt, window, cx);
        Some(self.auth_dialog(&prompt, window, cx))
    }

    /// Consumes the dialog's own keys, so Escape, Enter and Tab answer the
    /// question instead of reaching a PTY or a workspace shortcut. Other keys
    /// stay with the focused field.
    pub(crate) fn auth_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.auth_prompt_is_open() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                self.cancel_auth(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "enter" => {
                self.submit_auth(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "tab" => {
                self.cycle_auth_focus(event.keystroke.modifiers.shift, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "space" if self.ssh_prompts.auth_modal.cancel.is_focused(window) => {
                self.cancel_auth(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "space" if self.ssh_prompts.auth_modal.submit.is_focused(window) => {
                self.submit_auth(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            _ => {}
        }
        true
    }

    /// Forgets the dialog's fields and gives the workspace its focus back.
    pub(crate) fn dismiss_auth_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh_prompts.auth_modal.clear_inputs(window, cx);
        if !self.ssh_prompts.auth_modal.initialized {
            return;
        }
        self.ssh_prompts.auth_modal.initialized = false;
        let restore = self.ssh_prompts.auth_modal.restore.take();
        self.restore_prompt_focus(restore, window, cx);
    }

    fn auth_prompt_is_open(&self) -> bool {
        self.active_tab_binding()
            .is_some_and(|binding| self.ssh_prompts.active_auth(binding.tab_id()).is_some())
    }

    /// Creates one input per server field for this request and focuses the
    /// first, so typing reaches the answer without another click.
    fn prepare_auth_focus(
        &mut self,
        prompt: &AuthPromptPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &mut self.ssh_prompts.auth_modal;
        if !modal.initialized {
            modal.initialized = true;
            modal.restore = window.focused(cx);
        }
        let current = modal.request_id.as_deref() == Some(prompt.request_id.as_str())
            && modal.inputs.len() == prompt.prompts.len();
        if current {
            return;
        }
        modal.clear_inputs(window, cx);
        let mut inputs = Vec::with_capacity(prompt.prompts.len());
        let mut events = Vec::with_capacity(prompt.prompts.len());
        for field in &prompt.prompts {
            let input = cx.new(|cx| InputState::new(window, cx).masked(!field.echo));
            let event = cx.subscribe_in(
                &input,
                window,
                |this: &mut Prototype, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.submit_auth(window, cx);
                    }
                },
            );
            inputs.push(input);
            events.push(event);
        }
        modal.inputs = inputs;
        modal.events = events;
        modal.request_id = Some(prompt.request_id.clone());
        if let Some(first) = modal.inputs.first() {
            first.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn submit_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            return;
        };
        let tab_id = binding.tab_id().to_string();
        let Some(prompt) = self.ssh_prompts.active_auth(&tab_id).cloned() else {
            return;
        };
        let answers = self.ssh_prompts.auth_modal.answers(cx);
        self.ssh_prompts.auth_modal.clear_inputs(window, cx);
        self.ssh_prompts.expire_auth(&tab_id, &prompt.request_id);
        let prompts = self.ssh_prompts.broker();
        if let Err(error) = prompts.reply_auth(&prompt.request_id, Some(answers)) {
            eprintln!(
                "tterm-gpui: failed to answer the authentication prompt {}: {error}",
                prompt.request_id
            );
        }
        if self.ssh_prompts.active_auth(&tab_id).is_none() {
            self.dismiss_auth_prompt(window, cx);
        }
        cx.notify();
    }

    fn cancel_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            return;
        };
        let tab_id = binding.tab_id().to_string();
        let Some(prompt) = self.ssh_prompts.active_auth(&tab_id).cloned() else {
            return;
        };
        self.ssh_prompts.auth_modal.clear_inputs(window, cx);
        self.ssh_prompts.expire_auth(&tab_id, &prompt.request_id);
        let prompts = self.ssh_prompts.broker();
        if let Err(error) = prompts.reply_auth(&prompt.request_id, None) {
            eprintln!(
                "tterm-gpui: failed to cancel the authentication prompt {}: {error}",
                prompt.request_id
            );
        }
        if self.ssh_prompts.active_auth(&tab_id).is_none() {
            self.dismiss_auth_prompt(window, cx);
        }
        cx.notify();
    }

    /// Moves through the fields and then Cancel and Continue, wrapping at the
    /// ends so Tab never leaves the dialog.
    fn cycle_auth_focus(&mut self, backwards: bool, window: &mut Window, cx: &mut Context<Self>) {
        let modal = &self.ssh_prompts.auth_modal;
        let mut controls = modal
            .inputs
            .iter()
            .map(|input| input.read(cx).focus_handle(cx))
            .collect::<Vec<_>>();
        controls.push(modal.cancel.clone());
        controls.push(modal.submit.clone());
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    fn auth_dialog(
        &self,
        prompt: &AuthPromptPayload,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.ui.theme;
        let viewport = window.viewport_size();
        let sudo = prompt.kind == "sudo";
        let title = self.auth_text(
            TranslationRequest::new(if sudo {
                keys::SSH_AUTH_PROMPT_SUDO_TITLE
            } else {
                keys::SSH_AUTH_PROMPT_TITLE
            }),
            cx,
        );
        let endpoint = format!("{}@{}:{}", prompt.username, prompt.host, prompt.port);
        let subtitle = match prompt.hop_index {
            Some(index) => {
                let arguments = [
                    ("index", ArgumentValue::Number(index as f64)),
                    ("endpoint", ArgumentValue::Text(&endpoint)),
                ];
                self.auth_text(
                    TranslationRequest::new(keys::SSH_AUTH_PROMPT_JUMP_HOST).arguments(&arguments),
                    cx,
                )
            }
            None => endpoint,
        };
        let hint = self.auth_text(
            TranslationRequest::new(if sudo {
                keys::SSH_AUTH_PROMPT_SUDO_HINT
            } else {
                keys::SSH_AUTH_PROMPT_HINT
            }),
            cx,
        );
        let cancel_label = self.auth_text(TranslationRequest::new(keys::COMMON_CANCEL), cx);
        let submit_label =
            self.auth_text(TranslationRequest::new(keys::SSH_AUTH_PROMPT_SUBMIT), cx);
        let retry = prompt.retry.then(|| {
            self.auth_text(
                TranslationRequest::new(keys::SSH_AUTH_PROMPT_SUDO_RETRY),
                cx,
            )
        });

        let mut form = self.auth_heading(&title, &subtitle);
        if let Some(info) = self.auth_server_info(prompt) {
            form = form.child(info);
        }
        if let Some(alert) = self.auth_retry(retry.as_deref()) {
            form = form.child(alert);
        }
        for (index, field) in prompt.prompts.iter().enumerate() {
            form = form.child(self.auth_field(
                index,
                field,
                prompt.kind == "password" || sudo,
                window,
                cx,
            ));
        }
        form = form.child(self.auth_hint(&hint));
        let buttons = self.auth_buttons(
            prompt.prompts.len(),
            &cancel_label,
            &submit_label,
            window,
            cx,
        );

        let dialog = div()
            .id(SSH_AUTH_DIALOG_ID)
            .debug_selector(|| SSH_AUTH_DIALOG_ID.to_string())
            .role(Role::Dialog)
            .aria_label(title)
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
            .child(form)
            .child(buttons);
        let trapped = dialog.focus_trap("ssh-auth-focus-trap", &self.ssh_prompts.auth_modal.dialog);
        // Clicking the scrim leaves the question open, as the React dialog's
        // prevented interact-outside does.
        div()
            .id(SSH_AUTH_OVERLAY_ID)
            .debug_selector(|| SSH_AUTH_OVERLAY_ID.to_string())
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

    /// The title and the endpoint, or the jump host and endpoint.
    fn auth_heading(&self, title: &str, subtitle: &str) -> gpui_kit::Div {
        let colors = self.ui.theme.colors;
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .id(SSH_AUTH_TITLE_ID)
                    .debug_selector(|| SSH_AUTH_TITLE_ID.to_string())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label(title.to_string())
                    .text_size(px(16.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(title.to_string())
                    .test_support(),
            )
            .child(
                div()
                    .id(SSH_AUTH_ENDPOINT_ID)
                    .debug_selector(|| SSH_AUTH_ENDPOINT_ID.to_string())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label(subtitle.to_string())
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(subtitle.to_string())
                    .test_support(),
            )
    }

    /// The server's own title and instructions, when it sent any.
    fn auth_server_info(&self, prompt: &AuthPromptPayload) -> Option<AnyElement> {
        if prompt.name.is_empty() && prompt.instructions.is_empty() {
            return None;
        }
        let colors = self.ui.theme.colors;
        let mut info = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .min_w_0()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .bg(modal_recessed_surface(self.ui.theme))
            .text_size(px(12.0))
            .line_height(px(20.0));
        if !prompt.name.is_empty() {
            info = info.child(
                div()
                    .id("ssh-auth-name")
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .font_weight(gpui_kit::FontWeight(500.0))
                    .aria_label(prompt.name.clone())
                    .child(prompt.name.clone())
                    .test_support(),
            );
        }
        if !prompt.instructions.is_empty() {
            info = info.child(
                div()
                    .id("ssh-auth-instructions")
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .aria_label(prompt.instructions.clone())
                    .child(prompt.instructions.clone())
                    .test_support(),
            );
        }
        Some(info.into_any_element())
    }

    /// The destructive notice under a rejected answer.
    fn auth_retry(&self, retry: Option<&str>) -> Option<AnyElement> {
        let retry = retry?;
        let colors = self.ui.theme.colors;
        Some(
            div()
                .id(SSH_AUTH_RETRY_ID)
                .debug_selector(|| SSH_AUTH_RETRY_ID.to_string())
                .role(Role::Alert)
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .aria_label(retry.to_string())
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(retry.to_string())
                .test_support()
                .into_any_element(),
        )
    }

    /// One labelled answer field: plain text when the server echoes it, a
    /// masked field with its reveal toggle otherwise.
    fn auth_field(
        &self,
        index: usize,
        field: &AuthPromptField,
        password_label: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.ui.theme;
        let colors = theme.colors;
        let id = format!("{SSH_AUTH_FIELD_PREFIX}-{index}");
        let selector = id.clone();
        let label = if password_label {
            self.auth_text(TranslationRequest::new(keys::SSH_AUTH_PROMPT_PASSWORD), cx)
        } else {
            let text = field.text.trim();
            if text.is_empty() {
                self.auth_text(TranslationRequest::new(keys::SSH_AUTH_PROMPT_RESPONSE), cx)
            } else {
                text.to_string()
            }
        };
        let input_state = &self.ssh_prompts.auth_modal.inputs[index];
        let control = if field.echo {
            input(
                input_state,
                InputOptions {
                    theme: Some(theme),
                    ..InputOptions::default()
                },
            )
            .into_any_element()
        } else {
            password_input(
                format!("{id}-reveal"),
                input_state,
                PasswordOptions {
                    theme: Some(theme),
                    ..PasswordOptions::default()
                },
                window,
                cx,
            )
            .into_any_element()
        };
        div()
            .id(id)
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .w_full()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(20.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(label),
            )
            .child(control)
            .into_any_element()
    }

    /// The line under the fields saying where the answers go.
    fn auth_hint(&self, hint: &str) -> AnyElement {
        let colors = self.ui.theme.colors;
        div()
            .id("ssh-auth-hint")
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .aria_label(hint.to_string())
            .text_size(px(12.0))
            .line_height(px(20.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(hint.to_string())
            .test_support()
            .into_any_element()
    }

    /// Cancel and Continue, after every field in the tab order.
    fn auth_buttons(
        &self,
        field_count: usize,
        cancel_label: &str,
        submit_label: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let theme = self.ui.theme;
        let cancel = button(
            SSH_AUTH_CANCEL_ID,
            cancel_label.to_string(),
            Variant::Outline,
            ButtonSize::Default,
            auth_button_state(&self.ssh_prompts.auth_modal.cancel, window),
            theme,
        )
        .debug_selector(|| SSH_AUTH_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label.to_string())
        .track_focus(&self.ssh_prompts.auth_modal.cancel)
        .tab_index(field_count as isize)
        .on_click(cx.listener(|this, _, window, cx| {
            this.cancel_auth(window, cx);
        }));
        let submit = button(
            SSH_AUTH_SUBMIT_ID,
            submit_label.to_string(),
            Variant::Default,
            ButtonSize::Default,
            auth_button_state(&self.ssh_prompts.auth_modal.submit, window),
            theme,
        )
        .debug_selector(|| SSH_AUTH_SUBMIT_ID.to_string())
        .role(Role::Button)
        .aria_label(submit_label.to_string())
        .track_focus(&self.ssh_prompts.auth_modal.submit)
        .tab_index(field_count as isize + 1)
        .on_click(cx.listener(|this, _, window, cx| {
            this.submit_auth(window, cx);
        }));
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(submit)
    }

    fn auth_text(&self, request: TranslationRequest<'_>, cx: &App) -> String {
        self.ssh_prompt_text(request, cx)
    }
}

fn auth_button_state(focus: &FocusHandle, window: &Window) -> ButtonState {
    ButtonState {
        focused: focus.is_focused(window),
        ..ButtonState::default()
    }
}
