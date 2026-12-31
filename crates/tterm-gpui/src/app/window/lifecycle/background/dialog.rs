//! The close, quit and final-save dialogs, their keyboard operation and focus.

use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, KeyDownEvent, MouseButton, Role, Stateful, Toggled, Window, div,
    px,
};
use tterm_core::events::background::QuitBlockers;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{TRIANGLE_ALERT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_close_hover, modal_destructive_badge_bg, modal_foreground,
    modal_max_height, modal_scrim, modal_shadow, modal_surface, modal_width,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

use super::{Action, Prototype, Request};

const DIALOG_WIDTH: f32 = 448.0;
const DIALOG_PADDING: f32 = 24.0;
const DIALOG_RADIUS: f32 = 8.0;
const NAMED_FILES: usize = 5;

const CLOSE_REQUEST_DIALOG_ID: &str = "close-request-dialog";
const CLOSE_REQUEST_CANCEL_ID: &str = "close-request-cancel";
const CLOSE_REQUEST_QUIT_ID: &str = "close-request-quit";
const CLOSE_REQUEST_BACKGROUND_ID: &str = "close-request-background";
const QUIT_GUARD_DIALOG_ID: &str = "quit-guard-dialog";
const QUIT_GUARD_CANCEL_ID: &str = "quit-guard-cancel";
const QUIT_GUARD_QUIT_ID: &str = "quit-guard-quit";
const REMEMBER_ID: &str = "close-request-remember";
const SAVE_ERROR_ID: &str = "close-request-save-error";
const SAVE_RETRY_ID: &str = "close-request-save-retry";
const CLOSE_ERROR_DIALOG_ID: &str = "close-error-dialog";
const CLOSE_ERROR_RETRY_ID: &str = "close-error-retry";
const CLOSE_ERROR_CANCEL_ID: &str = "close-error-cancel";

fn translated(locale: &Locale, request: TranslationRequest<'_>) -> String {
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a close or quit prompt: {error}");
        request.key.as_str().to_string()
    })
}

fn cancel_background_request(
    this: &mut Prototype,
    window: &mut Window,
    cx: &mut Context<Prototype>,
) {
    if !this.background.saving {
        this.answer_background_request(Action::Cancel, window, cx);
    }
}

fn dismiss_close_error(this: &mut Prototype, window: &mut Window, cx: &mut Context<Prototype>) {
    if !this.background.saving {
        this.continue_after_failed_close(window, cx);
    }
}

fn close_button(
    theme: Theme,
    id: String,
    label: String,
    cx: &mut Context<Prototype>,
    on_click: impl Fn(&mut Prototype, &mut Window, &mut Context<Prototype>) + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    let hover = modal_close_hover(theme);
    let icon_color = hsla(colors.foreground, 1.0);
    let selector = id.clone();
    let aria = label.clone();
    let tooltip = label;
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .absolute()
        .top(px(16.0))
        .right(px(16.0))
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .opacity(0.7)
        .cursor_pointer()
        .hover(move |style| style.opacity(1.0).bg(hover))
        .role(Role::Button)
        .aria_label(aria)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .action_icon(X, icon_color, 16.0)
}

fn dialog_title(theme: Theme, title: String, destructive: bool) -> Div {
    let colors = theme.colors;
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_size(px(18.0))
        .line_height(px(22.0))
        .font_weight(gpui_kit::FontWeight(600.0));
    if destructive {
        row = row.child(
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
    row.child(title)
}

fn description_lines(theme: Theme, lines: Vec<String>) -> Div {
    let mut block = div()
        .flex()
        .flex_col()
        .w_full()
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0));
    for line in lines {
        block = block.child(div().min_h(px(20.0)).whitespace_normal().child(line));
    }
    block
}

