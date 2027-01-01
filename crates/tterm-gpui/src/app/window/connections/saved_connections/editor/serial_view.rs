//! The serial connection form's widgets.
//!
//! The form shows the shared name and group fields, then the port picker with
//! its Refresh and manual fallback, the baud rate with its presets, and the
//! framing and display choices. Host, sign-in, proxy and jump-host sections
//! belong to SSH and are left out entirely, and every control carries a stable
//! debug selector for the window tests.

use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::serial::settings::{
    SERIAL_BAUD_RATES, SERIAL_DATA_BITS, SERIAL_STOP_BITS, format_usb_id, serial_port_description,
};
use tterm_core::serial::{
    SerialFlowControl, SerialLineEnding, SerialParity, SerialPortEntry, SerialReceiveNewline,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::REFRESH_CW;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::profile::ProfileKind;
use super::super::{EDITOR_NAME_ID, SavedConnectionsUi};
use super::serial::{
    EDITOR_KIND_ID, EDITOR_KIND_SERIAL_ID, EDITOR_KIND_SSH_ID, EDITOR_SERIAL_BAUD_ID,
    EDITOR_SERIAL_DATA_BITS_ID, EDITOR_SERIAL_FLOW_CONTROL_ID, EDITOR_SERIAL_HEX_VIEW_ID,
    EDITOR_SERIAL_LINE_ENDING_ID, EDITOR_SERIAL_LOCAL_ECHO_ID, EDITOR_SERIAL_PARITY_ID,
    EDITOR_SERIAL_PORT_ERROR_ID, EDITOR_SERIAL_PORT_ID, EDITOR_SERIAL_PORT_PATH_ID,
    EDITOR_SERIAL_PORT_REFRESH_ID, EDITOR_SERIAL_RECEIVE_NEWLINE_ID, EDITOR_SERIAL_SECTION_ID,
    EDITOR_SERIAL_STOP_BITS_ID, EDITOR_SERIAL_TIMESTAMPS_ID, serial_baud_preset_id,
    serial_other_port_id, serial_port_option_id,
};
use super::view::{field_hint, labeled_input, section_label, toggle_row};
use super::{Editor, serial::SerialEditorState};

const FORM_GAP: f32 = 12.0;

/// One chip's click handler, boxed so a row can hold chips of different data.
type ChipCallback = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// One chip: its debug selector, its label, whether it is selected, and what
/// a click does.
type Chip = (String, String, bool, ChipCallback);

impl SavedConnectionsUi {
    /// The SSH / Serial switcher at the top of the form.
    ///
    /// A new connection may change kind until it is saved. An existing one
    /// cannot: converting it would drop the other kind's fields.
    pub(super) fn editor_kind_switcher(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let disabled = editor.id.is_some()
            || editor.source_tab.is_some()
            || editor.saving
            || editor.loading
            || editor.load_failed;
        let choices = [
            (
                EDITOR_KIND_SSH_ID,
                keys::serial::CONNECTION_TYPE_SSH,
                ProfileKind::Ssh,
            ),
            (
                "saved-connections-editor-kind-local",
                keys::serial::CONNECTION_TYPE_TERMINAL,
                ProfileKind::Local,
            ),
            (
                "saved-connections-editor-kind-telnet",
                keys::serial::CONNECTION_TYPE_TELNET,
                ProfileKind::Telnet,
            ),
            (
                "saved-connections-editor-kind-tcp",
                keys::serial::CONNECTION_TYPE_TCP,
                ProfileKind::RawTcp,
            ),
            (
                EDITOR_KIND_SERIAL_ID,
                keys::serial::CONNECTION_TYPE_SERIAL,
                ProfileKind::Serial,
            ),
        ];
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
        for (id, key, kind) in choices {
            let label = self.text(cx, key);
            let on_click: ChipCallback = Box::new(cx.listener(move |this, _, window, cx| {
                this.set_editor_kind(kind, window, cx);
            }));
            row = row.child(serial_chip(
                id.to_string(),
                label,
                editor.kind == kind,
                disabled,
                theme,
                on_click,
            ));
        }
        div()
            .id(EDITOR_KIND_ID)
            .debug_selector(|| EDITOR_KIND_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(
                theme,
                self.text(cx, keys::serial::CONNECTION_TYPE),
            ))
            .child(row)
    }

    /// The serial form's column: the shared identity, the port and framing,
    /// then the session choices a port shares with an SSH connection.
    pub(super) fn serial_editor_columns(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let name_label = self.text(cx, keys::CONNECTION_TITLE);
        let encoding_description = self.text(cx, keys::serial::ENCODING_DESC);
        div()
            .id(EDITOR_SERIAL_SECTION_ID)
            .debug_selector(|| EDITOR_SERIAL_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .gap(px(FORM_GAP))
            .child(labeled_input(
                EDITOR_NAME_ID,
                name_label,
                &editor.name,
                theme,
            ))
            .child(self.group_field(cx, editor))
            .child(self.serial_port_field(cx, editor))
            .child(self.serial_baud_field(cx, editor))
            .child(self.serial_framing_fields(cx, editor))
            .child(self.serial_display_fields(cx, editor))
            .child(self.encoding_field_with(cx, editor, encoding_description))
            .child(self.editor_serial_session_section(cx, editor))
    }

    /// The detected ports, a saved one that is not plugged in, the manual
    /// fallback and the Refresh action.
    fn serial_port_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let disabled = serial_disabled(editor);
        let serial = &editor.serial;
        let saved = serial.selected_port.trim().to_string();
        let listed = serial.ports.iter().any(|port| port.path == saved);
        let mut chips: Vec<Chip> = Vec::new();
        for port in &serial.ports {
            let path = port.path.clone();
            chips.push((
                serial_port_option_id(&port.path),
                port_option_label(port),
                !serial.choosing_other && serial.selected_port == port.path,
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.select_editor_serial_port(path.clone(), window, cx);
                })),
            ));
        }
        // A saved port that is not plugged in keeps its place, named so the
        // user knows why the dialog could not find it.
        if !saved.is_empty() && !listed && !serial.choosing_other {
            let path = saved.clone();
            let label = self.text_with(
                cx,
                keys::serial::NOT_CONNECTED,
                &[("port", ArgumentValue::Text(&saved))],
            );
            chips.push((
                serial_port_option_id(&saved),
                label,
                true,
                Box::new(cx.listener(move |this, _, window, cx| {
                    this.select_editor_serial_port(path.clone(), window, cx);
                })),
            ));
        }
        let other_label = self.text(cx, keys::serial::OTHER_PORT);
        chips.push((
            serial_other_port_id(),
            other_label,
            serial.choosing_other,
            Box::new(cx.listener(|this, _, window, cx| {
                this.choose_editor_serial_other_port(window, cx);
            })),
        ));
        let refresh_disabled = disabled || serial.ports_loading;
        let refresh_label = self.text(cx, keys::serial::REFRESH);
        let refresh = button(
            EDITOR_SERIAL_PORT_REFRESH_ID,
            "",
            Variant::Outline,
            ButtonSize::IconSm,
            ButtonState {
                disabled: refresh_disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| EDITOR_SERIAL_PORT_REFRESH_ID.to_string())
        .role(Role::Button)
        .aria_label(refresh_label)
        .action_icon_if(
            !refresh_disabled,
            REFRESH_CW,
            hsla(colors.foreground, 1.0),
            14.0,
        )
        .when(!refresh_disabled, |refresh| {
            refresh.on_click(cx.listener(|this, _, window, cx| {
                this.load_editor_serial_ports(window, cx);
            }))
        });
        let mut field = div()
            .id(EDITOR_SERIAL_PORT_ID)
            .debug_selector(|| EDITOR_SERIAL_PORT_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, self.text(cx, keys::serial::PORT)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(serial_chip_row(theme, chips, disabled))
                    .child(refresh),
            );
        if serial.choosing_other {
            field = field.child(labeled_input(
                EDITOR_SERIAL_PORT_PATH_ID,
                self.text(cx, keys::serial::PORT),
                &serial.port_path,
                theme,
            ));
        }
        if let Some(error) = &serial.ports_error {
            let message = self.text_with(
                cx,
                keys::serial::LIST_FAILED,
                &[("error", ArgumentValue::Text(error))],
            );
            field = field.child(field_hint(EDITOR_SERIAL_PORT_ERROR_ID, message, theme));
        } else if serial.ports.is_empty() && !serial.ports_loading && saved.is_empty() {
            let message = self.text(cx, keys::serial::NO_PORTS);
            field = field.child(field_hint(EDITOR_SERIAL_PORT_ERROR_ID, message, theme));
        }
        field
    }

    /// The baud-rate field with every rate the dialog offers beside it.
    fn serial_baud_field(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let disabled = serial_disabled(editor);
        let typed = editor
            .serial
            .baud_rate
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
            .ok();
        let presets: Vec<Chip> = SERIAL_BAUD_RATES
            .iter()
            .map(|rate| {
                let rate = *rate;
                (
                    serial_baud_preset_id(rate),
                    rate.to_string(),
                    typed == Some(rate),
                    Box::new(cx.listener(move |this, _, window, cx| {
                        this.set_editor_serial_baud_rate(rate, window, cx);
                    })) as ChipCallback,
                )
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(labeled_input(
                EDITOR_SERIAL_BAUD_ID,
                self.text(cx, keys::serial::BAUD_RATE),
                &editor.serial.baud_rate,
                theme,
            ))
            .child(serial_chip_row(theme, presets, disabled))
    }

    /// Data bits, parity, stop bits, flow control and the two line-ending
    /// choices, each as one row of chips.
    fn serial_framing_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let disabled = serial_disabled(editor);
        let serial = &editor.serial;
        let data_bits = serial_data_bits_chips(cx, serial);
        let parity = serial_parity_chips(self, cx, serial);
        let stop_bits = serial_stop_bits_chips(cx, serial);
        let flow_control = serial_flow_control_chips(self, cx, serial);
        let line_ending = serial_line_ending_chips(self, cx, serial);
        let receive_newline = serial_receive_newline_chips(self, cx, serial);
        div()
            .flex()
            .flex_col()
            .gap(px(FORM_GAP))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_DATA_BITS_ID,
                self.text(cx, keys::serial::DATA_BITS),
                data_bits,
                disabled,
            ))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_PARITY_ID,
                self.text(cx, keys::serial::PARITY),
                parity,
                disabled,
            ))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_STOP_BITS_ID,
                self.text(cx, keys::serial::STOP_BITS),
                stop_bits,
                disabled,
            ))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_FLOW_CONTROL_ID,
                self.text(cx, keys::serial::FLOW_CONTROL),
                flow_control,
                disabled,
            ))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_LINE_ENDING_ID,
                self.text(cx, keys::serial::LINE_ENDING),
                line_ending,
                disabled,
            ))
            .child(serial_choice_field(
                theme,
                EDITOR_SERIAL_RECEIVE_NEWLINE_ID,
                self.text(cx, keys::serial::RECEIVE_NEWLINE),
                receive_newline,
                disabled,
            ))
    }
    /// Local echo, timestamps and the hex view, each with its explanation.
    fn serial_display_fields(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let disabled = serial_disabled(editor);
        let serial = &editor.serial;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(toggle_row(
                EDITOR_SERIAL_LOCAL_ECHO_ID,
                self.text(cx, keys::serial::LOCAL_ECHO),
                self.text(cx, keys::serial::LOCAL_ECHO_DESC),
                serial.local_echo,
                disabled,
                self.theme,
                on_switch(cx, |this, echo, cx| {
                    this.set_editor_serial_local_echo(echo, cx)
                }),
            ))
            .child(toggle_row(
                EDITOR_SERIAL_TIMESTAMPS_ID,
                self.text(cx, keys::serial::TIMESTAMPS),
                self.text(cx, keys::serial::TIMESTAMPS_DESC),
                serial.timestamps,
                disabled,
                self.theme,
                on_switch(cx, |this, timestamps, cx| {
                    this.set_editor_serial_timestamps(timestamps, cx)
                }),
            ))
            .child(toggle_row(
                EDITOR_SERIAL_HEX_VIEW_ID,
                self.text(cx, keys::serial::HEX_VIEW),
                self.text(cx, keys::serial::HEX_VIEW_DESC),
                serial.hex_view,
                disabled,
                self.theme,
                on_switch(cx, |this, hex, cx| this.set_editor_serial_hex_view(hex, cx)),
            ))
    }
}

