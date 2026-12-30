//! Request/response bridge from MCP backend tasks to the GPUI window thread.
//!
//! MCP calls arrive on the endpoint runtime, while the tabs, composer and
//! drawers live on the application thread. The backend sends snapshot
//! requests and typed UI handoff actions and awaits their replies; the pump
//! copies only lightweight tab data on the UI thread, so reading and
//! formatting stay off it.

use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use tterm_core::profiles::launch::SavedProfileLaunch;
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
    /// Whether an AI coding agent is currently running in this tab.
    pub agent_running: bool,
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

/// The tab a handoff action should target.
pub(crate) enum HandoffTarget {
    /// A tab that is already open.
    Existing {
        /// The stable session tab id.
        tab_id: String,
    },
    /// A tab that must be opened from a prepared saved-profile launch.
    Open {
        /// The launch prepared off the UI thread.
        launch: Box<SavedProfileLaunch>,
    },
}

/// One typed UI handoff action to run on the window thread.
pub(crate) enum UiHandoffAction {
    /// Open a new tab for a saved host.
    OpenSession {
        /// The prepared launch.
        launch: Box<SavedProfileLaunch>,
        /// The host display name for attribution.
        host_name: String,
    },
    /// Put a guarded command in the composer without running it.
    StageCommand {
        /// The target tab or launch.
        target: HandoffTarget,
        /// The command text to show in the composer.
        command: String,
        /// A display label for the target in the notification.
        target_label: Option<String>,
    },
    /// Open the SFTP drawer at a remote path.
    OpenSftpPath {
        /// The target tab or launch.
        target: HandoffTarget,
        /// The remote directory or file path.
        path: String,
        /// The host display name for attribution.
        host_name: String,
    },
    /// Select a tab and bring the window forward.
    FocusSession {
        /// The stable session tab id.
        tab_id: String,
    },
    /// Show the server monitor for a host.
    OpenMonitor {
        /// The target tab or launch.
        target: HandoffTarget,
        /// The host display name for attribution.
        host_name: String,
    },
    /// Type approved text into one visible SSH tab.
    SendToSession {
        /// The approved stable session tab id.
        tab_id: String,
        /// The approved session generation.
        session_nonce: Option<u64>,
        /// The text to type.
        text: String,
    },
}

/// One handoff action with the self-reported caller name for attribution.
pub(crate) struct UiHandoffRequest {
    /// The self-reported client name; never used for authorization.
    pub client_name: Option<String>,
    /// The action to perform.
    pub action: UiHandoffAction,
}

/// What a successful handoff reports back to the backend.
pub(crate) struct UiHandoffOutcome {
    /// The stable session id of the tab the action used.
    pub session_id: String,
}

/// The reply channel for one UI action request.
pub(crate) type UiActionReply = oneshot::Sender<Result<UiHandoffOutcome, String>>;

/// One UI action request waiting for the window thread.
pub(crate) struct UiActionRequest {
    request: UiHandoffRequest,
    reply: oneshot::Sender<Result<UiHandoffOutcome, String>>,
}

impl UiActionRequest {
    /// Splits the pending request into the action the UI thread must run and
    /// the reply channel that answers it.
    pub(crate) fn into_parts(self) -> (UiHandoffRequest, UiActionReply) {
        (self.request, self.reply)
    }
}

/// Cloneable sender used by the MCP backend to read tab snapshots and run UI
/// handoff actions.
#[derive(Clone)]
pub(crate) struct PumpHandle {
    sender: mpsc::UnboundedSender<SnapshotRequest>,
    actions: Option<mpsc::UnboundedSender<UiActionRequest>>,
}

impl PumpHandle {
    /// Builds a handle over the snapshot channel the UI pump receives from.
    #[cfg(test)]
    pub(crate) fn new(sender: mpsc::UnboundedSender<SnapshotRequest>) -> Self {
        Self {
            sender,
            actions: None,
        }
    }

    /// Builds a handle with both the snapshot and UI action channels.
    pub(crate) fn with_actions(
        sender: mpsc::UnboundedSender<SnapshotRequest>,
        actions: mpsc::UnboundedSender<UiActionRequest>,
    ) -> Self {
        Self {
            sender,
            actions: Some(actions),
        }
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

    /// Runs one typed handoff action on the window thread.
    pub(crate) async fn perform_handoff(
        &self,
        request: UiHandoffRequest,
    ) -> Result<UiHandoffOutcome, String> {
        let sender = self
            .actions
            .as_ref()
            .ok_or_else(|| "The application window is not open.".to_string())?;
        let (reply, response) = oneshot::channel();
        sender
            .send(UiActionRequest { request, reply })
            .map_err(|_| "The application window is not open.".to_string())?;
        response
            .await
            .map_err(|_| "The application window closed before answering.".to_string())?
    }
}
