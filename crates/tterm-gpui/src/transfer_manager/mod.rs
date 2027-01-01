//! The transfer manager: a title-bar button, a floating panel and the
//! window-scoped state behind both.
//!
//! The store is a pure state machine over the SFTP service's transfer events;
//! the view reads it and forwards the user's actions to the window through
//! [`TransferManagerHooks`]. The panel is mounted as an overlay at the window
//! root, so it is never clipped by the title bar that owns the trigger.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Entity, EventEmitter, Pixels, Render, ScrollHandle, Window, div,
};
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::upload::UploadBatchCompleteEvent;
use tterm_core::events::zmodem::TransferEvent;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::sftp::view::transfer::{
    TransferDirection, TransferDirectionPreference, TransferStatus,
};
use tterm_core::transfer_jobs::TransferJob;
use tterm_ui::tokens::theme::Theme;

use self::store::cancel::CancelTarget;
use self::store::{
    CheckpointDiscardTarget, DownloadBatchRegistration, TransferJobChange, TransferRetry,
    TransferStore, now_unix_ms,
};
use crate::locale::Locale;

pub mod item;
pub mod panel;
pub mod store;
pub mod trigger;

#[cfg(test)]
mod tests;

/// Cancels one transfer, given its id and the service that owns it.
pub type CancelHook = Rc<dyn Fn(String, CancelTarget, &mut App)>;
/// Re-runs a failed, paused, or cancelled transfer from its recorded inputs.
pub type RetryHook = Rc<dyn Fn(String, TransferRetry, &mut App)>;
/// Promotes a queued transfer to high priority in the backend scheduler.
pub type PrioritizeHook = Rc<dyn Fn(String, &mut App)>;
/// Updates the backend scheduler's direction preference.
pub type PreferenceHook = Rc<dyn Fn(TransferDirectionPreference, &mut App)>;
/// Deletes `.tterm.part` and `.tterm.part.json` for an explicitly cancelled transfer.
pub type DiscardCheckpointHook = Rc<dyn Fn(CheckpointDiscardTarget, &mut App)>;
/// Restores the terminal's focus after the panel closes.
pub type CloseHook = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the window does when the panel's buttons are pressed.
///
/// The view never talks to the SFTP service: the window owns the tab bindings
/// and the service calls, and hands them to the panel as these callbacks.
#[derive(Clone)]
pub struct TransferManagerHooks {
    /// Cancels one transfer.
    pub on_cancel: CancelHook,
    /// Re-runs a failed, paused, or cancelled transfer.
    pub on_retry: RetryHook,
    /// Promotes one queued transfer to high priority.
    pub on_prioritize: Option<PrioritizeHook>,
    /// Updates the queue's upload/download direction preference.
    pub on_direction_preference: Option<PreferenceHook>,
    /// Cleans up partial checkpoint files after an explicit cancellation.
    pub on_discard_checkpoint: Option<DiscardCheckpointHook>,
    /// Runs after the panel closes. The hook must not update the panel again.
    pub on_close: Option<CloseHook>,
}

/// Emitted after rows leave the transfer list, naming the tabs that still
/// have a row.
///
/// The window drops the connection options it cached for every tab missing
/// from the set, so a closed tab's options do not outlive its last transfer.
#[derive(Clone, Debug)]
pub(crate) struct TransferRowsRemoved(pub(crate) HashSet<String>);

/// Emitted after a transfer mutation queues database changes.
///
/// The window persists each batch in order off the UI thread; a restored
/// job does not emit one because its row is already stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TransferJobChanges(pub(crate) Vec<TransferJobChange>);

