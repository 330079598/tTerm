//! The jump-host route notice, its keyboard operation and its focus.
//!
//! A session that reached its shell through one or more jump hosts can show
//! the route once per connection. The notice explains the hops, offers the
//! same route as an OpenSSH command and lets the user turn the notice off for
//! later connections.

use gpui_kit::TestSupportExt as _;
use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, KeyDownEvent, MouseButton, Role, Toggled,
    Window, div, px,
};
use tterm_core::connections::quick_connect::JumpHostConnection;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::ssh::key_vault::is_vault_key_path;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{WAYPOINTS, icon};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_scrim, modal_shadow, modal_surface,
    modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use crate::app::binding::TabBinding;
use crate::app::binding::jump_route::JumpHostRouteInfo;
use crate::app::window::Prototype;

const DIALOG_WIDTH: f32 = 620.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;

pub(crate) const JUMP_HOST_INFO_DIALOG_ID: &str = "jump-host-info-dialog";
pub(crate) const JUMP_HOST_INFO_OVERLAY_ID: &str = "jump-host-info-overlay";
pub(crate) const JUMP_HOST_INFO_DONT_SHOW_ID: &str = "jump-host-info-dont-show";
pub(crate) const JUMP_HOST_INFO_COPY_COMMAND_ID: &str = "jump-host-info-copy-command";
pub(crate) const JUMP_HOST_INFO_CLOSE_ID: &str = "jump-host-info-close";

/// The notice's focus handles. They stay stable across renders, so Tab, Enter
/// and Space operate the same controls the pointer does.
pub(in crate::app::window) struct JumpInfoModal {
    pub(in crate::app::window) dialog: FocusHandle,
    pub(in crate::app::window) dont_show: FocusHandle,
    pub(in crate::app::window) copy: FocusHandle,
    pub(in crate::app::window) close: FocusHandle,
    restore: Option<FocusHandle>,
    initialized: bool,
}

impl JumpInfoModal {
    pub(super) fn new(cx: &mut Context<Prototype>) -> Self {
        Self {
            dialog: cx.focus_handle().tab_stop(false),
            dont_show: cx.focus_handle().tab_stop(true),
            copy: cx.focus_handle().tab_stop(true),
            close: cx.focus_handle().tab_stop(true),
            restore: None,
            initialized: false,
        }
    }
}

impl Prototype {
    /// The jump-host notice for the tab in sight, if its session earned one.
    pub(crate) fn jump_info_prompt(
        &mut self,
        binding: &TabBinding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prompt = self
            .ssh_prompts
            .active_jump_info(binding.tab_id())
            .cloned()?;
        self.prepare_jump_info_focus(window, cx);
        Some(self.jump_info_dialog(&prompt.route, prompt.dont_show_again, window, cx))
    }

