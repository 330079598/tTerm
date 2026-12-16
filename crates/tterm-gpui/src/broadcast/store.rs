//! The broadcast state machine and the serial write queue behind it.
//!
//! The store is a pure state machine: it never touches a session, a window or
//! the translation catalogue, so every rule below is unit-testable on its own.
//! Writes go through [`BroadcastWriteQueue`], which runs one batch at a time in
//! submission order, so every target receives the same bytes in the same order
//! no matter how fast the user types.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;
use tterm_core::core::batch_write::{PtyWriteResult, PtyWriteStatus, PtyWriteTarget};
use tterm_core::services::AppServices;

/// How the panel sends: one command line, or the primary input's live keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BroadcastMode {
    /// A command typed into the panel is written to every target.
    #[default]
    Command,
    /// Everything typed in the primary input is written to every target.
    Live,
}

/// Whether a live broadcast runs, and whether it currently forwards keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveBroadcastState {
    /// No live broadcast is installed.
    #[default]
    Idle,
    /// Keys typed in the source tab are broadcast to every target.
    Active,
    /// Keys typed in the source tab stay in the source tab.
    Paused,
}

impl LiveBroadcastState {
    /// Whether a live broadcast is installed, paused or running.
    pub fn is_running(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

/// What a tab's session reports about its connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BroadcastConnectionState {
    /// The session accepts writes.
    Connected,
    /// The session is still being opened.
    Connecting,
    /// The session is being re-established.
    Reconnecting,
    /// The session is gone or refused its last write.
    Disconnected,
}

/// One tab the panel lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastTabInfo {
    /// The tab's id, which is the `tab_id` of its PTY write target.
    pub tab_id: String,
    /// The session generation the tab currently holds.
    pub session_nonce: u32,
    /// The label the panel shows for the tab.
    pub title: String,
    /// Whether the tab is an SSH session rather than a local shell.
    pub is_ssh: bool,
    /// Whether the tab is one of the visible panes.
    pub is_visible: bool,
    /// What the tab's session reports.
    pub connection_state: BroadcastConnectionState,
}

impl BroadcastTabInfo {
    /// The write target that addresses this tab's session.
    pub fn target(&self) -> PtyWriteTarget {
        PtyWriteTarget {
            tab_id: self.tab_id.clone(),
            session_nonce: self.session_nonce,
        }
    }
}

/// The tab whose input is broadcast to the targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastSource {
    /// The source tab, which is also the guard of every live write.
    pub tab_id: String,
    /// The session generation the source tab held when the broadcast started.
    pub session_nonce: u32,
}

impl BroadcastSource {
    /// A source for `tab_id`'s `session_nonce` session.
    pub fn new(tab_id: impl Into<String>, session_nonce: u32) -> Self {
        Self {
            tab_id: tab_id.into(),
            session_nonce,
        }
    }

    /// The write target that guards a live write.
    pub fn target(&self) -> PtyWriteTarget {
        PtyWriteTarget {
            tab_id: self.tab_id.clone(),
            session_nonce: self.session_nonce,
        }
    }
}

/// What one live write did to the targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveWriteOutcome {
    /// The source itself was not written, so the broadcast stopped.
    pub source_stopped: bool,
    /// The targets the write did not reach and that were dropped.
    pub failed_targets: Vec<String>,
    /// How many targets the batch attempted, the source excluded.
    pub total: usize,
}

/// How many targets one command write reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandWriteOutcome {
    /// The targets that took the command.
    pub written: usize,
    /// The targets the batch attempted.
    pub total: usize,
}

/// The bytes a command mode send writes: the line and its newline.
pub fn command_payload(command: &str) -> String {
    format!("{command}\r")
}

/// Whether a command spans more than one line, and so needs confirmation first.
pub fn is_multiline(command: &str) -> bool {
    command.contains(['\r', '\n'])
}

/// The panel's selection, its live broadcast and the last write of each target.
#[derive(Debug, Default)]
pub struct BroadcastStore {
    mode: BroadcastMode,
    live_state: LiveBroadcastState,
    source: Option<BroadcastSource>,
    primary_input_tab_id: Option<String>,
    selected_tab_ids: Vec<String>,
    unavailable_tab_ids: HashSet<String>,
    latest_results: HashMap<String, PtyWriteResult>,
    preparing: bool,
    generation: u64,
    tabs: Vec<BroadcastTabInfo>,
    active_tab_id: Option<String>,
}

