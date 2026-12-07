//! Sending the bar's text: one paste, a line-by-line run, or the broadcast
//! targets, and the confirmation a guarded command asks first.

use gpui_kit::{App, Context, Window};
use tterm_core::composer::run::{RunPhase, run_lines, start_run};
use tterm_core::i18n::keys;

use super::CommandComposerView;
use super::run_progress::translate_event;

impl CommandComposerView {
    /// Whether the bar sends to the broadcast targets.
    pub(super) fn to_broadcast(&self) -> bool {
        self.broadcast_picked && self.broadcast_target_count > 0
    }

    /// The current target's tab id.
    pub(super) fn current_tab_id(&self) -> Option<String> {
        self.target.as_ref().map(|target| target.tab_id.clone())
    }

    /// Records a sent command among the recent ones.
    fn record(&self, command: &str, cx: &mut App) {
        let trimmed = command.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(hook) = self.hooks.on_record_recent.clone() {
            hook(trimmed.to_owned(), cx);
        }
    }

    /// Whether the bar may take the untimed Enter.
    pub(super) fn can_submit(&self) -> bool {
        if self.sending || self.is_run_active() {
            return false;
        }
        if self.to_broadcast() {
            return true;
        }
        self.target.as_ref().is_some_and(|target| target.can_send)
    }

    /// The Enter key: a confirmation first when a loaded command asks for one.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_submit() {
            return;
        }
        if self.guarded.is_empty() {
            self.send(window, cx);
            return;
        }
        self.confirm_send = true;
        cx.notify();
    }

    /// Runs the confirmed send.
    pub(super) fn confirm_and_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_send = false;
        self.send(window, cx);
    }

    /// Sends the text to the chosen target.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.to_broadcast() {
            self.send_to_broadcast(window, cx);
        } else {
            self.send_to_pane(window, cx);
        }
    }

    /// Sends the text to the focused pane, either as one paste or as a run.
    fn send_to_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let lines = run_lines(&self.text);
        if self.line_by_line && lines.len() > 1 {
            if !target.has_command_marks {
                let key = if target.is_remote {
                    keys::composer::UNMARKED_REMOTE
                } else {
                    keys::composer::UNMARKED_LOCAL
                };
                self.notice = Some((target.tab_id, self.text(cx, key)));
                cx.notify();
                return;
            }
            self.begin_run(&target.tab_id, &lines, cx);
            self.send_run_line(&target.tab_id, window, cx);
            self.clear_text(window, cx);
            return;
        }
        match (self.hooks.on_send_single)(self.text.clone(), window, cx) {
            Ok(()) => {
                self.dismiss_finished_run(&target.tab_id);
                self.record(&self.text.clone(), cx);
                self.clear_text(window, cx);
            }
            Err(error) => {
                self.notice = Some((target.tab_id, error));
                cx.notify();
            }
        }
    }

    /// Drops a finished or stopped run so its strip does not sit above a
    /// command that was just sent on its own.
    fn dismiss_finished_run(&mut self, tab_id: &str) {
        let finished = self
            .runs
            .get(tab_id)
            .is_some_and(|run| matches!(run.phase, RunPhase::Done | RunPhase::Stopped));
        if finished {
            self.runs.remove(tab_id);
        }
    }

    /// Sends the text to the broadcast targets, with the trailing line breaks
    /// trimmed as the WebView trims them.
    fn send_to_broadcast(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let command = self.text.trim_end_matches(['\r', '\n']).to_owned();
        self.sending = true;
        let sent = (self.hooks.on_send_broadcast)(command.clone(), window, cx);
        self.sending = false;
        if !sent {
            return;
        }
        self.record(&command, cx);
        self.clear_text(window, cx);
    }

    /// Starts a run over `lines` and subscribes to the shell's prompts.
    fn begin_run(&mut self, tab_id: &str, lines: &[String], cx: &mut Context<Self>) {
        self.runs.insert(tab_id.to_owned(), start_run(lines));
        self.subscribe_prompts(tab_id, cx);
    }

    /// Follows the tab's prompt reports until the session ends.
    fn subscribe_prompts(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        let Some(hook) = self.hooks.on_subscribe_prompts.clone() else {
            return;
        };
        let Some(mut receiver) = hook(tab_id, cx) else {
            return;
        };
        let tab = tab_id.to_owned();
        cx.spawn(async move |this, cx| {
            loop {
                match receiver.recv().await {
                    Ok(event) => {
                        let tab = tab.clone();
                        let Some(event) = translate_event(&event) else {
                            continue;
                        };
                        if this
                            .update(cx, |this, cx| {
                                this.pending_prompts.push((tab, event));
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        })
        .detach();
    }
}
