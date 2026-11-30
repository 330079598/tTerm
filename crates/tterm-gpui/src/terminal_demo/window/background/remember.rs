//! Remembering a close choice before either side effect runs.
//!
//! The config write is the decision: if it fails, the window stays open with
//! the pending request intact and a retry action. A repeated click while the
//! write is in flight does nothing, so one click can never run the close or
//! quit twice.

use gpui_kit::{Context, Window};
use tterm_core::background::CloseBehavior;

use super::{Action, Prototype, Request};

impl Prototype {
    /// Answers the current prompt, saving a remembered close choice first.
    pub(super) fn answer_background_request(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.background.saving {
            return;
        }
        let Some(request) = self.background.pending.request() else {
            return;
        };
        if action == Action::Background && request != Request::Close {
            return;
        }
        if action != Action::Cancel && request == Request::Close && self.background.remember {
            let behavior = match action {
                Action::Quit => CloseBehavior::Quit,
                Action::Background => CloseBehavior::Tray,
                Action::Cancel => return,
            };
            self.background.saving = true;
            self.background.save_error = None;
            self.background.retry_action = None;
            let config = self.factory.config.clone();
            let task = config.update(cx, |config, cx| config.save_close_behavior(behavior, cx));
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = cx.update(|window, app| {
                    let _ = this.update(app, |this, cx| {
                        this.finish_background_save(result, action, window, cx);
                    });
                });
            })
            .detach();
            cx.notify();
            return;
        }
        self.perform_background_action(action, window, cx);
    }

    /// Runs the remembered action only after the strict config file accepted
    /// it. A failed write leaves the prompt and its retry action in place.
    fn finish_background_save(
        &mut self,
        result: Result<(), String>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.background.saving = false;
        match result {
            Ok(()) => {
                self.background.save_error = None;
                self.background.retry_action = None;
                self.perform_background_action(action, window, cx);
            }
            Err(error) => {
                self.background.save_error = Some(error);
                self.background.retry_action = Some(action);
                self.background.focus.retry.focus(window, cx);
                cx.notify();
            }
        }
    }

    /// Flips the remember choice without closing the prompt.
    pub(super) fn toggle_background_remember(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.background.saving || self.background.pending.request() != Some(Request::Close) {
            return;
        }
        self.background.remember = !self.background.remember;
        cx.notify();
    }

    /// Retries the exact action whose remembered save failed.
    pub(super) fn retry_background_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = self.background.retry_action {
            self.answer_background_request(action, window, cx);
        }
    }
}
