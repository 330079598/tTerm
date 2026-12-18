//! The send bar: its draft, its echo, its history entry and its repeat.

use gpui_kit::TestAppContext;
use tterm_core::i18n::keys;
use tterm_core::serial::history::SerialSendMode;

use super::super::actions::SerialRequest;
use super::super::{
    SEND_APPEND_ENTER_ID, SEND_BAR_ID, SEND_ECHO_ID, SEND_HISTORY_TOGGLE_ID, SEND_INPUT_ID,
    SEND_INTERVAL_ID, SEND_MODE_HEX_ID, SEND_MODE_TEXT_ID, SEND_PROTOCOL_ID, SEND_RECEIVE_ID,
    SEND_REPEAT_ID, SEND_SUBMIT_ID, SEND_TOGGLE_ID,
};
use super::{harness, serial_options};
use crate::terminal_demo::window::split_session_tests::quiet_child;
use std::time::Duration;

#[gpui_kit::test]
fn the_send_action_shows_the_bar_and_loads_the_history(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB8", None));
    assert!(!harness.drawn(SEND_BAR_ID), "the send bar starts hidden");
    harness.open_send_bar();
    for id in [
        SEND_MODE_TEXT_ID,
        SEND_MODE_HEX_ID,
        SEND_HISTORY_TOGGLE_ID,
        SEND_INPUT_ID,
        SEND_APPEND_ENTER_ID,
        SEND_ECHO_ID,
        SEND_REPEAT_ID,
        SEND_INTERVAL_ID,
        SEND_SUBMIT_ID,
        SEND_PROTOCOL_ID,
        SEND_RECEIVE_ID,
    ] {
        assert!(harness.drawn(id), "{id} is drawn in the send bar");
    }
    assert!(
        harness.requests().contains(&SerialRequest::ListSends {
            connection_key: "profile:console".to_string()
        }),
        "opening the bar reads the connection's sends"
    );
    assert!(harness.click(SEND_TOGGLE_ID));
    assert!(!harness.drawn(SEND_BAR_ID), "the action hides it again");
}

#[gpui_kit::test]
fn a_text_send_appends_enter_echoes_and_records(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB9", None));
    harness.send("AT");
    assert_eq!(
        harness.last_write(),
        Some(SerialRequest::WriteText {
            data: "AT\r".to_string()
        }),
        "text goes out the way typing does, with its Enter"
    );
    let text = harness.screen();
    assert!(
        text.contains("→ AT\\r"),
        "the terminal echoes what the bar sent: {text}"
    );
    let sends = harness.sends();
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].mode, SerialSendMode::Text);
    assert_eq!(sends[0].text, "AT");
    assert_eq!(harness.input_text(), "AT", "the draft stays for a resend");
    let call = harness
        .backend
        .calls()
        .pop()
        .expect("the send reached the backend");
    assert_eq!(call.target.tab_id, "gpui-1");
    assert_eq!(
        call.target.session_nonce,
        harness.binding().scoped_state().session_nonce(),
        "the send belongs to the generation the tab runs"
    );
}

#[gpui_kit::test]
fn a_send_without_enter_sends_the_bare_text(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB26", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_APPEND_ENTER_ID), "+ Enter turns off");
    harness.focus_send_input();
    harness.type_text("AT");
    harness.press("enter");
    assert_eq!(
        harness.last_write(),
        Some(SerialRequest::WriteText {
            data: "AT".to_string()
        })
    );
    assert!(
        harness.screen().contains("→ AT"),
        "the echo shows the text without a break"
    );
}

#[gpui_kit::test]
fn an_empty_send_without_enter_reaches_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB27", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_APPEND_ENTER_ID));
    harness.focus_send_input();
    harness.press("enter");
    assert!(
        !harness
            .requests()
            .iter()
            .any(|request| matches!(request, SerialRequest::WriteText { .. })),
        "an empty draft without Enter sends nothing"
    );
    assert!(harness.sends().is_empty());
}

#[gpui_kit::test]
fn a_send_without_echo_leaves_the_terminal_alone(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/tty-echo-off", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_ECHO_ID), "Show turns the echo off");
    harness.focus_send_input();
    harness.type_text("AT");
    harness.press("enter");
    let text = harness.screen();
    assert!(
        !text.contains("→ AT"),
        "an unchecked Show writes no echo line: {text}"
    );
    assert_eq!(
        harness.last_write(),
        Some(SerialRequest::WriteText {
            data: "AT\r".to_string()
        }),
        "the text still reaches the port"
    );
    assert_eq!(harness.sends().len(), 1, "and still enters the history");
}

#[gpui_kit::test]
fn a_hex_send_parses_the_bytes_and_appends_the_line_ending(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB10", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_MODE_HEX_ID));
    harness.focus_send_input();
    harness.type_text("41 42");
    harness.press("enter");
    assert_eq!(
        harness.last_write(),
        Some(SerialRequest::WriteBytes {
            data: vec![0x41, 0x42, 0x0d]
        }),
        "hex bytes go out as they are, then the line ending"
    );
    let text = harness.screen();
    assert!(
        text.contains("→ 41 42 0D"),
        "the echo shows the bytes in hex: {text}"
    );
    assert_eq!(harness.sends()[0].mode, SerialSendMode::Hex);
}

