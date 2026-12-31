//! Unit tests for the GPUI MCP backend's pure mappings and authorization.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use tterm_core::config::mcp_file::{McpCapabilities, McpGrants, McpSettings};
use tterm_core::connections::profile_recents::RecentProfile;
use tterm_core::events::mcp::{SessionReadMode, SessionReadPreview};
use tterm_core::events::tunnel::{TunnelState, TunnelStatus, TunnelTraffic};
use tterm_core::mcp::{
    McpAccessLevel, TOOL_CANCEL_JOB, TOOL_GET_JOB, TOOL_START_JOB, TemporaryGrant, ToolClass,
};
use tterm_core::mcp_sftp::{
    McpSftpEntry, McpSftpEntryKind, SftpListOutcome, SftpReadOutcome, SftpStatOutcome,
};
use tterm_core::monitor::types::{
    CpuCoreTimes, CpuTimes, DiskMetrics as CoreDiskMetrics, LoadAverageMetrics,
    MemoryMetrics as CoreMemoryMetrics, NetworkMetrics as CoreNetworkMetrics,
    ServerMetricsSnapshot,
};
use tterm_core::profiles::launch::{McpHostRecord, SavedSshProfileSummary};
use tterm_core::profiles::types::ProfileGroup;
use tterm_core::session_log::library::LogSession;
use tterm_core::session_log::search::{SessionLogMatch, SessionLogSearchOutcome};
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config, Terminal};

use tterm_mcp::backend::{ConnectionInfo, TabContext};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::sessions::{
    DEFAULT_READ_SESSION_LINES, MAX_READ_SESSION_LINES, ReadSessionMode,
    SESSION_WRITE_SSH_ONLY_MESSAGE, SessionSummary, unavailable_session_message,
};
use tterm_mcp::tools::tunnels::CurrentContext;

use super::auth::{CallAuthorization, authorize_call};
use super::backend::session_logs::{log_session_is_visible, redact_search_outcome};
use super::catalog::{
    Catalog, get_host_result, list_hosts_result, recent_connected_at_by_profile, tools_context,
    visible_hosts,
};
use super::context::{current_context, resolve_current_host};
use super::mapping::{map_metrics, map_sftp_list, map_sftp_stat, map_tunnels};
use super::pump::PumpHandle;
use super::pump::TabSnapshot;
use super::sessions::{
    NO_COMMAND_MARKS, build_session_read_preview, filter_visible_sessions, read_snapshot_text,
    resolve_session, resolve_session_write_target, resolve_visible_session, session_summaries,
};
use tterm_mcp::backend::ToolCallContext;
use tterm_mcp::tools::hosts::{ListHostsRequest, unavailable_host_message};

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

fn record(id: &str, name: &str, group_id: Option<&str>, group_path: Option<&str>) -> McpHostRecord {
    McpHostRecord {
        summary: summary(id, name, group_path),
        group_id: group_id.map(str::to_string),
    }
}

fn settings(enabled: bool) -> McpSettings {
    McpSettings {
        enabled,
        default_access: McpAccessLevel::Hidden,
        access_ceiling: McpAccessLevel::Trusted,
        ..McpSettings::default()
    }
}

fn catalog(enabled: bool) -> Catalog {
    Catalog {
        settings: settings(enabled),
        grants: McpGrants::default(),
        hosts: vec![
            record("host-1", "prod-web", Some("group-web"), Some("prod / web")),
            record("host-2", "staging-db", None, None),
            record("host-hidden", "secret", None, None),
        ],
        groups: vec![ProfileGroup {
            id: "group-web".to_string(),
            name: "web".to_string(),
            parent_id: None,
        }],
        recent_connected_at: HashMap::new(),
    }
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

fn model() -> Arc<Terminal> {
    Arc::new(Terminal::new(
        Config::default(),
        GridSize::new(80, 24),
        CellSize::default(),
    ))
}

fn tab(id: &str, kind: &str, host_id: Option<&str>) -> TabSnapshot {
    TabSnapshot {
        id: id.to_string(),
        title: format!("title-{id}"),
        kind: kind.to_string(),
        host_id: host_id.map(str::to_string),
        is_active: false,
        agent_running: false,
        window_id: Some("window-1".to_string()),
        last_active_at: None,
        working_directory: Some("/work".to_string()),
        session_nonce: Some(7),
        model: model(),
    }
}

fn tab_connection(tab_id: &str, session_nonce: Option<u64>) -> ConnectionInfo {
    ConnectionInfo {
        tab_context: Some(TabContext {
            tab_id: tab_id.to_string(),
            session_nonce,
        }),
        ..ConnectionInfo::default()
    }
}

fn catalog_with_local_sessions(show_local: bool) -> Catalog {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog.settings.local_sessions_visible = show_local;
    catalog
}

#[test]
fn hidden_and_ungranted_hosts_stay_out_of_visible_hosts() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .grants
        .groups
        .insert("group-web".to_string(), McpAccessLevel::ReadOnly);

    let hosts = visible_hosts(&catalog, &ConnectionInfo::default());
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].id, "host-1");
    assert_eq!(hosts[0].access, McpAccessLevel::Confirm);
    assert!(
        hosts[0]
            .allowed_tools
            .iter()
            .any(|tool| tool == "run_command")
    );

    let narrow = ConnectionInfo {
        narrowing: Some(tterm_core::mcp::ClientNarrowing {
            max_access: None,
            groups: vec!["other".to_string()],
        }),
        ..ConnectionInfo::default()
    };
    assert!(visible_hosts(&catalog, &narrow).is_empty());
}

