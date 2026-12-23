//! Window tests for the proxy-command dialog and the queues behind it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config_state::ConfigState;
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::saved_connections_tests::ensure_storage;
use crate::terminal_demo::window::split_session_tests::{
    make_workspace_with, make_workspace_with_config_state,
};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext, point, px};
use rusqlite::OptionalExtension;
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::events::proxy::{ProxyCommandPrompt, ProxyEvent};
use tterm_core::events::ssh::SshEvent;
use tterm_core::events::terminal::TerminalEvent;
use tterm_core::prompts::{
    PromptId, PromptKind, PromptOptions, PromptOutcome, PromptReply, PromptRequest, PromptWait,
};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config as TerminalConfig, Terminal};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use super::super::proxy_command::{
    PROXY_COMMAND_ALLOW_ID, PROXY_COMMAND_DENY_ID, PROXY_COMMAND_DIALOG_ID,
    PROXY_COMMAND_OVERLAY_ID, PROXY_COMMAND_TEXT_ID,
};
use super::{auth_prompt, host_key_prompt};

/// The command a test's question would run. Each test uses its own, so the
/// shared trusted-command store cannot answer another test's question.
fn command_for(request_id: &str) -> String {
    format!("cloudflared access ssh --hostname %h {request_id}")
}

/// Where the spawned waiter leaves its outcome, so a window test can read it
/// without owning a second async executor.
pub(super) type Answer = Arc<Mutex<Option<Result<PromptOutcome, String>>>>;

pub(super) struct Harness<'a> {
    pub(super) runtime: GpuiRuntime,
    pub(super) root: Entity<Prototype>,
    pub(super) visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

pub(super) fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    open(cx, test_runtime())
}

pub(super) fn open<'a>(cx: &'a mut TestAppContext, mut runtime: GpuiRuntime) -> Harness<'a> {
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
        make_workspace_with(
            &runtime,
            events,
            CommandSpec::Shell,
            AppConfig::default(),
            cx,
        )
    });
    Harness {
        runtime,
        root,
        visual,
    }
}

/// Opens the workspace with a configuration entity the test controls.
pub(super) fn open_with_config<'a>(
    cx: &'a mut TestAppContext,
    mut runtime: GpuiRuntime,
    config: Entity<ConfigState>,
) -> Harness<'a> {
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
        make_workspace_with_config_state(&runtime, events, CommandSpec::Shell, config, cx)
    });
    Harness {
        runtime,
        root,
        visual,
    }
}

pub(super) fn render(visual: &mut VisualTestContext) {
    visual.update(|window, cx| {
        window.render_frame(cx);
    });
}

pub(super) fn click(visual: &mut VisualTestContext, selector: &'static str) {
    render(visual);
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, gpui_kit::MouseButton::Left, Modifiers::default());
    visual.simulate_mouse_up(center, gpui_kit::MouseButton::Left, Modifiers::default());
    visual.run_until_parked();
}

