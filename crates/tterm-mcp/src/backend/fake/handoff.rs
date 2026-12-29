//! UI handoff behavior and recording helpers for `FakeBackend`.

use super::{FakeBackend, lock};
use crate::backend::ConnectionInfo;
use crate::tools::HostRef;
use crate::tools::handoff::{
    FocusSessionRequest, FocusSessionResult, OpenMonitorRequest, OpenMonitorResult,
    OpenSessionRequest, OpenSessionResult, OpenSftpPathRequest, OpenSftpPathResult,
    StageCommandRequest, StageCommandResult,
};
use crate::tools::sessions::SessionSummary;

/// Recorded handoff calls and configurable answers.
#[derive(Default)]
pub(super) struct HandoffState {
    pub(super) error: Option<String>,
    pub(super) open_session_requests: Vec<OpenSessionRequest>,
    pub(super) stage_command_requests: Vec<StageCommandRequest>,
    pub(super) open_sftp_path_requests: Vec<OpenSftpPathRequest>,
    pub(super) focus_session_requests: Vec<FocusSessionRequest>,
    pub(super) open_monitor_requests: Vec<OpenMonitorRequest>,
}

impl FakeBackend {
    /// The `open_session` requests recorded so far.
    pub fn open_session_requests(&self) -> Vec<OpenSessionRequest> {
        lock(&self.inner.state)
            .handoff
            .open_session_requests
            .clone()
    }

    /// The `stage_command` requests recorded so far.
    pub fn stage_command_requests(&self) -> Vec<StageCommandRequest> {
        lock(&self.inner.state)
            .handoff
            .stage_command_requests
            .clone()
    }

    /// The `open_sftp_path` requests recorded so far.
    pub fn open_sftp_path_requests(&self) -> Vec<OpenSftpPathRequest> {
        lock(&self.inner.state)
            .handoff
            .open_sftp_path_requests
            .clone()
    }

    /// The `focus_session` requests recorded so far.
    pub fn focus_session_requests(&self) -> Vec<FocusSessionRequest> {
        lock(&self.inner.state)
            .handoff
            .focus_session_requests
            .clone()
    }

    /// The `open_monitor` requests recorded so far.
    pub fn open_monitor_requests(&self) -> Vec<OpenMonitorRequest> {
        lock(&self.inner.state)
            .handoff
            .open_monitor_requests
            .clone()
    }

    pub(super) fn handle_session_host(
        &self,
        session: &str,
        connection: &ConnectionInfo,
    ) -> Option<HostRef> {
        let id = if session == "current" {
            connection.tab_context.as_ref()?.tab_id.clone()
        } else {
            session.to_string()
        };
        let state = lock(&self.inner.state);
        let summary = state.sessions.iter().find(|item| item.id == id)?;
        if summary.kind != "ssh" {
            return None;
        }
        let host_id = summary.host_id.clone()?;
        drop(state);
        self.visible_hosts(connection)
            .into_iter()
            .find(|host| host.summary.id == host_id)
            .map(|host| HostRef {
                id: host.summary.id,
                name: host.summary.name,
            })
    }

    fn visible_session(
        &self,
        requested: &str,
        connection: &ConnectionInfo,
    ) -> Result<SessionSummary, String> {
        let id = if requested == "current" {
            connection
                .tab_context
                .as_ref()
                .map(|context| context.tab_id.clone())
                .ok_or_else(|| {
                    "This connection did not identify a current tab. Pass a tab id from list_sessions."
                        .to_string()
                })?
        } else {
            requested.to_string()
        };
        let unavailable = || {
            format!(
                "No available session is named \"{requested}\". Use list_sessions to see the tabs visible to MCP."
            )
        };
        let session = lock(&self.inner.state)
            .sessions
            .iter()
            .find(|session| session.id == id)
            .cloned()
            .ok_or_else(unavailable)?;
        if session.kind == "ssh" {
            let host_id = session.host_id.as_deref().ok_or_else(unavailable)?;
            if !self
                .visible_hosts(connection)
                .iter()
                .any(|host| host.summary.id == host_id)
            {
                return Err(unavailable());
            }
        }
        Ok(session)
    }

    pub(super) fn handle_open_session(
        &self,
        request: OpenSessionRequest,
    ) -> Result<OpenSessionResult, String> {
        let mut state = lock(&self.inner.state);
        if let Some(error) = state.handoff.error.clone() {
            return Err(error);
        }
        state.handoff.open_session_requests.push(request);
        Ok(OpenSessionResult {
            session_id: "opened-session".to_string(),
        })
    }

    pub(super) fn handle_stage_command(
        &self,
        request: StageCommandRequest,
        connection: &ConnectionInfo,
    ) -> Result<StageCommandResult, String> {
        if let Some(error) = lock(&self.inner.state).handoff.error.clone() {
            return Err(error);
        }
        let session_id = match &request.target {
            crate::tools::handoff::StageTarget::Host { host_id, .. } => {
                let state = lock(&self.inner.state);
                state
                    .sessions
                    .iter()
                    .find(|session| {
                        session.kind == "ssh"
                            && session.host_id.as_deref() == Some(host_id.as_str())
                    })
                    .map(|session| session.id.clone())
                    .unwrap_or_else(|| format!("session-for-{host_id}"))
            }
            crate::tools::handoff::StageTarget::Session { session } => {
                self.visible_session(session, connection)?.id
            }
        };
        lock(&self.inner.state)
            .handoff
            .stage_command_requests
            .push(request);
        Ok(StageCommandResult {
            session_id,
            staged: true,
        })
    }

    pub(super) fn handle_open_sftp_path(
        &self,
        request: OpenSftpPathRequest,
    ) -> Result<OpenSftpPathResult, String> {
        let mut state = lock(&self.inner.state);
        if let Some(error) = state.handoff.error.clone() {
            return Err(error);
        }
        let session_id = state
            .sessions
            .iter()
            .find(|session| {
                session.kind == "ssh"
                    && session.host_id.as_deref() == Some(request.host_id.as_str())
            })
            .map(|session| session.id.clone())
            .unwrap_or_else(|| format!("session-for-{}", request.host_id));
        let path = request.path.clone();
        state.handoff.open_sftp_path_requests.push(request);
        Ok(OpenSftpPathResult { session_id, path })
    }

    pub(super) fn handle_focus_session(
        &self,
        request: FocusSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<FocusSessionResult, String> {
        if let Some(error) = lock(&self.inner.state).handoff.error.clone() {
            return Err(error);
        }
        let session_id = self.visible_session(&request.session, connection)?.id;
        lock(&self.inner.state)
            .handoff
            .focus_session_requests
            .push(request);
        Ok(FocusSessionResult { session_id })
    }

    pub(super) fn handle_open_monitor(
        &self,
        request: OpenMonitorRequest,
    ) -> Result<OpenMonitorResult, String> {
        let mut state = lock(&self.inner.state);
        if let Some(error) = state.handoff.error.clone() {
            return Err(error);
        }
        let session_id = state
            .sessions
            .iter()
            .find(|session| {
                session.kind == "ssh"
                    && session.host_id.as_deref() == Some(request.host_id.as_str())
            })
            .map(|session| session.id.clone())
            .unwrap_or_else(|| format!("session-for-{}", request.host_id));
        state.handoff.open_monitor_requests.push(request);
        Ok(OpenMonitorResult { session_id })
    }
}
