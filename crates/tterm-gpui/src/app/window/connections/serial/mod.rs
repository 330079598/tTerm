//! A serial tab's control bar, its send bar and its file-transfer controls.
//!
//! A serial port has no shell to find its settings in, so the bar above the
//! pane carries the port, its state and the controls the device needs: the
//! modem lines, reset, break, HEX, timestamps and local echo, then the send
//! bar with its history, its repeat timer and the XMODEM/YMODEM transfers.
//! Everything here mirrors `SerialControlBar.tsx`, `SerialSendBar.tsx`,
//! `SerialSendHistoryMenu.tsx` and `SerialFileTransfer.tsx`.
//!
//! The bar is one [`Entity`] per serial tab. It owns the state between frames,
//! reads the tab's connection state from its binding while it draws, and sends
//! every service call through a [`SerialBackend`], which tests answer without
//! opening a device.

mod actions;
mod control_bar;
mod file_transfer;
mod history_menu;
mod send_bar;
mod state;
#[cfg(test)]
mod tests;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, Stateful, Subscription, Window, div};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::SshEvent;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::serial::SerialOptions;
use tterm_core::serial::send_store::{
    load_serial_send_echo, save_serial_send_echo, serial_send_key,
};
use tterm_core::serial::settings::default_serial_options;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use self::actions::{LiveSerialBackend, SerialBackend, SerialRequest, SerialTarget};
use self::state::SerialBarState;
use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::window::{Prototype, TabFactory};
use crate::frontend_state;
use crate::locale::Locale;

/// The bar's root, mounted under the pane's header.
pub(in crate::app::window) const BAR_ID: &str = "serial-bar";
/// The state pill, which is also the tab's accessible state label.
pub(in crate::app::window) const BAR_STATUS_ID: &str = "serial-bar-status";
/// The `Serial` badge.
pub(in crate::app::window) const BAR_KIND_ID: &str = "serial-bar-kind";
/// The port's path.
pub(in crate::app::window) const BAR_PORT_ID: &str = "serial-bar-port";
/// The connection state's label.
pub(in crate::app::window) const BAR_STATE_ID: &str = "serial-bar-state";
/// One settled detail: the framing, the charset and the USB device.
pub(in crate::app::window) const BAR_DETAIL_ID: &str = "serial-bar-detail";
/// The progress label a waiting port shows in place of the details.
pub(in crate::app::window) const BAR_PROGRESS_ID: &str = "serial-bar-progress";
/// The DTR toggle.
pub(in crate::app::window) const DTR_ID: &str = "serial-bar-dtr";
/// The RTS toggle.
pub(in crate::app::window) const RTS_ID: &str = "serial-bar-rts";
/// The reset that pulses RTS.
pub(in crate::app::window) const RESET_ID: &str = "serial-bar-reset";
/// The break sender.
pub(in crate::app::window) const BREAK_ID: &str = "serial-bar-break";
/// The hex view toggle.
pub(in crate::app::window) const HEX_ID: &str = "serial-bar-hex";
/// The timestamp toggle.
pub(in crate::app::window) const TIMESTAMPS_ID: &str = "serial-bar-timestamps";
/// The local echo toggle.
pub(in crate::app::window) const LOCAL_ECHO_ID: &str = "serial-bar-local-echo";
/// The action that shows or hides the send bar.
pub(in crate::app::window) const SEND_TOGGLE_ID: &str = "serial-bar-send";
/// The action that reopens the port.
pub(in crate::app::window) const RECONNECT_ID: &str = "serial-bar-reconnect";
/// The send bar's root.
pub(in crate::app::window) const SEND_BAR_ID: &str = "serial-send-bar";
/// The text mode choice.
pub(in crate::app::window) const SEND_MODE_TEXT_ID: &str = "serial-send-mode-text";
/// The hex mode choice.
pub(in crate::app::window) const SEND_MODE_HEX_ID: &str = "serial-send-mode-hex";
/// The text field.
pub(in crate::app::window) const SEND_INPUT_ID: &str = "serial-send-input";
/// The `+ Enter` toggle.
pub(in crate::app::window) const SEND_APPEND_ENTER_ID: &str = "serial-send-append-enter";
/// The echo toggle.
pub(in crate::app::window) const SEND_ECHO_ID: &str = "serial-send-echo";
/// The repeat toggle.
pub(in crate::app::window) const SEND_REPEAT_ID: &str = "serial-send-repeat";
/// The repeat interval's field.
pub(in crate::app::window) const SEND_INTERVAL_ID: &str = "serial-send-interval";
/// The Send or Stop action.
pub(in crate::app::window) const SEND_SUBMIT_ID: &str = "serial-send-submit";
/// The history menu's toggle.
pub(in crate::app::window) const SEND_HISTORY_TOGGLE_ID: &str = "serial-send-history-toggle";
/// The history menu.
pub(in crate::app::window) const SEND_HISTORY_MENU_ID: &str = "serial-send-history-menu";
/// The menu's line for a connection that never sent anything.
pub(in crate::app::window) const SEND_HISTORY_EMPTY_ID: &str = "serial-send-history-empty";
/// One history row; the row's index follows the selector.
pub(in crate::app::window) const SEND_HISTORY_ROW_ID: &str = "serial-send-history-row";
/// One row's delete action; the row's index follows the selector.
pub(in crate::app::window) const SEND_HISTORY_DELETE_ID: &str = "serial-send-history-delete";
/// The action that starts clearing the history.
pub(in crate::app::window) const SEND_HISTORY_CLEAR_ID: &str = "serial-send-history-clear";
/// The question the clear action asks before it forgets everything.
pub(in crate::app::window) const SEND_HISTORY_CLEAR_QUESTION_ID: &str =
    "serial-send-history-clear-question";
