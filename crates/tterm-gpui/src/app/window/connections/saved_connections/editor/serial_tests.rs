//! Window regressions for the serial connection form.
//!
//! The tests drive the same controls the user clicks: the kind switcher, the
//! port list, the baud presets, the framing chips and the display switches.
//! Port reads are injected, so no test needs serial hardware.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Entity, MouseButton, TestAppContext, VisualTestContext};
use serde_json::json;
use tterm_core::config::AppConfig;
use tterm_core::profiles::launch::{SavedProfileSummary, launch_from_saved_connection_profile};
use tterm_core::profiles::types::SavedProfile;
use tterm_core::serial::settings::default_serial_options;
use tterm_core::serial::{SerialOptions, SerialParity, SerialPortEntry, SerialUsbId};
use tterm_core::workspace::tab::{ConnectionType, TabType};

use super::super::profile::{ProfileDraft, ProfileKind};
use super::super::{
    EDIT_BUTTON_ID, EDITOR_HOST_ID, EDITOR_SAVE_ID, NEW_BUTTON_ID, OPEN_BUTTON_ID,
    SavedConnectionsUi,
};
use super::serial::{
    EDITOR_KIND_SERIAL_ID, EDITOR_SERIAL_BAUD_ID, EDITOR_SERIAL_DATA_BITS_ID,
    EDITOR_SERIAL_HEX_VIEW_ID, EDITOR_SERIAL_LINE_ENDING_ID, EDITOR_SERIAL_LOCAL_ECHO_ID,
    EDITOR_SERIAL_PARITY_ID, EDITOR_SERIAL_PORT_ERROR_ID, EDITOR_SERIAL_PORT_PATH_ID,
    EDITOR_SERIAL_RECEIVE_NEWLINE_ID, EDITOR_SERIAL_STOP_BITS_ID, EDITOR_SERIAL_TIMESTAMPS_ID,
    serial_baud_preset_id, serial_other_port_id, serial_port_option_id,
};
use super::state::EditorField;
use super::test_connection::EDITOR_TEST_ID;
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

const SERIAL_PORT: &str = "/dev/ttyUSB0";
const UNPLUGGED_PORT: &str = "/dev/ttyUSB9";

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

fn picker<'a>(root: &'a Entity<Prototype>, cx: &'a App) -> &'a SavedConnectionsUi {
    root.read(cx).ui.saved_connections.read(cx)
}

fn with_picker(
    root: &Entity<Prototype>,
    cx: &mut App,
    update: impl FnOnce(&mut SavedConnectionsUi, &mut gpui_kit::Context<SavedConnectionsUi>),
) {
    let picker = root.read(cx).ui.saved_connections.clone();
    picker.update(cx, update);
}

/// Leaks a generated selector so a debug lookup can take a `'static` one.
fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn scroll_body(harness: &mut Harness<'_>, offset: f32) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.scroll_editor_body_for_test(-offset, cx);
        });
        window.render_frame(cx);
    });
}

fn focus_field(harness: &mut Harness<'_>, field: EditorField) {
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.focus_editor_field_for_test(field, window, cx);
        });
    });
}

fn type_into(harness: &mut Harness<'_>, field: EditorField, text: &str) {
    focus_field(harness, field);
    harness.visual.simulate_input(text);
}

fn clear_field(harness: &mut Harness<'_>, field: EditorField, previous: &str) {
    focus_field(harness, field);
    for _ in 0..previous.chars().count() {
        harness.visual.simulate_keystrokes("backspace");
    }
}

fn usb() -> SerialUsbId {
    SerialUsbId {
        vid: 0x1a86,
        pid: 0x7523,
        serial_number: Some("A1".to_string()),
    }
}

fn serial_ports() -> Vec<SerialPortEntry> {
    vec![
        SerialPortEntry {
            path: SERIAL_PORT.to_string(),
            kind: "usb",
            usb: Some(usb()),
            manufacturer: Some("wch.cn".to_string()),
            product: Some("USB Serial".to_string()),
        },
        SerialPortEntry {
            path: "/dev/ttyS0".to_string(),
            kind: "unknown",
            usb: None,
            manufacturer: None,
            product: None,
        },
    ]
}

