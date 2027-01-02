use rusqlite::Connection;

use super::retention::cleanup;
use super::store::{delete_all, insert, list};
use super::{
    ARGUMENT_SUMMARY_CHARS, AuditAuthorization, AuditFilter, AuditRecord, AuditRecordInput,
    AuditResult, COMMAND_TEXT_MAX_BYTES, DAY_MS, build_record, output_sha256,
};
use crate::db::Database;

fn input(tool: &str, arguments: serde_json::Value) -> AuditRecordInput {
    AuditRecordInput {
        created_at_ms: 1_000,
        connection_id: "conn-1".to_string(),
        client_name: Some("claude-code".to_string()),
        client_version: Some("1.0.0".to_string()),
        parent_name: Some("shell".to_string()),
        is_remote: false,
        remote_addr: None,
        tool: tool.to_string(),
        host_id: None,
        host_name: None,
        arguments,
        authorization: AuditAuthorization::Allowed,
        deny_reason: None,
        result: AuditResult::Success,
        error_text: None,
        exit_status: None,
        output_text: Some("ok".to_string()),
        duration_ms: 12,
    }
}

fn insert_input(
    connection: &Connection,
    record: &AuditRecordInput,
    prefix_bytes: u64,
) -> AuditRecord {
    let record = build_record(record, prefix_bytes);
    let id = insert(connection, &record).expect("insert audit record");
    AuditRecord { id, ..record }
}

fn audit_connection() -> Connection {
    let connection = Connection::open_in_memory().expect("open database");
    connection
        .execute_batch(include_str!("../../../migrations/0014_mcp_audit_logs.sql"))
        .expect("create audit table");
    connection
        .execute_batch(include_str!(
            "../../../migrations/0015_mcp_audit_remote_and_paging.sql"
        ))
        .expect("add remote audit columns and paging index");
    connection
}

#[test]
fn insert_and_list_are_newest_first_with_total_count() {
    let connection = audit_connection();

    let mut older = input("list_hosts", serde_json::json!({}));
    older.created_at_ms = 1_000;
    let mut newer = input("get_host", serde_json::json!({ "host": "host-1" }));
    newer.created_at_ms = 2_000;
    let older = insert_input(&connection, &older, 0);
    let newer = insert_input(&connection, &newer, 0);

    let page = list(&connection, &AuditFilter::default()).expect("list audit records");
    assert_eq!(page.total, 2);
    assert_eq!(page.rows.len(), 2);
    assert_eq!(page.rows[0].id, newer.id);
    assert_eq!(page.rows[1].id, older.id);
    assert_eq!(page.rows[0].tool, "get_host");
    assert_eq!(page.rows[1].tool, "list_hosts");
}

#[test]
fn list_filters_by_host_client_and_result() {
    let connection = audit_connection();

    let mut web = input("run_command", serde_json::json!({ "command": "uptime" }));
    web.host_id = Some("host-1".to_string());
    web.host_name = Some("prod-web-1".to_string());
    web.client_name = Some("claude-code".to_string());
    web.result = AuditResult::Success;
    let mut db = input("run_command", serde_json::json!({ "command": "df" }));
    db.host_id = Some("host-2".to_string());
    db.host_name = Some("staging-db".to_string());
    db.client_name = Some("codex".to_string());
    db.result = AuditResult::Failure;
    let mut denied = input("run_command", serde_json::json!({ "command": "rm" }));
    denied.host_id = Some("host-3".to_string());
    denied.host_name = Some("prod-db".to_string());
    denied.client_name = Some("claude-code".to_string());
    denied.authorization = AuditAuthorization::Denied;
    denied.result = AuditResult::Denied;

    insert_input(&connection, &web, 0);
    insert_input(&connection, &db, 0);
    insert_input(&connection, &denied, 0);

    let by_host = list(
        &connection,
        &AuditFilter {
            host: Some("prod".to_string()),
            ..AuditFilter::default()
        },
    )
    .expect("filter by host");
    assert_eq!(by_host.total, 2);
    assert!(by_host.rows.iter().all(|row| {
        row.host_name
            .as_deref()
            .is_some_and(|name| name.contains("prod"))
    }));

    let by_client = list(
        &connection,
        &AuditFilter {
            client: Some("codex".to_string()),
            ..AuditFilter::default()
        },
    )
    .expect("filter by client");
    assert_eq!(by_client.total, 1);
    assert_eq!(by_client.rows[0].host_name.as_deref(), Some("staging-db"));

    let by_result = list(
        &connection,
        &AuditFilter {
            result: Some(AuditResult::Denied),
            ..AuditFilter::default()
        },
    )
    .expect("filter by result");
    assert_eq!(by_result.total, 1);
    assert_eq!(by_result.rows[0].result, AuditResult::Denied);

    let combined = list(
        &connection,
        &AuditFilter {
            host: Some("prod".to_string()),
            client: Some("claude".to_string()),
            result: Some(AuditResult::Success),
            ..AuditFilter::default()
        },
    )
    .expect("filter by all fields");
    assert_eq!(combined.total, 1);
    assert_eq!(combined.rows[0].host_name.as_deref(), Some("prod-web-1"));
}

