//! The GPUI backend's `send_to_session` preparation and window-thread write.
//!
//! Tail extraction runs on a blocking worker and is redacted before the
//! approval dialog opens. After approval the tab is resolved again and its
//! generation is re-checked before the typed pump action reaches the window.

use tterm_core::core::blocking::run_blocking;
use tterm_mcp::backend::ConnectionInfo;
use tterm_mcp::tools::sessions::{
    ReadSessionMode, SEND_TO_SESSION_PREVIEW_LINES, SESSION_WRITE_CHANGED_MESSAGE,
    SESSION_WRITE_SSH_ONLY_MESSAGE, SendToSessionPrepareResult, SendToSessionRequest,
    SendToSessionResult,
};

use super::GpuiMcpBackend;
use crate::mcp::pump::{UiHandoffAction, UiHandoffRequest};
use crate::mcp::sessions::{
    filter_visible_sessions, read_snapshot_text, resolve_session, resolve_session_write_target,
};

impl GpuiMcpBackend {
    /// Resolves the target tab, snapshots its tail off the UI thread and
    /// redacts credentials before authorization opens the approval dialog.
    pub(super) async fn prepare_send_to_session_write(
        &self,
        session: &str,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionPrepareResult, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let (snapshot, host) =
            resolve_session_write_target(snapshots, &catalog, connection, session)?;
        let render_snapshot = snapshot.clone();
        let render = run_blocking(move || {
            read_snapshot_text(
                &render_snapshot,
                ReadSessionMode::Tail,
                SEND_TO_SESSION_PREVIEW_LINES,
            )
        })
        .await?;
        let tail = self.redact_text(&render.text).await;
        Ok(SendToSessionPrepareResult {
            session_id: snapshot.id,
            session_nonce: snapshot.session_nonce,
            host,
            tail,
        })
    }

    /// Re-resolves the approved tab and types into it through the window pump.
    pub(super) async fn commit_send_to_session(
        &self,
        request: SendToSessionRequest,
        connection: &ConnectionInfo,
    ) -> Result<SendToSessionResult, String> {
        let catalog = self.load_catalog().await?;
        let snapshots = self.pump.snapshot().await?;
        let visible = filter_visible_sessions(snapshots, &catalog, connection);
        let snapshot = resolve_session(&visible, connection, &request.session_id)?;
        if snapshot.session_nonce != request.session_nonce {
            return Err(SESSION_WRITE_CHANGED_MESSAGE.to_string());
        }
        if snapshot.kind != "ssh" {
            return Err(SESSION_WRITE_SSH_ONLY_MESSAGE.to_string());
        }
        if snapshot.host_id.as_deref() != Some(request.host_id.as_str()) {
            return Err(SESSION_WRITE_CHANGED_MESSAGE.to_string());
        }
        let bytes_written = request.text.len() as u64;
        let outcome = self
            .pump
            .perform_handoff(UiHandoffRequest {
                client_name: connection.client_name.clone(),
                action: UiHandoffAction::SendToSession {
                    tab_id: request.session_id,
                    session_nonce: request.session_nonce,
                    text: request.text,
                },
            })
            .await?;
        Ok(SendToSessionResult {
            session_id: outcome.session_id,
            bytes_written,
        })
    }
}
