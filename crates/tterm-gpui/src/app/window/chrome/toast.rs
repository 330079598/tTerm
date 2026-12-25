//! The window's toast stack, drawn above every other surface.
//!
//! The owner of the stack (the window) decides what to announce; the stack
//! itself comes from `tterm_ui::components::toast`, so a notification a tab raises
//! can replace that tab's earlier one and offer the `Show tab` action the
//! React client mounts. This entity only applies the visible limit and removes
//! each toast when its five-second timer elapses or its close button is
//! pressed.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{
    Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, Task, Window,
    div, px,
};
use tterm_core::i18n::keys;
#[cfg(test)]
use tterm_ui::components::toast::ToastEntry;
use tterm_ui::components::toast::{
    ToastAction, ToastCenter as ToastStack, ToastVariant, toast_entries_viewport,
};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app_window::chrome::BAR_HEIGHT;
use crate::locale::Locale;

/// How long one toast stays up unless it is dismissed first.
const AUTO_DISMISS: Duration = Duration::from_secs(5);
/// The selector of the stack's container, which the tests read back.
const TOAST_CENTER: &str = "toast-center";

/// The window's toasts and their auto-dismiss timers.
pub(crate) struct ToastCenter {
    /// The newest-first stack the shared viewport draws.
    stack: ToastStack,
    theme: Theme,
    typography: UiTypography,
    locale: Entity<Locale>,
    /// One timer per visible toast. A manual dismiss cancels its timer; an
    /// expired toast leaves its finished task here until the next change
    /// prunes it, so the timer never has to cancel the task it runs in.
    timers: HashMap<u64, Task<()>>,
}

impl ToastCenter {
    pub(crate) fn new(
        theme: Theme,
        typography: UiTypography,
        max_visible: usize,
        locale: Entity<Locale>,
    ) -> Self {
        Self {
            stack: ToastStack::with_max_visible(max_visible),
            theme,
            typography,
            locale,
            timers: HashMap::new(),
        }
    }

    /// Adds a toast at the top and starts its auto-dismiss timer. A toast
    /// pushed past the limit closes the oldest one, as the React owner does.
    pub(crate) fn push(
        &mut self,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.stack.push(variant, title, description);
        self.schedule(id, cx);
        id
    }

    /// Adds a toast for one tab, replacing that tab's earlier toast. The
    /// action button jumps to the tab, so a burst of news does not flood the
    /// stack with one card per event.
    pub(crate) fn push_for_tab(
        &mut self,
        tab_id: String,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self
            .stack
            .push_for_tab(tab_id, variant, title, description, action);
        self.schedule(id, cx);
        id
    }

    /// Removes one toast and cancels its timer.
    pub(crate) fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.timers.remove(&id);
        if self.stack.dismiss(id) {
            cx.notify();
        }
    }

    /// Removes the toast `tab_id` raised, which the window calls once the
    /// user looks at that tab.
    pub(crate) fn dismiss_for_tab(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if !self.stack.dismiss_for_tab(tab_id) {
            return;
        }
        self.prune_timers();
        cx.notify();
    }

    /// Shows a toast under `key` that stays until it is replaced or dismissed.
    ///
    /// A toast with the same key is replaced in place, so progress ticks do
    /// not stack cards. Nothing schedules an auto-dismiss for it: a persistent
    /// toast reports work the user still has to act on, such as an update that
    /// is downloading or a release that waits for a restart.
    pub(crate) fn push_persistent(
        &mut self,
        key: String,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
        action: Option<ToastAction>,
        cx: &mut Context<Self>,
    ) -> u64 {
        // The replaced toast's timer must not outlive its entry.
        let id = self
            .stack
            .push_for_tab(key, variant, title, description, action);
        self.prune_timers();
        cx.notify();
        id
    }

    /// Removes the persistent toast under `key`, if it is still up.
    pub(crate) fn dismiss_persistent(&mut self, key: &str, cx: &mut Context<Self>) {
        self.dismiss_for_tab(key, cx);
    }

    /// Whether the persistent toast under `key` is still on screen.
    ///
    /// The updater reads this to tell a toast the user closed from one it
    /// never showed, matching `dismissedNotificationStatusRef` in
    /// `AppUpdateManager.tsx`.
    pub(crate) fn has_persistent(&self, key: &str) -> bool {
        self.stack
            .entries()
            .iter()
            .any(|entry| entry.tab_id.as_deref() == Some(key))
    }

    /// Repaints the stack in `theme`. A theme change is rare, so it only
    /// notifies when the value differs from the one being drawn.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Applies the interface scale to the toast text.
    pub(crate) fn set_scale(&mut self, scale_percent: u16, cx: &mut Context<Self>) {
        let typography = UiTypography::for_scale(scale_percent);
        if typography == self.typography {
            return;
        }
        self.typography = typography;
        cx.notify();
    }

    /// Applies the saved visible limit, trimming the stack when it shrank.
    pub(crate) fn set_max_visible(&mut self, max_visible: usize, cx: &mut Context<Self>) {
        if max_visible == self.stack.max_visible() {
            return;
        }
        self.stack.set_max_visible(max_visible);
        self.prune_timers();
        cx.notify();
    }

    /// The titles currently shown, newest first, for the window's tests.
    #[cfg(test)]
    pub(crate) fn titles(&self) -> Vec<&str> {
        self.stack
            .entries()
            .iter()
            .map(|entry| entry.item.title.as_str())
            .collect()
    }

    /// The limit the stack applies, for the live-settings tests.
    #[cfg(test)]
    pub(crate) fn max_visible(&self) -> usize {
        self.stack.max_visible()
    }

    /// The stack the tests inspect, so they can name a toast's selector.
    #[cfg(test)]
    pub(crate) fn entries(&self) -> &[ToastEntry] {
        self.stack.entries()
    }

    /// Starts the five-second timer that closes one toast, keeping the timers
    /// that still have work to do.
    fn schedule(&mut self, id: u64, cx: &mut Context<Self>) {
        self.prune_timers();
        let timer = cx.spawn(async move |center, cx| {
            cx.background_executor().timer(AUTO_DISMISS).await;
            let _ = center.update(cx, |center, cx| {
                if center.stack.dismiss(id) {
                    cx.notify();
                }
            });
        });
        self.timers.insert(id, timer);
    }

    /// Drops the timers of toasts that are gone or already dismissed.
    fn prune_timers(&mut self) {
        let visible: Vec<u64> = self
            .stack
            .entries()
            .iter()
            .map(|entry| entry.item.id)
            .collect();
        self.timers
            .retain(|id, timer| visible.contains(id) && !timer.is_ready());
    }
}

