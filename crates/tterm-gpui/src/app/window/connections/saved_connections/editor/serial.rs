//! The serial half of the saved-connection editor.
//!
//! A serial profile picks one of the ports this machine has, or a path typed
//! in by hand, and opens it with its own framing. The port list is read when
//! the form switches to Serial, when a saved serial profile is loaded, and on
//! Refresh; nothing here opens a port. The fields live in [`SerialEditorState`]
//! and the widgets in [`super::serial_view`].

use gpui_kit::component::input::InputState;
use gpui_kit::{App, AppContext as _, Context, Entity, Task, Window};
use tterm_core::serial::settings::{default_serial_options, with_serial_port};
use tterm_core::serial::{
    SerialFlowControl, SerialLineEnding, SerialOptions, SerialParity, SerialPortEntry,
    SerialReceiveNewline, SerialUsbId,
};

use super::super::SavedConnectionsUi;
use super::super::profile::ProfileKind;

/// The SSH / Serial switcher and its two choices.
pub(super) const EDITOR_KIND_ID: &str = "saved-connections-editor-kind";
pub(super) const EDITOR_KIND_SSH_ID: &str = "saved-connections-editor-kind-ssh";
pub(super) const EDITOR_KIND_SERIAL_ID: &str = "saved-connections-editor-kind-serial";
/// The serial port picker and its parts.
pub(super) const EDITOR_SERIAL_SECTION_ID: &str = "saved-connections-editor-serial";
pub(super) const EDITOR_SERIAL_PORT_ID: &str = "saved-connections-editor-serial-port";
pub(super) const EDITOR_SERIAL_PORT_PATH_ID: &str = "saved-connections-editor-serial-port-path";
pub(super) const EDITOR_SERIAL_PORT_REFRESH_ID: &str =
    "saved-connections-editor-serial-port-refresh";
pub(super) const EDITOR_SERIAL_PORT_ERROR_ID: &str = "saved-connections-editor-serial-port-error";
/// The baud-rate field and the framing choices.
pub(super) const EDITOR_SERIAL_BAUD_ID: &str = "saved-connections-editor-serial-baud";
pub(super) const EDITOR_SERIAL_DATA_BITS_ID: &str = "saved-connections-editor-serial-data-bits";
pub(super) const EDITOR_SERIAL_PARITY_ID: &str = "saved-connections-editor-serial-parity";
pub(super) const EDITOR_SERIAL_STOP_BITS_ID: &str = "saved-connections-editor-serial-stop-bits";
pub(super) const EDITOR_SERIAL_FLOW_CONTROL_ID: &str =
    "saved-connections-editor-serial-flow-control";
pub(super) const EDITOR_SERIAL_LINE_ENDING_ID: &str = "saved-connections-editor-serial-line-ending";
pub(super) const EDITOR_SERIAL_RECEIVE_NEWLINE_ID: &str =
    "saved-connections-editor-serial-receive-newline";
/// The three display switches.
pub(super) const EDITOR_SERIAL_LOCAL_ECHO_ID: &str = "saved-connections-editor-serial-local-echo";
pub(super) const EDITOR_SERIAL_TIMESTAMPS_ID: &str = "saved-connections-editor-serial-timestamps";
pub(super) const EDITOR_SERIAL_HEX_VIEW_ID: &str = "saved-connections-editor-serial-hex-view";

/// The chip that reveals the manual port field.
const OTHER_PORT: &str = "other";
const PORT_OPTION_PREFIX: &str = "saved-connections-editor-serial-port-";
const BAUD_PRESET_PREFIX: &str = "saved-connections-editor-serial-baud-";

/// The selector of one detected port's chip.
pub(super) fn serial_port_option_id(path: &str) -> String {
    format!("{PORT_OPTION_PREFIX}{path}")
}

/// The selector of the chip that reveals the manual port field.
pub(super) fn serial_other_port_id() -> String {
    format!("{PORT_OPTION_PREFIX}{OTHER_PORT}")
}

/// The selector of one baud-rate preset chip.
pub(super) fn serial_baud_preset_id(rate: u32) -> String {
    format!("{BAUD_PRESET_PREFIX}{rate}")
}

