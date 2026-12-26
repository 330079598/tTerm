//! What the log library has read, chosen and asked the backend to change.
//!
//! The view files only paint this state; every read, selection, delete and
//! export starts here so a test can drive it without a window.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;

use super::LogLibrary;
use super::data::{LogEntry, find_tab_log};
use super::text_session::LoadedText;
use crate::frontend_state;
use crate::logs_panel::ReplayPlayer;

/// What the list has read from the log service.
pub(super) enum LoadState {
    Loading,
    Ready,
    Failed(String),
}

/// How a selected session's log is presented in the detail pane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum LogViewMode {
    /// Interactive terminal replay from the raw `.tlog` recording.
    #[default]
    Replay,
    /// Plain-text `.log` transcript.
    Text,
}

/// What the text pane shows for the selected session.
pub(super) enum TextState {
    /// Nothing is selected.
    None,
    /// The selected session has no plain-text log.
    Unavailable,
    Loading,
    Loaded(LoadedText),
    Failed(String),
}

/// What the replay view has for the selected session's recording.
///
/// The bytes are the frames core reads from the session's raw log; the player
/// turns them into output and size changes. Nothing here writes to a PTY.
pub(super) enum ReplayState {
    /// The recording is being read.
    Loading,
    /// The size of the recording read from the session's raw log.
    Ready { byte_len: usize },
    /// Why the recording could not be read.
    Failed(String),
}

/// One read of one log's recording.
///
/// The id and generation travel with the answer, so the library can tell
/// whether the log the user picked still wants it.
pub(super) struct ReplayTicket {
    id: String,
    generation: u64,
}

/// How long a pause between two frames plays in the library's replay.
///
/// A recording left open overnight collapses its idle gaps, as the logs panel
/// does, so a session with a long pause stays watchable.
const REPLAY_IDLE_LIMIT_MS: f64 = 2_000.0;

/// Builds a replay player from the frames of one raw recording.
///
/// Idle gaps are collapsed at [`REPLAY_IDLE_LIMIT_MS`], the restored font
/// size applies when present, and the playhead starts at the recording's end.
fn build_replay_player(bytes: &[u8], font_size: Option<f64>) -> ReplayPlayer {
    let mut player = ReplayPlayer::from_recording(bytes, Some(REPLAY_IDLE_LIMIT_MS));
    if let Some(font_size) = font_size {
        player.set_font_size(font_size);
    }
    let end = player.duration_ms();
    player.seek(end);
    player
}

/// The one recording read the library keeps, tied to the log that asked.
///
/// Every read bumps a generation, so an answer for a log the user has already
/// left is dropped instead of replacing the current log's bytes or error. The
/// player built from the bytes that landed is kept here as well, so the
/// recording and its playback are forgotten together.
#[derive(Default)]
pub(super) struct ReplayLoads {
    /// The log the current state describes; `None` until the first read.
    id: Option<String>,
    state: Option<ReplayState>,
    /// Bumped by every read, so an older answer can be told apart.
    generation: u64,
    /// The player built from the frames of the recording that was accepted.
    player: Option<ReplayPlayer>,
}

impl ReplayLoads {
    /// Starts a read of `id` and returns the ticket its answer must carry.
    pub(super) fn begin(&mut self, id: String) -> ReplayTicket {
        self.generation = self.generation.wrapping_add(1);
        self.id = Some(id.clone());
        self.state = Some(ReplayState::Loading);
        // The frames the last log played are already gone from the view.
        self.player = None;
        ReplayTicket {
            id,
            generation: self.generation,
        }
    }

    /// Applies one answer that already carries a built player.
    ///
    /// `font_size` is the restored replay size, re-applied when present so a
    /// preference changed while the read was in flight still wins. Returns
    /// whether the answer was used.
    pub(super) fn apply_ready(
        &mut self,
        ticket: &ReplayTicket,
        result: Result<(usize, ReplayPlayer), String>,
        font_size: Option<f64>,
    ) -> bool {
        if ticket.generation != self.generation || self.id.as_deref() != Some(ticket.id.as_str()) {
            return false;
        }
        self.state = Some(match result {
            Ok((byte_len, mut player)) => {
                if let Some(font_size) = font_size {
                    player.set_font_size(font_size);
                }
                self.player = Some(player);
                ReplayState::Ready { byte_len }
            }
            Err(error) => ReplayState::Failed(error),
        });
        true
    }