#[test]
fn list_hosts_paginates_and_hides_hidden_hosts() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::ReadOnly);
    catalog.settings.expose_addresses = false;
    let request = ListHostsRequest {
        query: None,
        group: None,
        limit: 1,
        cursor: None,
    };
    let first = list_hosts_result(&catalog, &ConnectionInfo::default(), &request).unwrap();
    assert_eq!(first.hosts.len(), 1);
    assert_eq!(first.hosts[0].id, "host-1");
    assert!(first.hosts[0].address.is_none());
    assert_eq!(first.next_cursor.as_deref(), Some("1"));
    let second = list_hosts_result(
        &catalog,
        &ConnectionInfo::default(),
        &ListHostsRequest {
            cursor: first.next_cursor,
            ..request
        },
    )
    .unwrap();
    assert_eq!(second.hosts.len(), 1);
    assert_eq!(second.hosts[0].id, "host-2");
    assert!(second.next_cursor.is_none());
}

#[test]
fn tools_context_is_the_union_of_allowed_visible_host_tools() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::ReadOnly);
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::Confirm);
    let context = tools_context(&catalog, &ConnectionInfo::default());
    assert!(context.capabilities.exec);
    assert!(
        context
            .allowed_host_tools
            .contains(&"run_command".to_string())
    );
    assert!(
        context
            .allowed_host_tools
            .contains(&"sftp_read".to_string())
    );
    let mut off = catalog;
    off.settings.capabilities = McpCapabilities {
        sftp: false,
        ..McpCapabilities::default()
    };
    let context = tools_context(&off, &ConnectionInfo::default());
    assert!(!context.capabilities.sftp);
    assert!(
        !context
            .allowed_host_tools
            .contains(&"sftp_read".to_string())
    );
}

#[test]
fn tools_context_enables_local_transfers_only_with_allowed_local_paths() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog.settings.allowed_local_paths.clear();
    let summary = visible_hosts(&catalog, &ConnectionInfo::default());
    assert!(
        !summary[0]
            .allowed_tools
            .iter()
            .any(|tool| matches!(tool.as_str(), "sftp_download" | "sftp_upload"))
    );
    assert!(
        !tools_context(&catalog, &ConnectionInfo::default()).local_transfers_enabled,
        "empty allowlist must block local transfers"
    );
    catalog.settings.allowed_local_paths = vec!["/Users/demo/Downloads".to_string()];
    assert!(
        tools_context(&catalog, &ConnectionInfo::default()).local_transfers_enabled,
        "non-empty allowlist must enable local transfers"
    );
}

#[test]
fn authorize_denies_disabled_and_hidden_and_maps_confirm_and_read_only() {
    let disabled = catalog(false);
    let allow_disabled = authorize_call(
        &disabled,
        &call("run_command", ToolClass::Exec, Some("host-1")),
        &[],
        1,
    );
    assert!(matches!(allow_disabled, CallAuthorization::Deny(_)));

    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::ReadOnly);

    let hidden = authorize_call(
        &catalog,
        &call("run_command", ToolClass::Exec, Some("host-hidden")),
        &[],
        1,
    );
    match hidden {
        CallAuthorization::Deny(reason) => assert!(reason.contains("hidden"), "{reason}"),
        other => panic!("expected deny, got {other:?}"),
    }

    assert!(matches!(
        authorize_call(
            &catalog,
            &call("run_command", ToolClass::Exec, Some("host-1")),
            &[],
            1
        ),
        CallAuthorization::Confirm(spec) if spec.tool_class == ToolClass::Exec
    ));

    let read_only = authorize_call(
        &catalog,
        &call("run_command", ToolClass::Exec, Some("host-2")),
        &[],
        1,
    );
    match read_only {
        CallAuthorization::Deny(reason) => assert!(reason.contains("read-only"), "{reason}"),
        other => panic!("expected deny, got {other:?}"),
    }

    assert_eq!(
        authorize_call(
            &catalog,
            &call("list_hosts", ToolClass::Inventory, None),
            &[],
            1
        ),
        CallAuthorization::Allow
    );
}

#[test]
fn session_visibility_follows_grants_and_local_switch() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    let snapshots = vec![
        tab("ssh-visible", "ssh", Some("host-1")),
        tab("ssh-hidden", "ssh", Some("host-hidden")),
        tab("ssh-unknown", "ssh", Some("missing")),
        tab("local", "local", None),
        tab("serial", "serial", None),
    ];
    let visible = filter_visible_sessions(snapshots.clone(), &catalog, &ConnectionInfo::default());
    let ids: Vec<&str> = visible.iter().map(|tab| tab.id.as_str()).collect();
    assert_eq!(ids, ["ssh-visible"]);

    catalog.settings.local_sessions_visible = true;
    let visible = filter_visible_sessions(snapshots, &catalog, &ConnectionInfo::default());
    let ids: Vec<&str> = visible.iter().map(|tab| tab.id.as_str()).collect();
    assert_eq!(ids, ["ssh-visible", "local", "serial"]);
}

#[test]
fn session_summary_maps_alternate_screen_and_fields() {
    let mut snapshot = tab("tab-1", "ssh", Some("host-1"));
    snapshot.is_active = true;
    snapshot.model.write(b"\x1b[?1049h");
    let summaries = session_summaries(&[snapshot]);
    assert_eq!(
        summaries,
        vec![SessionSummary {
            id: "tab-1".to_string(),
            title: "title-tab-1".to_string(),
            kind: "ssh".to_string(),
            host_id: Some("host-1".to_string()),
            is_active: true,
            window_id: Some("window-1".to_string()),
            last_active_at: None,
            alternate_screen: true,
            working_directory: Some("/work".to_string()),
            agent_running: false,
        }]
    );
}

#[test]
fn session_summary_reports_agent_running_and_last_active_at() {
    let snapshot = TabSnapshot {
        agent_running: true,
        last_active_at: Some(1_700_000_000),
        ..tab("tab-1", "ssh", Some("host-1"))
    };
    let summaries = session_summaries(&[snapshot]);
    assert_eq!(summaries.len(), 1);
    assert!(summaries[0].agent_running);
    assert_eq!(summaries[0].last_active_at, Some(1_700_000_000));
}