impl BroadcastStore {
    /// An empty store in command mode.
    pub fn new() -> Self {
        Self::default()
    }

    /// How the panel sends.
    pub fn mode(&self) -> BroadcastMode {
        self.mode
    }

    /// Whether a live broadcast runs, paused or not.
    pub fn live_state(&self) -> LiveBroadcastState {
        self.live_state
    }

    /// Whether a live broadcast is installed.
    pub fn is_live_running(&self) -> bool {
        self.live_state.is_running()
    }

    /// The tab whose input is broadcast, while one is.
    pub fn source(&self) -> Option<&BroadcastSource> {
        self.source.as_ref()
    }

    /// The tabs the panel lists, in the order the window reported them.
    pub fn tabs(&self) -> &[BroadcastTabInfo] {
        &self.tabs
    }

    /// Whether a reconnect is still waiting for its targets to come back.
    pub fn is_preparing(&self) -> bool {
        self.preparing
    }

    /// The generation counter, which every live transition bumps.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The ids the user selected, in selection order.
    pub fn selected_tab_ids(&self) -> &[String] {
        &self.selected_tab_ids
    }

    /// The last write reported for one tab, while it is still listed.
    pub fn latest_result(&self, tab_id: &str) -> Option<&PtyWriteResult> {
        self.latest_results.get(tab_id)
    }

    /// Whether a write did not reach one tab.
    pub fn is_unavailable(&self, tab_id: &str) -> bool {
        self.unavailable_tab_ids.contains(tab_id)
    }

    /// One listed tab.
    pub fn tab(&self, tab_id: &str) -> Option<&BroadcastTabInfo> {
        self.tabs.iter().find(|tab| tab.tab_id == tab_id)
    }

    /// The tab the panel treats as the primary input.
    ///
    /// A running broadcast names its source, which cannot change until it stops.
    /// Otherwise this is the tab the user picked, or the active tab, or the
    /// first tab listed, so the panel always shows a choice while it can.
    pub fn effective_primary_input_tab_id(&self) -> Option<&str> {
        if let Some(source) = self.source.as_ref() {
            return Some(source.tab_id.as_str());
        }
        if let Some(tab_id) = self.primary_input_tab_id.as_deref()
            && self.tab(tab_id).is_some()
        {
            return Some(tab_id);
        }
        if let Some(tab_id) = self.active_tab_id.as_deref()
            && self.tab(tab_id).is_some()
        {
            return Some(tab_id);
        }
        self.tabs.first().map(|tab| tab.tab_id.as_str())
    }

    /// Whether the primary input's session can start a live broadcast.
    pub fn can_start_live(&self) -> bool {
        self.effective_primary_input_tab_id()
            .and_then(|tab_id| self.tab(tab_id))
            .is_some_and(|tab| tab.connection_state == BroadcastConnectionState::Connected)
    }

    /// How many targets a live broadcast would forward to.
    pub fn live_target_count(&self) -> usize {
        let primary = self.effective_primary_input_tab_id();
        self.selected_tab_ids
            .iter()
            .filter(|tab_id| primary != Some(tab_id.as_str()))
            .count()
    }

    /// The count the panel's subtitle shows for the current mode.
    pub fn selected_count(&self) -> usize {
        if self.mode == BroadcastMode::Live {
            return self.live_target_count();
        }
        self.selected_tab_ids.len()
    }

    /// The targets one batch write should address.
    ///
    /// A target that stopped accepting writes, or whose session was replaced, is
    /// skipped until a reconnect clears it; so is the live source, which guards
    /// the batch instead of taking it.
    pub fn writable_targets(&self) -> Vec<PtyWriteTarget> {
        let source = self.source.as_ref().map(|source| source.tab_id.as_str());
        self.selected_tab_ids
            .iter()
            .filter(|tab_id| !self.unavailable_tab_ids.contains(*tab_id))
            .filter(|tab_id| source != Some(tab_id.as_str()))
            .filter_map(|tab_id| self.tab(tab_id))
            .filter(|tab| tab.connection_state == BroadcastConnectionState::Connected)
            .map(BroadcastTabInfo::target)
            .collect()
    }

