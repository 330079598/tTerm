//! The window's toast stack, drawn above every other surface.
//!
//! The owner of the stack (the window) decides what to announce; this entity
//! keeps the newest toasts first, applies the visible limit and removes each
//! one when its five-second timer elapses or its close button is pressed. The
//! drawing itself comes from `tterm_ui::components::toast`, matching the React
//! viewport.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{
    Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, Task, Window,
    div, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::toast::{ToastItem, ToastVariant, toast_viewport};
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app_window::chrome::BAR_HEIGHT;
use crate::locale::Locale;

/// How long one toast stays up unless it is dismissed first.
const AUTO_DISMISS: Duration = Duration::from_secs(5);
/// The most toasts the stack can show, matching `toast_max_visible`'s range.
const MAX_VISIBLE_CEILING: usize = 5;
/// The selector of the stack's container, which the tests read back.
const TOAST_CENTER: &str = "toast-center";

/// The window's toasts and their auto-dismiss timers.
pub(crate) struct ToastCenter {
    /// Newest first, so `push` grows the stack from the top.
    items: Vec<ToastItem>,
    next_id: u64,
    /// The saved limit before it is clamped to the stack's range.
    max_visible: usize,
    theme: Theme,
    typography: UiTypography,
    locale: Entity<Locale>,
    /// One timer per visible toast. A manual dismiss cancels its timer; an
    /// expired toast leaves its finished task here until the next push prunes
    /// it, so the timer never has to cancel the task it runs in.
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
            items: Vec::new(),
            next_id: 0,
            max_visible,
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
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.items.insert(
            0,
            ToastItem {
                id,
                variant,
                title,
                description,
            },
        );
        self.trim();
        self.schedule_dismiss(id, cx);
        cx.notify();
        id
    }

    /// Removes one toast and cancels its timer.
    pub(crate) fn dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.timers.remove(&id);
        if self.remove(id) {
            cx.notify();
        }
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
        if max_visible == self.max_visible {
            return;
        }
        self.max_visible = max_visible;
        self.trim();
        cx.notify();
    }

    /// The limit the stack actually applies, clamped to the settings range.
    fn limit(&self) -> usize {
        self.max_visible.clamp(1, MAX_VISIBLE_CEILING)
    }

    /// The titles currently shown, newest first, for the window's tests.
    #[cfg(test)]
    pub(crate) fn titles(&self) -> Vec<&str> {
        self.items.iter().map(|item| item.title.as_str()).collect()
    }

    /// Drops the oldest toasts past the limit, newest first kept.
    fn trim(&mut self) {
        let limit = self.limit();
        while self.items.len() > limit {
            if let Some(dropped) = self.items.pop() {
                self.timers.remove(&dropped.id);
            }
        }
    }

    /// Removes one item, reporting whether it was still visible.
    fn remove(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|item| item.id != id);
        self.items.len() != before
    }

    /// Starts the five-second timer that closes one toast.
    fn schedule_dismiss(&mut self, id: u64, cx: &mut Context<Self>) {
        self.timers.retain(|_, timer| !timer.is_ready());
        let timer = cx.spawn(async move |center, cx| {
            cx.background_executor().timer(AUTO_DISMISS).await;
            let _ = center.update(cx, |center, cx| {
                if center.remove(id) {
                    cx.notify();
                }
            });
        });
        self.timers.insert(id, timer);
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
            .children(toast_viewport(
                &self.items,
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
    use super::{ToastCenter, ToastVariant};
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
                .items
                .iter()
                .map(|item| item.title.clone())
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
        let items = cx.read(|cx| center.read(cx).items.clone());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, ids.1);
        assert_eq!(items[0].title, "two");
        assert_eq!(items[0].description.as_deref(), Some("details"));
        assert_eq!(items[1].id, ids.0);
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
        let items = cx.read(|cx| center.read(cx).items.clone());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, kept);
        assert_ne!(items[0].id, dropped);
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
}
