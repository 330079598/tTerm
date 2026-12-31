//! Tests for remote audit markers, remote-only filtering, pagination and details.

use std::sync::{Mutex, MutexGuard, OnceLock};

use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt as _;
use tterm_core::config::AppConfig;
use tterm_core::mcp::audit::store::insert;
use tterm_core::mcp::audit::{
    AuditAuthorization, AuditRecord, AuditRecordInput, AuditResult, build_record,
};

use crate::settings::mcp::{
    AUDIT_CLIENT_FILTER_ID, AUDIT_FILTER_REMOTE_ID, AUDIT_LOAD_MORE_ID, AUDIT_REMOTE_BADGE_PREFIX,
    MCP_TAB_AUDIT_ID,
};

use super::{click, harness, open_mcp_tab, press, type_search, wait_until};

/// Serializes UI tests that share the global `mcp_audit_logs` SQLite table.
pub(super) fn lock_audit_db() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn hardening_record(
    marker: &str,
    client: &str,
    is_remote: bool,
    remote_addr: Option<&str>,
) -> AuditRecord {
    build_record(
        &AuditRecordInput {
            created_at_ms: tterm_core::ssh::store::now_unix_ms(),
            connection_id: "test-connection".to_string(),
            client_name: Some(client.to_string()),
            client_version: Some("1.0.0".to_string()),
            parent_name: Some("test".to_string()),
            is_remote,
            remote_addr: remote_addr.map(str::to_string),
            tool: "run_command".to_string(),
            host_id: Some("host-audit".to_string()),
            host_name: Some("prod-web-1".to_string()),
            arguments: serde_json::json!({ "command": marker }),
            authorization: AuditAuthorization::Allowed,
            deny_reason: None,
            result: AuditResult::Success,
            error_text: None,
            exit_status: Some(0),
            output_text: Some("ok".to_string()),
            duration_ms: 5,
        },
        0,
    )
}

