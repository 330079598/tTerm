//! The XMODEM and YMODEM controls: their protocol, their pickers and their
//! failures.

use gpui_kit::{PathPromptOptions, TestAppContext};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::serial::xmodem::XmodemProtocol;

use super::super::actions::SerialRequest;
use super::super::{SEND_FILE_ID, SEND_PROTOCOL_ID, SEND_RECEIVE_ID};
use super::{harness, selector, serial_options};

fn protocol_slug(protocol: XmodemProtocol) -> &'static str {
    match protocol {
        XmodemProtocol::Xmodem => "xmodem",
        XmodemProtocol::Xmodem1k => "xmodem1k",
        XmodemProtocol::Ymodem => "ymodem",
    }
}

#[gpui_kit::test]
fn the_protocol_starts_at_ymodem_and_switches(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB20", None));
    harness.open_send_bar();
    for protocol in [
        XmodemProtocol::Xmodem,
        XmodemProtocol::Xmodem1k,
        XmodemProtocol::Ymodem,
    ] {
        assert!(
            harness.drawn(selector(format!(
                "{SEND_PROTOCOL_ID}-{}",
                protocol_slug(protocol)
            ))),
            "{protocol:?} is offered"
        );
    }
    assert!(harness.click(selector(format!(
        "{SEND_PROTOCOL_ID}-{}",
        protocol_slug(XmodemProtocol::Xmodem)
    ))));
    assert_eq!(
        harness.state_value(|bar| bar.state.protocol),
        XmodemProtocol::Xmodem
    );
}

#[gpui_kit::test]
fn a_ymodem_send_asks_for_many_files_and_starts_the_upload(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB21", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_FILE_ID));
    assert!(
        harness.visual.did_prompt_for_paths(),
        "Send file opens the picker"
    );
    let title = harness.root.read_with(harness.visual, |prototype, cx| {
        prototype
            .ui
            .locale
            .read(cx)
            .translate(
                TranslationRequest::new(keys::serial::SEND_FILE_DIALOG_TITLE)
                    .arguments(&[("protocol", ArgumentValue::Text("YMODEM"))]),
            )
            .unwrap_or_default()
    });
    harness
        .visual
        .simulate_path_prompt_response(move |options: &PathPromptOptions| {
            assert!(options.files, "a send picks files");
            assert!(!options.directories);
            assert!(options.multiple, "YMODEM sends several files");
            assert_eq!(
                options.prompt.as_ref().map(ToString::to_string),
                Some(title.clone())
            );
            Some(vec![
                std::path::PathBuf::from("/local/one.bin"),
                std::path::PathBuf::from("/local/two.bin"),
            ])
        });
    harness.pump();
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::SendFiles {
            protocol: XmodemProtocol::Ymodem,
            paths: vec!["/local/one.bin".to_string(), "/local/two.bin".to_string()],
        })
    );
}

#[gpui_kit::test]
fn an_xmodem_send_asks_for_one_file(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB22", None));
    harness.open_send_bar();
    assert!(harness.click(selector(format!(
        "{SEND_PROTOCOL_ID}-{}",
        protocol_slug(XmodemProtocol::Xmodem1k)
    ))));
    assert!(harness.click(SEND_FILE_ID));
    harness
        .visual
        .simulate_path_prompt_response(|options: &PathPromptOptions| {
            assert!(!options.multiple, "XMODEM sends one file");
            Some(vec![std::path::PathBuf::from("/local/firmware.bin")])
        });
    harness.pump();
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::SendFiles {
            protocol: XmodemProtocol::Xmodem1k,
            paths: vec!["/local/firmware.bin".to_string()],
        })
    );
}

#[gpui_kit::test]
fn a_ymodem_receive_asks_for_a_folder(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB23", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_RECEIVE_ID));
    harness
        .visual
        .simulate_path_prompt_response(|options: &PathPromptOptions| {
            assert!(!options.files, "a YMODEM receive names its own files");
            assert!(options.directories);
            assert!(!options.multiple);
            Some(vec![std::path::PathBuf::from("/local/inbox")])
        });
    harness.pump();
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::ReceiveFiles {
            protocol: XmodemProtocol::Ymodem,
            destination: "/local/inbox".to_string(),
        })
    );
}

#[gpui_kit::test]
fn an_xmodem_receive_asks_where_to_save_the_file(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB24", None));
    harness.open_send_bar();
    assert!(harness.click(selector(format!(
        "{SEND_PROTOCOL_ID}-{}",
        protocol_slug(XmodemProtocol::Xmodem)
    ))));
    assert!(harness.click(SEND_RECEIVE_ID));
    assert!(
        harness.visual.did_prompt_for_new_path(),
        "one file asks where to save it"
    );
    harness.visual.simulate_new_path_selection(|_directory| {
        Some(std::path::PathBuf::from("/local/received.bin"))
    });
    harness.pump();
    assert_eq!(
        harness.requests().last(),
        Some(&SerialRequest::ReceiveFiles {
            protocol: XmodemProtocol::Xmodem,
            destination: "/local/received.bin".to_string(),
        })
    );
}

#[gpui_kit::test]
fn a_cancelled_picker_starts_no_transfer(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB32", None));
    harness.open_send_bar();
    assert!(harness.click(SEND_FILE_ID));
    harness
        .visual
        .simulate_path_prompt_response(|_: &PathPromptOptions| None);
    harness.pump();
    assert!(
        !harness
            .requests()
            .iter()
            .any(|request| matches!(request, SerialRequest::SendFiles { .. })),
        "a cancelled picker starts nothing"
    );
}

#[gpui_kit::test]
fn a_failed_transfer_reports_the_action_it_came_from(cx: &mut TestAppContext) {
    let mut harness = harness(cx, serial_options("/dev/ttyUSB25", None));
    harness.open_send_bar();
    harness.backend.fail_next();
    assert!(harness.click(SEND_FILE_ID));
    harness
        .visual
        .simulate_path_prompt_response(|_: &PathPromptOptions| {
            Some(vec![std::path::PathBuf::from("/local/firmware.bin")])
        });
    harness.pump();
    let send_title = harness.text(keys::serial::SEND_FILE_FAILED);
    assert!(
        harness
            .toasts()
            .iter()
            .any(|(toast, _)| *toast == send_title),
        "the upload failure is reported"
    );

    harness.backend.fail_next();
    assert!(harness.click(SEND_RECEIVE_ID));
    harness
        .visual
        .simulate_path_prompt_response(|_: &PathPromptOptions| {
            Some(vec![std::path::PathBuf::from("/local/inbox")])
        });
    harness.pump();
    let receive_title = harness.text(keys::serial::SEND_RECEIVE_FAILED);
    assert!(
        harness
            .toasts()
            .iter()
            .any(|(toast, _)| *toast == receive_title),
        "the download failure is reported"
    );
}