#[test]
fn retention_removes_old_rows_and_keeps_recent_ones() {
    let connection = audit_connection();

    let now = 100 * DAY_MS;
    let mut old = input("list_hosts", serde_json::json!({}));
    old.created_at_ms = now - 31 * DAY_MS;
    let mut recent = input("list_hosts", serde_json::json!({}));
    recent.created_at_ms = now - 29 * DAY_MS;
    insert_input(&connection, &old, 0);
    insert_input(&connection, &recent, 0);

    let deleted = cleanup(&connection, 30, now).expect("cleanup");
    assert_eq!(deleted, 1);
    let page = list(&connection, &AuditFilter::default()).expect("list after cleanup");
    assert_eq!(page.total, 1);
    assert_eq!(page.rows[0].created_at_ms, recent.created_at_ms);
}

#[test]
fn retention_zero_disables_cleanup() {
    let connection = audit_connection();

    let now = 100 * DAY_MS;
    let mut old = input("list_hosts", serde_json::json!({}));
    old.created_at_ms = now - 999 * DAY_MS;
    insert_input(&connection, &old, 0);

    let deleted = cleanup(&connection, 0, now).expect("cleanup disabled");
    assert_eq!(deleted, 0);
    let page = list(&connection, &AuditFilter::default()).expect("list after cleanup");
    assert_eq!(page.total, 1);
}

#[test]
fn delete_all_removes_every_row() {
    let connection = audit_connection();
    let record = input("list_hosts", serde_json::json!({}));
    insert_input(&connection, &record, 0);
    assert_eq!(delete_all(&connection).expect("clear audit log"), 1);
    let page = list(&connection, &AuditFilter::default()).expect("list after clear");
    assert_eq!(page.total, 0);
    assert!(page.rows.is_empty());
}

#[test]
fn long_commands_are_truncated_to_four_kibibytes_but_summary_is_200_chars() {
    let command = "a".repeat(COMMAND_TEXT_MAX_BYTES + 900);
    let record = build_record(
        &input("run_command", serde_json::json!({ "command": command })),
        0,
    );
    let text = record.command_text.expect("command text");
    assert_eq!(text.len(), COMMAND_TEXT_MAX_BYTES);
    assert_eq!(record.argument_summary.len(), ARGUMENT_SUMMARY_CHARS);
}

#[test]
fn sudo_run_command_audit_summary_is_marked_without_password() {
    let password = "sudo-secret-password-value";
    let record = build_record(
        &input(
            "run_command",
            serde_json::json!({
                "command": "systemctl restart nginx",
                "sudo": true,
                "sudo_password": password,
                "password": password
            }),
        ),
        0,
    );
    assert!(
        record.argument_summary.starts_with("[sudo] "),
        "{}",
        record.argument_summary
    );
    assert_eq!(
        record.command_text.as_deref(),
        Some("[sudo] systemctl restart nginx")
    );
    assert!(!record.argument_summary.contains(password));
    assert!(
        !record
            .command_text
            .as_deref()
            .unwrap_or_default()
            .contains(password)
    );
}

#[test]
fn command_text_is_only_stored_for_run_command() {
    let record = build_record(
        &input("list_hosts", serde_json::json!({ "command": "uptime" })),
        0,
    );
    assert!(record.command_text.is_none());
    assert_eq!(record.argument_summary, "uptime");
}

