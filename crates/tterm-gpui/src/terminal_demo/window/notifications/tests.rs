//! The announcement rules, the bell, the rate limits and the unseen count.
//!
//! Most cases drive the controller through [`RecordingHooks`], so a decision,
//! a toast, a system notification or a badge update is asserted without a
//! window. The last two run over a real local shell in a real window, because
//! they are about the toast stack and the tab the action jumps to.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::agent_status::{AGENT_WAIT_ANNOUNCE_DELAY_MS, AgentAnnouncementState};
use tterm_core::config::AppConfig;
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::events::AppEvent;
use tterm_core::workspace::tab_attention::{AgentActivity, TabAttentionLevel, TabAttentionStore};
use tterm_terminal::session_reports::SessionReport;
use tterm_ui::components::toast::ToastVariant;

use super::test_support::RecordingHooks;
use super::text::{NotificationText, describe};
use super::{
    BELL_FLASH_MS, BELL_MIN_INTERVAL_MS, BELL_SOUND_DEBOUNCE_MS, BellStyle, MIN_INTERVAL_MS,
    NotificationBody, NotificationController, NotificationPreferences, NotificationSoundPlan,
    hint::{AGENT_HINT_TTL_MS, TabInput},
};
use crate::config_state::ConfigState;
use crate::config_state::notifications::NotificationSettingsWriter;
use crate::locale::Locale;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::split_session_tests::{
    make_workspace_with, make_workspace_with_config_state,
};

type Store = Rc<RefCell<TabAttentionStore>>;

fn controller() -> (NotificationController, Store, RecordingHooks) {
    let store: Store = Rc::new(RefCell::new(TabAttentionStore::new()));
    let controller = NotificationController::new(Rc::clone(&store));
    (controller, store, RecordingHooks::default())
}

fn osc9(body: &str) -> SessionReport {
    SessionReport::OscNotification {
        code: 9,
        data: body.to_string(),
    }
}

fn visible(tab_ids: &[&str]) -> Vec<String> {
    tab_ids.iter().map(|tab| (*tab).to_string()).collect()
}

/// The agent a tab's hint shows, read the way the tab strip reads it.
fn hinted_agent(store: &Store, tab_id: &str) -> Option<String> {
    store
        .borrow()
        .tab_running_agent(&visible(&[tab_id]))
        .map(str::to_owned)
}

/// Whether the store still holds a hint, dropping it while it asks.
///
/// A tracker that confirmed the agent hides the hint in
/// [`TabAttentionStore::tab_running_agent`], so the hint itself needs a probe.
/// Only a test that is done with the hint calls this.
fn take_hint(store: &Store, tab_id: &str) -> bool {
    store.borrow_mut().clear_tab_running_agent_hint(tab_id)
}

/// One input event for a tab that is neither in sight nor focused.
fn typed<'a>(tab_id: &'a str, bytes: &'a [u8], in_program: bool, now_ms: u64) -> TabInput<'a> {
    TabInput {
        tab_id,
        bytes,
        in_program,
        now_ms,
        tab_visible: false,
        tab_focused: false,
    }
}

#[test]
fn an_osc_notification_on_a_background_tab_raises_a_show_tab_toast() {
    let (mut controller, store, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);

    controller.session_report(
        "gpui-2",
        osc9("Build done"),
        1_000,
        false,
        false,
        &mut hooks,
    );

    let recorded = hooks.recorded();
    assert_eq!(recorded.toasts.len(), 1, "one in-app toast");
    let (announcement, variant) = &recorded.toasts[0];
    assert_eq!(announcement.tab_id, "gpui-2");
    assert_eq!(
        announcement.body,
        NotificationBody::Request {
            title: None,
            body: "Build done".to_string(),
        }
    );
    assert_eq!(*variant, ToastVariant::Default);
    assert!(recorded.system.is_empty(), "the window is in front");
    assert_eq!(recorded.badges, [1], "the unseen count reached the icon");
    drop(recorded);

    assert_eq!(
        store.borrow().get_tab_attention("gpui-2"),
        Some(TabAttentionLevel::Notification)
    );
    assert_eq!(store.borrow().unseen_notification_total(), 1);
}

#[test]
fn osc_777_and_99_requests_take_the_same_route() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);

    controller.session_report(
        "gpui-1",
        SessionReport::OscNotification {
            code: 777,
            data: "notify;Build;Finished".to_string(),
        },
        1_000,
        false,
        false,
        &mut hooks,
    );
    controller.session_report(
        "gpui-2",
        SessionReport::OscNotification {
            code: 99,
            data: "p=body;Hello from kitty".to_string(),
        },
        1_000,
        false,
        false,
        &mut hooks,
    );

    let recorded = hooks.recorded();
    assert_eq!(recorded.toasts.len(), 2);
    assert_eq!(
        recorded.toasts[0].0.body,
        NotificationBody::Request {
            title: Some("Build".to_string()),
            body: "Finished".to_string(),
        }
    );
    assert_eq!(
        recorded.toasts[1].0.body,
        NotificationBody::Request {
            title: None,
            body: "Hello from kitty".to_string(),
        }
    );
}