    /// Replaces the tab snapshot and drops every id whose tab closed.
    ///
    /// A running broadcast stops when its source closed, changed session or
    /// disconnected. Returns whether it stopped, so the window can clear the
    /// source tab's input interceptor.
    pub fn sync_tabs(
        &mut self,
        tabs: Vec<BroadcastTabInfo>,
        active_tab_id: Option<String>,
    ) -> bool {
        let reconnected = self.reconnected_tab_ids(&tabs);
        let live_ids: HashSet<String> = tabs.iter().map(|tab| tab.tab_id.clone()).collect();
        self.tabs = tabs;
        self.active_tab_id = active_tab_id;
        self.selected_tab_ids
            .retain(|tab_id| live_ids.contains(tab_id));
        self.unavailable_tab_ids
            .retain(|tab_id| live_ids.contains(tab_id));
        self.latest_results
            .retain(|tab_id, _| live_ids.contains(tab_id));
        if self
            .primary_input_tab_id
            .as_deref()
            .is_some_and(|tab_id| !live_ids.contains(tab_id))
        {
            self.primary_input_tab_id = None;
        }
        for tab_id in reconnected {
            self.unavailable_tab_ids.remove(&tab_id);
            self.latest_results.remove(&tab_id);
        }
        let stopped = self.stop_if_source_unavailable();
        if self.preparing && self.all_selected_connected() {
            self.preparing = false;
        }
        stopped
    }

    /// The tabs that reported a connection since the previous snapshot.
    fn reconnected_tab_ids(&self, tabs: &[BroadcastTabInfo]) -> Vec<String> {
        let connected = BroadcastConnectionState::Connected;
        tabs.iter()
            .filter(|tab| tab.connection_state == connected)
            .filter(|tab| {
                self.tab(&tab.tab_id)
                    .is_none_or(|previous| previous.connection_state != connected)
            })
            .map(|tab| tab.tab_id.clone())
            .collect()
    }

    /// Whether every selected target reports a connection.
    fn all_selected_connected(&self) -> bool {
        self.selected_tab_ids.iter().all(|tab_id| {
            self.tab(tab_id)
                .is_some_and(|tab| tab.connection_state == BroadcastConnectionState::Connected)
        })
    }

    /// Stops the broadcast when its source is gone. Returns whether it stopped.
    fn stop_if_source_unavailable(&mut self) -> bool {
        let Some(source) = self.source.clone() else {
            return false;
        };
        let unavailable = self.tab(&source.tab_id).is_none_or(|tab| {
            tab.session_nonce != source.session_nonce
                || tab.connection_state == BroadcastConnectionState::Disconnected
        });
        if !unavailable {
            return false;
        }
        self.stop_live();
        true
    }

    /// Switches the panel's mode, which a running or preparing broadcast holds.
    pub fn set_mode(&mut self, mode: BroadcastMode) -> bool {
        if self.live_state.is_running() || self.preparing || self.mode == mode {
            return false;
        }
        self.mode = mode;
        true
    }

    /// Adds one target, or removes it when it was already selected.
    ///
    /// The live source is never a target of its own broadcast, so it cannot be
    /// selected while the broadcast runs.
    pub fn toggle_target(&mut self, tab_id: &str) -> bool {
        if self.preparing || self.tab(tab_id).is_none() || self.is_primary_input(tab_id) {
            return false;
        }
        match self.selected_tab_ids.iter().position(|id| id == tab_id) {
            Some(index) => {
                self.selected_tab_ids.remove(index);
            }
            None => self.selected_tab_ids.push(tab_id.to_owned()),
        }
        true
    }

    /// Whether `tab_id` is the primary input a live broadcast forwards from.
    fn is_primary_input(&self, tab_id: &str) -> bool {
        self.mode == BroadcastMode::Live && self.effective_primary_input_tab_id() == Some(tab_id)
    }

