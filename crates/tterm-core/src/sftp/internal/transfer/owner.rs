//! Ownership of a transfer's destination path.
//!
//! Two transfers must never write one destination at the same time, and a
//! cancelled transfer keeps ownership of its checkpoint files until somebody
//! deletes them. This module keeps one short-lived record per destination: a
//! running record refuses a second claim, a stopped record hands out a
//! [`CleanupTicket`] to the caller that may delete the checkpoint files.
//! Claiming the ticket marks the record ticketed, so clearing history cannot
//! drop a deletion that was already planned.
//!
//! The registry is a process-global table behind a `std::sync::Mutex` that is
//! only ever held for a map operation and never across an `.await`.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;

use super::{TransferDirection, TransferError, TransferOutcome};
use crate::core::session::types::SessionPlan;
use std::sync::Arc;

/// Separate servers may expose the same absolute path. Tabs reaching the
/// same account through the same route must share checkpoint ownership.
#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct Server {
    host: String,
    port: u16,
    username: String,
    sudo: bool,
    hops: Vec<(String, u16, String)>,
    proxy: Option<(String, u16, String)>,
}

impl Server {
    /// Capture only the routing information, never the credentials.
    pub fn from_plan(plan: &SessionPlan) -> Result<Self, String> {
        Ok(Self {
            host: plan
                .host
                .as_deref()
                .ok_or("Host is required")?
                .to_ascii_lowercase(),
            port: plan.port,
            username: plan.username.clone().ok_or("Username is required")?,
            sudo: plan.sftp_sudo,
            hops: plan
                .jump_hosts
                .iter()
                .map(|hop| {
                    (
                        hop.host.to_ascii_lowercase(),
                        hop.port,
                        hop.username.clone(),
                    )
                })
                .collect(),
            proxy: plan.proxy.as_ref().map(|proxy| {
                (
                    proxy.host.to_ascii_lowercase(),
                    proxy.port,
                    proxy.name.clone(),
                )
            }),
        })
    }
}

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
struct Destination {
    server: Option<Arc<Server>>,
    path: String,
}

/// One record per normalized destination path.
static REGISTRY: LazyLock<Mutex<HashMap<Destination, Ownership>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// A new generation invalidates outstanding cleanup requests on retry.
static NEXT_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Lifecycle of the record that holds a destination path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// A transfer is writing the destination.
    Running,
    /// The transfer was cancelled; its checkpoint files may be deleted.
    Stopped,
    /// A cleanup ticket was handed out and the deletion is planned.
    Ticketed,
    /// A cleanup holds the destination exclusively.
    Cleaning,
}

struct Ownership {
    generation: u64,
    tab_id: String,
    transfer_id: String,
    direction: TransferDirection,
    destination: String,
    state: State,
}

fn lock() -> MutexGuard<'static, HashMap<Destination, Ownership>> {
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Normalizes a remote POSIX path so `/a/./b/../c` and `/a/c` share a key.
///
/// A relative path may leave its own root, so leading `..` segments are kept
/// instead of being collapsed away; an absolute path never walks above `/`.
fn normalize_posix(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if parts.last() == Some(&"..") || (!absolute && parts.is_empty()) {
                    parts.push("..");
                } else {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

fn fold_components(path: &Path) -> PathBuf {
    let mut folded = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !folded.pop() && !folded.has_root() {
                    folded.push(component.as_os_str());
                }
            }
            other => folded.push(other.as_os_str()),
        }
    }
    folded
}

/// Normalizes a local destination by canonicalizing the longest existing
/// ancestor and appending the parts that do not exist yet.
///
/// The part file is a sibling of the destination. Following a symlink at
/// the final component would change the key if that link were replaced.
async fn normalize_local(path: &str) -> String {
    let raw = std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path));
    for parent in raw.ancestors().skip(1) {
        if let Ok(canonical) = tokio::fs::canonicalize(parent).await
            && let Ok(suffix) = raw.strip_prefix(parent)
        {
            let resolved = strip_verbatim(canonical).join(suffix);
            return fold_components(&resolved).to_string_lossy().into_owned();
        }
    }
    fold_components(&strip_verbatim(raw))
        .to_string_lossy()
        .into_owned()
}