#[test]
fn run_snippet_stores_the_rendered_command_text() {
    let record = build_record(
        &input(
            "run_snippet",
            serde_json::json!({
                "snippet": "disk",
                "snippet_name": "Disk usage",
                "command": "df -h /var"
            }),
        ),
        0,
    );
    assert_eq!(record.command_text.as_deref(), Some("df -h /var"));
    assert_eq!(record.argument_summary, "df -h /var");
}

#[test]
fn secret_looking_argument_values_are_redacted_in_the_summary() {
    let record = build_record(
        &input(
            "list_hosts",
            serde_json::json!({
                "password": "hunter2",
                "passphrase": "letmein",
                "private_key": "-----BEGIN PRIVATE KEY-----",
                "api_token": "tok-123",
                "client_secret": "shh",
                "query": "prod",
                "nested": { "password": "nested-secret", "group": "web" }
            }),
        ),
        0,
    );
    for forbidden in [
        "hunter2",
        "letmein",
        "BEGIN PRIVATE KEY",
        "tok-123",
        "shh",
        "nested-secret",
    ] {
        assert!(
            !record.argument_summary.contains(forbidden),
            "summary leaked {forbidden}: {}",
            record.argument_summary
        );
    }
    assert_eq!(
        record.argument_summary.matches("[redacted]").count(),
        6,
        "{}",
        record.argument_summary
    );
    assert!(record.argument_summary.contains("prod"));
}

#[test]
fn output_digest_and_prefix_follow_the_settings_and_hard_cap() {
    let mut value = input("list_hosts", serde_json::json!({}));
    value.output_text = Some("hello world".to_string());
    let no_prefix = build_record(&value, 0);
    assert_eq!(no_prefix.output_bytes, Some(11));
    assert_eq!(no_prefix.output_sha256, Some(output_sha256("hello world")));
    assert!(no_prefix.output_prefix.is_none());

    let with_prefix = build_record(&value, 5);
    assert_eq!(with_prefix.output_prefix.as_deref(), Some("hello"));

    let huge = "x".repeat(70_000);
    value.output_text = Some(huge);
    let capped = build_record(&value, 100_000);
    assert_eq!(
        capped.output_prefix.as_ref().map(String::len),
        Some(super::OUTPUT_PREFIX_MAX_BYTES as usize)
    );
}

#[test]
fn failed_calls_do_not_store_output_digest_or_prefix() {
    let mut value = input("run_command", serde_json::json!({ "command": "false" }));
    value.result = AuditResult::Failure;
    value.error_text = Some("failed".to_string());
    let record = build_record(&value, 100);
    assert!(record.output_bytes.is_none());
    assert!(record.output_sha256.is_none());
    assert!(record.output_prefix.is_none());
}

#[test]
fn migration_installs_version_15_and_the_audit_table() {
    let database = Database::open_in_memory().expect("open database");
    let connection = database.lock().expect("lock database");
    let version: i64 = connection
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 15",
            [],
            |row| row.get(0),
        )
        .expect("read schema version");
    assert_eq!(version, 15);
    let table_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'mcp_audit_logs'",
            [],
            |row| row.get(0),
        )
        .expect("read schema");
    assert_eq!(table_count, 1);
    let columns: Vec<String> = connection
        .prepare("PRAGMA table_info(mcp_audit_logs)")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()
        })
        .expect("read audit columns");
    for expected in [
        "id",
        "created_at_ms",
        "connection_id",
        "client_name",
        "client_version",
        "parent_name",
        "is_remote",
        "remote_addr",
        "tool",
        "host_id",
        "host_name",
        "argument_summary",
        "command_text",
        "authorization",
        "deny_reason",
        "approved",
        "result",
        "error_text",
        "exit_status",
        "output_bytes",
        "output_sha256",
        "output_prefix",
        "duration_ms",
    ] {
        assert!(
            columns.iter().any(|column| column == expected),
            "missing column {expected}"
        );
    }
    let indexes: Vec<String> = connection
        .prepare(
            "SELECT name FROM sqlite_master \
             WHERE type = 'index' AND tbl_name = 'mcp_audit_logs' ORDER BY name",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
        })
        .expect("read audit indexes");
    for expected in [
        "idx_mcp_audit_logs_created_at_ms",
        "idx_mcp_audit_logs_host_id",
        "idx_mcp_audit_logs_client_name",
        "idx_mcp_audit_logs_result",
        "idx_mcp_audit_logs_created_id",
    ] {
        assert!(indexes.iter().any(|index| index == expected));
    }
}