impl Render for ToastCenter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let close_label = self
            .locale
            .read(cx)
            .text(keys::COMMON_CLOSE)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate the toast close label: {error}");
                keys::COMMON_CLOSE.as_str().to_string()
            });
        let center = cx.entity().downgrade();
        div()
            .debug_selector(|| TOAST_CENTER.to_string())
            .absolute()
            .top(px(BAR_HEIGHT))
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .children(toast_entries_viewport(
                self.stack.entries(),
                self.theme,
                self.typography,
                close_label,
                move |id, _window, cx| {
                    let _ = center.update(cx, |center, cx| center.dismiss(id, cx));
                },
            ))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{AUTO_DISMISS, ToastCenter, ToastVariant};
    use gpui_kit::{AppContext as _, Entity, TestAppContext};
    use tterm_core::i18n::language::Language;
    use tterm_ui::tokens::palette::{DARK, LIGHT};
    use tterm_ui::tokens::ui_scale::UiTypography;

    use crate::locale::Locale;

    fn center(cx: &mut TestAppContext, max_visible: usize) -> Entity<ToastCenter> {
        cx.update(|cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            cx.new(|_| ToastCenter::new(DARK, UiTypography::default(), max_visible, locale))
        })
    }

    fn titles(center: &Entity<ToastCenter>, cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            center
                .read(cx)
                .entries()
                .iter()
                .map(|entry| entry.item.title.clone())
                .collect()
        })
    }

    #[gpui_kit::test]
    fn pushing_stacks_the_newest_toast_first(cx: &mut TestAppContext) {
        let center = center(cx, 3);
        let ids = cx.update(|cx| {
            center.update(cx, |center, cx| {
                let first = center.push(ToastVariant::Default, "one".into(), None, cx);
                let second = center.push(
                    ToastVariant::Success,
                    "two".into(),
                    Some("details".into()),
                    cx,
                );
                assert!(second > first);
                (first, second)
            })
        });
        let entries = cx.read(|cx| center.read(cx).entries().to_vec());
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].item.id, ids.1);
        assert_eq!(entries[0].item.title, "two");
        assert_eq!(entries[0].item.description.as_deref(), Some("details"));
        assert_eq!(entries[1].item.id, ids.0);
    }

    #[gpui_kit::test]
    fn the_visible_limit_evicts_the_oldest_toast(cx: &mut TestAppContext) {
        let center = center(cx, 2);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.push(ToastVariant::Default, "one".into(), None, cx);
                center.push(ToastVariant::Default, "two".into(), None, cx);
                center.push(ToastVariant::Default, "three".into(), None, cx);
            });
        });
        assert_eq!(titles(&center, cx), ["three", "two"]);
    }

    #[gpui_kit::test]
    fn a_manual_dismiss_removes_only_that_toast(cx: &mut TestAppContext) {
        let center = center(cx, 3);
        let (kept, dropped) = cx.update(|cx| {
            center.update(cx, |center, cx| {
                let kept = center.push(ToastVariant::Default, "kept".into(), None, cx);
                let dropped = center.push(ToastVariant::Destructive, "dropped".into(), None, cx);
                center.dismiss(dropped, cx);
                // Dismissing a toast that is already gone changes nothing.
                center.dismiss(dropped, cx);
                (kept, dropped)
            })
        });
        let entries = cx.read(|cx| center.read(cx).entries().to_vec());
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].item.id, kept);
        assert_ne!(entries[0].item.id, dropped);
    }

    #[gpui_kit::test]
    fn the_scale_and_theme_reach_the_stack(cx: &mut TestAppContext) {
        let center = center(cx, 3);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.set_scale(150, cx);
                center.set_theme(LIGHT, cx);
            });
        });
        cx.read(|cx| {
            let center = center.read(cx);
            assert_eq!(center.typography.scale_percent(), 150);
            assert_eq!(center.theme, LIGHT);
        });
    }

    #[gpui_kit::test]
    fn a_smaller_limit_trims_the_stack_at_once(cx: &mut TestAppContext) {
        let center = center(cx, 5);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                for title in ["one", "two", "three"] {
                    center.push(ToastVariant::Default, title.into(), None, cx);
                }
                center.set_max_visible(1, cx);
            });
        });
        assert_eq!(titles(&center, cx), ["three"]);
    }

    #[gpui_kit::test]
    fn a_tabs_newer_toast_replaces_its_earlier_one(cx: &mut TestAppContext) {
        let center = center(cx, 4);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.push_for_tab(
                    "gpui-1".into(),
                    ToastVariant::Default,
                    "first".into(),
                    None,
                    None,
                    cx,
                );
                center.push(ToastVariant::Default, "elsewhere".into(), None, cx);
                center.push_for_tab(
                    "gpui-1".into(),
                    ToastVariant::Destructive,
                    "second".into(),
                    None,
                    None,
                    cx,
                );
            });
        });
        assert_eq!(titles(&center, cx), ["second", "elsewhere"]);
        let tab_ids: Vec<Option<String>> = cx.read(|cx| {
            center
                .read(cx)
                .entries()
                .iter()
                .map(|entry| entry.tab_id.clone())
                .collect()
        });
        assert_eq!(tab_ids, [Some("gpui-1".to_string()), None]);
    }

    #[gpui_kit::test]
    fn dismissing_one_tabs_toast_leaves_the_others(cx: &mut TestAppContext) {
        let center = center(cx, 4);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.push_for_tab(
                    "gpui-1".into(),
                    ToastVariant::Default,
                    "one".into(),
                    None,
                    None,
                    cx,
                );
                center.push_for_tab(
                    "gpui-2".into(),
                    ToastVariant::Default,
                    "two".into(),
                    None,
                    None,
                    cx,
                );
                center.dismiss_for_tab("gpui-1", cx);
                // A tab without a toast changes nothing.
                center.dismiss_for_tab("gpui-1", cx);
            });
        });
        assert_eq!(titles(&center, cx), ["two"]);
    }

    #[gpui_kit::test]
    fn a_persistent_toast_replaces_itself_without_an_auto_dismiss(cx: &mut TestAppContext) {
        let center = center(cx, 3);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.push_persistent(
                    "__app_update__".into(),
                    ToastVariant::Default,
                    "downloading".into(),
                    None,
                    None,
                    cx,
                );
                center.push_persistent(
                    "__app_update__".into(),
                    ToastVariant::Default,
                    "download finished".into(),
                    Some("50%".into()),
                    None,
                    cx,
                );
            });
        });
        assert_eq!(titles(&center, cx), ["download finished"]);

        cx.executor()
            .advance_clock(AUTO_DISMISS + Duration::from_millis(1));
        cx.run_until_parked();

        assert_eq!(
            titles(&center, cx),
            ["download finished"],
            "a persistent toast must outlive the five-second timer"
        );
        assert!(cx.read(|cx| center.read(cx).has_persistent("__app_update__")));
    }

    #[gpui_kit::test]
    fn a_dismissed_persistent_toast_reports_that_it_is_gone(cx: &mut TestAppContext) {
        let center = center(cx, 3);
        cx.update(|cx| {
            center.update(cx, |center, cx| {
                center.push_persistent(
                    "__app_update__".into(),
                    ToastVariant::Success,
                    "ready".into(),
                    None,
                    None,
                    cx,
                );
                assert!(center.has_persistent("__app_update__"));
                center.dismiss_persistent("__app_update__", cx);
            });
        });

        assert!(cx.read(|cx| center.read(cx).entries().is_empty()));
        assert!(!cx.read(|cx| center.read(cx).has_persistent("__app_update__")));
    }
}