/// The action that confirms clearing the history.
pub(in crate::app::window) const SEND_HISTORY_CONFIRM_ID: &str = "serial-send-history-confirm";
/// The action that cancels clearing the history.
pub(in crate::app::window) const SEND_HISTORY_CANCEL_ID: &str = "serial-send-history-cancel";
/// One file-transfer protocol; the protocol's name follows the selector.
pub(in crate::app::window) const SEND_PROTOCOL_ID: &str = "serial-send-protocol";
/// The action that starts an upload.
pub(in crate::app::window) const SEND_FILE_ID: &str = "serial-send-file";
/// The action that starts a download.
pub(in crate::app::window) const SEND_RECEIVE_ID: &str = "serial-send-receive";

thread_local! {
    /// Connections whose send bar hides its echo. The WebView keeps this list
    /// in the browser; the desktop window keeps it for the process.
    static HIDDEN_ECHO: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether [`HIDDEN_ECHO`] was read from the shared frontend state.
    static HYDRATED: Cell<bool> = const { Cell::new(false) };
}

/// Reads the stored hidden-echo list once, before the first send bar asks
/// about it. The whole window shares one list, so the read happens here and
/// not in every bar.
fn hydrate_hidden_echo() {
    HYDRATED.with(|hydrated| {
        if hydrated.get() {
            return;
        }
        hydrated.set(true);
        let loaded = frontend_state::load_serial_send_echo();
        HIDDEN_ECHO.with(|hidden| *hidden.borrow_mut() = loaded);
    });
}

/// Whether an event carries news a serial bar has to follow: the progress
/// that changes its pill and unsets its line levels, or the exit that ends its
/// session.
pub(in crate::app::window) fn is_serial_status_event(event: &AppEvent) -> bool {
    matches!(
        event,
        AppEvent::Ssh(SshEvent::ConnectionProgress { .. })
            | AppEvent::Terminal(TerminalEvent::Exit { .. })
    )
}

/// Whether a connection's send bar echoes what it sends.
fn echo_visible(key: &str) -> bool {
    hydrate_hidden_echo();
    HIDDEN_ECHO.with(|hidden| load_serial_send_echo(key, &hidden.borrow()))
}

/// Records whether a connection's send bar echoes what it sends.
fn set_echo_visible(key: &str, echo: bool) {
    hydrate_hidden_echo();
    let next = HIDDEN_ECHO.with(|hidden| save_serial_send_echo(&hidden.borrow(), key, echo));
    HIDDEN_ECHO.with(|hidden| *hidden.borrow_mut() = next.clone());
    frontend_state::persist_serial_send_echo(next);
}

