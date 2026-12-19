//! Window tests for the SSH authentication question.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::InputState;
use gpui_kit::test::TestQueryExt as _;
use gpui_kit::{App, Entity, Focusable as _, TestAppContext, VisualTestContext};
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{AuthPromptField, AuthPromptPayload, SshEvent};
use tterm_core::prompts::{
    PromptId, PromptKind, PromptOptions, PromptOutcome, PromptReply, PromptRequest, PromptWait,
};

use super::super::super::Prototype;
use super::super::auth::{
    SSH_AUTH_CANCEL_ID, SSH_AUTH_DIALOG_ID, SSH_AUTH_ENDPOINT_ID, SSH_AUTH_RETRY_ID,
};
use super::dialog::{
    answer_probe, harness, probe_view, pump_until, render, wait_for_answer, workbench_focus,
};
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::GpuiRuntime;

fn password_payload(request_id: &str) -> AuthPromptPayload {
    AuthPromptPayload {
        request_id: request_id.to_string(),
        host: "10.0.0.5".to_string(),
        port: 22,
        username: "deploy".to_string(),
        hop_index: None,
        total_hops: None,
        kind: "password",
        name: String::new(),
        instructions: String::new(),
        prompts: vec![AuthPromptField {
            text: "Password: ".to_string(),
            echo: false,
        }],
        retry: false,
    }
}

fn interactive_payload(request_id: &str) -> AuthPromptPayload {
    AuthPromptPayload {
        request_id: request_id.to_string(),
        host: "10.0.0.5".to_string(),
        port: 22,
        username: "deploy".to_string(),
        hop_index: Some(2),
        total_hops: Some(3),
        kind: "keyboard-interactive",
        name: "Corp login".to_string(),
        instructions: "Use the code".to_string(),
        prompts: vec![
            AuthPromptField {
                text: "Verification code".to_string(),
                echo: true,
            },
            AuthPromptField {
                text: "Password: ".to_string(),
                echo: false,
            },
        ],
        retry: true,
    }
}

fn request_auth(runtime: &GpuiRuntime, tab_id: &str, payload: AuthPromptPayload) -> PromptWait {
    let prompts = &runtime.services.shared.prompts;
    let owner = prompts
        .register_owner(None)
        .expect("the test broker mints an owner");
    let request_id = payload.request_id.clone();
    prompts
        .begin(
            PromptRequest {
                id: PromptId(request_id.clone()),
                kind: PromptKind::Auth,
                event: AppEvent::Ssh(SshEvent::AuthPrompt {
                    tab_id: tab_id.to_string(),
                    payload,
                }),
                expired_event: Some(AppEvent::Ssh(SshEvent::AuthPromptExpired {
                    tab_id: tab_id.to_string(),
                    request_id,
                })),
            },
            PromptOptions {
                owner,
                timeout: Duration::from_secs(120),
            },
        )
        .expect("the test broker registers the question")
}

