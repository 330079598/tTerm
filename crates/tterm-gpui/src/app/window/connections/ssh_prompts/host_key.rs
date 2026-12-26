//! The host-key question, its keyboard operation and its focus.
//!
//! An SSH session that cannot prove it knows a host stops before signing in
//! and asks here. A changed key is called out as a mismatch with the saved
//! fingerprint beside it, because it may be an attack rather than a new host.

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, MouseButton, Role, Window, div, px,
};
use tterm_core::events::ssh::SshHostKeyPromptPayload;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{SERVER, TRIANGLE_ALERT, icon};
use tterm_ui::components::surface::{
    modal_border, modal_destructive_badge_bg, modal_foreground, modal_max_height,
    modal_recessed_surface, modal_scrim, modal_shadow, modal_surface, modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use crate::app::binding::TabBinding;
use crate::app::window::Prototype;

const DIALOG_WIDTH: f32 = 520.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;

pub(crate) const HOST_KEY_DIALOG_ID: &str = "host-key-dialog";
pub(crate) const HOST_KEY_OVERLAY_ID: &str = "host-key-overlay";
pub(crate) const HOST_KEY_TITLE_ID: &str = "host-key-title";
pub(crate) const HOST_KEY_INFO_ID: &str = "host-key-info";
pub(crate) const HOST_KEY_KNOWN_FINGERPRINT_ID: &str = "host-key-known-fingerprint";
pub(crate) const HOST_KEY_REJECT_ID: &str = "host-key-reject";
pub(crate) const HOST_KEY_TRUST_ID: &str = "host-key-trust";

/// The host-key dialog's focus handles. They stay stable across renders, so
/// Tab, Enter and Space operate the same buttons the pointer does.
pub(in crate::app::window) struct HostKeyModal {
    /// The dialog bounds the tab cycle; only its buttons are stops.
    pub(in crate::app::window) dialog: FocusHandle,
    pub(in crate::app::window) reject: FocusHandle,
    pub(in crate::app::window) trust: FocusHandle,
    /// The focus that belonged to the workspace before the first question.
    restore: Option<FocusHandle>,
    /// The question whose default focus is already in place, so a render
    /// never steals the keyboard from the user's Tab choice.
    request_id: Option<String>,
    initialized: bool,
}

impl HostKeyModal {
    pub(super) fn new(cx: &mut Context<Prototype>) -> Self {
        Self {
            dialog: cx.focus_handle().tab_stop(false),
            reject: cx.focus_handle().tab_stop(true),
            trust: cx.focus_handle().tab_stop(true),
            restore: None,
            request_id: None,
            initialized: false,
        }
    }
}

impl Prototype {
    /// The host-key question for the tab in sight, if its session asked one.
    pub(crate) fn host_key_prompt(
        &mut self,
        binding: &TabBinding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self
            .ssh_prompts
            .active_host_key(binding.tab_id())
            .cloned()?;
        self.prepare_host_key_focus(&prompt, window, cx);
        Some(self.host_key_dialog(&prompt, window, cx))
    }

    /// The host-key question a tunnel asked, if one is waiting.
    ///
    /// Tunnels are not tabs, so this dialog is shown above whatever the window
    /// displays: a tunnel can start on launch, from the tray menu or while the
    /// user reads another page.
    pub(crate) fn tunnel_host_key_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self.ssh_prompts.active_tunnel_host_key().cloned()?;
        self.prepare_host_key_focus(&prompt, window, cx);
        Some(self.host_key_dialog(&prompt, window, cx))
    }

    /// Consumes every key while a tunnel's question is open, so no key
    /// reaches a PTY or a workspace shortcut. The keys mean the same as in
    /// [`Self::host_key_modal_key`].
    pub(crate) fn tunnel_host_key_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ssh_prompts.active_tunnel_host_key().is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.answer_tunnel_host_key(false, window, cx),
            "enter" | "space" => {
                let trust = self.ssh_prompts.host_key_modal.trust.is_focused(window);
                self.answer_tunnel_host_key(trust, window, cx);
            }
            "tab" => {
                self.cycle_host_key_focus(event.keystroke.modifiers.shift, window, cx);
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Consumes every key while the question is open, so no key reaches a PTY
    /// or a workspace shortcut. Escape rejects, Enter and Space operate the
    /// focused button, and Tab and Shift+Tab cycle only through the two.
    pub(crate) fn host_key_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.host_key_prompt_is_open() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.answer_host_key(false, window, cx),
            "enter" | "space" => {
                let trust = self.ssh_prompts.host_key_modal.trust.is_focused(window);
                self.answer_host_key(trust, window, cx);
            }
            "tab" => {
                self.cycle_host_key_focus(event.keystroke.modifiers.shift, window, cx);
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Forgets the modal focus once no host-key question remains.
    pub(crate) fn dismiss_host_key_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ssh_prompts.host_key_modal.initialized {
            return;
        }
        self.ssh_prompts.host_key_modal.initialized = false;
        self.ssh_prompts.host_key_modal.request_id = None;
        let restore = self.ssh_prompts.host_key_modal.restore.take();
        self.restore_prompt_focus(restore, window, cx);
    }

    fn host_key_prompt_is_open(&self) -> bool {
        self.active_tab_binding()
            .is_some_and(|binding| self.ssh_prompts.active_host_key(binding.tab_id()).is_some())
    }

    /// Whether any host-key question is still waiting, of a tab or a tunnel.
    fn any_host_key_prompt_is_open(&self) -> bool {
        self.host_key_prompt_is_open() || self.ssh_prompts.active_tunnel_host_key().is_some()
    }

    fn answer_host_key(&mut self, trust: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            return;
        };
        let tab_id = binding.tab_id().to_string();
        let Some(prompt) = self.ssh_prompts.active_host_key(&tab_id).cloned() else {
            return;
        };
        self.ssh_prompts
            .expire_host_key(&tab_id, &prompt.request_id);
        if let Some(session_nonce) = binding.session().map(|session| session.session_nonce())
            && binding
                .scoped_state()
                .host_key_prompt()
                .is_some_and(|current| current.request_id == prompt.request_id)
        {
            binding.set_host_key_prompt(session_nonce, None);
        }
        self.reply_host_key(&prompt.request_id, trust);
        if !self.any_host_key_prompt_is_open() {
            self.dismiss_host_key_prompt(window, cx);
        }
        cx.notify();
    }

    /// Answers the question the dialog shows: a tunnel's while one waits,
    /// otherwise the tab in sight's. The pointer cannot tell them apart,
    /// because both are drawn by [`Self::host_key_dialog`].
    fn answer_host_key_dialog(&mut self, trust: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_prompts.active_tunnel_host_key().is_some() {
            self.answer_tunnel_host_key(trust, window, cx);
        } else {
            self.answer_host_key(trust, window, cx);
        }
    }

    /// Answers a tunnel's question and shows the next one, if a second tunnel
    /// asked while this one was open.
    fn answer_tunnel_host_key(&mut self, trust: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = self.ssh_prompts.active_tunnel_host_key().cloned() else {
            return;
        };
        self.ssh_prompts.expire_tunnel_host_key(&prompt.request_id);
        self.reply_host_key(&prompt.request_id, trust);
        if !self.any_host_key_prompt_is_open() {
            self.dismiss_host_key_prompt(window, cx);
        }
        cx.notify();
    }

    /// Sends the answer to the broker, which resumes or cancels the connection.
    fn reply_host_key(&self, request_id: &str, trust: bool) {
        let prompts = self.ssh_prompts.broker();
        if let Err(error) = prompts.reply_host_key(request_id, trust) {
            eprintln!("tterm-gpui: failed to answer the host key prompt {request_id}: {error}");
        }
    }

    fn prepare_host_key_focus(
        &mut self,
        prompt: &SshHostKeyPromptPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.ssh_prompts.host_key_modal.initialized {
            self.ssh_prompts.host_key_modal.initialized = true;
            self.ssh_prompts.host_key_modal.restore = window.focused(cx);
        }
        if self.ssh_prompts.host_key_modal.request_id.as_deref() == Some(prompt.request_id.as_str())
        {
            return;
        }
        self.ssh_prompts.host_key_modal.request_id = Some(prompt.request_id.clone());
        // Rejecting is the safe answer, so every new question starts there
        // until the user deliberately moves to Trust.
        self.ssh_prompts.host_key_modal.reject.focus(window, cx);
    }

    fn cycle_host_key_focus(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &self.ssh_prompts.host_key_modal;
        let controls = [&modal.reject, &modal.trust];
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    fn host_key_dialog(
        &self,
        prompt: &SshHostKeyPromptPayload,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.ui.theme;
        let viewport = window.viewport_size();
        let colors = theme.colors;
        let mismatch = prompt.reason == "mismatch";
        let title = self.ssh_prompt_text(
            TranslationRequest::new(if mismatch {
                keys::SSH_HOST_KEY_MISMATCH
            } else {
                keys::SSH_UNKNOWN_HOST_KEY
            }),
            cx,
        );
        let accent = if mismatch {
            hsla(colors.destructive, 1.0)
        } else {
            hsla(colors.foreground, 1.0)
        };
        let header_icon = if mismatch {
            div()
                .size(px(24.0))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .bg(modal_destructive_badge_bg(theme))
                .child(icon(TRIANGLE_ALERT, accent, 14.0))
                .into_any_element()
        } else {
            icon(SERVER, accent, 16.0).into_any_element()
        };
        let info = self.host_key_info(prompt, cx);
        let buttons = self.host_key_buttons(window, cx);

        let dialog = div()
            .id(HOST_KEY_DIALOG_ID)
            .debug_selector(|| HOST_KEY_DIALOG_ID.to_string())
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
            .border_color(modal_border(theme, mismatch))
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
                    .text_color(accent)
                    .child(header_icon)
                    .child(
                        div()
                            .id(HOST_KEY_TITLE_ID)
                            .debug_selector(|| HOST_KEY_TITLE_ID.to_string())
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .aria_label(title.clone())
                            .child(title)
                            .test_support(),
                    ),
            )
            .child(info)
            .child(buttons);
        let trapped = dialog.focus_trap(
            "host-key-focus-trap",
            &self.ssh_prompts.host_key_modal.dialog,
        );
        // Clicking the scrim leaves the question open, as the React dialog's
        // prevented interact-outside does.
        div()
            .id(HOST_KEY_OVERLAY_ID)
            .debug_selector(|| HOST_KEY_OVERLAY_ID.to_string())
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

    /// The monospace card naming the host, algorithm and fingerprints.
    fn host_key_info(&self, prompt: &SshHostKeyPromptPayload, cx: &App) -> AnyElement {
        let colors = self.ui.theme.colors;
        let rows = [
            (
                keys::SSH_HOST,
                format!("{}:{}", prompt.host, prompt.port),
                hsla(colors.foreground, 1.0),
            ),
            (
                keys::SSH_ALGORITHM,
                prompt.algorithm.clone(),
                hsla(colors.foreground, 1.0),
            ),
            (
                keys::SSH_FINGERPRINT,
                prompt.fingerprint.clone(),
                hsla(colors.foreground, 1.0),
            ),
        ];
        let mut info = div()
            .id(HOST_KEY_INFO_ID)
            .debug_selector(|| HOST_KEY_INFO_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .px(px(12.0))
            .py(px(10.0))
            .rounded(px(4.0))
            .bg(modal_recessed_surface(self.ui.theme))
            .font_family("monospace")
            .text_size(px(13.0))
            .line_height(px(21.0));
        for (label_key, value, color) in rows {
            info = info.child(self.host_key_row(label_key, &value, color, cx));
        }
        if let Some(known) = &prompt.known_fingerprint {
            info = info.child(
                div()
                    .id(HOST_KEY_KNOWN_FINGERPRINT_ID)
                    .debug_selector(|| HOST_KEY_KNOWN_FINGERPRINT_ID.to_string())
                    .w_full()
                    .min_w_0()
                    .aria_label(known.to_string())
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.host_key_row(
                        keys::SSH_KNOWN_FINGERPRINT,
                        known,
                        hsla(colors.destructive, 1.0),
                        cx,
                    )),
            );
        }
        info.into_any_element()
    }

    /// Reject and Trust, with the safe answer first.
    fn host_key_buttons(&self, window: &Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let theme = self.ui.theme;
        let reject_label = self.ssh_prompt_text(TranslationRequest::new(keys::SSH_REJECT), cx);
        let trust_label = self.ssh_prompt_text(TranslationRequest::new(keys::SSH_TRUST), cx);
        let reject = button(
            HOST_KEY_REJECT_ID,
            reject_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            host_key_button_state(&self.ssh_prompts.host_key_modal.reject, window),
            theme,
        )
        .debug_selector(|| HOST_KEY_REJECT_ID.to_string())
        .role(Role::Button)
        .aria_label(reject_label)
        .track_focus(&self.ssh_prompts.host_key_modal.reject)
        .tab_index(0)
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_host_key_dialog(false, window, cx);
        }));
        let trust = button(
            HOST_KEY_TRUST_ID,
            trust_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            host_key_button_state(&self.ssh_prompts.host_key_modal.trust, window),
            theme,
        )
        .debug_selector(|| HOST_KEY_TRUST_ID.to_string())
        .role(Role::Button)
        .aria_label(trust_label)
        .track_focus(&self.ssh_prompts.host_key_modal.trust)
        .tab_index(1)
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_host_key_dialog(true, window, cx);
        }));
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(reject)
            .child(trust)
    }

    fn host_key_row(
        &self,
        label: TranslationKey,
        value: &str,
        color: gpui_kit::Hsla,
        cx: &App,
    ) -> AnyElement {
        let label_text = self.ssh_prompt_text(TranslationRequest::new(label), cx);
        let value_id = format!("host-key-value-{}", label.as_str());
        let selector = value_id.clone();
        // Stack label and value so a full 50-character SHA-256 fingerprint gets
        // the whole card width, and wrap long unbroken values inside the card
        // instead of overflowing or truncating characters the user must verify.
        div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .w_full()
            .min_w_0()
            .text_color(color)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(format!("{label_text}:")),
            )
            .child(
                div()
                    .id(value_id)
                    .debug_selector(move || selector.clone())
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .child(value.to_string()),
            )
            .into_any_element()
    }
}

fn host_key_button_state(focus: &FocusHandle, window: &Window) -> ButtonState {
    ButtonState {
        focused: focus.is_focused(window),
        ..ButtonState::default()
    }
}
