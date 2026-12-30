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
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Idle time after which a pooled connection without in-flight users closes.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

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
    in_flight: usize,
    last_used: Instant,
}

impl SlotState {
    fn begin_use(&mut self, now: Instant) {
        self.in_flight = self.in_flight.saturating_add(1);
        self.last_used = now;
    }

    fn end_use(&mut self, now: Instant) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.last_used = now;
    }
}

fn is_idle_reapable(state: &SlotState, now: Instant, idle_timeout: Duration) -> bool {
    idle_connection_reapable(
        state.in_flight,
        state.current.is_some(),
        now.saturating_duration_since(state.last_used),
        idle_timeout,
    )
}

/// Whether an idle pooled connection has no users and has expired.
pub(super) fn idle_connection_reapable(
    in_flight: usize,
    has_connection: bool,
    idle_for: Duration,
    idle_timeout: Duration,
) -> bool {
    in_flight == 0 && has_connection && idle_for >= idle_timeout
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
                in_flight: 0,
                last_used: Instant::now(),
            }),
        }
    }

    fn lock_state(&self) -> MutexGuard<'_, SlotState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn live(&self) -> Option<Arc<PooledConnection>> {
        let mut state = self.lock_state();
        if state.closed {
            return None;
        }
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

    fn take_if_reapable(
        &self,
        now: Instant,
        idle_timeout: Duration,
    ) -> Option<Arc<PooledConnection>> {
        let mut state = self.lock_state();
        if !is_idle_reapable(&state, now, idle_timeout) {
            return None;
        }
        state.closed = true;
        state.current.take()
    }
}

/// A borrowed connection that keeps its pool slot marked in use.
pub(crate) struct PooledLease {
    connection: Arc<PooledConnection>,
    slot: Arc<Slot>,
}

impl PooledLease {
    /// The live SSH handle this lease keeps from being reaped.
    pub(crate) fn handle(&self) -> &Arc<Handle<SshClientHandler>> {
        &self.connection.handle
    }
}

impl Drop for PooledLease {
    fn drop(&mut self) {
        self.slot.lock_state().end_use(Instant::now());
    }
}

/// Live MCP connections by plan fingerprint.
pub(crate) struct ConnectionPool {
    slots: Mutex<HashMap<ConnectionKey, Arc<Slot>>>,
    idle_timeout: Duration,
}

impl Default for ConnectionPool {
    fn default() -> Self {
        Self::with_idle_timeout(DEFAULT_IDLE_TIMEOUT)
    }
}

impl ConnectionPool {
    /// Builds a pool that reaps idle connections after `idle_timeout`.
    pub(super) fn with_idle_timeout(idle_timeout: Duration) -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            idle_timeout,
        }
    }

    fn slot(&self, key: &ConnectionKey) -> Arc<Slot> {
        self.slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .entry(key.clone())
            .or_insert_with(|| Arc::new(Slot::new()))
            .clone()
    }

    fn lease(slot: Arc<Slot>, connection: Arc<PooledConnection>) -> PooledLease {
        slot.lock_state().begin_use(Instant::now());
        PooledLease { connection, slot }
    }

    /// Reuses a live connection for `key`, or runs `dial` once to open one.
    pub(crate) async fn acquire<F, Fut>(
        &self,
        key: ConnectionKey,
        dial: F,
    ) -> Result<PooledLease, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<PooledConnection, String>>,
    {
        let _ = self.reap_idle(self.idle_timeout);
        let slot = self.slot(&key);
        if let Some(connection) = slot.live() {
            return Ok(Self::lease(slot, connection));
        }

        let _dialing = slot.dial.lock().await;
        if let Some(connection) = slot.live() {
            return Ok(Self::lease(Arc::clone(&slot), connection));
        }

        let connection = Arc::new(dial().await?);
        let closed = {
            let mut state = slot.lock_state();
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
        Ok(Self::lease(Arc::clone(&slot), connection))
    }

    fn take_idle(&self, idle_timeout: Duration) -> Vec<Arc<PooledConnection>> {
        let now = Instant::now();
        let mut slots = self
            .slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut reclaimed = Vec::new();
        slots.retain(|_, slot| {
            if let Some(connection) = slot.take_if_reapable(now, idle_timeout) {
                reclaimed.push(connection);
                false
            } else {
                true
            }
        });
        reclaimed
    }

    /// Removes expired idle sessions and returns how many were reclaimed.
    pub(super) fn reap_idle(&self, idle_timeout: Duration) -> usize {
        let reclaimed = self.take_idle(idle_timeout);
        let count = reclaimed.len();
        if reclaimed.is_empty() {
            return 0;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                for connection in reclaimed {
                    close_connection(&connection).await;
                }
            });
        }
        count
    }

    /// Removes expired idle sessions and disconnects them before returning.
    pub(super) async fn reap_idle_async(&self) -> usize {
        let reclaimed = self.take_idle(self.idle_timeout);
        let count = reclaimed.len();
        for connection in reclaimed {
            close_connection(&connection).await;
        }
        count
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
                let mut state = slot.lock_state();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_state_tracks_leases_and_idle_time() {
        let start = Instant::now();
        let timeout = Duration::from_secs(300);
        let mut state = SlotState {
            current: None,
            closed: false,
            in_flight: 0,
            last_used: start,
        };
        state.begin_use(start);
        assert_eq!(state.in_flight, 1);
        assert!(!idle_connection_reapable(
            1,
            true,
            Duration::from_secs(600),
            timeout
        ));
        let released = start + Duration::from_secs(100);
        state.end_use(released);
        assert_eq!(state.in_flight, 0);
        assert_eq!(state.last_used, released);
        assert!(!idle_connection_reapable(
            0,
            true,
            Duration::from_secs(299),
            timeout
        ));
        assert!(idle_connection_reapable(0, true, timeout, timeout));
        assert!(!is_idle_reapable(
            &state,
            released + Duration::from_secs(600),
            timeout
        ));
    }
}
