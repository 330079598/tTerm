//! Per-tab file-level transfer queue scheduler with concurrency cap, dynamic
//! channel budget, task priority, and direction preference (balanced,
//! upload-first, or download-first).
//!
//! Each tab maintains its own concurrency slots and channel budget so
//! transfers on one SSH connection never block another tab. Within a tab,
//! waiting transfers sit in a priority queue ordered by:
//!
//! 1. Explicit task priority (`High` ahead of `Normal`).
//! 2. Configured direction preference (`UploadFirst` or `DownloadFirst`).
//! 3. Arrival sequence number (FIFO).
//!
//! Cancelling or aborting a queued transfer removes it immediately without
//! leaking a concurrency slot or channel budget. A tab's channel budget is
//! shared across the remaining slots, with at least one channel per file.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{oneshot, watch};

use super::{DEFAULT_PARALLELISM, MAX_PARALLELISM, TransferDirection, TransferError};
use crate::sftp::view::transfer::{TransferDirectionPreference, TransferPriority};

/// Default number of concurrent file transfers running side by side per tab.
pub const DEFAULT_MAX_CONCURRENT_TRANSFERS: usize = 2;
/// Maximum configurable concurrent file transfers per tab.
pub const MAX_CONCURRENT_TRANSFERS: usize = 8;

/// Inputs describing a transfer waiting for a per-tab scheduler slot.
#[derive(Clone, Copy, Debug)]
pub struct AcquireRequest<'a> {
    pub tab_id: &'a str,
    pub id: &'a str,
    pub batch_id: Option<&'a str>,
    pub direction: TransferDirection,
    pub priority: TransferPriority,
}

struct Waiter {
    id: String,
    batch_id: Option<String>,
    direction: TransferDirection,
    priority: TransferPriority,
    seq: u64,
    grant: oneshot::Sender<TransferPermit>,
}

#[derive(Default)]
struct TabQueue {
    active: usize,
    allocated_channels: usize,
    waiters: Vec<Waiter>,
    /// Ids and batch ids held by the permits this tab handed out, counted so a
    /// batch id and one of its file ids can share one entry.
    active_ids: HashMap<String, usize>,
}

impl TabQueue {
    fn next_waiter_index(&self, preference: TransferDirectionPreference) -> Option<usize> {
        self.waiters
            .iter()
            .enumerate()
            .min_by_key(|(_, waiter)| {
                let priority_rank = match waiter.priority {
                    TransferPriority::High => 0_u8,
                    TransferPriority::Normal => 1_u8,
                };
                (
                    priority_rank,
                    direction_rank(preference, waiter.direction),
                    waiter.seq,
                )
            })
            .map(|(index, _)| index)
    }

    /// Records `id` and `batch_id` as running, so `prioritize` can tell a
    /// running transfer from one that has not reached the queue yet.
    fn track_active(&mut self, id: &str, batch_id: Option<&str>) {
        self.track(id);
        if let Some(batch) = batch_id {
            self.track(batch);
        }
    }

    fn untrack_active(&mut self, id: &str, batch_id: Option<&str>) {
        self.untrack(id);
        if let Some(batch) = batch_id {
            self.untrack(batch);
        }
    }

    fn is_active_id(&self, id: &str) -> bool {
        self.active_ids.contains_key(id)
    }

    fn track(&mut self, id: &str) {
        *self.active_ids.entry(id.to_owned()).or_insert(0) += 1;
    }

    fn untrack(&mut self, id: &str) {
        let Some(count) = self.active_ids.get_mut(id) else {
            return;
        };
        *count = count.saturating_sub(1);
        if *count == 0 {
            self.active_ids.remove(id);
        }
    }

    fn is_idle(&self) -> bool {
        self.active == 0
            && self.waiters.is_empty()
            && self.allocated_channels == 0
            && self.active_ids.is_empty()
    }
}

fn direction_rank(preference: TransferDirectionPreference, direction: TransferDirection) -> u8 {
    match (preference, direction) {
        (TransferDirectionPreference::Balanced, _) => 0,
        (TransferDirectionPreference::UploadFirst, TransferDirection::Upload) => 0,
        (TransferDirectionPreference::UploadFirst, TransferDirection::Download) => 1,
        (TransferDirectionPreference::DownloadFirst, TransferDirection::Download) => 0,
        (TransferDirectionPreference::DownloadFirst, TransferDirection::Upload) => 1,
    }
}