fn serial_summary() -> SavedProfileSummary {
    SavedProfileSummary {
        id: "console".to_string(),
        name: "Console".to_string(),
        connection_type: "serial".to_string(),
        distro: None,
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
        serial_port: Some(UNPLUGGED_PORT.to_string()),
        serial_summary: Some("115200 8N1".to_string()),
    }
}

fn serial_draft(port: &str) -> ProfileDraft {
    ProfileDraft {
        id: Some("console".to_string()),
        kind: ProfileKind::Serial,
        name: "Console".to_string(),
        serial: SerialOptions {
            port: port.to_string(),
            baud_rate: 115_200,
            usb: Some(usb()),
            ..default_serial_options()
        },
        ..ProfileDraft::default()
    }
}

fn open_new_serial_editor(harness: &mut Harness<'_>, ports: Result<Vec<SerialPortEntry>, String>) {
    open_picker(harness);
    click(harness.visual, NEW_BUTTON_ID);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_serial_ports_for_test(ports);
        });
    });
    click(harness.visual, EDITOR_KIND_SERIAL_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    // The SSH-only sections are not part of a serial form.
    assert!(harness.visual.debug_bounds(EDITOR_HOST_ID).is_none());
    assert!(harness.visual.debug_bounds(EDITOR_TEST_ID).is_none());
}