/// The data-bit counts a serial port accepts, as chips.
fn serial_data_bits_chips(
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    SERIAL_DATA_BITS
        .iter()
        .map(|bits| {
            let bits = *bits;
            (
                format!("{EDITOR_SERIAL_DATA_BITS_ID}-{bits}"),
                bits.to_string(),
                serial.data_bits == bits,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.set_editor_serial_data_bits(bits, cx);
                })) as ChipCallback,
            )
        })
        .collect()
}

/// The parity choices, as chips.
fn serial_parity_chips(
    picker: &SavedConnectionsUi,
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    [
        (SerialParity::None, "none", keys::serial::PARITY_NONE),
        (SerialParity::Odd, "odd", keys::serial::PARITY_ODD),
        (SerialParity::Even, "even", keys::serial::PARITY_EVEN),
    ]
    .into_iter()
    .map(|(value, id, label)| {
        (
            format!("{EDITOR_SERIAL_PARITY_ID}-{id}"),
            picker.text(cx, label),
            serial.parity == value,
            Box::new(cx.listener(move |this, _, _, cx| {
                this.set_editor_serial_parity(value, cx);
            })) as ChipCallback,
        )
    })
    .collect()
}

/// The stop-bit counts a serial port accepts, as chips.
fn serial_stop_bits_chips(
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    SERIAL_STOP_BITS
        .iter()
        .map(|bits| {
            let bits = *bits;
            (
                format!("{EDITOR_SERIAL_STOP_BITS_ID}-{bits}"),
                bits.to_string(),
                serial.stop_bits == bits,
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.set_editor_serial_stop_bits(bits, cx);
                })) as ChipCallback,
            )
        })
        .collect()
}

