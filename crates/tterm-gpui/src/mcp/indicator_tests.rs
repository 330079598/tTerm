//! Tests for the activity indicator's pure labels and display model.

use tterm_core::i18n::language::Language;
use tterm_core::mcp::ToolClass;
use tterm_mcp::endpoint::activity::{
    ActivityCall, ActivityClient, ActivityGrant, McpActivitySnapshot,
};

use super::indicator::{IndicatorModel, client_labels, grant_rows, hover_text, safe_display};
use crate::locale::Locale;

const COMMAND_MARKER: &str = "rm -rf /srv/secret-command";

fn client(name: Option<&str>) -> ActivityClient {
    ActivityClient {
        connection_id: "conn-1".to_string(),
        client_name: name.map(str::to_string),
        client_version: Some("1.0".to_string()),
        parent_name: None,
        connected_at: 100,
        call_count: 1,
        is_remote: false,
        remote_addr: None,
    }
}

fn snapshot(
    clients: Vec<ActivityClient>,
    calls: Vec<ActivityCall>,
    grants: Vec<ActivityGrant>,
) -> McpActivitySnapshot {
    McpActivitySnapshot {
        enabled: true,
        listening: true,
        clients,
        active_calls: calls,
        active_grants: grants,
    }
}

#[test]
fn indicator_hides_without_clients_and_animates_during_a_call() {
    let empty = snapshot(Vec::new(), Vec::new(), Vec::new());
    assert_eq!(
        IndicatorModel::from_snapshot(&empty),
        IndicatorModel {
            visible: false,
            animating: false,
        }
    );

    let connected = snapshot(vec![client(Some("Claude Code"))], Vec::new(), Vec::new());
    assert_eq!(
        IndicatorModel::from_snapshot(&connected),
        IndicatorModel {
            visible: true,
            animating: false,
        }
    );

    let running = snapshot(
        vec![client(Some("Claude Code"))],
        vec![ActivityCall {
            connection_id: "conn-1".to_string(),
            client_name: Some("Claude Code".to_string()),
            tool_name: "run_command".to_string(),
            host_name: Some("prod-web-1".to_string()),
        }],
        Vec::new(),
    );
    assert_eq!(
        IndicatorModel::from_snapshot(&running),
        IndicatorModel {
            visible: true,
            animating: true,
        }
    );
}

#[test]
fn hover_and_popover_text_escape_hostile_names_and_omit_commands() {
    let locale = Locale::new(Language::En);
    let hostile = "Evil\n\u{001b}[31m\u{202e}";
    let snapshot = snapshot(
        vec![client(Some(hostile))],
        vec![ActivityCall {
            connection_id: "conn-1".to_string(),
            client_name: Some(hostile.to_string()),
            tool_name: "run_command".to_string(),
            host_name: Some("prod-web-1".to_string()),
        }],
        vec![ActivityGrant {
            connection_id: "conn-1".to_string(),
            client_name: Some(hostile.to_string()),
            host_id: "host-1".to_string(),
            host_name: Some("prod-web-1".to_string()),
            tool_class: ToolClass::Exec,
            expires_at_secs: 1_600,
        }],
    );

    let hover = hover_text(&locale, &snapshot).expect("hover while a call is active");
    assert!(hover.contains("running a command on prod-web-1"), "{hover}");
    assert!(
        hover.contains("\\x1b[31m"),
        "the ESC sequence is visible: {hover}"
    );
    assert!(
        hover.contains("\\u{202e}"),
        "the bidi override is visible: {hover}"
    );
    assert!(
        !hover.contains('\u{001b}'),
        "raw ESC must not reach text: {hover}"
    );
    assert!(
        !hover.contains('\u{202e}'),
        "raw bidi must not reach text: {hover}"
    );
    assert!(!hover.contains('\n'), "a name stays on one line: {hover}");
    assert!(!hover.contains("run_command"), "{hover}");
    assert!(!hover.contains(COMMAND_MARKER), "{hover}");

    let clients = client_labels(&locale, &snapshot);
    assert_eq!(clients.len(), 1);
    assert!(clients[0].contains("\\x1b[31m"), "{}", clients[0]);
    assert!(!clients[0].contains(COMMAND_MARKER));

    let rows = grant_rows(&locale, &snapshot, 1_001);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].countdown, "9:59");
    assert_eq!(rows[0].tool, "Commands");
    assert!(rows[0].client.contains("\\x1b[31m"), "{}", rows[0].client);
    assert_eq!(rows[0].host, "prod-web-1");
    assert!(!rows[0].client.contains(COMMAND_MARKER));
}

#[test]
fn a_missing_client_name_uses_the_neutral_fallback() {
    let locale = Locale::new(Language::En);
    let data = snapshot(vec![client(None)], Vec::new(), Vec::new());
    assert_eq!(
        hover_text(&locale, &data).as_deref(),
        Some("AI client is connected")
    );
    assert_eq!(client_labels(&locale, &data), vec!["AI client"]);
    let empty = snapshot(Vec::new(), Vec::new(), Vec::new());
    assert_eq!(hover_text(&locale, &empty), None);
}

#[test]
fn long_self_reported_names_are_length_limited() {
    let long = "A".repeat(200);
    let shown = safe_display(Some(&long), "AI client");
    assert_eq!(shown.chars().count(), 65);
    assert!(shown.ends_with('…'));
}