#[gpui_kit::test]
fn the_audit_view_marks_remote_calls_and_filters_to_remote_only(cx: &mut TestAppContext) {
    let _guard = lock_audit_db();
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let suffix = tterm_core::ssh::store::now_unix_ms();
    let client = format!("audit-remote-filter-{suffix}");
    let local = hardening_record(&format!("local-{suffix}"), &client, false, None);
    let remote = hardening_record(
        &format!("remote-{suffix}"),
        &client,
        true,
        Some("192.168.1.25:51234"),
    );
    let local_id = tterm_core::db::write(|transaction| insert(transaction, &local))
        .expect("insert the local audit row");
    let remote_id = tterm_core::db::write(|transaction| insert(transaction, &remote))
        .expect("insert the remote audit row");
    let mut harness = harness(cx, AppConfig::default());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(32000.0)));
    let page = open_mcp_tab(&mut harness, MCP_TAB_AUDIT_ID);
    wait_until("the initial audit load to finish", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded && !state.audit_loading
        })
    });
    click(harness.visual, AUDIT_CLIENT_FILTER_ID);
    type_search(&mut harness, &client);
    press(harness.visual, "enter");
    wait_until("the filtered audit rows to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded
                && !state.audit_loading
                && state.audit_total == 2
                && state.audit_rows.len() == 2
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    let remote_badge: &'static str =
        Box::leak(format!("{AUDIT_REMOTE_BADGE_PREFIX}{remote_id}").into_boxed_str());
    let local_badge: &'static str =
        Box::leak(format!("{AUDIT_REMOTE_BADGE_PREFIX}{local_id}").into_boxed_str());
    assert!(
        harness.visual.debug_bounds(remote_badge).is_some(),
        "the remote audit row should show its remote badge"
    );
    assert!(
        harness.visual.debug_bounds(local_badge).is_none(),
        "the local audit row must not show a remote badge"
    );

    click(harness.visual, AUDIT_FILTER_REMOTE_ID);
    wait_until("the remote-only audit rows to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded
                && !state.audit_loading
                && state.audit_remote_only
                && state.audit_total == 1
                && state.audit_rows.len() == 1
        })
    });
    harness.visual.update(|_, cx| {
        let state = page.read(cx).state();
        assert!(state.audit_remote_only);
        assert_eq!(state.audit_rows.len(), 1);
        assert_eq!(state.audit_rows[0].id, remote_id);
        assert!(state.audit_rows[0].is_remote);
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_audit_view_loads_more_pages_until_all_rows_are_shown(cx: &mut TestAppContext) {
    let _guard = lock_audit_db();
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let suffix = tterm_core::ssh::store::now_unix_ms();
    let client = format!("audit-pagination-{suffix}");
    // Endpoint startup can prune expired records concurrently in the shared test database.
    let base = suffix;
    tterm_core::db::write(|transaction| {
        for index in 0..205 {
            let mut record = hardening_record(&format!("page-row-{index}"), &client, false, None);
            record.created_at_ms = base - index;
            let _ = insert(transaction, &record)?;
        }
        Ok(())
    })
    .expect("insert the paginated audit rows");

    let mut harness = harness(cx, AppConfig::default());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(32000.0)));
    let page = open_mcp_tab(&mut harness, MCP_TAB_AUDIT_ID);
    wait_until("the initial audit load to finish", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded && !state.audit_loading
        })
    });
    click(harness.visual, AUDIT_CLIENT_FILTER_ID);
    type_search(&mut harness, &client);
    press(harness.visual, "enter");
    wait_until("the first audit page to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded
                && !state.audit_loading
                && state.audit_total == 205
                && state.audit_rows.len() == 200
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(AUDIT_LOAD_MORE_ID).is_some(),
        "the first page should offer the load-more button"
    );

    click(harness.visual, AUDIT_LOAD_MORE_ID);
    wait_until("the remaining audit rows to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let state = page.read(cx).state();
            state.audit_loaded
                && !state.audit_loading
                && state.audit_total == 205
                && state.audit_rows.len() == 205
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|_, cx| {
        assert_eq!(page.read(cx).state().audit_rows.len(), 205);
    });
    assert!(
        harness.visual.debug_bounds(AUDIT_LOAD_MORE_ID).is_none(),
        "the load-more button should disappear once every row is shown"
    );
    let _ = tterm_core::db::write(|transaction| {
        transaction
            .execute(
                "DELETE FROM mcp_audit_logs WHERE client_name = ?1",
                [&client],
            )
            .map(|_| ())
            .map_err(|error| error.to_string())
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn audit_detail_opens_the_selected_record_copies_and_dismisses(cx: &mut TestAppContext) {
    use super::{audit_record, click_id, page_bounds};
    use crate::settings::mcp::{
        AUDIT_COPY_COMMAND_ID, AUDIT_COPY_JSON_ID, AUDIT_DETAIL_CLOSE_ID, AUDIT_DETAIL_ID,
        AUDIT_ROW_PREFIX, AUDIT_SECTION_ID,
    };
    use gpui_kit::{VisualTestContext, px, size};

    let _guard = lock_audit_db();
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let command = format!("echo {}\necho done", "x".repeat(400));
    let mut call = audit_record(&command);
    assert_ne!(call.argument_summary, command);
    call.is_remote = true;
    call.remote_addr = Some("192.0.2.1:1234".into());
    let mut denied = audit_record("denied");
    denied.tool = "list_hosts".into();
    denied.command_text = None;
    denied.authorization = AuditAuthorization::Denied;
    denied.result = AuditResult::Denied;
    denied.deny_reason = Some("Access denied".into());
    denied.exit_status = None;
    denied.output_bytes = None;
    denied.output_sha256 = None;
    let (call_id, denied_id) =
        tterm_core::db::write(|tx| Ok((insert(tx, &call)?, insert(tx, &denied)?)))
            .expect("insert two different records");
    call.id = call_id;
    denied.id = denied_id;
    let mut harness = harness(cx, AppConfig::default());
    harness.visual.simulate_resize(size(px(1200.), px(1000.)));
    let page = open_mcp_tab(&mut harness, MCP_TAB_AUDIT_ID);
    wait_until("the two audit records to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let rows = &page.read(cx).state().audit_rows;
            rows.contains(&call) && rows.contains(&denied)
        })
    });

    let call_row = format!("{AUDIT_ROW_PREFIX}{call_id}");
    click_id(harness.visual, &call_row);
    let dialog = page_bounds(harness.visual, AUDIT_DETAIL_ID);
    let body = page_bounds(harness.visual, "settings-mcp-audit-detail-body");
    assert!(
        body.size.height > px(160.),
        "the body must have room to scroll: {body:?}"
    );
    assert!(dialog.size.height <= px(660.));
    click(harness.visual, AUDIT_COPY_COMMAND_ID);
    let clipboard = |visual: &mut VisualTestContext| {
        visual
            .update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
            .expect("clipboard text")
    };
    assert_eq!(clipboard(harness.visual), command);
    click(harness.visual, AUDIT_COPY_JSON_ID);
    assert_eq!(
        clipboard(harness.visual),
        serde_json::to_string_pretty(&call).unwrap()
    );
    press(harness.visual, "escape");
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(AUDIT_DETAIL_ID).is_none());
    page_bounds(harness.visual, AUDIT_SECTION_ID);

    click_id(harness.visual, &format!("{AUDIT_ROW_PREFIX}{denied_id}"));
    page_bounds(harness.visual, AUDIT_DETAIL_ID);
    assert!(harness.visual.debug_bounds(AUDIT_COPY_COMMAND_ID).is_none());
    click(harness.visual, AUDIT_COPY_JSON_ID);
    assert_eq!(
        clipboard(harness.visual),
        serde_json::to_string_pretty(&denied).unwrap()
    );
    click(harness.visual, AUDIT_DETAIL_CLOSE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(AUDIT_DETAIL_ID).is_none());

    click_id(harness.visual, &call_row);
    let dialog = page_bounds(harness.visual, AUDIT_DETAIL_ID);
    let sidebar = super::settings_page::SETTINGS_TAB_GENERAL_ID;
    assert!(!dialog.contains(&page_bounds(harness.visual, sidebar).center()));
    click(harness.visual, sidebar);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(AUDIT_DETAIL_ID).is_none());
    page_bounds(harness.visual, AUDIT_SECTION_ID);
    harness.visual.update(|window, _| window.remove_window());
}
