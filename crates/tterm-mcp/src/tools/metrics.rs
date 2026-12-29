//! The `host_metrics` tool.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tterm_core::mcp::{TOOL_HOST_METRICS, ToolClass};

use super::hosts::{host_ref, resolve_host};
use super::{
    AuditCapture, ToolAnnotations, ToolCallError, ToolCallResult, ToolSpec, authorize,
    structured_value,
};
use crate::backend::{CancelToken, ConnectionInfo, McpBackend};

/// Arguments for `host_metrics`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostMetricsRequest {
    /// The resolved host id.
    pub host_id: String,
}

/// Load averages for one snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LoadAverage {
    /// One-minute load average.
    pub one: f64,
    /// Five-minute load average.
    pub five: f64,
    /// Fifteen-minute load average.
    pub fifteen: f64,
}

/// CPU metrics for one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CpuMetrics {
    /// CPU usage percentage when known.
    pub usage_percent: Option<f64>,
    /// Logical core count when known.
    pub cores: Option<u32>,
}

/// Memory metrics for one snapshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryMetrics {
    /// Total memory in bytes.
    pub total_bytes: u64,
    /// Used memory in bytes.
    pub used_bytes: u64,
    /// Available memory in bytes.
    pub available_bytes: u64,
}

/// Disk usage for one mounted filesystem.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskMetrics {
    /// The mount point.
    pub mount_point: String,
    /// The filesystem type or device when known.
    pub filesystem: Option<String>,
    /// Total bytes on the filesystem.
    pub total_bytes: u64,
    /// Used bytes on the filesystem.
    pub used_bytes: u64,
    /// Available bytes on the filesystem.
    pub available_bytes: u64,
}

/// Cumulative network counters for one interface.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkMetrics {
    /// The interface name.
    pub interface: String,
    /// Bytes received.
    pub rx_bytes: u64,
    /// Bytes sent.
    pub tx_bytes: u64,
}

/// One collected host metrics snapshot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostMetrics {
    /// Host uptime in seconds when known.
    pub uptime_secs: Option<u64>,
    /// Load averages when the host reports them.
    pub load_average: Option<LoadAverage>,
    /// CPU metrics.
    pub cpu: CpuMetrics,
    /// Memory metrics.
    pub memory: MemoryMetrics,
    /// Disk metrics for each mounted filesystem.
    pub disks: Vec<DiskMetrics>,
    /// Network counters for each interface.
    pub network: Vec<NetworkMetrics>,
}

/// The `host_metrics` tool specification.
pub fn host_metrics_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_HOST_METRICS,
        description: "Collects one snapshot of CPU, memory, disk, network, load and uptime metrics from a granted host without starting continuous monitoring.",
        input_schema: json!({
            "type": "object",
            "required": ["host"],
            "properties": {
                "host": { "type": "string", "description": "Host id, host name, or \"current\"" }
            }
        }),
        output_schema: json!({
            "type": "object",
            "required": [
                "uptime_secs", "load_average", "cpu", "memory", "disks", "network"
            ],
            "properties": {
                "uptime_secs": { "type": ["integer", "null"] },
                "load_average": {
                    "type": ["object", "null"],
                    "required": ["one", "five", "fifteen"],
                    "properties": {
                        "one": { "type": "number" },
                        "five": { "type": "number" },
                        "fifteen": { "type": "number" }
                    }
                },
                "cpu": {
                    "type": "object",
                    "required": ["usage_percent", "cores"],
                    "properties": {
                        "usage_percent": { "type": ["number", "null"] },
                        "cores": { "type": ["integer", "null"] }
                    }
                },
                "memory": {
                    "type": "object",
                    "required": ["total_bytes", "used_bytes", "available_bytes"],
                    "properties": {
                        "total_bytes": { "type": "integer" },
                        "used_bytes": { "type": "integer" },
                        "available_bytes": { "type": "integer" }
                    }
                },
                "disks": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": [
                            "mount_point", "filesystem", "total_bytes", "used_bytes",
                            "available_bytes"
                        ],
                        "properties": {
                            "mount_point": { "type": "string" },
                            "filesystem": { "type": ["string", "null"] },
                            "total_bytes": { "type": "integer" },
                            "used_bytes": { "type": "integer" },
                            "available_bytes": { "type": "integer" }
                        }
                    }
                },
                "network": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "required": ["interface", "rx_bytes", "tx_bytes"],
                        "properties": {
                            "interface": { "type": "string" },
                            "rx_bytes": { "type": "integer" },
                            "tx_bytes": { "type": "integer" }
                        }
                    }
                }
            }
        }),
        annotations: ToolAnnotations {
            read_only_hint: true,
            destructive_hint: false,
            idempotent_hint: true,
            open_world_hint: true,
        },
        class: ToolClass::Read,
        host_scoped: true,
    }
}

/// Runs the `host_metrics` tool.
pub(crate) async fn call_host_metrics(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    arguments: &Map<String, Value>,
    cancel: CancelToken,
    capture: &mut AuditCapture,
) -> Result<ToolCallResult, ToolCallError> {
    let detail = resolve_host(backend, connection, arguments).await?;
    let host = host_ref(&detail);
    authorize(
        backend,
        connection,
        TOOL_HOST_METRICS,
        Some(&host),
        arguments,
        &cancel,
        capture,
    )
    .await?;
    let request = HostMetricsRequest { host_id: host.id };
    let metrics = backend
        .host_metrics(request, cancel, connection)
        .await
        .map_err(ToolCallError::tool)?;
    let structured = structured_value(&metrics)?;
    let text = render_metrics(&host.name, &metrics);
    Ok(ToolCallResult::success(structured, text))
}

fn render_metrics(host_name: &str, metrics: &HostMetrics) -> String {
    let mut lines = vec![format!("Metrics for {host_name}:")];
    if let Some(usage) = metrics.cpu.usage_percent {
        lines.push(format!("CPU: {usage:.1}%"));
    }
    lines.push(format!(
        "Memory: {} of {} bytes used",
        metrics.memory.used_bytes, metrics.memory.total_bytes
    ));
    if let Some(uptime) = metrics.uptime_secs {
        lines.push(format!("Uptime: {uptime} seconds"));
    }
    lines.join("\n")
}