    /// Consumes every key while the notice is open, so no key reaches a PTY
    /// or a workspace shortcut. Escape closes, Enter and Space operate the
    /// focused control, and Tab and Shift+Tab cycle only through the three.
    pub(crate) fn jump_info_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump_info_prompt_is_open() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.close_jump_info(window, cx),
            "enter" | "space" => self.activate_jump_info_control(window, cx),
            "tab" => {
                self.cycle_jump_info_focus(event.keystroke.modifiers.shift, window, cx);
            }
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// Forgets the modal focus once no jump-host notice remains.
    pub(crate) fn dismiss_jump_info_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ssh_prompts.jump_info_modal.initialized {
            return;
        }
        self.ssh_prompts.jump_info_modal.initialized = false;
        let restore = self.ssh_prompts.jump_info_modal.restore.take();
        self.restore_prompt_focus(restore, window, cx);
    }

    fn jump_info_prompt_is_open(&self) -> bool {
        self.active_tab_binding().is_some_and(|binding| {
            self.ssh_prompts
                .active_jump_info(binding.tab_id())
                .is_some()
        })
    }

    fn prepare_jump_info_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ssh_prompts.jump_info_modal.initialized {
            return;
        }
        self.ssh_prompts.jump_info_modal.initialized = true;
        self.ssh_prompts.jump_info_modal.restore = window.focused(cx);
        self.ssh_prompts.jump_info_modal.close.focus(window, cx);
    }

    fn cycle_jump_info_focus(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modal = &self.ssh_prompts.jump_info_modal;
        let controls = [&modal.dont_show, &modal.copy, &modal.close];
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    fn activate_jump_info_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .ssh_prompts
            .jump_info_modal
            .dont_show
            .is_focused(window)
        {
            let checked = self
                .active_tab_binding()
                .and_then(|binding| {
                    self.ssh_prompts
                        .active_jump_info(binding.tab_id())
                        .map(|prompt| prompt.dont_show_again)
                })
                .unwrap_or(false);
            self.toggle_jump_info_dont_show(!checked, cx);
        } else if self.ssh_prompts.jump_info_modal.copy.is_focused(window) {
            self.copy_jump_info_command(cx);
        } else {
            self.close_jump_info(window, cx);
        }
    }

    /// Closes the notice. A ticked "do not show this again" turns the setting
    /// off before the dialog disappears; the write is queued off the UI
    /// thread and the in-memory snapshot follows a successful save.
    fn close_jump_info(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            self.dismiss_jump_info_prompt(window, cx);
            return;
        };
        let tab_id = binding.tab_id().to_string();
        if let Some(prompt) = self.ssh_prompts.take_jump_info(&tab_id) {
            if prompt.dont_show_again {
                self.save_jump_info_off(cx);
            }
            self.dismiss_jump_info_prompt(window, cx);
        }
        cx.notify();
    }

    fn save_jump_info_off(&mut self, cx: &mut Context<Self>) {
        let config = self.factory.config.clone();
        let save = config.update(cx, |state, cx| {
            state.save_show_jump_host_connection_info(false, cx)
        });
        cx.spawn(async move |_, _| {
            if let Err(error) = save.await {
                eprintln!("tterm-gpui: failed to save the jump-host notice switch: {error}");
            }
        })
        .detach();
    }

    fn toggle_jump_info_dont_show(&mut self, checked: bool, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            return;
        };
        if self
            .ssh_prompts
            .set_jump_info_dont_show_again(binding.tab_id(), checked)
        {
            cx.notify();
        }
    }

    fn copy_jump_info_command(&self, cx: &mut Context<Self>) {
        let Some(binding) = self.active_tab_binding() else {
            return;
        };
        let command = self
            .ssh_prompts
            .active_jump_info(binding.tab_id())
            .map(|prompt| prompt.route.ssh_command());
        if let Some(command) = command {
            copy_text(&command, cx);
        }
    }

    fn copy_jump_info_value(&self, value: String, cx: &mut Context<Self>) {
        copy_text(&value, cx);
    }

    fn jump_info_dialog(
        &self,
        route: &JumpHostRouteInfo,
        dont_show_again: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.ui.theme;
        let viewport = window.viewport_size();
        let title = self.ssh_prompt_text(TranslationRequest::new(keys::JUMP_HOST_INFO_TITLE), cx);
        let description = self.ssh_prompt_text(
            TranslationRequest::new(keys::JUMP_HOST_INFO_DESCRIPTION)
                .count(route.jump_hosts.len() as f64),
            cx,
        );
        let header = self.jump_info_header(&title, &description);
        let route_list = self.jump_info_route(route, cx);
        let details = self.jump_info_details(route, cx);
        let checkbox = self.jump_info_checkbox(dont_show_again, cx);
        let buttons = self.jump_info_buttons(window, cx);

        let dialog = div()
            .id(JUMP_HOST_INFO_DIALOG_ID)
            .debug_selector(|| JUMP_HOST_INFO_DIALOG_ID.to_string())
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
            .child(header)
            .child(route_list)
            .child(details)
            .child(checkbox)
            .child(buttons);
        let trapped = dialog.focus_trap(
            "jump-host-info-focus-trap",
            &self.ssh_prompts.jump_info_modal.dialog,
        );
        // Clicking the scrim leaves the notice open, as the React dialog's
        // prevented interact-outside does.
        div()
            .id(JUMP_HOST_INFO_OVERLAY_ID)
            .debug_selector(|| JUMP_HOST_INFO_OVERLAY_ID.to_string())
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

    /// The route icon, title and how many hops the session went through.
    fn jump_info_header(&self, title: &str, description: &str) -> gpui_kit::Div {
        let colors = self.ui.theme.colors;
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .child(icon(WAYPOINTS, hsla(colors.primary, 1.0), 18.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_size(px(16.0))
                            .font_weight(gpui_kit::FontWeight(600.0))
                            .child(title.to_string()),
                    )
                    .child(
                        div()
                            .id("jump-host-info-description")
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .aria_label(description.to_string())
                            .text_size(px(12.0))
                            .line_height(px(20.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description.to_string())
                            .test_support(),
                    ),
            )
    }

    /// The numbered hop cards, in dialing order.
    fn jump_info_route(&self, route: &JumpHostRouteInfo, cx: &App) -> AnyElement {
        let mut route_list = div()
            .id("jump-host-info-route")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .aria_label(
                self.ssh_prompt_text(TranslationRequest::new(keys::JUMP_HOST_INFO_ROUTE), cx),
            );
        for (index, hop) in route.jump_hosts.iter().enumerate() {
            route_list = route_list.child(self.jump_info_hop(index, hop, cx));
        }
        route_list.test_support().into_any_element()
    }

    /// The target, the method and the OpenSSH command, each with Copy.
    fn jump_info_details(
        &self,
        route: &JumpHostRouteInfo,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let theme = self.ui.theme;
        let colors = theme.colors;
        let command = route.ssh_command();
        let details = [
            (keys::JUMP_HOST_INFO_TARGET, route.target_label()),
            (keys::JUMP_HOST_INFO_METHOD, "ProxyJump".to_string()),
            (keys::JUMP_HOST_INFO_SSH_COMMAND, command),
        ];
        let mut detail_list = div().flex().flex_col().gap(px(8.0)).w_full().min_w_0();
        for (label_key, value) in details {
            let label = self.ssh_prompt_text(TranslationRequest::new(label_key), cx);
            let arguments = [("label", ArgumentValue::Text(&label))];
            let copy_label = self.ssh_prompt_text(
                TranslationRequest::new(keys::JUMP_HOST_INFO_COPY_FIELD).arguments(&arguments),
                cx,
            );
            let copy_id = format!("jump-host-info-copy-{label_key}");
            let selector = copy_id.clone();
            let copied = value.clone();
            let copy = button(
                copy_id,
                copy_label.clone(),
                Variant::Ghost,
                ButtonSize::Sm,
                ButtonState::default(),
                theme,
            )
            .debug_selector(move || selector.clone())
            .role(Role::Button)
            .aria_label(copy_label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.copy_jump_info_value(copied.clone(), cx);
            }));
            detail_list = detail_list.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(label),
                            )
                            .child(copy),
                    )
                    .child(
                        div()
                            .id(format!("jump-host-info-value-{label_key}"))
                            .debug_selector(move || format!("jump-host-info-value-{label_key}"))
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .aria_label(value.clone())
                            .font_family("monospace")
                            .text_size(px(12.0))
                            .line_height(px(20.0))
                            .child(value)
                            .test_support(),
                    ),
            );
        }
        detail_list
    }

    /// The switch that turns the notice off for later connections.
    fn jump_info_checkbox(&self, checked: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.ui.theme.colors;
        let label = self.ssh_prompt_text(
            TranslationRequest::new(keys::JUMP_HOST_INFO_DONT_SHOW_AGAIN),
            cx,
        );
        div()
            .id(JUMP_HOST_INFO_DONT_SHOW_ID)
            .debug_selector(|| JUMP_HOST_INFO_DONT_SHOW_ID.to_string())
            .role(Role::CheckBox)
            .aria_label(label.clone())
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(&self.ssh_prompts.jump_info_modal.dont_show)
            .tab_index(0)
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .text_size(px(13.0))
            .on_click(cx.listener(|this, _, _, cx| {
                let checked = this
                    .active_tab_binding()
                    .and_then(|binding| {
                        this.ssh_prompts
                            .active_jump_info(binding.tab_id())
                            .map(|prompt| prompt.dont_show_again)
                    })
                    .unwrap_or(false);
                this.toggle_jump_info_dont_show(!checked, cx);
            }))
            .child(
                div()
                    .size(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .when(checked, |box_view| {
                        box_view
                            .bg(hsla(colors.primary, 1.0))
                            .text_color(hsla(colors.primary_foreground, 1.0))
                            .child("✓")
                    }),
            )
            .child(label)
            .test_support()
            .into_any_element()
    }

    /// Copy command and Close.
    fn jump_info_buttons(&self, window: &Window, cx: &mut Context<Self>) -> gpui_kit::Div {
        let theme = self.ui.theme;
        let copy_label = self.ssh_prompt_text(
            TranslationRequest::new(keys::JUMP_HOST_INFO_COPY_COMMAND),
            cx,
        );
        let close_label = self.ssh_prompt_text(TranslationRequest::new(keys::COMMON_CLOSE), cx);
        let copy_command = button(
            JUMP_HOST_INFO_COPY_COMMAND_ID,
            copy_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            jump_info_button_state(&self.ssh_prompts.jump_info_modal.copy, window),
            theme,
        )
        .debug_selector(|| JUMP_HOST_INFO_COPY_COMMAND_ID.to_string())
        .role(Role::Button)
        .aria_label(copy_label)
        .track_focus(&self.ssh_prompts.jump_info_modal.copy)
        .tab_index(1)
        .on_click(cx.listener(|this, _, _, cx| this.copy_jump_info_command(cx)));
        let close = button(
            JUMP_HOST_INFO_CLOSE_ID,
            close_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            jump_info_button_state(&self.ssh_prompts.jump_info_modal.close, window),
            theme,
        )
        .debug_selector(|| JUMP_HOST_INFO_CLOSE_ID.to_string())
        .role(Role::Button)
        .aria_label(close_label)
        .track_focus(&self.ssh_prompts.jump_info_modal.close)
        .tab_index(2)
        .on_click(cx.listener(|this, _, window, cx| this.close_jump_info(window, cx)));
        div()
            .flex()
            .justify_end()
            .gap(px(8.0))
            .child(copy_command)
            .child(close)
    }

    fn jump_info_hop(&self, index: usize, hop: &JumpHostConnection, cx: &App) -> AnyElement {
        let colors = self.ui.theme.colors;
        let arguments = [("index", ArgumentValue::Number((index + 1) as f64))];
        let badge = self.ssh_prompt_text(
            TranslationRequest::new(keys::JUMP_HOST_INFO_HOP).arguments(&arguments),
            cx,
        );
        let auth = self.ssh_prompt_text(TranslationRequest::new(auth_method_label(hop)), cx);
        let address = format!("{}:{}", hop.host, hop.port);
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .w_full()
            .min_w_0()
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(format!("jump-host-info-hop-{index}"))
                            .aria_label(badge.clone())
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .bg(hsla(colors.muted, 1.0))
                            .text_size(px(11.0))
                            .child(badge)
                            .test_support(),
                    )
                    .child(
                        div()
                            .id(format!("jump-host-info-auth-{index}"))
                            .aria_label(auth.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(auth)
                            .test_support(),
                    ),
            )
            .child(
                div()
                    .id(format!("jump-host-info-address-{index}"))
                    .debug_selector(move || format!("jump-host-info-address-{index}"))
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label(address.clone())
                    .font_family("monospace")
                    .text_size(px(13.0))
                    .child(address)
                    .test_support(),
            );
        if !hop.username.is_empty() {
            card = card.child(
                div()
                    .id(format!("jump-host-info-user-{index}"))
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label(hop.username.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(hop.username.clone())
                    .test_support(),
            );
        }
        if hop.auth_method == "key"
            && let Some(path) = &hop.private_key_path
        {
            let shown = if is_vault_key_path(path) {
                self.ssh_prompt_text(TranslationRequest::new(keys::KEY_VAULT_FROM_VAULT), cx)
            } else {
                path.clone()
            };
            let label = self.ssh_prompt_text(
                TranslationRequest::new(keys::JUMP_HOST_INFO_PRIVATE_KEY),
                cx,
            );
            card = card.child(
                div()
                    .id(format!("jump-host-info-key-{index}"))
                    .debug_selector(move || format!("jump-host-info-key-{index}"))
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .aria_label(format!("{label}: {shown}"))
                    .text_size(px(12.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(format!("{label}: {shown}"))
                    .test_support(),
            );
        }
        card.into_any_element()
    }
}

fn auth_method_label(hop: &JumpHostConnection) -> TranslationKey {
    match hop.auth_method.as_str() {
        "key" => keys::JUMP_HOST_INFO_KEY_AUTH,
        "agent" => keys::JUMP_HOST_INFO_AGENT_AUTH,
        "interactive" => keys::JUMP_HOST_INFO_INTERACTIVE_AUTH,
        "auto" => keys::JUMP_HOST_INFO_AUTO_AUTH,
        _ => keys::JUMP_HOST_INFO_PASSWORD_AUTH,
    }
}

fn copy_text(text: &str, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
}

fn jump_info_button_state(focus: &FocusHandle, window: &Window) -> ButtonState {
    ButtonState {
        focused: focus.is_focused(window),
        ..ButtonState::default()
    }
}
