//! Tests for the approval escaping, queue bound and authorization decisions.

use std::sync::Arc;

use crate::locale::Locale;
use tterm_core::config::mcp_file::{McpGrants, McpSettings};
use tterm_core::events::EventSink;
use tterm_core::events::mcp::{McpApprovalRequest, SessionReadMode, SessionReadPreview};
use tterm_core::events::recording::RecordingEventSink;
use tterm_core::i18n::language::Language;
use tterm_core::mcp::{
    McpAccessLevel, SessionWritePreview, SftpTransferDirection, SftpTransferPreview,
    TOOL_RUN_COMMAND_MANY, TOOL_SEARCH_SESSION_LOGS, TOOL_SFTP_DOWNLOAD, TOOL_SFTP_UPLOAD,
    TemporaryGrant, ToolClass, WritePreview,
};
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_core::profiles::types::ProfileGroup;
use tterm_core::prompts::PromptBroker;
use tterm_mcp::backend::{ConnectionInfo, ToolCallContext};

use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Context, Entity, Render, TestAppContext, Window, div};
use tterm_core::mcp::ApprovalDecision;
use tterm_ui::tokens::palette::DARK;

use super::super::auth::{CallAuthorization, authorize_call};
use super::super::catalog::Catalog;
use super::actions::ApprovalDialogActions;
use super::dialog::{
    ALLOW_FIFTEEN_ID, ALLOW_TEN_ID, APPROVAL_SUDO_BADGE_ID, APPROVAL_SUDO_WARNING_ID, dialog,
};
use super::diff::{DiffKind, line_diff};
use super::escape::visible_text;
use super::model::action_summary;
use super::queue::{MAX_PENDING_APPROVALS, PendingApprovalQueue};
use super::session::argument_rows as read_argument_rows;
use super::state::McpApprovalModal;
use super::transfer_preview::{transfer_rows, transfer_status};
use super::tunnel::argument_rows;
use super::write_preview::{MAX_CONTENT_PREVIEW_BYTES, MAX_CONTENT_PREVIEW_LINES, bound_content};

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
        recent_connected_at: Default::default(),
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
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        sudo_requested: false,
        call_id: None,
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
    assert!(matches!(
        authorize_call(
            &catalog,
            &call("start_tunnel", ToolClass::Write, Some("host-2")),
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

#[test]
fn line_diff_reports_removed_added_and_context_lines() {
    let diff = line_diff("a\nb\nc\n", "a\nB\nc\n");
    assert!(!diff.truncated);
    assert!(
        diff.lines
            .iter()
            .any(|line| line.kind == DiffKind::Removed && line.text == "b")
    );
    assert!(
        diff.lines
            .iter()
            .any(|line| line.kind == DiffKind::Added && line.text == "B")
    );
    assert!(
        diff.lines
            .iter()
            .any(|line| line.kind == DiffKind::Context && line.text == "a")
    );
    assert!(line_diff("same\n", "same\n").lines.is_empty());
    let inserted = line_diff("a\nc\n", "a\nb\nc\n");
    assert!(
        inserted
            .lines
            .iter()
            .any(|line| line.kind == DiffKind::Added && line.text == "b")
    );

    let control = line_diff("a\n", "a\r\u{001b}[31m\n");
    let added = control
        .lines
        .iter()
        .find(|line| line.kind == DiffKind::Added)
        .expect("added control line");
    assert!(visible_text(&added.text).contains("\\r\\x1b[31m"));
    assert!(!visible_text(&added.text).contains('\u{001b}'));
}

#[test]
fn line_diff_truncates_very_large_changes() {
    let old = "old\n".repeat(1500);
    let new = "new\n".repeat(1500);
    let diff = line_diff(&old, &new);
    assert!(diff.truncated);
    assert!(diff.lines.len() <= 2000);
}

#[test]
fn confirm_spec_carries_the_write_preview_without_mutating_arguments() {
    let catalog = confirm_catalog();
    let preview = WritePreview {
        path: "/etc/app.conf".to_string(),
        content_bytes: 4,
        is_new: false,
        previous_text: Some("old\n".to_string()),
        new_text: "new\n".to_string(),
    };
    let mut write = call("sftp_write", ToolClass::Write, Some("host-1"));
    write.arguments = serde_json::json!({ "path": "/etc/app.conf", "content": "new\n" });
    write.write_preview = Some(preview.clone());
    match authorize_call(&catalog, &write, &[], 1) {
        CallAuthorization::Confirm(spec) => {
            assert_eq!(spec.write_preview, Some(preview));
            assert!(spec.temporary_grant_eligible);
        }
        other => panic!("expected confirm, got {other:?}"),
    }
    assert!(write.arguments.get("write_preview").is_none());
}

fn tunnel_approval_prompt(tool_name: &str) -> McpApprovalRequest {
    McpApprovalRequest {
        request_id: "request-1".to_string(),
        connection_id: "connection-1".to_string(),
        tool_name: tool_name.to_string(),
        tool_class: ToolClass::Write,
        host_id: Some("host-1".to_string()),
        host_name: Some("prod-web".to_string()),
        host_group_path: Some("prod/web".to_string()),
        host_address: Some("10.0.1.21".to_string()),
        protected: false,
        temporary_grant_eligible: true,
        sudo: false,
        arguments: serde_json::json!({
            "id": "tunnel-1",
            "name": "db",
            "kind": "local",
            "bind_address": "127.0.0.1",
            "bind_port": 5432,
            "target_host": "db.internal",
            "target_port": 5432
        }),
        client_name: Some("codex".to_string()),
        client_version: Some("1.0".to_string()),
        parent_name: Some("shell".to_string()),
        reason: "Modifying files or state requires approval.".to_string(),
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        session_read_preview: None,
    }
}

#[test]
fn tunnel_approval_action_and_rows_name_the_tunnel_and_host() {
    let locale = Locale::new(Language::En);
    let prompt = tunnel_approval_prompt("start_tunnel");
    let action = action_summary(&locale, &prompt);
    assert!(!action.contains("Write files"), "{action}");
    assert!(action.contains("db"), "{action}");
    assert!(action.contains("tunnel-1"), "{action}");
    assert!(action.contains("prod-web"), "{action}");
    let rows = argument_rows(&locale, &prompt);
    let joined = rows
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "Tunnel name: db",
        "Tunnel id: tunnel-1",
        "Kind: local",
        "Bind address: 127.0.0.1",
        "Bind port: 5432",
        "Destination host: db.internal",
        "Destination port: 5432",
    ] {
        assert!(
            joined.contains(expected),
            "{expected} missing from {joined}"
        );
    }
    let stop = action_summary(&locale, &tunnel_approval_prompt("stop_tunnel"));
    assert!(stop.contains("Stop tunnel"), "{stop}");
    assert!(!stop.contains("Write files"), "{stop}");

    let mut control = prompt;
    control.arguments["name"] = serde_json::json!("bad\r\u{001b}[31m");
    let rows = argument_rows(&locale, &control);
    let shown = rows
        .iter()
        .map(|(_, value)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(shown.contains("\\r\\x1b[31m"), "{shown}");
    assert!(!shown.contains('\u{001b}'));
}

#[test]
fn session_write_always_confirms_even_when_fully_trusted_and_carries_the_tail_preview() {
    let mut catalog = confirm_catalog();
    catalog.settings.access_ceiling = McpAccessLevel::FullyTrusted;
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::FullyTrusted);
    let preview = SessionWritePreview {
        session_id: "tab-1".to_string(),
        tail: "last prompt line [redacted]\n$ ".to_string(),
        text: "echo hi\n".to_string(),
    };
    let mut call = call("send_to_session", ToolClass::SessionWrite, Some("host-1"));
    call.arguments = serde_json::json!({ "session": "tab-1", "text": "echo hi\n" });
    call.session_preview = Some(preview.clone());
    let forged = TemporaryGrant {
        host_id: "host-1".to_string(),
        tool_class: ToolClass::SessionWrite,
        expires_at_secs: 2_000,
    };
    match authorize_call(&catalog, &call, &[forged], 1_100) {
        CallAuthorization::Confirm(spec) => {
            assert_eq!(spec.session_preview, Some(preview.clone()));
            assert!(!spec.temporary_grant_eligible);
            assert_eq!(
                spec.reason,
                "Writing to a terminal session requires approval and cannot be temporarily allowed."
            );
        }
        other => panic!("expected confirm, got {other:?}"),
    }

    let locale = Locale::new(Language::En);
    let prompt = McpApprovalRequest {
        request_id: "request-session".to_string(),
        connection_id: "conn-1".to_string(),
        tool_name: "send_to_session".to_string(),
        tool_class: ToolClass::SessionWrite,
        host_id: Some("host-1".to_string()),
        host_name: Some("prod-web".to_string()),
        host_group_path: Some("prod/web".to_string()),
        host_address: Some("10.0.1.21".to_string()),
        protected: false,
        temporary_grant_eligible: false,
        sudo: false,
        arguments: serde_json::json!({ "session": "tab-1", "text": "echo hi\n" }),
        client_name: Some("claude".to_string()),
        client_version: None,
        parent_name: None,
        reason:
            "Writing to a terminal session requires approval and cannot be temporarily allowed."
                .to_string(),
        write_preview: None,
        session_preview: Some(preview),
        transfer_preview: None,
        session_read_preview: None,
    };
    assert_eq!(
        prompt
            .session_preview
            .as_ref()
            .map(|preview| preview.tail.as_str()),
        Some("last prompt line [redacted]\n$ ")
    );
    let action = action_summary(&locale, &prompt);
    assert!(action.contains("prod-web"), "{action}");
    assert!(action.contains("Write to a session"), "{action}");
}

#[test]
fn sftp_action_summaries_are_distinct_and_keep_write_unchanged() {
    let locale = Locale::new(Language::En);
    let cases = [
        ("sftp_mkdir", "Create a directory on prod-web"),
        ("sftp_remove", "Delete a file or directory on prod-web"),
        (
            "sftp_rename",
            "Rename or move a file or directory on prod-web",
        ),
        ("sftp_write", "Write files on prod-web"),
    ];
    let mut actions = Vec::new();
    for (tool, expected) in cases {
        let mut prompt = tunnel_approval_prompt(tool);
        prompt.arguments = serde_json::json!({ "path": "/tmp/file" });
        let action = action_summary(&locale, &prompt);
        assert_eq!(action, expected, "{tool}");
        assert!(action.contains("prod-web"), "{tool}: {action}");
        actions.push(action);
    }
    assert_ne!(actions[0], actions[1]);
    assert_ne!(actions[1], actions[2]);
    assert_ne!(actions[0], actions[2]);
}

fn transfer_preview(
    direction: SftpTransferDirection,
    destination_exists: bool,
) -> SftpTransferPreview {
    SftpTransferPreview {
        direction,
        remote_path: "/srv/app/archive.tar".to_string(),
        local_path: "/Users/demo/Downloads/archive.tar".to_string(),
        size_bytes: 2048,
        destination_exists,
        overwrite: destination_exists,
    }
}

#[test]
fn sftp_transfer_actions_and_previews_show_paths_and_overwrite_status() {
    let locale = Locale::new(Language::En);
    let cases = [
        (
            TOOL_SFTP_DOWNLOAD,
            SftpTransferDirection::Download,
            false,
            "Download a file from prod-web",
            "Creates a new local file",
            false,
        ),
        (
            TOOL_SFTP_DOWNLOAD,
            SftpTransferDirection::Download,
            true,
            "Download a file from prod-web",
            "Overwrites an existing local file",
            true,
        ),
        (
            TOOL_SFTP_UPLOAD,
            SftpTransferDirection::Upload,
            false,
            "Upload a file to prod-web",
            "Creates a new remote file",
            false,
        ),
        (
            TOOL_SFTP_UPLOAD,
            SftpTransferDirection::Upload,
            true,
            "Upload a file to prod-web",
            "Overwrites an existing remote file",
            true,
        ),
    ];
    for (tool, direction, destination_exists, expected_action, expected_status, overwrite) in cases
    {
        let mut prompt = tunnel_approval_prompt(tool);
        prompt.arguments = serde_json::json!({
            "host": "prod-web",
            "remote_path": "/srv/app/archive.tar",
            "local_path": "/Users/demo/Downloads/archive.tar",
            "overwrite": overwrite
        });
        prompt.transfer_preview = Some(transfer_preview(direction, destination_exists));
        assert_eq!(action_summary(&locale, &prompt), expected_action, "{tool}");
        let preview = prompt
            .transfer_preview
            .as_ref()
            .expect("transfer preview present");
        let rows = transfer_rows(&locale, preview);
        let joined = rows
            .iter()
            .map(|(label, value)| format!("{label}: {value}"))
            .collect::<Vec<_>>()
            .join("\n");
        for expected in [
            "Remote path: /srv/app/archive.tar",
            "Local path: /Users/demo/Downloads/archive.tar",
            "Content size: 2048 bytes",
        ] {
            assert!(
                joined.contains(expected),
                "{expected} missing from {joined}"
            );
        }
        let status = transfer_status(&locale, preview);
        assert_eq!(status.label, expected_status, "{tool}");
        assert_eq!(status.overwrite, overwrite, "{tool}");
    }
}

#[test]
fn sftp_transfer_preview_escapes_control_characters_in_paths() {
    let locale = Locale::new(Language::En);
    let preview = SftpTransferPreview {
        direction: SftpTransferDirection::Download,
        remote_path: "/srv/\u{001b}[31mapp".to_string(),
        local_path: "/tmp/\u{202e}archive\r".to_string(),
        size_bytes: 12,
        destination_exists: false,
        overwrite: false,
    };
    let rows = transfer_rows(&locale, &preview);
    let joined = rows
        .iter()
        .map(|(_, value)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("/srv/\\x1b[31mapp"), "{joined}");
    assert!(joined.contains("/tmp/\\u{202e}archive\\r"), "{joined}");
    assert!(!joined.contains('\u{001b}'), "{joined}");
    assert!(!joined.contains('\u{202e}'), "{joined}");
}

#[test]
fn write_content_preview_keeps_short_text_and_bounds_lines_and_bytes() {
    let short = "first line\nsecond line\n";
    let bounded = bound_content(short);
    assert_eq!(bounded.text, short);
    assert!(!bounded.truncated);

    let many: String = (0..MAX_CONTENT_PREVIEW_LINES + 5)
        .map(|index| format!("line-{index}\n"))
        .collect();
    let bounded = bound_content(&many);
    assert!(bounded.truncated);
    assert_eq!(bounded.text.lines().count(), MAX_CONTENT_PREVIEW_LINES);
    assert!(bounded.text.starts_with("line-0\n"));

    let mut multibyte = "a".repeat(MAX_CONTENT_PREVIEW_BYTES - 1);
    multibyte.push('\u{00e9}');
    multibyte.push_str("tail");
    let bounded = bound_content(&multibyte);
    assert!(bounded.truncated);
    assert_eq!(bounded.text.len(), MAX_CONTENT_PREVIEW_BYTES - 1);
    assert_eq!(bounded.text, "a".repeat(MAX_CONTENT_PREVIEW_BYTES - 1));

    let exact = "a".repeat(MAX_CONTENT_PREVIEW_BYTES);
    let bounded = bound_content(&exact);
    assert!(!bounded.truncated);
    assert_eq!(bounded.text, exact);
}

#[test]
fn read_session_argument_rows_show_tab_mode_lines_and_escape_controls() {
    let locale = Locale::new(Language::En);
    let mut prompt = tunnel_approval_prompt("read_session");
    prompt.tool_class = ToolClass::SessionRead;
    prompt.arguments = serde_json::json!({ "session": "tab-1" });
    prompt.session_read_preview = Some(SessionReadPreview {
        session_id: "tab-\u{001b}[31m1".to_string(),
        title: "build\nlog\t\u{001b}[31m".to_string(),
        mode: SessionReadMode::LastCommand,
        lines: 250,
    });
    let rows = read_argument_rows(&locale, &prompt);
    let joined = rows
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "Tab: build log\\t\\x1b[31m (tab-\\x1b[31m1)",
        "Read mode: Previous command output",
        "Lines: Up to 250",
    ] {
        assert!(
            joined.contains(expected),
            "{expected} missing from {joined}"
        );
    }
    assert!(!joined.contains('\u{001b}'), "{joined}");
    assert!(!rows[0].1.contains('\n'), "{:?}", rows[0].1);

    prompt.session_read_preview = Some(SessionReadPreview {
        session_id: "tab-2".to_string(),
        title: "   ".to_string(),
        mode: SessionReadMode::Screen,
        lines: 1,
    });
    let rows = read_argument_rows(&locale, &prompt);
    assert_eq!(rows[0].1, "tab-2");
    assert_eq!(rows[1].1, "Current screen");
    assert_eq!(rows[2].1, "Up to 1");
}

#[test]
fn search_session_logs_approval_names_the_host_or_all_visible_sessions() {
    let locale = Locale::new(Language::En);
    let mut prompt = tunnel_approval_prompt(TOOL_SEARCH_SESSION_LOGS);
    prompt.tool_class = ToolClass::SessionRead;
    prompt.arguments = serde_json::json!({ "query": "needle" });
    assert_eq!(
        action_summary(&locale, &prompt),
        "Search session logs on prod-web"
    );

    prompt.host_id = None;
    prompt.host_name = None;
    assert_eq!(
        action_summary(&locale, &prompt),
        "Search session logs on all visible sessions"
    );
}

#[test]
fn search_session_logs_approval_shows_query_and_max_matches_with_escaping() {
    let locale = Locale::new(Language::En);
    let mut prompt = tunnel_approval_prompt(TOOL_SEARCH_SESSION_LOGS);
    prompt.tool_class = ToolClass::SessionRead;
    prompt.arguments = serde_json::json!({
        "query": "bad\r\u{001b}[31mneedle",
        "max_matches": 25
    });
    let rows = read_argument_rows(&locale, &prompt);
    let joined = rows
        .iter()
        .map(|(label, value)| format!("{label}: {value}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(joined.contains("Query: bad\\r\\x1b[31mneedle"), "{joined}");
    assert!(joined.contains("Max matches: 25"), "{joined}");
    assert!(!joined.contains('\u{001b}'), "{joined}");

    prompt.arguments = serde_json::json!({ "query": "only-query" });
    let rows = read_argument_rows(&locale, &prompt);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "Query");
    assert_eq!(rows[0].1, "only-query");
}

#[test]
fn run_command_many_approval_uses_exec_action_and_keeps_command_and_protected_banner() {
    let mut catalog = confirm_catalog();
    catalog.grants.protected_hosts.push("host-1".to_string());
    let mut call = call(TOOL_RUN_COMMAND_MANY, ToolClass::Exec, Some("host-1"));
    call.arguments = serde_json::json!({
        "command": "uptime",
        "stdin": "input\n",
        "cwd": "/srv",
        "timeout_secs": 30
    });
    let spec = match authorize_call(&catalog, &call, &[], 1) {
        CallAuthorization::Confirm(spec) => spec,
        other => panic!("expected confirm, got {other:?}"),
    };
    assert_eq!(spec.tool_class, ToolClass::Exec);
    assert!(spec.protected);

    let locale = Locale::new(Language::En);
    let mut prompt = tunnel_approval_prompt(TOOL_RUN_COMMAND_MANY);
    prompt.tool_class = ToolClass::Exec;
    prompt.protected = spec.protected;
    prompt.arguments = call.arguments;
    assert_eq!(
        action_summary(&locale, &prompt),
        "Run a command on prod-web"
    );
    assert!(prompt.protected);
    assert_eq!(prompt.arguments["command"], "uptime");
    assert_eq!(prompt.arguments["stdin"], "input\n");
    assert_eq!(prompt.arguments["cwd"], "/srv");
    assert_eq!(prompt.arguments["timeout_secs"], 30);
}

struct SudoApprovalProbe {
    prompt: McpApprovalRequest,
    locale: Entity<Locale>,
    modal: McpApprovalModal,
}

impl ApprovalDialogActions for SudoApprovalProbe {
    fn answer_mcp_approval(
        &mut self,
        _decision: ApprovalDecision,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    fn toggle_mcp_approval_diff(&mut self, _cx: &mut Context<Self>) {}

    fn deny_all_mcp_approvals(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
}

impl Render for SudoApprovalProbe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(dialog(
            DARK,
            &self.locale,
            &self.prompt,
            1,
            &self.modal,
            window,
            cx,
        ))
    }
}

#[gpui_kit::test]
fn sudo_approval_shows_badge_and_warning_hides_temporary_grants_and_keeps_deny_focus(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let mut prompt = tunnel_approval_prompt("run_command");
    prompt.tool_class = ToolClass::Exec;
    prompt.temporary_grant_eligible = false;
    prompt.sudo = true;
    prompt.arguments = serde_json::json!({ "command": "systemctl restart app" });
    let locale = cx.new(|_| Locale::new(Language::En));
    let (probe, visual) = cx.add_window_view(move |_, cx| SudoApprovalProbe {
        prompt,
        locale,
        modal: McpApprovalModal::new(cx),
    });
    visual.update(|window, cx| {
        probe.update(cx, |probe, cx| probe.modal.deny.focus(window, cx));
    });
    visual.update(|window, cx| window.render_frame(cx));
    visual.update(|window, cx| {
        assert!(window.find(APPROVAL_SUDO_BADGE_ID).visible());
        assert!(window.find(APPROVAL_SUDO_WARNING_ID).visible());
        assert!(window.try_find(ALLOW_TEN_ID).is_none());
        assert!(window.try_find(ALLOW_FIFTEEN_ID).is_none());
        assert!(probe.read(cx).modal.deny.is_focused(window));
    });
}