/// The title-bar transfer button and its floating panel.
pub struct TransferManagerView {
    /// The transfer rows, shared with every tab in the window.
    pub(super) store: TransferStore,
    /// The language every label is read in.
    pub(super) locale: Entity<Locale>,
    /// The palette the trigger and the panel draw with.
    pub(super) theme: Theme,
    /// Whether the floating panel is on screen.
    open: bool,
    /// Current queue scheduling preference for uploads vs. downloads.
    pub(super) direction_preference: TransferDirectionPreference,
    /// Display host labels per `tab_id` (e.g. `user@host`) shown on cards.
    pub(super) tab_hosts: HashMap<String, String>,
    /// What the buttons ask the window to do.
    pub(super) hooks: TransferManagerHooks,
    /// Keeps the panel's scroll position across renders.
    pub(super) scroll_handle: ScrollHandle,
    /// The trigger's last laid-out bounds in window coordinates.
    pub(super) trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl TransferManagerView {
    /// Builds the view with an empty transfer list.
    pub fn new(
        locale: Entity<Locale>,
        theme: Theme,
        hooks: TransferManagerHooks,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store: TransferStore::new(),
            locale,
            theme,
            open: false,
            direction_preference: TransferDirectionPreference::Balanced,
            tab_hosts: HashMap::new(),
            hooks,
            scroll_handle: ScrollHandle::new(),
            trigger_bounds: Rc::new(Cell::new(None)),
        }
    }

    /// Restores unfinished saved jobs as paused rows without starting work.
    ///
    /// The cached host label travels with the row so its card still names
    /// the host after the tab that started it is gone.
    pub fn restore_jobs(&mut self, jobs: &[TransferJob], cx: &mut Context<Self>) -> usize {
        self.restore_jobs_at(jobs, now_unix_ms(), cx)
    }

    /// Restores unfinished jobs at an explicit timestamp.
    pub(crate) fn restore_jobs_at(
        &mut self,
        jobs: &[TransferJob],
        now_ms: u64,
        cx: &mut Context<Self>,
    ) -> usize {
        let restored = self.store.restore_jobs(jobs, now_ms);
        if restored == 0 {
            return 0;
        }
        for job in jobs {
            let Some(task) = self.store.task(&job.job_id) else {
                continue;
            };
            if job.host_label.trim().is_empty() {
                continue;
            }
            if !job.connection_ref.trim().is_empty() {
                self.tab_hosts
                    .insert(job.connection_ref.clone(), job.host_label.clone());
            }
            self.tab_hosts
                .insert(task.tab_id.clone(), job.host_label.clone());
        }
        cx.notify();
        restored
    }

    /// Repaints with a new palette without touching any transfer state.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Initializes or syncs the displayed direction preference from config.
    pub fn set_direction_preference(
        &mut self,
        preference: TransferDirectionPreference,
        cx: &mut Context<Self>,
    ) {
        if self.direction_preference == preference {
            return;
        }
        self.direction_preference = preference;
        cx.notify();
    }