/// The flow-control choices, as chips.
fn serial_flow_control_chips(
    picker: &SavedConnectionsUi,
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    [
        (
            SerialFlowControl::None,
            "none",
            keys::serial::FLOW_CONTROL_NONE,
        ),
        (
            SerialFlowControl::Software,
            "software",
            keys::serial::FLOW_CONTROL_SOFTWARE,
        ),
        (
            SerialFlowControl::Hardware,
            "hardware",
            keys::serial::FLOW_CONTROL_HARDWARE,
        ),
    ]
    .into_iter()
    .map(|(value, id, label)| {
        (
            format!("{EDITOR_SERIAL_FLOW_CONTROL_ID}-{id}"),
            picker.text(cx, label),
            serial.flow_control == value,
            Box::new(cx.listener(move |this, _, _, cx| {
                this.set_editor_serial_flow_control(value, cx);
            })) as ChipCallback,
        )
    })
    .collect()
}

/// What Enter sends, as chips.
fn serial_line_ending_chips(
    picker: &SavedConnectionsUi,
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    [
        (SerialLineEnding::Cr, "cr", keys::serial::LINE_ENDING_CR),
        (SerialLineEnding::Lf, "lf", keys::serial::LINE_ENDING_LF),
        (
            SerialLineEnding::Crlf,
            "crlf",
            keys::serial::LINE_ENDING_CRLF,
        ),
    ]
    .into_iter()
    .map(|(value, id, label)| {
        (
            format!("{EDITOR_SERIAL_LINE_ENDING_ID}-{id}"),
            picker.text(cx, label),
            serial.line_ending == value,
            Box::new(cx.listener(move |this, _, _, cx| {
                this.set_editor_serial_line_ending(value, cx);
            })) as ChipCallback,
        )
    })
    .collect()
}