/// Channels the next transfer on `tab` would get, or `None` when it has to
/// wait: no free concurrency slot, or no channel left in the tab's budget.
///
/// A transfer asks for its fair share, one share of the budget for every
/// concurrency slot the budget can feed, capped by the channels still free. A
/// remainder smaller than a full share therefore starts a transfer instead of
/// holding it back until a running peer releases, and a transfer waits only
/// when the budget has no channel left. Allocated channels never exceed the
/// budget.
fn next_reservation(tab: &TabQueue, max_concurrent: usize, channel_budget: usize) -> Option<usize> {
    let budget = channel_budget.clamp(1, MAX_PARALLELISM);
    if tab.active >= max_concurrent {
        return None;
    }
    let remaining = budget.saturating_sub(tab.allocated_channels);
    if remaining == 0 {
        return None;
    }
    Some(remaining.div_ceil(max_concurrent - tab.active))
}

/// Whether `tab` may start one more transfer right now, ahead of its queue.
fn tab_has_capacity(tab: &TabQueue, max_concurrent: usize, channel_budget: usize) -> bool {
    tab.waiters.is_empty() && next_reservation(tab, max_concurrent, channel_budget).is_some()
}

/// Promotions recorded before their transfer reached the queue, kept in
/// arrival order and capped so ids that never reach
/// [`TransferScheduler::acquire`] cannot grow the set without limit.
#[derive(Default)]
struct PendingPriority {
    order: VecDeque<String>,
    ids: HashSet<String>,
}

/// How many pre-queue promotions are kept before the oldest is dropped.
const MAX_PENDING_PRIORITY: usize = 64;

impl PendingPriority {
    fn insert(&mut self, id: &str) {
        if !self.ids.insert(id.to_owned()) {
            return;
        }
        self.order.push_back(id.to_owned());
        while self.order.len() > MAX_PENDING_PRIORITY {
            if let Some(oldest) = self.order.pop_front() {
                self.ids.remove(&oldest);
            }
        }
    }

    fn remove(&mut self, id: &str) -> bool {
        if !self.ids.remove(id) {
            return false;
        }
        self.order.retain(|entry| entry != id);
        true
    }

    fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    fn clear(&mut self) {
        self.order.clear();
        self.ids.clear();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.ids.len()
    }
}

struct SchedulerState {
    max_concurrent: usize,
    channel_budget: usize,
    preference: TransferDirectionPreference,
    next_seq: u64,
    tabs: HashMap<String, TabQueue>,
    /// Ids promoted before they reached [`TransferScheduler::acquire`].
    pending_priority: PendingPriority,
}

impl SchedulerState {
    fn new(max_concurrent: usize) -> Self {
        Self {
            max_concurrent: max_concurrent.clamp(1, MAX_CONCURRENT_TRANSFERS),
            channel_budget: DEFAULT_PARALLELISM,
            preference: TransferDirectionPreference::Balanced,
            next_seq: 0,
            tabs: HashMap::new(),
            pending_priority: PendingPriority::default(),
        }
    }
}

/// Wakes as many highest-priority waiters in `tab_id` as free slots and free
/// channel budget allow.
///
/// Sending an already-constructed [`TransferPermit`] guarantees that if a
/// waiter is cancelled or dropped after being woken, dropping its `oneshot`
/// receiver automatically drops the permit and releases both the slot and its
/// reserved channel budget.
fn dispatch_tab(inner: &Arc<Mutex<SchedulerState>>, state: &mut SchedulerState, tab_id: &str) {
    let max_concurrent = state.max_concurrent;
    let channel_budget = state.channel_budget;
    let preference = state.preference;

    let Some(tab) = state.tabs.get_mut(tab_id) else {
        return;
    };

    // Each woken waiter takes the share or leftover channel it gets right now,
    // so the loop stops exactly when the budget is spent.
    while let Some(channels) = next_reservation(tab, max_concurrent, channel_budget) {
        let Some(index) = tab.next_waiter_index(preference) else {
            break;
        };
        let waiter = tab.waiters.remove(index);
        tab.active += 1;
        tab.allocated_channels += channels;
        tab.track_active(&waiter.id, waiter.batch_id.as_deref());
        let permit = TransferPermit {
            inner: Arc::clone(inner),
            tab_id: tab_id.to_owned(),
            id: waiter.id,
            batch_id: waiter.batch_id,
            channels,
            released: false,
        };
        if let Err(unsent_permit) = waiter.grant.send(permit) {
            tab.active = tab.active.saturating_sub(1);
            tab.allocated_channels = tab.allocated_channels.saturating_sub(channels);
            tab.untrack_active(&unsent_permit.id, unsent_permit.batch_id.as_deref());
            // Receiver was already dropped; disarm before dropping so `Drop`
            // does not re-lock `inner` on this thread.
            unsent_permit.disarm();
        }
    }

    if tab.is_idle() {
        state.tabs.remove(tab_id);
    }
}

