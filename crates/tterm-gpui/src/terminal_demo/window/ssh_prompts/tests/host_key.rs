//! Window tests for the host-key question.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::test::TestQueryExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tterm_core::events::AppEvent;
use tterm_core::events::ssh::{SshEvent, SshHostKeyPromptPayload};
use tterm_core::prompts::{
    PromptId, PromptKind, PromptOptions, PromptOutcome, PromptReply, PromptRequest, PromptWait,
};

use super::super::super::Prototype;
use super::super::host_key::{
    HOST_KEY_DIALOG_ID, HOST_KEY_INFO_ID, HOST_KEY_KNOWN_FINGERPRINT_ID, HOST_KEY_REJECT_ID,
    HOST_KEY_TRUST_ID,
};
use super::dialog::{
    answer_probe, harness, probe_view, pump_until, render, wait_for_answer, workbench_focus,
};
use crate::terminal_demo::binding::TabBinding;
use crate::terminal_demo::runtime::GpuiRuntime;

fn host_key_payload(
    request_id: &str,
    reason: &str,
    known_fingerprint: Option<&str>,
) -> SshHostKeyPromptPayload {
    SshHostKeyPromptPayload {
        request_id: request_id.to_string(),
        profile_name: "corp".to_string(),
        host: "10.0.0.5".to_string(),
        port: 22,
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: "SHA256:test-fingerprint".to_string(),
        reason: reason.to_string(),
        known_fingerprint: known_fingerprint.map(str::to_string),
    }
}

fn request_host_key(
    runtime: &GpuiRuntime,
    tab_id: &str,
    payload: SshHostKeyPromptPayload,
) -> PromptWait {
    let prompts = &runtime.services.shared.prompts;
    let owner = prompts
        .register_owner(None)
        .expect("the test broker mints an owner");
    let request_id = payload.request_id.clone();
    prompts
        .begin(
            PromptRequest {
                id: PromptId(request_id.clone()),
                kind: PromptKind::HostKey,
                event: AppEvent::Ssh(SshEvent::HostKeyPrompt {
                    tab_id: tab_id.to_string(),
                    payload,
                }),
                expired_event: Some(AppEvent::Ssh(SshEvent::HostKeyPromptExpired {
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
    pump_until(visual, "the host-key question", |visual| {
        visual.update(|_, cx| root.read(cx).ssh_prompts.active_host_key(tab_id).is_some())
    });
    render(visual);
    assert!(
        visual.debug_bounds(HOST_KEY_DIALOG_ID).is_some(),
        "the question shows its dialog"
    );
}

fn dialog_open(visual: &mut VisualTestContext) -> bool {
    visual.debug_bounds(HOST_KEY_DIALOG_ID).is_some()
}

fn focused_reject(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> bool {
    visual.update(|window, cx| {
        root.read(cx)
            .ssh_prompts
            .host_key_modal
            .reject
            .is_focused(window)
    })
}

fn focused_trust(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> bool {
    visual.update(|window, cx| {
        root.read(cx)
            .ssh_prompts
            .host_key_modal
            .trust
            .is_focused(window)
    })
}

fn stored_question(root: &Entity<Prototype>, cx: &gpui_kit::App) -> Option<String> {
    root.read(cx)
        .tabs
        .active()
        .binding
        .as_ref()
        .and_then(|binding| {
            binding
                .scoped_state()
                .host_key_prompt()
                .map(|prompt| prompt.request_id.clone())
        })
}

#[gpui_kit::test]
fn an_unknown_host_shows_the_unknown_title_without_a_saved_fingerprint(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-unknown", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    harness.visual.update(|window, _| {
        assert!(
            window.find_by_label("Unknown host key").visible(),
            "a new host uses the unknown title"
        );
        assert!(
            window
                .try_find_by_label("Host key mismatch detected")
                .is_none(),
            "a new host is not called a mismatch"
        );
    });
    assert!(
        harness
            .visual
            .debug_bounds(HOST_KEY_KNOWN_FINGERPRINT_ID)
            .is_none(),
        "a new host has no saved fingerprint to show"
    );
    assert!(focused_reject(harness.visual, &harness.root));

    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false))),
        "Escape refuses the unknown key"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
    harness.visual.update(|_, cx| {
        assert_eq!(stored_question(&harness.root, cx), None);
    });
}

#[gpui_kit::test]
fn a_changed_host_shows_the_mismatch_title_and_the_saved_fingerprint(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-changed", "mismatch", Some("SHA256:saved-pin")),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    harness.visual.update(|window, _| {
        assert!(
            window.find_by_label("Host key mismatch detected").visible(),
            "a changed key uses the mismatch title"
        );
        assert!(
            window.try_find_by_label("Unknown host key").is_none(),
            "a changed key is not called unknown"
        );
    });
    assert!(
        harness
            .visual
            .debug_bounds(HOST_KEY_KNOWN_FINGERPRINT_ID)
            .is_some(),
        "the saved fingerprint sits beside the new one"
    );

    super::dialog::click(harness.visual, HOST_KEY_TRUST_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(true))),
        "Trust accepts the changed key"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
    harness.visual.update(|_, cx| {
        assert_eq!(stored_question(&harness.root, cx), None);
    });
}