#[gpui_kit::test]
fn a_new_serial_profile_picks_a_detected_port_and_saves_its_framing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_new_serial_editor(&mut harness, Ok(serial_ports()));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.editor_kind_for_test(), Some(ProfileKind::Serial));
        assert_eq!(
            picker
                .editor_serial_ports_for_test()
                .map(|ports| ports.len()),
            Some(2)
        );
    });

    click(harness.visual, &serial_port_option_id(SERIAL_PORT));
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert_eq!(picker.editor_serial_usb_for_test(), Some(usb()));
        assert_eq!(
            picker
                .editor_serial_options_for_test(cx)
                .map(|serial| serial.port),
            Some(SERIAL_PORT.to_string())
        );
    });

    click(harness.visual, &serial_baud_preset_id(9600));
    scroll_body(&mut harness, 240.0);
    click(harness.visual, &format!("{EDITOR_SERIAL_DATA_BITS_ID}-7"));
    click(harness.visual, &format!("{EDITOR_SERIAL_PARITY_ID}-even"));
    click(harness.visual, &format!("{EDITOR_SERIAL_STOP_BITS_ID}-2"));
    scroll_body(&mut harness, 400.0);
    click(
        harness.visual,
        &format!("{EDITOR_SERIAL_LINE_ENDING_ID}-crlf"),
    );
    click(
        harness.visual,
        &format!("{EDITOR_SERIAL_RECEIVE_NEWLINE_ID}-lf"),
    );
    scroll_body(&mut harness, 520.0);
    click(harness.visual, EDITOR_SERIAL_LOCAL_ECHO_ID);
    click(harness.visual, EDITOR_SERIAL_TIMESTAMPS_ID);
    click(harness.visual, EDITOR_SERIAL_HEX_VIEW_ID);

    type_into(&mut harness, EditorField::Name, "Bench console");
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let serial = picker
            .editor_serial_options_for_test(cx)
            .expect("an open serial form");
        assert_eq!(serial.port, SERIAL_PORT);
        assert_eq!(serial.baud_rate, 9600);
        assert_eq!(serial.data_bits, 7);
        assert_eq!(serial.parity, SerialParity::Even);
        assert_eq!(serial.stop_bits, 2);
        assert!(serial.line_ending == tterm_core::serial::SerialLineEnding::Crlf);
        assert!(serial.receive_newline == tterm_core::serial::SerialReceiveNewline::Lf);
        assert!(serial.local_echo, "local echo off");
        assert!(serial.timestamps, "timestamps off");
        assert!(serial.hex_view, "hex view off");
        assert_eq!(serial.usb, Some(usb()));
    });

    let draft = harness.visual.update(|_, cx| {
        picker(&root, cx)
            .editor_draft_for_test(cx)
            .expect("an open form")
    });
    assert_eq!(draft.kind, ProfileKind::Serial);
    assert_eq!(draft.name, "Bench console");
    assert_eq!(draft.serial.port, SERIAL_PORT);
    assert_eq!(draft.serial.usb, Some(usb()));

    // Saving writes the serial record and lists it again.
    let mut saved = serial_summary();
    saved.name = "Bench console".to_string();
    saved.serial_port = Some(SERIAL_PORT.to_string());
    saved.serial_summary = Some("9600 7E2".to_string());
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("console".to_string()));
            picker.set_next_connection_load_for_test(Ok(vec![saved]));
        });
    });
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        let submitted = picker
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert_eq!(submitted.kind, ProfileKind::Serial);
        assert_eq!(submitted.serial.port, SERIAL_PORT);
        assert_eq!(submitted.serial.baud_rate, 9600);
        assert_eq!(submitted.serial.data_bits, 7);
        assert_eq!(submitted.serial.parity, SerialParity::Even);
        assert_eq!(submitted.serial.stop_bits, 2);
        assert_eq!(submitted.serial.usb, Some(usb()));
        assert!(!picker.editor_is_open(), "saving returns to the list");
        assert_eq!(
            picker.profiles().first().map(|profile| profile.id.as_str()),
            Some("console")
        );
        assert_eq!(
            picker.metadata_items_for_test("console", cx),
            ["Serial".to_string(), "9600 7E2".to_string()]
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_manual_serial_port_needs_a_path_and_a_positive_baud_rate(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_new_serial_editor(&mut harness, Err("no adapter".to_string()));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(EDITOR_SERIAL_PORT_ERROR_ID)
            .is_some(),
        "a failed port read explains itself"
    );

    click(harness.visual, &serial_other_port_id());
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(EDITOR_SERIAL_PORT_PATH_ID)
            .is_some(),
        "Other port… reveals the manual field"
    );
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.editor_serial_choosing_other_for_test());
        assert_eq!(picker.editor_serial_usb_for_test(), None);
    });

    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(
            picker
                .editor_error_for_test()
                .is_some_and(|error| error.contains("Choose a serial port")),
            "an empty manual port is named on its own field"
        );
        assert!(picker.editor_field_focused_for_test(EditorField::SerialPort, window, cx));
    });

    type_into(&mut harness, EditorField::SerialPort, "/dev/ttyS0");
    harness.visual.update(|_, cx| {
        assert_eq!(
            picker(&root, cx)
                .editor_serial_port_path_for_test(cx)
                .as_deref(),
            Some("/dev/ttyS0")
        );
    });
    clear_field(&mut harness, EditorField::SerialBaudRate, "115200");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(
            picker
                .editor_error_for_test()
                .is_some_and(|error| error.contains("baud rate greater than 0")),
            "an empty baud rate is named on its own field"
        );
        assert!(picker.editor_field_focused_for_test(EditorField::SerialBaudRate, window, cx));
    });

    type_into(&mut harness, EditorField::SerialBaudRate, "0");
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            picker(&root, cx)
                .editor_error_for_test()
                .is_some_and(|error| error.contains("baud rate greater than 0"))
        );
    });

    clear_field(&mut harness, EditorField::SerialBaudRate, "0");
    type_into(&mut harness, EditorField::SerialBaudRate, "9600");
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("console".to_string()));
        });
    });
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        let submitted = picker
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert_eq!(submitted.kind, ProfileKind::Serial);
        assert_eq!(submitted.serial.port, "/dev/ttyS0");
        assert_eq!(submitted.serial.baud_rate, 9600);
        assert_eq!(submitted.serial.usb, None);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn editing_an_unplugged_serial_profile_keeps_its_port_and_saves_changes(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_connection_profiles_for_test(Ok(vec![serial_summary()]), cx);
            picker.set_editor_load_for_test(Ok(serial_draft(UNPLUGGED_PORT)));
            picker.set_serial_ports_for_test(Ok(serial_ports()));
        });
    });
    open_picker(&mut harness);
    click(harness.visual, EDIT_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(selector(serial_port_option_id(UNPLUGGED_PORT)))
            .is_some(),
        "a saved port that is not plugged in keeps its place"
    );
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert_eq!(picker.editor_kind_for_test(), Some(ProfileKind::Serial));
        assert_eq!(picker.editor_serial_usb_for_test(), Some(usb()));
        assert_eq!(
            picker
                .editor_serial_options_for_test(cx)
                .map(|serial| serial.port),
            Some(UNPLUGGED_PORT.to_string())
        );
    });

    click(harness.visual, &serial_baud_preset_id(9600));
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_editor_save_for_test(Ok("console".to_string()));
        });
    });
    click(harness.visual, EDITOR_SAVE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let submitted = picker(&root, cx)
            .submitted_editor_draft_for_test()
            .expect("the saved draft");
        assert_eq!(submitted.kind, ProfileKind::Serial);
        assert_eq!(submitted.serial.port, UNPLUGGED_PORT);
        assert_eq!(submitted.serial.baud_rate, 9600);
        assert_eq!(submitted.serial.usb, Some(usb()));
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_saved_serial_profile_opens_a_serial_tab(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let root = harness.root.clone();
    let profile: SavedProfile = serde_json::from_value(json!({
        "id": "console",
        "name": "Console",
        "connection_type": "serial",
        "serial": {
            "port": "/dev/tty.usbserial-test",
            "baudRate": 115200,
            "dataBits": 8,
            "parity": "none",
            "stopBits": 1
        }
    }))
    .expect("the serial profile fixture");
    let launch = launch_from_saved_connection_profile(&profile).expect("a serial launch");
    assert!(launch.summary.is_serial());

    let before = harness.visual.update(|_, cx| root.read(cx).tabs.len());
    harness.visual.update(|window, cx| {
        let new_id = root
            .update(cx, |workspace, cx| {
                workspace.open_saved_profile_launch(launch, window, cx)
            })
            .expect("the saved serial profile should open one tab");
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), before + 1);
        assert_eq!(workspace.tabs.active_id(), new_id);
        let tab = workspace.tabs.get(new_id).expect("the serial tab").saved();
        assert_eq!(tab.tab_type, TabType::Serial);
        let connection = tab.connection.as_ref().expect("the serial connection");
        assert_eq!(connection.connection_type, Some(ConnectionType::Serial));
        let serial = connection
            .saved_field("serial")
            .expect("the saved serial settings");
        assert_eq!(
            serial.get("port").and_then(serde_json::Value::as_str),
            Some("/dev/tty.usbserial-test")
        );
        assert_eq!(
            serial.get("baudRate").and_then(serde_json::Value::as_u64),
            Some(115_200)
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

/// The baud field is a text input, so this proves it accepts a rate that no
/// preset offers.
#[gpui_kit::test]
fn a_serial_baud_rate_can_be_typed_beyond_the_presets(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_new_serial_editor(&mut harness, Ok(serial_ports()));
    click(harness.visual, &serial_port_option_id(SERIAL_PORT));
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(EDITOR_SERIAL_BAUD_ID).is_some());
    clear_field(&mut harness, EditorField::SerialBaudRate, "115200");
    type_into(&mut harness, EditorField::SerialBaudRate, "250000");
    harness.visual.update(|_, cx| {
        assert_eq!(
            picker(&root, cx)
                .editor_serial_options_for_test(cx)
                .map(|serial| serial.baud_rate),
            Some(250_000)
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn network_forms_have_protocol_specific_ports_and_no_ssh_login(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_picker(&mut harness);
    click(harness.visual, NEW_BUTTON_ID);
    for (id, kind, port) in [
        (
            "saved-connections-editor-kind-telnet",
            ProfileKind::Telnet,
            "23",
        ),
        ("saved-connections-editor-kind-tcp", ProfileKind::RawTcp, ""),
    ] {
        click(harness.visual, id);
        assert!(harness.visual.debug_bounds(EDITOR_HOST_ID).is_some());
        assert!(harness.visual.debug_bounds(EDITOR_TEST_ID).is_none());
        harness.visual.update(|_, cx| {
            let editor = picker(&root, cx).editor.as_ref().unwrap();
            assert_eq!(editor.kind, kind);
            assert_eq!(editor.values(cx).port, port);
        });
    }
    type_into(&mut harness, EditorField::Host, "localhost");
    type_into(&mut harness, EditorField::Port, "9001");
    harness.visual.update(|window, cx| {
        let draft = picker(&root, cx).editor_draft_for_test(cx).unwrap();
        assert_eq!(draft.host, "localhost");
        assert_eq!(draft.port, "9001");
        window.remove_window();
    });
}