/// How a device's half line break is completed, as chips.
fn serial_receive_newline_chips(
    picker: &SavedConnectionsUi,
    cx: &Context<SavedConnectionsUi>,
    serial: &SerialEditorState,
) -> Vec<Chip> {
    [
        (
            SerialReceiveNewline::None,
            "none",
            keys::serial::RECEIVE_NEWLINE_NONE,
        ),
        (
            SerialReceiveNewline::Cr,
            "cr",
            keys::serial::RECEIVE_NEWLINE_CR,
        ),
        (
            SerialReceiveNewline::Lf,
            "lf",
            keys::serial::RECEIVE_NEWLINE_LF,
        ),
    ]
    .into_iter()
    .map(|(value, id, label)| {
        (
            format!("{EDITOR_SERIAL_RECEIVE_NEWLINE_ID}-{id}"),
            picker.text(cx, label),
            serial.receive_newline == value,
            Box::new(cx.listener(move |this, _, _, cx| {
                this.set_editor_serial_receive_newline(value, cx);
            })) as ChipCallback,
        )
    })
    .collect()
}

/// Whether the serial controls wait for a load or a save to finish.
fn serial_disabled(editor: &Editor) -> bool {
    editor.saving || editor.loading || editor.load_failed
}

/// The label of one detected port, as the connection dialog prints it:
/// `path — description (VID:PID)`, or the parts the device reports.
fn port_option_label(entry: &SerialPortEntry) -> String {
    let usb = entry
        .usb
        .as_ref()
        .map(|usb| format!(" ({})", format_usb_id(usb)))
        .unwrap_or_default();
    match serial_port_description(entry) {
        Some(description) => format!("{} — {}{usb}", entry.path, description),
        None => format!("{}{usb}", entry.path),
    }
}

