//! Tests for the password prompt layout, its rules and its window wiring.
//!
//! The layout cases mirror `passwordPromptLayout.test.ts` number for number.
//! The window tests run a real local shell so the cursor has a cell and the
//! overlays draw, while a fake backend answers the saved-password questions;
//! no test needs an SSH server.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext, div, prelude::*};
use tterm_core::config::AppConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{default_keymap_config, resolve_effective_keymap};
use tterm_core::saved_password_prompts::{
    PromptConnection, PromptConnectionKind, SavedPasswordPromptAction, SavedPasswordPromptState,
    SudoPasswordSource,
};
use tterm_core::ssh::secret_store::types::SecretStoreState;
use tterm_core::ssh::store::now_unix_ms;
use tterm_terminal::sudo_prompt::compile_prompt_patterns;
use tterm_terminal_view::view::cursor_box::CursorCellBox;

use super::super::split_session_tests::make_workspace_with;
use super::super::{CommandSpec, Prototype, WindowTab};
use super::bar::{BAR_ID, DISMISS_ID, FILL_ID};
use super::controller::{
    BackendFuture, LiveSudoPasswordBackend, PasswordPromptController, SavedPasswordWrite,
    SourceLookup, SudoPasswordBackend,
};
use super::layout::{
    FeedbackLayout, PROMPT_BAR_HEIGHT, PROMPT_BAR_INSET, PromptBarPlacement, SurfaceRect,
    after_cursor, feedback_layout, prompt_bar_placement, prompt_bar_size, prompt_input_rect,
    text_cells,
};
use super::{AttachOptions, attach_password_prompt, attach_password_prompt_with_backend};
use crate::broadcast::BROADCAST_DIALOG_CONFIRM_ID;
use crate::broadcast::controls::{
    BROADCAST_CONTROLS_ID, BROADCAST_PAUSE_ID, BROADCAST_START_LIVE_ID,
};
use crate::broadcast::panel::{
    BROADCAST_MODE_LIVE_ID, BROADCAST_PANEL_ID, BROADCAST_TARGET_PREFIX,
};
use crate::broadcast::store::LiveBroadcastState;
use crate::terminal_demo::injection::{InjectionPayload, InjectionScope, InputPath};
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime, test_runtime_with_secrets};
use crate::terminal_demo::test_support::quiet_child;

const SUDO_PROMPT: &str = "[sudo] password for alice:";

/// How many consecutive quiet polls a local PTY must show before a test writes.
const QUIET_PTY_CHECKS: usize = 4;

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

/// An 80-cell row of 10 x 20 px cells starting 6px into the surface, so it
/// ends at x 806. The box names the cell after the cursor, as the TypeScript
/// measurement does.
fn box_at(cursor_col: usize, top: f32) -> CursorCellBox {
    let col = cursor_col + 1;
    CursorCellBox {
        left: 6.0 + col as f32 * 10.0,
        top,
        cell_width: 10.0,
        cell_height: 20.0,
        content_left: 6.0,
        content_top: 0.0,
        content_width: 800.0,
        content_height: 400.0,
        col,
        row: 0,
        columns: 80,
        rows: 24,
        cells_left: 80 - col,
    }
}

fn inline(text: &str, left: f32, top: f32, cells: usize) -> FeedbackLayout {
    FeedbackLayout {
        floating: false,
        left,
        top,
        cells,
        text: text.to_string(),
        notice: false,
    }
}

#[test]
fn a_star_per_character_is_drawn_right_after_the_cursor() {
    assert_eq!(
        feedback_layout(box_at(24, 360.0), Some(3), None),
        inline("***", 256.0, 360.0, 55)
    );
}

#[test]
fn the_rest_of_the_row_fills_behind_an_ellipsis() {
    assert_eq!(
        feedback_layout(box_at(68, 360.0), Some(20), None).text,
        "…********"
    );
}

#[test]
fn a_near_row_end_moves_onto_a_chip_on_the_row_above() {
    assert_eq!(
        feedback_layout(box_at(75, 360.0), Some(3), None),
        FeedbackLayout {
            floating: true,
            left: 746.0,
            top: 340.0,
            cells: 6,
            text: "***".to_string(),
            notice: false,
        }
    );
}

#[test]
fn a_chip_at_the_last_cell_is_pulled_left_to_end_within_the_row() {
    assert_eq!(
        feedback_layout(box_at(79, 360.0), Some(3), None),
        FeedbackLayout {
            floating: true,
            left: 746.0,
            top: 340.0,
            cells: 6,
            text: "***".to_string(),
            notice: false,
        }
    );
}

#[test]
fn the_first_row_puts_the_chip_below() {
    assert_eq!(feedback_layout(box_at(79, 6.0), Some(0), None).top, 26.0);
}

#[test]
fn a_notice_takes_the_stars_place() {
    let layout = feedback_layout(box_at(24, 360.0), Some(3), Some("Caps Lock is on"));
    assert!(!layout.floating);
    assert!(layout.notice);
    assert_eq!(layout.text, "Caps Lock is on");
}

#[test]
fn a_wide_character_notice_floats_when_the_row_has_no_room() {
    let layout = feedback_layout(box_at(65, 360.0), Some(0), Some("大写锁定已开启"));
    assert!(layout.floating, "the seven wide characters need 14 cells");
    assert_eq!(layout.left, 636.0);
    assert_eq!(layout.cells, 17);
    assert_eq!(text_cells("大写锁定已开启"), 14);
}

#[test]
fn a_lone_key_stays_inline_when_the_stars_are_off() {
    let layout = feedback_layout(box_at(75, 360.0), None, None);
    assert!(!layout.floating);
    assert_eq!(layout.text, "");
}

#[test]
fn the_cell_after_the_cursor_moves_one_cell_right() {
    let moved = after_cursor(box_at(10, 0.0));
    assert_eq!(moved.left, 6.0 + 12.0 * 10.0);
    assert_eq!(moved.col, 12);
    assert_eq!(moved.cells_left, 80 - 12);
    let last = after_cursor(CursorCellBox {
        col: 79,
        cells_left: 80 - 79,
        ..box_at(0, 0.0)
    });
    assert_eq!(last.col, 80, "the cell after the last one is the row end");
    assert_eq!(last.cells_left, 0);
}