#[test]
fn a_long_command_notifies_and_a_short_one_stays_quiet() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(false, &[], &mut hooks);

    // The default threshold is ten seconds.
    controller.session_report(
        "gpui-1",
        SessionReport::CommandStarted,
        0,
        false,
        false,
        &mut hooks,
    );
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(0) },
        5_000,
        false,
        false,
        &mut hooks,
    );
    assert!(hooks.recorded().system.is_empty(), "too short to announce");

    controller.session_report(
        "gpui-1",
        SessionReport::CommandStarted,
        10_000,
        false,
        false,
        &mut hooks,
    );
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(0) },
        25_000,
        false,
        false,
        &mut hooks,
    );
    let recorded = hooks.recorded();
    assert_eq!(recorded.system.len(), 1);
    assert_eq!(
        recorded.system[0].body,
        NotificationBody::Command {
            command: None,
            exit_code: Some(0),
            duration_ms: 15_000.0,
        }
    );
}

#[test]
fn a_command_that_ran_in_the_tab_in_front_is_not_announced() {
    let (mut controller, store, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::CommandStarted,
        0,
        true,
        true,
        &mut hooks,
    );
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(0) },
        30_000,
        true,
        true,
        &mut hooks,
    );
    assert!(hooks.recorded().toasts.is_empty());
    assert!(hooks.recorded().system.is_empty());
    assert_eq!(store.borrow().get_tab_attention("gpui-1"), None);
}

#[test]
fn a_typed_command_names_the_finished_one() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(false, &[], &mut hooks);
    controller.input(typed("gpui-1", b"sleep 12\r", false, 0), &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(1) },
        12_000,
        false,
        false,
        &mut hooks,
    );
    let recorded = hooks.recorded();
    assert_eq!(recorded.system.len(), 1);
    assert_eq!(
        recorded.system[0].body,
        NotificationBody::Command {
            command: Some("sleep 12".to_string()),
            exit_code: Some(1),
            duration_ms: 12_000.0,
        }
    );
    assert_eq!(recorded.toasts.len(), 0, "the window is behind");
}

#[test]
fn a_second_announcement_within_the_min_interval_is_dropped() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);
    controller.session_report("gpui-1", osc9("one"), 1_000, false, false, &mut hooks);
    controller.session_report(
        "gpui-1",
        osc9("two"),
        1_000 + MIN_INTERVAL_MS - 1,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().toasts.len(), 1, "the second is dropped");
    controller.session_report(
        "gpui-1",
        osc9("three"),
        1_000 + MIN_INTERVAL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().toasts.len(), 2, "the interval passed");
}

#[test]
fn the_rate_limit_is_per_tab_and_per_kind() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);
    controller.session_report("gpui-1", osc9("one"), 1_000, false, false, &mut hooks);
    controller.session_report("gpui-2", osc9("other tab"), 1_001, false, false, &mut hooks);
    assert_eq!(
        hooks.recorded().toasts.len(),
        2,
        "another tab has its own limit"
    );
}

#[test]
fn a_visual_bell_flashes_the_pane_for_its_moment() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::Visual,
        ..NotificationPreferences::default()
    });
    controller.set_window_focused(true, &[], &mut hooks);

    controller.bell("gpui-1", 1_000, true, false, &mut hooks);
    assert_eq!(hooks.recorded().flashed, ["gpui-1"]);
    assert!(controller.bell_flash_active("gpui-1", 1_000));
    assert!(!controller.bell_flash_active("gpui-1", 1_000 + BELL_FLASH_MS));
    assert_eq!(hooks.recorded().bells, 0, "a visual bell is silent");

    controller.clear_bell_flash("gpui-1");
    assert!(!controller.bell_flash_active("gpui-1", 1_000));
}

#[test]
fn a_sounding_bell_plays_once_per_debounce() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::Sound,
        ..NotificationPreferences::default()
    });

    controller.bell("gpui-1", 1_000, false, false, &mut hooks);
    controller.bell(
        "gpui-2",
        1_000 + BELL_SOUND_DEBOUNCE_MS - 1,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().bells, 1, "closer than the debounce");
    controller.bell(
        "gpui-2",
        1_000 + BELL_SOUND_DEBOUNCE_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().bells, 2);
    assert!(hooks.recorded().flashed.is_empty());
}

