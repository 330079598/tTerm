//! ZMODEM over a live workspace window.
//!
//! The backend is the only source of these events, so every case emits one
//! through the runtime's sink, as a `sz`/`rz` in the shell would, and then
//! drives the production picker, menu and transfer panel. The picker answer
//! comes from the test platform, so no test opens an OS dialog, and the start
//! call is the window's recording seam, so no test arms a real protocol peer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Entity, Modifiers, MouseButton, PathPromptOptions, TestAppContext, VisualTestContext,
};
use tterm_core::config::AppConfig;
use tterm_core::core::state::ZmodemTabHandle;
use tterm_core::events::AppEvent;
use tterm_core::events::zmodem::{
    TransferCompletePayload, TransferEvent, TransferProgressPayload, TransferStartPayload,
    ZmodemEvent,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::sftp::view::transfer::TransferStatus;

use super::ZmodemManualDirection;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::split_session_tests::make_workspace_with;
use crate::transfer_manager::item::{TRANSFER_ITEM_CANCEL_PREFIX, TRANSFER_ITEM_PREFIX};
use crate::transfer_manager::trigger::TRANSFER_TRIGGER_ID;

fn test_shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

/// A configuration whose keymap binds both ZMODEM actions, which ship
/// unbound, and whose right click opens the pane menu on every platform.
fn config() -> AppConfig {
    let mut config = AppConfig {
        right_click_paste: false,
        ..AppConfig::default()
    };
    config.keymap.bindings.insert(
        "zmodem.sendFiles".to_owned(),
        Some(vec!["ctrl+shift+u".to_owned()]),
    );
    config.keymap.bindings.insert(
        "zmodem.receiveFiles".to_owned(),
        Some(vec!["ctrl+shift+z".to_owned()]),
    );
    config
}

/// The GPUI keystroke the test configuration binds to the send action.
const SEND_KEY: &str = "ctrl-shift-u";
/// The GPUI keystroke the test configuration binds to the receive action.
const RECEIVE_KEY: &str = "ctrl-shift-z";

struct Harness<'a> {
    runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

fn harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    // A real shell writes from its own threads, so its first prompt is not
    // deterministic.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, test_shell(), config, cx));
    Harness {
        runtime,
        root,
        visual,
    }
}

impl Harness<'_> {
    fn pump(&mut self) {
        self.visual.run_until_parked();
        self.visual.update(|window, cx| window.render_frame(cx));
    }

    fn wait_until(&mut self, what: &str, mut condition: impl FnMut(&mut Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if condition(self) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Gives the keyboard back to the active pane, as a click would.
    fn focus_pane(&mut self) {
        let root = self.root.clone();
        self.visual.update(|window, cx| {
            root.update(cx, |prototype, cx| {
                prototype.focus_active_view(window, cx);
            });
        });
        self.pump();
    }

    /// Drops the active tab's binding, leaving the pane without a session.
    fn drop_binding(&mut self) {
        let tab = self.tab();
        let root = self.root.clone();
        self.visual.update(|_, cx| {
            root.update(cx, |prototype, cx| {
                if let Some(tab) = prototype.tabs.get_mut(tab) {
                    tab.binding = None;
                }
                cx.notify();
            });
        });
    }

    fn tab(&mut self) -> usize {
        self.root
            .read_with(self.visual, |prototype, _| prototype.tabs.active_id())
    }

    fn tab_id(&mut self) -> String {
        self.root.read_with(self.visual, |prototype, _| {
            prototype
                .tabs
                .active()
                .binding
                .as_ref()
                .expect("the test tab has a live session")
                .tab_id()
                .to_owned()
        })
    }

    fn session_nonce(&mut self) -> u32 {
        self.root.read_with(self.visual, |prototype, _| {
            prototype
                .tabs
                .active()
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .expect("the test tab has a live session")
                .session_nonce()
        })
    }

    fn emit(&mut self, event: ZmodemEvent) {
        self.runtime
            .services
            .shared
            .events
            .emit(AppEvent::Zmodem(event))
            .expect("the window's event channel is open");
        self.pump();
    }

    fn toast_titles(&mut self) -> Vec<String> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .map(|title| (*title).to_owned())
                .collect()
        })
    }

    fn toast_description(&mut self, title: &str) -> Option<String> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .find(|entry| entry.item.title == title)
                .and_then(|entry| entry.item.description.clone())
        })
    }

    fn text(&mut self, key: TranslationKey) -> String {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .locale
                .read(cx)
                .text(key)
                .expect("the catalogue has the key")
        })
    }

    fn starts(&mut self) -> Vec<super::StartSendCall> {
        self.root
            .read_with(self.visual, |prototype, _| prototype.zmodem.starts())
    }

    fn manual_detect_armed(&mut self, tab_id: &str) -> bool {
        self.runtime
            .services
            .session
            .zmodem_manual_detect
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(tab_id)
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    }

    fn manager_status(&mut self, id: &str) -> Option<TransferStatus> {
        self.root.read_with(self.visual, |prototype, cx| {
            prototype
                .ui
                .transfer_manager
                .read(cx)
                .task(id)
                .map(|task| task.status)
        })
    }

    fn click(&mut self, id: &str) -> bool {
        let selector: &'static str = Box::leak(id.to_string().into_boxed_str());
        let Some(bounds) = self.visual.debug_bounds(selector) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Modifiers::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Modifiers::default());
        self.pump();
        true
    }
}