#[test]
fn the_input_rect_spans_the_row_through_the_key() {
    let cursor = box_at(24, 360.0);
    let layout = feedback_layout(cursor, Some(0), None);
    assert_eq!(
        prompt_input_rect(cursor, &layout),
        SurfaceRect {
            left: 6.0,
            top: 360.0,
            right: 276.0,
            bottom: 380.0,
        }
    );
}

#[test]
fn the_input_rect_takes_in_a_floating_chip() {
    let cursor = box_at(79, 360.0);
    let layout = feedback_layout(cursor, Some(3), None);
    assert_eq!(
        prompt_input_rect(cursor, &layout),
        SurfaceRect {
            left: 6.0,
            top: 340.0,
            right: 826.0,
            bottom: 380.0,
        }
    );
}

#[test]
fn the_bar_stays_bottom_right_while_the_prompt_line_is_clear() {
    let size = prompt_bar_size(800.0, false);
    assert_eq!(size.width, 480.0);
    assert!(!size.stacked);
    assert_eq!(
        prompt_bar_placement(box_at(24, 360.0), 0, &size),
        PromptBarPlacement::BottomRight
    );
}

#[test]
fn a_narrow_split_moves_the_second_row_clear_of_the_cursor() {
    let cursor = CursorCellBox {
        content_width: 320.0,
        ..box_at(10, 300.0)
    };
    let size = prompt_bar_size(cursor.content_width, false);
    assert_eq!(size.width, 320.0 - 2.0 * PROMPT_BAR_INSET);
    assert!(size.stacked);
    assert_eq!(
        prompt_bar_placement(cursor, 0, &size),
        PromptBarPlacement::TopRight
    );
    let rejected = prompt_bar_size(cursor.content_width, true);
    assert!(!rejected.stacked);
    assert_eq!(
        prompt_bar_placement(cursor, 0, &rejected),
        PromptBarPlacement::BottomRight
    );
}

#[test]
fn the_bar_moves_top_right_when_it_would_cover_the_prompt_line() {
    // A row that starts at 6 and runs to 800: a cursor at column 79 puts the
    // feedback inside the width the bottom-right bar occupies.
    assert_eq!(
        prompt_bar_placement(
            CursorCellBox {
                left: 6.0 + 60.0 * 10.0,
                cells_left: 80 - 60,
                ..box_at(0, 380.0)
            },
            3,
            &prompt_bar_size(800.0, false),
        ),
        PromptBarPlacement::TopRight
    );
}

#[test]
fn the_bar_stays_bottom_right_when_the_top_covers_the_line_too() {
    let short = CursorCellBox {
        content_height: PROMPT_BAR_HEIGHT + PROMPT_BAR_INSET,
        ..box_at(24, 10.0)
    };
    assert_eq!(
        prompt_bar_placement(short, 0, &prompt_bar_size(short.content_width, false)),
        PromptBarPlacement::BottomRight
    );
}

// ---------------------------------------------------------------------------
// The fake backend and the controller
// ---------------------------------------------------------------------------

/// One write the fake backend received.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WriteCall {
    tab_id: String,
    session_nonce: u32,
    profile_id: Option<String>,
    profile_name: Option<String>,
    prompt: String,
}

/// A backend that answers from the test and records every question.
struct FakeBackend {
    source: Mutex<Option<Result<Option<SudoPasswordSource>, String>>>,
    write: Mutex<Result<bool, String>>,
    lookups: Mutex<Vec<(Option<String>, Option<String>)>>,
    writes: Mutex<Vec<WriteCall>>,
}

impl FakeBackend {
    fn new(source: Option<SudoPasswordSource>, write: Result<bool, String>) -> Arc<Self> {
        Arc::new(Self {
            source: Mutex::new(Some(Ok(source))),
            write: Mutex::new(write),
            lookups: Mutex::new(Vec::new()),
            writes: Mutex::new(Vec::new()),
        })
    }

    fn lookups(&self) -> Vec<(Option<String>, Option<String>)> {
        self.lookups.lock().expect("the lookup log").clone()
    }

    fn writes(&self) -> Vec<WriteCall> {
        self.writes.lock().expect("the write log").clone()
    }
}

impl SudoPasswordBackend for FakeBackend {
    fn lookup_source(
        &self,
        request: SourceLookup,
    ) -> BackendFuture<Result<Option<SudoPasswordSource>, String>> {
        self.lookups
            .lock()
            .expect("the lookup log")
            .push((request.profile_id, request.profile_name));
        let answer = self
            .source
            .lock()
            .expect("the source answer")
            .take()
            .unwrap_or(Ok(None));
        Box::pin(async move { answer })
    }

    fn write_saved_password(
        &self,
        request: SavedPasswordWrite,
    ) -> BackendFuture<Result<bool, String>> {
        self.writes.lock().expect("the write log").push(WriteCall {
            tab_id: request.tab_id,
            session_nonce: request.session_nonce,
            profile_id: request.profile_id,
            profile_name: request.profile_name,
            prompt: request.prompt,
        });
        let answer = self.write.lock().expect("the write answer").clone();
        Box::pin(async move { answer })
    }
}

fn ssh_connection(username: Option<&str>) -> PromptConnection {
    PromptConnection {
        kind: PromptConnectionKind::Ssh,
        username: username.map(str::to_owned),
        profile_id: Some("p1".to_string()),
        profile_name: Some("web".to_string()),
        login_script: None,
    }
}

fn controller_with(
    connection: PromptConnection,
    backend: Arc<FakeBackend>,
) -> PasswordPromptController {
    PasswordPromptController::new(
        "gpui-1".to_string(),
        7,
        connection,
        backend,
        &AppConfig::default(),
    )
}

fn offer_controller(backend: Arc<FakeBackend>) -> PasswordPromptController {
    let mut controller = controller_with(ssh_connection(Some("alice")), backend);
    let actions = controller.check_line(1, SUDO_PROMPT, 1000);
    let check_id = actions
        .iter()
        .find_map(|action| match action {
            SavedPasswordPromptAction::LookupSource { check_id, .. } => Some(*check_id),
            _ => None,
        })
        .expect("a profile with a saved password asks for the source");
    let actions = controller.resolve_source(check_id, Ok(Some(SudoPasswordSource::Sudo)));
    assert!(
        matches!(
            actions.last(),
            Some(SavedPasswordPromptAction::Show(Some(
                SavedPasswordPromptState::Available { .. }
            )))
        ),
        "the lookup answer offers the password"
    );
    controller
}