    /// Applies one recording answer, building its player here.
    ///
    /// `font_size` is the restored replay size, applied as soon as the player
    /// exists so the first frame already draws at it. Returns whether the
    /// answer was used.
    #[cfg(test)]
    pub(super) fn apply(
        &mut self,
        ticket: &ReplayTicket,
        result: Result<Vec<u8>, String>,
        font_size: Option<f64>,
    ) -> bool {
        match result {
            Ok(bytes) => {
                let byte_len = bytes.len();
                let player = build_replay_player(&bytes, font_size);
                self.apply_ready(ticket, Ok((byte_len, player)), font_size)
            }
            Err(error) => self.apply_ready(ticket, Err(error), font_size),
        }
    }

    /// The log the current state describes, if a read has started.
    pub(super) fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    /// What the replay view draws for the current log.
    pub(super) fn state(&self) -> Option<&ReplayState> {
        self.state.as_ref()
    }

    /// Mutable access to the player built from the recording that was read last.
    pub(super) fn player_mut(&mut self) -> Option<&mut ReplayPlayer> {
        self.player.as_mut()
    }

    /// The player built from the recording that was read last.
    ///
    /// `None` until a read lands with frames to play, and again as soon as the
    /// library reads another log, closes or forgets its selection.
    #[cfg(test)]
    pub(super) fn player(&self) -> Option<&ReplayPlayer> {
        self.player.as_ref()
    }

    /// Forgets the current read, so a closed or deselected log keeps nothing.
    ///
    /// The generation moves on, so an answer already on its way is dropped
    /// even when it names the log the user had picked.
    pub(super) fn clear(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.id = None;
        self.state = None;
        self.player = None;
    }
}

/// A question the library asks before it changes a log.
#[derive(Clone)]
pub(super) enum LogConfirm {
    /// Delete every file of this session.
    Delete(LogEntry),
}

impl LogLibrary {
    /// Shows the library and reads the list.
    ///
    /// `tab_id` names the session tab the menu was opened on; the first load
    /// selects its newest log and says so when the tab has none.
    pub(super) fn open(&mut self, tab_id: Option<String>, cx: &mut Context<Self>) {
        let was_open = self.open;
        self.open = true;
        self.requested_tab = tab_id;
        self.request_pending = true;
        self.entries.clear();
        self.selected = None;
        self.reset_text();
        self.notice = None;
        self.action_error = None;
        self.confirm = None;
        self.deleting = false;
        if !was_open {
            self.focus_pending = true;
            self.filter.clear();
            self.filter_input = None;
            self._filter_sub = None;
        }
        // A reopened library keeps no recording from the last time it was up.
        self.drop_replay();
        self.load(cx);
    }

    /// Clears the list filter and returns focus to its field.
    pub(super) fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.clear();
        if let Some(input) = &self.filter_input {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// Refreshes the list when live logging status changes while the overlay is open.
    pub(in crate::app::window) fn on_status_changed(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.load(cx);
        }
    }

    /// Which view the detail pane shows for `entry`.
    pub(super) fn shown_view(&self, entry: &LogEntry) -> Option<LogViewMode> {
        if self.view_mode == LogViewMode::Replay && entry.has_raw {
            Some(LogViewMode::Replay)
        } else if entry.has_plain {
            Some(LogViewMode::Text)
        } else if entry.has_raw {
            Some(LogViewMode::Replay)
        } else {
            None
        }
    }