/// Wakes every tab whose queue now fits the current settings.
fn dispatch_all(inner: &Arc<Mutex<SchedulerState>>, state: &mut SchedulerState) {
    let tab_ids: Vec<String> = state.tabs.keys().cloned().collect();
    for tab_id in tab_ids {
        dispatch_tab(inner, state, &tab_id);
    }
}

/// Coordinates concurrent SFTP file transfers per tab with dynamic channel
/// budgeting.
pub struct TransferScheduler {
    inner: Arc<Mutex<SchedulerState>>,
}

impl TransferScheduler {
    /// Creates a scheduler allowing up to `max_concurrent` transfers per tab.
    pub fn new(max_concurrent: usize) -> Self {
        Self {
            inner: Arc::new(Mutex::new(SchedulerState::new(max_concurrent))),
        }
    }

    /// Waits for a transfer slot on `request.tab_id`, returning an RAII permit
    /// carrying its allocated parallel channel count.
    pub async fn acquire(
        &self,
        request: AcquireRequest<'_>,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<TransferPermit, TransferError> {
        if *cancel.borrow_and_update() {
            self.discard_pending_priority(request.id);
            return Err(TransferError::Cancelled);
        }

        let (mut rx, seq) = {
            let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
            let promoted = state.pending_priority.remove(request.id)
                || request
                    .batch_id
                    .is_some_and(|batch| state.pending_priority.contains(batch));
            let effective_priority = if promoted {
                TransferPriority::High
            } else {
                request.priority
            };
            let max_concurrent = state.max_concurrent;
            let channel_budget = state.channel_budget;
            let seq = state.next_seq;
            state.next_seq = state.next_seq.saturating_add(1);

            let tab = state.tabs.entry(request.tab_id.to_owned()).or_default();
            // A transfer never jumps the queue; it starts straight away only
            // while a share or the leftover channel fits right now.
            let immediate = if tab.waiters.is_empty() {
                next_reservation(tab, max_concurrent, channel_budget)
            } else {
                None
            };
            if let Some(channels) = immediate {
                tab.active += 1;
                tab.allocated_channels += channels;
                tab.track_active(request.id, request.batch_id);
                return Ok(TransferPermit {
                    inner: Arc::clone(&self.inner),
                    tab_id: request.tab_id.to_owned(),
                    id: request.id.to_owned(),
                    batch_id: request.batch_id.map(str::to_owned),
                    channels,
                    released: false,
                });
            }

            let (tx, rx) = oneshot::channel();
            tab.waiters.push(Waiter {
                id: request.id.to_owned(),
                batch_id: request.batch_id.map(str::to_owned),
                direction: request.direction,
                priority: effective_priority,
                seq,
                grant: tx,
            });
            (rx, seq)
        };

        let mut guard = WaiterGuard {
            inner: Arc::clone(&self.inner),
            tab_id: request.tab_id.to_owned(),
            seq,
            armed: true,
        };

        let result = tokio::select! {
            biased;
            // A cancel that lands together with a grant wins, so a user abort
            // never starts work; the guard removes the queued waiter and the
            // receiver dropped below returns a permit that arrived anyway.
            _ = wait_until_cancelled(cancel) => Err(TransferError::Cancelled),
            granted = &mut rx => match granted {
                Ok(permit) => {
                    guard.armed = false;
                    Ok(permit)
                }
                Err(_) => Err(TransferError::Cancelled),
            },
        };
        // Dropped outside every lock: a permit that arrived after cancellation
        // frees its slot without re-entering the mutex, and the guard only
        // touches the queue, never a permit.
        drop(rx);
        result
    }

    /// Promotes a queued transfer (or all queued files of a batch) to high
    /// priority.
    ///
    /// A transfer that is already running has nothing left to promote and is
    /// not remembered as pending, which is what keeps the pending set from
    /// growing with ids that can never queue again. Returns whether the id was
    /// found queued or running.
    pub fn prioritize(&self, id: &str) -> bool {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let mut found = false;
        for tab in state.tabs.values_mut() {
            if tab.is_active_id(id) {
                found = true;
            }
            for waiter in &mut tab.waiters {
                if waiter.id == id || waiter.batch_id.as_deref() == Some(id) {
                    waiter.priority = TransferPriority::High;
                    found = true;
                }
            }
        }
        if found {
            state.pending_priority.remove(id);
            return true;
        }
        state.pending_priority.insert(id);
        false
    }

    /// Updates which direction is preferred among equal-priority queued files.
    pub fn set_direction_preference(&self, preference: TransferDirectionPreference) {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        state.preference = preference;
    }