fn has_lookup(actions: &[SavedPasswordPromptAction]) -> bool {
    actions
        .iter()
        .any(|action| matches!(action, SavedPasswordPromptAction::LookupSource { .. }))
}

#[test]
fn every_localized_sudo_prompt_is_recognized() {
    for line in [
        "[sudo] password for alice:",
        "[sudo] alice 的密码：",
        "doas (alice@host) password:",
        "[sudo: authenticate] Password:",
    ] {
        let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
        let mut controller = controller_with(ssh_connection(Some("alice")), backend.clone());
        let actions = controller.check_line(1, line, 10);
        assert!(has_lookup(&actions), "{line} asks for a saved password");
        assert!(
            backend.lookups().is_empty(),
            "the window spawns the lookup, not the rules"
        );
    }
}

#[test]
fn a_prompt_naming_another_account_is_never_offered_the_password() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    let mut controller = controller_with(ssh_connection(Some("alice")), backend.clone());
    let actions = controller.check_line(1, "[sudo] password for bob:", 10);
    assert!(!has_lookup(&actions));
    assert!(backend.lookups().is_empty());
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::SensitivePrompt)),
        "typing the password is a sensitive prompt"
    );
    assert!(matches!(
        controller.shown(),
        Some(SavedPasswordPromptState::Manual { typed: 0, .. })
    ));
}

#[test]
fn the_custom_prompt_patterns_are_recompiled_live() {
    let backend = FakeBackend::new(None, Ok(true));
    let config = AppConfig {
        sudo_prompt_patterns: vec!["^SECRET CODE:$".to_string()],
        ..AppConfig::default()
    };
    let mut controller = PasswordPromptController::new(
        "gpui-1".to_string(),
        7,
        ssh_connection(Some("alice")),
        backend,
        &config,
    );
    assert!(has_lookup(&controller.check_line(1, "SECRET CODE:", 10)));
    assert!(!has_lookup(&controller.check_line(2, "OTHER FINE:", 20)));
    controller.set_connection_settings(
        true,
        compile_prompt_patterns(&["^OTHER FINE:$".to_string()]),
    );
    assert!(
        has_lookup(&controller.check_line(3, "OTHER FINE:", 30)),
        "the accepted patterns reach the open tab without a restart"
    );
}

#[test]
fn an_available_offer_sends_the_saved_password_through_the_backend() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    let mut controller = offer_controller(backend.clone());
    let request = controller.fill();
    assert!(request.filled);
    assert_eq!(request.prompt.as_deref(), Some(SUDO_PROMPT));
    assert!(
        request
            .actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::FillThroughCommand { .. })),
        "the GPUI host writes through the backend command"
    );
    let Some(SavedPasswordPromptAction::FillThroughCommand {
        tab_id,
        session_nonce,
        profile_id,
        profile_name,
        prompt,
    }) = request
        .actions
        .iter()
        .find(|action| matches!(action, SavedPasswordPromptAction::FillThroughCommand { .. }))
    else {
        panic!("the fill names the command it asks for");
    };
    assert_eq!(tab_id, "gpui-1");
    assert_eq!(*session_nonce, 7);
    assert_eq!(profile_id.as_deref(), Some("p1"));
    assert_eq!(profile_name.as_deref(), Some("web"));
    assert_eq!(prompt, SUDO_PROMPT);
    assert!(controller.shown().is_none(), "the bar clears on the fill");
    assert!(
        controller
            .note_written(Ok(true), SUDO_PROMPT, 2000)
            .is_empty()
    );
}

#[test]
fn a_refused_write_is_reported_when_the_backend_declines_it() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Login), Ok(false));
    let mut controller = offer_controller(backend);
    let request = controller.fill();
    assert!(request.filled);
    assert_eq!(
        controller.note_written(Ok(false), SUDO_PROMPT, 2000),
        vec![SavedPasswordPromptAction::NotifyNotSent]
    );
}

#[test]
fn a_prompt_that_returns_inside_the_window_is_shown_as_rejected() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    let mut controller = offer_controller(backend);
    let _ = controller.fill();
    let _ = controller.note_written(Ok(true), SUDO_PROMPT, 5000);
    let actions = controller.check_line(2, SUDO_PROMPT, 6000);
    assert!(
        actions.iter().any(|action| matches!(
            action,
            SavedPasswordPromptAction::Show(Some(SavedPasswordPromptState::Rejected { .. }))
        )),
        "the same prompt inside the window means the password was refused"
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::SensitivePrompt))
    );
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::LookupSource { .. })),
        "a refused password is not offered again"
    );
    let actions = controller.dismiss();
    assert!(
        matches!(
            actions.last(),
            Some(SavedPasswordPromptAction::Show(Some(
                SavedPasswordPromptState::Manual { typed: 0, .. }
            )))
        ),
        "dismissing leaves the user to type at the prompt"
    );
}

#[test]
fn typing_counts_up_and_the_editing_keys_reset_or_end_the_prompt() {
    let backend = FakeBackend::new(None, Ok(true));
    let mut controller = controller_with(ssh_connection(None), backend);
    let actions = controller.check_line(1, SUDO_PROMPT, 10);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::TabPrompt(true)))
    );
    let _ = controller.type_at_prompt("ab");
    assert_eq!(controller.typed_marks(), Some(2));
    let _ = controller.type_at_prompt("\u{7f}");
    assert_eq!(controller.typed_marks(), Some(1), "backspace erases");
    let _ = controller.type_at_prompt("\u{15}");
    assert_eq!(controller.typed_marks(), Some(0), "Ctrl+U clears");
    let _ = controller.type_at_prompt("xy");
    assert_eq!(controller.typed_marks(), Some(2));
    let actions = controller.type_at_prompt("\r");
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::TabPrompt(false))),
        "Enter ends the prompt and clears the tab mark"
    );
    assert!(
        controller.shown().is_none(),
        "Enter clears the stars the overlay draws"
    );
}