#[test]
fn read_session_screen_tail_last_command_and_alternate_screen_fallback() {
    let snapshot = tab("tab-1", "local", None);
    snapshot.model.write(b"first\r\nsecond\r\nthird\r\n");
    let screen = read_snapshot_text(&snapshot, ReadSessionMode::Screen, 2).unwrap();
    assert_eq!(screen.text, "second\nthird");
    let tail = read_snapshot_text(&snapshot, ReadSessionMode::Tail, 2).unwrap();
    assert_eq!(tail.text, "second\nthird");
    let error = read_snapshot_text(&snapshot, ReadSessionMode::LastCommand, 2)
        .err()
        .expect("no marks");
    assert_eq!(error, NO_COMMAND_MARKS);

    let absent = tab("tab-2", "local", None);
    absent.model.write(b"\x1b[?1049hvisible");
    let fallback = read_snapshot_text(&absent, ReadSessionMode::Tail, 5).unwrap();
    assert!(fallback.fell_back_to_screen);
    assert_eq!(fallback.mode, ReadSessionMode::Screen);
    assert!(fallback.text.contains("visible"));

    let disabled = tab("tab-3", "local", None);
    disabled.model.set_command_marks_enabled(false);
    assert_eq!(
        read_snapshot_text(&disabled, ReadSessionMode::LastCommand, 5)
            .err()
            .unwrap(),
        NO_COMMAND_MARKS
    );
}

#[test]
fn resolve_session_uses_current_nonce_and_refuses_unknown_tabs() {
    let mut snapshots = vec![tab("tab-1", "local", None), tab("tab-2", "local", None)];
    snapshots[0].session_nonce = Some(7);
    snapshots[1].session_nonce = Some(9);

    let connection = ConnectionInfo {
        tab_context: Some(TabContext {
            tab_id: "tab-1".to_string(),
            session_nonce: Some(7),
        }),
        ..ConnectionInfo::default()
    };
    assert_eq!(
        resolve_session(&snapshots, &connection, "current")
            .unwrap()
            .id,
        "tab-1"
    );
    assert_eq!(
        resolve_session(&snapshots, &connection, "tab-2")
            .unwrap()
            .id,
        "tab-2"
    );
    let bad_nonce = ConnectionInfo {
        tab_context: Some(TabContext {
            tab_id: "tab-1".to_string(),
            session_nonce: Some(8),
        }),
        ..ConnectionInfo::default()
    };
    assert!(resolve_session(&snapshots, &bad_nonce, "current").is_err());
    assert!(resolve_session(&snapshots, &connection, "missing").is_err());
}

#[test]
fn metrics_mapping_converts_units_and_collects_disks_and_network() {
    let snapshot = ServerMetricsSnapshot {
        supported: true,
        cpu_percent: Some(42.0),
        cpu_core_times: vec![
            CpuCoreTimes {
                id: "cpu0".to_string(),
                times: CpuTimes::default(),
            },
            CpuCoreTimes {
                id: "cpu1".to_string(),
                times: CpuTimes::default(),
            },
        ],
        memory: Some(CoreMemoryMetrics {
            total_kib: 100,
            available_kib: 25,
            used_kib: 75,
            used_percent: 75.0,
            swap_total_kib: 0,
            swap_free_kib: 0,
            swap_used_kib: 0,
            swap_used_percent: 0.0,
        }),
        disks: vec![CoreDiskMetrics {
            filesystem: "/dev/sda1".to_string(),
            filesystem_type: "ext4".to_string(),
            mount: "/".to_string(),
            total_kib: 200,
            used_kib: 50,
            available_kib: 150,
            used_percent: 25.0,
        }],
        network: Some(CoreNetworkMetrics {
            interface: "eth0".to_string(),
            received_bytes: 11,
            transmitted_bytes: 22,
            receive_errors: 0,
            transmit_errors: 0,
            receive_dropped: 0,
            transmit_dropped: 0,
        }),
        load_average: Some(LoadAverageMetrics {
            one: 1.0,
            five: 0.5,
            fifteen: 0.25,
        }),
        uptime_secs: Some(99),
        ..ServerMetricsSnapshot::default()
    };
    let metrics = map_metrics(snapshot);
    assert_eq!(metrics.uptime_secs, Some(99));
    assert_eq!(metrics.load_average.unwrap().five, 0.5);
    assert_eq!(metrics.cpu.usage_percent, Some(42.0));
    assert_eq!(metrics.cpu.cores, Some(2));
    assert_eq!(metrics.memory.total_bytes, 100 * 1024);
    assert_eq!(metrics.disks[0].mount_point, "/");
    assert_eq!(metrics.disks[0].filesystem.as_deref(), Some("/dev/sda1"));
    assert_eq!(metrics.disks[0].total_bytes, 200 * 1024);
    assert_eq!(metrics.network[0].interface, "eth0");
    assert_eq!(metrics.network[0].rx_bytes, 11);
    assert_eq!(metrics.network[0].tx_bytes, 22);
}

#[test]
fn sftp_mappings_preserve_entries_and_kinds() {
    let list = map_sftp_list(SftpListOutcome {
        path: "/home".to_string(),
        entries: vec![McpSftpEntry {
            name: "a".to_string(),
            kind: McpSftpEntryKind::Directory,
            size: 10,
            permissions: Some("drwxr-xr-x".to_string()),
            modified_at: Some(5),
            symlink_target: None,
        }],
        truncated: true,
    });
    assert_eq!(
        list.entries[0].kind,
        tterm_mcp::tools::sftp::SftpEntryKind::Directory
    );
    assert!(list.truncated);
    let stat = map_sftp_stat(SftpStatOutcome {
        path: "/home/a".to_string(),
        exists: true,
        kind: Some(McpSftpEntryKind::Symlink),
        size: Some(1),
        permissions: None,
        modified_at: None,
        symlink_target: Some("b".to_string()),
    });
    assert_eq!(
        stat.kind,
        Some(tterm_mcp::tools::sftp::SftpEntryKind::Symlink)
    );
    let read = super::mapping::map_sftp_read(SftpReadOutcome {
        path: "/home/a".to_string(),
        offset: 3,
        text: "hello".to_string(),
        bytes_read: 5,
        truncated: false,
    });
    assert_eq!(read.text, "hello");
}

