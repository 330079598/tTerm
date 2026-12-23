//! A serial tab's bars over a live workspace window.
//!
//! A serial port cannot be opened in a test, so a tab is marked as a serial
//! session with [`TabBinding::set_test_serial_connection`] and its bar answers
//! from a recording backend. Everything else is the production path: the pane
//! mounts the bar, the window dispatches the events, and the clicks and
//! keystrokes are the ones a user makes.

mod control;
mod files;
mod history;
mod send;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshConnectionProgressPayload, SshEvent};
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::serial::SerialOptions;
use tterm_core::serial::SerialUsbId;
use tterm_core::serial::history::{SerialSend, SerialSendMode};
use tterm_core::serial::settings::default_serial_options;

use super::SerialTabBar;
use super::actions::{RecordingSerialBackend, SerialRequest};
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::test_support::quiet_child;
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::reconnect_tests::{binding, dispatch, model, screen};
use crate::terminal_demo::window::split_session_tests::make_workspace_with;

/// Serial options for a tab that only has to look like a port.
fn serial_options(port: &str, encoding: Option<&str>) -> PtyConnectionOptions {
    let serial = SerialOptions {
        port: port.to_string(),
        usb: Some(SerialUsbId {
            vid: 0x1a86,
            pid: 0x7523,
            serial_number: None,
        }),
        ..default_serial_options()
    };
    PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        profile_id: Some("console".to_string()),
        profile_name: Some("Console".to_string()),
        encoding: encoding.map(str::to_owned),
        serial: Some(serial),
        ..PtyConnectionOptions::default()
    }
}

/// A selector for a test-only lookup.
fn selector(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

struct Harness<'a> {
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
    backend: Rc<RecordingSerialBackend>,
    tab_id: usize,
    /// Keeps the runtime and its services alive for the whole test.
    _runtime: GpuiRuntime,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn harness<'a>(cx: &'a mut TestAppContext, connection: PtyConnectionOptions) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, quiet_child(), AppConfig::default(), cx)
    });
    let tab_id = root.read_with(visual, |prototype, _| prototype.tabs.active_id());
    let backend = visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype.attach_test_serial_bar(tab_id, connection, cx)
        })
    });
    visual.update(|window, cx| window.render_frame(cx));
    Harness {
        root,
        visual,
        backend,
        tab_id,
        _runtime: runtime,
    }
}