fn start(transfer_id: &str, direction: &'static str, file_size: u64) -> TransferEvent {
    TransferEvent::Start(TransferStartPayload {
        transfer_id: transfer_id.to_owned(),
        direction,
        file_name: format!("{transfer_id}.bin"),
        file_size,
        local_path: format!("/local/{transfer_id}.bin"),
        size_unknown: false,
    })
}

#[gpui_kit::test]
fn a_send_request_prompts_for_files_and_starts_the_picked_ones(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    let tab_id = harness.tab_id();
    let session_nonce = harness.session_nonce();
    harness.emit(ZmodemEvent::SendRequested {
        tab_id: tab_id.clone(),
    });
    assert!(
        harness.visual.did_prompt_for_paths(),
        "the request opens the native picker"
    );
    let prompt = harness.text(keys::zmodem::SEND_FILES_DIALOG_TITLE);
    harness
        .visual
        .simulate_path_prompt_response(move |options: &PathPromptOptions| {
            assert!(options.files, "a ZMODEM send picks files");
            assert!(!options.directories, "a folder is not a file to send");
            assert!(options.multiple, "one send may carry several files");
            assert_eq!(
                options.prompt.as_ref().map(ToString::to_string),
                Some(prompt.clone()),
                "the dialog is titled like the WebView's"
            );
            Some(vec![
                std::path::PathBuf::from("/local/one.bin"),
                std::path::PathBuf::from("/local/two.bin"),
            ])
        });
    harness.wait_until("the picked send to start", |harness| {
        !harness.starts().is_empty()
    });
    let starts = harness.starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].tab_id, tab_id);
    assert_eq!(starts[0].session_nonce, session_nonce);
    assert_eq!(starts[0].paths, ["/local/one.bin", "/local/two.bin"]);
}

#[gpui_kit::test]
fn a_cancelled_picker_still_starts_the_send_with_no_files(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    let tab_id = harness.tab_id();
    harness.emit(ZmodemEvent::SendRequested {
        tab_id: tab_id.clone(),
    });
    assert!(harness.visual.did_prompt_for_paths());
    harness
        .visual
        .simulate_path_prompt_response(|_: &PathPromptOptions| None);
    harness.wait_until("the cancelled send to answer", |harness| {
        !harness.starts().is_empty()
    });
    let starts = harness.starts();
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].tab_id, tab_id);
    assert!(
        starts[0].paths.is_empty(),
        "an empty list is what sends ZFIN and restores the terminal"
    );
}

#[gpui_kit::test]
fn the_zmodem_chords_arm_manual_detection_and_announce_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    harness.pump();
    harness.focus_pane();
    let tab_id = harness.tab_id();
    let armed = harness.text(keys::zmodem::MANUAL_SEND_ARMED_TITLE);
    let description = harness.text(keys::zmodem::MANUAL_SEND_ARMED_DESC);

    harness.visual.simulate_keystrokes(SEND_KEY);
    harness.wait_until("the send action to arm the tab", |harness| {
        harness.manual_detect_armed(&tab_id)
    });
    assert!(
        harness.toast_titles().contains(&armed),
        "the armed send is announced"
    );
    assert_eq!(
        harness.toast_description(&armed).as_deref(),
        Some(description.as_str())
    );

    let receive_armed = harness.text(keys::zmodem::MANUAL_RECEIVE_ARMED_TITLE);
    harness.visual.simulate_keystrokes(RECEIVE_KEY);
    harness.wait_until("the receive action to announce itself", |harness| {
        harness.toast_titles().contains(&receive_armed)
    });
    assert!(
        harness.starts().is_empty(),
        "neither chord opens the send picker"
    );
}

