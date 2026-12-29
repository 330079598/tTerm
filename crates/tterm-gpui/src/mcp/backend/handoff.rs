//! The GPUI backend's desktop UI handoff methods.
//!
//! Profile loading and catalog reads stay off the UI thread; the typed action
//! itself runs on the window thread through the snapshot pump.

use tterm_core::core::blocking::run_blocking;
use tterm_core::profiles::launch::{
    SavedProfileLaunch, SavedProfileLaunchError, load_saved_profile_launch,
};
use tterm_mcp::backend::ConnectionInfo;
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::handoff::{
    FocusSessionRequest, FocusSessionResult, OpenMonitorRequest, OpenMonitorResult,
    OpenSessionRequest, OpenSessionResult, OpenSftpPathRequest, OpenSftpPathResult,
    StageCommandRequest, StageCommandResult, StageTarget,
};

use super::GpuiMcpBackend;
use crate::mcp::pump::{HandoffTarget, UiHandoffAction, UiHandoffRequest};
use crate::mcp::sessions::{filter_visible_sessions, resolve_visible_session};

impl GpuiMcpBackend {
    /// Resolves the visible host of a session for handoff authorization.
    pub(super) async fn handoff_session_host(
        &self,
        session: &str,
        connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        let catalog = self.load_catalog().await.ok()?;
        let snapshots = self.pump.snapshot().await.ok()?;
        let snapshot = resolve_visible_session(snapshots, &catalog, connection, session).ok()?;
        if snapshot.kind != "ssh" {
            return None;
        }
        let host_id = snapshot.host_id?;
        let name = catalog
            .hosts
            .iter()
            .find(|record| record.summary.id == host_id)
            .map(|record| record.summary.name.clone())
            .unwrap_or_else(|| host_id.clone());
        Some(HostRef { id: host_id, name })
    }

    async fn load_handoff_launch(&self, host_id: String) -> Result<SavedProfileLaunch, String> {
        run_blocking(move || {
            load_saved_profile_launch(&host_id).map_err(|error| match error {
                SavedProfileLaunchError::NotFound => {
                    "The saved connection no longer exists. Choose another saved connection."
                        .to_string()
                }
                SavedProfileLaunchError::UnsupportedType => {
                    "The selected saved connection is not an SSH or serial connection.".to_string()
                }
                SavedProfileLaunchError::Unavailable(error) => error,
            })
        })
        .await
    }

    async fn existing_ssh_tab(
        &self,
        host_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<Option<String>, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        let matches = |snapshot: &&crate::mcp::pump::TabSnapshot| {
            snapshot.kind == "ssh" && snapshot.host_id.as_deref() == Some(host_id)
        };
        Ok(visible
            .iter()
            .find(|snapshot| matches(snapshot) && snapshot.is_active)
            .or_else(|| visible.iter().find(matches))
            .map(|snapshot| snapshot.id.clone()))
    }

    async fn host_handoff_target(
        &self,
        host_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<HandoffTarget, String> {
        match self.existing_ssh_tab(host_id, connection).await? {
            Some(tab_id) => Ok(HandoffTarget::Existing { tab_id }),
            None => Ok(HandoffTarget::Open {
                launch: Box::new(self.load_handoff_launch(host_id.to_string()).await?),
            }),
        }
    }

    /// Opens a new UI tab for a granted saved host.
    pub(super) async fn open_session_handoff(
        &self,
        request: OpenSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenSessionResult, String> {
        let launch = self.load_handoff_launch(request.host_id).await?;
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::OpenSession {
                    launch: Box::new(launch),
                    host_name: request.host_name,
                },
            })
            .await?;
        Ok(OpenSessionResult {
            session_id: outcome.session_id,
        })
    }

    /// Stages a guarded command draft in the composer.
    pub(super) async fn stage_command_handoff(
        &self,
        request: StageCommandRequest,
        connection: &ConnectionInfo,
    ) -> Result<StageCommandResult, String> {
        let (target, target_label) = match request.target {
            StageTarget::Host { host_id, host_name } => (
                self.host_handoff_target(&host_id, connection).await?,
                Some(host_name),
            ),
            StageTarget::Session { session } => {
                let catalog = self.load_catalog().await?;
                let snapshots = self.pump.snapshot().await?;
                let snapshot = resolve_visible_session(snapshots, &catalog, connection, &session)?;
                let label = snapshot.host_id.clone().or(Some(snapshot.title.clone()));
                (
                    HandoffTarget::Existing {
                        tab_id: snapshot.id.clone(),
                    },
                    label,
                )
            }
        };
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::StageCommand {
                    target,
                    command: request.command,
                    target_label,
                },
            })
            .await?;
        Ok(StageCommandResult {
            session_id: outcome.session_id,
            staged: true,
        })
    }

    /// Opens the desktop SFTP drawer at a remote path.
    pub(super) async fn open_sftp_path_handoff(
        &self,
        request: OpenSftpPathRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenSftpPathResult, String> {
        let target = self
            .host_handoff_target(&request.host_id, connection)
            .await?;
        let path = request.path;
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::OpenSftpPath {
                    target,
                    path: path.clone(),
                    host_name: request.host_name,
                },
            })
            .await?;
        Ok(OpenSftpPathResult {
            session_id: outcome.session_id,
            path,
        })
    }

    /// Selects a visible tab and brings the window forward.
    pub(super) async fn focus_session_handoff(
        &self,
        request: FocusSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<FocusSessionResult, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let snapshot = resolve_visible_session(snapshots, &catalog, connection, &request.session)?;
        let tab_id = snapshot.id.clone();
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::FocusSession { tab_id },
            })
            .await?;
        Ok(FocusSessionResult {
            session_id: outcome.session_id,
        })
    }

    /// Shows the existing per-tab server monitor panel.
    pub(super) async fn open_monitor_handoff(
        &self,
        request: OpenMonitorRequest,
        connection: &ConnectionInfo,
    ) -> Result<OpenMonitorResult, String> {
        let target = self
            .host_handoff_target(&request.host_id, connection)
            .await?;
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::OpenMonitor {
                    target,
                    host_name: request.host_name,
                },
            })
            .await?;
        Ok(OpenMonitorResult {
            session_id: outcome.session_id,
        })
    }
}