/// The settings the serial half of the form holds.
pub(super) struct SerialEditorState {
    /// The manual "Other port…" field; read only while it is revealed.
    pub(super) port_path: Entity<InputState>,
    /// The baud rate as typed, so any positive rate can be entered.
    pub(super) baud_rate: Entity<InputState>,
    /// The detected port the user chose, or a saved path not plugged in.
    pub(super) selected_port: String,
    /// The chosen port's USB device, kept so a replugged port is found again.
    pub(super) usb: Option<SerialUsbId>,
    /// Whether the manual port field is revealed.
    pub(super) choosing_other: bool,
    pub(super) data_bits: u8,
    pub(super) parity: SerialParity,
    pub(super) stop_bits: u8,
    pub(super) flow_control: SerialFlowControl,
    pub(super) line_ending: SerialLineEnding,
    pub(super) receive_newline: SerialReceiveNewline,
    pub(super) local_echo: bool,
    pub(super) timestamps: bool,
    pub(super) hex_view: bool,
    /// The ports the last successful read listed.
    pub(super) ports: Vec<SerialPortEntry>,
    pub(super) ports_loading: bool,
    /// The failed read's own message, shown through the translated hint.
    pub(super) ports_error: Option<String>,
    /// The read in flight, dropped when the editor is replaced.
    pub(super) serial_task: Option<Task<()>>,
}

impl SerialEditorState {
    /// Builds the blank serial fields and the two text inputs.
    pub(super) fn new(
        port_placeholder: String,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) -> Self {
        let defaults = default_serial_options();
        let port_path = cx.new(|cx| InputState::new(window, cx));
        port_path.update(cx, |state, cx| {
            state.set_placeholder(port_placeholder, window, cx);
        });
        let baud_rate = cx.new(|cx| InputState::new(window, cx));
        baud_rate.update(cx, |state, cx| {
            state.set_value(defaults.baud_rate.to_string(), window, cx);
        });
        Self {
            port_path,
            baud_rate,
            selected_port: String::new(),
            usb: None,
            choosing_other: false,
            data_bits: defaults.data_bits,
            parity: defaults.parity,
            stop_bits: defaults.stop_bits,
            flow_control: defaults.flow_control,
            line_ending: defaults.line_ending,
            receive_newline: defaults.receive_newline,
            local_echo: defaults.local_echo,
            timestamps: defaults.timestamps,
            hex_view: defaults.hex_view,
            ports: Vec::new(),
            ports_loading: false,
            ports_error: None,
            serial_task: None,
        }
    }

    /// Fills the fields from a loaded draft, without reading any secret.
    pub(super) fn apply(
        &mut self,
        serial: &SerialOptions,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.selected_port = serial.port.trim().to_string();
        self.usb = serial.usb.clone();
        self.choosing_other = false;
        self.data_bits = serial.data_bits;
        self.parity = serial.parity;
        self.stop_bits = serial.stop_bits;
        self.flow_control = serial.flow_control;
        self.line_ending = serial.line_ending;
        self.receive_newline = serial.receive_newline;
        self.local_echo = serial.local_echo;
        self.timestamps = serial.timestamps;
        self.hex_view = serial.hex_view;
        let port = self.selected_port.clone();
        self.port_path
            .update(cx, |state, cx| state.set_value(port, window, cx));
        let baud = serial.baud_rate.to_string();
        self.baud_rate
            .update(cx, |state, cx| state.set_value(baud, window, cx));
        // The list belongs to the form that was replaced, not this one.
        self.ports.clear();
        self.ports_error = None;
        self.ports_loading = false;
        self.serial_task = None;
    }

    /// The settings Save would write. A blank or unreadable baud rate reads as
    /// `0`, so the profile rules reject it on the field it belongs to.
    pub(super) fn options(&self, cx: &App) -> SerialOptions {
        let mut options = default_serial_options();
        options.port = if self.choosing_other {
            self.port_path.read(cx).value().trim().to_string()
        } else {
            self.selected_port.trim().to_string()
        };
        options.baud_rate = self
            .baud_rate
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .unwrap_or(0);
        options.data_bits = self.data_bits;
        options.parity = self.parity;
        options.stop_bits = self.stop_bits;
        options.flow_control = self.flow_control;
        options.line_ending = self.line_ending;
        options.receive_newline = self.receive_newline;
        options.local_echo = self.local_echo;
        options.timestamps = self.timestamps;
        options.hex_view = self.hex_view;
        // A manually typed path may name another device, so the saved USB
        // identity no longer describes it.
        options.usb = if self.choosing_other {
            None
        } else {
            self.usb.clone()
        };
        options
    }