/// Removes the verbatim prefix Windows canonicalization adds, so a canonical
/// path and the user supplied path share one key.
#[cfg(windows)]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

#[cfg(not(windows))]
fn strip_verbatim(path: PathBuf) -> PathBuf {
    path
}

async fn destination_key(direction: TransferDirection, destination: &str) -> String {
    match direction {
        TransferDirection::Upload => format!("remote:{}", normalize_posix(destination)),
        TransferDirection::Download => {
            let key = format!("local:{}", normalize_local(destination).await);
            if cfg!(windows) {
                key.to_lowercase()
            } else {
                key
            }
        }
    }
}

/// A dropped or aborted future must relinquish its active claim.
struct Claim {
    key: Destination,
    stopped: bool,
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut registry = lock();
        // A Running claim is exclusive and cannot be superseded before drop.
        if self.stopped {
            if let Some(entry) = registry.get_mut(&self.key) {
                entry.state = State::Stopped;
            }
        } else {
            registry.remove(&self.key);
        }
    }
}

/// Runs one transfer while owning its destination path.
///
/// A destination another transfer is writing is refused with
/// [`TransferError::Failed`]. When `cancel` is already set the transfer future
/// is never polled and no ownership is taken. A cancelled transfer keeps its
/// ownership as stopped, so [`cleanup_ticket`] can hand out a [`CleanupTicket`].
pub(crate) async fn run_owned<F>(
    direction: TransferDirection,
    server: Option<Arc<Server>>,
    tab_id: &str,
    transfer_id: &str,
    destination: &str,
    cancel: watch::Receiver<bool>,
    transfer: F,
) -> Result<TransferOutcome, TransferError>
where
    F: Future<Output = Result<TransferOutcome, TransferError>>,
{
    if *cancel.borrow() {
        return Err(TransferError::Cancelled);
    }

    let key = Destination {
        server,
        path: destination_key(direction, destination).await,
    };
    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    {
        let mut registry = lock();
        // Normalizing the path awaits, so a cancel may have arrived meanwhile.
        // Checking again keeps a cancelled attempt from taking a checkpoint a
        // newer attempt already owns.
        if *cancel.borrow() {
            return Err(TransferError::Cancelled);
        }
        let same_transfer_elsewhere = registry.iter().any(|(entry_key, entry)| {
            entry.tab_id == tab_id
                && entry.transfer_id == transfer_id
                && entry_key != &key
                && matches!(entry.state, State::Running | State::Cleaning)
        });
        if same_transfer_elsewhere {
            return Err(TransferError::Failed(format!(
                "transfer '{transfer_id}' is already running in tab '{tab_id}'"
            )));
        }
        let busy = registry
            .get(&key)
            .is_some_and(|entry| matches!(entry.state, State::Running | State::Cleaning));
        if busy {
            return Err(TransferError::Failed(format!(
                "destination '{destination}' is already being written by another transfer"
            )));
        }
        // A new attempt of this transfer reclaims the destination and drops the
        // stopped or ticketed records an earlier attempt left behind.
        registry.retain(|_, entry| {
            !(entry.tab_id == tab_id
                && entry.transfer_id == transfer_id
                && matches!(entry.state, State::Stopped | State::Ticketed))
        });
        registry.insert(
            key.clone(),
            Ownership {
                generation,
                tab_id: tab_id.to_string(),
                transfer_id: transfer_id.to_string(),
                direction,
                destination: destination.to_string(),
                state: State::Running,
            },
        );
    }

    let mut claim = Claim {
        key,
        stopped: false,
    };
    let result = transfer.await;
    claim.stopped = matches!(result, Err(TransferError::Cancelled));
    result
}

