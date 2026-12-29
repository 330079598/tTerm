//! The GPUI backend's background job methods over the isolated exec pool.

use tterm_core::mcp::TOOL_START_JOB;
use tterm_core::remote_exec::jobs::{JobPoll, JobPollRequest, JobSnapshot, JobStartRequest};
use tterm_mcp::backend::{CancelToken, ConnectionInfo};
use tterm_mcp::tools::HostRef;
use tterm_mcp::tools::hosts::unavailable_host_message;

use super::GpuiMcpBackend;
use crate::mcp::catalog::visible_hosts;

impl GpuiMcpBackend {
    /// Starts one background job after re-checking that its host is visible
    /// and still allowed to run commands.
    pub(super) async fn start_job_request(
        &self,
        request: JobStartRequest,
        cancel: CancelToken,
        connection: &ConnectionInfo,
    ) -> Result<String, String> {
        let catalog = self.load_catalog().await?;
        let host = visible_hosts(&catalog, connection)
            .into_iter()
            .find(|host| host.id == request.host_id)
            .ok_or_else(|| unavailable_host_message(&request.host_id))?;
        if !host.allowed_tools.iter().any(|tool| tool == TOOL_START_JOB) {
            return Err("This host does not allow starting background jobs.".to_string());
        }
        self.exec
            .start_job(&connection.connection_id, request, cancel.watch_receiver())
            .await
    }

    /// Resolves the host of a job owned by this connection before policy runs.
    pub(super) async fn job_host_ref(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<HostRef, String> {
        let host_id = self.exec.job_host_id(&connection.connection_id, job_id)?;
        let catalog = self.load_catalog().await?;
        let host = visible_hosts(&catalog, connection)
            .into_iter()
            .find(|host| host.id == host_id)
            .ok_or_else(|| unavailable_host_message(&host_id))?;
        Ok(HostRef {
            id: host.id,
            name: host.name,
        })
    }

    /// Reads new output from one job owned by this connection.
    pub(super) fn get_job_poll(
        &self,
        request: &JobPollRequest,
        connection: &ConnectionInfo,
    ) -> Result<JobPoll, String> {
        self.exec.get_job(&connection.connection_id, request)
    }

    /// Cancels one job owned by this connection.
    pub(super) async fn cancel_job_request(
        &self,
        job_id: &str,
        connection: &ConnectionInfo,
    ) -> Result<JobSnapshot, String> {
        self.exec
            .cancel_job(&connection.connection_id, job_id)
            .await
    }

    /// Cancels and drops every job owned by one closed connection.
    pub(super) fn connection_jobs_closed(&self, connection_id: &str) {
        self.exec.connection_closed(connection_id);
    }

    /// Cancels and drops every running job when exec is turned off.
    pub(crate) fn cancel_all_jobs(&self) {
        self.exec.cancel_all_jobs();
    }
}