pub(super) fn pump_until(
    visual: &mut VisualTestContext,
    what: &str,
    mut condition: impl FnMut(&mut VisualTestContext) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        visual.run_until_parked();
        if condition(visual) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Registers a proxy question the way a connection does, before the window
/// gets a chance to answer it.
fn request_proxy_prompt(runtime: &GpuiRuntime, request_id: &str) -> PromptWait {
    let prompts = &runtime.services.shared.prompts;
    let owner = prompts
        .register_owner(None)
        .expect("the test broker mints an owner");
    prompts
        .begin(
            PromptRequest {
                id: PromptId(request_id.to_string()),
                kind: PromptKind::ProxyCommand,
                event: AppEvent::Proxy(ProxyEvent::CommandPrompt(ProxyCommandPrompt {
                    request_id: request_id.to_string(),
                    proxy_name: "corp-gateway".to_string(),
                    command: command_for(request_id),
                })),
                expired_event: Some(AppEvent::Proxy(ProxyEvent::CommandPromptExpired(
                    request_id.to_string(),
                ))),
            },
            PromptOptions {
                owner,
                timeout: Duration::from_secs(120),
            },
        )
        .expect("the test broker registers the question")
}

pub(super) fn answer_probe(runtime: &GpuiRuntime, wait: PromptWait) -> Answer {
    let answer = Answer::default();
    let target = Arc::clone(&answer);
    runtime.services.shared.runtime.spawn(async move {
        let outcome = wait.wait().await;
        if let Ok(mut target) = target.lock() {
            *target = Some(outcome);
        }
    });
    answer
}

pub(super) fn wait_for_answer(
    visual: &mut VisualTestContext,
    answer: &Answer,
) -> Result<PromptOutcome, String> {
    pump_until(visual, "the proxy answer", |_| {
        answer.lock().is_ok_and(|answer| answer.is_some())
    });
    answer
        .lock()
        .ok()
        .and_then(|mut answer| answer.take())
        .expect("the answer was recorded")
}

/// The key the trusted-command store keeps for a command, derived here the
/// way the core derives it.
fn command_hash(command: &str) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;
    Sha256::digest(command.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

fn trusted_command(command: &str) -> bool {
    tterm_core::db::read(|connection| {
        connection
            .query_row(
                "SELECT 1 FROM trusted_proxy_commands WHERE command_sha256 = ?1",
                [command_hash(command)],
                |_| Ok(()),
            )
            .optional()
            .map(|row| row.is_some())
            .map_err(|error| format!("the trusted proxy commands cannot be read: {error}"))
    })
    .expect("the isolated database opens")
}

fn open_dialog(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    pump_until(visual, "the proxy command question", |visual| {
        visual.update(|_, cx| root.read(cx).ssh_prompts.proxy_prompt().is_some())
    });
    render(visual);
    assert!(
        visual.debug_bounds(PROXY_COMMAND_DIALOG_ID).is_some(),
        "the question shows its dialog"
    );
    assert!(
        visual.debug_bounds(PROXY_COMMAND_TEXT_ID).is_some(),
        "the dialog shows the command it would run"
    );
}

fn dialog_open(visual: &mut VisualTestContext) -> bool {
    visual.debug_bounds(PROXY_COMMAND_DIALOG_ID).is_some()
}

fn question(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Option<String> {
    visual.update(|_, cx| {
        root.read(cx)
            .ssh_prompts
            .proxy_prompt()
            .map(|prompt| prompt.request_id.clone())
    })
}

fn modal_focus(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> (bool, bool) {
    render(visual);
    visual.update(|window, cx| {
        let modal = &root.read(cx).ssh_prompts.modal;
        (
            modal.deny.is_focused(window),
            modal.allow.is_focused(window),
        )
    })
}

pub(super) fn probe_view(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    bytes: Rc<RefCell<Vec<u8>>>,
) -> Entity<TerminalView> {
    let model = Arc::new(Terminal::new(
        TerminalConfig::default(),
        GridSize::new(80, 24),
        CellSize::new(8, 16),
    ));
    let input = Rc::new(move |data: &[u8]| {
        bytes.borrow_mut().extend_from_slice(data);
    });
    let view = visual.update(|_, cx| {
        cx.new(|cx| {
            TerminalView::new(
                cx,
                model,
                TerminalViewConfig {
                    input: Some(input),
                    ..TerminalViewConfig::default()
                },
            )
        })
    });
    visual.update(|_, cx| {
        root.update(cx, |prototype, _| {
            let id = prototype.tabs.active_id();
            if let Some(tab) = prototype.tabs.get_mut(id) {
                tab.view = view.clone();
            }
        });
    });
    view
}

pub(super) fn workbench_focus(visual: &mut VisualTestContext, view: &Entity<TerminalView>) {
    visual.update(|window, cx| {
        view.read(cx).focus_handle().focus(window, cx);
    });
}

pub(super) fn active_binding(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
) -> Rc<TabBinding> {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .clone()
            .expect("the tab has a live session")
    })
}

#[gpui_kit::test]
fn escape_refuses_the_question_and_keeps_the_command_untrusted(cx: &mut TestAppContext) {
    let harness = harness(cx);
    ensure_storage();
    let answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-escape"),
    );
    open_dialog(harness.visual, &harness.root);

    harness.visual.simulate_keystrokes("escape");
    let outcome = wait_for_answer(harness.visual, &answer);

    assert_eq!(
        outcome,
        Ok(PromptOutcome::Answered(PromptReply::ProxyCommand(false))),
        "Escape refuses the command"
    );
    assert!(
        !trusted_command(&command_for("hash-escape")),
        "a refused command must not be remembered as allowed"
    );
    assert_eq!(question(harness.visual, &harness.root), None);
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the answered dialog is gone");
}

#[gpui_kit::test]
fn allow_and_connect_answers_the_waiter_and_stores_the_approval(cx: &mut TestAppContext) {
    let harness = harness(cx);
    ensure_storage();
    let answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-allow"),
    );
    open_dialog(harness.visual, &harness.root);

    click(harness.visual, PROXY_COMMAND_ALLOW_ID);
    let outcome = wait_for_answer(harness.visual, &answer);

    assert_eq!(
        outcome,
        Ok(PromptOutcome::Answered(PromptReply::ProxyCommand(true))),
        "the allowed command releases the connection"
    );
    pump_until(harness.visual, "the stored approval", |_| {
        trusted_command(&command_for("hash-allow"))
    });
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the allowed dialog is gone");
}

