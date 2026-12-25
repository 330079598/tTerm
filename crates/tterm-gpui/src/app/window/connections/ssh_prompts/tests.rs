//! The prompt queues and the proxy-command dialog that answers them.

mod auth;
mod dialog;
mod host_key;
mod jump_info;

use tterm_core::events::proxy::ProxyCommandPrompt;
use tterm_core::events::ssh::{AuthPromptField, AuthPromptPayload, SshHostKeyPromptPayload};

use super::state::{ProxyCommandQueue, TabPromptQueue, TunnelHostKeyQueue};

fn proxy_prompt(request_id: &str) -> ProxyCommandPrompt {
    ProxyCommandPrompt {
        request_id: request_id.to_string(),
        proxy_name: "corp-gateway".to_string(),
        command: format!("cloudflared access ssh --hostname %h {request_id}"),
    }
}

fn host_key_prompt(request_id: &str) -> SshHostKeyPromptPayload {
    SshHostKeyPromptPayload {
        request_id: request_id.to_string(),
        profile_name: "corp".to_string(),
        host: "10.0.0.5".to_string(),
        port: 22,
        algorithm: "ssh-ed25519".to_string(),
        fingerprint: "SHA256:test-fingerprint".to_string(),
        reason: "unknown".to_string(),
        known_fingerprint: None,
    }
}

