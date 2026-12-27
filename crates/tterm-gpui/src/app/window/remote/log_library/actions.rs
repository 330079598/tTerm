//! The log library's actions: exports, deletes, copying, revealing and search.
//!
//! The view files call these methods; each one either changes local state or
//! hands the work to the backend and applies the answer when it lands.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::Context;
use tterm_core::i18n::keys;
use tterm_core::session_log::library::DeleteReport;
use tterm_core::session_log::library::export::{AsciicastExportOptions, AsciicastTheme};
use tterm_terminal::palette::TerminalPalette;

use super::LogLibrary;
use super::data::LogEntry;
use super::model::{LogConfirm, REPLAY_IDLE_LIMIT_MS};
use crate::frontend_state;

impl LogLibrary {
    /// Turns cross-session content search on or off and reruns the query.
    pub(super) fn toggle_content_search(&mut self, cx: &mut Context<Self>) {
        self.content_search = !self.content_search;
        if self.content_search {
            self.on_filter_changed(cx);
        } else {
            self.cancel_content_search();
            cx.notify();
        }
    }

    /// Reruns or clears the content search after the filter value changed.
    pub(super) fn on_filter_changed(&mut self, cx: &mut Context<Self>) {
        if self.content_search && !self.filter.trim().is_empty() {
            self.start_content_search(cx);
        } else {
            self.cancel_content_search();
            cx.notify();
        }
    }

    /// Drops any content search in flight and forgets its matches.
    pub(super) fn cancel_content_search(&mut self) {
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_task = None;
        self.content_matches = None;
        self.content_searching = false;
    }