#[test]
fn a_remote_mask_keeps_the_prompt_without_client_stars() {
    let backend = FakeBackend::new(None, Ok(true));
    let mut controller = controller_with(ssh_connection(None), backend);
    let _ = controller.check_line(1, SUDO_PROMPT, 10);
    let _ = controller.type_at_prompt("s");
    assert_eq!(controller.typed_marks(), Some(1));
    let actions = controller.check_line(1, "[sudo] password for alice: *", 20);
    assert!(
        actions.iter().any(|action| matches!(
            action,
            SavedPasswordPromptAction::Show(Some(SavedPasswordPromptState::Manual {
                remote_masked: true,
                ..
            }))
        )),
        "the remote echo keeps the prompt in its masked state"
    );
    assert!(
        controller.is_at_password_prompt(),
        "the same line feed keeps the prompt active"
    );
    assert!(controller.has_prompt(), "the prompt is still drawn");
    assert_eq!(
        controller.typed_marks(),
        None,
        "the client hides its duplicate stars while the remote draws them"
    );
}

#[test]
fn ctrl_c_ends_the_prompt_like_enter() {
    let backend = FakeBackend::new(None, Ok(true));
    let mut controller = controller_with(ssh_connection(None), backend);
    let _ = controller.check_line(1, SUDO_PROMPT, 10);
    let _ = controller.type_at_prompt("secret");
    let actions = controller.type_at_prompt("\u{3}");
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, SavedPasswordPromptAction::TabPrompt(false)))
    );
    assert!(controller.shown().is_none());
}

#[test]
fn the_feedback_switch_turns_the_stars_off() {
    let config = AppConfig {
        password_feedback: false,
        ..AppConfig::default()
    };
    let backend = FakeBackend::new(None, Ok(true));
    let mut controller = PasswordPromptController::new(
        "gpui-1".to_string(),
        7,
        ssh_connection(None),
        backend,
        &config,
    );
    let _ = controller.check_line(1, SUDO_PROMPT, 10);
    let _ = controller.type_at_prompt("abc");
    assert_eq!(
        controller.typed_marks(),
        None,
        "the stars stay hidden while the switch is off"
    );
}

#[test]
fn the_caps_lock_notice_shows_once_per_prompt_and_survives_typing() {
    let backend = FakeBackend::new(None, Ok(true));
    let mut controller = controller_with(ssh_connection(None), backend);
    let now = Instant::now();
    assert!(
        !controller.note_caps_lock(true, now),
        "no prompt waits yet, so there is nothing to warn about"
    );
    let _ = controller.check_line(1, SUDO_PROMPT, 10);
    assert!(controller.note_caps_lock(true, now), "the notice starts");
    assert!(controller.notice_active(now + Duration::from_millis(100)));
    let generation = controller.notice_generation();
    assert!(!controller.note_caps_lock(true, now), "it starts only once");
    let _ = controller.type_at_prompt("a");
    assert!(
        controller.notice_active(now + Duration::from_millis(100)),
        "typing does not cut the words short"
    );
    assert!(controller.expire_notice(generation));
    assert!(!controller.notice_active(now + Duration::from_millis(100)));
    assert!(!controller.expire_notice(generation), "it ends only once");
    assert!(
        controller.caps_lock(),
        "the mark stays while Caps Lock does"
    );
}

#[test]
fn checking_the_same_line_twice_does_not_offer_it_again() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    let mut controller = offer_controller(backend.clone());
    let actions = controller.check_line(1, SUDO_PROMPT, 2000);
    assert!(
        actions.is_empty(),
        "the same prompt under the same feed count changes nothing"
    );
    let _ = backend;
}

#[test]
fn stale_enter_from_before_the_prompts_line_feed_does_not_dismiss_the_offer() {
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    let mut controller = controller_with(ssh_connection(Some("alice")), backend);
    let actions = controller.check_line_with_context(
        1,
        "[sudo: authenticate] Password:",
        &["➜  ~ sudo -i".to_string()],
        100,
    );
    let check_id = actions
        .iter()
        .find_map(|action| match action {
            SavedPasswordPromptAction::LookupSource { check_id, .. } => Some(*check_id),
            _ => None,
        })
        .expect("prompt starts a saved-password lookup");
    // The Enter key that ran `sudo -i` was observed at line_feeds = 0, before
    // the remote echoed `\r\n[sudo: authenticate] Password: ` (line_feeds = 1).
    let stale_actions = controller.type_at_prompt_at("\r", Some(0));
    assert!(
        stale_actions.is_empty(),
        "input queued before the prompt line feed must not cancel the pending lookup"
    );
    let resolved = controller.resolve_source(check_id, Ok(Some(SudoPasswordSource::Sudo)));
    assert!(
        resolved.iter().any(|action| matches!(
            action,
            SavedPasswordPromptAction::Show(Some(SavedPasswordPromptState::Available { .. }))
        )),
        "the saved-password bar still appears after the stale Enter is ignored"
    );
    // Input typed at line_feeds = 1 belongs to the prompt and switches it to manual typing.
    let typed = controller.type_at_prompt_at("x", Some(1));
    assert!(typed.iter().any(|action| matches!(
        action,
        SavedPasswordPromptAction::Show(Some(SavedPasswordPromptState::Manual { typed: 1, .. }))
    )));
}

#[test]
fn an_added_observer_does_not_clobber_the_slots_owner() {
    let alive = Arc::new(AtomicBool::new(true));
    let open = Arc::new(AtomicBool::new(true));
    let path = InputPath::new(
        Arc::clone(&alive),
        Arc::clone(&open),
        Arc::new(|_: &[u8]| Ok(())),
    );
    let primary = Arc::new(Mutex::new(Vec::new()));
    let extra = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&primary);
    path.set_observer(Arc::new(move |bytes: &[u8]| {
        seen.lock()
            .expect("the primary log")
            .extend_from_slice(bytes);
    }));
    let seen = Arc::clone(&extra);
    let added = path.add_observer(Arc::new(move |bytes: &[u8]| {
        seen.lock().expect("the extra log").extend_from_slice(bytes);
    }));
    path.deliver(b"ab", InjectionScope::LocalOnly)
        .expect("the first delivery");
    assert_eq!(&*primary.lock().expect("the primary log"), b"ab");
    assert_eq!(&*extra.lock().expect("the extra log"), b"ab");
    path.remove_observer(added);
    path.deliver(b"c", InjectionScope::LocalOnly)
        .expect("the second delivery");
    assert_eq!(
        &*primary.lock().expect("the primary log"),
        b"abc",
        "the resume controller keeps its observer"
    );
    assert_eq!(&*extra.lock().expect("the extra log"), b"ab");
}