fn rule(id: &str, profile: &str, kind: TunnelKind) -> TunnelRule {
    TunnelRule {
        id: id.to_string(),
        name: id.to_string(),
        profile_id: profile.to_string(),
        kind,
        bind_host: "127.0.0.1".to_string(),
        bind_port: 8080,
        dest_host: if kind == TunnelKind::Dynamic {
            String::new()
        } else {
            "db".to_string()
        },
        dest_port: if kind == TunnelKind::Dynamic { 0 } else { 5432 },
        auto_start: false,
    }
}

#[test]
fn tunnel_mapping_hides_hidden_hosts_and_maps_live_state() {
    let visible: HashSet<String> = ["host-1".to_string()].into_iter().collect();
    let rules = vec![
        rule("t1", "host-1", TunnelKind::Local),
        rule("t2", "host-hidden", TunnelKind::Local),
        rule("t3", "", TunnelKind::Dynamic),
    ];
    let mut running = TunnelStatus::stopped(
        "t1",
        TunnelTraffic {
            bytes_up: 10,
            bytes_down: 20,
            connections: 1,
            since: Some(1),
        },
    );
    running.state = TunnelState::Running;
    running.bound_port = Some(9000);
    let tunnels = map_tunnels(&rules, &[running], &visible);
    assert_eq!(tunnels.len(), 2);
    assert_eq!(tunnels[0].id, "t1");
    assert_eq!(tunnels[0].kind, "local");
    assert!(tunnels[0].running);
    assert_eq!(tunnels[0].bind_address.as_deref(), Some("127.0.0.1"));
    assert_eq!(tunnels[0].bind_port, Some(9000));
    assert_eq!(tunnels[0].bytes_in, Some(20));
    assert_eq!(tunnels[0].bytes_out, Some(10));
    assert_eq!(tunnels[1].id, "t3");
    assert_eq!(tunnels[1].kind, "dynamic");
    assert!(!tunnels[1].running);
    assert!(tunnels[1].target_host.is_none());
    assert!(tunnels[1].host_id.is_none());
}

#[test]
fn pump_round_trips_a_snapshot_request_and_reports_closed_channel() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (sender, mut receiver) =
            tokio::sync::mpsc::unbounded_channel::<super::pump::SnapshotRequest>();
        let pump = PumpHandle::new(sender);
        let responder = tokio::spawn(async move {
            let request = receiver.recv().await.expect("request");
            request.reply(Ok(vec![tab("tab-1", "ssh", Some("host-1"))]));
        });
        let snapshots = pump.snapshot().await.expect("snapshot");
        assert_eq!(snapshots.len(), 1);
        assert_eq!(snapshots[0].id, "tab-1");
        responder.await.expect("responder");
        drop(pump);
    });
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel::<super::pump::SnapshotRequest>();
    drop(receiver);
    let pump = PumpHandle::new(sender);
    runtime.block_on(async {
        assert!(pump.snapshot().await.is_err());
    });
}

#[test]
fn current_context_without_tab_context_is_empty() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![tab("tab-1", "local", None)];
    let context = current_context(&catalog, &snapshots, &ConnectionInfo::default());
    assert_eq!(context, CurrentContext::default());
}

#[test]
fn current_context_returns_a_visible_ssh_host() {
    let catalog = catalog_with_local_sessions(false);
    let snapshots = vec![tab("ssh-1", "ssh", Some("host-1"))];
    let context = current_context(&catalog, &snapshots, &tab_connection("ssh-1", Some(7)));
    assert!(context.tab_valid);
    assert_eq!(context.tab_id.as_deref(), Some("ssh-1"));
    assert_eq!(
        context.host,
        Some(HostRef {
            id: "host-1".to_string(),
            name: "prod-web".to_string(),
        })
    );
    assert_eq!(context.working_directory.as_deref(), Some("/work"));
    assert_eq!(context.session_nonce, Some(7));
}

#[test]
fn current_context_returns_a_visible_local_tab_when_local_sessions_are_shown() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![tab("local-1", "local", None)];
    let context = current_context(&catalog, &snapshots, &tab_connection("local-1", Some(7)));
    assert!(context.tab_valid);
    assert!(context.host.is_none());
    assert_eq!(context.working_directory.as_deref(), Some("/work"));
}

#[test]
fn current_context_hides_a_local_tab_when_local_sessions_are_hidden() {
    let catalog = catalog_with_local_sessions(false);
    let snapshots = vec![tab("local-1", "local", None)];
    let context = current_context(&catalog, &snapshots, &tab_connection("local-1", Some(7)));
    assert!(!context.tab_valid);
    assert_eq!(context.tab_id.as_deref(), Some("local-1"));
    assert!(context.host.is_none());
    assert!(context.working_directory.is_none());
    assert_eq!(context.session_nonce, Some(7));
}

#[test]
fn current_context_hides_a_tab_on_a_hidden_ssh_host() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![tab("ssh-hidden", "ssh", Some("host-hidden"))];
    let context = current_context(&catalog, &snapshots, &tab_connection("ssh-hidden", Some(7)));
    assert!(!context.tab_valid);
    assert_eq!(context.tab_id.as_deref(), Some("ssh-hidden"));
    assert!(context.host.is_none());
    assert!(context.working_directory.is_none());
}

#[test]
fn current_context_invalidates_a_stale_nonce_but_skips_a_missing_one() {
    let catalog = catalog_with_local_sessions(false);
    let snapshots = vec![tab("ssh-1", "ssh", Some("host-1"))];
    let stale = current_context(&catalog, &snapshots, &tab_connection("ssh-1", Some(8)));
    assert!(!stale.tab_valid);
    assert!(stale.host.is_none());
    assert!(stale.working_directory.is_none());

    let missing = current_context(&catalog, &snapshots, &tab_connection("ssh-1", None));
    assert!(missing.tab_valid);
    assert_eq!(missing.host.map(|host| host.id).as_deref(), Some("host-1"));
}

