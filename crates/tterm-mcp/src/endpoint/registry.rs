//! Registry of clients connected to the running local MCP endpoint.
//!
//! The endpoint owns one registry and shares it with every connection task.
//! Connection tasks update the client identity and call count as the
//! handshake and requests arrive, and the settings page reads snapshots and
//! disconnects one client through this registry.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};

use crate::backend::ConnectionInfo;
use crate::protocol::{jsonrpc, messages};
use crate::server::connection::CallBudget;

/// A snapshot of one connected MCP client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedClient {
    /// The unique id assigned when the connection was accepted.
    pub connection_id: String,
    /// The self-reported client name, when the handshake recorded one.
    pub client_name: Option<String>,
    /// The self-reported client version, when the handshake recorded one.
    pub client_version: Option<String>,
    /// The parent process name observed by the bridge hello.
    pub parent_name: Option<String>,
    /// The parent process id observed by the bridge hello.
    pub parent_pid: Option<u32>,
    /// Unix time in seconds when the connection was accepted.
    pub connected_at: u64,
    /// How many `tools/call` requests the endpoint accepted for this client.
    pub call_count: u64,
    /// Whether the client reached the endpoint over the remote HTTP listener.
    pub is_remote: bool,
    /// The network peer address of a remote client, for display only.
    pub remote_addr: Option<String>,
}

struct ClientEntry {
    era: messages::Era,
    client: ConnectedClient,
    close: watch::Sender<bool>,
    outbound: Option<mpsc::UnboundedSender<Value>>,
}

/// The endpoint's live client records and their per-connection close signals.
pub(crate) struct ClientRegistry {
    pub(crate) tool_changes: watch::Sender<()>,
    pub(crate) remote_budget: Option<std::sync::Arc<CallBudget>>,
    inner: Mutex<HashMap<String, ClientEntry>>,
}

impl ClientRegistry {
    /// Creates an empty registry.
    pub(crate) fn new() -> Self {
        Self {
            tool_changes: watch::channel(()).0,
            remote_budget: None,
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// Records a client after its hello frame was accepted.
    pub(crate) fn register(&self, info: &ConnectionInfo, close: watch::Sender<bool>) {
        let client = connected_client(info);
        lock(&self.inner).insert(
            info.connection_id.clone(),
            ClientEntry {
                era: info.era,
                client,
                close,
                outbound: None,
            },
        );
    }

    /// Records a client together with its outbound notification sender.
    pub(crate) fn register_with_outbound(
        &self,
        info: &ConnectionInfo,
        close: watch::Sender<bool>,
        outbound: mpsc::UnboundedSender<Value>,
    ) {
        let client = connected_client(info);
        lock(&self.inner).insert(
            info.connection_id.clone(),
            ClientEntry {
                era: info.era,
                client,
                close,
                outbound: Some(outbound),
            },
        );
    }

    /// Wake modern listeners and notify legacy local clients directly.
    pub(crate) fn broadcast_tools_changed(&self) {
        self.tool_changes.send_replace(());
        let message = jsonrpc::notification_message("notifications/tools/list_changed", json!({}));
        self.broadcast(message);
    }

    /// Broadcasts one log message notification to every connected client.
    pub(crate) fn broadcast_log(&self, level: &str, logger: &str, message: &str) {
        let notification = jsonrpc::notification_message(
            "notifications/message",
            messages::log_notification_params(level, logger, message),
        );
        self.broadcast(notification);
    }

    fn broadcast(&self, message: Value) {
        let senders: Vec<mpsc::UnboundedSender<Value>> = lock(&self.inner)
            .values()
            .filter(|entry| {
                (entry.era == messages::Era::Legacy && !entry.client.is_remote)
                    || message["method"] != "notifications/tools/list_changed"
            })
            .filter_map(|entry| entry.outbound.clone())
            .collect();
        for sender in senders {
            let _ = sender.send(message.clone());
        }
    }

    /// Removes a client after its connection ended.
    pub(crate) fn unregister(&self, connection_id: &str) {
        lock(&self.inner).remove(connection_id);
    }

    /// Updates the client name and version recorded by the handshake.
    pub(crate) fn set_client_identity(
        &self,
        connection_id: &str,
        client_name: Option<String>,
        client_version: Option<String>,
        era: messages::Era,
    ) {
        if let Some(entry) = lock(&self.inner).get_mut(connection_id) {
            entry.era = era;
            entry.client.client_name = client_name;
            entry.client.client_version = client_version;
        }
    }

    /// Counts one accepted `tools/call` request for a connected client.
    pub(crate) fn record_call(&self, connection_id: &str) {
        if let Some(entry) = lock(&self.inner).get_mut(connection_id) {
            entry.client.call_count += 1;
        }
    }

    /// Returns a deterministic snapshot of every connected client.
    pub(crate) fn snapshot(&self) -> Vec<ConnectedClient> {
        let mut clients: Vec<ConnectedClient> = lock(&self.inner)
            .values()
            .map(|entry| entry.client.clone())
            .collect();
        clients.sort_by(|left, right| {
            left.connected_at
                .cmp(&right.connected_at)
                .then_with(|| left.connection_id.cmp(&right.connection_id))
        });
        clients
    }

    /// Closes one client connection without touching other clients or the
    /// listener. Returns whether that connection was registered.
    pub(crate) fn disconnect(&self, connection_id: &str) -> bool {
        let entry = lock(&self.inner).remove(connection_id);
        match entry {
            Some(entry) => {
                entry.close.send_replace(true);
                true
            }
            None => false,
        }
    }

    /// Closes every registered connection and drops their records.
    pub(crate) fn disconnect_all(&self) {
        let entries: Vec<ClientEntry> = {
            let mut inner = lock(&self.inner);
            inner.drain().map(|(_, entry)| entry).collect()
        };
        for entry in entries {
            entry.close.send_replace(true);
        }
    }

    /// Drops every client record when the endpoint stops.
    pub(crate) fn clear(&self) {
        lock(&self.inner).clear();
    }
}

fn connected_client(info: &ConnectionInfo) -> ConnectedClient {
    ConnectedClient {
        connection_id: info.connection_id.clone(),
        client_name: info.client_name.clone(),
        client_version: info.client_version.clone(),
        parent_name: info.parent_name.clone(),
        parent_pid: info.parent_pid,
        connected_at: unix_now_secs(),
        call_count: 0,
        is_remote: info.is_remote,
        remote_addr: info.remote_addr.clone(),
    }
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
