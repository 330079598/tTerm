//! A small pool of SSH connections shared by MCP remote commands.
//!
//! Connections are keyed by a plan fingerprint so commands to the same host
//! reuse one authenticated session without touching the terminal tabs or the
//! SFTP drawer's pool.

use crate::core::session::types::SessionPlan;
use crate::ssh::jump::connect::JumpChain;
use crate::ssh::types::SshClientHandler;
use russh::Disconnect;
use russh::client::Handle;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::fmt::Write as _;
use std::future::Future;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

/// Identifies which plan can share a live authenticated connection.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ConnectionKey {
    /// Where, as whom, and through which route and key files.
    id: String,
    /// Hash of the secrets in use, so a command never reuses a session opened
    /// with different credentials.
    credentials: u64,
}

impl ConnectionKey {
    pub(crate) fn for_plan(plan: &SessionPlan) -> Self {
        let mut id = format!(
            "{}|{}:{}|{}|{}|{}|{}|{}",
            plan.profile_id.as_deref().unwrap_or(&plan.profile_name),
            plan.host.as_deref().unwrap_or_default(),
            plan.port,
            plan.username.as_deref().unwrap_or_default(),
            plan.private_key_path.as_deref().unwrap_or_default(),
            plan.certificate_path.as_deref().unwrap_or_default(),
            plan.keepalive_interval_secs,
            plan.keepalive_count_max,
        );
        let mut hasher = DefaultHasher::new();
        plan.use_agent.hash(&mut hasher);
        plan.keyboard_interactive.hash(&mut hasher);
        plan.auto_auth.hash(&mut hasher);
        plan.password.hash(&mut hasher);
        plan.private_key_passphrase.hash(&mut hasher);
        for jump in &plan.jump_hosts {
            let _ = write!(
                id,
                "|{}@{}:{}#{}#{}#{}#{}#{}",
                jump.username,
                jump.host,
                jump.port,
                jump.private_key_path.as_deref().unwrap_or_default(),
                jump.certificate_path.as_deref().unwrap_or_default(),
                jump.profile_id.as_deref().unwrap_or_default(),
                jump.use_agent,
                jump.keyboard_interactive,
            );
            jump.auto_auth.hash(&mut hasher);
            jump.password.hash(&mut hasher);
            jump.private_key_passphrase.hash(&mut hasher);
        }
        if let Some(proxy) = &plan.proxy {
            let _ = write!(
                id,
                "|proxy {:?} {}@{}:{} {}",
                proxy.kind,
                proxy.username.as_deref().unwrap_or_default(),
                proxy.host,
                proxy.port,
                proxy.command.as_deref().unwrap_or_default(),
            );
            proxy.password.as_deref().hash(&mut hasher);
        }
        Self {
            id,
            credentials: hasher.finish(),
        }
    }
}

/// An authenticated SSH session and the jump chain that carries it.
pub(crate) struct PooledConnection {
    pub(crate) handle: Arc<Handle<SshClientHandler>>,
    _jump_chain: Option<JumpChain>,
}

impl PooledConnection {
    pub(crate) fn new(handle: Handle<SshClientHandler>, jump_chain: Option<JumpChain>) -> Self {
        Self {
            handle: Arc::new(handle),
            _jump_chain: jump_chain,
        }
    }
}

struct SlotState {
    current: Option<Arc<PooledConnection>>,
    closed: bool,
}

struct Slot {
    /// Serializes dials so concurrent commands share one connection attempt.
    dial: tokio::sync::Mutex<()>,
    state: Mutex<SlotState>,
}

impl Slot {
    fn new() -> Self {
        Self {
            dial: tokio::sync::Mutex::new(()),
            state: Mutex::new(SlotState {
                current: None,
                closed: false,
            }),
        }
    }

    fn live(&self) -> Option<Arc<PooledConnection>> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if state
            .current
            .as_ref()
            .is_some_and(|connection| connection.handle.is_closed())
        {
            state.current = None;
            return None;
        }
        state.current.clone()
    }
}

/// Live MCP connections by plan fingerprint. Closing idle sessions after a few
/// minutes can be added on top of this map without changing callers.
#[derive(Default)]
pub(crate) struct ConnectionPool {
    slots: Mutex<HashMap<ConnectionKey, Arc<Slot>>>,
}

impl ConnectionPool {
    fn slot(&self, key: &ConnectionKey) -> Arc<Slot> {
        self.slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .entry(key.clone())
            .or_insert_with(|| Arc::new(Slot::new()))
            .clone()
    }

    /// Reuses a live connection for `key`, or runs `dial` once to open one.
    pub(crate) async fn acquire<F, Fut>(
        &self,
        key: ConnectionKey,
        dial: F,
    ) -> Result<Arc<PooledConnection>, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<PooledConnection, String>>,
    {
        let slot = self.slot(&key);
        if let Some(connection) = slot.live() {
            return Ok(connection);
        }

        let _dialing = slot.dial.lock().await;
        if let Some(connection) = slot.live() {
            return Ok(connection);
        }

        let connection = Arc::new(dial().await?);
        let closed = {
            let mut state = slot
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if state.closed {
                true
            } else {
                state.current = Some(connection.clone());
                false
            }
        };
        if closed {
            close_connection(&connection).await;
            return Err("The MCP connection pool was closed".to_string());
        }
        Ok(connection)
    }

    /// Ends every pooled session immediately; later calls open new connections.
    pub(crate) async fn close_all(&self) {
        let slots: Vec<Arc<Slot>> = {
            let mut slots = self
                .slots
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            slots.drain().map(|(_, slot)| slot).collect()
        };
        for slot in slots {
            let connection = {
                let mut state = slot
                    .state
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                state.closed = true;
                state.current.take()
            };
            if let Some(connection) = connection {
                close_connection(&connection).await;
            }
        }
    }
}

async fn close_connection(connection: &PooledConnection) {
    let _ = connection
        .handle
        .disconnect(Disconnect::ByApplication, "MCP connection closed", "en")
        .await;
}
