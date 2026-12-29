//! Pure mappings from core results onto the MCP tool result structs.

use std::collections::{HashMap, HashSet};

use tterm_core::events::tunnel::TunnelStatus;
use tterm_core::mcp_sftp::write_types::{
    SftpMkdirOutcome, SftpPrepareWriteOutcome, SftpRemoveOutcome, SftpRenameOutcome,
    SftpWriteOutcome,
};
use tterm_core::mcp_sftp::{
    McpSftpEntry, McpSftpEntryKind, SftpListOutcome, SftpReadOutcome, SftpStatOutcome,
};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_core::tunnel::types::{TunnelKind, TunnelRule};

use tterm_mcp::tools::metrics::{
    CpuMetrics, DiskMetrics, HostMetrics, LoadAverage, MemoryMetrics, NetworkMetrics,
};
use tterm_mcp::tools::sftp::{
    SftpEntry, SftpEntryKind, SftpListResult, SftpReadResult, SftpStatResult,
};
use tterm_mcp::tools::sftp_write::{
    SftpMkdirResult, SftpPrepareWriteResult, SftpRemoveResult, SftpRenameResult, SftpWriteResult,
};
use tterm_mcp::tools::tunnels::TunnelSummary;

fn kib_to_bytes(kib: u64) -> u64 {
    kib.saturating_mul(1024)
}

/// Maps one collected monitor snapshot to the MCP `host_metrics` result.
pub(crate) fn map_metrics(snapshot: ServerMetricsSnapshot) -> HostMetrics {
    let disks = if snapshot.disks.is_empty() {
        snapshot.disk.into_iter().collect()
    } else {
        snapshot.disks
    };
    let memory = snapshot
        .memory
        .map(|memory| MemoryMetrics {
            total_bytes: kib_to_bytes(memory.total_kib),
            used_bytes: kib_to_bytes(memory.used_kib),
            available_bytes: kib_to_bytes(memory.available_kib),
        })
        .unwrap_or_default();
    let cores =
        (!snapshot.cpu_core_times.is_empty()).then_some(snapshot.cpu_core_times.len() as u32);
    HostMetrics {
        uptime_secs: snapshot.uptime_secs,
        load_average: snapshot.load_average.map(|load| LoadAverage {
            one: load.one,
            five: load.five,
            fifteen: load.fifteen,
        }),
        cpu: CpuMetrics {
            usage_percent: snapshot.cpu_percent,
            cores,
        },
        memory,
        disks: disks
            .into_iter()
            .map(|disk| DiskMetrics {
                mount_point: disk.mount,
                filesystem: Some(disk.filesystem).filter(|name| !name.is_empty()),
                total_bytes: kib_to_bytes(disk.total_kib),
                used_bytes: kib_to_bytes(disk.used_kib),
                available_bytes: kib_to_bytes(disk.available_kib),
            })
            .collect(),
        network: snapshot
            .network
            .into_iter()
            .map(|network| NetworkMetrics {
                interface: network.interface,
                rx_bytes: network.received_bytes,
                tx_bytes: network.transmitted_bytes,
            })
            .collect(),
    }
}

/// Maps one core SFTP entry kind.
pub(crate) fn map_sftp_kind(kind: McpSftpEntryKind) -> SftpEntryKind {
    match kind {
        McpSftpEntryKind::File => SftpEntryKind::File,
        McpSftpEntryKind::Directory => SftpEntryKind::Directory,
        McpSftpEntryKind::Symlink => SftpEntryKind::Symlink,
        McpSftpEntryKind::Other => SftpEntryKind::Other,
    }
}

fn map_sftp_entry(entry: McpSftpEntry) -> SftpEntry {
    SftpEntry {
        name: entry.name,
        kind: map_sftp_kind(entry.kind),
        size: entry.size,
        permissions: entry.permissions,
        modified_at: entry.modified_at,
        symlink_target: entry.symlink_target,
    }
}

/// Maps one core SFTP listing outcome.
pub(crate) fn map_sftp_list(outcome: SftpListOutcome) -> SftpListResult {
    SftpListResult {
        path: outcome.path,
        entries: outcome.entries.into_iter().map(map_sftp_entry).collect(),
        truncated: outcome.truncated,
    }
}