#[gpui_kit::test]
fn clicking_reject_refuses_and_clears_the_question(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-reject", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    super::dialog::click(harness.visual, HOST_KEY_REJECT_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false)))
    );
    harness.visual.update(|_, cx| {
        assert_eq!(stored_question(&harness.root, cx), None);
    });
}

#[gpui_kit::test]
fn tab_cycles_only_the_two_buttons_and_enter_operates_the_focused_one(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-tab", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    assert!(
        focused_reject(harness.visual, &harness.root),
        "the safe answer starts focused"
    );

    harness.visual.simulate_keystrokes("tab");
    assert!(focused_trust(harness.visual, &harness.root));
    harness.visual.simulate_keystrokes("shift-tab");
    assert!(focused_reject(harness.visual, &harness.root));
    harness.visual.simulate_keystrokes("tab");
    assert!(focused_trust(harness.visual, &harness.root));

    harness.visual.simulate_keystrokes("enter");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(true))),
        "Enter operates the focused Trust button"
    );
}

#[gpui_kit::test]
fn a_second_question_starts_on_reject_again(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-first", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    harness.visual.simulate_keystrokes("tab enter");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(true)))
    );

    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-second", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    assert!(
        focused_reject(harness.visual, &harness.root),
        "a later question starts on the safe answer again"
    );
    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false)))
    );
}

#[gpui_kit::test]
fn no_key_reaches_the_terminal_while_the_question_is_open(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view(harness.visual, &harness.root, Rc::clone(&bytes));
    workbench_focus(harness.visual, &probe);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            &tab_id,
            host_key_payload("host-keys", "unknown", None),
        ),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    assert!(
        !harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "the dialog took the keyboard from the workspace"
    );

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
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false)))
    );
    pump_until(harness.visual, "the refused question", |visual| {
        visual.update(|_, cx| stored_question(&harness.root, cx).is_none())
    });
    render(harness.visual);
    workbench_focus(harness.visual, &probe);
    harness.visual.simulate_keystrokes("a");
    assert_eq!(
        bytes.borrow().as_slice(),
        b"a",
        "the same key reaches the PTY once the question is answered"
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
    let _wait = request_host_key(
        &harness.runtime,
        &tab_id,
        host_key_payload("host-expired", "unknown", None),
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);
    assert!(
        !harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window))
    );

    let events = Arc::clone(&harness.runtime.services.shared.events);
    events
        .emit(AppEvent::Ssh(SshEvent::HostKeyPromptExpired {
            tab_id: tab_id.clone(),
            request_id: "host-expired".to_string(),
        }))
        .expect("the expiry is delivered");
    pump_until(harness.visual, "the expired question", |visual| {
        visual.update(|_, cx| {
            harness
                .root
                .read(cx)
                .ssh_prompts
                .active_host_key(&tab_id)
                .is_none()
        })
    });
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the expired question is gone");
    assert!(
        harness
            .visual
            .update(|window, cx| probe.read(cx).focus_handle().is_focused(window)),
        "the workspace gets its focus back"
    );
}

