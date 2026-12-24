//! The control strip: what it draws and what its actions do to the port.

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::i18n::keys;
use tterm_core::serial::SerialLine;

use super::super::actions::SerialRequest;
use super::super::{
    BAR_DETAIL_ID, BAR_ID, BAR_KIND_ID, BAR_PORT_ID, BAR_PROGRESS_ID, BAR_STATE_ID, BREAK_ID,
    DTR_ID, HEX_ID, LOCAL_ECHO_ID, RECONNECT_ID, RESET_ID, RTS_ID, SEND_REPEAT_ID, SEND_SUBMIT_ID,
    SEND_TOGGLE_ID, TIMESTAMPS_ID,
};
use super::{harness, selector, serial_options};
use crate::terminal_demo::binding::scoped::ConnectionState;
use crate::terminal_demo::test_support::quiet_child;
use crate::terminal_demo::window::generation::GenerationKind;
use crate::terminal_demo::window::reconnect::reconnect_plan;
use crate::terminal_demo::window::reconnect_tests::{mark_ssh, ssh_options, with_workspace};

#[gpui_kit::test]
fn a_serial_tab_draws_its_port_details_and_actions(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB0", Some("utf-8")));
    assert!(harness.drawn(BAR_ID), "the tab shows its bar");
    assert!(harness.drawn(BAR_KIND_ID));
    assert!(harness.drawn(BAR_PORT_ID));
    assert!(harness.drawn(BAR_STATE_ID));
    assert!(harness.labelled("Serial"), "the badge names the kind");
    assert!(
        harness.labelled("/dev/ttyUSB0"),
        "the bar names the port's path"
    );
    assert!(harness.labelled("115200 8N1"), "the bar shows the framing");
    assert!(
        harness.labelled("UTF-8 (default)"),
        "the bar shows the charset"
    );
    assert!(
        harness.labelled("USB 1A86:7523"),
        "the bar shows the USB device"
    );
    for id in [
        DTR_ID,
        RTS_ID,
        RESET_ID,
        BREAK_ID,
        HEX_ID,
        TIMESTAMPS_ID,
        LOCAL_ECHO_ID,
        SEND_TOGGLE_ID,
        RECONNECT_ID,
    ] {
        assert!(harness.drawn(id), "{id} is drawn");
    }
}

#[gpui_kit::test]
fn a_port_without_a_usb_device_shows_only_its_framing(cx: &mut TestAppContext) {
    let mut options = serial_options("/dev/ttyS0", None);
    if let Some(serial) = options.serial.as_mut() {
        serial.usb = None;
    }
    let mut harness = harness(cx, options);
    assert!(harness.labelled("115200 8N1"));
    assert!(
        !harness.labelled("USB 1A86:7523"),
        "a port that names no USB device shows none"
    );
    assert!(harness.drawn(selector(format!("{BAR_DETAIL_ID}-0"))));
    assert!(
        !harness.drawn(selector(format!("{BAR_DETAIL_ID}-1"))),
        "the framing is the only detail"
    );
}

#[gpui_kit::test]
fn a_local_and_an_ssh_tab_draw_no_serial_bar(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            assert!(
                visual.debug_bounds(BAR_ID).is_none(),
                "a local tab has no serial bar"
            );
            mark_ssh(visual, &root, 1, ssh_options(None));
            visual.update(|window, cx| window.render_frame(cx));
            assert!(
                visual.debug_bounds(BAR_ID).is_none(),
                "an SSH tab has no serial bar either"
            );
        },
    );
}

