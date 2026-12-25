//! Serial tabs in the window: their transfers, their exit banner and the
//! press that reconnects them.
//!
//! A serial port cannot be opened in a test, so a tab is marked as one with
//! [`TabBinding::set_test_serial_connection`] and the reconnect attempts fail
//! at the missing device. Everything else is the production path: the event
//! dispatch, the transfer manager and the pane's own model.

use tterm_core::config::AppConfig;
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::AppEvent;
use tterm_core::events::serial::SerialEvent;
use tterm_core::events::zmodem::{
    TransferCompletePayload, TransferEvent, TransferProgressPayload, TransferStartPayload,
};
use tterm_core::serial::SerialOptions;
use tterm_core::serial::settings::default_serial_options;
use tterm_core::sftp::view::transfer::TransferStatus;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};

use crate::app::binding::scoped::ConnectionState;
use crate::app::test_support::quiet_child;
use crate::app::window::Prototype;
use crate::app::window::lifecycle::generation::GenerationKind;
use crate::app::window::session::reconnect::reconnect_plan;
use crate::app::window::session::reconnect_tests::{
    binding, dispatch, exit, model, scoped, screen, with_workspace,
};

fn serial_options(port: &str) -> PtyConnectionOptions {
    PtyConnectionOptions {
        connection_type: Some("serial".to_string()),
        profile_id: Some("console".to_string()),
        profile_name: Some("Console".to_string()),
        serial: Some(SerialOptions {
            port: port.to_string(),
            ..default_serial_options()
        }),
        ..PtyConnectionOptions::default()
    }
}

/// Marks the tab as a serial session without opening a device.
fn mark_serial(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    tab_id: usize,
    options: PtyConnectionOptions,
) {
    let binding = binding(visual, root, tab_id);
    visual.update(|_, _| binding.set_test_serial_connection(&options));
}

fn start(transfer_id: &str) -> TransferEvent {
    TransferEvent::Start(TransferStartPayload {
        transfer_id: transfer_id.to_string(),
        direction: "download",
        file_name: format!("{transfer_id}.bin"),
        file_size: 4096,
        local_path: format!("/local/{transfer_id}.bin"),
        size_unknown: false,
    })
}

#[gpui_kit::test]
fn a_serial_transfer_reaches_the_transfer_manager(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            let tab_id = binding(visual, &root, 1).tab_id().to_owned();
            let emit = |event: SerialEvent| {
                services
                    .shared
                    .events
                    .emit(AppEvent::Serial(event))
                    .expect("the window's event channel is open");
            };
            let transfer = |event: TransferEvent| SerialEvent::Transfer {
                tab_id: tab_id.clone(),
                event,
            };

            emit(transfer(start("serial-1")));
            visual.run_until_parked();
            assert_eq!(
                manager_status(&root, visual, "serial-1"),
                Some(TransferStatus::Transferring)
            );

            emit(transfer(TransferEvent::Progress(TransferProgressPayload {
                transfer_id: "serial-1".to_string(),
                transferred: 2048,
                speed: 1024,
            })));
            visual.run_until_parked();
            assert_eq!(
                manager_transferred(&root, visual, "serial-1"),
                Some(2048),
                "the serial progress sample reached the row"
            );

            emit(transfer(TransferEvent::Complete(TransferCompletePayload {
                transfer_id: "serial-1".to_string(),
                success: false,
                cancelled: true,
                error: None,
            })));
            visual.run_until_parked();
            assert_eq!(
                manager_status(&root, visual, "serial-1"),
                Some(TransferStatus::Cancelled)
            );
        },
    );
}

fn manager_status(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
    id: &str,
) -> Option<TransferStatus> {
    root.read_with(visual, |prototype, cx| {
        prototype
            .ui
            .transfer_manager
            .read(cx)
            .task(id)
            .map(|task| task.status)
    })
}

fn manager_transferred(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
    id: &str,
) -> Option<u64> {
    root.read_with(visual, |prototype, cx| {
        prototype
            .ui
            .transfer_manager
            .read(cx)
            .task(id)
            .map(|task| task.transferred)
    })
}

#[gpui_kit::test]
fn a_serial_exit_shows_the_port_and_waits_for_a_key(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_serial(visual, &root, 1, serial_options("/dev/ttyUSB-close"));
            assert!(dispatch(
                visual,
                &root,
                &services,
                1,
                exit(Some("device unplugged"))
            ));

            let state = scoped(visual, &root, 1);
            assert_eq!(state.connection_state(), ConnectionState::Error);
            assert!(
                state.waiting_for_reconnect(),
                "a closed serial port waits for a key"
            );
            let text = screen(&model(visual, &root, 1));
            assert!(
                text.contains("/dev/ttyUSB-close: connection disconnected"),
                "the pane said the port disconnected: {text}"
            );
            assert!(
                text.contains("Press any key to retry"),
                "the pane said how to try again: {text}"
            );
            assert!(
                !text.contains("[Process exited]"),
                "a serial close is a disconnect, not a program exit: {text}"
            );
        },
    );
}

#[gpui_kit::test]
fn a_key_press_reconnects_a_serial_tab_with_its_current_hex_view(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, services| {
            mark_serial(visual, &root, 1, serial_options("tterm-no-such-port"));
            let binding = binding(visual, &root, 1);
            binding.set_serial_hex_view(true);

            let (connection, kind) = reconnect_plan(&binding).expect("a serial tab reconnects");
            assert_eq!(kind, GenerationKind::Serial);
            assert!(
                connection
                    .serial
                    .as_ref()
                    .is_some_and(|serial| serial.hex_view),
                "a reconnect reopens with the current HEX choice"
            );

            dispatch(visual, &root, &services, 1, exit(Some("device unplugged")));
            let before = scoped(visual, &root, 1).session_nonce();
            let model = model(visual, &root, 1);
            visual.update(|window, cx| window.render_frame(cx));
            visual.simulate_keystrokes("a");

            let after = scoped(visual, &root, 1);
            assert_ne!(
                after.session_nonce(),
                before,
                "the press opened a fresh generation"
            );
            assert_eq!(after.connection_state(), ConnectionState::Error);
            assert!(
                after.waiting_for_reconnect(),
                "a failed reconnect keeps waiting for the next key"
            );
            let text = screen(&model);
            assert!(
                text.contains("[Reconnect failed: "),
                "the failed reconnect says it failed before its reason: {text}"
            );
            assert!(
                text.contains("Press any key to retry"),
                "the failed reconnect says how to try again: {text}"
            );
            let connection = binding
                .serial_connection()
                .expect("the serial connection stays with the tab");
            assert!(
                connection
                    .serial
                    .as_ref()
                    .is_some_and(|serial| serial.hex_view),
                "the failed reconnect kept the current HEX choice"
            );
        },
    );
}