#[test]
fn bell_notify_announces_a_bell_only_while_the_window_is_behind() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::Sound,
        settings: tterm_core::terminal_notifications::NotificationSettings {
            bell_notify: true,
            ..NotificationPreferences::default().settings
        },
        ..NotificationPreferences::default()
    });

    // The window is in front but the user works in another tab: a bell never
    // raises an in-app toast.
    controller.set_window_focused(true, &[], &mut hooks);
    controller.bell("gpui-1", 1_000, true, false, &mut hooks);
    assert!(hooks.recorded().toasts.is_empty());

    controller.set_window_focused(false, &[], &mut hooks);
    controller.bell("gpui-1", 2_000, false, false, &mut hooks);
    let recorded = hooks.recorded();
    assert_eq!(recorded.system.len(), 1);
    assert_eq!(recorded.system[0].body, NotificationBody::Bell);
}

#[test]
fn a_bell_is_notified_at_most_once_per_window() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::Sound,
        settings: tterm_core::terminal_notifications::NotificationSettings {
            bell_notify: true,
            ..NotificationPreferences::default().settings
        },
        ..NotificationPreferences::default()
    });
    controller.set_window_focused(false, &[], &mut hooks);

    controller.bell("gpui-1", 1_000, false, false, &mut hooks);
    controller.bell(
        "gpui-1",
        1_000 + BELL_MIN_INTERVAL_MS - 1,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().system.len(), 1);
    controller.bell(
        "gpui-1",
        1_000 + BELL_MIN_INTERVAL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hooks.recorded().system.len(), 2);
}

#[test]
fn ignoring_the_bell_suppresses_the_flash_the_sound_and_the_notification() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::None,
        settings: tterm_core::terminal_notifications::NotificationSettings {
            bell_notify: true,
            ..NotificationPreferences::default().settings
        },
        ..NotificationPreferences::default()
    });
    controller.set_window_focused(false, &[], &mut hooks);

    controller.bell("gpui-1", 1_000, true, false, &mut hooks);
    let recorded = hooks.recorded();
    assert!(recorded.flashed.is_empty());
    assert_eq!(recorded.bells, 0);
    assert!(recorded.system.is_empty());
    assert!(recorded.toasts.is_empty());
    assert!(
        recorded.polls.is_empty(),
        "an ignored bell schedules nothing"
    );
}

#[test]
fn a_waiting_agent_is_announced_once_its_delay_passed() {
    let (mut controller, store, mut hooks) = controller();
    controller.set_window_focused(false, &[], &mut hooks);
    let before = hooks.recorded().polls.len();
    controller.session_report(
        "gpui-1",
        SessionReport::AgentReport("tterm-agent;claude;waiting".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    assert!(
        hooks.recorded().system.is_empty(),
        "a wait is announced only after its delay"
    );
    let polls = hooks.recorded().polls.clone();
    assert_eq!(polls.len(), before + 1);
    assert_eq!(polls[before].1, 1_000 + AGENT_WAIT_ANNOUNCE_DELAY_MS);

    controller.poll(
        "gpui-1",
        1_000 + AGENT_WAIT_ANNOUNCE_DELAY_MS,
        false,
        false,
        &mut hooks,
    );
    let recorded = hooks.recorded();
    assert_eq!(recorded.system.len(), 1);
    match &recorded.system[0].body {
        NotificationBody::Agent { agent, state } => {
            assert_eq!(agent, "claude");
            assert_eq!(*state, AgentAnnouncementState::Waiting);
        }
        other => panic!("expected an agent announcement, got {other:?}"),
    }
    drop(recorded);
    assert_eq!(
        store
            .borrow()
            .tab_agent_status(&visible(&["gpui-1"]))
            .map(|status| status.activity),
        Some(tterm_core::workspace::tab_attention::AgentActivity::Waiting)
    );
}

#[test]
fn escape_interrupts_an_agent_whose_stop_it_does_not_report() {
    let (mut controller, store, mut hooks) = controller();
    controller.session_report(
        "gpui-1",
        SessionReport::AgentReport("tterm-agent;claude;processing".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    assert!(
        store
            .borrow()
            .tab_agent_status(&visible(&["gpui-1"]))
            .is_some()
    );
    controller.input(typed("gpui-1", b"\x1b", false, 2_000), &mut hooks);
    assert!(
        store
            .borrow()
            .tab_agent_status(&visible(&["gpui-1"]))
            .is_none(),
        "the agent stopped waiting for itself"
    );
}

// --- The hint a shell command or its reported command line raises. ---

#[test]
fn an_opencode_command_hints_its_agent_and_wakes_the_tab() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);

    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    assert_eq!(
        hooks.recorded().polls,
        [("gpui-1".to_string(), 1_000 + AGENT_HINT_TTL_MS)],
        "the tab wakes when the hint runs out"
    );
    assert_eq!(
        store.borrow().tab_agent_status(&visible(&["gpui-1"])),
        None,
        "a hint never claims an agent status"
    );
}

#[test]
fn another_shell_command_clears_the_hint() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);
    let repaints = hooks.recorded().repaints;

    controller.input(typed("gpui-1", b"cargo test\r", false, 2_000), &mut hooks);

    assert_eq!(hinted_agent(&store, "gpui-1"), None);
    assert!(
        hooks.recorded().repaints > repaints,
        "the strip follows the cleared icon"
    );
}