#[gpui_kit::test]
fn a_waiting_port_shows_its_phase_instead_of_the_settings(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB1", Some("utf-8")));
    let detail = selector(format!("{BAR_DETAIL_ID}-0"));
    assert!(harness.drawn(detail));
    harness.dispatch(harness.progress_waiting("/dev/ttyUSB1", "device unplugged"));
    assert!(
        harness.drawn(BAR_PROGRESS_ID),
        "the waiting phase replaces the details"
    );
    assert!(!harness.drawn(detail), "the framing is not shown meanwhile");
    let label = harness.root.read_with(harness.visual, |prototype, cx| {
        prototype
            .ui
            .locale
            .read(cx)
            .translate(
                tterm_core::i18n::translate::TranslationRequest::new(
                    keys::connection::SERIAL_CONTROLS_WAITING,
                )
                .arguments(&[
                    (
                        "port",
                        tterm_core::i18n::translate::ArgumentValue::Text("/dev/ttyUSB1"),
                    ),
                    (
                        "reason",
                        tterm_core::i18n::translate::ArgumentValue::Text("device unplugged"),
                    ),
                ]),
            )
            .unwrap_or_default()
    });
    assert!(
        harness.labelled(&label),
        "the phase names the port: {label}"
    );
    assert_eq!(
        harness.binding().scoped_state().connection_state(),
        ConnectionState::Reconnecting
    );
    assert!(harness.click(DTR_ID));
    assert_eq!(harness.dtr(), Some(true));
    harness.dispatch(harness.progress_waiting("/dev/ttyUSB1", "still away"));
    assert_eq!(
        harness.dtr(),
        None,
        "a new progress report unsets the levels the old port was set to"
    );
}

#[gpui_kit::test]
fn the_dtr_and_rts_toggles_step_through_unset_on_and_off(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB2", None));
    assert!(harness.click(DTR_ID));
    assert_eq!(
        harness.requests(),
        [SerialRequest::SetSignals {
            dtr: Some(true),
            rts: None
        }],
        "the first press sets DTR"
    );
    assert_eq!(harness.dtr(), Some(true));
    assert!(harness.labelled("DTR on"), "the line says it is high");
    assert!(harness.click(DTR_ID));
    assert_eq!(harness.dtr(), Some(false));
    assert!(harness.labelled("DTR off"));
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::SetSignals {
            dtr: Some(false),
            rts: None
        })
    );

    assert!(harness.click(RTS_ID));
    assert_eq!(harness.rts(), Some(true));
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::SetSignals {
            dtr: None,
            rts: Some(true)
        }),
        "RTS is set without touching DTR"
    );
    assert!(harness.click(RTS_ID));
    assert_eq!(harness.rts(), Some(false));
    assert!(harness.labelled("RTS off"));
}

#[gpui_kit::test]
fn reset_pulses_rts_and_leaves_it_released(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB3", None));
    assert!(harness.click(RESET_ID));
    assert_eq!(
        harness.requests(),
        [SerialRequest::PulseLine {
            line: SerialLine::Rts
        }]
    );
    assert_eq!(harness.rts(), Some(false), "the pulse leaves RTS released");
    assert!(harness.labelled("RTS off"));
}

#[gpui_kit::test]
fn break_and_the_tab_toggles_reach_the_port_and_the_tab(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB4", None));
    assert!(harness.click(BREAK_ID));
    assert_eq!(harness.requests(), [SerialRequest::Break]);

    let binding = harness.binding();
    assert!(!binding.serial_timestamps());
    assert!(harness.click(TIMESTAMPS_ID));
    assert!(binding.serial_timestamps(), "Time stamps the output");

    assert!(!binding.serial_local_echo());
    assert!(harness.click(LOCAL_ECHO_ID));
    assert!(binding.serial_local_echo(), "Echo shows typed text");
    assert!(harness.click(LOCAL_ECHO_ID));
    assert!(!binding.serial_local_echo());
}