/// Shows one of the window's toasts above the workspace.
type ToastHook = Rc<dyn Fn(ToastVariant, String, Option<String>, &mut App)>;

/// Reopens the tab's port through the workspace's reconnect.
type ReconnectHook = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the window does when the bar acts outside its own state.
#[derive(Clone)]
struct SerialBarHooks {
    /// Shows a toast above the workspace.
    toast: ToastHook,
    /// Reopens the tab's port through the workspace's reconnect.
    reconnect: ReconnectHook,
    /// Repaints the tab's pane after an echo reached its model.
    wake: Rc<dyn Fn(&mut App)>,
}

/// The values a new bar is built from.
struct SerialBarInit {
    binding: Rc<TabBinding>,
    connection: PtyConnectionOptions,
    locale: Entity<Locale>,
    theme: Theme,
    hooks: SerialBarHooks,
    backend: Rc<dyn SerialBackend>,
}

/// A serial tab's bar: the control strip and, when shown, its send bar.
pub(in crate::app::window) struct SerialTabBar {
    binding: Rc<TabBinding>,
    /// The connection the tab opened, which names its port and framing.
    connection: PtyConnectionOptions,
    /// The settings the summary line and the line ending read.
    settings: SerialOptions,
    /// The key the connection's send history and echo choice are kept under.
    connection_key: String,
    locale: Entity<Locale>,
    theme: Theme,
    hooks: SerialBarHooks,
    backend: Rc<dyn SerialBackend>,
    state: SerialBarState,
    /// The text field's events: Enter sends, editing leaves the recall.
    input_subscription: Option<Subscription>,
    /// Claims ArrowUp and ArrowDown before the field's own bindings run.
    key_interceptor: Option<Subscription>,
}

impl SerialTabBar {
    /// Builds the bar of one serial tab.
    fn new(init: SerialBarInit, cx: &mut Context<Self>) -> Self {
        let SerialBarInit {
            binding,
            connection,
            locale,
            theme,
            hooks,
            backend,
        } = init;
        let session_nonce = binding.scoped_state().session_nonce();
        let mut bar = Self {
            settings: connection
                .serial
                .clone()
                .unwrap_or_else(default_serial_options),
            connection_key: String::new(),
            binding,
            connection,
            locale: locale.clone(),
            theme,
            hooks,
            backend,
            state: SerialBarState::new(session_nonce, true),
            input_subscription: None,
            key_interceptor: None,
        };
        bar.reload_connection();
        bar.state.echo = echo_visible(&bar.connection_key);
        let scoped = bar.binding.scoped_state();
        bar.state
            .sync_levels(scoped.session_nonce(), scoped.connection_progress());
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        let interceptor = bar.install_key_interceptor(cx);
        bar.key_interceptor = Some(interceptor);
        bar
    }

    /// Reads the tab's connection again, after a generation replaced it.
    fn reload_connection(&mut self) {
        self.connection = self.binding.serial_connection().unwrap_or_default();
        self.settings = self
            .connection
            .serial
            .clone()
            .unwrap_or_else(default_serial_options);
        self.connection_key =
            serial_send_key(self.connection.profile_id.as_deref(), &self.settings.port);
    }

    /// Moves the bar onto the session generation a reconnect opened.
    ///
    /// A new generation's port knows nothing about the levels the old one was
    /// set to, and the repeat timer belongs to the session that ended, so both
    /// start over here.
    pub(in crate::app::window) fn on_reconnect(
        &mut self,
        binding: Rc<TabBinding>,
        cx: &mut Context<Self>,
    ) {
        self.stop_repeat(cx);
        self.binding = binding;
        self.reload_connection();
        self.state.echo = echo_visible(&self.connection_key);
        self.state.history_index = None;
        self.state.history_menu_open = false;
        self.state.confirming_clear = false;
        // A reopened port knows nothing about the levels the previous
        // generation was set to, so both start unset again.
        let scoped = self.binding.scoped_state();
        self.state
            .sync_levels(scoped.session_nonce(), scoped.connection_progress());
        self.state.dtr = None;
        self.state.rts = None;
        cx.notify();
    }

