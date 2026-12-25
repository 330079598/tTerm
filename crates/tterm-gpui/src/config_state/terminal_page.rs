//! Saving the Terminal page's complete draft as one configuration edit.
//!
//! The page owns one Save for the font, cursor, padding and clipboard fields,
//! so the write is queued as a single edit against the snapshot the state last
//! published. The snapshot and [`TerminalFontChanged`] are published only
//! after the strict config file accepted the edit, so a failed write cannot
//! change an open pane.

use std::sync::Arc;

use gpui_kit::{Context, Task};
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::core::blocking::run_blocking;

use super::errors::{pending_save_error, terminal_page_saver_stopped};
use super::{ConfigState, ScrollbackChanged, TerminalFontChanged};

impl ConfigState {
    /// Saves the Terminal font family and size.
    ///
    /// The writer applies the change to the latest config file and reads the
    /// values back, so the snapshot and [`TerminalFontChanged`] publish what
    /// the next launch loads rather than what this window asked for. Both are
    /// updated only after the write succeeds. A second edit is refused while
    /// any setting save is pending. Dropping the returned task still lets the
    /// write finish and releases the pending state.
    #[cfg(test)]
    pub(crate) fn save_terminal_font(
        &mut self,
        family: String,
        size: u16,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let settings = TerminalPageSettings {
            family,
            size,
            ..TerminalPageSettings::from(&self.config)
        };
        self.save_terminal_page(settings, cx)
    }

    /// Copies the values the file reported into the live snapshot.
    fn apply_terminal_page(&mut self, saved: &TerminalPageSettings) {
        self.config.font_family = saved.family.clone();
        self.config.font_size = saved.size;
        self.config.terminal_line_height = saved.line_height;
        self.config.terminal_letter_spacing = saved.letter_spacing;
        self.config.cursor_style = saved.cursor_style.clone();
        self.config.cursor_blink = saved.cursor_blink;
        self.config.cursor_smooth_animation = saved.cursor_smooth_animation.clone();
        self.config.cursor_trail = saved.cursor_trail;
        self.config.terminal_padding_left_px = saved.padding_left;
        self.config.terminal_padding_right_px = saved.padding_right;
        self.config.terminal_padding_bottom_px = saved.padding_bottom;
        self.config.confirm_multiline_paste = saved.confirm_multiline_paste;
        self.config.copy_on_select = saved.copy_on_select;
        self.config.right_click_paste = saved.right_click_paste;
        self.config.osc52_clipboard_write = saved.osc52_clipboard_write;
        self.config.mac_option_is_meta = saved.mac_option_is_meta;
        self.config.command_marks = saved.command_marks;
        self.config.local_unix_shell_integration = saved.local_unix_shell_integration;
    }

    /// Saves every Terminal page field as one configuration edit.
    ///
    /// The draft covers the font family, size, line height, letter spacing,
    /// scrollback capacity, cursor style and animation, page padding, the
    /// clipboard preferences and the OSC 52 and macOS Option behaviour, so
    /// pressing Enter in any field writes the whole page rather than only the
    /// focused input.
    /// The draft is checked with the shared core rules before a writer runs.
    /// The writer applies only the fields that differ from this state's
    /// snapshot to the latest config file and returns the values the file now
    /// holds; the snapshot, the [`TerminalFontChanged`] event and, when the
    /// capacity moved, the [`ScrollbackChanged`] event are published only
    /// after that succeeds. A second edit is refused while any setting save is
    /// pending.
    pub fn save_terminal_page(
        &mut self,
        settings: TerminalPageSettings,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        if self.pending {
            return Task::ready(Err(pending_save_error()));
        }
        let settings = match settings.checked() {
            Ok(settings) => settings,
            Err(error) => return Task::ready(Err(error)),
        };
        if settings == TerminalPageSettings::from(&self.config) {
            return Task::ready(Ok(()));
        }
        self.pending = true;

        let previous = self.config.clone();
        let previous_lines = self.config.scrollback_lines;
        let saver = Arc::clone(&self.terminal_page_saver);
        let runtime = self.runtime.clone();
        let (result_tx, result_rx) = tokio::sync::oneshot::channel();
        let _save = runtime.spawn(async move {
            let result = run_blocking(move || saver(previous, settings)).await;
            let _ = result_tx.send(result);
        });

        let (waiter_tx, waiter_rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let result = result_rx
                .await
                .unwrap_or_else(|_| Err(terminal_page_saver_stopped()));
            let outcome = match result {
                Ok(saved) => {
                    let scrollback_lines = saved.scrollback_lines;
                    let changed = TerminalFontChanged {
                        family: saved.family.clone(),
                        size: saved.size,
                        line_height: saved.line_height,
                        letter_spacing: saved.letter_spacing,
                        confirm_multiline_paste: saved.confirm_multiline_paste,
                        copy_on_select: saved.copy_on_select,
                        right_click_paste: saved.right_click_paste,
                        command_marks: saved.command_marks,
                    };
                    let published = changed.clone();
                    let _ = this.update(cx, |state, cx| {
                        state.pending = false;
                        state.apply_terminal_page(&saved);
                        state.config.scrollback_lines = scrollback_lines;
                        // The event is emitted after the complete snapshot, so a
                        // listener sees cursor, padding and clipboard changes that
                        // the font event fields do not carry alone.
                        cx.emit(published);
                        if scrollback_lines != previous_lines {
                            cx.emit(ScrollbackChanged {
                                lines: scrollback_lines,
                            });
                        }
                        cx.notify();
                    });
                    Ok(())
                }
                Err(error) => {
                    let _ = this.update(cx, |state, _| state.pending = false);
                    Err(error)
                }
            };
            let _ = waiter_tx.send(outcome);
        })
        .detach();

        cx.spawn(async move |_, _| {
            waiter_rx
                .await
                .unwrap_or_else(|_| Err(terminal_page_saver_stopped()))
        })
    }
}