#[test]
fn input_inside_a_program_neither_sets_nor_clears_the_hint() {
    let (mut controller, store, mut hooks) = controller();

    // Keys the program consumes do not start a shell command.
    controller.input(typed("gpui-1", b"opencode\r", true, 1_000), &mut hooks);
    assert_eq!(hinted_agent(&store, "gpui-1"), None);
    assert!(hooks.recorded().polls.is_empty());

    // A hint the shell raised survives what the program reads.
    controller.input(typed("gpui-1", b"opencode\r", false, 2_000), &mut hooks);
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    controller.input(typed("gpui-1", b"cargo test\r", true, 3_000), &mut hooks);
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
}

#[test]
fn text_a_program_consumed_does_not_name_the_next_command() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(false, &[], &mut hooks);

    controller.input(typed("gpui-1", b"garbage", true, 1_000), &mut hooks);
    controller.input(typed("gpui-1", b"sleep 12\r", false, 1_100), &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(0) },
        13_100,
        false,
        false,
        &mut hooks,
    );

    let recorded = hooks.recorded();
    assert_eq!(recorded.system.len(), 1);
    assert_eq!(
        recorded.system[0].body,
        NotificationBody::Command {
            command: Some("sleep 12".to_string()),
            exit_code: Some(0),
            duration_ms: 12_000.0,
        }
    );
}

#[test]
fn ctrl_c_clears_a_guessed_hint_and_escape_leaves_it() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);

    controller.input(typed("gpui-1", b"\x1b", false, 1_100), &mut hooks);
    assert_eq!(
        hinted_agent(&store, "gpui-1").as_deref(),
        Some("opencode"),
        "Escape only interrupts"
    );

    controller.input(typed("gpui-1", b"\x03", true, 1_200), &mut hooks);
    assert_eq!(
        hinted_agent(&store, "gpui-1"),
        None,
        "Ctrl+C always ends a guess"
    );
}