fn binding(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Rc<TabBinding> {
    visual.update(|_, cx| {
        root.read(cx)
            .tabs
            .active()
            .binding
            .clone()
            .expect("the tab has a live session")
    })
}

fn wait_for_dialog(visual: &mut VisualTestContext, root: &Entity<Prototype>, tab_id: &str) {
    pump_until(visual, "the authentication question", |visual| {
        visual.update(|_, cx| root.read(cx).ssh_prompts.active_auth(tab_id).is_some())
    });
    render(visual);
    assert!(
        visual.debug_bounds(SSH_AUTH_DIALOG_ID).is_some(),
        "the question shows its dialog"
    );
}

fn dialog_open(visual: &mut VisualTestContext) -> bool {
    visual.debug_bounds(SSH_AUTH_DIALOG_ID).is_some()
}

fn inputs(root: &Entity<Prototype>, cx: &App) -> Vec<Entity<InputState>> {
    root.read(cx).ssh_prompts.auth_modal.inputs.clone()
}

fn input_values(root: &Entity<Prototype>, cx: &App) -> Vec<String> {
    inputs(root, cx)
        .iter()
        .map(|input| input.read(cx).value().to_string())
        .collect()
}

fn focused_index(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Option<usize> {
    visual.update(|window, cx| {
        inputs(root, cx)
            .iter()
            .position(|input| input.read(cx).focus_handle(cx).is_focused(window))
    })
}

#[gpui_kit::test]
fn a_single_masked_password_takes_focus_and_enter_sends_it(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_auth(&harness.runtime, &tab_id, password_payload("auth-one")),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    assert_eq!(
        focused_index(harness.visual, &harness.root),
        Some(0),
        "the only answer field takes the keyboard"
    );
    assert!(
        harness.visual.update(|_, cx| {
            inputs(&harness.root, cx)[0]
                .read(cx)
                .presentation()
                .is_masked()
        }),
        "a secret answer is masked"
    );
    harness.visual.simulate_input("s3cret");
    assert_eq!(
        harness
            .visual
            .update(|_, cx| input_values(&harness.root, cx)),
        ["s3cret"],
        "typing reaches the focused answer field"
    );

    harness.visual.simulate_keystrokes("enter");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::Auth(Some(vec![
            "s3cret".to_string()
        ])))),
        "Enter sends the answers in the order the server asked"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
    assert!(
        harness
            .visual
            .update(|_, cx| inputs(&harness.root, cx).is_empty()),
        "the answered fields, and their secret, are dropped"
    );
}

#[gpui_kit::test]
fn escape_and_cancel_answer_with_no_responses(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();

    let answer = answer_probe(
        &harness.runtime,
        request_auth(&harness.runtime, &tab_id, password_payload("auth-escape")),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::Auth(None))),
        "Escape cancels the question"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));

    let answer = answer_probe(
        &harness.runtime,
        request_auth(&harness.runtime, &tab_id, password_payload("auth-cancel")),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    super::dialog::click(harness.visual, SSH_AUTH_CANCEL_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::Auth(None))),
        "Cancel cancels the question"
    );
}

#[gpui_kit::test]
fn a_multi_field_question_shows_every_hint_and_collects_the_answers_in_order(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_auth(
            &harness.runtime,
            &tab_id,
            interactive_payload("auth-interactive"),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    harness.visual.update(|window, _| {
        assert!(
            window.find_by_label("Authentication required").visible(),
            "a keyboard-interactive question uses the general title"
        );
        assert!(
            window
                .find_by_label("Jump host #2 · deploy@10.0.0.5:22")
                .visible(),
            "the jump host and endpoint are named"
        );
        assert!(
            window.find_by_label("Corp login").visible(),
            "the server's own title is shown"
        );
        assert!(
            window.find_by_label("Use the code").visible(),
            "the server's instructions are shown"
        );
        assert!(
            window
                .find_by_label("sudo did not accept that password. Try again.")
                .visible(),
            "a rejected answer is called out"
        );
        assert!(
            window
                .find_by_label("Your answers are sent to the server and are not saved.")
                .visible(),
            "the hint says how the answers are used"
        );
    });
    assert!(
        harness.visual.debug_bounds(SSH_AUTH_RETRY_ID).is_some(),
        "the retry notice is its own element"
    );
    assert_eq!(focused_index(harness.visual, &harness.root), Some(0));

    harness.visual.simulate_input("123456");
    harness.visual.simulate_keystrokes("tab");
    assert_eq!(
        focused_index(harness.visual, &harness.root),
        Some(1),
        "Tab reaches the second answer field"
    );
    harness.visual.simulate_input("hunter2");
    harness.visual.simulate_keystrokes("shift-tab");
    assert_eq!(focused_index(harness.visual, &harness.root), Some(0));
    harness.visual.simulate_keystrokes("tab");
    harness.visual.simulate_keystrokes("enter");

    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::Auth(Some(vec![
            "123456".to_string(),
            "hunter2".to_string(),
        ])))),
        "both answers keep the order the server asked"
    );
    assert!(
        harness
            .visual
            .update(|_, cx| inputs(&harness.root, cx).is_empty())
    );
}