    /// Replaces the selection with the visible tabs.
    pub fn select_visible(&mut self) {
        if self.preparing {
            return;
        }
        let primary = self.primary_to_exclude();
        let visible: Vec<String> = self
            .tabs
            .iter()
            .filter(|tab| tab.is_visible)
            .map(|tab| tab.tab_id.clone())
            .collect();
        self.replace_selection(visible, primary);
    }

    /// Replaces the selection with every listed tab.
    pub fn select_all(&mut self) {
        if self.preparing {
            return;
        }
        let primary = self.primary_to_exclude();
        let all: Vec<String> = self.tabs.iter().map(|tab| tab.tab_id.clone()).collect();
        self.replace_selection(all, primary);
    }

    /// The primary input a live broadcast takes its keys from, which is never
    /// a target of itself.
    fn primary_to_exclude(&self) -> Option<String> {
        if self.mode != BroadcastMode::Live {
            return None;
        }
        self.effective_primary_input_tab_id().map(str::to_owned)
    }

    /// Replaces the selection with `candidates`, minus the primary input.
    fn replace_selection(&mut self, candidates: Vec<String>, primary: Option<String>) {
        self.selected_tab_ids = candidates
            .into_iter()
            .filter(|tab_id| primary.as_deref() != Some(tab_id.as_str()))
            .collect();
    }

    /// Drops every selected target, and any broadcast that was running.
    pub fn clear(&mut self) {
        if self.preparing {
            return;
        }
        self.selected_tab_ids.clear();
        if self.live_state.is_running() {
            self.stop_live();
        }
    }

    /// Chooses the primary input, which stops being a target of its own broadcast.
    pub fn set_primary_input(&mut self, tab_id: &str) -> bool {
        if self.live_state.is_running() || self.preparing || self.tab(tab_id).is_none() {
            return false;
        }
        self.primary_input_tab_id = Some(tab_id.to_owned());
        self.selected_tab_ids.retain(|id| id != tab_id);
        true
    }

    /// Starts a live broadcast from `source_tab_id`, which must be connected.
    pub fn start_live(&mut self, source_tab_id: &str) -> Result<BroadcastSource, String> {
        if self.live_state.is_running() {
            return Err("A live broadcast is already running.".to_owned());
        }
        if self.preparing {
            return Err("A reconnect is still waiting for its targets.".to_owned());
        }
        let tab = self
            .tab(source_tab_id)
            .ok_or_else(|| "The primary input tab is no longer open.".to_owned())?;
        if tab.connection_state != BroadcastConnectionState::Connected {
            return Err("The primary input tab is not connected.".to_owned());
        }
        let source = BroadcastSource::new(tab.tab_id.clone(), tab.session_nonce);
        self.selected_tab_ids.retain(|id| id != source_tab_id);
        self.primary_input_tab_id = Some(source_tab_id.to_owned());
        self.generation = self.generation.wrapping_add(1);
        self.live_state = LiveBroadcastState::Active;
        self.mode = BroadcastMode::Live;
        self.source = Some(source.clone());
        Ok(source)
    }