#[test]
fn remote_metadata_is_stored_and_blank_addresses_are_cleared() {
    let connection = audit_connection();
    let mut remote = input("list_hosts", serde_json::json!({}));
    remote.is_remote = true;
    remote.remote_addr = Some("  192.168.1.20:54321  ".to_string());
    let stored = insert_input(&connection, &remote, 0);

    let page = list(&connection, &AuditFilter::default()).expect("list remote record");
    assert_eq!(page.total, 1);
    let row = &page.rows[0];
    assert_eq!(row.id, stored.id);
    assert!(row.is_remote);
    assert_eq!(row.remote_addr.as_deref(), Some("192.168.1.20:54321"));

    let mut blank = input("list_hosts", serde_json::json!({}));
    blank.is_remote = true;
    blank.remote_addr = Some("   ".to_string());
    let blank_record = build_record(&blank, 0);
    assert!(blank_record.remote_addr.is_none());
}

#[test]
fn remote_only_filter_excludes_local_calls() {
    let connection = audit_connection();
    let mut local = input("list_hosts", serde_json::json!({}));
    local.created_at_ms = 1_000;
    let mut remote = input("list_hosts", serde_json::json!({}));
    remote.created_at_ms = 2_000;
    remote.is_remote = true;
    remote.remote_addr = Some("10.0.0.5:40000".to_string());
    let local = insert_input(&connection, &local, 0);
    let remote = insert_input(&connection, &remote, 0);

    let filtered = list(
        &connection,
        &AuditFilter {
            remote_only: true,
            ..AuditFilter::default()
        },
    )
    .expect("filter remote calls");
    assert_eq!(filtered.total, 1);
    assert_eq!(filtered.rows.len(), 1);
    assert_eq!(filtered.rows[0].id, remote.id);
    assert!(filtered.rows[0].is_remote);

    let all = list(&connection, &AuditFilter::default()).expect("list all calls");
    assert_eq!(all.total, 2);
    assert_eq!(all.rows[0].id, remote.id);
    assert_eq!(all.rows[1].id, local.id);
}

#[test]
fn offset_skips_newest_rows_and_total_ignores_offset() {
    let connection = audit_connection();
    for (created_at_ms, is_remote) in [(1_000, true), (2_000, true), (3_000, true), (4_000, false)]
    {
        let mut record = input("list_hosts", serde_json::json!({}));
        record.created_at_ms = created_at_ms;
        record.is_remote = is_remote;
        insert_input(&connection, &record, 0);
    }

    let first = list(&connection, &AuditFilter::default()).expect("first page");
    assert_eq!(first.total, 4);
    assert_eq!(first.rows.len(), 4);

    let second = list(
        &connection,
        &AuditFilter {
            offset: 1,
            ..AuditFilter::default()
        },
    )
    .expect("offset page");
    assert_eq!(second.total, 4);
    assert_eq!(
        second
            .rows
            .iter()
            .map(|row| row.created_at_ms)
            .collect::<Vec<_>>(),
        vec![3_000, 2_000, 1_000]
    );

    let remote_second = list(
        &connection,
        &AuditFilter {
            remote_only: true,
            offset: 1,
            ..AuditFilter::default()
        },
    )
    .expect("filtered offset page");
    assert_eq!(remote_second.total, 3);
    assert_eq!(
        remote_second
            .rows
            .iter()
            .map(|row| row.created_at_ms)
            .collect::<Vec<_>>(),
        vec![2_000, 1_000]
    );

    let beyond = list(
        &connection,
        &AuditFilter {
            offset: 99,
            ..AuditFilter::default()
        },
    )
    .expect("offset past the end");
    assert_eq!(beyond.total, 4);
    assert!(beyond.rows.is_empty());
}