// ---------------------------------------------------------------------------
// The window: overlays, hotkey, badge and broadcast safety
// ---------------------------------------------------------------------------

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

/// Closes a test window when the owning value drops, even on a panic.
struct WindowGuard {
    cx: TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
}

impl WindowGuard {
    fn new(visual: &VisualTestContext) -> Self {
        let handle = gpui_kit::VisualContext::window_handle(visual);
        Self {
            cx: visual.cx.clone(),
            handle,
        }
    }
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        let _ = gpui_kit::AppContext::update_window(&mut self.cx, self.handle, |_, window, _| {
            window.remove_window();
        });
    }
}

struct WindowRoot<T: 'static> {
    root: Entity<T>,
    _guard: WindowGuard,
}

impl<T: 'static> WindowRoot<T> {
    fn new(root: Entity<T>, visual: &VisualTestContext) -> Self {
        Self {
            root,
            _guard: WindowGuard::new(visual),
        }
    }
}

impl<T: 'static> std::ops::Deref for WindowRoot<T> {
    type Target = Entity<T>;

    fn deref(&self) -> &Self::Target {
        &self.root
    }
}

fn open_workspace(
    cx: &mut TestAppContext,
) -> (GpuiRuntime, WindowRoot<Prototype>, &mut VisualTestContext) {
    open_workspace_with(cx, shell())
}

fn open_quiet_workspace(
    cx: &mut TestAppContext,
) -> (GpuiRuntime, WindowRoot<Prototype>, &mut VisualTestContext) {
    let (runtime, root, visual) = open_workspace_with(cx, quiet_child());
    settle_quiet_pty(&root, visual);
    (runtime, root, visual)
}

/// Waits until the quiet child's PTY has stopped repainting.
///
/// On Windows the bundled ConPTY repaints shortly after startup and after the
/// 80ms resize debounce, and a late repaint can move the cursor under a test.
/// Four unchanged 5ms polls and 200ms without a content-version change clear
/// both.
fn settle_quiet_pty(root: &Entity<Prototype>, visual: &mut VisualTestContext) {
    let model = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the quiet tab has a live session")
            .model()
    });
    let mut quiet = 0;
    let mut stable_since = Instant::now();
    for _ in 0..400 {
        let version = model.content_version();
        std::thread::sleep(Duration::from_millis(5));
        visual.run_until_parked();
        if model.content_version() == version {
            quiet += 1;
        } else {
            quiet = 0;
            stable_since = Instant::now();
        }
        if quiet >= QUIET_PTY_CHECKS && stable_since.elapsed() >= Duration::from_millis(200) {
            return;
        }
    }
    panic!("the quiet PTY never stopped repainting");
}

fn open_workspace_with(
    cx: &mut TestAppContext,
    command: CommandSpec,
) -> (GpuiRuntime, WindowRoot<Prototype>, &mut VisualTestContext) {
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
        make_workspace_with(&runtime, events, command, AppConfig::default(), cx)
    });
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx));
    });
    render(visual);
    (runtime, WindowRoot::new(root, &*visual), visual)
}

fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
}

fn click(visual: &mut VisualTestContext, selector: &'static str) -> bool {
    render(visual);
    let Some(bounds) = visual.debug_bounds(selector) else {
        return false;
    };
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.run_until_parked();
    render(visual);
    true
}

fn session_tab_id(root: &Entity<Prototype>, visual: &mut VisualTestContext) -> (String, u32) {
    visual.update(|_, cx| {
        let tab = root.read(cx).tabs.get(1).expect("the first tab opened");
        let binding = tab.binding.as_ref().expect("the tab has a binding");
        (
            binding.tab_id().to_string(),
            binding.scoped_state().session_nonce(),
        )
    })
}

/// Replaces a tab's controller with one that asks the fake backend.
///
/// The connection names a saved profile on SSH, which is what a real SSH tab
/// has; the session underneath stays the local shell the harness opened, so
/// the overlays have a real cursor cell to draw on.
fn install_fake_prompt(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
    backend: Arc<FakeBackend>,
    connection: PromptConnection,
    config: &AppConfig,
    line: Option<&str>,
) {
    let tab_id = 1;
    let binding = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.clone())
            .expect("the tab has a binding")
    });
    let session_nonce = binding.scoped_state().session_nonce();
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let mut controller = attach_password_prompt_with_backend(
                AttachOptions {
                    tab: tab_id,
                    binding: &binding,
                    connection: Some(connection),
                    session_nonce,
                    config,
                },
                backend,
                cx,
            );
            let actions = line.map(|line| controller.check_line(1, line, prompt_now_ms()));
            if let Some(tab) = workspace.tabs.get_mut(tab_id) {
                tab.password_prompt = controller;
            }
            if let Some(actions) = actions {
                workspace.dispatch_password_prompt_actions(tab_id, actions, cx);
            }
        });
    });
    visual.run_until_parked();
}

fn prompt_now_ms() -> u64 {
    u64::try_from(now_unix_ms()).unwrap_or(0)
}

fn tab_password_prompt(tab: &WindowTab) -> Option<SavedPasswordPromptState> {
    tab.password_prompt.shown().cloned()
}

fn shown_prompt(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
) -> Option<SavedPasswordPromptState> {
    visual.update(|_, cx| root.read(cx).tabs.get(1).and_then(tab_password_prompt))
}

fn check_prompt_again(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
    line_feeds: u64,
    line: &str,
) {
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let actions = {
                let tab = workspace.tabs.get_mut(1).expect("the first tab opened");
                tab.password_prompt
                    .check_line(line_feeds, line, prompt_now_ms())
            };
            workspace.dispatch_password_prompt_actions(1, actions, cx);
        });
    });
}

fn press(visual: &mut VisualTestContext, keys: &str) {
    render(visual);
    visual.simulate_keystrokes(keys);
    visual.run_until_parked();
    render(visual);
}

