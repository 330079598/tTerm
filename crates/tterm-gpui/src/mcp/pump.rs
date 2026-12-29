//! Request/response bridge from MCP backend tasks to the GPUI window thread.
//!
//! MCP calls arrive on the endpoint runtime, while the tabs live on the
//! application thread. The backend sends a snapshot request and awaits the
//! reply; the pump copies only lightweight tab data and an `Arc` model handle
//! on the UI thread, so reading and formatting stay off it.

use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use tterm_terminal::terminal::Terminal;

/// One terminal tab as the backend sees it. The model is shared so text
/// extraction can lock and copy it on a worker thread.
#[derive(Clone)]
pub(crate) struct TabSnapshot {
    /// The stable session tab id, such as `gpui-1`.
    pub id: String,
    /// The title shown for the tab.
    pub title: String,
    /// The tab kind: `local`, `ssh` or `serial`.
    pub kind: String,
    /// The saved SSH profile id, when the tab belongs to one.
    pub host_id: Option<String>,
    /// Whether this tab is the currently focused tab.
    pub is_active: bool,
    /// The window holding this tab.
    pub window_id: Option<String>,
    /// Unix time of the last activity, when known.
    pub last_active_at: Option<u64>,
    /// The working directory reported by the shell, when known.
    pub working_directory: Option<String>,
    /// The current session generation, when a session is running.
    pub session_nonce: Option<u64>,
    /// The shared terminal model.
    pub model: Arc<Terminal>,
}

/// One snapshot request waiting for the UI thread.
pub(crate) struct SnapshotRequest {
    reply: oneshot::Sender<Result<Vec<TabSnapshot>, String>>,
}

impl SnapshotRequest {
    /// Answers a pending request.
    pub(crate) fn reply(self, result: Result<Vec<TabSnapshot>, String>) {
        let _ = self.reply.send(result);
    }
}

/// Cloneable sender used by the MCP backend to read tab snapshots.
#[derive(Clone)]
pub(crate) struct PumpHandle {
    sender: mpsc::UnboundedSender<SnapshotRequest>,
}

impl PumpHandle {
    /// Builds a handle over the channel the UI pump receives from.
    pub(crate) fn new(sender: mpsc::UnboundedSender<SnapshotRequest>) -> Self {
        Self { sender }
    }

    /// Whether the window's snapshot pump has already closed.
    pub(crate) fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    /// Asks the UI thread for the current tab snapshots.
    pub(crate) async fn snapshot(&self) -> Result<Vec<TabSnapshot>, String> {
        let (reply, response) = oneshot::channel();
        self.sender
            .send(SnapshotRequest { reply })
            .map_err(|_| "The application window is not open.".to_string())?;
        response
            .await
            .map_err(|_| "The application window closed before answering.".to_string())?
    }
}