    /// The current direction preference.
    pub fn direction_preference(&self) -> TransferDirectionPreference {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .preference
    }

    /// Applies the concurrency limit, the channel budget and the direction
    /// preference as one atomic update, then wakes every waiter the new
    /// settings fit, so queued work never sees a half-applied configuration.
    pub fn apply_settings(
        &self,
        max_concurrent: usize,
        channel_budget: usize,
        preference: TransferDirectionPreference,
    ) {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        state.max_concurrent = max_concurrent.clamp(1, MAX_CONCURRENT_TRANSFERS);
        state.channel_budget = channel_budget.clamp(1, MAX_PARALLELISM);
        state.preference = preference;
        dispatch_all(&self.inner, &mut state);
    }

    /// Updates the maximum number of concurrent file transfers per tab and
    /// wakes any waiters that now fit.
    pub fn set_max_concurrent(&self, limit: usize) {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        state.max_concurrent = limit.clamp(1, MAX_CONCURRENT_TRANSFERS);
        dispatch_all(&self.inner, &mut state);
    }

    /// The maximum number of concurrent file transfers per tab.
    pub fn max_concurrent(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .max_concurrent
    }

    /// Updates the per-tab SFTP parallel channel budget shared across active
    /// transfers on the same tab.
    ///
    /// Raising the budget wakes queued transfers immediately. Lowering it
    /// below the channels already in use only blocks new starts until enough
    /// running transfers release theirs; it never revokes a live allocation.
    pub fn set_channel_budget(&self, budget: usize) {
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        state.channel_budget = budget.clamp(1, MAX_PARALLELISM);
        dispatch_all(&self.inner, &mut state);
    }

    /// The per-tab SFTP parallel channel budget.
    pub fn channel_budget(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .channel_budget
    }

    /// Whether `tab_id` can start another transfer right now: it has a free
    /// concurrency slot and one more reservation fits the remaining channel
    /// budget.
    pub fn has_free_slot(&self, tab_id: &str) -> bool {
        let state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let max_concurrent = state.max_concurrent;
        let channel_budget = state.channel_budget;
        state
            .tabs
            .get(tab_id)
            .is_none_or(|tab| tab_has_capacity(tab, max_concurrent, channel_budget))
    }

    /// Drops a promotion recorded before its transfer reached
    /// [`TransferScheduler::acquire`], for one the user cancelled while it was
    /// still starting.
    pub fn discard_pending_priority(&self, id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_priority
            .remove(id)
    }

    /// Drops every promotion recorded before its transfer reached
    /// [`TransferScheduler::acquire`]. Promotions already applied to queued
    /// transfers stay.
    pub fn clear_pending_priority(&self) {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_priority
            .clear();
    }
}

/// Removes a queued waiter when its waiting future ends without a permit.
///
/// A task aborted while it waits never runs the cancellation branch of
/// [`TransferScheduler::acquire`], so without this guard its waiter would stay
/// in the queue until the next dispatch noticed the dead oneshot sender.
struct WaiterGuard {
    inner: Arc<Mutex<SchedulerState>>,
    tab_id: String,
    seq: u64,
    armed: bool,
}

impl Drop for WaiterGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(tab) = state.tabs.get_mut(&self.tab_id) else {
            return;
        };
        if let Some(position) = tab.waiters.iter().position(|waiter| waiter.seq == self.seq) {
            tab.waiters.remove(position);
        }
        if tab.is_idle() {
            state.tabs.remove(&self.tab_id);
        }
    }
}

/// RAII guard representing one active transfer slot and its allocated SFTP
/// channels on a tab.
pub struct TransferPermit {
    inner: Arc<Mutex<SchedulerState>>,
    tab_id: String,
    id: String,
    batch_id: Option<String>,
    channels: usize,
    released: bool,
}

impl TransferPermit {
    /// Parallel SFTP channels allocated to this transfer from the tab's budget.
    pub fn channels(&self) -> usize {
        self.channels
    }

    fn disarm(mut self) {
        self.released = true;
    }
}

impl Drop for TransferPermit {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        let mut state = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(tab) = state.tabs.get_mut(&self.tab_id) {
            tab.active = tab.active.saturating_sub(1);
            tab.allocated_channels = tab.allocated_channels.saturating_sub(self.channels);
            tab.untrack_active(&self.id, self.batch_id.as_deref());
        }
        dispatch_tab(&self.inner, &mut state, &self.tab_id);
    }
}

async fn wait_until_cancelled(cancel: &mut watch::Receiver<bool>) {
    while !*cancel.borrow_and_update() {
        if cancel.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests;