#[test]
fn host_current_on_a_hidden_host_does_not_leak_its_id() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![tab("ssh-hidden", "ssh", Some("host-hidden"))];
    let error = resolve_current_host(&catalog, &snapshots, &tab_connection("ssh-hidden", Some(7)))
        .expect_err("hidden host");
    assert_eq!(
        error,
        "The current tab's host is not available to this connection. Use list_hosts to see the granted hosts."
    );
    assert!(!error.contains("host-hidden"), "{error}");

    let visible = vec![tab("ssh-1", "ssh", Some("host-1"))];
    assert_eq!(
        resolve_current_host(&catalog, &visible, &tab_connection("ssh-1", Some(7))),
        Ok("host-1".to_string())
    );
}

#[test]
fn read_session_current_fails_when_a_local_tab_is_hidden() {
    let catalog = catalog_with_local_sessions(false);
    let connection = tab_connection("local-1", Some(7));
    let visible =
        filter_visible_sessions(vec![tab("local-1", "local", None)], &catalog, &connection);
    let error = resolve_session(&visible, &connection, "current")
        .err()
        .expect("hidden local tab");
    assert!(error.contains("no longer open"), "{error}");
}

#[test]
fn focus_session_resolves_visible_tabs_and_refuses_hidden_and_stale_ones() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![
        tab("ssh-visible", "ssh", Some("host-1")),
        tab("ssh-hidden", "ssh", Some("host-hidden")),
        tab("local", "local", None),
        tab("serial", "serial", None),
    ];
    let connection = ConnectionInfo::default();
    assert_eq!(
        resolve_visible_session(snapshots.clone(), &catalog, &connection, "ssh-visible")
            .expect("visible ssh tab")
            .id,
        "ssh-visible"
    );
    assert_eq!(
        resolve_visible_session(snapshots.clone(), &catalog, &connection, "local")
            .expect("visible local tab")
            .id,
        "local"
    );
    assert_eq!(
        resolve_visible_session(snapshots.clone(), &catalog, &connection, "serial")
            .expect("visible serial tab")
            .id,
        "serial"
    );
    let hidden = resolve_visible_session(snapshots.clone(), &catalog, &connection, "ssh-hidden")
        .err()
        .expect("hidden tab must be refused");
    let expected = resolve_session(
        &filter_visible_sessions(snapshots.clone(), &catalog, &connection),
        &connection,
        "ssh-hidden",
    )
    .err()
    .expect("same refusal");
    assert_eq!(hidden, expected);
    assert!(
        hidden.contains("No available session is named \"ssh-hidden\""),
        "{hidden}"
    );

    let stale = resolve_visible_session(
        snapshots,
        &catalog,
        &tab_connection("ssh-visible", Some(8)),
        "current",
    )
    .err()
    .expect("stale nonce");
    assert!(stale.contains("session changed"), "{stale}");
}

#[test]
fn resolve_session_write_target_accepts_only_visible_granted_ssh_tabs() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![
        tab("ssh-visible", "ssh", Some("host-1")),
        tab("ssh-hidden", "ssh", Some("host-hidden")),
        tab("local", "local", None),
        tab("serial", "serial", None),
    ];
    let connection = ConnectionInfo::default();
    let (target, host) =
        resolve_session_write_target(snapshots.clone(), &catalog, &connection, "ssh-visible")
            .expect("visible granted SSH tab");
    assert_eq!(target.id, "ssh-visible");
    assert_eq!(host.id, "host-1");
    assert_eq!(host.name, "prod-web");

    for tab_id in ["local", "serial"] {
        let error = resolve_session_write_target(snapshots.clone(), &catalog, &connection, tab_id)
            .err()
            .expect("local and serial tabs must be refused");
        assert_eq!(error, SESSION_WRITE_SSH_ONLY_MESSAGE, "{tab_id}");
    }
    for tab_id in ["ssh-hidden", "missing"] {
        let error = resolve_session_write_target(snapshots.clone(), &catalog, &connection, tab_id)
            .err()
            .expect("hidden and unknown tabs must be refused");
        assert_eq!(error, unavailable_session_message(tab_id), "{tab_id}");
    }

    let hidden_local_catalog = catalog_with_local_sessions(false);
    let error =
        resolve_session_write_target(snapshots, &hidden_local_catalog, &connection, "local")
            .err()
            .expect("hidden local tab uses the unavailable message");
    assert_eq!(error, unavailable_session_message("local"));
}

#[test]
fn job_poll_tools_never_prompt_but_still_deny_missing_hidden_or_read_only_hosts() {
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
            &call(TOOL_START_JOB, ToolClass::Exec, Some("host-1")),
            &[],
            1
        ),
        CallAuthorization::Confirm(_)
    ));
    for tool in [TOOL_GET_JOB, TOOL_CANCEL_JOB] {
        assert_eq!(
            authorize_call(
                &catalog,
                &call(tool, ToolClass::Exec, Some("host-1")),
                &[],
                1
            ),
            CallAuthorization::Allow,
            "{tool} must not ask for approval again"
        );
        match authorize_call(
            &catalog,
            &call(tool, ToolClass::Exec, Some("host-2")),
            &[],
            1,
        ) {
            CallAuthorization::Deny(reason) => assert!(reason.contains("read-only"), "{reason}"),
            other => panic!("read-only must deny {tool}, got {other:?}"),
        }
        match authorize_call(
            &catalog,
            &call(tool, ToolClass::Exec, Some("host-hidden")),
            &[],
            1,
        ) {
            CallAuthorization::Deny(reason) => assert!(reason.contains("hidden"), "{reason}"),
            other => panic!("hidden must deny {tool}, got {other:?}"),
        }
        match authorize_call(
            &catalog,
            &call(tool, ToolClass::Exec, Some("missing")),
            &[],
            1,
        ) {
            CallAuthorization::Deny(reason) => {
                assert!(reason.contains("No available host"), "{reason}")
            }
            other => panic!("missing host must deny {tool}, got {other:?}"),
        }
        assert!(matches!(
            authorize_call(&catalog, &call(tool, ToolClass::Exec, None), &[], 1),
            CallAuthorization::Deny(_)
        ));
    }

    catalog.settings.capabilities.exec = false;
    for tool in [TOOL_GET_JOB, TOOL_CANCEL_JOB] {
        match authorize_call(
            &catalog,
            &call(tool, ToolClass::Exec, Some("host-1")),
            &[],
            1,
        ) {
            CallAuthorization::Deny(reason) => {
                assert!(reason.contains("turned off"), "{reason}")
            }
            other => panic!("exec off must deny {tool}, got {other:?}"),
        }
    }
}