    /// Starts a backend search for the current filter and guards its answer.
    fn start_content_search(&mut self, cx: &mut Context<Self>) {
        self.search_generation = self.search_generation.wrapping_add(1);
        let generation = self.search_generation;
        // Replacing the task cancels the previous search on the UI thread.
        self.search_task = None;
        let query = self.filter.trim().to_string();
        if query.is_empty() {
            self.content_matches = None;
            self.content_searching = false;
            cx.notify();
            return;
        }
        self.content_matches = None;
        self.content_searching = true;
        let backend = Arc::clone(&self.backend);
        self.search_task = Some(cx.spawn(async move |library, cx| {
            let result = backend.search_content(query).await;
            let _ = library.update(cx, |library, cx| {
                if library.search_generation != generation {
                    return;
                }
                library.content_searching = false;
                match result {
                    Ok(ids) => {
                        library.content_matches = Some(ids.into_iter().collect());
                        library.action_error = None;
                    }
                    Err(error) => {
                        library.content_matches = None;
                        library.action_error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Sets the filter text and reruns the content search immediately, for tests.
    #[cfg(test)]
    pub(super) fn search_content_now(&mut self, query: &str, cx: &mut Context<Self>) {
        self.filter = query.to_string();
        self.on_filter_changed(cx);
    }

    /// The entries the list shows under the current filter or content matches.
    pub(super) fn visible_entries(&self) -> Vec<&LogEntry> {
        if self.content_search && !self.filter.trim().is_empty() {
            let matches = self.content_matches.as_ref();
            self.entries
                .iter()
                .filter(|entry| matches.is_some_and(|ids| ids.contains(&entry.id)))
                .collect()
        } else {
            self.entries
                .iter()
                .filter(|entry| entry.matches_filter(&self.filter))
                .collect()
        }
    }

    /// Drops checked ids whose rows are gone or still being logged.
    pub(super) fn prune_checked(&mut self) {
        let entries = &self.entries;
        self.checked.retain(|id| {
            entries
                .iter()
                .any(|entry| entry.id == *id && !entry.recording)
        });
    }

    /// Adds or removes one non-recording session from the batch selection.
    pub(super) fn toggle_checked(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(entry) = self.entry(id) else {
            return;
        };
        if entry.recording {
            return;
        }
        if !self.checked.remove(id) {
            self.checked.insert(id.to_string());
        }
        cx.notify();
    }

    /// Selects every selectable row in the current view, or clears them all.
    pub(super) fn select_all_visible(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .visible_entries()
            .into_iter()
            .filter(|entry| !entry.recording)
            .map(|entry| entry.id.clone())
            .collect();
        let all_checked = !ids.is_empty() && ids.iter().all(|id| self.checked.contains(id));
        if all_checked {
            for id in ids {
                self.checked.remove(&id);
            }
        } else {
            self.checked.extend(ids);
        }
        cx.notify();
    }

    /// Asks before deleting every checked non-recording session.
    pub(super) fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let entries: Vec<LogEntry> = self
            .entries
            .iter()
            .filter(|entry| self.checked.contains(&entry.id) && !entry.recording)
            .cloned()
            .collect();
        if entries.is_empty() {
            return;
        }
        self.confirm = Some(LogConfirm::DeleteMany(entries));
        cx.notify();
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

    /// Deletes the one session or the batch the confirmation names.
    pub(super) fn confirm_delete(&mut self, cx: &mut Context<Self>) {
        if self.deleting {
            return;
        }
        match self.confirm.clone() {
            Some(LogConfirm::Delete(entry)) => self.confirm_delete_one(entry.id, cx),
            Some(LogConfirm::DeleteMany(entries)) => {
                let ids = entries.into_iter().map(|entry| entry.id).collect();
                self.confirm_delete_many(ids, cx);
            }
            None => return,
        }
        cx.notify();
    }

    /// Runs one single-session delete through the backend.
    fn confirm_delete_one(&mut self, id: String, cx: &mut Context<Self>) {
        self.deleting = true;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.delete(id.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_delete(&id, result, cx));
        })
        .detach();
    }

    /// Runs one batch delete through the backend.
    fn confirm_delete_many(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        self.deleting = true;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.delete_many(ids).await;
            let _ = library.update(cx, |library, cx| library.finish_delete_many(result, cx));
        })
        .detach();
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
                self.checked.remove(id);
                if self.selected.as_deref() == Some(id) {
                    self.selected = None;
                    self.reset_text();
                    self.drop_replay();
                }
                self.prune_checked();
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

    /// Applies a batch delete report, removing the deleted rows and reporting failures.
    fn finish_delete_many(&mut self, result: Result<DeleteReport, String>, cx: &mut Context<Self>) {
        self.deleting = false;
        self.confirm = None;
        let Ok(report) = result else {
            self.action_error = Some(self.text(cx, keys::log_library::DELETE_FAILED));
            self.load(cx);
            cx.notify();
            return;
        };
        let deleted: std::collections::HashSet<String> = report.deleted.iter().cloned().collect();
        if !deleted.is_empty() {
            self.entries.retain(|entry| !deleted.contains(&entry.id));
            self.checked.retain(|id| !deleted.contains(id));
            if self
                .selected
                .as_ref()
                .is_some_and(|selected| deleted.contains(selected))
            {
                self.selected = None;
                self.reset_text();
                self.drop_replay();
            }
            self.notice = Some(self.text_count(
                cx,
                keys::log_library::DELETED_MANY,
                report.deleted.len(),
                &[],
            ));
            self.action_error = None;
        }
        if !report.failed.is_empty() {
            self.action_error = Some(self.text_count(
                cx,
                keys::log_library::DELETE_MANY_PARTIAL,
                report.failed.len(),
                &[],
            ));
            self.load(cx);
        }
        self.prune_checked();
        cx.notify();
    }

    /// Flips whether asciicast export redacts credentials.
    pub(super) fn toggle_redact_export(&mut self, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        self.redact_export = !self.redact_export;
        cx.notify();
    }

    /// Asks for a destination, then writes the selected session's asciicast.
    pub(super) fn export(&mut self, id: String, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let suggested = {
            let Some(entry) = self.entry(&id) else {
                return;
            };
            if !entry.has_raw {
                return;
            }
            format!("{}.cast", entry.base_name())
        };
        let options = self.export_options();
        let directory = save_directory();
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let started = library
                .update(cx, |library, cx| {
                    if library.exporting {
                        return false;
                    }
                    library.exporting = true;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                return;
            }
            let result = backend.export_asciicast(id, path.clone(), options).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
    }

    /// Writes one session's asciicast to `path`, as the save dialog does.
    #[cfg(test)]
    pub(super) fn export_to(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let options = self.export_options();
        self.exporting = true;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.export_asciicast(id, path.clone(), options).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
        cx.notify();
    }

    /// Asks for a destination, then writes the selected session's plain text.
    pub(super) fn export_text(&mut self, id: String, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        let suggested = {
            let Some(entry) = self.entry(&id) else {
                return;
            };
            if !entry.has_plain {
                return;
            }
            format!("{}.log", entry.base_name())
        };
        let directory = save_directory();
        let receiver = cx.prompt_for_new_path(&directory, Some(&suggested));
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let Ok(Ok(Some(path))) = receiver.await else {
                return;
            };
            let path = path.to_string_lossy().into_owned();
            let started = library
                .update(cx, |library, cx| {
                    if library.exporting {
                        return false;
                    }
                    library.exporting = true;
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !started {
                return;
            }
            let result = backend.export_text(id, path.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
    }

    /// Writes one session's plain-text log to `path`, as the save dialog does.
    #[cfg(test)]
    pub(super) fn export_text_to(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        if self.exporting {
            return;
        }
        self.exporting = true;
        let backend = Arc::clone(&self.backend);
        cx.spawn(async move |library, cx| {
            let result = backend.export_text(id, path.clone()).await;
            let _ = library.update(cx, |library, cx| library.finish_export(result, path, cx));
        })
        .detach();
        cx.notify();
    }

    /// Shows where the exported file went, or why it did not.
    fn finish_export(&mut self, result: Result<(), String>, path: String, cx: &mut Context<Self>) {
        self.exporting = false;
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

    /// Builds the asciicast options from the replay and export toggles.
    fn export_options(&mut self) -> AsciicastExportOptions {
        let idle_time_limit = match self.replay.player_mut() {
            Some(player) if !player.skip_idle() => None,
            _ => Some(REPLAY_IDLE_LIMIT_MS / 1000.0),
        };
        AsciicastExportOptions {
            idle_time_limit,
            theme: Some(asciicast_theme(&self.palette)),
            start_us: None,
            end_us: None,
            redact_secrets: self.redact_export,
        }
    }

    /// Copies the replay screen at the playhead to the clipboard.
    pub(super) fn copy_replay_screen(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.replay.player_mut() else {
            return;
        };
        let text = player.screen_text();
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
        self.action_error = None;
        self.notice = Some(self.text(cx, keys::log_library::SCREEN_COPIED));
        cx.notify();
    }

    /// Flips fitting the replay to the panel and persists the choice.
    pub(super) fn replay_toggle_fit_panel(&mut self, cx: &mut Context<Self>) {
        self.replay_view.fit_panel = !self.replay_view.fit_panel;
        frontend_state::persist_replay_view(self.replay_view);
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
}

/// Turns the terminal palette into the hex colors an asciicast header carries.
fn asciicast_theme(palette: &TerminalPalette) -> AsciicastTheme {
    let colors = [
        palette.black,
        palette.red,
        palette.green,
        palette.yellow,
        palette.blue,
        palette.magenta,
        palette.cyan,
        palette.white,
        palette.bright_black,
        palette.bright_red,
        palette.bright_green,
        palette.bright_yellow,
        palette.bright_blue,
        palette.bright_magenta,
        palette.bright_cyan,
        palette.bright_white,
    ];
    AsciicastTheme {
        fg: palette.foreground.to_hex(),
        bg: palette.background.to_hex(),
        palette: colors.into_iter().map(|color| color.to_hex()).collect(),
    }
}

/// The folder the save dialog starts in: the home folder, or the working one.
fn save_directory() -> PathBuf {
    tterm_core::profiles::parser::paths::home_dir()
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default()
}