#[gpui_kit::test]
fn invalid_hex_reports_the_token_and_writes_nothing(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB11", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_MODE_HEX_ID));
    harness.focus_send_input();
    harness.type_text("4G");
    harness.press("enter");
    let title = harness.text(keys::serial::SEND_FAILED);
    assert!(
        harness.requested(&title, "\"4G\" is not hex bytes"),
        "the failure names the token: {:?}",
        harness.toasts()
    );
    assert!(
        !harness
            .requests()
            .iter()
            .any(|request| matches!(request, SerialRequest::WriteBytes { .. })),
        "nothing reached the port"
    );
    assert!(harness.sends().is_empty());
}

#[gpui_kit::test]
fn a_repeat_sends_on_its_interval_until_it_is_stopped(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB12", None));
    harness.send("AT");
    harness.set_interval("10");
    assert!(harness.click(SEND_REPEAT_ID), "Every starts repeating");
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating(), "the interval is running");
    let stop = harness.text(keys::serial::SEND_STOP);
    assert!(
        harness.labelled(&stop),
        "the action reads Stop while the repeat runs"
    );
    let writes = |harness: &mut super::Harness<'_>| {
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
            .count()
    };
    let first = writes(&mut harness);
    harness.advance(Duration::from_millis(10));
    assert!(writes(&mut harness) > first, "the interval sent again");

    assert!(harness.click(SEND_SUBMIT_ID), "Stop ends the repeat");
    assert!(!harness.repeating());
    let stopped = writes(&mut harness);
    harness.advance(Duration::from_millis(30));
    assert_eq!(writes(&mut harness), stopped, "nothing is sent after Stop");
}

#[gpui_kit::test]
fn the_interval_is_clamped_to_ten_milliseconds(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB28", None));
    harness.send("AT");
    harness.set_interval("1");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    let writes = |harness: &mut super::Harness<'_>| {
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
            .count()
    };
    let first = writes(&mut harness);
    harness.advance(Duration::from_millis(5));
    assert_eq!(writes(&mut harness), first, "1 ms is raised to the floor");
    harness.advance(Duration::from_millis(5));
    assert!(
        writes(&mut harness) > first,
        "the floor is ten milliseconds"
    );
}

#[gpui_kit::test]
fn an_unreadable_interval_falls_back_to_one_second(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB29", None));
    harness.send("AT");
    harness.set_interval("");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    let writes = |harness: &mut super::Harness<'_>| {
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
            .count()
    };
    let first = writes(&mut harness);
    harness.advance(Duration::from_millis(30));
    assert_eq!(writes(&mut harness), first, "an empty field is not 0 ms");
    harness.advance(Duration::from_millis(970));
    assert!(writes(&mut harness) > first, "it waited the default second");
}

#[gpui_kit::test]
fn a_repeat_stops_when_every_is_unchecked_or_a_send_fails(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB13", None));
    harness.send("AT");
    harness.set_interval("10");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating());
    assert!(harness.click(SEND_REPEAT_ID), "Every turns it off");
    assert!(!harness.repeating(), "unchecking Every stops the timer");

    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating());
    harness.backend.fail_next();
    harness.advance(Duration::from_millis(10));
    assert!(!harness.repeating(), "a failing send stops the timer");
    let title = harness.text(keys::serial::SEND_FAILED);
    assert!(
        harness.toasts().iter().any(|(toast, _)| *toast == title),
        "the failure is reported"
    );
}

#[gpui_kit::test]
fn a_failed_send_reports_the_port_error(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB30", None));
    harness.open_send_bar();
    harness.backend.fail_next();
    harness.focus_send_input();
    harness.type_text("AT");
    harness.press("enter");
    let title = harness.text(keys::serial::SEND_FAILED);
    assert!(
        harness.requested(&title, "the port refused the request"),
        "the write failure is reported: {:?}",
        harness.toasts()
    );
    assert!(harness.sends().is_empty(), "a failed send is not recorded");
    assert!(
        !harness.screen().contains("→ AT"),
        "a failed send is not echoed"
    );
}

#[gpui_kit::test]
fn closing_the_tab_stops_its_repeat(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB33", None));
    harness.send("AT");
    harness.set_interval("10");
    assert!(harness.click(SEND_REPEAT_ID));
    assert!(harness.click(SEND_SUBMIT_ID));
    assert!(harness.repeating());
    let writes = |harness: &mut super::Harness<'_>| {
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
            .count()
    };
    let before = writes(&mut harness);
    harness.advance(Duration::from_millis(10));
    assert!(writes(&mut harness) > before, "the timer was running");

    // A second tab keeps the window open while the serial tab closes, which
    // drops its bar and with it the repeat task.
    let root = harness.root.clone();
    let tab_id = harness.tab_id;
    harness.visual.update(|window, cx| {
        root.update(cx, |prototype, cx| {
            prototype.tabs.push(|id| {
                prototype
                    .factory
                    .open(id, quiet_child(), &prototype.ui.locale, cx)
            });
            prototype.select_tab(2, window, cx);
            prototype.close_tab(tab_id, window, cx);
        });
    });
    harness.pump();
    let closed = harness
        .requests()
        .iter()
        .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
        .count();
    harness.advance(Duration::from_millis(60));
    assert_eq!(
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::WriteText { .. }))
            .count(),
        closed,
        "a closed tab's repeat stops with it"
    );
}