/// The chord the shared keymap binds to `action`, named the way GPUI parses it.
fn default_chord(action: KeymapActionId) -> String {
    let bindings = resolve_effective_keymap(&default_keymap_config(), cfg!(target_os = "macos"));
    let chord = bindings[&action]
        .as_ref()
        .expect("the shared keymap binds this action")[0]
        .clone();
    chord
        .replace(
            "mod+",
            if cfg!(target_os = "macos") {
                "cmd-"
            } else {
                "ctrl-"
            },
        )
        .replace('+', "-")
}

fn wait_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        visual.run_until_parked();
        render(visual);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui_kit::test]
fn the_available_bar_fills_through_the_command_backend(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    install_fake_prompt(
        &root,
        visual,
        Arc::clone(&backend),
        ssh_connection(Some("alice")),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    wait_until(visual, "the saved-password bar", |visual| {
        shown_prompt(&root, visual).is_some()
    });
    render(visual);
    assert!(
        visual.debug_bounds(BAR_ID).is_some(),
        "the bar offers the saved password"
    );
    assert!(
        matches!(
            shown_prompt(&root, visual),
            Some(SavedPasswordPromptState::Available { .. })
        ),
        "the lookup answer offers the password"
    );
    for id in [FILL_ID, DISMISS_ID] {
        let bounds = visual.debug_bounds(id).expect("the action is visible");
        assert!(bounds.size.height >= gpui_kit::px(28.0));
    }
    assert!(click(visual, FILL_ID), "the fill button is on screen");
    let (expected_tab_id, expected_nonce) = session_tab_id(&root, visual);
    let writes = backend.writes();
    assert_eq!(writes.len(), 1, "the fill reaches the backend once");
    assert_eq!(writes[0].tab_id, expected_tab_id);
    assert_eq!(writes[0].session_nonce, expected_nonce);
    assert_eq!(writes[0].prompt, SUDO_PROMPT);
    assert_eq!(writes[0].profile_id.as_deref(), Some("p1"));
    render(visual);
    assert!(
        visual.debug_bounds(BAR_ID).is_none(),
        "the bar clears once the password is on its way"
    );
}

#[gpui_kit::test]
fn the_fill_shortcut_writes_the_saved_password(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(Some(SudoPasswordSource::Login), Ok(true));
    install_fake_prompt(
        &root,
        visual,
        Arc::clone(&backend),
        ssh_connection(Some("alice")),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    wait_until(visual, "the saved-password bar", |visual| {
        shown_prompt(&root, visual).is_some()
    });
    let chord = default_chord(KeymapActionId::TerminalFillSavedPassword);
    press(visual, &chord);
    visual.run_until_parked();
    let writes = backend.writes();
    assert_eq!(writes.len(), 1, "the chord sends the saved password");
    assert_eq!(writes[0].prompt, SUDO_PROMPT);
    render(visual);
    assert!(visual.debug_bounds(BAR_ID).is_none());
}

#[gpui_kit::test]
fn the_fill_shortcut_is_declined_outside_a_password_prompt(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            assert!(!workspace.fill_saved_password(workspace.tabs.active_id(), cx));
        });
    });
}

#[gpui_kit::test]
fn the_fill_shortcut_is_a_no_op_while_the_prompt_waits_for_typing(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(None, Ok(true));
    install_fake_prompt(
        &root,
        visual,
        Arc::clone(&backend),
        ssh_connection(None),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    type_into_session(&root, visual, b"ab");
    assert_eq!(
        visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(1)
                .and_then(|tab| tab.password_prompt.typed_marks())
        }),
        Some(2),
        "two characters are typed at the prompt"
    );
    let session = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the tab session is live")
    });
    let sent = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&sent);
    let observer = Arc::new(move |bytes: &[u8]| {
        recorded
            .lock()
            .expect("the recorded input")
            .extend_from_slice(bytes);
    });
    let observer_id = session.add_input_observer(observer);
    press(
        visual,
        &default_chord(KeymapActionId::TerminalFillSavedPassword),
    );
    assert!(
        sent.lock().expect("the recorded input").is_empty(),
        "the chord is not sent to the shell at a password prompt"
    );
    assert!(backend.writes().is_empty(), "no saved password was offered");
    assert_eq!(
        visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(1)
                .and_then(|tab| tab.password_prompt.typed_marks())
        }),
        Some(2),
        "the typed password and its stars are left alone"
    );
    assert!(
        matches!(
            shown_prompt(&root, visual),
            Some(SavedPasswordPromptState::Manual { .. })
        ),
        "the prompt still waits for the user to type"
    );
    session.remove_input_observer(observer_id);
}

#[gpui_kit::test]
fn a_password_the_backend_did_not_send_raises_a_destructive_toast(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(false));
    install_fake_prompt(
        &root,
        visual,
        Arc::clone(&backend),
        ssh_connection(Some("alice")),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    wait_until(visual, "the saved-password bar", |visual| {
        shown_prompt(&root, visual).is_some()
    });
    press(
        visual,
        &default_chord(KeymapActionId::TerminalFillSavedPassword),
    );
    wait_until(visual, "the not-sent toast", |visual| {
        visual.debug_bounds("toast-viewport").is_some()
    });
}

