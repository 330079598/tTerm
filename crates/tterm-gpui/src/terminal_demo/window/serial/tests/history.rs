//! The send history: its menu, the recall, the delete and the clear.

use gpui_kit::TestAppContext;
use tterm_core::i18n::keys;
use tterm_core::serial::history::SerialSendMode;

use super::super::actions::SerialRequest;
use super::super::{
    SEND_HISTORY_CANCEL_ID, SEND_HISTORY_CLEAR_ID, SEND_HISTORY_CONFIRM_ID, SEND_HISTORY_DELETE_ID,
    SEND_HISTORY_EMPTY_ID, SEND_HISTORY_MENU_ID, SEND_HISTORY_ROW_ID, SEND_HISTORY_TOGGLE_ID,
};
use super::{harness, selector, serial_options};

#[gpui_kit::test]
fn the_history_menu_lists_sends_and_puts_one_back(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB14", None));
    harness.send("first");
    harness.send("second");
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    assert!(harness.drawn(SEND_HISTORY_MENU_ID));
    let row_zero = selector(format!("{SEND_HISTORY_ROW_ID}-0"));
    let row_one = selector(format!("{SEND_HISTORY_ROW_ID}-1"));
    assert!(harness.drawn(row_zero), "the newest send is the first row");
    assert!(harness.drawn(row_one));
    assert!(harness.labelled("second"));
    assert!(harness.labelled("first"));

    assert!(harness.click(row_one));
    assert!(!harness.drawn(SEND_HISTORY_MENU_ID), "the menu closes");
    assert_eq!(harness.input_text(), "first", "the older send is back");
    assert_eq!(harness.mode(), SerialSendMode::Text);
}

#[gpui_kit::test]
fn a_hex_send_comes_back_as_hex(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB31", None));
    harness.open_send_bar();
    assert!(harness.click(super::super::SEND_MODE_HEX_ID));
    harness.focus_send_input();
    harness.type_text("AA 55");
    harness.press("enter");
    assert!(harness.click(super::super::SEND_MODE_TEXT_ID));
    assert_eq!(harness.mode(), SerialSendMode::Text);
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    assert!(harness.click(selector(format!("{SEND_HISTORY_ROW_ID}-0"))));
    assert_eq!(harness.mode(), SerialSendMode::Hex, "the mode comes back");
    assert_eq!(harness.input_text(), "AA 55");
}

#[gpui_kit::test]
fn an_empty_history_says_so(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB15", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    assert!(harness.drawn(SEND_HISTORY_EMPTY_ID));
    assert!(harness.drawn(SEND_HISTORY_MENU_ID));
    assert!(!harness.drawn(SEND_HISTORY_CLEAR_ID));
}

#[gpui_kit::test]
fn the_arrows_walk_the_history_and_return_to_the_draft(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB16", None));
    harness.send("first");
    harness.send("second");
    harness.focus_send_input();
    harness.press("up");
    assert_eq!(harness.input_text(), "second", "ArrowUp starts at newest");
    harness.press("up");
    assert_eq!(harness.input_text(), "first");
    harness.press("up");
    assert_eq!(harness.input_text(), "first", "the oldest is the last");
    harness.press("down");
    assert_eq!(harness.input_text(), "second");
    harness.press("down");
    assert_eq!(harness.input_text(), "", "past the newest is empty text");
    harness.type_text("typed");
    harness.press("up");
    assert_eq!(
        harness.input_text(),
        "second",
        "typing leaves the recall at the newest send"
    );
}

#[gpui_kit::test]
fn deleting_a_send_removes_it_from_the_connection(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB17", None));
    harness.send("keep");
    harness.send("forget");
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    assert!(harness.click(selector(format!("{SEND_HISTORY_DELETE_ID}-0"))));
    assert!(
        harness.requests().iter().any(|request| matches!(
            request,
            SerialRequest::DeleteSend { connection_key, .. } if connection_key == "profile:console"
        )),
        "the delete reaches the backend"
    );
    assert!(harness.sends().iter().all(|send| send.text != "forget"));
    assert!(harness.drawn(SEND_HISTORY_MENU_ID), "the menu stays open");
}

#[gpui_kit::test]
fn clearing_the_history_asks_once_before_it_forgets(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB18", None));
    harness.send("keep");
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    assert!(harness.click(SEND_HISTORY_CLEAR_ID));
    assert!(harness.drawn(SEND_HISTORY_CONFIRM_ID), "the menu asks");
    let question = harness.text(keys::serial::SEND_HISTORY_CLEAR_CONFIRM);
    assert!(
        harness.labelled(&question),
        "the confirmation explains what is lost"
    );
    assert_eq!(
        harness
            .requests()
            .iter()
            .filter(|request| matches!(request, SerialRequest::ClearSends { .. }))
            .count(),
        0,
        "asking sends nothing yet"
    );

    assert!(harness.click(SEND_HISTORY_CANCEL_ID));
    assert!(!harness.drawn(SEND_HISTORY_CONFIRM_ID), "cancel withdraws");
    assert_eq!(harness.sends().len(), 1, "and keeps the history");

    assert!(harness.click(SEND_HISTORY_CLEAR_ID));
    assert!(harness.click(SEND_HISTORY_CONFIRM_ID));
    assert!(
        harness.requests().iter().any(|request| matches!(
            request,
            SerialRequest::ClearSends { connection_key } if connection_key == "profile:console"
        )),
        "confirming reaches the backend"
    );
    assert!(harness.sends().is_empty(), "the history is gone");
    assert!(!harness.drawn(SEND_HISTORY_MENU_ID));
}

#[gpui_kit::test]
fn a_failed_history_change_is_reported(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB19", None));
    harness.send("send");
    assert!(harness.click(SEND_HISTORY_TOGGLE_ID));
    harness.backend.fail_next();
    assert!(harness.click(selector(format!("{SEND_HISTORY_DELETE_ID}-0"))));
    let title = harness.text(keys::serial::SEND_HISTORY_FAILED);
    assert!(
        harness.toasts().iter().any(|(toast, _)| *toast == title),
        "a failed delete is reported"
    );
}
