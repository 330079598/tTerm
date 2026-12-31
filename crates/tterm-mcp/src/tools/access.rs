//! Recheck the same operation after a preview or a wait for a batch slot.

use super::{
    AuditAuthorization, AuditCapture, ConnectionInfo, HostRef, McpBackend, ToolCallContext,
    ToolCallError, ToolClass,
};
use crate::backend::{AccessPhase, AccessScope};

pub(super) struct CheckedCall {
    pub(super) call: ToolCallContext,
    scope: Option<AccessScope>,
}

impl CheckedCall {
    pub(super) async fn new(
        backend: &dyn McpBackend,
        call: ToolCallContext,
    ) -> Result<Self, String> {
        let scope = backend.check_access(&call, AccessPhase::Preview).await?;
        Ok(Self { call, scope })
    }

    pub(super) async fn verify(
        &self,
        backend: &dyn McpBackend,
        approved: bool,
    ) -> Result<(), String> {
        let scope = backend
            .check_access(&self.call, AccessPhase::Execute { approved })
            .await?;
        if scope != self.scope {
            return Err(
                "The saved host or its permissions changed. Review the target and retry.".into(),
            );
        }
        Ok(())
    }
}

pub(super) fn deny(capture: &mut AuditCapture, message: String) -> ToolCallError {
    capture.set_authorization(AuditAuthorization::Denied, Some(message.clone()));
    ToolCallError::tool(message)
}

pub(super) async fn before_preview(
    backend: &dyn McpBackend,
    connection: &ConnectionInfo,
    tool: &str,
    host: &HostRef,
    capture: &mut AuditCapture,
) -> Result<(), ToolCallError> {
    capture.set_host(Some(host));
    let call = ToolCallContext {
        tool_name: tool.into(),
        tool_class: ToolClass::Write,
        host_id: Some(host.id.clone()),
        host_name: Some(host.name.clone()),
        connection: connection.clone(),
        arguments: serde_json::Value::Null,
        write_preview: None,
        session_preview: None,
        transfer_preview: None,
        sudo_requested: false,
        call_id: capture.call_id(),
    };
    capture.preview = Some(
        CheckedCall::new(backend, call)
            .await
            .map_err(|message| deny(capture, message))?,
    );
    Ok(())
}