    /// Whether the floating panel is on screen.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens or closes the panel.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
            return;
        }
        self.open = true;
        cx.notify();
    }

    /// Closes the panel and reports whether it was open.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
        true
    }

    /// Folds one SFTP event into the transfer list.
    ///
    /// Returns whether the event was a transfer event. Events for other
    /// features, such as external edits, are left to their own handlers.
    pub fn handle_sftp_event(&mut self, event: &SftpEvent, cx: &mut Context<Self>) -> bool {
        if !self.store.apply_sftp_event(event) {
            return false;
        }
        if let SftpEvent::UploadBatchComplete { payload, .. } = event {
            self.localize_upload_batch_failure(payload, cx);
        }
        self.after_store_change(cx);
        true
    }

    /// Replaces an upload batch's raw failure with the localized summary the
    /// WebView shows: how many files failed, or how many landed and how many
    /// did not. The store stays free of translations; it only receives the
    /// finished text.
    fn localize_upload_batch_failure(
        &mut self,
        payload: &UploadBatchCompleteEvent,
        cx: &mut Context<Self>,
    ) {
        if payload.cancelled || payload.error.is_some() {
            return;
        }
        let failed = if payload.failed > 0 {
            payload.failed
        } else {
            self.store
                .children_of(&payload.batch_id)
                .into_iter()
                .filter(|child| child.status == TransferStatus::Failed)
                .count()
        };
        if failed == 0 {
            return;
        }
        let message = if payload.succeeded == 0 {
            self.text_count(cx, keys::sftp::UPLOAD_ALL_FAILED, failed)
        } else {
            let arguments = [
                ("succeeded", ArgumentValue::Number(payload.succeeded as f64)),
                ("failed", ArgumentValue::Number(failed as f64)),
            ];
            self.text_with(
                cx,
                TranslationRequest::new(keys::sftp::UPLOAD_PARTIAL_FAILED).arguments(&arguments),
            )
        };
        self.store
            .set_upload_batch_error(&payload.batch_id, message);
    }

    /// Folds one ZMODEM transfer event into the transfer list.
    ///
    /// Auto-detected ZMODEM transfers start and finish on the backend, so
    /// these events are the only registration they get; the tab is the
    /// session the protocol ran on, and its cancel goes back to the ZMODEM
    /// service rather than the SFTP controller.
    pub fn handle_zmodem_event(
        &mut self,
        tab_id: &str,
        event: &TransferEvent,
        cx: &mut Context<Self>,
    ) {
        self.store.apply_zmodem_event(tab_id, event);
        self.after_store_change(cx);
    }

    /// Registers a single-file download the caller is about to start.
    pub fn register_download_file(
        &mut self,
        id: &str,
        tab_id: &str,
        file_name: &str,
        remote_path: &str,
        local_path: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.store.register_download_file(
            id,
            tab_id,
            file_name,
            remote_path,
            local_path,
            now_unix_ms(),
        );
        self.after_store_change(cx);
        true
    }

    /// Registers a download batch the caller is about to start.
    pub fn register_download_batch(
        &mut self,
        registration: DownloadBatchRegistration,
        cx: &mut Context<Self>,
    ) -> bool {
        self.store
            .register_download_batch(registration, now_unix_ms());
        self.after_store_change(cx);
        true
    }

    /// Records the outcome of a download the caller started manually.
    pub fn finish_download(
        &mut self,
        id: &str,
        outcome: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        self.store.finish_download(id, outcome, now_unix_ms());
        self.after_store_change(cx);
    }

    /// Registers a server command that reports no start event of its own.
    pub fn register_remote_operation(
        &mut self,
        id: &str,
        tab_id: &str,
        direction: TransferDirection,
        file_name: &str,
        remote_path: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.store.register_remote_operation(
            id,
            tab_id,
            direction,
            file_name,
            remote_path,
            now_unix_ms(),
        );
        self.after_store_change(cx);
        true
    }

    /// Records the outcome of a server command.
    pub fn finish_remote_operation(
        &mut self,
        id: &str,
        outcome: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        self.store
            .finish_remote_operation(id, outcome, now_unix_ms());
        self.after_store_change(cx);
    }

    /// Whether any transfer, including a batch child, is still active.
    pub fn has_active_transfers(&self) -> bool {
        self.store.has_active()
    }

    /// Counts transfers across all tabs for the restart confirmation.
    pub fn active_transfer_count(&self) -> usize {
        self.store.active_count()
    }

    /// How many active transfers the tabs `tab_ids` own.
    ///
    /// Closing a tab asks with this count, so the user learns the progress
    /// they are about to hide before it disappears.
    pub fn active_transfer_count_for_tabs(&self, tab_ids: &[String]) -> usize {
        self.store.active_count_for_tabs(tab_ids)
    }

    /// The remote path recorded for one transfer id, when known.
    pub fn remote_path_of(&self, id: &str) -> Option<String> {
        self.store.task(id).map(|task| task.remote_path.clone())
    }

    /// Records a short host label (such as `user@host`) for `tab_id` so cards
    /// still show which server a transfer belongs to after its tab closes.
    pub fn set_tab_host(&mut self, tab_id: &str, host: String) {
        self.tab_hosts.insert(tab_id.to_owned(), host);
    }

    /// One transfer's row, for the window's end-to-end transfer tests.
    #[cfg(test)]
    pub(crate) fn task(&self, id: &str) -> Option<store::TransferTask> {
        self.store.task(id).cloned()
    }

    /// The title-bar summary the trigger draws, for the window's tests.
    #[cfg(test)]
    pub(crate) fn summary(&self) -> tterm_core::sftp::view::transfer::TransferSummary {
        self.store.summary()
    }

    /// Cancels one row and forwards the request to the window.
    pub(super) fn cancel_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let was_unfinished = self
            .store
            .task(id)
            .is_some_and(|task| task.status.is_unfinished());
        if let Some((id, target)) = self.store.mark_cancelled(id, now_unix_ms()) {
            (self.hooks.on_cancel)(id, target, cx);
            self.after_store_change(cx);
        } else if was_unfinished {
            self.after_store_change(cx);
        }
    }

    /// Pauses one active SFTP transfer while keeping its checkpoint.
    pub(super) fn pause_task(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some((id, target)) = self.store.mark_paused(id, now_unix_ms()) {
            (self.hooks.on_cancel)(id, target, cx);
            self.after_store_change(cx);
        }
    }

    /// Resumes one paused SFTP transfer from its saved checkpoint.
    pub(super) fn resume_task(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.store.is_stopping(id) {
            self.store.queue_resume(id);
            cx.notify();
            return;
        }
        if let Some(target) = self.store.resume_target(id) {
            self.store.prepare_resume(id, now_unix_ms());
            (self.hooks.on_retry)(id.to_owned(), target, cx);
            self.after_store_change(cx);
        }
    }

    /// Pauses every active SFTP transfer in the panel.
    pub(super) fn pause_all_transfers(&mut self, cx: &mut Context<Self>) {
        let stopped = self.store.mark_all_paused(now_unix_ms());
        if stopped.is_empty() {
            return;
        }
        for (id, target) in stopped {
            (self.hooks.on_cancel)(id, target, cx);
        }
        self.after_store_change(cx);
    }

    /// Resumes every paused SFTP transfer in the panel.
    pub(super) fn resume_all_transfers(&mut self, cx: &mut Context<Self>) {
        let targets = self.store.request_all_paused_resumes();
        if targets.is_empty() {
            cx.notify();
            return;
        }
        let now = now_unix_ms();
        for (id, target) in targets {
            self.store.prepare_resume(&id, now);
            (self.hooks.on_retry)(id, target, cx);
        }
        self.after_store_change(cx);
    }

    /// Promotes one specific transfer to high priority, pausing competing
    /// SFTP transfers so it runs first and resuming it if it was paused.
    pub(super) fn prioritize_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let now = now_unix_ms();
        let has_capacity = self.store.task(id).is_some_and(|task| {
            tterm_core::sftp::internal::api::transfer_has_free_slot(&task.tab_id)
        });
        let Some(plan) = self.store.prioritize_transfer(id, now, has_capacity) else {
            return;
        };
        if let Some(hook) = self.hooks.on_prioritize.clone() {
            hook(id.to_owned(), cx);
        }
        for (other_id, target) in plan.preempted {
            (self.hooks.on_cancel)(other_id, target, cx);
        }
        if let Some(retry) = plan.resume {
            (self.hooks.on_retry)(id.to_owned(), retry, cx);
        }
        self.after_store_change(cx);
    }

    /// Cycles the queue direction preference between balanced, upload-first,
    /// and download-first.
    pub(super) fn cycle_direction_preference(&mut self, cx: &mut Context<Self>) {
        self.direction_preference = self.direction_preference.next();
        if let Some(hook) = self.hooks.on_direction_preference.clone() {
            hook(self.direction_preference, cx);
        }
        cx.notify();
    }

    /// Resets one row and asks the window to run it again.
    pub(super) fn retry_task(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.store.is_stopping(id) {
            self.store.queue_resume(id);
            cx.notify();
            return;
        }
        if let Some(target) = self.store.retry_target(id) {
            self.store.prepare_retry(id, now_unix_ms());
            (self.hooks.on_retry)(id.to_owned(), target, cx);
            self.after_store_change(cx);
        }
    }

    /// Drops one row, and its children when it is a batch.
    pub(super) fn remove_task(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.remove(id) {
            self.finish_mutation(window, cx);
        }
    }

    /// Drops every finished row while keeping the active ones.
    pub(super) fn clear_completed_transfers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.store.clear_completed() {
            self.finish_mutation(window, cx);
        }
    }

    /// Repaints after a row is removed, closing the panel through its close
    /// hook when the last row went with it.
    fn finish_mutation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let remaining = self.store.visible_top_level();
        let tab_ids: HashSet<String> = remaining.iter().map(|task| task.tab_id.clone()).collect();
        let empty = remaining.is_empty();
        // The window only needs connection options for tabs that still have a
        // row, so the set travels with the removal.
        self.tab_hosts.retain(|tab_id, _| tab_ids.contains(tab_id));
        cx.emit(TransferRowsRemoved(tab_ids));
        if empty {
            self.emit_job_changes(cx);
            if self.open {
                self.close(window, cx);
            } else {
                cx.notify();
            }
            return;
        }
        self.after_store_change(cx);
    }

    /// Marks a row whose retry could not start as failed again with `error`,
    /// so the user can retry once the connection exists.
    pub(super) fn fail_transfer_start(&mut self, id: &str, error: String, cx: &mut Context<Self>) {
        self.store.mark_retry_failed(id, error, now_unix_ms());
        self.after_store_change(cx);
    }

    /// Opens or closes one batch's files.
    pub(super) fn toggle_expanded(&mut self, batch_id: &str, cx: &mut Context<Self>) {
        self.store.toggle_batch_expanded(batch_id);
        cx.notify();
    }

    /// Repaints after a store change, automatically resuming preempted
    /// transfers once prioritized work finishes, discarding cancelled
    /// checkpoints, and hiding an empty panel.
    fn after_store_change(&mut self, cx: &mut Context<Self>) {
        let discards = self.store.take_pending_discards();
        if !discards.is_empty()
            && let Some(hook) = self.hooks.on_discard_checkpoint.clone()
        {
            for target in discards {
                hook(target, cx);
            }
        }
        let now = now_unix_ms();
        let auto_resume = self.store.take_auto_resume_targets();
        for (id, target) in auto_resume {
            self.store.prepare_resume(&id, now);
            (self.hooks.on_retry)(id, target, cx);
        }
        for (id, target) in self.store.take_ready_resume_targets(now) {
            (self.hooks.on_retry)(id, target, cx);
        }
        self.emit_job_changes(cx);
        if self.store.visible_top_level().is_empty() {
            self.open = false;
        }
        cx.notify();
    }

    /// Drains queued persistence changes, filling each row's cached host label.
    fn emit_job_changes(&mut self, cx: &mut Context<Self>) {
        let mut changes = self.store.take_persistence_changes();
        if changes.is_empty() {
            return;
        }
        for change in &mut changes {
            if let TransferJobChange::Upsert(job) | TransferJobChange::Update(job) = change
                && job.host_label.trim().is_empty()
                && let Some(host) = self.tab_hosts.get(&job.connection_ref)
            {
                job.host_label = host.clone();
            }
        }
        cx.emit(TransferJobChanges(changes));
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a transfer manager label: {error}");
            key.as_str().to_owned()
        })
    }

    /// Translates one plural label with its count.
    pub(super) fn text_count(&self, cx: &App, key: TranslationKey, count: usize) -> String {
        let request = TranslationRequest::new(key).count(count as f64);
        self.text_with(cx, request)
    }

    /// Translates one request with interpolation arguments.
    pub(super) fn text_with(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        let key = request.key;
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a transfer manager label: {error}");
                key.as_str().to_owned()
            })
    }
}

impl EventEmitter<TransferRowsRemoved> for TransferManagerView {}

impl EventEmitter<TransferJobChanges> for TransferManagerView {}

impl Render for TransferManagerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = self.trigger_element(cx);
        let overlay = self.overlay_element(window, cx);
        div()
            .size_full()
            .relative()
            .children(trigger)
            .children(overlay)
    }
}

/// A trigger tooltip's percent, rounded down as the WebView's trigger does.
pub(super) fn progress_percent(progress: Option<f64>) -> Option<f64> {
    progress.map(|fraction| (fraction * 100.0).floor())
}

/// The interpolation argument used for a trigger's percentage.
pub(super) fn percent_argument(percent: f64) -> (&'static str, ArgumentValue<'static>) {
    ("percent", ArgumentValue::Number(percent))
}
