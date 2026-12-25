//! Dropping a pane's IME composition when the window moves focus away.
//!
//! The platform's candidate window stays pointed at the pane that started the
//! composition. A tab switch or a page taking the keyboard therefore has to
//! cancel the outgoing composition before the next pane takes focus, not after
//! a blur, which would arrive too late to keep the preedit out of that pane.
//! Cancelling while idle is a no-op.

use gpui_kit::{Context, Window};

use super::super::{Prototype, WindowTab};

impl WindowTab {
    /// Leaves the pane: hides it, drops its preedit and tells the session.
    pub(in crate::app::window) fn leave(&self, window: &mut Window, cx: &mut Context<Prototype>) {
        self.view.update(cx, |view, cx| {
            view.cancel_composition(window, cx);
            view.deactivate(cx);
        });
        if let Some(binding) = &self.binding {
            binding.leave();
        }
    }
}

impl Prototype {
    /// Clears the preedit of each named pane that still owns a composition.
    pub(in crate::app::window) fn cancel_pane_composition(
        &self,
        ids: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in ids {
            let Some(tab) = self.tabs.get(*id) else {
                continue;
            };
            tab.view.update(cx, |view, cx| {
                if view.is_composing() {
                    view.cancel_composition(window, cx);
                }
            });
        }
    }
}
