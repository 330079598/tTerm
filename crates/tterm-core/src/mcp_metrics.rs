//! One-shot host metrics collection for MCP.
//!
//! MCP metrics use the same isolated, non-interactive SSH policy and dedicated
//! connection pool as remote exec and SFTP. They never touch the user's
//! per-tab monitor sessions or prompts, and they reuse the monitor module's
//! collection script and parser rather than opening a second collector.

use crate::monitor::metrics::{METRICS_SCRIPT, parse_metrics_output};
use crate::monitor::types::ServerMetricsSnapshot;
use crate::remote_exec::connect;
use crate::remote_exec::pool::{ConnectionKey, ConnectionPool};
use crate::sftp::internal::exec::{RemoteScript, cancelled};
use crate::ssh::context::ConnectionContext;
use crate::ssh::secret_store::types::SecretStoreState;
use std::future::Future;
use std::sync::Arc;
use tokio::sync::watch;

const CANCELLED: &str = "Metrics collection cancelled";

/// Collects one metrics snapshot from a saved host over MCP's own pool.
#[derive(Clone)]
pub struct McpMetricsService {
    connection: ConnectionContext,
    secrets: SecretStoreState,
    pool: Arc<ConnectionPool>,
}

impl McpMetricsService {
    /// Builds a service around the app's SSH context and saved-password vault.
    pub fn new(connection: ConnectionContext, secrets: SecretStoreState) -> Self {
        Self {
            connection,
            secrets,
            pool: Arc::new(ConnectionPool::default()),
        }
    }

    /// Collects one metrics snapshot for a saved SSH host.
    pub async fn snapshot(
        &self,
        host_id: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<ServerMetricsSnapshot, String> {
        let mut cancel = cancel;
        if *cancel.borrow() {
            return Err(CANCELLED.to_string());
        }
        let secrets = self.secrets.clone();
        let host_id_owned = host_id.to_string();
        let plan = race_cancel(
            &mut cancel,
            crate::core::blocking::run_blocking(move || {
                connect::resolve_plan(&host_id_owned, &secrets)
            }),
        )
        .await?;
        let mode = connect::enforce_host_key_policy(crate::ssh::host_key_policy::current());
        let key = ConnectionKey::for_plan(&plan);
        let pooled = race_cancel(
            &mut cancel,
            self.pool.acquire(key, || async {
                connect::connect_plan(&self.connection, &plan, mode).await
            }),
        )
        .await?;
        let channel_started = tokio::time::Instant::now();
        let channel = race_cancel(&mut cancel, async {
            pooled
                .handle()
                .channel_open_session()
                .await
                .map_err(|error| format!("Failed to open SSH channel: {error}"))
        })
        .await?;
        let latency_ms = channel_started
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;

        let mut script =
            race_cancel(&mut cancel, RemoteScript::start_on(channel, METRICS_SCRIPT)).await?;
        let mut stdout = Vec::new();
        loop {
            tokio::select! {
                biased;
                () = cancelled(&mut cancel) => {
                    script.stop().await;
                    return Err(CANCELLED.to_string());
                }
                output = script.next_output() => match output {
                    Some(chunk) => stdout.extend_from_slice(&chunk),
                    None => break,
                },
            }
        }
        let outcome = script.finish().await;
        if outcome.exit_status.is_some_and(|code| code != 0) {
            return Err(outcome.failure_message("Metrics command"));
        }
        Ok(parse_snapshot(&stdout, Some(latency_ms)))
    }

    /// Closes every pooled MCP connection immediately.
    pub async fn close_all(&self) {
        self.pool.close_all().await;
    }
}

fn parse_snapshot(stdout: &[u8], network_latency_ms: Option<u64>) -> ServerMetricsSnapshot {
    let mut snapshot = parse_metrics_output(&String::from_utf8_lossy(stdout));
    snapshot.network_latency_ms = network_latency_ms;
    snapshot
}

async fn race_cancel<T>(
    cancel: &mut watch::Receiver<bool>,
    future: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let mut future = std::pin::pin!(future);
    tokio::select! {
        biased;
        () = cancelled(cancel) => Err(CANCELLED.to_string()),
        result = &mut future => result,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_snapshot;

    #[test]
    fn snapshot_output_reuses_the_monitor_parser_and_records_latency() {
        let output = "__TTERM_UNAME__ Linux 6.8 x86_64\n\
            __TTERM_NETWORK__ eth0 10 20 0 0 0 0\n\
            __TTERM_LOADAVG__ 1.0 0.8 0.4\n\
            __TTERM_UPTIME__ 3600";
        let snapshot = parse_snapshot(output.as_bytes(), Some(7));
        assert!(snapshot.supported);
        assert_eq!(snapshot.network.unwrap().interface, "eth0");
        assert_eq!(snapshot.load_average.unwrap().five, 0.8);
        assert_eq!(snapshot.uptime_secs, Some(3600));
        assert_eq!(snapshot.network_latency_ms, Some(7));
    }

    #[test]
    fn snapshot_output_tolerates_invalid_utf8() {
        let output = b"__TTERM_UNAME__ Linux 6.8 x86_64\n\xff\xfe";
        let snapshot = parse_snapshot(output, None);
        assert!(snapshot.supported);
        assert_eq!(snapshot.network_latency_ms, None);
    }
}