#[test]
fn backup_sources_do_not_reference_the_audit_table() {
    // Backup export and snapshot enumerate their tables explicitly, so the
    // audit table belongs only to this module. This source scan guards against
    // accidentally adding it to the backup path without a real export test.
    for source in [
        include_str!("../../backup/export.rs"),
        include_str!("../../backup/snapshot.rs"),
    ] {
        assert!(!source.contains("mcp_audit_logs"));
    }
}

#[test]
fn sftp_write_summary_hashes_content_without_storing_the_body() {
    let body = "server { listen 80; secret_token = \"do-not-log-this\"; }\n";
    let record = build_record(
        &input(
            "sftp_write",
            serde_json::json!({
                "path": "/etc/nginx/nginx.conf",
                "content": body
            }),
        ),
        0,
    );
    assert!(record.command_text.is_none());
    assert!(
        record.argument_summary.contains("/etc/nginx/nginx.conf"),
        "{}",
        record.argument_summary
    );
    assert!(
        record
            .argument_summary
            .contains(&format!("{} bytes", body.len())),
        "{}",
        record.argument_summary
    );
    assert!(
        record.argument_summary.contains(&output_sha256(body)),
        "{}",
        record.argument_summary
    );
    assert!(!record.argument_summary.contains("secret_token"));
    assert!(!record.argument_summary.contains("do-not-log-this"));
    assert!(record.argument_summary.chars().count() <= ARGUMENT_SUMMARY_CHARS);

    let sanitized = build_record(
        &input(
            "sftp_write",
            serde_json::json!({
                "path": "/etc/nginx/nginx.conf",
                "content_bytes": body.len(),
                "content_sha256": output_sha256(body)
            }),
        ),
        0,
    );
    assert_eq!(sanitized.argument_summary, record.argument_summary);
}

#[test]
fn send_to_session_summary_hashes_text_without_storing_the_body() {
    let body = "sudo systemctl restart app\nsecret-token-value\n";
    let record = build_record(
        &input(
            "send_to_session",
            serde_json::json!({ "session": "tab-1", "text": body }),
        ),
        0,
    );
    assert!(record.command_text.is_none());
    assert!(record.argument_summary.contains("tab-1"));
    assert!(
        record
            .argument_summary
            .contains(&format!("{} bytes", body.len())),
        "{}",
        record.argument_summary
    );
    assert!(record.argument_summary.contains(&output_sha256(body)));
    assert!(!record.argument_summary.contains("secret-token-value"));
    assert!(!record.argument_summary.contains("systemctl"));

    let sanitized = build_record(
        &input(
            "send_to_session",
            serde_json::json!({
                "session": "tab-1",
                "text_bytes": body.len(),
                "text_sha256": output_sha256(body)
            }),
        ),
        0,
    );
    assert_eq!(sanitized.argument_summary, record.argument_summary);
}

#[test]
fn run_command_many_stores_command_text_without_stdin() {
    let command = "systemctl status nginx";
    let record = build_record(
        &input(
            "run_command_many",
            serde_json::json!({
                "hosts": ["host-1", "host-2"],
                "command": command,
                "stdin": "secret-stdin-payload"
            }),
        ),
        0,
    );
    assert_eq!(record.command_text.as_deref(), Some(command));
    assert_eq!(record.argument_summary, command);
    assert!(!record.argument_summary.contains("secret-stdin-payload"));

    let long_command = "a".repeat(COMMAND_TEXT_MAX_BYTES + 900);
    let truncated = build_record(
        &input(
            "run_command_many",
            serde_json::json!({
                "hosts": ["host-1", "host-2"],
                "command": long_command,
                "stdin": "secret-stdin-payload"
            }),
        ),
        0,
    );
    assert_eq!(
        truncated.command_text.as_ref().map(String::len),
        Some(COMMAND_TEXT_MAX_BYTES)
    );
    assert_eq!(truncated.argument_summary.len(), ARGUMENT_SUMMARY_CHARS);

    let without_command = build_record(
        &input(
            "run_command_many",
            serde_json::json!({
                "hosts": ["host-1"],
                "stdin": "secret-stdin-payload"
            }),
        ),
        0,
    );
    assert!(without_command.command_text.is_none());
    assert!(
        !without_command
            .argument_summary
            .contains("secret-stdin-payload")
    );
}