/// Registers a transfer recovered after a restart as a stopped owner.
///
/// There is no in-process completion future to turn a recovered job into a
/// stopped claim, so this creates one directly before the row is shown or a
/// connection is restored. `server` carries the secret-free routing identity
/// when the caller knows it. A destination already held by a running or
/// cleaning transfer is never replaced; `Ok(())` means the stopped record now
/// owns its destination and can issue a [`CleanupTicket`].
pub async fn register_recovered(
    tab_id: &str,
    transfer_id: &str,
    direction: TransferDirection,
    destination: &str,
    server: Option<Arc<Server>>,
) -> Result<(), String> {
    if tab_id.trim().is_empty() {
        return Err("A recovered transfer needs a tab id".into());
    }
    if transfer_id.trim().is_empty() {
        return Err("A recovered transfer needs a transfer id".into());
    }
    if destination.trim().is_empty() {
        return Err("A recovered transfer needs a destination".into());
    }

    let path = destination_key(direction, destination).await;
    let key = Destination { server, path };
    let mut registry = lock();
    let active_conflict = registry.iter().any(|(entry_key, entry)| {
        matches!(entry.state, State::Running | State::Cleaning)
            && (entry_key == &key
                || (entry_key.path == key.path
                    && (entry_key.server.is_none() || key.server.is_none()))
                || (entry.tab_id == tab_id && entry.transfer_id == transfer_id))
    });
    if active_conflict {
        return Err(format!(
            "Destination '{destination}' is already owned by a running transfer"
        ));
    }

    let generation = NEXT_GENERATION.fetch_add(1, Ordering::Relaxed);
    // A recovered job replaces only this transfer's own stale stopped record,
    // so two tabs can never claim the same recovered cleanup twice.
    registry.retain(|_, entry| {
        !(entry.tab_id == tab_id
            && entry.transfer_id == transfer_id
            && matches!(entry.state, State::Stopped | State::Ticketed))
    });
    registry.insert(
        key,
        Ownership {
            generation,
            tab_id: tab_id.to_string(),
            transfer_id: transfer_id.to_string(),
            direction,
            destination: destination.to_string(),
            state: State::Stopped,
        },
    );
    Ok(())
}

/// Proof that a stopped transfer owned a destination path, together with the
/// cleanup it is allowed to run.
#[derive(Debug)]
pub struct CleanupTicket {
    generation: u64,
    key: Destination,
    tab_id: String,
    transfer_id: String,
    direction: TransferDirection,
    destination: String,
    /// Set when an unstarted cleanup is returned to [`State::Stopped`].
    released: bool,
}

impl CleanupTicket {
    /// Refuse deletion if a tab now points at a different account or server.
    ///
    /// A recovered transfer may not know its routing identity yet, so `None`
    /// keeps the generation and path guards without rejecting the next live
    /// connection that reconnects for the same destination.
    pub(crate) fn verify_server(&self, plan: &SessionPlan) -> Result<(), String> {
        let Some(expected) = self.key.server.as_deref() else {
            return Ok(());
        };
        if expected != &Server::from_plan(plan)? {
            return Err("The upload connection changed. Check the transfer destination.".into());
        }
        Ok(())
    }

    /// Returns an unstarted cleanup to the stopped state so it can be retried.
    ///
    /// Callers use this before [`Self::cleanup`] when a temporary condition,
    /// such as an unavailable upload connection, must not drop the only owner
    /// that can delete the checkpoint later.
    pub(crate) fn restore_stopped(mut self) {
        let mut registry = lock();
        if let Some(entry) = registry.get_mut(&self.key)
            && entry.generation == self.generation
            && entry.tab_id == self.tab_id
            && entry.transfer_id == self.transfer_id
            && matches!(entry.state, State::Ticketed | State::Cleaning)
        {
            entry.state = State::Stopped;
            self.released = true;
        }
    }

    /// The original destination path the stopped transfer wrote to.
    pub fn destination(&self) -> &str {
        &self.destination
    }