#[test]
fn session_read_preview_uses_defaults_and_resolves_current() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![tab("ssh-visible", "ssh", Some("host-1"))];
    let connection = tab_connection("ssh-visible", Some(7));
    let (preview, host_id) = build_session_read_preview(
        snapshots.clone(),
        &catalog,
        &connection,
        &serde_json::json!({ "session": "current" }),
    )
    .expect("current preview");
    assert_eq!(
        preview,
        SessionReadPreview {
            session_id: "ssh-visible".to_string(),
            title: "title-ssh-visible".to_string(),
            mode: SessionReadMode::Tail,
            lines: DEFAULT_READ_SESSION_LINES,
        }
    );
    assert_eq!(host_id.as_deref(), Some("host-1"));

    let (explicit, host_id) = build_session_read_preview(
        snapshots.clone(),
        &catalog,
        &ConnectionInfo::default(),
        &serde_json::json!({
            "session": "ssh-visible",
            "mode": "last_command",
            "lines": 42
        }),
    )
    .expect("explicit preview");
    assert_eq!(explicit.mode, SessionReadMode::LastCommand);
    assert_eq!(explicit.lines, 42);
    assert_eq!(host_id.as_deref(), Some("host-1"));

    let (nulls, _) = build_session_read_preview(
        snapshots,
        &catalog,
        &ConnectionInfo::default(),
        &serde_json::json!({
            "session": "ssh-visible",
            "mode": null,
            "lines": null
        }),
    )
    .expect("nulls use defaults");
    assert_eq!(nulls.mode, SessionReadMode::Tail);
    assert_eq!(nulls.lines, DEFAULT_READ_SESSION_LINES);

    let local_snapshots = vec![tab("local", "local", None)];
    let (local, host_id) = build_session_read_preview(
        local_snapshots,
        &catalog,
        &ConnectionInfo::default(),
        &serde_json::json!({ "session": "local" }),
    )
    .expect("local preview");
    assert_eq!(local.session_id, "local");
    assert_eq!(local.mode, SessionReadMode::Tail);
    assert_eq!(host_id, None);
}

#[test]
fn session_read_preview_reports_screen_on_the_alternate_screen() {
    let catalog = catalog_with_local_sessions(true);
    let snapshot = tab("local", "local", None);
    snapshot.model.write(b"\x1b[?1049h");
    let (preview, host_id) = build_session_read_preview(
        vec![snapshot],
        &catalog,
        &ConnectionInfo::default(),
        &serde_json::json!({ "session": "local", "mode": "tail", "lines": 5 }),
    )
    .expect("alternate screen preview");
    assert_eq!(preview.mode, SessionReadMode::Screen);
    assert_eq!(preview.lines, 5);
    assert_eq!(host_id, None);
}

#[test]
fn session_read_preview_refuses_hidden_unknown_and_invalid_requests() {
    let catalog = catalog_with_local_sessions(true);
    let snapshots = vec![
        tab("ssh-hidden", "ssh", Some("host-hidden")),
        tab("ssh-visible", "ssh", Some("host-1")),
    ];
    let connection = ConnectionInfo::default();
    let hidden = build_session_read_preview(
        snapshots.clone(),
        &catalog,
        &connection,
        &serde_json::json!({ "session": "ssh-hidden" }),
    )
    .expect_err("hidden tab");
    assert_eq!(hidden, unavailable_session_message("ssh-hidden"));

    let unknown = build_session_read_preview(
        snapshots.clone(),
        &catalog,
        &connection,
        &serde_json::json!({ "session": "missing" }),
    )
    .expect_err("unknown tab");
    assert_eq!(unknown, unavailable_session_message("missing"));

    let stale = build_session_read_preview(
        snapshots.clone(),
        &catalog,
        &tab_connection("ssh-visible", Some(8)),
        &serde_json::json!({ "session": "current" }),
    )
    .expect_err("stale nonce");
    assert!(stale.contains("session changed"), "{stale}");

    let cases = [
        (
            serde_json::json!({}),
            "Missing required argument \"session\".",
        ),
        (
            serde_json::json!({ "session": 4 }),
            "Argument \"session\" must be a string.",
        ),
        (
            serde_json::json!({ "session": "ssh-visible", "mode": "bogus" }),
            "Argument \"mode\" must be \"screen\", \"tail\" or \"last_command\".",
        ),
        (
            serde_json::json!({ "session": "ssh-visible", "lines": 0 }),
            "Argument \"lines\" must be between 1 and 5000.",
        ),
        (
            serde_json::json!({ "session": "ssh-visible", "lines": MAX_READ_SESSION_LINES + 1 }),
            "Argument \"lines\" must be between 1 and 5000.",
        ),
        (
            serde_json::json!({ "session": "ssh-visible", "lines": "many" }),
            "Argument \"lines\" must be an integer between 1 and 5000.",
        ),
    ];
    for (arguments, expected) in cases {
        let error =
            build_session_read_preview(snapshots.clone(), &catalog, &connection, &arguments)
                .expect_err("invalid arguments");
        assert_eq!(error, expected);
    }
}

