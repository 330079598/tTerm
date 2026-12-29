//! Unit tests for the GPUI MCP backend's pure mappings and authorization.

use std::collections::HashSet;
use std::sync::Arc;

use tterm_core::config::mcp_file::{McpCapabilities, McpGrants, McpSettings};
use tterm_core::events::tunnel::{TunnelState, TunnelStatus, TunnelTraffic};
use tterm_core::mcp::{McpAccessLevel, ToolClass};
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
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::terminal::{Config, Terminal};

use tterm_mcp::backend::{ConnectionInfo, TabContext};
use tterm_mcp::tools::sessions::{ReadSessionMode, SessionSummary};

use super::auth::{CallAuthorization, authorize_call};
use super::catalog::{Catalog, list_hosts_result, tools_context, visible_hosts};
use super::mapping::{map_metrics, map_sftp_list, map_sftp_stat, map_tunnels};
use super::pump::PumpHandle;
use super::pump::TabSnapshot;
use super::sessions::{
    NO_COMMAND_MARKS, filter_visible_sessions, read_snapshot_text, resolve_session,
    session_summaries,
};
use tterm_mcp::backend::ToolCallContext;
use tterm_mcp::tools::hosts::ListHostsRequest;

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
        window_id: Some("window-1".to_string()),
        last_active_at: None,
        working_directory: Some("/work".to_string()),
        session_nonce: Some(7),
        model: model(),
    }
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