    /// Stops forwarding keys in the source tab, which still holds the broadcast.
    pub fn pause_live(&mut self) -> bool {
        if self.live_state != LiveBroadcastState::Active {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.live_state = LiveBroadcastState::Paused;
        true
    }

    /// Forwards keys in the source tab again.
    pub fn resume_live(&mut self) -> bool {
        if self.live_state != LiveBroadcastState::Paused {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.live_state = LiveBroadcastState::Active;
        true
    }

    /// Drops the broadcast and returns the panel to command mode.
    pub fn stop_live(&mut self) -> bool {
        if !self.live_state.is_running() && self.source.is_none() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.live_state = LiveBroadcastState::Idle;
        self.source = None;
        self.mode = BroadcastMode::Command;
        true
    }

    /// Stops the broadcast when `tab_id` raised a sensitive prompt.
    ///
    /// The prompt's answer must not reach the targets, so the source stops
    /// forwarding before the user types it. Returns whether it stopped.
    pub fn stop_for_sensitive_prompt(&mut self, tab_id: &str) -> bool {
        if self.source.as_ref().map(|source| source.tab_id.as_str()) != Some(tab_id) {
            return false;
        }
        self.stop_live()
    }

    /// Whether a live write from `tab_id` should be broadcast.
    ///
    /// A paused broadcast, or a tab that is not the source, keeps its keys
    /// local.
    pub fn accepts_live_input(&self, tab_id: &str) -> bool {
        self.live_state == LiveBroadcastState::Active
            && self
                .source
                .as_ref()
                .is_some_and(|source| source.tab_id == tab_id)
    }

    /// Whether any live write is in flight for the current generation.
    pub fn is_live_generation(&self, generation: u64) -> bool {
        self.generation == generation && self.live_state.is_running()
    }

    /// Folds one live batch result into the store.
    ///
    /// A source the batch did not write stops the broadcast: the targets must
    /// never run ahead of what the source session received. A target the batch
    /// did not write is dropped and reported unavailable.
    pub fn apply_live_results(
        &mut self,
        source_tab_id: &str,
        results: &[PtyWriteResult],
    ) -> LiveWriteOutcome {
        self.record_results(results);
        let source_written = results
            .iter()
            .find(|result| result.tab_id == source_tab_id)
            .is_some_and(|result| result.status == PtyWriteStatus::Written);
        if !source_written {
            self.stop_live();
            return LiveWriteOutcome {
                source_stopped: true,
                failed_targets: Vec::new(),
                total: results.len().saturating_sub(1),
            };
        }
        let failed_targets: Vec<String> = results
            .iter()
            .filter(|result| result.tab_id != source_tab_id)
            .filter(|result| result.status != PtyWriteStatus::Written)
            .map(|result| result.tab_id.clone())
            .collect();
        for tab_id in &failed_targets {
            self.unavailable_tab_ids.insert(tab_id.clone());
            self.selected_tab_ids.retain(|id| id != tab_id);
        }
        LiveWriteOutcome {
            source_stopped: false,
            total: results.len().saturating_sub(1),
            failed_targets,
        }
    }

    /// Folds one command batch result into the store.
    pub fn apply_command_results(&mut self, results: &[PtyWriteResult]) -> CommandWriteOutcome {
        self.record_results(results);
        CommandWriteOutcome {
            written: results
                .iter()
                .filter(|result| result.status == PtyWriteStatus::Written)
                .count(),
            total: results.len(),
        }
    }

    /// Keeps the latest write of every target the panel still lists.
    fn record_results(&mut self, results: &[PtyWriteResult]) {
        for result in results {
            if self.tab(&result.tab_id).is_some() {
                self.latest_results
                    .insert(result.tab_id.clone(), result.clone());
            }
        }
    }

    /// Marks one or more tabs' sessions as gone, until a reconnect clears them.
    ///
    /// The window reports a session that dropped outside a write this way; a
    /// failed write marks its own target through [`Self::apply_live_results`].
    pub fn mark_unavailable(&mut self, tab_ids: &[String]) {
        for tab_id in tab_ids {
            self.unavailable_tab_ids.insert(tab_id.clone());
        }
    }

    /// Forgets the last write and the unavailability of `tab_ids`, which a
    /// reconnect is about to re-establish.
    pub fn prepare_reconnect(&mut self, tab_ids: &[String]) {
        for tab_id in tab_ids {
            self.unavailable_tab_ids.remove(tab_id);
            self.latest_results.remove(tab_id);
        }
        self.preparing = !tab_ids.is_empty();
    }

    /// Stops any broadcast, so a reconnect cannot run under a live source.
    pub fn stop_for_reconnect(&mut self) {
        self.stop_live();
    }
}

/// The future a batch writer returns.
pub type BroadcastWriteFuture = Pin<Box<dyn Future<Output = Vec<PtyWriteResult>> + Send>>;

/// The signature of the batch writer the panel sends through.
type BroadcastWriteFn = dyn Fn(Vec<PtyWriteTarget>, Option<PtyWriteTarget>, Vec<u8>) -> BroadcastWriteFuture
    + Send
    + Sync;

/// Writes one batch of bytes to the PTY of every target.
///
/// The panel never talks to a session itself: the window hands it this writer,
/// which is [`AppServices::write_pty_batch`] in production and a recording
/// closure in the tests.
#[derive(Clone)]
pub struct BroadcastBatchWriter {
    call: Arc<BroadcastWriteFn>,
}

impl BroadcastBatchWriter {
    /// Wraps `call` as the panel's batch writer.
    pub fn new(
        call: impl Fn(Vec<PtyWriteTarget>, Option<PtyWriteTarget>, Vec<u8>) -> BroadcastWriteFuture
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            call: Arc::new(call),
        }
    }

    /// Writes through the application services, which own every session.
    ///
    /// The batch runs on the core runtime rather than GPUI's executor, because
    /// it blocks on the session locks; the join error is reported as a failure
    /// of every attempted target so no write is silently lost.
    pub fn from_services(services: Arc<AppServices>) -> Self {
        Self::new(move |targets, guard_target, data| {
            let attempted: Vec<String> = guard_target
                .iter()
                .map(|guard| guard.tab_id.clone())
                .chain(targets.iter().map(|target| target.tab_id.clone()))
                .collect();
            let runtime = services.shared.runtime.clone();
            let services = Arc::clone(&services);
            let task = runtime
                .spawn(async move { services.write_pty_batch(targets, guard_target, data).await });
            Box::pin(async move {
                match task.await {
                    Ok(results) => results,
                    Err(error) => attempted
                        .into_iter()
                        .map(|tab_id| PtyWriteResult {
                            tab_id,
                            status: PtyWriteStatus::Failed,
                            error: Some(error.to_string()),
                        })
                        .collect(),
                }
            })
        })
    }

    /// Writes one request and waits for the PTY of every target.
    fn write(&self, request: BroadcastWriteRequest) -> BroadcastWriteFuture {
        (self.call)(request.targets, request.guard_target, request.data)
    }
}

/// One batch write: the targets, the optional guard and the bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BroadcastWriteRequest {
    /// The targets that take the bytes.
    pub targets: Vec<PtyWriteTarget>,
    /// The source session that must take them first, for a live broadcast.
    pub guard_target: Option<PtyWriteTarget>,
    /// The bytes to write.
    pub data: Vec<u8>,
}