    /// Closes the overlay and gives the keyboard back to the window.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.confirm = None;
        self.reset_text();
        // Dropping the task stops a read the overlay no longer shows.
        self.drop_replay();
        if let Some(focus) = self.return_focus.take() {
            focus.focus(window, cx);
        }
        let close = self.close.clone();
        close(window, cx);
    }

    /// Reads the list again, applying a pending tab request when it lands.
    pub(super) fn load(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.load_state = LoadState::Loading;
        let requested_tab = if self.request_pending {
            self.requested_tab.clone()
        } else {
            None
        };
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.list().await;
            let logged_ids = match requested_tab {
                Some(tab_id) => backend.tab_log_ids(tab_id).await.unwrap_or_default(),
                None => Vec::new(),
            };
            let _ = library.update(cx, |library, cx| {
                library.apply_list(generation, result, &logged_ids, cx)
            });
        })
        .detach();
        cx.notify();
    }

    /// The Refresh button re-reads the list without dropping the selection.
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.notice = None;
        self.action_error = None;
        self.load(cx);
    }

    /// Applies one list answer, dropping it when a newer read is in flight.
    fn apply_list(
        &mut self,
        generation: u64,
        result: Result<Vec<LogEntry>, String>,
        logged_ids: &[String],
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation {
            return;
        }
        match result {
            Ok(entries) => {
                self.entries = entries;
                self.load_state = LoadState::Ready;
                if self.request_pending {
                    self.request_pending = false;
                    if let Some(tab_id) = self.requested_tab.take() {
                        let newest =
                            find_tab_log(&self.entries, &tab_id, logged_ids).map(|e| e.id.clone());
                        match newest {
                            Some(id) => self.select(id, cx),
                            None => {
                                self.selected = None;
                                self.reset_text();
                                self.drop_replay();
                                self.notice =
                                    Some(self.text(cx, keys::log_library::NO_LOGS_FOR_TAB));
                            }
                        }
                    }
                } else if let Some(id) = self.selected.clone()
                    && !self.entries.iter().any(|entry| entry.id == id)
                {
                    self.selected = None;
                    self.reset_text();
                    self.drop_replay();
                }
            }
            Err(error) => {
                self.entries.clear();
                self.selected = None;
                self.reset_text();
                self.drop_replay();
                self.load_state = LoadState::Failed(error);
            }
        }
        cx.notify();
    }

    /// Selects one session and reads its recording and plain-text log when available.
    pub(super) fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(id.as_str()) {
            return;
        }
        let Some((has_plain, has_raw)) = self
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| (entry.has_plain, entry.has_raw))
        else {
            return;
        };
        self.selected = Some(id.clone());
        self.notice = None;
        self.action_error = None;
        if has_raw {
            self.start_replay(id.clone(), cx);
        } else {
            self.drop_replay();
        }
        if has_plain {
            self.load_text(id, cx);
        } else {
            self.set_text_unavailable(cx);
        }
    }

    /// Starts reading the recording of the log the user picked.
    ///
    /// Each read replaces the last one: the ticket it returns lets an answer
    /// for a log the user has already left be dropped instead of taking over.
    fn start_replay(&mut self, id: String, cx: &mut Context<Self>) {
        self.replay_tick_task = None;
        let font_size = self.replay_view.font_size;
        let ticket = self.replay.begin(id.clone());
        let backend = Arc::clone(&self.backend);
        self.replay_task = Some(cx.spawn(async move |library, cx| {
            let result = backend.load_recording(id).await;
            let built = match result {
                Ok(bytes) => {
                    let byte_len = bytes.len();
                    // Parsing stays off the UI thread, and the raw bytes are
                    // dropped there once the player owns the frames.
                    let player = cx
                        .background_executor()
                        .spawn(async move { build_replay_player(&bytes, font_size) })
                        .await;
                    Ok((byte_len, player))
                }
                Err(error) => Err(error),
            };
            let _ = library.update(cx, |library, cx| library.apply_replay(&ticket, built, cx));
        }));
        cx.notify();
    }

    /// Reads the selected session's recording again after a failure.
    pub(super) fn retry_replay(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.selected.clone() {
            self.start_replay(id, cx);
        }
    }

    /// Takes one recording answer, or drops it when another read replaced it.
    fn apply_replay(
        &mut self,
        ticket: &ReplayTicket,
        result: Result<(usize, ReplayPlayer), String>,
        cx: &mut Context<Self>,
    ) {
        if self
            .replay
            .apply_ready(ticket, result, self.replay_view.font_size)
        {
            cx.notify();
        }
    }

    /// Stops waiting for a recording and forgets the one already read.
    fn drop_replay(&mut self) {
        self.replay_task = None;
        self.replay_tick_task = None;
        self.replay.clear();
    }

    /// The selected log's recording read, for the replay view to draw.
    ///
    /// `None` means no read has started for the current selection, so there is
    /// nothing to replay.
    pub(super) fn replay_snapshot(&self) -> Option<(&str, &ReplayState)> {
        Some((self.replay.id()?, self.replay.state()?))
    }

    /// Pauses the replay and stops its playback tick.
    pub(super) fn replay_pause(&mut self) {
        if let Some(player) = self.replay.player.as_mut() {
            player.pause();
        }
        self.replay_tick_task = None;
    }

    /// Pauses the replay and moves its playhead to a fraction of the recording.
    pub(super) fn replay_scrub_fraction(&mut self, fraction: f64, cx: &mut Context<Self>) {
        self.replay_pause();
        self.replay_seek_fraction(fraction);
        cx.notify();
    }

    /// Starts or stops the replay at its playhead.
    ///
    /// A recording that has already played to its end starts over, so the
    /// button that stopped it can play it again.
    pub(super) fn replay_toggle_playing(&mut self) {
        if let Some(player) = self.replay.player.as_mut() {
            player.toggle_playing();
        }
    }

    pub(super) fn replay_sync_timer(&mut self, cx: &mut Context<Self>) {
        if self
            .replay
            .player
            .as_ref()
            .is_some_and(|player| player.is_playing())
        {
            self.start_replay_tick(cx);
        } else {
            self.replay_tick_task = None;
        }
    }

    /// Moves the replay's playhead to a fraction of the recording.
    ///
    /// The fraction is clamped to the recording, so a control that reports a
    /// value outside it cannot seek past either end.
    pub(super) fn replay_seek_fraction(&mut self, fraction: f64) {
        if let Some(player) = self.replay.player.as_mut() {
            player.seek_fraction(fraction);
        }
    }

    /// Changes the replay's playback rate, inside the range it accepts.
    pub(super) fn replay_set_speed(&mut self, speed: f64) {
        if let Some(player) = self.replay.player.as_mut() {
            player.set_speed(speed);
        }
    }

    /// Changes the size the replay draws at, inside the range it accepts.
    ///
    /// The clamped size is remembered for the next replay, and the restored
    /// fit choice stays as Tauri left it.
    pub(super) fn replay_set_font_size(&mut self, font_size: f64) {
        let Some(player) = self.replay.player.as_mut() else {
            return;
        };
        player.set_font_size(font_size);
        self.replay_view.font_size = Some(player.font_size());
        frontend_state::persist_replay_view(self.replay_view);
    }

    /// Seeks to the beginning and starts playing from `0:00`.
    pub(super) fn replay_restart(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.replay.player.as_mut() {
            player.seek(0.0);
            player.play();
        }
        self.replay_sync_timer(cx);
        cx.notify();
    }

    /// Pauses and seeks to the final frame.
    pub(super) fn replay_skip_to_end(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.replay.player.as_mut() {
            player.pause();
            player.seek_fraction(1.0);
        }
        self.replay_sync_timer(cx);
        cx.notify();
    }

    /// Toggles collapsing long pauses between frames while keeping the playhead.
    pub(super) fn replay_toggle_skip_idle(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = self.replay.player.as_mut() {
            let next = if player.skip_idle() {
                None
            } else {
                Some(REPLAY_IDLE_LIMIT_MS)
            };
            player.set_idle_limit(next);
        }
        cx.notify();
    }

    /// The recorded screen at the playhead, as plain text (used by tests).
    #[cfg(test)]
    pub(super) fn replay_text_for_render(&mut self) -> Option<String> {
        let text = self.replay.player.as_mut()?.screen_text();
        (!text.is_empty()).then_some(text)
    }

    /// Whether a playback tick task is still waiting on its next frame.
    #[cfg(test)]
    pub(super) fn has_active_replay_tick(&self) -> bool {
        self.replay_tick_task
            .as_ref()
            .is_some_and(|task| !task.is_ready())
    }

    fn start_replay_tick(&mut self, cx: &mut Context<Self>) {
        if self
            .replay_tick_task
            .as_ref()
            .is_some_and(|task| !task.is_ready())
        {
            return;
        }
        self.replay_tick_task = Some(cx.spawn(async move |library, cx| {
            let mut last = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                let elapsed_ms = (last.elapsed().as_secs_f64() * 1000.0).min(250.0);
                last = std::time::Instant::now();
                let keep_running = library
                    .update(cx, |library, cx| {
                        let Some(player) = library.replay.player.as_mut() else {
                            return false;
                        };
                        if !player.is_playing() {
                            return false;
                        }
                        let advanced = player.advance(elapsed_ms);
                        let still_playing = player.is_playing();
                        if advanced || !still_playing {
                            cx.notify();
                        }
                        still_playing
                    })
                    .unwrap_or(false);
                if !keep_running {
                    break;
                }
            }
        }));
    }

    /// Asks before deleting one session.
    pub(super) fn request_delete(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.entry(id).cloned() else {
            return;
        };
        // The backend refuses a log that is still being written; the button is
        // already disabled for one, and this keeps a stale row from trying.
        if entry.recording {
            self.action_error = Some(self.text(cx, keys::log_library::DELETE_RECORDING));
            cx.notify();
            return;
        }
        self.confirm = Some(LogConfirm::Delete(entry));
        cx.notify();
    }

    /// Deletes the session the confirmation names.
    pub(super) fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        let Some(LogConfirm::Delete(entry)) = self.confirm.clone() else {
            return;
        };
        if self.deleting {
            return;
        }
        self.deleting = true;
        let id = entry.id;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.delete(id.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_delete(&id, result, cx));
        })
        .detach();
        cx.notify();
    }

    /// Drops the confirmation without deleting anything.
    pub(super) fn cancel_delete(&mut self, cx: &mut Context<Self>) {
        if self.deleting {
            return;
        }
        self.confirm = None;
        cx.notify();
    }

    /// Applies one delete answer: the row leaves, or the reason stays visible.
    fn finish_delete(&mut self, id: &str, result: Result<(), String>, cx: &mut Context<Self>) {
        self.deleting = false;
        self.confirm = None;
        match result {
            Ok(()) => {
                self.entries.retain(|entry| entry.id != id);
                if self.selected.as_deref() == Some(id) {
                    self.selected = None;
                    self.reset_text();
                    self.drop_replay();
                }
                self.action_error = None;
            }
            Err(error) => {
                self.action_error = Some(format!(
                    "{}: {error}",
                    self.text(cx, keys::log_library::DELETE_FAILED)
                ));
                // The row may have started recording since the list was read,
                // so read it again and let its disabled button speak.
                self.load(cx);
            }
        }
        cx.notify();
    }

    /// Asks for a destination, then writes the selected session's asciicast.
    pub(super) fn export(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(has_raw) = self.entry(&id).map(|entry| entry.has_raw) else {
            return;
        };
        if !has_raw {
            return;
        }
        let directory = save_directory();
        let suggested = self
            .entry(&id)
            .map(|entry| format!("{}.cast", entry.base_name()))
            .unwrap_or_else(|| "session.cast".to_string());
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let result = backend.export_asciicast(id, path.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
    }

    /// Writes one session's asciicast to `path`, as the save dialog does.
    #[cfg(test)]
    pub(super) fn export_to(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.export_asciicast(id, path.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
        cx.notify();
    }

    /// Shows where the exported file went, or why it did not.
    fn finish_export(&mut self, result: Result<(), String>, path: String, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.action_error = None;
                self.notice = Some(format!(
                    "{}: {path}",
                    self.text(cx, keys::log_library::EXPORTED)
                ));
            }
            Err(error) => {
                self.notice = None;
                self.action_error = Some(format!(
                    "{}: {error}",
                    self.text(cx, keys::log_library::EXPORT_FAILED)
                ));
            }
        }
        cx.notify();
    }

    /// Shows one session's file in the system file manager.
    pub(super) fn reveal(&mut self, id: String, cx: &mut Context<Self>) {
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.reveal(id).await;
            let _ = library.update(cx, |library, cx| {
                match result {
                    Ok(()) => library.action_error = None,
                    Err(error) => {
                        library.action_error = Some(format!(
                            "{}: {error}",
                            library.text(cx, keys::log_library::REVEAL_FAILED)
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// One row by id.
    pub(super) fn entry(&self, id: &str) -> Option<&LogEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The row the detail pane shows.
    pub(super) fn selected_entry(&self) -> Option<&LogEntry> {
        self.selected.as_deref().and_then(|id| self.entry(id))
    }
}

/// The folder the save dialog starts in: the home folder, or the working one.
fn save_directory() -> PathBuf {
    tterm_core::profiles::parser::paths::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}