    /// Points the form at one detected port, remembering its USB device.
    pub(super) fn choose_detected(
        &mut self,
        entry: &SerialPortEntry,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        let mut options = default_serial_options();
        options.port = self.selected_port.clone();
        let chosen = with_serial_port(options, entry);
        self.selected_port = chosen.port;
        self.usb = chosen.usb;
        self.choosing_other = false;
        self.show_port_path(window, cx);
    }

    /// Points the form at a port the last read did not list, such as one that
    /// was saved and is not plugged in now.
    pub(super) fn choose_unlisted(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        if path != self.selected_port {
            self.usb = None;
        }
        self.selected_port = path.to_string();
        self.show_port_path(window, cx);
    }

    /// Reveals the manual port field with the current name in it.
    pub(super) fn choose_other(
        &mut self,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.choosing_other = true;
        self.usb = None;
        self.show_port_path(window, cx);
    }

    /// Writes the selected port into the manual field without revealing it.
    fn show_port_path(&self, window: &mut Window, cx: &mut Context<SavedConnectionsUi>) {
        let port = self.selected_port.clone();
        self.port_path
            .update(cx, |state, cx| state.set_value(port, window, cx));
    }

    /// Sets the baud-rate field from a preset; typing can still change it.
    pub(super) fn set_baud_rate(
        &mut self,
        rate: u32,
        window: &mut Window,
        cx: &mut Context<SavedConnectionsUi>,
    ) {
        self.baud_rate.update(cx, |state, cx| {
            state.set_value(rate.to_string(), window, cx)
        });
    }
}

impl SavedConnectionsUi {
    /// Switches a new form between SSH and Serial. An existing profile keeps
    /// its own kind: converting it would silently drop the other kind's
    /// fields.
    pub(super) fn set_editor_kind(
        &mut self,
        kind: ProfileKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.id.is_some()
            || editor.source_tab.is_some()
            || editor.loading
            || editor.load_failed
            || editor.saving
            || editor.kind == kind
        {
            return;
        }
        if let Some(editor) = self.editor.as_mut() {
            if kind.is_plain_tcp() || editor.kind.is_plain_tcp() {
                let port = match kind {
                    ProfileKind::Telnet => "23",
                    ProfileKind::RawTcp => "",
                    _ => "22",
                };
                editor.port.update(cx, |state, cx| {
                    state.set_value(port.to_string(), window, cx)
                });
            }
            editor.kind = kind;
            editor.error = None;
        }
        if kind == ProfileKind::Serial {
            self.load_editor_serial_ports(window, cx);
        }
        cx.notify();
    }

    /// Reads the ports this machine has for the open form.
    ///
    /// The read is tagged with the editor generation, so a list that arrives
    /// after the editor was closed or replaced is dropped.
    pub(super) fn load_editor_serial_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.editor_generation;
        #[cfg(test)]
        if let Some(result) = self.injected_serial_ports.take() {
            self.finish_editor_serial_ports(generation, result, cx);
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.serial.ports_loading {
            return;
        }
        editor.serial.ports_loading = true;
        editor.serial.ports_error = None;
        let services = std::sync::Arc::clone(&self.services);
        let task = cx.spawn_in(window, async move |this, cx| {
            let result = services.list_serial_ports().await;
            let _ = this.update(cx, |this, cx| {
                this.finish_editor_serial_ports(generation, result, cx);
            });
        });
        if let Some(editor) = self.editor.as_mut() {
            editor.serial.serial_task = Some(task);
        }
        cx.notify();
    }

