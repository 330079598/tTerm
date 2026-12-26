//! The send bar under a serial tab's control strip.
//!
//! It mirrors `SerialSendBar.tsx`: a text or hex draft with its history and
//! recall, the `+ Enter` and `Show` choices, an interval that repeats the send,
//! the Send or Stop action, and the file-transfer controls at the end.

use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Context, Div, Focusable, FontWeight, Role, SharedString, Stateful,
    Subscription, TestSupportExt as _, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::serial::echo::SentEcho;
use tterm_core::serial::hex::{ParsedHex, line_ending_bytes, parse_hex_bytes};
use tterm_core::serial::history::SerialSendMode;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::LIST_CHECKS;
use tterm_ui::components::input::caret::caret_overlay;
use tterm_ui::components::input::{InputClearButton, clear_button};
use tterm_ui::tokens::gpui::hsla;

use super::actions::SerialRequest;
use super::state::DEFAULT_REPEAT_MS;
use super::{
    SEND_APPEND_ENTER_ID, SEND_BAR_ID, SEND_ECHO_ID, SEND_HISTORY_TOGGLE_ID, SEND_INPUT_ID,
    SEND_INTERVAL_ID, SEND_MODE_HEX_ID, SEND_MODE_TEXT_ID, SEND_REPEAT_ID, SEND_SUBMIT_ID,
    SerialTabBar,
};

/// The height of the send bar's fields and buttons.
const FIELD_HEIGHT: f32 = 24.0;
/// The send field's trailing clear button.
pub(super) const SEND_INPUT_CLEAR_ID: &str = "serial-send-input-clear";
/// The placeholder hex mode shows, as `SerialSendBar.tsx` does.
const HEX_PLACEHOLDER: &str = "AA 55 01 0D";

/// One send the bar starts, once its first call is under way.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SendJob {
    text: String,
    mode: SerialSendMode,
    append_enter: bool,
    echo: bool,
    /// Whether the send belongs in the history: a repeat does not add itself
    /// again on every tick.
    record: bool,
    /// Whether the timer repeats this send after it went out.
    repeat: bool,
}

/// What a sent job echoes into the terminal.
enum EchoPayload {
    Text(String),
    Bytes(Vec<u8>),
}