#[gpui_kit::test]
fn a_refused_password_shows_the_rejected_bar_without_a_fill_button(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(Some(SudoPasswordSource::Sudo), Ok(true));
    install_fake_prompt(
        &root,
        visual,
        Arc::clone(&backend),
        ssh_connection(Some("alice")),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    wait_until(visual, "the saved-password bar", |visual| {
        shown_prompt(&root, visual).is_some()
    });
    assert!(click(visual, FILL_ID));
    check_prompt_again(&root, visual, 2, SUDO_PROMPT);
    render(visual);
    assert!(
        matches!(
            shown_prompt(&root, visual),
            Some(SavedPasswordPromptState::Rejected { .. })
        ),
        "the same prompt inside the window is a refusal"
    );
    assert!(visual.debug_bounds(BAR_ID).is_some());
    assert!(
        visual.debug_bounds(FILL_ID).is_none(),
        "a refused password is not offered again"
    );
    assert_eq!(backend.writes().len(), 1);
    assert!(click(visual, DISMISS_ID), "the bar can be dismissed");
    render(visual);
    assert!(visual.debug_bounds(BAR_ID).is_none());
    assert!(
        matches!(
            shown_prompt(&root, visual),
            Some(SavedPasswordPromptState::Manual { .. })
        ),
        "dismissing leaves the user to type at the prompt"
    );
}

#[gpui_kit::test]
fn typing_at_the_prompt_draws_stars_and_ctrl_u_clears_them(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(None, Ok(true));
    install_fake_prompt(
        &root,
        visual,
        backend,
        ssh_connection(None),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    render(visual);
    assert!(
        visual.debug_bounds("password-feedback-overlay").is_some()
            || visual
                .debug_bounds("password-feedback-overlay-floating")
                .is_some(),
        "the cursor overlay draws beside the prompt"
    );
    assert!(
        visual.debug_bounds("password-feedback-key").is_some(),
        "Caps Lock is off, so the key icon shows"
    );
    assert!(
        visual.debug_bounds("password-feedback-text").is_none(),
        "nothing is typed yet"
    );
    type_into_session(&root, visual, b"ab");
    assert_eq!(
        visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(1)
                .and_then(|tab| tab.password_prompt.typed_marks())
        }),
        Some(2),
        "the observer counts the two characters"
    );
    render(visual);
    assert!(visual.debug_bounds("password-feedback-text").is_some());
    type_into_session(&root, visual, b"\x15");
    assert_eq!(
        visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .get(1)
                .and_then(|tab| tab.password_prompt.typed_marks())
        }),
        Some(0),
        "Ctrl+U clears the line"
    );
    render(visual);
    assert!(visual.debug_bounds("password-feedback-text").is_none());
}

#[gpui_kit::test]
fn remote_mask_stars_keep_the_key_beside_the_live_cursor(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_quiet_workspace(cx);
    let backend = FakeBackend::new(None, Ok(true));
    install_fake_prompt(
        &root,
        visual,
        backend,
        ssh_connection(Some("alice")),
        &AppConfig::default(),
        Some(SUDO_PROMPT),
    );
    type_into_session(&root, visual, b"x");
    render(visual);
    assert!(
        visual.debug_bounds("password-feedback-text").is_some(),
        "typing draws the client stars before the remote masks them"
    );

    write_remote_output(&root, visual, b"***");
    check_prompt_again(&root, visual, 1, "[sudo] password for alice: ***");
    render(visual);
    let before = visual
        .debug_bounds("password-feedback-key")
        .expect("the key icon stays beside the remote-masked prompt");
    assert!(
        visual.debug_bounds("password-feedback-text").is_none(),
        "the client does not draw a second set of stars"
    );

    write_remote_output(&root, visual, b"*");
    render(visual);
    let after = visual
        .debug_bounds("password-feedback-key")
        .expect("the key icon still marks the prompt");
    assert!(
        after.origin.x > before.origin.x,
        "the key icon follows the cursor column the remote star advances"
    );
}

#[gpui_kit::test]
fn the_feedback_switch_hides_the_stars(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    let backend = FakeBackend::new(None, Ok(true));
    let config = AppConfig {
        password_feedback: false,
        ..AppConfig::default()
    };
    install_fake_prompt(
        &root,
        visual,
        backend,
        ssh_connection(None),
        &config,
        Some(SUDO_PROMPT),
    );
    type_into_session(&root, visual, b"ab");
    render(visual);
    assert!(
        visual.debug_bounds("password-feedback-text").is_none(),
        "the stars stay hidden while the switch is off"
    );
    assert!(
        visual.debug_bounds("password-feedback-key").is_some(),
        "the key still marks the prompt"
    );
}

/// A bare surface that draws one feedback overlay, so its exact visibility
/// rules can be checked without a term session's Caps Lock state.
struct FeedbackProbe {
    cursor: CursorCellBox,
    layout: FeedbackLayout,
    caps_lock: bool,
}

impl gpui_kit::Render for FeedbackProbe {
    fn render(
        &mut self,
        _window: &mut gpui_kit::Window,
        _cx: &mut gpui_kit::Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        div()
            .relative()
            .size_full()
            .child(super::overlay::feedback_overlay(
                self.cursor,
                &self.layout,
                self.caps_lock,
                crate::app_window::theme::default_theme().ui,
            ))
    }
}

fn probe_bounds(cx: &mut TestAppContext, layout: FeedbackLayout, caps_lock: bool) -> (bool, bool) {
    let cursor = box_at(24, 360.0);
    let (root, visual) = cx.add_window_view(|_, _| FeedbackProbe {
        cursor,
        layout,
        caps_lock,
    });
    let _root = WindowRoot::new(root, &*visual);
    visual.update(|window, cx| window.render_frame(cx));
    (
        visual.debug_bounds("password-feedback-caps-lock").is_some()
            || visual.debug_bounds("password-feedback-key").is_some(),
        visual.debug_bounds("password-feedback-text").is_some(),
    )
}

#[gpui_kit::test]
fn the_overlay_spells_out_caps_lock_and_hides_the_stars_when_asked(cx: &mut TestAppContext) {
    let cursor = box_at(24, 360.0);
    let notice = feedback_layout(cursor, Some(2), Some("Caps Lock is on"));
    let (_, text) = probe_bounds(cx, notice, true);
    assert!(text, "the words that Caps Lock is on show with the mark");

    let stars = feedback_layout(cursor, Some(2), None);
    let (_, text) = probe_bounds(cx, stars, false);
    assert!(text, "a star per typed character shows");

    let hidden = feedback_layout(cursor, None, None);
    let (_, text) = probe_bounds(cx, hidden, false);
    assert!(!text, "the switch off leaves only the key");
}

#[gpui_kit::test]
fn the_overlay_mark_follows_caps_lock(cx: &mut TestAppContext) {
    let cursor = box_at(24, 360.0);
    let on = feedback_layout(cursor, Some(0), Some("Caps Lock is on"));
    let (mark, _) = probe_bounds(cx, on, true);
    assert!(mark, "the Caps Lock mark replaces the key");
}