/// Maps one core SFTP stat outcome.
pub(crate) fn map_sftp_stat(outcome: SftpStatOutcome) -> SftpStatResult {
    SftpStatResult {
        path: outcome.path,
        exists: outcome.exists,
        kind: outcome.kind.map(map_sftp_kind),
        size: outcome.size,
        permissions: outcome.permissions,
        modified_at: outcome.modified_at,
        symlink_target: outcome.symlink_target,
    }
}

/// Maps one core SFTP read outcome.
pub(crate) fn map_sftp_read(outcome: SftpReadOutcome) -> SftpReadResult {
    SftpReadResult {
        path: outcome.path,
        offset: outcome.offset,
        text: outcome.text,
        bytes_read: outcome.bytes_read,
        truncated: outcome.truncated,
    }
}

/// Maps one core SFTP write-preview outcome.
pub(crate) fn map_sftp_prepare_write(outcome: SftpPrepareWriteOutcome) -> SftpPrepareWriteResult {
    SftpPrepareWriteResult {
        path: outcome.path,
        baseline: outcome.baseline,
        previous_text: outcome.previous_text,
    }
}

/// Maps one core SFTP write outcome.
pub(crate) fn map_sftp_write(outcome: SftpWriteOutcome) -> SftpWriteResult {
    SftpWriteResult {
        path: outcome.path,
        bytes_written: outcome.bytes_written,
        created: outcome.created,
        size: outcome.size,
        modified_at: outcome.modified_at,
    }
}

/// Maps one core SFTP mkdir outcome.
pub(crate) fn map_sftp_mkdir(outcome: SftpMkdirOutcome) -> SftpMkdirResult {
    SftpMkdirResult { path: outcome.path }
}

/// Maps one core SFTP remove outcome.
pub(crate) fn map_sftp_remove(outcome: SftpRemoveOutcome) -> SftpRemoveResult {
    SftpRemoveResult { path: outcome.path }
}

/// Maps one core SFTP rename outcome.
pub(crate) fn map_sftp_rename(outcome: SftpRenameOutcome) -> SftpRenameResult {
    SftpRenameResult {
        source: outcome.source,
        destination: outcome.destination,
    }
}

pub(crate) fn tunnel_kind(kind: TunnelKind) -> &'static str {
    match kind {
        TunnelKind::Local => "local",
        TunnelKind::Remote => "remote",
        TunnelKind::Dynamic => "dynamic",
    }
}

pub(crate) fn map_tunnel_summary(
    rule: &TunnelRule,
    status: Option<&TunnelStatus>,
) -> TunnelSummary {
    let running = status.is_some_and(|status| status.state.is_active());
    let bound_port = status
        .and_then(|status| status.bound_port)
        .unwrap_or(rule.bind_port);
    let lifetime = status.map(|status| status.lifetime).unwrap_or_default();
    let dynamic = rule.kind == TunnelKind::Dynamic;
    TunnelSummary {
        id: rule.id.clone(),
        name: rule.name.clone(),
        kind: tunnel_kind(rule.kind).to_string(),
        running,
        bind_address: running.then(|| rule.bind_host.clone()),
        bind_port: running.then_some(bound_port),
        target_host: (!dynamic && !rule.dest_host.is_empty()).then(|| rule.dest_host.clone()),
        target_port: (!dynamic && rule.dest_port != 0).then_some(rule.dest_port),
        host_id: (!rule.profile_id.trim().is_empty()).then(|| rule.profile_id.clone()),
        bytes_in: Some(lifetime.bytes_down),
        bytes_out: Some(lifetime.bytes_up),
    }
}

/// Maps saved rules and their live statuses, hiding rules whose host is not
/// visible to MCP.
pub(crate) fn map_tunnels(
    rules: &[TunnelRule],
    statuses: &[TunnelStatus],
    visible_host_ids: &HashSet<String>,
) -> Vec<TunnelSummary> {
    let status_by_id: HashMap<&str, &TunnelStatus> = statuses
        .iter()
        .map(|status| (status.id.as_str(), status))
        .collect();
    rules
        .iter()
        .filter(|rule| {
            let host_id = rule.profile_id.trim();
            host_id.is_empty() || visible_host_ids.contains(host_id)
        })
        .map(|rule| map_tunnel_summary(rule, status_by_id.get(rule.id.as_str()).copied()))
        .collect()
}