#[gpui_kit::test]
fn an_expiry_dismisses_the_dialog_and_gives_the_workspace_its_focus_back(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view(harness.visual, &harness.root, Rc::clone(&bytes));
    workbench_focus(harness.visual, &probe);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let _wait = request_auth(&harness.runtime, &tab_id, password_payload("auth-expired"));
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    assert!(
        !harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window))
    );

    let events = Arc::clone(&harness.runtime.services.shared.events);
    events
        .emit(AppEvent::Ssh(SshEvent::AuthPromptExpired {
            tab_id: tab_id.clone(),
            request_id: "auth-expired".to_string(),
        }))
        .expect("the expiry is delivered");
    pump_until(harness.visual, "the expired question", |visual| {
        visual.update(|_, cx| {
            harness
                .root
                .read(cx)
                .ssh_prompts
                .active_auth(&tab_id)
                .is_none()
        })
    });
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the expired question is gone");
    assert!(
        harness
            .visual
            .update(|_, cx| inputs(&harness.root, cx).is_empty()),
        "the expired fields and their secret are dropped"
    );
    assert!(
        harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "the workspace gets its focus back"
    );
}

#[gpui_kit::test]
fn a_background_tab_keeps_its_question_until_the_user_switches_to_it(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let (second_id, second_tab_id) = harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
            });
            let second = workspace.tabs.active_id();
            workspace.splits.open(second);
            let binding = workspace
                .tabs
                .get(second)
                .expect("the second tab is open")
                .binding
                .clone()
                .expect("the second tab runs a session");
            workspace.select_tab(1, window, cx);
            (second, binding.tab_id().to_string())
        })
    });
    let _wait = request_auth(
        &harness.runtime,
        &second_tab_id,
        password_payload("auth-background"),
    );
    pump_until(harness.visual, "the background question", |visual| {
        visual.update(|_, cx| {
            harness
                .root
                .read(cx)
                .ssh_prompts
                .active_auth(&second_tab_id)
                .is_some()
        })
    });
    render(harness.visual);
    assert!(
        !dialog_open(harness.visual),
        "a background tab's question stays hidden"
    );

    harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.select_tab(second_id, window, cx)
        });
    });
    wait_for_dialog(harness.visual, &harness.root, &second_tab_id);
    assert!(dialog_open(harness.visual));

    harness.visual.update(|window, cx| {
        harness.root.update(cx, |workspace, cx| {
            workspace.close_tab(second_id, window, cx)
        });
    });
    assert!(
        harness.visual.update(|_, cx| {
            harness
                .root
                .read(cx)
                .ssh_prompts
                .active_auth(&second_tab_id)
                .is_none()
        }),
        "closing the tab drops its pending question"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the closed dialog is gone");
}

#[gpui_kit::test]
fn a_long_endpoint_stays_inside_the_auth_dialog(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let _wait = request_auth(
        &harness.runtime,
        &tab_id,
        AuthPromptPayload {
            host: "production-edge-gateway-node-01.internal-infrastructure.example.com".to_string(),
            username: "very-long-deployment-service-account".to_string(),
            ..password_payload("auth-long-endpoint")
        },
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    let dialog = harness
        .visual
        .debug_bounds(SSH_AUTH_DIALOG_ID)
        .expect("the auth dialog is rendered");
    let endpoint = harness
        .visual
        .debug_bounds(SSH_AUTH_ENDPOINT_ID)
        .expect("the endpoint is rendered");
    assert!(
        endpoint.left() >= dialog.left() && endpoint.right() <= dialog.right(),
        "the endpoint overflows the auth dialog: endpoint={endpoint:?}, dialog={dialog:?}"
    );
}