    /// Follows a connection event so the pill, the progress label and the
    /// line levels show the state the event left behind.
    pub(in crate::app::window) fn notify_connection_event(&mut self, cx: &mut Context<Self>) {
        let scoped = self.binding.scoped_state();
        self.state
            .sync_levels(scoped.session_nonce(), scoped.connection_progress());
        if matches!(
            scoped.connection_state(),
            ConnectionState::Disconnected | ConnectionState::Error
        ) {
            // Nothing can take a send once the port closed, so a repeat that
            // is still running stops with it.
            self.stop_repeat(cx);
        }
        cx.notify();
    }

    /// Repaints the bar with the window's resolved palette.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Stops the repeat timer, if it is running.
    fn stop_repeat(&mut self, cx: &mut Context<Self>) {
        self.state.repeat_task = None;
        if std::mem::replace(&mut self.state.repeating, false) {
            cx.notify();
        }
    }

    /// The session this bar's calls belong to.
    fn target(&self) -> SerialTarget {
        SerialTarget {
            tab_id: self.binding.tab_id().to_owned(),
            session_nonce: self.binding.scoped_state().session_nonce(),
        }
    }

    /// Runs one service call and applies `on_done` once the port answered,
    /// or reports the failure against `failure`.
    fn run_action(
        &mut self,
        request: SerialRequest,
        failure: TranslationKey,
        cx: &mut Context<Self>,
        on_done: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        let target = self.target();
        let task = self.backend.run(target, request, cx);
        cx.spawn(async move |bar, cx| {
            let outcome = task.await;
            let _ = bar.update(cx, |bar, cx| match outcome {
                Ok(_) => on_done(bar, cx),
                Err(error) => bar.fail(cx, failure, error),
            });
        })
        .detach();
    }

    /// Translates one label of the bar, falling back to its catalogue key.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a serial bar label: {error}");
            key.as_str().to_string()
        })
    }

    /// Translates one label of the bar with its interpolation arguments.
    fn text_with(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&str, ArgumentValue<'_>)],
    ) -> String {
        self.locale
            .read(cx)
            .translate(TranslationRequest::new(key).arguments(arguments))
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a serial bar label: {error}");
                key.as_str().to_string()
            })
    }

    /// Shows a destructive toast for an action that could not run.
    fn fail(&self, cx: &mut Context<Self>, key: TranslationKey, description: String) {
        let title = self.text(cx, key);
        (self.hooks.toast)(ToastVariant::Destructive, title, Some(description), cx);
    }

    /// Shows the bar's two lines: the control strip and, when asked for, the
    /// send bar.
    fn render_bar(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let control = self.render_control_bar(cx);
        let send = self.state.show_send_bar.then(|| self.render_send_bar(cx));
        // The menu is a block of the bar rather than a floating overlay: the
        // pane paints its terminal surface after this bar, so an overlay hanging
        // below the bar would be covered by it and never take a click.
        let history = (self.state.show_send_bar && self.state.history_menu_open)
            .then(|| self.render_history_menu(cx));
        div()
            .id(BAR_ID)
            .debug_selector(|| BAR_ID.to_string())
            .flex_none()
            .flex()
            .flex_col()
            .child(control)
            .children(send)
            .children(history)
    }
}

impl Render for SerialTabBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The progress a port reports when it comes back unsets both line
        // levels, so the frame that shows the new state shows them unset too.
        let scoped = self.binding.scoped_state();
        self.state
            .sync_levels(scoped.session_nonce(), scoped.connection_progress());
        self.render_bar(cx)
    }
}

impl Drop for SerialTabBar {
    fn drop(&mut self) {
        // A closed tab's repeat timer has no session left to send to.
        self.state.repeat_task = None;
    }
}