/// A labeled field holding one row of chips.
fn serial_choice_field(
    theme: Theme,
    id: &'static str,
    label: String,
    chips: Vec<Chip>,
    disabled: bool,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_label(theme, label))
        .child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .child(serial_chip_row(theme, chips, disabled)),
        )
}

/// One row of chips; the row itself has no identity.
fn serial_chip_row(theme: Theme, chips: Vec<Chip>, disabled: bool) -> Div {
    let mut row = div().flex().flex_wrap().gap(px(6.0));
    for (id, label, selected, on_click) in chips {
        row = row.child(serial_chip(id, label, selected, disabled, theme, on_click));
    }
    row
}

/// One chip of a serial choice, filled while it is the selected one.
pub(super) fn serial_chip(
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    theme: Theme,
    on_click: ChipCallback,
) -> Stateful<Div> {
    let selector = id.clone();
    let aria_label = label.clone();
    button(
        id,
        label,
        if selected {
            Variant::Default
        } else {
            Variant::Outline
        },
        ButtonSize::Xs,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector.clone())
    .role(Role::Button)
    .aria_label(aria_label)
    .aria_selected(selected)
    .when(!disabled, |chip| chip.on_click(on_click))
}

/// Routes a switch's callback back to the picker that owns the editor.
fn on_switch<F>(
    cx: &Context<SavedConnectionsUi>,
    change: F,
) -> impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static
where
    F: Fn(&mut SavedConnectionsUi, bool, &mut Context<SavedConnectionsUi>) + 'static,
{
    let entity = cx.entity().downgrade();
    move |next, _, _, app| {
        let _ = entity.update(app, |this, cx| change(this, next, cx));
    }
}