impl SerialTabBar {
    /// Shows or hides the send bar.
    pub(super) fn toggle_send_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show = !self.state.show_send_bar;
        self.state.show_send_bar = show;
        if show {
            self.ensure_send_inputs(window, cx);
            if !self.state.history_loaded {
                self.state.history_loaded = true;
                self.load_history(cx);
            }
        } else {
            self.stop_repeat(cx);
            self.state.history_menu_open = false;
            self.state.confirming_clear = false;
        }
        cx.notify();
    }

    /// Builds the fields the first time the bar is shown.
    pub(super) fn ensure_send_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.input.is_none() {
            let placeholder = self.placeholder(cx);
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            self.input_subscription = Some(cx.subscribe(
                &input,
                |bar, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => bar.submit(cx),
                    // Editing leaves the recall, so the next ArrowUp starts
                    // from the newest send again.
                    InputEvent::Change => bar.state.history_index = None,
                    _ => {}
                },
            ));
            self.state.input = Some(input);
        }
        if self.state.repeat_ms_input.is_none() {
            let interval = DEFAULT_REPEAT_MS.to_string();
            self.state.repeat_ms_input =
                Some(cx.new(|cx| InputState::new(window, cx).default_value(interval)));
        }
    }

    /// Claims ArrowUp and ArrowDown before the field's own bindings run.
    pub(super) fn install_key_interceptor(&mut self, cx: &mut Context<Self>) -> Subscription {
        let bar = cx.weak_entity();
        cx.intercept_keystrokes(move |event, window, cx| {
            let handled = bar
                .update(cx, |bar, cx| {
                    let Some(input) = bar.state.input.as_ref() else {
                        return false;
                    };
                    if !bar.state.show_send_bar
                        || !input.read(cx).focus_handle(cx).is_focused(window)
                    {
                        return false;
                    }
                    match event.keystroke.key.as_str() {
                        "up" => bar.recall_older(window, cx),
                        "down" => bar.recall_newer(window, cx),
                        _ => false,
                    }
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
                window.prevent_default();
            }
        })
    }

    /// Sends what the field holds, and starts the repeat when it is checked.
    fn submit(&mut self, cx: &mut Context<Self>) {
        let text = self.input_text(cx);
        self.state.history_index = None;
        self.stop_repeat(cx);
        let job = SendJob {
            text,
            mode: self.state.mode,
            append_enter: self.state.append_enter,
            echo: self.state.echo,
            record: true,
            repeat: self.state.repeat,
        };
        self.send_job(job, cx);
    }

    /// The text the field holds.
    fn input_text(&self, cx: &App) -> String {
        self.state
            .input
            .as_ref()
            .map(|input| input.read(cx).value().to_string())
            .unwrap_or_default()
    }

    /// Sends one job and applies what its answer means: the echo, the history
    /// entry, the repeat timer, or the failure that stops it.
    fn send_job(&mut self, job: SendJob, cx: &mut Context<Self>) {
        if !job.append_enter && job.text.trim().is_empty() {
            return;
        }
        let (request, payload) = match self.send_request(&job, cx) {
            Ok(sent) => sent,
            Err(description) => {
                self.stop_repeat(cx);
                self.fail(cx, keys::serial::SEND_FAILED, description);
                return;
            }
        };
        let target = self.target();
        let binding = std::rc::Rc::clone(&self.binding);
        let task = self.backend.run(target, request, cx);
        cx.spawn(async move |bar, cx| {
            let outcome = task.await;
            let _ = bar.update(cx, |bar, cx| match outcome {
                Ok(_) => {
                    if job.echo {
                        let applied = match &payload {
                            EchoPayload::Text(data) => {
                                binding.echo_serial_send(SentEcho::Text(data))
                            }
                            EchoPayload::Bytes(bytes) => {
                                binding.echo_serial_send(SentEcho::Bytes(bytes))
                            }
                        };
                        if applied {
                            (bar.hooks.wake)(cx);
                        }
                    }
                    if job.record && !job.text.trim().is_empty() {
                        bar.record_send(&job, cx);
                    }
                    if job.repeat && bar.state.repeat && !bar.state.repeating {
                        bar.start_repeat(job, cx);
                    }
                    cx.notify();
                }
                Err(error) => {
                    bar.stop_repeat(cx);
                    bar.fail(cx, keys::serial::SEND_FAILED, error);
                }
            });
        })
        .detach();
    }

    /// The request a job sends, with the payload its echo shows.
    fn send_request(
        &self,
        job: &SendJob,
        cx: &App,
    ) -> Result<(SerialRequest, EchoPayload), String> {
        match job.mode {
            SerialSendMode::Text => {
                let data = format!("{}{}", job.text, if job.append_enter { "\r" } else { "" });
                Ok((
                    SerialRequest::WriteText { data: data.clone() },
                    EchoPayload::Text(data),
                ))
            }
            SerialSendMode::Hex => match parse_hex_bytes(&job.text) {
                ParsedHex::Ok { bytes } => {
                    let mut data = bytes;
                    if job.append_enter {
                        data.extend(line_ending_bytes(self.settings.line_ending));
                    }
                    Ok((
                        SerialRequest::WriteBytes { data: data.clone() },
                        EchoPayload::Bytes(data),
                    ))
                }
                ParsedHex::Err { token } => Err(self.text_with(
                    cx,
                    keys::serial::SEND_INVALID_HEX,
                    &[("token", ArgumentValue::Text(&token))],
                )),
            },
        }
    }

    /// Sends the job again on the interval the field names, until it stops.
    fn start_repeat(&mut self, job: SendJob, cx: &mut Context<Self>) {
        self.stop_repeat(cx);
        let interval = self.state.repeat_interval_ms(cx);
        self.state.repeating = true;
        let repeated = SendJob {
            record: false,
            repeat: false,
            ..job
        };
        self.state.repeat_task = Some(cx.spawn(async move |bar, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(interval))
                    .await;
                let keep_going = bar
                    .update(cx, |bar, cx| {
                        if !bar.state.repeating {
                            return false;
                        }
                        bar.send_job(repeated.clone(), cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Puts what was sent at the top of the connection's history.
    fn record_send(&mut self, job: &SendJob, cx: &mut Context<Self>) {
        self.run_history(
            SerialRequest::RecordSend {
                connection_key: self.connection_key.clone(),
                mode: job.mode,
                text: job.text.clone(),
            },
            cx,
        );
    }

    /// Reads the connection's sends, newest first.
    pub(super) fn load_history(&mut self, cx: &mut Context<Self>) {
        self.run_history(
            SerialRequest::ListSends {
                connection_key: self.connection_key.clone(),
            },
            cx,
        );
    }

    /// Runs one history request and keeps the sends its answer carries.
    pub(super) fn run_history(&mut self, request: SerialRequest, cx: &mut Context<Self>) {
        let target = self.target();
        let task = self.backend.run(target, request, cx);
        cx.spawn(async move |bar, cx| {
            let outcome = task.await;
            let _ = bar.update(cx, |bar, cx| match outcome {
                Ok(reply) => {
                    bar.state.history = SerialRequest::sends(reply);
                    cx.notify();
                }
                Err(error) => bar.fail(cx, keys::serial::SEND_HISTORY_FAILED, error),
            });
        })
        .detach();
    }

    /// Switches the bar between text and hex, and its field's placeholder.
    pub(super) fn set_mode(
        &mut self,
        mode: SerialSendMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.mode == mode {
            return;
        }
        self.state.mode = mode;
        let placeholder = self.placeholder(cx);
        if let Some(input) = &self.state.input {
            input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
        }
        cx.notify();
    }

    /// The placeholder the field shows in the current mode.
    fn placeholder(&self, cx: &App) -> String {
        match self.state.mode {
            SerialSendMode::Hex => HEX_PLACEHOLDER.to_string(),
            SerialSendMode::Text => self.text(cx, keys::serial::SEND_TEXT_PLACEHOLDER),
        }
    }

    /// Steps one send back through the history.
    pub(super) fn recall_older(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.state.older_history() else {
            return false;
        };
        self.recall(Some(index), window, cx);
        true
    }

    /// Steps one send forward, returning to the text being typed after the
    /// newest one.
    pub(super) fn recall_newer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(index) = self.state.newer_history() else {
            return false;
        };
        self.recall(index, window, cx);
        true
    }

    /// Puts one history entry back in the field, with the mode it was sent in.
    pub(super) fn recall(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.history_index = index;
        let entry = index
            .and_then(|index| self.state.history.get(index))
            .cloned();
        match entry {
            Some(entry) => {
                self.state.mode = entry.mode;
                self.set_input_text(entry.text, window, cx);
                let placeholder = self.placeholder(cx);
                if let Some(input) = &self.state.input {
                    input.update(cx, |input, cx| {
                        input.set_placeholder(placeholder, window, cx)
                    });
                }
            }
            None => self.set_input_text(String::new(), window, cx),
        }
        cx.notify();
    }

    /// Replaces the field's text without counting as typing.
    fn set_input_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.state.input {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    /// Puts the keyboard in the send field.
    pub(super) fn focus_send_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.state.input {
            let handle = input.read(cx).focus_handle(cx).clone();
            window.focus(&handle, cx);
        }
    }

    /// The bar's whole second line.
    pub(super) fn render_send_bar(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        div()
            .id(SEND_BAR_ID)
            .debug_selector(|| SEND_BAR_ID.to_string())
            .relative()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(4.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.6))
            .bg(hsla(colors.muted, 0.3))
            .child(self.render_mode_choice(SerialSendMode::Text, SEND_MODE_TEXT_ID, cx))
            .child(self.render_mode_choice(SerialSendMode::Hex, SEND_MODE_HEX_ID, cx))
            .child(self.render_history_toggle(cx))
            .child(self.render_input(cx))
            .child(
                self.render_toggle(
                    SEND_APPEND_ENTER_ID,
                    self.text(cx, keys::serial::SEND_APPEND_ENTER),
                    self.state.append_enter,
                )
                .on_click(cx.listener(|bar, _, _, cx| {
                    bar.state.append_enter = !bar.state.append_enter;
                    cx.notify();
                }))
                .test_support(),
            )
            .child(
                self.render_toggle(
                    SEND_ECHO_ID,
                    self.text(cx, keys::serial::SEND_ECHO),
                    self.state.echo,
                )
                .on_click(cx.listener(|bar, _, _, cx| bar.toggle_echo(cx)))
                .test_support(),
            )
            .child(self.render_repeat(cx))
            .child(self.render_submit(cx))
            .child(self.render_file_transfer(cx))
    }

    /// One of the two send modes.
    fn render_mode_choice(
        &self,
        mode: SerialSendMode,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = match mode {
            SerialSendMode::Text => self.text(cx, keys::serial::SEND_TEXT),
            SerialSendMode::Hex => "HEX".to_string(),
        }
        .into();
        let active = self.state.mode == mode;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .h(px(FIELD_HEIGHT))
            .px(px(8.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(
                if active {
                    colors.primary_foreground
                } else {
                    colors.muted_foreground
                },
                1.0,
            ))
            .when(active, move |choice| choice.bg(hsla(colors.primary, 0.85)))
            .when(!active, move |choice| {
                choice.hover(move |choice| choice.bg(hsla(colors.muted, 1.0)))
            })
            .child(label)
            .on_click(cx.listener(move |bar, _, window, cx| {
                bar.set_mode(mode, window, cx);
            }))
    }

    /// The action that opens or closes the history menu.
    fn render_history_toggle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = self.text(cx, keys::serial::SEND_HISTORY).into();
        let tooltip = label.clone();
        div()
            .id(SEND_HISTORY_TOGGLE_ID)
            .debug_selector(|| SEND_HISTORY_TOGGLE_ID.to_string())
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(FIELD_HEIGHT))
            .rounded(px(4.0))
            .cursor_pointer()
            .when(self.state.history_menu_open, move |toggle| {
                toggle.bg(hsla(colors.muted, 1.0))
            })
            .hover(move |toggle| toggle.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .child(
                gpui_kit::svg()
                    .data(LIST_CHECKS)
                    .size(px(14.0))
                    .text_color(hsla(colors.muted_foreground, 1.0)),
            )
            .on_click(cx.listener(|bar, _, _, cx| {
                bar.state.history_menu_open = !bar.state.history_menu_open;
                bar.state.confirming_clear = false;
                cx.notify();
            }))
    }

    /// The monospace draft field.
    fn render_input(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let Some(input) = &self.state.input else {
            return div().into_any_element();
        };
        let filled = !input.read(cx).value().is_empty();
        let clear_label = self.text(cx, keys::TAB_CLEAR);
        let clear = filled.then(|| InputClearButton {
            id: SEND_INPUT_CLEAR_ID,
            aria_label: clear_label,
            on_click: Box::new(cx.listener(|bar, _: &ClickEvent, window, cx| {
                if let Some(field) = &bar.state.input {
                    field.update(cx, |state, cx| {
                        state.set_value("", window, cx);
                        state.focus(window, cx);
                    });
                }
                cx.notify();
            })),
        });
        div()
            .id(SEND_INPUT_ID)
            .debug_selector(|| SEND_INPUT_ID.to_string())
            .relative()
            .flex()
            .flex_1()
            .min_w(px(160.0))
            .items_center()
            .gap(px(4.0))
            .h(px(FIELD_HEIGHT))
            .px(px(6.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.input, 1.0))
            .bg(hsla(colors.background, 0.8))
            .on_click(cx.listener(|bar, _, window, cx| bar.focus_send_input(window, cx)))
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .font_family("monospace")
                    .child(
                        Input::new(input)
                            .appearance(false)
                            .bordered(false)
                            .focus_bordered(false)
                            .text_size(px(11.0))
                            .text_color(hsla(colors.foreground, 1.0)),
                    )
                    .child(caret_overlay(input, self.theme, false)),
            )
            .when_some(clear, |row, clear| {
                row.child(clear_button(clear, self.theme))
            })
            .into_any_element()
    }

    /// A checkbox-like choice with its label.
    fn render_toggle(&self, id: &'static str, label: String, checked: bool) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label: SharedString = label.into();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::CheckBox)
            .aria_label(label.clone())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(FIELD_HEIGHT))
            .px(px(3.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |toggle| toggle.text_color(hsla(colors.foreground, 1.0)))
            .child(
                div()
                    .size(px(12.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.input, 1.0))
                    .when(checked, move |square| {
                        square
                            .bg(hsla(colors.primary, 1.0))
                            .border_color(hsla(colors.primary, 1.0))
                            .text_size(px(9.0))
                            .text_color(hsla(colors.primary_foreground, 1.0))
                            .child(CHECK_MARK)
                    }),
            )
            .child(label)
    }

    /// The `Every` choice with its interval field.
    fn render_repeat(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let toggle = self
            .render_toggle(
                SEND_REPEAT_ID,
                self.text(cx, keys::serial::SEND_REPEAT),
                self.state.repeat,
            )
            .on_click(cx.listener(|bar, _, _, cx| bar.toggle_repeat(cx)))
            .test_support();
        let Some(input) = self.state.repeat_ms_input.as_ref() else {
            return div().flex_none().child(toggle);
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .child(toggle)
            .child(
                div()
                    .id(SEND_INTERVAL_ID)
                    .debug_selector(|| SEND_INTERVAL_ID.to_string())
                    .flex()
                    .items_center()
                    .w(px(58.0))
                    .h(px(FIELD_HEIGHT))
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.input, 1.0))
                    .bg(hsla(colors.background, 0.8))
                    .when(!self.state.repeat, |field| field.opacity(0.5))
                    .child(
                        div()
                            .relative()
                            .min_w_0()
                            .flex_1()
                            .child(
                                Input::new(input)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .text_size(px(11.0))
                                    .text_color(hsla(colors.foreground, 1.0)),
                            )
                            .child(caret_overlay(input, self.theme, false)),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child("ms"),
            )
    }

    /// The Send action, or Stop while the repeat is running.
    fn render_submit(&self, cx: &mut Context<Self>) -> Div {
        let stopping = self.state.repeating;
        let label = if stopping {
            self.text(cx, keys::serial::SEND_STOP)
        } else {
            self.text(cx, keys::serial::SEND_SEND)
        };
        let variant = if stopping {
            Variant::Outline
        } else {
            Variant::Default
        };
        div().flex_none().child(
            button(
                SEND_SUBMIT_ID,
                label.clone(),
                variant,
                ButtonSize::Xs,
                ButtonState::default(),
                self.theme,
            )
            .debug_selector(|| SEND_SUBMIT_ID.to_string())
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .on_click(cx.listener(|bar, _, _, cx| {
                if bar.state.repeating {
                    bar.stop_repeat(cx);
                } else {
                    bar.submit(cx);
                }
            }))
            .test_support(),
        )
    }

    /// Turns the repeat choice on or off.
    fn toggle_repeat(&mut self, cx: &mut Context<Self>) {
        self.state.repeat = !self.state.repeat;
        if !self.state.repeat {
            self.stop_repeat(cx);
        }
        cx.notify();
    }

    /// Turns the echo choice on or off, remembering it for the connection.
    fn toggle_echo(&mut self, cx: &mut Context<Self>) {
        self.state.echo = !self.state.echo;
        super::set_echo_visible(&self.connection_key, self.state.echo);
        cx.notify();
    }
}

/// The mark a checked choice draws inside its box.
const CHECK_MARK: &str = "✓";