impl Harness<'_> {
    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn advance(&mut self, duration: Duration) {
        self.visual.executor().advance_clock(duration);
        self.pump();
    }

    fn bar(&self) -> Entity<SerialTabBar> {
        self.root.read_with(self.visual, |prototype, _| {
            prototype
                .tabs
                .get(self.tab_id)
                .and_then(|tab| tab.serial_bar.clone())
                .expect("the serial tab mounted its bar")
        })
    }

    /// The tab's live binding, which the pane and the bar share.
    fn binding(&mut self) -> Rc<crate::terminal_demo::binding::TabBinding> {
        binding(self.visual, &self.root, self.tab_id)
    }

    fn state_value<T>(&mut self, read: impl FnOnce(&SerialTabBar) -> T) -> T {
        let bar = self.bar();
        self.root.read_with(self.visual, |_, cx| read(bar.read(cx)))
    }

    fn dtr(&mut self) -> Option<bool> {
        self.state_value(|bar| bar.state.dtr)
    }

    fn rts(&mut self) -> Option<bool> {
        self.state_value(|bar| bar.state.rts)
    }

    fn repeating(&mut self) -> bool {
        self.state_value(|bar| bar.state.repeating)
    }

    fn mode(&mut self) -> SerialSendMode {
        self.state_value(|bar| bar.state.mode)
    }

    fn input_text(&mut self) -> String {
        let bar = self.bar();
        self.root.read_with(self.visual, |_, cx| {
            bar.read(cx)
                .state
                .input
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default()
        })
    }

    fn click(&mut self, id: &'static str) -> bool {
        let Some(bounds) = self.visual.debug_bounds(id) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, gpui_kit::MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(center, gpui_kit::MouseButton::Left, Modifiers::default());
        self.pump();
        true
    }

    fn drawn(&mut self, id: &'static str) -> bool {
        self.visual.update(|window, cx| window.render_frame(cx));
        self.visual.debug_bounds(id).is_some()
    }

    fn labelled(&mut self, label: &str) -> bool {
        self.visual.update(|window, cx| {
            window.render_frame(cx);
            window.try_find_by_label(label).is_some()
        })
    }

    fn text(&mut self, key: TranslationKey) -> String {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .locale
                .read(cx)
                .text(key)
                .unwrap_or_else(|_| key.as_str().to_string())
        })
    }

    fn toasts(&mut self) -> Vec<(String, Option<String>)> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .map(|entry| (entry.item.title.clone(), entry.item.description.clone()))
                .collect()
        })
    }

    fn requested(&mut self, title: &str, description: &str) -> bool {
        self.toasts()
            .iter()
            .any(|(toast, detail)| toast == title && detail.as_deref() == Some(description))
    }

    fn requests(&self) -> Vec<SerialRequest> {
        self.backend.requests()
    }

    /// The last bytes the bar wrote to the port.
    fn last_write(&self) -> Option<SerialRequest> {
        self.requests().into_iter().rev().find(|request| {
            matches!(
                request,
                SerialRequest::WriteText { .. } | SerialRequest::WriteBytes { .. }
            )
        })
    }

    fn sends(&self) -> Vec<SerialSend> {
        self.backend.sends()
    }

    fn screen(&mut self) -> String {
        screen(&model(self.visual, &self.root, self.tab_id))
    }

    fn focus_send_input(&mut self) {
        let bar = self.bar();
        self.visual.update(|window, cx| {
            bar.update(cx, |bar, cx| bar.focus_send_input(window, cx));
        });
        self.pump();
    }

    fn type_text(&mut self, text: &str) {
        self.visual.simulate_input(text);
        self.pump();
    }

    fn press(&mut self, keys: &str) {
        self.visual.simulate_keystrokes(keys);
        self.pump();
    }

    fn open_send_bar(&mut self) {
        if self.drawn(super::SEND_BAR_ID) {
            return;
        }
        assert!(
            self.click(super::SEND_TOGGLE_ID),
            "the send action is drawn"
        );
        assert!(
            self.drawn(super::SEND_BAR_ID),
            "the send bar is shown under the control strip"
        );
    }

    /// Replaces the draft, as selecting it and typing over it would.
    fn clear_input(&mut self) {
        let bar = self.bar();
        self.visual.update(|window, cx| {
            bar.update(cx, |bar, cx| {
                if let Some(input) = bar.state.input.clone() {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
            });
        });
        self.pump();
    }

    /// Opens the send bar, types `text` and presses Enter.
    fn send(&mut self, text: &str) {
        self.open_send_bar();
        self.focus_send_input();
        self.clear_input();
        self.type_text(text);
        self.press("enter");
    }

    fn set_interval(&mut self, milliseconds: &str) {
        let bar = self.bar();
        self.visual.update(|window, cx| {
            bar.update(cx, |bar, cx| {
                let input = bar
                    .state
                    .repeat_ms_input
                    .clone()
                    .expect("the send bar built its interval field");
                input.update(cx, |input, cx| input.set_value(milliseconds, window, cx));
            });
        });
        self.pump();
    }

    /// The progress a serial port reports when its device is away.
    fn progress_waiting(&self, port: &str, reason: &str) -> AppEvent {
        AppEvent::Ssh(SshEvent::ConnectionProgress {
            tab_id: format!("gpui-{}", self.tab_id),
            payload: SshConnectionProgressPayload::new("serial_waiting", "waiting")
                .host(port, 0)
                .reason(reason),
        })
    }

    fn dispatch(&mut self, event: AppEvent) {
        let services = Arc::clone(&self._runtime.services);
        let tab_id = self.tab_id;
        assert!(
            dispatch(self.visual, &self.root, &services, tab_id, event),
            "the window took the event"
        );
        self.pump();
    }
}