impl Prototype {
    /// The dialog the window renders above its content. The first frame that
    /// shows it captures the previous focus and puts the keyboard on a safe
    /// control.
    pub(crate) fn background_prompt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.background.pending.is_pending() {
            self.prepare_background_focus(window, cx);
            Some(self.background_dialog(window, cx))
        } else if self.close_error.is_some() {
            self.prepare_background_focus(window, cx);
            Some(self.close_error_dialog(window, cx))
        } else {
            None
        }
    }

    /// Consumes every key while the confirmation is open. Escape cancels;
    /// Enter and Space operate the focused control. Tab and Shift+Tab cycle
    /// only through the controls this prompt offers, and no key reaches a PTY
    /// or a workspace shortcut.
    pub(crate) fn background_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.background_modal_active() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.close_error.is_some() {
                    self.continue_after_failed_close(window, cx);
                } else {
                    self.answer_background_request(Action::Cancel, window, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
            }
            "enter" | "space" => {
                self.activate_background_control(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            "tab" => {
                self.cycle_background_focus(event.keystroke.modifiers.shift, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            _ => {
                window.prevent_default();
                cx.stop_propagation();
            }
        }
        true
    }

    fn prepare_background_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.background.focus_initialized {
            return;
        }
        self.background.focus_initialized = true;
        self.background.restore_focus = window.focused(cx);
        let focus = if self.close_error.is_some() || self.background.save_error.is_some() {
            &self.background.focus.retry
        } else {
            match self.background.pending.request() {
                Some(Request::Close) => &self.background.focus.background,
                Some(Request::Quit) | None => &self.background.focus.cancel,
            }
        };
        focus.focus(window, cx);
    }

    /// Moves focus within the controls the open prompt actually offers, so
    /// Tab never lands on hidden controls or the workspace below.
    fn cycle_background_focus(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = &self.background.focus;
        let mut controls = Vec::new();
        if self.close_error.is_some() {
            controls.push(&focus.retry);
            controls.push(&focus.cancel);
        } else {
            match self.background.pending.request() {
                Some(Request::Close) => {
                    controls.push(&focus.cancel);
                    controls.push(&focus.quit);
                    controls.push(&focus.background);
                    controls.push(&focus.remember);
                }
                Some(Request::Quit) | None => {
                    controls.push(&focus.cancel);
                    controls.push(&focus.quit);
                }
            }
            if self.background.save_error.is_some() {
                controls.push(&focus.retry);
            }
        }
        let current = controls.iter().position(|handle| handle.is_focused(window));
        let next = match (current, backwards) {
            (Some(0), true) | (None, true) => controls.len() - 1,
            (Some(index), true) => index - 1,
            (Some(index), false) => (index + 1) % controls.len(),
            (None, false) => 0,
        };
        controls[next].focus(window, cx);
    }

    /// Restores the focus that belonged to the workspace before the prompt.
    pub(super) fn close_background_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.background.focus_initialized = false;
        self.background.save_error = None;
        self.background.retry_action = None;
        self.background.remember = false;
        if let Some(focus) = self.background.restore_focus.take() {
            focus.focus(window, cx);
        } else {
            self.tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .focus(window, cx);
        }
    }

    fn activate_background_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_error.is_some() {
            if self.background.focus.retry.is_focused(window) {
                self.retry_close(window, cx);
            } else {
                self.continue_after_failed_close(window, cx);
            }
            return;
        }
        let focus = &self.background.focus;
        if focus.remember.is_focused(window) {
            self.toggle_background_remember(window, cx);
            return;
        }
        if self.background.save_error.is_some() && focus.retry.is_focused(window) {
            self.retry_background_save(window, cx);
            return;
        }
        let request = self.background.pending.request();
        if focus.cancel.is_focused(window) {
            self.answer_background_request(Action::Cancel, window, cx);
        } else if focus.quit.is_focused(window) {
            self.answer_background_request(Action::Quit, window, cx);
        } else if focus.background.is_focused(window) && request == Some(Request::Close) {
            self.answer_background_request(Action::Background, window, cx);
        } else {
            match request {
                Some(Request::Close) => {
                    self.answer_background_request(Action::Background, window, cx)
                }
                Some(Request::Quit) | None => {
                    self.answer_background_request(Action::Cancel, window, cx)
                }
            }
        }
    }

    fn retry_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_error = None;
        self.close_background_modal(window, cx);
        self.begin_close(window, cx);
    }

    fn background_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let request = self.background.pending.request().unwrap_or(Request::Close);
        let viewport = window.viewport_size();
        let theme = self.ui.theme;
        let (dialog_id, title_key) = match request {
            Request::Close => (CLOSE_REQUEST_DIALOG_ID, keys::CLOSE_REQUEST_TITLE),
            Request::Quit => (QUIT_GUARD_DIALOG_ID, keys::QUIT_GUARD_TITLE),
        };
        let title = self.background_text(title_key, cx);
        let lines = self.background_lines(request, cx);
        let close_label = self.background_text(keys::COMMON_CLOSE, cx);
        let close = close_button(
            theme,
            format!("{dialog_id}-close"),
            close_label,
            cx,
            cancel_background_request,
        );
        let mut dialog = div()
            .id(dialog_id)
            .debug_selector(move || dialog_id.to_string())
            .role(Role::Dialog)
            .aria_label(title.clone())
            .relative()
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, 720.0))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, request == Request::Quit))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog_title(theme, title, request == Request::Quit))
            .child(description_lines(theme, lines));
        if request == Request::Close {
            dialog = dialog.child(self.remember_control(window, cx));
        }
        if let Some(error) = self.save_error_section(window, cx) {
            dialog = dialog.child(error);
        }
        dialog = dialog
            .child(self.background_footer(window, cx, request))
            .child(close);
        // The focus trap needs a stateful frame around the scrolling viewport.
        let dialog = div()
            .id(format!("{dialog_id}-frame"))
            .child(ScrollContainer::with_vertical_scrollbar(dialog_id, dialog));
        let trapped = dialog.focus_trap(
            "background-request-focus-trap",
            &self.background.focus.dialog,
        );
        self.background_overlay(
            "background-request-overlay",
            trapped,
            cx,
            cancel_background_request,
            !self.background.saving,
        )
    }

    /// The Cancel, Quit and optional Background buttons of the open prompt.
    fn background_footer(&self, window: &Window, cx: &mut Context<Self>, request: Request) -> Div {
        let theme = self.ui.theme;
        let (cancel_id, quit_id, quit_key, quit_variant) = match request {
            Request::Close => (
                CLOSE_REQUEST_CANCEL_ID,
                CLOSE_REQUEST_QUIT_ID,
                keys::CLOSE_REQUEST_QUIT,
                Variant::Default,
            ),
            Request::Quit => (
                QUIT_GUARD_CANCEL_ID,
                QUIT_GUARD_QUIT_ID,
                keys::QUIT_GUARD_QUIT,
                Variant::Destructive,
            ),
        };
        let cancel_label = self.background_text(keys::COMMON_CANCEL, cx);
        let quit_label = self.background_text(quit_key, cx);
        let cancel = button(
            cancel_id,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            self.button_state(&self.background.focus.cancel, window),
            theme,
        )
        .debug_selector(move || cancel_id.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .track_focus(&self.background.focus.cancel)
        .tab_index(0)
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_background_request(Action::Cancel, window, cx);
        }));
        let quit = button(
            quit_id,
            quit_label.clone(),
            quit_variant,
            ButtonSize::Default,
            self.button_state(&self.background.focus.quit, window),
            theme,
        )
        .debug_selector(move || quit_id.to_string())
        .role(Role::Button)
        .aria_label(quit_label)
        .track_focus(&self.background.focus.quit)
        .tab_index(1)
        .on_click(cx.listener(|this, _, window, cx| {
            this.answer_background_request(Action::Quit, window, cx);
        }));
        let mut footer = div()
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(8.0))
            .child(cancel)
            .child(quit);
        if request == Request::Close {
            let background_label = self.background_text(keys::CLOSE_REQUEST_BACKGROUND, cx);
            footer = footer.child(
                button(
                    CLOSE_REQUEST_BACKGROUND_ID,
                    background_label.clone(),
                    Variant::Outline,
                    ButtonSize::Default,
                    self.button_state(&self.background.focus.background, window),
                    theme,
                )
                .debug_selector(|| CLOSE_REQUEST_BACKGROUND_ID.to_string())
                .role(Role::Button)
                .aria_label(background_label)
                .track_focus(&self.background.focus.background)
                .tab_index(2)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.answer_background_request(Action::Background, window, cx);
                })),
            );
        }
        footer
    }

    fn save_error_section(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let error = self.background.save_error.clone()?;
        let theme = self.ui.theme;
        let colors = theme.colors;
        let message = self.background_text(keys::CLOSE_REQUEST_SAVE_FAILED, cx);
        let retry_label = self.background_text(keys::COMMON_RETRY, cx);
        let alert = div()
            .id(SAVE_ERROR_ID)
            .debug_selector(|| SAVE_ERROR_ID.to_string())
            .role(Role::Alert)
            .aria_label(message.clone())
            .text_size(px(13.0))
            .text_color(hsla(colors.destructive, 1.0))
            .child(message)
            .child(div().text_size(px(12.0)).child(error));
        let retry = button(
            SAVE_RETRY_ID,
            retry_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            self.button_state(&self.background.focus.retry, window),
            theme,
        )
        .debug_selector(|| SAVE_RETRY_ID.to_string())
        .role(Role::Button)
        .aria_label(retry_label)
        .track_focus(&self.background.focus.retry)
        .tab_index(5)
        .on_click(cx.listener(|this, _, window, cx| {
            this.retry_background_save(window, cx);
        }));
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(alert)
                .child(retry)
                .into_any_element(),
        )
    }

    fn remember_control(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.ui.theme;
        let colors = theme.colors;
        let label = self.background_text(keys::CLOSE_REQUEST_REMEMBER, cx);
        let checked = self.background.remember;
        div()
            .id(REMEMBER_ID)
            .debug_selector(|| REMEMBER_ID.to_string())
            .role(Role::CheckBox)
            .aria_label(label.clone())
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .track_focus(&self.background.focus.remember)
            .tab_index(3)
            .flex()
            .items_center()
            .gap(px(8.0))
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(hsla(
                colors.foreground,
                if self.background.saving { 0.5 } else { 1.0 },
            ))
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_background_remember(window, cx);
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
            .into_any_element()
    }

    fn close_error_dialog(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let viewport = window.viewport_size();
        let theme = self.ui.theme;
        let colors = theme.colors;
        let title = self.background_text(keys::CLOSE_REQUEST_SAVE_FAILED_TITLE, cx);
        let message = self.background_text(keys::CLOSE_REQUEST_SAVE_FAILED, cx);
        let retry_label = self.background_text(keys::COMMON_RETRY, cx);
        let cancel_label = self.background_text(keys::COMMON_CANCEL, cx);
        let close_label = self.background_text(keys::COMMON_CLOSE, cx);
        let retry = button(
            CLOSE_ERROR_RETRY_ID,
            retry_label.clone(),
            Variant::Default,
            ButtonSize::Default,
            self.button_state(&self.background.focus.retry, window),
            theme,
        )
        .debug_selector(|| CLOSE_ERROR_RETRY_ID.to_string())
        .role(Role::Button)
        .aria_label(retry_label)
        .track_focus(&self.background.focus.retry)
        .tab_index(0)
        .on_click(cx.listener(|this, _, window, cx| this.retry_close(window, cx)));
        let cancel = button(
            CLOSE_ERROR_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            self.button_state(&self.background.focus.cancel, window),
            theme,
        )
        .debug_selector(|| CLOSE_ERROR_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .track_focus(&self.background.focus.cancel)
        .tab_index(1)
        .on_click(cx.listener(|this, _, window, cx| {
            this.continue_after_failed_close(window, cx);
        }));
        let close = close_button(
            theme,
            format!("{CLOSE_ERROR_DIALOG_ID}-close"),
            close_label,
            cx,
            dismiss_close_error,
        );
        let lines = message
            .split('\n')
            .map(|line| {
                if line.is_empty() {
                    " ".to_owned()
                } else {
                    line.to_owned()
                }
            })
            .collect();
        let dialog = div()
            .id(CLOSE_ERROR_DIALOG_ID)
            .debug_selector(|| CLOSE_ERROR_DIALOG_ID.to_string())
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .relative()
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, 720.0))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(16.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, true))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog_title(theme, title, true))
            .child(description_lines(theme, lines))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(self.close_error.clone().unwrap_or_default()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(retry),
            )
            .child(close);
        let trapped = dialog.focus_trap("close-error-focus-trap", &self.background.focus.dialog);
        self.background_overlay(
            "close-error-overlay",
            trapped,
            cx,
            dismiss_close_error,
            !self.background.saving,
        )
    }

    fn background_overlay(
        &self,
        id: &'static str,
        dialog: impl IntoElement,
        cx: &mut Context<Self>,
        on_outside: fn(&mut Self, &mut Window, &mut Context<Self>),
        can_dismiss: bool,
    ) -> AnyElement {
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .absolute()
            .inset_0()
            .occlude()
            .bg(modal_scrim(self.ui.theme))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    if can_dismiss {
                        on_outside(this, window, cx);
                    }
                }),
            )
            .child(dialog)
            .into_any_element()
    }

    fn button_state(&self, focus: &gpui_kit::FocusHandle, window: &Window) -> ButtonState {
        ButtonState {
            focused: focus.is_focused(window),
            disabled: self.background.saving,
            ..ButtonState::default()
        }
    }

    /// The description lines the open prompt shows. The wider visibility lets
    /// the window tests read them.
    pub(in crate::app::window) fn background_lines(
        &self,
        request: Request,
        cx: &App,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(blockers) = &self.background.pending.quit {
            lines.extend(self.quit_blocker_lines(blockers, cx));
        }
        if self.background.pending.close || request == Request::Close {
            lines.push(self.background_text(keys::CLOSE_REQUEST_DESCRIPTION, cx));
            // Running tunnels survive the window, so the user has to know
            // that closing it leaves them behind.
            let tunnels = self.ui.tunnel_page.running_count(cx);
            if tunnels > 0 {
                lines.push(translated(
                    self.ui.locale.read(cx),
                    TranslationRequest::new(keys::CLOSE_REQUEST_TUNNELS_RUNNING)
                        .count(tunnels as f64),
                ));
            }
        }
        lines
    }

    fn quit_blocker_lines(&self, blockers: &QuitBlockers, cx: &App) -> Vec<String> {
        let locale = self.ui.locale.read(cx);
        let mut lines = Vec::new();
        if blockers.tunnels > 0 {
            lines.push(translated(
                locale,
                TranslationRequest::new(keys::QUIT_GUARD_TUNNELS).count(blockers.tunnels as f64),
            ));
        }
        if !blockers.unuploaded_files.is_empty() {
            let named = blockers
                .unuploaded_files
                .iter()
                .take(NAMED_FILES)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let remaining = blockers.unuploaded_files.len().saturating_sub(NAMED_FILES);
            let names = if remaining == 0 {
                named
            } else {
                let arguments = [("names", ArgumentValue::Text(&named))];
                translated(
                    locale,
                    TranslationRequest::new(keys::QUIT_GUARD_NAMES_AND_MORE)
                        .count(remaining as f64)
                        .arguments(&arguments),
                )
            };
            let arguments = [("names", ArgumentValue::Text(&names))];
            lines.push(translated(
                locale,
                TranslationRequest::new(keys::QUIT_GUARD_FILES)
                    .count(blockers.unuploaded_files.len() as f64)
                    .arguments(&arguments),
            ));
        }
        lines
    }

    fn background_text(&self, key: TranslationKey, cx: &App) -> String {
        translated(self.ui.locale.read(cx), TranslationRequest::new(key))
    }
}