#[test]
fn get_host_returns_recent_connection_time_by_id_and_name() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::Confirm);
    catalog
        .recent_connected_at
        .insert("host-1".to_string(), 1_700_000_000);
    let connection = ConnectionInfo::default();

    let by_id = get_host_result(&catalog, &connection, "host-1").unwrap();
    assert_eq!(by_id.summary.id, "host-1");
    assert_eq!(by_id.last_connected_at, Some(1_700_000_000));
    assert!(by_id.monitoring_available);

    let by_name = get_host_result(&catalog, &connection, "prod-web").unwrap();
    assert_eq!(by_name.summary.id, "host-1");
    assert_eq!(by_name.last_connected_at, Some(1_700_000_000));
    assert!(by_name.monitoring_available);
}

#[test]
fn get_host_returns_no_connection_time_when_not_recent() {
    let mut catalog = catalog(true);
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::ReadOnly);
    let detail = get_host_result(&catalog, &ConnectionInfo::default(), "host-1").unwrap();
    assert_eq!(detail.last_connected_at, None);
}

#[test]
fn recent_connection_time_ignores_non_positive_and_uses_seconds() {
    let recents = vec![
        RecentProfile {
            profile_id: "zero".to_string(),
            last_used_at: 0,
        },
        RecentProfile {
            profile_id: "negative".to_string(),
            last_used_at: -5_000,
        },
        RecentProfile {
            profile_id: "alpha".to_string(),
            last_used_at: 1_600_000_000_000,
        },
        RecentProfile {
            profile_id: "alpha".to_string(),
            last_used_at: 1_700_000_000_999,
        },
    ];
    let mapped = recent_connected_at_by_profile(&recents);
    assert_eq!(mapped.get("zero"), None);
    assert_eq!(mapped.get("negative"), None);
    assert_eq!(mapped.get("alpha"), Some(&1_700_000_000));
    assert_eq!(mapped.len(), 1);
}

fn log_session_in(
    directory: &std::path::Path,
    file_stem: &str,
    session_type: &str,
    profile: &str,
    host: &str,
    port: u16,
    username: &str,
) -> LogSession {
    let path = directory.join(format!("{file_stem}.log"));
    let contents = format!(
        "# tTerm session log\n# type={session_type} profile={profile} host={host} port={port} username={username} startedAt=1 tab=tab-{file_stem}\nneedle\n"
    );
    std::fs::write(&path, contents).expect("write a plain log");
    tterm_core::session_log::library::list_sessions_in(directory)
        .expect("list log sessions")
        .into_iter()
        .find(|session| session.id() == file_stem)
        .expect("the written log session")
}

#[test]
fn local_and_serial_logs_follow_local_sessions_visible_and_reject_host_targets() {
    let directory = tempfile::tempdir().expect("a temporary log directory");
    let local = log_session_in(directory.path(), "local-1", "local", "Local", "", 0, "");
    let serial = log_session_in(directory.path(), "serial-1", "serial", "Serial", "", 0, "");
    let hidden = catalog_with_local_sessions(false);
    let shown = catalog_with_local_sessions(true);
    let connection = ConnectionInfo::default();

    for session in [&local, &serial] {
        assert!(!log_session_is_visible(session, &hidden, &connection, None));
        assert!(log_session_is_visible(session, &shown, &connection, None));
        assert!(!log_session_is_visible(
            session,
            &shown,
            &connection,
            Some("host-1")
        ));
    }
}

#[test]
fn visible_ssh_logs_are_allowed_by_profile_or_endpoint() {
    let directory = tempfile::tempdir().expect("a temporary log directory");
    let by_name = log_session_in(
        directory.path(),
        "ssh-name",
        "ssh",
        "prod-web",
        "10.0.0.1",
        2222,
        "other",
    );
    let by_endpoint = log_session_in(
        directory.path(),
        "ssh-endpoint",
        "ssh",
        "renamed-profile",
        "host-1.example.com",
        22,
        "deploy",
    );
    let catalog = catalog_with_local_sessions(false);
    let connection = ConnectionInfo::default();

    for session in [&by_name, &by_endpoint] {
        assert!(log_session_is_visible(session, &catalog, &connection, None));
        assert!(log_session_is_visible(
            session,
            &catalog,
            &connection,
            Some("host-1")
        ));
        assert!(!log_session_is_visible(
            session,
            &catalog,
            &connection,
            Some("host-2")
        ));
    }
}

#[test]
fn hidden_ssh_logs_and_same_name_collisions_are_rejected() {
    let directory = tempfile::tempdir().expect("a temporary log directory");
    let hidden_name = log_session_in(
        directory.path(),
        "ssh-hidden-name",
        "ssh",
        "secret",
        "10.0.0.9",
        22,
        "deploy",
    );
    let hidden_endpoint = log_session_in(
        directory.path(),
        "ssh-hidden-endpoint",
        "ssh",
        "renamed-hidden",
        "host-hidden.example.com",
        22,
        "deploy",
    );
    let mut catalog = catalog_with_local_sessions(false);
    catalog
        .hosts
        .push(record("host-collision", "prod-web", None, None));
    let collision = log_session_in(
        directory.path(),
        "ssh-collision",
        "ssh",
        "prod-web",
        "10.0.0.7",
        22,
        "deploy",
    );
    let connection = ConnectionInfo::default();

    for session in [&hidden_name, &hidden_endpoint, &collision] {
        assert!(!log_session_is_visible(
            session,
            &catalog,
            &connection,
            None
        ));
        assert!(!log_session_is_visible(
            session,
            &catalog,
            &connection,
            Some("host-1")
        ));
    }
}

#[test]
fn unknown_ssh_logs_without_a_saved_host_are_rejected() {
    let directory = tempfile::tempdir().expect("a temporary log directory");
    let orphan = log_session_in(
        directory.path(),
        "ssh-orphan",
        "ssh",
        "temporary",
        "203.0.113.8",
        22,
        "root",
    );
    let catalog = catalog_with_local_sessions(false);
    let connection = ConnectionInfo::default();
    assert!(!log_session_is_visible(
        &orphan,
        &catalog,
        &connection,
        None
    ));
    assert!(!log_session_is_visible(
        &orphan,
        &catalog,
        &connection,
        Some("host-1")
    ));
}

