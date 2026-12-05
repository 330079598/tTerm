//! The services both clients build once and hand to their commands.

use crate::core::batch_write::{
    PtyWriteResult, PtyWriteStatus, PtyWriteTarget, snapshot_batch_targets, write_guarded_batch,
};

pub mod app;
pub mod session;
pub mod sftp;
pub mod shared;
#[cfg(test)]
pub(crate) mod test_support;

/// Every service the commands and background tasks use. Built once in
/// `setup()` and handed out as `Arc<AppServices>`; it holds no client types so
/// P1-09 can move it into `tterm_core` unchanged.
pub struct AppServices {
    pub shared: crate::services::shared::SharedServices,
    pub session: crate::services::session::SessionServices,
    pub sftp: crate::services::sftp::SftpServices,
    pub app: app::AppLevelServices,
}

impl AppServices {
    /// Touches every slot while the transition keeps the legacy managed states alive.
    pub fn validate_wiring(&self) {
        let _ = (
            &self.shared.events,
            &self.shared.prompts,
            &self.shared.secrets,
            &self.shared.runtime,
            &self.shared.platform,
            &self.session.ptys,
            &self.session.zmodem,
            &self.session.zmodem_armed_send,
            &self.session.zmodem_manual_detect,
            &self.session.monitors,
            &self.session.monitor_prompts,
            &self.sftp.pool,
            &self.sftp.transfer_cancel,
            &self.sftp.external_edit,
            &self.app.tunnels,
            &self.app.session_log,
            &self.app.close_behavior,
            &self.app.quit,
            &self.app.exit_guard,
            &self.app.launch_dirs,
            &self.app.tray,
            &self.app.pending_updates,
        );
    }

    /// Creates or reattaches a session using this client's shared services.
    pub fn create_pty_blocking(
        &self,
        identity: crate::core::create::PtyIdentity,
        connection: Option<crate::core::session::types::PtyConnectionOptions>,
        output: crate::terminal::output::TerminalOutput,
        sink: std::sync::Arc<dyn crate::session::sink::SessionSink>,
    ) -> Result<u32, String> {
        crate::core::create::create_pty_blocking(
            crate::core::create::CreateContext {
                connection: crate::connection_context::connection(self),
                ptys: self.session.ptys.clone(),
                secrets: self.shared.secrets.clone(),
                runtime: self.shared.runtime.clone(),
                zmodem: self.session.zmodem.clone(),
                armed: self.session.zmodem_armed_send.clone(),
                manual: self.session.zmodem_manual_detect.clone(),
            },
            identity,
            connection,
            output,
            sink,
        )
    }

    /// Sends raw bytes to a session owned by this client.
    pub fn write_pty(&self, key: &crate::prompts::SessionKey, data: &[u8]) -> Result<(), String> {
        crate::core::session::operations::write_pty(
            &crate::connection_context::connection(self),
            &self.session.ptys,
            &self.session.zmodem,
            key,
            data,
        )
    }

    /// Writes the same input to several sessions at once.
    ///
    /// The guard target, when one is given, is the session the input was typed
    /// in: it must take the bytes first, and a guard that is missing, stale,
    /// reconnecting or refusing the write stops the batch, so the targets never
    /// run ahead of what the source session received.
    pub async fn write_pty_batch(
        &self,
        mut targets: Vec<PtyWriteTarget>,
        guard_target: Option<PtyWriteTarget>,
        data: Vec<u8>,
    ) -> Vec<PtyWriteResult> {
        if let Some(guard) = guard_target.as_ref() {
            targets.retain(|target| target.tab_id != guard.tab_id);
        }
        if data.is_empty() || (targets.is_empty() && guard_target.is_none()) {
            return Vec::new();
        }
        let attempted: Vec<String> = guard_target
            .iter()
            .map(|guard| guard.tab_id.clone())
            .chain(targets.iter().map(|target| target.tab_id.clone()))
            .collect();

        let (guard_target, targets) = {
            let sessions = self.session.ptys.read().await;
            (
                guard_target
                    .and_then(|target| snapshot_batch_targets(&sessions, vec![target]).pop()),
                snapshot_batch_targets(&sessions, targets),
            )
        };

        let log = crate::connection_context::log(self);
        crate::core::blocking::run_blocking(move || {
            let results = write_guarded_batch(guard_target, targets, &data);
            for result in &results {
                if result.status == PtyWriteStatus::Written {
                    crate::session_log::record_input(&log, &result.tab_id, &data);
                }
            }
            Ok::<Vec<PtyWriteResult>, String>(results)
        })
        .await
        .unwrap_or_else(|error| {
            attempted
                .into_iter()
                .map(|tab_id| PtyWriteResult {
                    tab_id,
                    status: PtyWriteStatus::Failed,
                    error: Some(error.clone()),
                })
                .collect()
        })
    }

    /// Resizes a session owned by this client.
    pub fn resize_pty(
        &self,
        key: &crate::prompts::SessionKey,
        rows: u16,
        cols: u16,
    ) -> Result<(), String> {
        crate::core::session::operations::resize_pty(
            &crate::connection_context::connection(self),
            &self.session.ptys,
            key,
            rows,
            cols,
        )
    }

    /// Stops a session owned by this client and releases its prompts and output.
    pub fn kill_pty(&self, key: &crate::prompts::SessionKey) -> Result<(), String> {
        crate::core::session::operations::kill_pty(
            &crate::connection_context::connection(self),
            &self.session.ptys,
            &self.session.zmodem,
            &self.session.zmodem_armed_send,
            &self.session.zmodem_manual_detect,
            key,
        )
    }

    /// Releases every backend item scoped to a closed tab.
    ///
    /// This includes its session, prompt owners and the SSH passwords typed
    /// during a connection, regardless of the generation a stale client names.
    pub fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        crate::core::session::operations::close_tab(
            &crate::connection_context::connection(self),
            &self.session.ptys,
            &self.session.zmodem,
            &self.session.zmodem_armed_send,
            &self.session.zmodem_manual_detect,
            tab_id,
        )
    }
}

#[cfg(test)]
mod tests;