#[test]
fn ctrl_c_keeps_a_shell_confirmed_agent() {
    let (mut controller, store, mut hooks) = controller();
    controller.session_report(
        "gpui-1",
        SessionReport::CommandLine("claude".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("claude"));

    controller.input(typed("gpui-1", b"\x03", false, 2_000), &mut hooks);
    assert_eq!(
        hinted_agent(&store, "gpui-1").as_deref(),
        Some("claude"),
        "a prompt's Ctrl+C ends the guess, not the shell's identity"
    );

    controller.input(typed("gpui-1", b"\x03", true, 3_000), &mut hooks);
    assert_eq!(
        hinted_agent(&store, "gpui-1").as_deref(),
        Some("claude"),
        "an in-program Ctrl+C leaves it too"
    );
}

#[test]
fn a_reported_command_line_confirms_its_agent_until_another_line() {
    let (mut controller, store, mut hooks) = controller();
    controller.session_report(
        "gpui-1",
        SessionReport::CommandLine("npx -y opencode --continue".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    assert!(
        hooks.recorded().polls.is_empty(),
        "a confirmed hint has no deadline"
    );
    assert_eq!(
        store.borrow().tab_agent_status(&visible(&["gpui-1"])),
        None,
        "the hint stays an icon"
    );

    controller.poll(
        "gpui-1",
        1_000 + AGENT_HINT_TTL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(
        hinted_agent(&store, "gpui-1").as_deref(),
        Some("opencode"),
        "the confirmed agent outlives the guess's deadline"
    );

    controller.session_report(
        "gpui-1",
        SessionReport::CommandLine("cargo test".to_string()),
        1_000 + AGENT_HINT_TTL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1"), None);
}

#[test]
fn a_reported_command_line_confirms_each_agent_name() {
    for (command, agent) in [
        ("claude", "claude"),
        ("codex", "codex"),
        ("opencode", "opencode"),
        ("pi", "pi"),
    ] {
        let (mut controller, store, mut hooks) = controller();
        controller.session_report(
            "gpui-1",
            SessionReport::CommandLine(command.to_string()),
            1_000,
            false,
            false,
            &mut hooks,
        );
        assert_eq!(
            hinted_agent(&store, "gpui-1").as_deref(),
            Some(agent),
            "{command}"
        );

        controller.poll(
            "gpui-1",
            1_000 + AGENT_HINT_TTL_MS,
            false,
            false,
            &mut hooks,
        );
        assert_eq!(
            hinted_agent(&store, "gpui-1").as_deref(),
            Some(agent),
            "{command} stays past the guess's deadline"
        );
    }
}

#[test]
fn a_command_start_confirms_the_typed_hint_past_its_deadline() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);

    controller.session_report(
        "gpui-1",
        SessionReport::CommandStarted,
        1_100,
        false,
        false,
        &mut hooks,
    );
    controller.poll(
        "gpui-1",
        1_000 + AGENT_HINT_TTL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(
        hinted_agent(&store, "gpui-1").as_deref(),
        Some("opencode"),
        "the started command keeps the hint"
    );

    controller.session_report(
        "gpui-2",
        SessionReport::CommandStarted,
        1_100,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(
        hinted_agent(&store, "gpui-2"),
        None,
        "a start with no hint changes nothing"
    );
    assert!(!take_hint(&store, "gpui-2"));
}

#[test]
fn a_prompt_or_a_finished_command_clears_the_hint() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::Prompt,
        2_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(
        hinted_agent(&store, "gpui-1"),
        None,
        "the prompt answers the guess"
    );

    controller.session_report(
        "gpui-1",
        SessionReport::CommandLine("opencode".to_string()),
        3_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    controller.session_report(
        "gpui-1",
        SessionReport::Prompt,
        4_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(
        hinted_agent(&store, "gpui-1"),
        None,
        "the prompt ends a confirmed hint too"
    );

    controller.session_report(
        "gpui-1",
        SessionReport::CommandLine("opencode".to_string()),
        5_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    controller.session_report(
        "gpui-1",
        SessionReport::CommandDone { exit_code: Some(0) },
        6_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1"), None, "the command ended");
}

#[test]
fn an_accepted_agent_report_clears_the_hint() {
    for state in ["processing", "waiting", "done", "error", "idle", "ended"] {
        let (mut controller, store, mut hooks) = controller();
        controller.session_report(
            "gpui-1",
            SessionReport::CommandLine("opencode".to_string()),
            1_000,
            false,
            false,
            &mut hooks,
        );
        assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));

        controller.session_report(
            "gpui-1",
            SessionReport::AgentReport(format!("tterm-agent;opencode;{state}")),
            2_000,
            false,
            false,
            &mut hooks,
        );

        assert!(!take_hint(&store, "gpui-1"), "{state} ends the hint");
        let tracked = matches!(state, "processing" | "waiting");
        assert_eq!(
            store
                .borrow()
                .tab_agent_status(&visible(&["gpui-1"]))
                .is_some(),
            tracked,
            "the tracker reports {state} on its own"
        );
    }
}

#[test]
fn an_accepted_agent_report_clears_a_background_tabs_hint_and_sets_its_status() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-2", b"opencode\r", false, 1_000), &mut hooks);
    assert_eq!(hinted_agent(&store, "gpui-2").as_deref(), Some("opencode"));

    controller.session_report(
        "gpui-2",
        SessionReport::AgentReport("tterm-agent;opencode;processing".to_string()),
        2_000,
        false,
        false,
        &mut hooks,
    );

    assert!(
        !take_hint(&store, "gpui-2"),
        "the accepted report ends the guess"
    );
    let status = {
        let attention = store.borrow();
        attention.tab_agent_status(&visible(&["gpui-2"])).cloned()
    };
    assert_eq!(
        status.as_ref().map(|status| status.agent.as_str()),
        Some("opencode")
    );
    assert_eq!(
        status.as_ref().map(|status| status.activity),
        Some(AgentActivity::Processing)
    );
    assert_eq!(
        hinted_agent(&store, "gpui-2").as_deref(),
        Some("opencode"),
        "the tracker's own agent keeps the icon"
    );
}

#[test]
fn a_report_another_pane_owns_leaves_the_receiving_tabs_hint_intact() {
    let (mut controller, store, mut hooks) = controller();
    // The pane that reports the session directly owns it from then on.
    controller.session_report(
        "gpui-1",
        SessionReport::AgentReport("tterm-agent;codex;processing;shared;direct;%2Ftmp".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    controller.session_report(
        "gpui-2",
        SessionReport::CommandLine("opencode".to_string()),
        1_000,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-2").as_deref(), Some("opencode"));

    controller.session_report(
        "gpui-2",
        SessionReport::AgentReport(
            "tterm-agent;codex;processing;shared;broadcast;%2Ftmp".to_string(),
        ),
        2_000,
        false,
        false,
        &mut hooks,
    );

    assert!(
        take_hint(&store, "gpui-2"),
        "the rejected report leaves the guess"
    );
    assert_eq!(
        store.borrow().tab_agent_status(&visible(&["gpui-2"])),
        None,
        "a rejected report changes no status"
    );
}

#[test]
fn a_confirmed_agent_in_one_pane_wins_over_another_panes_hint() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-2", b"opencode\r", false, 1_000), &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::AgentReport(
            "tterm-agent;claude;processing;session-a;direct;%2Ftmp".to_string(),
        ),
        2_000,
        false,
        false,
        &mut hooks,
    );

    assert_eq!(
        store
            .borrow()
            .tab_running_agent(&visible(&["gpui-2", "gpui-1"])),
        Some("claude"),
        "the confirmed agent outranks the other pane's guess"
    );
    assert_eq!(
        hinted_agent(&store, "gpui-2").as_deref(),
        Some("opencode"),
        "the other pane keeps its own hint"
    );
}

#[test]
fn a_malformed_agent_report_leaves_the_hint_alone() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);
    controller.session_report(
        "gpui-1",
        SessionReport::AgentReport("tterm-agent;opencode;sleeping".to_string()),
        2_000,
        false,
        false,
        &mut hooks,
    );

    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    assert_eq!(store.borrow().tab_agent_status(&visible(&["gpui-1"])), None);
}

#[test]
fn a_hint_lasts_until_its_deadline_and_repaints_when_it_expires() {
    let (mut controller, store, mut hooks) = controller();
    controller.input(typed("gpui-1", b"opencode\r", false, 1_000), &mut hooks);
    let repaints = hooks.recorded().repaints;

    controller.poll(
        "gpui-1",
        1_000 + AGENT_HINT_TTL_MS - 1,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1").as_deref(), Some("opencode"));
    assert_eq!(hooks.recorded().repaints, repaints, "still in time");

    controller.poll(
        "gpui-1",
        1_000 + AGENT_HINT_TTL_MS,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(hinted_agent(&store, "gpui-1"), None);
    assert_eq!(
        hooks.recorded().repaints,
        repaints + 1,
        "the strip follows the expired icon"
    );
    assert_eq!(
        store.borrow().tab_agent_status(&visible(&["gpui-1"])),
        None,
        "no hint ever became an agent status"
    );
}

#[test]
fn saved_settings_apply_immediately() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);
    let mut config = AppConfig {
        notifications_enabled: false,
        ..AppConfig::default()
    };
    controller.set_preferences(NotificationPreferences::from_config(&config));
    controller.session_report("gpui-1", osc9("quiet"), 1_000, false, false, &mut hooks);
    assert!(hooks.recorded().toasts.is_empty());

    config.notifications_enabled = true;
    config.bell_style = "visual".to_string();
    config.toast_max_visible = 5;
    config.notify_sound = true;
    config.notify_sound_name = "chime".to_string();
    let preferences = NotificationPreferences::from_config(&config);
    assert_eq!(preferences.toast_max_visible, 5);
    assert_eq!(preferences.bell_style, BellStyle::Visual);
    assert_eq!(
        preferences.sound.plan(),
        NotificationSoundPlan::Builtin("chime".to_string())
    );
    controller.set_preferences(preferences);

    controller.session_report("gpui-1", osc9("loud"), 2_000, false, false, &mut hooks);
    assert_eq!(hooks.recorded().toasts.len(), 1);
}

#[test]
fn the_sound_plan_follows_the_saved_sound() {
    let mut config = AppConfig::default();
    let plan = |config: &AppConfig| NotificationPreferences::from_config(config).sound.plan();
    assert_eq!(plan(&config), NotificationSoundPlan::System);
    config.notify_sound = false;
    assert_eq!(plan(&config), NotificationSoundPlan::None);
    config.notify_sound = true;
    config.notify_sound_name = "custom".to_string();
    assert_eq!(plan(&config), NotificationSoundPlan::System);
    config.notify_sound_file = "bell.wav".to_string();
    assert_eq!(plan(&config), NotificationSoundPlan::Custom);
    config.notify_sound_name = "rise".to_string();
    assert_eq!(
        plan(&config),
        NotificationSoundPlan::Builtin("rise".to_string())
    );
}

#[test]
fn focusing_a_tab_clears_its_mark_and_counts_and_takes_its_toast_down() {
    let (mut controller, store, mut hooks) = controller();
    controller.set_window_focused(true, &[], &mut hooks);
    controller.session_report(
        "gpui-1",
        osc9("Build done"),
        1_000,
        false,
        false,
        &mut hooks,
    );
    controller.session_report(
        "gpui-2",
        osc9("Tests failed"),
        1_001,
        false,
        false,
        &mut hooks,
    );
    assert_eq!(store.borrow().unseen_notification_total(), 2);
    assert_eq!(hooks.recorded().badges, [1, 2]);

    controller.clear_tab("gpui-1", &mut hooks);
    assert_eq!(store.borrow().unseen_notification_total(), 1);
    assert_eq!(store.borrow().get_tab_attention("gpui-1"), None);
    assert_eq!(hooks.recorded().dismissed, ["gpui-1"]);
    assert_eq!(hooks.recorded().badges, [1, 2, 1], "the icon follows");
}

#[test]
fn the_window_coming_back_answers_the_panes_in_sight() {
    let (mut controller, store, mut hooks) = controller();
    controller.set_window_focused(false, &[], &mut hooks);
    controller.session_report("gpui-1", osc9("Build done"), 1_000, true, false, &mut hooks);
    assert_eq!(store.borrow().unseen_notification_total(), 1);

    controller.set_window_focused(true, &visible(&["gpui-1"]), &mut hooks);
    assert_eq!(store.borrow().unseen_notification_total(), 0);
    assert_eq!(hooks.recorded().dismissed, ["gpui-1"]);
    assert_eq!(hooks.recorded().badges.last(), Some(&0));
}

#[test]
fn a_program_title_leads_the_toast_and_the_tab_comes_after_it() {
    let locale = Locale::new(tterm_core::i18n::language::Language::En);
    let empty = std::collections::BTreeMap::new();
    let text = describe(
        &locale,
        "Build shell",
        &NotificationBody::Request {
            title: Some("Deploy".to_string()),
            body: "Finished".to_string(),
        },
        &empty,
    );
    assert_eq!(
        text,
        NotificationText {
            title: "Deploy".to_string(),
            subtitle: Some("Build shell".to_string()),
            body: "Finished".to_string(),
        }
    );
    assert_eq!(text.toast_title(), "Deploy · Build shell");

    let command = describe(
        &locale,
        "Build shell",
        &NotificationBody::Command {
            command: Some("cargo test".to_string()),
            exit_code: Some(2),
            duration_ms: 65_000.0,
        },
        &empty,
    );
    assert_eq!(command.title, "Build shell");
    assert!(command.body.contains("cargo test"), "{}", command.body);
    assert!(command.body.contains("exit code 2"), "{}", command.body);
    assert!(command.body.contains("1m 5s"), "{}", command.body);
}

// --- The window's own stack and the tab a toast's action jumps to. ---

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

fn notification_config() -> AppConfig {
    AppConfig {
        notifications_enabled: true,
        notify_terminal_requests: true,
        ..AppConfig::default()
    }
}

fn open_window<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
) -> (Entity<Prototype>, &'a mut VisualTestContext) {
    let events: UnboundedReceiver<AppEvent> = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let config = notification_config();
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(runtime, events, shell(), config, cx));
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.initialize_workspace(window, cx)
        })
    });
    (root, visual)
}