#[test]
fn search_outcome_redacts_lines_and_context_with_saved_secrets() {
    let mut outcome = SessionLogSearchOutcome {
        matches: vec![SessionLogMatch {
            session_id: "session-1".to_string(),
            session_type: "ssh".to_string(),
            profile: "prod-web".to_string(),
            host: "host-1.example.com".to_string(),
            port: Some(22),
            username: Some("deploy".to_string()),
            started_at_ms: 1,
            line_number: 7,
            line: "token=supersecret".to_string(),
            before: vec!["before supersecret".to_string()],
            after: vec!["after supersecret".to_string(), "safe line".to_string()],
        }],
        searched_sessions: 1,
        truncated: false,
    };
    redact_search_outcome(&mut outcome, &["supersecret".to_string()]);
    let item = &outcome.matches[0];
    assert_eq!(item.line, "token=[redacted]");
    assert_eq!(item.before, vec!["before [redacted]".to_string()]);
    assert_eq!(
        item.after,
        vec!["after [redacted]".to_string(), "safe line".to_string()]
    );
}

#[test]
fn hidden_host_stays_unavailable_even_with_recent_connection() {
    let mut catalog = catalog(true);
    catalog
        .recent_connected_at
        .insert("host-hidden".to_string(), 1_700_000_000);
    let connection = ConnectionInfo::default();
    assert_eq!(
        get_host_result(&catalog, &connection, "host-hidden").unwrap_err(),
        unavailable_host_message("host-hidden")
    );
    assert_eq!(
        get_host_result(&catalog, &connection, "secret").unwrap_err(),
        unavailable_host_message("secret")
    );
}

fn remote_call(tool_name: &str, tool_class: ToolClass, host_id: Option<&str>) -> ToolCallContext {
    let mut context = call(tool_name, tool_class, host_id);
    context.connection.is_remote = true;
    context
}

#[test]
fn remote_connections_hide_protected_hosts_and_cap_visible_access() {
    let mut catalog = catalog(true);
    catalog.settings.access_ceiling = McpAccessLevel::FullyTrusted;
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::FullyTrusted);
    catalog.grants.protected_hosts.push("host-1".to_string());
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::Trusted);
    let remote = ConnectionInfo {
        is_remote: true,
        ..ConnectionInfo::default()
    };

    let local_hosts = visible_hosts(&catalog, &ConnectionInfo::default());
    assert!(local_hosts.iter().any(|host| host.id == "host-1"));
    assert!(local_hosts.iter().any(|host| host.id == "host-2"));

    let remote_hosts = visible_hosts(&catalog, &remote);
    assert!(
        remote_hosts.iter().all(|host| host.id != "host-1"),
        "protected hosts must stay hidden from remote clients"
    );
    let host_2 = remote_hosts
        .iter()
        .find(|host| host.id == "host-2")
        .expect("unprotected host stays visible");
    assert_eq!(host_2.access, McpAccessLevel::Confirm);
    assert!(
        host_2
            .allowed_tools
            .iter()
            .all(|tool| tool != "send_to_session"),
        "session write must not be offered to remote clients"
    );

    for level in [McpAccessLevel::Trusted, McpAccessLevel::FullyTrusted] {
        catalog.grants.hosts.insert("host-2".to_string(), level);
        let remote_hosts = visible_hosts(&catalog, &remote);
        let host_2 = remote_hosts
            .iter()
            .find(|host| host.id == "host-2")
            .expect("unprotected host stays visible");
        assert_eq!(
            host_2.access,
            McpAccessLevel::Confirm,
            "{level:?} must be capped to Confirm for remote clients"
        );
    }
}

#[test]
fn remote_calls_deny_protected_hosts_and_session_write_and_never_offer_temporary_grants() {
    let mut catalog = catalog(true);
    catalog.settings.access_ceiling = McpAccessLevel::FullyTrusted;
    catalog
        .grants
        .hosts
        .insert("host-1".to_string(), McpAccessLevel::FullyTrusted);
    catalog.grants.protected_hosts.push("host-1".to_string());
    catalog
        .grants
        .hosts
        .insert("host-2".to_string(), McpAccessLevel::Trusted);

    match authorize_call(
        &catalog,
        &remote_call("run_command", ToolClass::Exec, Some("host-1")),
        &[],
        1,
    ) {
        CallAuthorization::Deny(reason) => {
            assert!(reason.contains("Protected"), "{reason}");
        }
        other => panic!("protected host must be denied for remote clients, got {other:?}"),
    }

    let grant = TemporaryGrant::new("host-2", ToolClass::Exec, 1, 600).expect("grant");
    for level in [McpAccessLevel::Trusted, McpAccessLevel::FullyTrusted] {
        catalog.grants.hosts.insert("host-2".to_string(), level);
        match authorize_call(
            &catalog,
            &remote_call("run_command", ToolClass::Exec, Some("host-2")),
            std::slice::from_ref(&grant),
            2,
        ) {
            CallAuthorization::Confirm(spec) => {
                assert_eq!(spec.tool_class, ToolClass::Exec);
                assert!(
                    !spec.temporary_grant_eligible,
                    "{level:?} remote confirmation must not offer a temporary grant"
                );
            }
            other => panic!("remote {level:?} must require confirmation, got {other:?}"),
        }
    }

    match authorize_call(
        &catalog,
        &remote_call("send_to_session", ToolClass::SessionWrite, Some("host-2")),
        &[],
        1,
    ) {
        CallAuthorization::Deny(reason) => {
            assert!(reason.contains("Session write"), "{reason}");
        }
        other => panic!("session write must be denied for remote clients, got {other:?}"),
    }
}