/// The tab id every tunnel reports its questions under.
const TUNNELS: &str = "tunnels";

fn open_port_forwarding(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    visual.update(|window, cx| {
        root.update(cx, |root, cx| root.open_tunnel_page(window, cx));
    });
    render(visual);
    visual.update(|_, cx| {
        assert!(
            root.read(cx).tunnel_page_is_open(),
            "the page covers the workspace"
        )
    });
}

fn wait_for_tunnel_dialog(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    pump_until(visual, "the tunnel host-key question", |visual| {
        visual.update(|_, cx| root.read(cx).ssh_prompts.active_tunnel_host_key().is_some())
    });
    render(visual);
    assert!(
        visual.debug_bounds(HOST_KEY_DIALOG_ID).is_some(),
        "the tunnel's question shows its dialog"
    );
}

#[gpui_kit::test]
fn a_tunnel_question_shows_over_the_port_forwarding_page(cx: &mut TestAppContext) {
    let harness = harness(cx);
    open_port_forwarding(harness.visual, &harness.root);
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            TUNNELS,
            host_key_payload("tunnel-page", "unknown", None),
        ),
    );
    wait_for_tunnel_dialog(harness.visual, &harness.root);
    assert!(
        focused_reject(harness.visual, &harness.root),
        "the safe answer starts focused"
    );

    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false))),
        "Escape refuses the key the tunnel was offered"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the answered dialog is gone");
    harness.visual.update(|_, cx| {
        assert!(
            harness.root.read(cx).tunnel_page_is_open(),
            "Escape answered the question instead of closing the page"
        );
    });
}

#[gpui_kit::test]
fn a_tunnel_question_shows_over_the_terminal_in_sight(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let bytes = Rc::new(RefCell::new(Vec::new()));
    let probe = probe_view(harness.visual, &harness.root, Rc::clone(&bytes));
    workbench_focus(harness.visual, &probe);
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            TUNNELS,
            host_key_payload("tunnel-tab", "unknown", None),
        ),
    );
    wait_for_tunnel_dialog(harness.visual, &harness.root);
    assert!(
        focused_reject(harness.visual, &harness.root),
        "the question takes the keyboard from the terminal"
    );

    for key in ["a", "b"] {
        harness.visual.simulate_keystrokes(key);
    }
    assert!(
        bytes.borrow().is_empty(),
        "the tunnel question must not write to the PTY: {:?}",
        bytes.borrow()
    );

    super::dialog::click(harness.visual, HOST_KEY_TRUST_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(true))),
        "Trust accepts the key for the waiting tunnel"
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
}

#[gpui_kit::test]
fn clicking_reject_answers_the_tunnels_question(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let answer = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            TUNNELS,
            host_key_payload("tunnel-reject", "mismatch", Some("SHA256:saved-pin")),
        ),
    );
    wait_for_tunnel_dialog(harness.visual, &harness.root);
    assert!(
        harness
            .visual
            .debug_bounds(HOST_KEY_KNOWN_FINGERPRINT_ID)
            .is_some(),
        "a changed key shows the fingerprint that was saved"
    );

    super::dialog::click(harness.visual, HOST_KEY_REJECT_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &answer),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false)))
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
}

#[gpui_kit::test]
fn another_tunnel_asks_next_after_the_first_is_answered(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let first = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            TUNNELS,
            host_key_payload("tunnel-first", "unknown", None),
        ),
    );
    let second = answer_probe(
        &harness.runtime,
        request_host_key(
            &harness.runtime,
            TUNNELS,
            host_key_payload("tunnel-second", "unknown", None),
        ),
    );
    wait_for_tunnel_dialog(harness.visual, &harness.root);

    super::dialog::click(harness.visual, HOST_KEY_TRUST_ID);
    assert_eq!(
        wait_for_answer(harness.visual, &first),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(true)))
    );
    render(harness.visual);
    assert!(
        dialog_open(harness.visual),
        "the second tunnel's question keeps the dialog open"
    );
    assert!(
        focused_reject(harness.visual, &harness.root),
        "the next question starts on the safe answer again"
    );

    harness.visual.simulate_keystrokes("escape");
    assert_eq!(
        wait_for_answer(harness.visual, &second),
        Ok(PromptOutcome::Answered(PromptReply::HostKey(false)))
    );
    render(harness.visual);
    assert!(!dialog_open(harness.visual));
}

