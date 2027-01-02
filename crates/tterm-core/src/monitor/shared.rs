//! A monitor borrows the terminal transport only to open its own SSH channel.
use super::{
    cadence::Cache, diagnostics::Details, session::read_sample, types::ServerMetricsSnapshot,
};
use crate::core::state::ActiveSession;
use crate::ssh::{context::ConnectionContext, jump::pool::PooledSession, types::SshClientHandler};
use std::{
    sync::{Arc, OnceLock, Weak},
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{Instant, timeout},
};

type Transport = PooledSession<SshClientHandler>;
pub(crate) type Slot = Arc<OnceLock<Source>>;

pub(crate) struct Source {
    transport: Weak<Transport>,
    cache: Arc<Mutex<Cache>>,
    lifetime: tokio::sync::watch::Sender<()>,
}

/// Only diagnostics share this permit. The shell reader and writer never acquire it.
pub(crate) struct Permit {
    transport: Weak<Transport>,
    cache: tokio::sync::OwnedMutexGuard<Cache>,
    lifetime: tokio::sync::watch::Receiver<()>,
}

impl Permit {
    fn new(source: &Source, cache: tokio::sync::OwnedMutexGuard<Cache>) -> Self {
        Self {
            transport: source.transport.clone(),
            cache,
            lifetime: source.lifetime.subscribe(),
        }
    }

    pub(crate) fn is_current(&self) -> bool {
        self.lifetime.has_changed().is_ok()
    }

    /// Keep the request alive until we know the channel id and can close it safely.
    pub(crate) async fn open(
        mut self,
        limit: Duration,
    ) -> Result<(Self, russh::Channel<russh::client::Msg>), String> {
        let session = self.transport.upgrade().ok_or("SSH connection closed")?;
        let mut opening = Box::pin(async move { session.handle.channel_open_session().await });
        match timeout(limit, &mut opening).await {
            Ok(result) => result.map(|channel| (self, channel)).map_err(|e| {
                format!("Cannot open a monitor channel. Check the server session limit: {e}")
            }),
            Err(_) => {
                // SSH has no cancel-open message. Keep one pending request until
                // confirmation or disconnect instead of leaking a session per retry.
                tokio::spawn(async move {
                    let _exclusive = self.cache;
                    tokio::select! {
                        _ = self.lifetime.changed() => {}
                        result = opening => {
                            if let Ok(channel) = result {
                                let _ = timeout(Duration::from_millis(500), channel.close()).await;
                            }
                        }
                    }
                });
                Err("Monitor channel timed out".into())
            }
        }
    }
}

/// Reserve the first diagnostic channel for the optional OS probe. Servers with
/// MaxSessions=2 have room for the terminal and only one other session.
pub(crate) fn publish(slot: &Slot, transport: &Arc<Transport>) -> Option<Permit> {
    let source = Source {
        transport: Arc::downgrade(transport),
        cache: Arc::default(),
        lifetime: tokio::sync::watch::Sender::new(()),
    };
    let cache = source.cache.clone().try_lock_owned().ok()?;
    let first = Permit::new(&source, cache);
    slot.set(source).ok()?;
    Some(first)
}

/// Detach from both terminal locks before doing any network work.
pub(super) async fn lookup(
    app: &ConnectionContext,
    id: &str,
    nonce: u32,
) -> Result<Option<Slot>, String> {
    let map = app.ptys.upgrade().ok_or("Terminal workspace closed")?;
    let active = {
        let tabs = map.read().await;
        let Some(tab) = tabs.get(id) else {
            return Ok(None);
        };
        if tab.session_nonce != nonce {
            return Err("Monitor session was replaced".into());
        }
        tab.active.clone()
    };
    let guard = active.lock().await;
    match guard.as_ref() {
        Some(ActiveSession::Ssh(ssh)) if !ssh.task.is_finished() => Ok(Some(ssh.monitor.clone())),
        _ => Err("Waiting for the SSH terminal to connect".into()),
    }
}

pub(super) async fn sample(
    app: &ConnectionContext,
    id: &str,
    nonce: u32,
    slot: Slot,
    details: Details,
    mut cancel: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Result<ServerMetricsSnapshot, String> {
    let source = slot.get().ok_or("Waiting for SSH authentication")?;
    let cancelled = async {
        if let Some(receiver) = cancel.as_mut() {
            let _ = receiver.await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(cancelled);
    // A returning tab may race the previous channel's close. Queue only the current
    // request, and discard superseded waiters before they send anything.
    let cache = tokio::select! {
        biased;
        _ = &mut cancelled => return Err("Monitor sample cancelled".into()),
        guard = timeout(Duration::from_secs(7), source.cache.clone().lock_owned()) =>
            guard.map_err(|_| "Previous monitor channel is still busy")?,
    };
    let started = Instant::now();
    let (mut permit, channel) = Permit::new(source, cache)
        .open(Duration::from_secs(5))
        .await?;
    let latency = started.elapsed().as_millis() as u64;
    let result = read_sample(channel, &mut permit.cache, details, latency, cancelled).await?;
    drop(permit);
    // An automatic reconnect may replace the attempt without changing the tab nonce.
    if !lookup(app, id, nonce)
        .await?
        .is_some_and(|live| Arc::ptr_eq(&slot, &live))
    {
        return Err("SSH reconnected during monitoring".into());
    }
    Ok(result)
}
