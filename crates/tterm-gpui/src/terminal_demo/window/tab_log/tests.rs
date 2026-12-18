//! The recorded tab set, the menu row that changes it and the card it acts
//! on.

use gpui_kit::TestAppContext;
use tterm_core::config::AppConfig;
use tterm_core::events::session_log::TerminalLogStatus;
use tterm_core::i18n::language::Language;

use super::{TabLogRecording, log_target, menu_rows};
use crate::locale::Locale;
use crate::terminal_demo::window::reconnect_tests::with_workspace;
use crate::terminal_demo::window::split_session_tests::quiet_child;
use crate::terminal_demo::window::tab_context_menu::TabMenuTarget;

/// A status naming `ids` as the sessions being logged.
fn status(ids: &[&str]) -> TerminalLogStatus {
    TerminalLogStatus {
        enabled: false,
        directory: String::new(),
        active_sessions: ids.len(),
        recording_tab_ids: ids.iter().map(|id| (*id).to_string()).collect(),
        total_size_bytes: 0,
        last_error: None,
    }
}

#[test]
fn the_recorded_set_follows_the_backend_status() {
    let mut recording = TabLogRecording::default();
    assert!(!recording.is_recording("gpui-1"));

    assert!(recording.apply(&status(&["gpui-1"])));
    assert!(recording.is_recording("gpui-1"));
    assert!(
        !recording.apply(&status(&["gpui-1"])),
        "a status that changes nothing does not repaint the window"
    );

    assert!(recording.apply(&status(&["gpui-2"])));
    assert!(
        !recording.is_recording("gpui-1"),
        "a session that stopped logging loses its mark"
    );
    assert!(recording.is_recording("gpui-2"));
}

#[test]
fn a_split_card_is_marked_when_any_of_its_panes_is_logged() {
    let mut recording = TabLogRecording::default();
    recording.apply(&status(&["gpui-2"]));
    let panes = ["gpui-1".to_string(), "gpui-2".to_string()];

    assert!(recording.any_recording(&panes));
    assert!(!recording.any_recording(&["gpui-1".to_string()]));
    assert!(!recording.any_recording(&[]));
}

#[test]
fn the_menu_row_switches_between_starting_and_stopping() {
    let english = Locale::new(Language::En);
    let start = menu_rows(&english, false);
    assert_eq!(start.len(), 2);
    assert_eq!(start[0].label.as_ref(), "Start Logging");
    assert_eq!(start[0].action.as_ref(), "log-start");
    assert_eq!(start[0].icon, None);
    assert!(!start[0].disabled);
    assert_eq!(start[1].label.as_ref(), "View Logs");
    assert_eq!(start[1].action.as_ref(), "log-view");

    let stop = menu_rows(&english, true);
    assert_eq!(stop[0].label.as_ref(), "Stop Logging");
    assert_eq!(stop[0].action.as_ref(), "log-stop");
    assert_eq!(stop[1].action.as_ref(), "log-view");

    let chinese = Locale::new(Language::Zh);
    assert_eq!(menu_rows(&chinese, false)[0].label.as_ref(), "开始记录日志");
    assert_eq!(menu_rows(&chinese, true)[0].label.as_ref(), "停止记录日志");
    assert_eq!(menu_rows(&chinese, false)[1].label.as_ref(), "查看日志");
}

#[gpui_kit::test]
fn the_row_acts_on_the_card_it_was_opened_on(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        quiet_child(),
        AppConfig::default(),
        |root, visual, _services| {
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    workspace.tabs.push(|id| {
                        workspace
                            .factory
                            .open(id, quiet_child(), &workspace.ui.locale, cx)
                    });
                    // The first card stays in front while the menu names the
                    // second, so the two ids cannot be confused.
                    workspace.select_tab(1, window, cx);
                });
            });
            let (active, target) = visual.update(|_, cx| {
                let workspace = root.read(cx);
                (
                    workspace.tabs.active_id(),
                    log_target(workspace, TabMenuTarget::Session(2)),
                )
            });
            assert_eq!(active, 1);
            assert_eq!(target.as_deref(), Some("gpui-2"));
        },
    );
}