/// The hooks a new bar reports through.
fn bar_hooks(cx: &mut Context<Prototype>, tab_id: usize) -> SerialBarHooks {
    let root = cx.weak_entity();
    let toast_root = root.clone();
    let reconnect_root = root.clone();
    let wake_root = root;
    SerialBarHooks {
        toast: Rc::new(move |variant, title, description, cx| {
            let _ = toast_root.update(cx, |prototype, cx| {
                prototype.push_toast(variant, title, description, cx);
            });
        }),
        reconnect: Rc::new(move |window: &mut Window, cx: &mut App| {
            let _ = reconnect_root.update(cx, |prototype, cx| {
                prototype.reconnect_tab(tab_id, Some(window), cx);
            });
        }),
        wake: Rc::new(move |cx| {
            let _ = wake_root.update(cx, |prototype, cx| {
                prototype.wake_serial_pane(tab_id, cx);
            });
        }),
    }
}

impl TabFactory {
    /// The bar a serial tab mounts above its pane.
    pub(in crate::app::window) fn attach_serial_bar(
        &self,
        binding: &Rc<TabBinding>,
        tab_id: usize,
        locale: &Entity<Locale>,
        cx: &mut Context<Prototype>,
    ) -> Entity<SerialTabBar> {
        let init = SerialBarInit {
            backend: Rc::new(LiveSerialBackend::new(self.sessions.services())),
            binding: Rc::clone(binding),
            connection: binding.serial_connection().unwrap_or_default(),
            locale: locale.clone(),
            theme: self.theme.ui,
            hooks: bar_hooks(cx, tab_id),
        };
        cx.new(|cx| SerialTabBar::new(init, cx))
    }

    /// The bar a tab mounts when it opens a serial port, and nothing for
    /// every other tab.
    pub(in crate::app::window) fn serial_bar_for(
        &self,
        binding: &Rc<TabBinding>,
        tab_id: usize,
        locale: &Entity<Locale>,
        cx: &mut Context<Prototype>,
    ) -> Option<Entity<SerialTabBar>> {
        binding
            .is_serial()
            .then(|| self.attach_serial_bar(binding, tab_id, locale, cx))
    }
}

impl Prototype {
    /// Repaints a tab's pane after the send bar echoed a line into its model.
    fn wake_serial_pane(&mut self, tab_id: usize, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(tab_id) {
            tab.view.update(cx, |view, cx| view.notify_output(cx));
        }
        cx.notify();
    }

    /// Hands a serial tab's bar the connection event that just landed.
    pub(in crate::app::window) fn notify_serial_bar(
        &self,
        binding: &Rc<TabBinding>,
        cx: &mut Context<Self>,
    ) {
        let bar = self.tabs.ordered().find_map(|(_, tab)| {
            tab.binding
                .as_ref()
                .is_some_and(|other| Rc::ptr_eq(other, binding))
                .then(|| tab.serial_bar.clone())
                .flatten()
        });
        if let Some(bar) = bar {
            bar.update(cx, |bar, cx| bar.notify_connection_event(cx));
        }
    }
}

#[cfg(test)]
impl Prototype {
    /// Marks an open tab as a serial session and mounts the bar a launch
    /// would have mounted, answering its calls from a recording backend.
    ///
    /// A port cannot be opened in a test, so the tab keeps the local shell it
    /// already runs and only gains the bar's connection and display.
    fn attach_test_serial_bar(
        &mut self,
        tab_id: usize,
        connection: PtyConnectionOptions,
        cx: &mut Context<Self>,
    ) -> Rc<actions::RecordingSerialBackend> {
        let Some(binding) = self.tabs.get(tab_id).and_then(|tab| tab.binding.clone()) else {
            panic!("the test tab has a live binding");
        };
        binding.set_test_serial_connection(&connection);
        if let Some(display) = binding.serial_display()
            && let Some(session) = binding.session()
        {
            session.attach_test_serial_display(display);
        }
        let backend = Rc::new(actions::RecordingSerialBackend::new());
        let init = SerialBarInit {
            binding: Rc::clone(&binding),
            connection: binding.serial_connection().unwrap_or(connection),
            locale: self.ui.locale.clone(),
            theme: self.ui.theme,
            hooks: bar_hooks(cx, tab_id),
            backend: Rc::clone(&backend) as Rc<dyn SerialBackend>,
        };
        let bar = cx.new(|cx| SerialTabBar::new(init, cx));
        if let Some(tab) = self.tabs.get_mut(tab_id) {
            tab.serial_bar = Some(bar);
        }
        backend
    }
}