    /// The tab that owned the stopped transfer.
    pub fn tab_id(&self) -> &str {
        &self.tab_id
    }

    /// The id of the stopped transfer.
    pub fn transfer_id(&self) -> &str {
        &self.transfer_id
    }

    /// The direction of the stopped transfer.
    pub fn direction(&self) -> TransferDirection {
        self.direction
    }

    /// Runs `cleanup` while holding the destination path exclusively.
    ///
    /// The ticket is stale, and `cleanup` is never polled, when the record it
    /// points at was replaced by a newer attempt.
    pub async fn cleanup<F>(self, cleanup: F) -> Result<(), String>
    where
        F: Future<Output = Result<(), String>>,
    {
        // A directory symlink may now point to a different destination.
        if destination_key(self.direction, &self.destination).await != self.key.path {
            return Err("The checkpoint directory changed. Check the transfer destination.".into());
        }
        {
            let mut registry = lock();
            let active_conflict = registry.iter().any(|(other_key, entry)| {
                other_key != &self.key
                    && other_key.path == self.key.path
                    && matches!(entry.state, State::Running | State::Cleaning)
                    && (self.key.server.is_none()
                        || other_key.server.is_none()
                        || other_key.server == self.key.server)
            });
            if active_conflict {
                let destination = self.destination.clone();
                drop(registry);
                self.restore_stopped();
                return Err(format!(
                    "Destination '{destination}' is already being written by another transfer"
                ));
            }
            let current = registry.get_mut(&self.key).filter(|entry| {
                entry.generation == self.generation
                    && entry.state == State::Ticketed
                    && entry.tab_id == self.tab_id
                    && entry.transfer_id == self.transfer_id
            });
            match current {
                Some(entry) => entry.state = State::Cleaning,
                None => return Err("cleanup ticket is no longer valid".to_string()),
            }
        }

        cleanup.await
    }
}

impl Drop for CleanupTicket {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        // Dropping the ticket either abandons a planned deletion or releases
        // the path when a cleanup ends or is interrupted. A newer record at the
        // key has another generation and is left alone.
        let mut registry = lock();
        let owned = registry.get(&self.key).is_some_and(|entry| {
            entry.generation == self.generation
                && matches!(entry.state, State::Ticketed | State::Cleaning)
        });
        if owned {
            registry.remove(&self.key);
        }
    }
}

/// Returns a ticket for the stopped transfer `transfer_id` of `tab_id`, if one
/// owns a destination right now.
///
/// Claiming the ticket turns the record ticketed, which stops a second claim
/// and keeps [`forget_stopped`] from dropping the planned deletion.
pub fn cleanup_ticket(tab_id: &str, transfer_id: &str) -> Option<CleanupTicket> {
    let mut registry = lock();
    let (key, entry) = registry.iter_mut().find(|(_, entry)| {
        entry.state == State::Stopped && entry.tab_id == tab_id && entry.transfer_id == transfer_id
    })?;
    entry.state = State::Ticketed;
    Some(CleanupTicket {
        generation: entry.generation,
        key: key.clone(),
        tab_id: entry.tab_id.clone(),
        transfer_id: entry.transfer_id.clone(),
        direction: entry.direction,
        destination: entry.destination.clone(),
        released: false,
    })
}

/// Drops the stopped record of `transfer_id` in `tab_id` without cleaning up.
///
/// Returns `true` when a matching record was removed. Callers use it to reclaim
/// a stopped entry they will never clean up. A ticketed record is left alone so
/// a cleanup that was already handed out still runs.
pub fn forget_stopped(tab_id: &str, transfer_id: &str) -> bool {
    let mut registry = lock();
    let key = registry
        .iter()
        .find(|(_, entry)| {
            entry.state == State::Stopped
                && entry.tab_id == tab_id
                && entry.transfer_id == transfer_id
        })
        .map(|(key, _)| key.clone());
    match key {
        Some(key) => registry.remove(&key).is_some(),
        None => false,
    }
}

#[cfg(test)]
mod tests;