fn auth_prompt(request_id: &str) -> AuthPromptPayload {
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

fn front(queue: &ProxyCommandQueue) -> Option<&str> {
    queue.front().map(|prompt| prompt.request_id.as_str())
}

#[test]
fn a_proxy_question_is_queued_once_in_the_order_it_arrived() {
    let mut queue = ProxyCommandQueue::default();

    assert!(queue.enqueue(proxy_prompt("hash-1")));
    assert!(
        !queue.enqueue(proxy_prompt("hash-1")),
        "a repeated request shares the question already queued"
    );
    assert!(queue.enqueue(proxy_prompt("hash-2")));

    assert_eq!(front(&queue), Some("hash-1"), "the first question shows");
    assert!(queue.expire("hash-1"));
    assert_eq!(front(&queue), Some("hash-2"), "then the next one shows");
}

#[test]
fn hydrating_keeps_the_broker_order_and_adds_no_duplicate() {
    let mut queue = ProxyCommandQueue::default();

    queue.hydrate([proxy_prompt("hash-1"), proxy_prompt("hash-2")]);
    assert!(
        !queue.enqueue(proxy_prompt("hash-2")),
        "the event for a hydrated question adds nothing"
    );

    assert_eq!(front(&queue), Some("hash-1"));
    assert!(queue.expire("hash-1"));
    assert_eq!(front(&queue), Some("hash-2"));
}

#[test]
fn an_expiry_removes_only_its_own_question() {
    let mut queue = ProxyCommandQueue::default();
    queue.enqueue(proxy_prompt("hash-1"));
    queue.enqueue(proxy_prompt("hash-2"));

    assert!(!queue.expire("hash-missing"), "an unknown ID does nothing");
    assert!(queue.expire("hash-2"));
    assert_eq!(front(&queue), Some("hash-1"));
    assert!(queue.expire("hash-1"));
    assert_eq!(front(&queue), None);
    assert!(!queue.expire("hash-1"), "a repeated expiry does nothing");
}

fn tunnel_front(queue: &TunnelHostKeyQueue) -> Option<&str> {
    queue.front().map(|prompt| prompt.request_id.as_str())
}

#[test]
fn tunnel_questions_wait_in_the_order_they_arrived_and_are_queued_once() {
    let mut queue = TunnelHostKeyQueue::default();

    assert!(queue.enqueue(host_key_prompt("tunnel-1")));
    assert!(
        !queue.enqueue(host_key_prompt("tunnel-1")),
        "a repeated request shares the question already queued"
    );
    assert!(queue.enqueue(host_key_prompt("tunnel-2")));
    assert_eq!(tunnel_front(&queue), Some("tunnel-1"));

    assert!(queue.expire("tunnel-1"));
    assert_eq!(
        tunnel_front(&queue),
        Some("tunnel-2"),
        "the second tunnel asks next"
    );
    assert!(
        !queue.expire("tunnel-1"),
        "a repeated expiry removes nothing"
    );
    assert!(queue.expire("tunnel-2"));
    assert_eq!(tunnel_front(&queue), None);
    assert!(!queue.expire("tunnel-9"), "an unknown ID does nothing");
}

#[test]
fn a_background_tab_question_waits_for_its_own_tab() {
    let mut queue = TabPromptQueue::default();
    queue.enqueue("tab-1", 1, host_key_prompt("host-1"));
    queue.enqueue("tab-2", 1, host_key_prompt("host-2"));

    assert_eq!(
        queue
            .active("tab-2")
            .map(|prompt| prompt.request_id.as_str()),
        Some("host-2"),
        "the background tab keeps its own question"
    );
    assert_eq!(
        queue
            .active("tab-1")
            .map(|prompt| prompt.request_id.as_str()),
        Some("host-1"),
        "activating the tab surfaces the question it was waiting on"
    );
    assert!(
        queue.active("tab-3").is_none(),
        "a tab that asked nothing shows nothing"
    );
}

#[test]
fn expiring_one_request_leaves_the_other_questions_of_that_tab() {
    let mut queue = TabPromptQueue::default();
    queue.enqueue("tab-1", 1, host_key_prompt("host-1"));
    queue.enqueue("tab-1", 1, host_key_prompt("host-2"));
    assert!(
        !queue.enqueue("tab-1", 1, host_key_prompt("host-2")),
        "the same request is queued once"
    );

    assert!(queue.expire("tab-1", "host-1"));
    assert_eq!(
        queue
            .active("tab-1")
            .map(|prompt| prompt.request_id.as_str()),
        Some("host-2")
    );
    assert!(
        !queue.expire("tab-9", "host-2"),
        "another tab's question stays queued"
    );
    assert_eq!(
        queue
            .active("tab-1")
            .map(|prompt| prompt.request_id.as_str()),
        Some("host-2")
    );
    assert!(!queue.expire("tab-1", "host-1"), "it already expired");
}

#[test]
fn clearing_a_tab_drops_every_question_it_queued() {
    let mut host_key = TabPromptQueue::default();
    host_key.enqueue("tab-1", 1, host_key_prompt("host-1"));
    host_key.enqueue("tab-1", 1, host_key_prompt("host-2"));
    let mut auth = TabPromptQueue::default();
    auth.enqueue("tab-1", 1, auth_prompt("auth-1"));
    auth.enqueue("tab-2", 1, auth_prompt("auth-2"));

    assert!(host_key.clear("tab-1"));
    assert!(auth.clear("tab-1"));
    assert!(host_key.active("tab-1").is_none());
    assert!(auth.active("tab-1").is_none());
    assert!(!host_key.clear("tab-1"), "a closed tab clears once");
    assert!(
        auth.active("tab-2").is_some(),
        "the other tab keeps its question"
    );
}

#[test]
fn a_new_session_generation_drops_the_questions_of_the_previous_one() {
    let mut queue = TabPromptQueue::default();
    queue.enqueue("tab-1", 1, auth_prompt("auth-old"));

    assert!(queue.enqueue("tab-1", 2, auth_prompt("auth-new")));

    assert_eq!(
        queue
            .active("tab-1")
            .map(|prompt| prompt.request_id.as_str()),
        Some("auth-new")
    );
    assert!(
        !queue.expire("tab-1", "auth-old"),
        "the restarted session's question is gone, not merely hidden"
    );
}

#[test]
fn a_restarted_session_forgets_its_questions_before_asking_again() {
    let mut queue = TabPromptQueue::default();
    queue.enqueue("tab-1", 1, host_key_prompt("host-old"));

    assert!(
        queue.observe_session("tab-1", 2),
        "the new generation drops what the old one asked"
    );
    assert!(queue.active("tab-1").is_none());
    assert!(
        !queue.observe_session("tab-1", 2),
        "the same generation changes nothing"
    );
    assert!(
        queue.enqueue("tab-1", 2, host_key_prompt("host-new")),
        "the restarted session asks its own question"
    );
    assert_eq!(
        queue
            .active("tab-1")
            .map(|prompt| prompt.request_id.as_str()),
        Some("host-new")
    );
}