#[gpui_kit::test]
fn hex_switches_the_port_and_the_reconnect_choice(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB5", None));
    let binding = harness.binding();
    assert!(!binding.serial_hex_view());
    assert!(harness.click(HEX_ID));
    assert_eq!(harness.requests(), [SerialRequest::SetView { hex: true }]);
    assert!(binding.serial_hex_view(), "the tab now shows hex");
    let (connection, kind) = reconnect_plan(&binding).expect("a serial tab reconnects");
    assert_eq!(kind, GenerationKind::Serial);
    assert!(
        connection
            .serial
            .as_ref()
            .is_some_and(|serial| serial.hex_view),
        "a reconnect reopens with the hex view the bar set"
    );
    assert!(harness.click(HEX_ID));
    assert!(!binding.serial_hex_view());
}

#[gpui_kit::test]
fn a_failed_action_reports_and_leaves_the_state_alone(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB6", None));
    harness.backend.fail_next();
    assert!(harness.click(DTR_ID));
    let title = harness.text(keys::serial::CONTROLS_FAILED);
    assert!(
        harness.requested(&title, "the port refused the request"),
        "the failure names the control and its reason: {:?}",
        harness.toasts()
    );
    assert_eq!(harness.dtr(), None, "a refused set leaves the level unset");

    let binding = harness.binding();
    harness.backend.fail_next();
    assert!(harness.click(HEX_ID));
    assert!(
        !binding.serial_hex_view(),
        "a refused view change leaves the display as it was"
    );
}

#[gpui_kit::test]
fn reconnecting_the_generation_unsets_the_lines_and_stops_the_repeat(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("tterm-no-such-port", None));
    assert!(harness.click(DTR_ID));
    assert!(harness.click(RTS_ID));
    assert_eq!((harness.dtr(), harness.rts()), (Some(true), Some(true)));
    harness.send("AT");
    harness.set_interval("10");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating(), "the interval is running");

    // Reconnecting a serial tab from a missing device has no new generation
    // to attach, so the bar is moved the way a successful reconnect moves it.
    let new_binding = harness.binding();
    let bar = harness.bar();
    harness.visual.update(|_, cx| {
        bar.update(cx, |bar, cx| bar.on_reconnect(new_binding, cx));
    });
    harness.pump();
    assert_eq!(
        (harness.dtr(), harness.rts()),
        (None, None),
        "the new port knows nothing about the old levels"
    );
    assert!(
        !harness.repeating(),
        "the repeat belongs to the old session"
    );
}

#[gpui_kit::test]
fn an_exit_stops_the_repeat_and_leaves_the_lines_as_set(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB7", None));
    assert!(harness.click(DTR_ID));
    harness.send("AT");
    harness.set_interval("10");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating());

    harness.dispatch(AppEvent::Terminal(TerminalEvent::Exit {
        tab_id: format!("gpui-{}", harness.tab_id),
        reason: Some("device unplugged".to_string()),
    }));
    assert_eq!(
        harness.dtr(),
        Some(true),
        "the bar keeps showing the level the port was last set to"
    );
    assert!(!harness.repeating(), "a closed port cannot repeat a send");
    assert_eq!(
        harness.binding().scoped_state().connection_state(),
        ConnectionState::Error
    );
}

#[gpui_kit::test]
fn a_split_serial_pane_keeps_its_grip_below_the_serial_bar(cx: &mut TestAppContext) {
    use crate::terminal_demo::command::CommandSpec;
    use crate::terminal_demo::window::split_state::Edge;

    let harness = harness(cx, serial_options("/dev/ttyUSB8", Some("utf-8")));
    let tab_id = harness.tab_id;
    harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
            });
            workspace.select_tab(tab_id, window, cx);
            workspace.split_tab(2, tab_id, Edge::Right, window, cx);
        });
        window.render_frame(cx);
    });
    let bar = harness
        .visual
        .debug_bounds(BAR_ID)
        .expect("the serial pane draws its bar");
    let grip = harness
        .visual
        .debug_bounds(selector(format!("workspace-pane-grip-{tab_id}")))
        .expect("the split serial pane draws its grip");
    assert!(
        grip.top() >= bar.bottom(),
        "the grip sits below the serial bar: grip {:?}, bar {:?}",
        grip,
        bar
    );
}