/// Opens the workspace over a configuration entity a test controls.
fn open_window_with_config<'a>(
    cx: &'a mut TestAppContext,
    runtime: &mut GpuiRuntime,
    config: Entity<ConfigState>,
) -> (Entity<Prototype>, &'a mut VisualTestContext) {
    let events: UnboundedReceiver<AppEvent> = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with_config_state(runtime, events, shell(), config, cx)
    });
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.initialize_workspace(window, cx)
        })
    });
    (root, visual)
}

fn pump_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        visual.update(|window, cx| window.render_frame(cx));
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[gpui_kit::test]
fn the_show_tab_action_switches_tabs_and_answers_the_notification(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let (root, visual) = open_window(cx, &mut runtime);
    let (background, background_nonce) = visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            let id = workspace.tabs.active_id();
            let nonce = workspace
                .tabs
                .active()
                .binding
                .as_ref()
                .expect("the new tab has a session")
                .session()
                .expect("the new tab has a live session")
                .session_nonce();
            workspace.select_tab(1, window, cx);
            (id, nonce)
        })
    });
    let background_tab_id = format!("gpui-{background}");
    visual.update(|window, cx| {
        window.activate_window();
        root.update(cx, |workspace, cx| {
            workspace.set_notification_window_focused(true, cx)
        });
        window.render_frame(cx);
    });

    visual.update(|_, cx| {
        let session = root
            .read(cx)
            .tabs
            .get(background)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the background session");
        session.accept_output(background_nonce, b"\x1b]9;Build done\x07");
    });

    pump_until(visual, "the notification toast", |visual| {
        visual.read(|cx| !root.read(cx).ui.toast_center.read(cx).entries().is_empty())
    });
    let (toast_id, action_id) = visual.read(|cx| {
        let center = root.read(cx).ui.toast_center.read(cx);
        let entry = &center.entries()[0];
        assert_eq!(entry.tab_id.as_deref(), Some(background_tab_id.as_str()));
        assert!(entry.action.is_some(), "the toast offers Show tab");
        (entry.item.id, format!("toast-action-{}", entry.item.id))
    });
    let marked = visual.read(|cx| {
        root.read(cx)
            .factory
            .sessions
            .attention()
            .borrow()
            .get_tab_attention(&background_tab_id)
    });
    assert_eq!(marked, Some(TabAttentionLevel::Notification));
    // The strip draws the same dot for a notification as for a bell.
    let dot: &'static str =
        Box::leak(format!("tab-attention-dot-{background_tab_id}").into_boxed_str());
    assert!(visual.debug_bounds(dot).is_some(), "the tab shows its dot");

    let selector: &'static str = Box::leak(action_id.into_boxed_str());
    let bounds = visual
        .debug_bounds(selector)
        .expect("the action button is drawn");
    visual.simulate_click(bounds.center(), gpui_kit::Modifiers::default());
    pump_until(visual, "the tab switch", |visual| {
        visual.read(|cx| root.read(cx).tabs.active_id() == background)
    });

    visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(
            workspace
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window),
            "the terminal owns the keyboard"
        );
        assert!(
            workspace
                .ui
                .toast_center
                .read(cx)
                .entries()
                .iter()
                .all(|entry| entry.item.id != toast_id),
            "the toast that was clicked went away"
        );
        let store = workspace.factory.sessions.attention();
        let store = store.borrow();
        assert_eq!(store.unseen_notification_total(), 0);
        assert_eq!(store.get_tab_attention(&background_tab_id), None);
    });
    assert!(
        visual.debug_bounds(dot).is_none(),
        "entering the tab answers its dot"
    );
    visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn saving_notification_settings_reaches_the_stack_and_the_controller(cx: &mut TestAppContext) {
    let mut runtime = test_runtime();
    let writer: NotificationSettingsWriter = Arc::new(|edit| {
        let mut config = AppConfig::default();
        edit.apply_to_config(&mut config)?;
        Ok(config)
    });
    let config = cx.new(|_| {
        ConfigState::with_notification_settings_writer(
            notification_config(),
            runtime._runtime.handle(),
            writer,
        )
    });
    let (root, visual) = open_window_with_config(cx, &mut runtime, config);
    assert_eq!(
        visual.read(|cx| root.read(cx).ui.toast_center.read(cx).max_visible()),
        3,
        "the saved default"
    );

    visual.update(|_, cx| {
        let config = root.read(cx).factory.config.clone();
        let edit = NotificationSettingsEdit {
            toast_max_visible: Some(5),
            bell_style: Some("visual".to_string()),
            ..NotificationSettingsEdit::default()
        };
        // Dropping the wait still lets the detached write finish.
        drop(config.update(cx, |config, cx| config.save_notification_settings(edit, cx)));
    });

    pump_until(visual, "the saved settings", |visual| {
        visual.read(|cx| {
            let workspace = root.read(cx);
            workspace.notifications.preferences.bell_style == BellStyle::Visual
                && workspace.ui.toast_center.read(cx).max_visible() == 5
        })
    });
    visual.update(|window, _| window.remove_window());
}

#[test]
fn removing_a_tab_drops_its_notification_state() {
    let (mut controller, _, mut hooks) = controller();
    controller.set_preferences(NotificationPreferences {
        bell_style: BellStyle::Visual,
        ..NotificationPreferences::default()
    });
    controller.set_window_focused(true, &[], &mut hooks);
    controller.bell("gpui-1", 1_000, true, false, &mut hooks);
    controller.session_report("gpui-1", osc9("note"), 1_000, false, false, &mut hooks);
    assert!(controller.tabs.contains_key("gpui-1"));
    assert!(!controller.last_announced.is_empty());

    controller.remove_tab("gpui-1");

    assert!(!controller.tabs.contains_key("gpui-1"));
    assert!(!controller.bell_flash_active("gpui-1", 1_000));
    assert!(controller.last_announced.is_empty());
}