#[gpui_kit::test]
fn tab_and_shift_tab_cycle_the_dialog_and_enter_operates_the_focused_button(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx);
    ensure_storage();
    let answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-tab"),
    );
    open_dialog(harness.visual, &harness.root);

    assert_eq!(
        modal_focus(harness.visual, &harness.root),
        (true, false),
        "the safe answer starts focused"
    );
    harness.visual.simulate_keystrokes("tab");
    assert_eq!(
        modal_focus(harness.visual, &harness.root),
        (false, true),
        "Tab reaches the allow button"
    );
    harness.visual.simulate_keystrokes("shift-tab");
    assert_eq!(
        modal_focus(harness.visual, &harness.root),
        (true, false),
        "Shift+Tab comes back to the deny button"
    );
    harness.visual.simulate_keystrokes("tab");
    assert_eq!(
        modal_focus(harness.visual, &harness.root),
        (false, true),
        "the cycle stays inside the dialog"
    );

    harness.visual.simulate_keystrokes("enter");
    let outcome = wait_for_answer(harness.visual, &answer);
    assert_eq!(
        outcome,
        Ok(PromptOutcome::Answered(PromptReply::ProxyCommand(true))),
        "Enter operates the focused allow button"
    );
    pump_until(harness.visual, "the stored approval", |_| {
        trusted_command(&command_for("hash-tab"))
    });
}

#[gpui_kit::test]
fn an_expiry_dismisses_the_dialog_and_gives_the_workspace_its_focus_back(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view(harness.visual, &harness.root, Rc::clone(&bytes));
    workbench_focus(harness.visual, &probe);
    let _answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-expired"),
    );
    open_dialog(harness.visual, &harness.root);
    assert!(
        !harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "the dialog took the keyboard from the workspace"
    );

    harness
        .runtime
        .services
        .shared
        .events
        .emit(AppEvent::Proxy(ProxyEvent::CommandPromptExpired(
            "hash-expired".to_string(),
        )))
        .expect("the expiry is delivered");
    pump_until(harness.visual, "the expired question", |visual| {
        visual.update(|_, cx| harness.root.read(cx).ssh_prompts.proxy_prompt().is_none())
    });
    let restored = modal_focus(harness.visual, &harness.root);
    assert_eq!(restored, (false, false), "no dialog control keeps focus");
    render(harness.visual);
    assert!(
        !dialog_open(harness.visual),
        "the expired question is dismissed"
    );
    assert!(
        harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "the workspace gets its focus back"
    );
}

#[gpui_kit::test]
fn a_question_the_broker_waited_on_before_the_window_opens_is_shown_at_once(
    cx: &mut TestAppContext,
) {
    let runtime = test_runtime();
    ensure_storage();
    let answer = answer_probe(&runtime, request_proxy_prompt(&runtime, "hash-pending"));
    let harness = open(cx, runtime);

    // The window has not pumped its event loop yet, so the dialog can only
    // come from the broker's pending questions.
    render(harness.visual);
    assert!(
        dialog_open(harness.visual),
        "a question asked before the window mounted still shows"
    );
    assert_eq!(
        question(harness.visual, &harness.root).as_deref(),
        Some("hash-pending")
    );

    // The event the broker emitted while opening arrives later and adds the
    // same question only once.
    harness.visual.run_until_parked();
    render(harness.visual);
    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::ProxyCommand(false)))
    );
    render(harness.visual);
    assert!(
        !dialog_open(harness.visual),
        "answering the hydrated question must not reveal a duplicate"
    );
}