#[gpui_kit::test]
fn an_expired_tunnel_question_is_dismissed(cx: &mut TestAppContext) {
    let harness = harness(cx);
    open_port_forwarding(harness.visual, &harness.root);
    let _wait = request_host_key(
        &harness.runtime,
        TUNNELS,
        host_key_payload("tunnel-expired", "unknown", None),
    );
    wait_for_tunnel_dialog(harness.visual, &harness.root);

    let events = Arc::clone(&harness.runtime.services.shared.events);
    events
        .emit(AppEvent::Ssh(SshEvent::HostKeyPromptExpired {
            tab_id: TUNNELS.to_string(),
            request_id: "tunnel-expired".to_string(),
        }))
        .expect("the expiry is delivered");
    pump_until(harness.visual, "the expired tunnel question", |visual| {
        visual.update(|_, cx| {
            harness
                .root
                .read(cx)
                .ssh_prompts
                .active_tunnel_host_key()
                .is_none()
        })
    });
    render(harness.visual);
    assert!(!dialog_open(harness.visual), "the expired question is gone");
    harness.visual.update(|_, cx| {
        assert!(
            harness.root.read(cx).tunnel_page_is_open(),
            "the page the user was reading stays open"
        );
    });
}

#[gpui_kit::test]
fn full_fingerprints_and_long_host_fields_stay_inside_the_dialog(cx: &mut TestAppContext) {
    let harness = harness(cx);
    let binding = binding(harness.visual, &harness.root);
    let tab_id = binding.tab_id().to_string();
    let fingerprint = "SHA256:uNiVztksCsDhcc0u9e8BujQXVUpKZIDTMczCvj3tD2s";
    let known = "SHA256:9xK2mP7qR4sT1vW8yZ3aB6cD0eF5gH2jL4nM7pQ9rS1";
    let _wait = request_host_key(
        &harness.runtime,
        &tab_id,
        SshHostKeyPromptPayload {
            request_id: "host-long-values".to_string(),
            profile_name: "corp".to_string(),
            host: "production-edge-gateway-node-01.internal-infrastructure.example.com".to_string(),
            port: 22222,
            algorithm: "ecdsa-sha2-nistp256-cert-v01@openssh.com".to_string(),
            fingerprint: fingerprint.to_string(),
            reason: "mismatch".to_string(),
            known_fingerprint: Some(known.to_string()),
        },
    );
    wait_for_dialog(harness.visual, &harness.root, &tab_id);

    let dialog = harness
        .visual
        .debug_bounds(HOST_KEY_DIALOG_ID)
        .expect("the dialog is rendered");
    let info = harness
        .visual
        .debug_bounds(HOST_KEY_INFO_ID)
        .expect("the info card is rendered");
    assert!(
        info.left() >= dialog.left() && info.right() <= dialog.right(),
        "the info card stays inside the dialog: card={info:?}, dialog={dialog:?}"
    );
    for selector in [
        "host-key-value-ssh.host",
        "host-key-value-ssh.algorithm",
        "host-key-value-ssh.fingerprint",
        HOST_KEY_KNOWN_FINGERPRINT_ID,
        "host-key-value-ssh.knownFingerprint",
    ] {
        let bounds = harness
            .visual
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is rendered"));
        assert!(
            bounds.left() >= info.left() && bounds.right() <= info.right(),
            "{selector} overflows the info card: bounds={bounds:?}, card={info:?}"
        );
        assert!(
            bounds.right() <= dialog.right(),
            "{selector} overflows the dialog: bounds={bounds:?}, dialog={dialog:?}"
        );
    }
}