impl BroadcastWriteRequest {
    /// A write that no session guards, as a command broadcast is.
    pub fn unguarded(targets: Vec<PtyWriteTarget>, data: Vec<u8>) -> Self {
        Self {
            targets,
            guard_target: None,
            data,
        }
    }

    /// A write the source session guards, as a live broadcast is.
    pub fn guarded(
        targets: Vec<PtyWriteTarget>,
        guard_target: PtyWriteTarget,
        data: Vec<u8>,
    ) -> Self {
        Self {
            targets,
            guard_target: Some(guard_target),
            data,
        }
    }
}

/// Runs broadcast writes one at a time, in submission order.
///
/// Each submission waits for the one before it to finish, so a target can never
/// see write N+1 before write N, and every target sees the same sequence. The
/// chain is a plain [`oneshot`] handoff rather than a spawned worker, so a
/// cancelled submission cannot stall the queue and a test needs no runtime.
pub struct BroadcastWriteQueue {
    writer: BroadcastBatchWriter,
    previous: Mutex<Option<oneshot::Receiver<()>>>,
}

impl BroadcastWriteQueue {
    /// An empty queue that writes through `writer`.
    pub fn new(writer: BroadcastBatchWriter) -> Self {
        Self {
            writer,
            previous: Mutex::new(None),
        }
    }

    /// Queues one batch and resolves with its results.
    ///
    /// The future holds the queue's place in the chain from the moment it is
    /// first polled, so a dropped future releases the writes behind it instead
    /// of blocking them.
    pub async fn submit(&self, request: BroadcastWriteRequest) -> Vec<PtyWriteResult> {
        let (done, next) = oneshot::channel();
        let previous = match self.previous.lock() {
            Ok(mut slot) => slot.replace(next),
            // A panic while the slot was held left no receiver to wait for.
            Err(poisoned) => poisoned.into_inner().replace(next),
        };
        if let Some(previous) = previous {
            let _ = previous.await;
        }
        let results = self.writer.write(request).await;
        let _ = done.send(());
        results
    }
}