#[gpui_kit::test]
fn the_pane_menu_arms_manual_detection_and_reports_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    harness.pump();
    let tab = harness.tab();
    let tab_id = harness.tab_id();
    let pane_selector: &'static str =
        Box::leak(format!("workspace-pane-surface-{tab}").into_boxed_str());
    let surface = harness
        .visual
        .debug_bounds(pane_selector)
        .expect("the pane is laid out");
    let position = surface.center();
    harness
        .visual
        .simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    harness.pump();
    // The menu starts on Paste, its first enabled row. Send Files is three
    // enabled rows below it: Find, the compose bar and the ZMODEM pair.
    harness.visual.simulate_keystrokes("down down down enter");
    harness.wait_until("the menu row to arm the tab", |harness| {
        harness.manual_detect_armed(&tab_id)
    });
    let title = harness.text(keys::zmodem::MANUAL_SEND_ARMED_TITLE);
    assert!(harness.toast_titles().contains(&title));
}

#[gpui_kit::test]
fn zmodem_transfers_reach_the_manager_and_cancel_the_session(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    let tab_id = harness.tab_id();
    let session_nonce = harness.session_nonce();
    harness.emit(ZmodemEvent::Transfer {
        tab_id: tab_id.clone(),
        event: start("z1", "upload", 1000),
    });
    assert!(harness.click(TRANSFER_TRIGGER_ID), "the trigger is shown");
    let item_selector: &'static str =
        Box::leak(format!("{TRANSFER_ITEM_PREFIX}z1").into_boxed_str());
    assert!(harness.visual.debug_bounds(item_selector).is_some());
    harness.emit(ZmodemEvent::Transfer {
        tab_id: tab_id.clone(),
        event: TransferEvent::Progress(TransferProgressPayload {
            transfer_id: "z1".to_owned(),
            transferred: 500,
            speed: 2048,
        }),
    });
    harness.emit(ZmodemEvent::Transfer {
        tab_id: tab_id.clone(),
        event: TransferEvent::Complete(TransferCompletePayload {
            transfer_id: "z1".to_owned(),
            success: true,
            cancelled: false,
            error: None,
        }),
    });
    assert_eq!(
        harness.manager_status("z1"),
        Some(TransferStatus::Completed)
    );

    // A running row cancels the tab's ZMODEM session, not an SFTP transfer.
    let cancel_requested = Arc::new(AtomicBool::new(false));
    harness
        .runtime
        .services
        .session
        .zmodem
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(
            tab_id.clone(),
            ZmodemTabHandle {
                session_nonce,
                transfer_id: "z2".to_owned(),
                cancel_requested: Arc::clone(&cancel_requested),
            },
        );
    harness.emit(ZmodemEvent::Transfer {
        tab_id: tab_id.clone(),
        event: start("z2", "download", 10),
    });
    let cancel = format!("{TRANSFER_ITEM_CANCEL_PREFIX}z2");
    assert!(harness.click(&cancel), "the row offers its cancel button");
    harness.wait_until("the session's cancel flag", |_| {
        cancel_requested.load(Ordering::Relaxed)
    });
    assert_eq!(
        harness.manager_status("z2"),
        Some(TransferStatus::Cancelled)
    );
}

#[gpui_kit::test]
fn arming_on_a_tab_without_a_session_reports_the_failure(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    // The tab's binding is dropped, as a failed generation leaves it.
    harness.drop_binding();
    let tab = harness.tab();
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype.arm_zmodem_manual_detect(tab, ZmodemManualDirection::Send, cx);
        });
    });
    harness.pump();
    let title = harness.text(keys::zmodem::MANUAL_ARM_FAILED_TITLE);
    assert!(
        harness.toast_titles().contains(&title),
        "an arming without a session says so"
    );
    let description = harness.text(keys::zmodem::MANUAL_ARM_NO_SESSION_DESC);
    assert_eq!(
        harness.toast_description(&title).as_deref(),
        Some(description.as_str()),
        "the failure says the tab has no session to arm"
    );
}

#[gpui_kit::test]
fn the_zmodem_chord_without_a_session_also_reports_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx, config());
    harness.pump();
    harness.drop_binding();
    harness.focus_pane();
    harness.visual.simulate_keystrokes(RECEIVE_KEY);
    harness.pump();
    let title = harness.text(keys::zmodem::MANUAL_ARM_FAILED_TITLE);
    assert!(harness.toast_titles().contains(&title));
}
