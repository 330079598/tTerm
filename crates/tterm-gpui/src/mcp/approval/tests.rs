//! Tests for the approval escaping, queue bound and authorization decisions.

use std::sync::Arc;

use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::events::EventSink;
use tterm_core::events::recording::RecordingEventSink;
use tterm_core::mcp::{McpAccessLevel, TemporaryGrant, ToolClass};
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_core::profiles::types::ProfileGroup;
use tterm_core::prompts::PromptBroker;
use tterm_mcp::backend::{ConnectionInfo, ToolCallContext};

use super::super::auth::{CallAuthorization, authorize_call};
use super::super::catalog::Catalog;
use super::escape::visible_text;
use super::queue::{MAX_PENDING_APPROVALS, PendingApprovalQueue};

fn summary(id: &str, name: &str, group_path: Option<&str>) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("deploy".to_string()),
        host: Some(format!("{id}.example.com")),
        port: Some(22),
        group_path: group_path.map(str::to_string),
        auth_method: Some("key".to_string()),
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn catalog(enabled: bool) -> Catalog {
    Catalog {
        settings: McpSettings {
            enabled,
            default_access: McpAccessLevel::Hidden,
            access_ceiling: McpAccessLevel::Trusted,
            ..McpSettings::default()
        },
        grants: McpGrants::default(),
        hosts: vec![
            McpHostRecord {
                summary: summary("host-1", "prod-web", Some("prod / web")),
                group_id: Some("group-web".to_string()),
            },
            McpHostRecord {
                summary: summary("host-2", "staging-db", None),
                group_id: None,
            },
            McpHostRecord {
                summary: summary("host-hidden", "secret", None),
                group_id: None,
            },
        ],
        groups: vec![ProfileGroup {
            id: "group-web".to_string(),
            name: "web".to_string(),
            parent_id: None,
        }],
    }
}

fn confirm_catalog() -> Catalog {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::Confirm);
    catalog
}

fn call(tool_name: &str, tool_class: ToolClass, host_id: Option<&str>) -> ToolCallContext {
    ToolCallContext {
        tool_name: tool_name.to_string(),
        tool_class,
        host_id: host_id.map(str::to_string),
        host_name: None,
        arguments: serde_json::json!({}),
        connection: ConnectionInfo::default(),
    }
}

#[test]
fn control_characters_bidi_and_ansi_escapes_are_visible() {
    let hidden = "run\r\u{001b}[31m\u{0007}\u{202e}do\u{2066}ne\u{202d}x\u{202c}";
    let shown = visible_text(hidden);
    assert_eq!(
        shown,
        "run\\r\\x1b[31m\\u{0007}\\u{202e}do\\u{2066}ne\\u{202d}x\\u{202c}"
    );
    assert!(!shown.contains('\r'));
    assert!(!shown.contains('\u{001b}'));
    for bidi in ['\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}'] {
        assert!(!shown.contains(bidi));
    }
    assert!(!shown.contains('\u{2066}'));
    assert_eq!(
        visible_text("first\nsecond\tthird\\r"),
        "first\nsecond\\tthird\\r"
    );
}

#[test]
fn authorize_call_denies_allows_and_confirms_by_policy() {
    let disabled = catalog(false);
    assert!(matches!(
        authorize_call(
            &disabled,
            &call("run_command", ToolClass::Exec, Some("host-1")),
            &[],
            1
        ),
        CallAuthorization::Deny(_)
    ));

    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::ReadOnly);

    assert!(matches!(
        authorize_call(
            &catalog,
            &call("run_command", ToolClass::Exec, Some("host-hidden")),
            &[],
            1
        ),
        CallAuthorization::Deny(reason) if reason.contains("hidden")
    ));
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("run_command", ToolClass::Exec, Some("host-2")),
            &[],
            1
        ),
        CallAuthorization::Deny(reason) if reason.contains("read-only")
    ));
    assert_eq!(
        authorize_call(
            &catalog,
            &call("list_hosts", ToolClass::Inventory, None),
            &[],
            1
        ),
        CallAuthorization::Allow
    );
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("run_command", ToolClass::Exec, Some("host-1")),
            &[],
            1
        ),
        CallAuthorization::Confirm(spec)
            if spec.host_id.as_deref() == Some("host-1")
                && spec.tool_class == ToolClass::Exec
                && spec.temporary_grant_eligible
    ));
}

#[test]
fn matching_temporary_grant_allows_but_expiry_host_class_and_session_write_do_not() {
    let catalog = confirm_catalog();
    let exec = call("run_command", ToolClass::Exec, Some("host-1"));
    let grant = TemporaryGrant::new("host-1", ToolClass::Exec, 1_000, 600).unwrap();

    assert_eq!(
        authorize_call(&catalog, &exec, std::slice::from_ref(&grant), 1_100),
        CallAuthorization::Allow
    );
    assert!(matches!(
        authorize_call(&catalog, &exec, std::slice::from_ref(&grant), 1_600),
        CallAuthorization::Confirm(_)
    ));
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("run_command", ToolClass::Exec, Some("host-2")),
            std::slice::from_ref(&grant),
            1_100
        ),
        CallAuthorization::Confirm(_)
    ));
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("sftp_write", ToolClass::Write, Some("host-1")),
            &[grant],
            1_100
        ),
        CallAuthorization::Confirm(_)
    ));

    let forged_session_write = TemporaryGrant {
        host_id: "host-1".to_string(),
        tool_class: ToolClass::SessionWrite,
        expires_at_secs: 2_000,
    };
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("send_to_session", ToolClass::SessionWrite, Some("host-1")),
            &[forged_session_write],
            1_100
        ),
        CallAuthorization::Confirm(spec) if !spec.temporary_grant_eligible
    ));
}

#[test]
fn pending_approval_queue_denies_the_seventeenth_request() {
    let sink: Arc<dyn EventSink> = Arc::new(RecordingEventSink::default());
    let broker = PromptBroker::new(sink);
    let mut queue = PendingApprovalQueue::default();
    for index in 0..MAX_PENDING_APPROVALS {
        let owner = broker.register_owner(None).unwrap();
        queue
            .reserve(format!("request-{index}"), "conn-1".to_string(), owner)
            .unwrap();
    }
    assert_eq!(queue.len(), MAX_PENDING_APPROVALS);
    let owner = broker.register_owner(None).unwrap();
    let error = queue
        .reserve("request-17".to_string(), "conn-1".to_string(), owner)
        .expect_err("the seventeenth request must be refused");
    assert!(error.contains("Too many approvals"), "{error}");
    assert_eq!(queue.len(), MAX_PENDING_APPROVALS);
    queue.remove("request-0");
    assert_eq!(queue.len(), MAX_PENDING_APPROVALS - 1);
    let owner = broker.register_owner(None).unwrap();
    queue
        .reserve("request-17".to_string(), "conn-1".to_string(), owner)
        .unwrap();
    assert_eq!(queue.len(), MAX_PENDING_APPROVALS);
}