    /// Applies a finished port read to the form that asked for it.
    pub(super) fn finish_editor_serial_ports(
        &mut self,
        generation: u64,
        result: Result<Vec<SerialPortEntry>, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.editor_generation {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.serial.ports_loading = false;
        editor.serial.serial_task = None;
        match result {
            Ok(ports) => {
                editor.serial.ports = ports;
                editor.serial.ports_error = None;
            }
            Err(error) => {
                editor.serial.ports.clear();
                editor.serial.ports_error = Some(error);
            }
        }
        cx.notify();
    }

    /// Points the serial form at one detected port.
    pub(super) fn select_editor_serial_port(
        &mut self,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        let entry = editor
            .serial
            .ports
            .iter()
            .find(|entry| entry.path == path)
            .cloned();
        if let Some(entry) = entry {
            editor.serial.choose_detected(&entry, window, cx);
        } else {
            editor.serial.choose_unlisted(&path, window, cx);
        }
        editor.error = None;
        cx.notify();
    }

    /// Reveals the manual port field for a path the list does not know.
    pub(super) fn choose_editor_serial_other_port(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.serial.choose_other(window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Sets one of the baud rates the dialog offers.
    pub(super) fn set_editor_serial_baud_rate(
        &mut self,
        rate: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        editor.serial.set_baud_rate(rate, window, cx);
        editor.error = None;
        cx.notify();
    }

    /// Applies one framing choice and clears a stale error.
    fn change_editor_serial(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut SerialEditorState),
    ) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.loading || editor.load_failed || editor.saving {
            return;
        }
        change(&mut editor.serial);
        editor.error = None;
        cx.notify();
    }

    pub(super) fn set_editor_serial_data_bits(&mut self, bits: u8, cx: &mut Context<Self>) {
        self.change_editor_serial(cx, |serial| serial.data_bits = bits);
    }

    pub(super) fn set_editor_serial_parity(
        &mut self,
        parity: SerialParity,
        cx: &mut Context<Self>,
    ) {
        self.change_editor_serial(cx, |serial| serial.parity = parity);
    }

    pub(super) fn set_editor_serial_stop_bits(&mut self, bits: u8, cx: &mut Context<Self>) {
        self.change_editor_serial(cx, |serial| serial.stop_bits = bits);
    }

    pub(super) fn set_editor_serial_flow_control(
        &mut self,
        flow: SerialFlowControl,
        cx: &mut Context<Self>,
    ) {
        self.change_editor_serial(cx, |serial| serial.flow_control = flow);
    }

    pub(super) fn set_editor_serial_line_ending(
        &mut self,
        ending: SerialLineEnding,
        cx: &mut Context<Self>,
    ) {
        self.change_editor_serial(cx, |serial| serial.line_ending = ending);
    }

    pub(super) fn set_editor_serial_receive_newline(
        &mut self,
        newline: SerialReceiveNewline,
        cx: &mut Context<Self>,
    ) {
        self.change_editor_serial(cx, |serial| serial.receive_newline = newline);
    }

    pub(super) fn set_editor_serial_local_echo(&mut self, echo: bool, cx: &mut Context<Self>) {
        self.change_editor_serial(cx, |serial| serial.local_echo = echo);
    }

    pub(super) fn set_editor_serial_timestamps(
        &mut self,
        timestamps: bool,
        cx: &mut Context<Self>,
    ) {
        self.change_editor_serial(cx, |serial| serial.timestamps = timestamps);
    }

    pub(super) fn set_editor_serial_hex_view(&mut self, hex: bool, cx: &mut Context<Self>) {
        self.change_editor_serial(cx, |serial| serial.hex_view = hex);
    }

    /// Answers the next port read instead of asking the machine, so a test
    /// needs no serial hardware.
    #[cfg(test)]
    pub(super) fn set_serial_ports_for_test(
        &mut self,
        result: Result<Vec<SerialPortEntry>, String>,
    ) {
        self.injected_serial_ports = Some(result);
    }

    /// Reveals the manual port field without asking the machine.
    #[cfg(test)]
    pub(super) fn editor_serial_choosing_other_for_test(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.serial.choosing_other)
    }

    /// The port path the manual field holds.
    #[cfg(test)]
    pub(super) fn editor_serial_port_path_for_test(&self, cx: &App) -> Option<String> {
        self.editor
            .as_ref()
            .map(|editor| editor.serial.port_path.read(cx).value().to_string())
    }

    /// The ports the open form last read.
    #[cfg(test)]
    pub(super) fn editor_serial_ports_for_test(&self) -> Option<&[SerialPortEntry]> {
        self.editor
            .as_ref()
            .map(|editor| editor.serial.ports.as_slice())
    }

    /// The USB device the chosen port would remember.
    #[cfg(test)]
    pub(super) fn editor_serial_usb_for_test(&self) -> Option<SerialUsbId> {
        self.editor
            .as_ref()
            .and_then(|editor| editor.serial.usb.clone())
    }

    /// The settings Save would write, for a test that reads them back.
    #[cfg(test)]
    pub(super) fn editor_serial_options_for_test(&self, cx: &App) -> Option<SerialOptions> {
        self.editor.as_ref().map(|editor| editor.serial.options(cx))
    }

    /// The kind the open form edits.
    #[cfg(test)]
    pub(super) fn editor_kind_for_test(&self) -> Option<ProfileKind> {
        self.editor.as_ref().map(|editor| editor.kind)
    }
}