#[gpui_kit::test]
fn a_password_prompt_stops_a_live_broadcast(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.new_tab(window, cx);
            workspace.select_tab(1, window, cx);
        });
    });
    render(visual);
    // The panel lists the second tab; the first one is the live source.
    press(visual, &default_chord(KeymapActionId::BroadcastTogglePanel));
    assert!(
        visual.debug_bounds(BROADCAST_PANEL_ID).is_some(),
        "the shortcut opens the broadcast panel"
    );
    let target = format!(
        "{BROADCAST_TARGET_PREFIX}{}",
        session_tab_id_of(&root, visual, 2)
    );
    let selector: &'static str = Box::leak(target.into_boxed_str());
    assert!(click(visual, selector), "the second tab is a target");
    assert!(click(visual, BROADCAST_MODE_LIVE_ID));
    assert!(click(visual, BROADCAST_START_LIVE_ID));
    assert!(click(visual, BROADCAST_DIALOG_CONFIRM_ID));
    wait_until(visual, "the live broadcast", |visual| {
        live_state(&root, visual) == LiveBroadcastState::Active
    });
    assert!(
        visual.debug_bounds(BROADCAST_CONTROLS_ID).is_some(),
        "the source pane shows the live banner"
    );

    // A password prompt under the source's cursor stops the broadcast before
    // the user types, so no keystroke can reach the targets.
    install_fake_prompt(
        &root,
        visual,
        FakeBackend::new(None, Ok(true)),
        ssh_connection(None),
        &AppConfig::default(),
        None,
    );
    check_prompt_again(&root, visual, 1, SUDO_PROMPT);
    wait_until(visual, "the broadcast to stop", |visual| {
        live_state(&root, visual) == LiveBroadcastState::Idle
    });
    assert!(
        visual.debug_bounds(BROADCAST_CONTROLS_ID).is_none(),
        "the live banner goes away with the broadcast"
    );
    assert!(visual.debug_bounds(BROADCAST_PAUSE_ID).is_none());
}

fn session_tab_id_of(
    root: &Entity<Prototype>,
    visual: &mut VisualTestContext,
    id: usize,
) -> String {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(id)
            .and_then(|tab| tab.binding.as_ref())
            .map_or_else(String::new, |binding| binding.tab_id().to_string())
    })
}

fn live_state(root: &Entity<Prototype>, visual: &mut VisualTestContext) -> LiveBroadcastState {
    visual.update(|_, cx| {
        root.read(cx)
            .ui
            .broadcast
            .manager
            .read(cx)
            .live_state_for_test()
    })
}

fn type_into_session(root: &Entity<Prototype>, visual: &mut VisualTestContext, bytes: &[u8]) {
    visual.update(|_, cx| {
        let session = root
            .read(cx)
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the tab session is live");
        session
            .inject(InjectionPayload::RawBytes(bytes), InjectionScope::LocalOnly)
            .expect("the session takes the typing");
    });
    visual.run_until_parked();
}

fn write_remote_output(root: &Entity<Prototype>, visual: &mut VisualTestContext, bytes: &[u8]) {
    visual.update(|_, cx| {
        let session = root
            .read(cx)
            .tabs
            .get(1)
            .and_then(|tab| tab.binding.as_ref())
            .and_then(|binding| binding.session())
            .expect("the tab session is live");
        session.model().write(bytes);
    });
    visual.run_until_parked();
}

#[gpui_kit::test]
fn live_backend_resolves_prompt_from_gpui_executor(cx: &mut TestAppContext) {
    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "GPUI foreground tests run without an entered Tokio runtime"
    );
    let mut runtime = test_runtime_with_secrets(SecretStoreState::with_keyring_available(false));
    let services = Arc::clone(&runtime.services);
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
    let root = WindowRoot::new(root, &*visual);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx));
    });
    render(visual);

    let tab_id = 1;
    let binding = visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.binding.clone())
            .expect("the tab has a binding")
    });
    let session_nonce = binding.scoped_state().session_nonce();
    let connection = PromptConnection {
        kind: PromptConnectionKind::Ssh,
        username: Some("stone".to_string()),
        profile_id: None,
        profile_name: Some("stone@prod".to_string()),
        login_script: None,
    };
    visual.update(|_, cx| {
        root.update(cx, |workspace, cx| {
            let mut controller = attach_password_prompt(
                AttachOptions {
                    tab: tab_id,
                    binding: &binding,
                    connection: Some(connection),
                    session_nonce,
                    config: &AppConfig::default(),
                },
                Arc::clone(&services),
                cx,
            );
            let actions = controller.check_line_with_context(
                1,
                "[sudo] password for stone: ",
                &["stone@host:~$ sudo -i".to_string()],
                prompt_now_ms(),
            );
            if let Some(tab) = workspace.tabs.get_mut(tab_id) {
                tab.password_prompt = controller;
            }
            workspace.dispatch_password_prompt_actions(tab_id, actions, cx);
        });
    });

    // Reaching a shown state proves `LiveSudoPasswordBackend::lookup_source`
    // ran on the app's Tokio runtime and resolved back into GPUI instead of
    // panicking on `tokio::task::spawn_blocking` outside a Tokio context.
    wait_until(visual, "live backend prompt resolution", |visual| {
        shown_prompt(&root, visual).is_some()
    });
}

#[gpui_kit::test]
fn live_backend_write_runs_on_app_runtime_from_gpui_executor(cx: &mut TestAppContext) {
    assert!(
        tokio::runtime::Handle::try_current().is_err(),
        "GPUI foreground tests run without an entered Tokio runtime"
    );
    let runtime = test_runtime_with_secrets(SecretStoreState::with_keyring_available(false));
    let backend = LiveSudoPasswordBackend::new(Arc::clone(&runtime.services));
    let outcome: Arc<Mutex<Option<Result<bool, String>>>> = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&outcome);
    cx.executor().allow_parking();
    cx.spawn(async move |_| {
        let result = backend
            .write_saved_password(SavedPasswordWrite {
                tab_id: "missing-tab".to_string(),
                session_nonce: 1,
                profile_id: None,
                profile_name: Some("stone@prod".to_string()),
                prompt: "[sudo] password for stone:".to_string(),
            })
            .await;
        *slot.lock().expect("store write result") = Some(result);
    })
    .detach();

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        cx.run_until_parked();
        if let Some(result) = outcome.lock().expect("read write result").clone() {
            assert!(
                result.is_err(),
                "a missing session returns a normal backend error instead of panicking: {result:?}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "live write_saved_password never completed on the app runtime"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