#[gpui_kit::test]
fn no_key_reaches_the_terminal_while_the_question_is_open(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view(harness.visual, &harness.root, Rc::clone(&bytes));
    workbench_focus(harness.visual, &probe);
    let _answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-keys"),
    );
    open_dialog(harness.visual, &harness.root);

    // Even if focus escaped the dialog, the modal still owns the keyboard.
    workbench_focus(harness.visual, &probe);
    for key in ["a", "b", "c"] {
        harness.visual.simulate_keystrokes(key);
    }
    assert!(
        bytes.borrow().is_empty(),
        "the dialog must consume keys instead of writing them to the PTY: {:?}",
        bytes.borrow()
    );

    harness.visual.simulate_keystrokes("escape");
    pump_until(harness.visual, "the refused question", |visual| {
        visual.update(|_, cx| harness.root.read(cx).ssh_prompts.proxy_prompt().is_none())
    });
    workbench_focus(harness.visual, &probe);
    harness.visual.simulate_keystrokes("a");
    assert_eq!(
        bytes.borrow().as_slice(),
        b"a",
        "the same key reaches the PTY once the question is answered"
    );
}

#[gpui_kit::test]
fn clicking_the_scrim_keeps_the_question_open(cx: &mut TestAppContext) {
    let harness = harness(cx);
    ensure_storage();
    let answer = answer_probe(
        &harness.runtime,
        request_proxy_prompt(&harness.runtime, "hash-scrim"),
    );
    open_dialog(harness.visual, &harness.root);
    let bounds = harness
        .visual
        .debug_bounds(PROXY_COMMAND_OVERLAY_ID)
        .expect("the scrim covers the window");
    let corner = bounds.origin + point(px(8.0), px(8.0));

    harness
        .visual
        .simulate_mouse_down(corner, gpui_kit::MouseButton::Left, Modifiers::default());
    harness
        .visual
        .simulate_mouse_up(corner, gpui_kit::MouseButton::Left, Modifiers::default());
    harness.visual.run_until_parked();
    render(harness.visual);

    assert!(
        dialog_open(harness.visual),
        "clicking outside the card must not answer the question"
    );
    assert_eq!(
        question(harness.visual, &harness.root).as_deref(),
        Some("hash-scrim")
    );

    click(harness.visual, PROXY_COMMAND_DENY_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::ProxyCommand(false)))
    );
}

#[gpui_kit::test]
fn a_session_exit_drops_the_questions_the_tab_asked(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = active_binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let services = harness.runtime.services.clone();

    harness.visual.update(|_, cx| {
        harness.root.update(cx, |prototype, cx| {
            prototype.dispatch_tab_event(
                &binding,
                AppEvent::Ssh(SshEvent::HostKeyPrompt {
                    tab_id: tab_id.clone(),
                    payload: host_key_prompt("host-exit"),
                }),
                &services,
                cx,
            );
            assert_eq!(
                prototype
                    .ssh_prompts
                    .active_host_key(&tab_id)
                    .map(|prompt| prompt.request_id.as_str()),
                Some("host-exit"),
                "the question waits on the tab that asked"
            );
            prototype.dispatch_tab_event(
                &binding,
                AppEvent::Ssh(SshEvent::AuthPrompt {
                    tab_id: tab_id.clone(),
                    payload: auth_prompt("auth-exit"),
                }),
                &services,
                cx,
            );
            assert_eq!(
                prototype
                    .ssh_prompts
                    .active_auth(&tab_id)
                    .map(|prompt| prompt.request_id.as_str()),
                Some("auth-exit"),
                "the authentication question is queued for the same tab"
            );
        });
    });

    harness.visual.update(|_, cx| {
        harness.root.update(cx, |prototype, cx| {
            prototype.dispatch_tab_event(
                &binding,
                AppEvent::Terminal(TerminalEvent::Exit {
                    tab_id: tab_id.clone(),
                    reason: None,
                }),
                &services,
                cx,
            );
            assert!(
                prototype.ssh_prompts.active_host_key(&tab_id).is_none(),
                "a session that ended cannot still be waiting on a host key"
            );
            assert!(
                prototype.ssh_prompts.active_auth(&tab_id).is_none(),
                "a session that ended cannot still be waiting on a password"
            );
        });
    });
}
