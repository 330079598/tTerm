//! The collapsed-tabs panel: the title-bar funnel button and the floating list
//! of the sets behind it, OneTab style.
//!
//! A set is a snapshot `tterm-core` keeps under `collapsed_tabs`, so the panel never owns
//! one: the window replaces the list through [`CollapsedTabsView::set_sets`]
//! and every action goes back through [`CollapsedTabsHooks`]. The trigger and
//! the panel are separate elements because the panel is mounted at the window
//! root, above the title bar that owns the button.

use std::rc::Rc;

use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Render, ScrollHandle, Window, div};
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::workspace::collapsed_tabs::{CollapsedGroup, CollapsedSet};
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

// The window mounts these three beside its own tabs, so the selector
// constants the integration tests look for stay reachable from outside.
pub mod panel;
pub mod set_item;
pub mod trigger;

#[cfg(test)]
mod tests;

const COLLAPSED_TABS_ICON: &[u8] = include_bytes!("../../../src/assets/collapsed-tabs.svg");

/// Puts every tab of the bar away, as the Collapse All button asks.
pub type CollapseAllHook = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
/// Re-opens the tabs of one group.
pub type RestoreGroupHook = Rc<dyn Fn(String, CollapsedGroup, &mut Window, &mut App) + 'static>;
/// Re-opens every group of one set.
pub type RestoreSetHook = Rc<dyn Fn(CollapsedSet, &mut Window, &mut App) + 'static>;
/// Removes one group from its set; the set id comes first.
pub type DeleteGroupHook = Rc<dyn Fn(String, String, &mut Window, &mut App) + 'static>;
/// Removes one set and every group it holds.
pub type DeleteSetHook = Rc<dyn Fn(String, &mut Window, &mut App) + 'static>;
/// Returns the keyboard focus to the terminal once the panel closes.
pub type CloseHook = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// What the window does when the panel's buttons are pressed.
///
/// The view never opens a session or writes the stored sets: the window owns
/// the tabs and the storage, and hands the panel these callbacks.
#[derive(Clone)]
pub struct CollapsedTabsHooks {
    /// Puts every session tab away as a new set.
    pub on_collapse_all: CollapseAllHook,
    /// Re-opens one group of a set.
    pub on_restore_group: RestoreGroupHook,
    /// Re-opens every group of one set.
    pub on_restore_set: RestoreSetHook,
    /// Removes one group from a set.
    pub on_delete_group: DeleteGroupHook,
    /// Removes one set.
    pub on_delete_set: DeleteSetHook,
    /// Runs after the panel closes. The hook must not update the panel again.
    pub on_close: Option<CloseHook>,
}

/// The title-bar collapsed-tabs button and its floating panel.
pub struct CollapsedTabsView {
    /// The sets of tabs put away, newest first as the core lists them.
    pub(super) sets: Vec<CollapsedSet>,
    /// Whether the window has a session tab Collapse All could put away.
    pub(super) can_collapse: bool,
    /// Whether the floating panel is on screen.
    pub(super) open: bool,
    /// The language every label is read in.
    pub(super) locale: Entity<Locale>,
    /// The palette the trigger and the panel draw with.
    pub(super) theme: Theme,
    /// The icon settings each row resolves a tab's icon with.
    pub(super) tab_icons: TabIconConfig,
    /// What the buttons ask the window to do.
    pub(super) hooks: CollapsedTabsHooks,
    /// Keeps the panel's scroll position across renders.
    pub(super) scroll: ScrollHandle,
}

impl CollapsedTabsView {
    /// Builds the view with no sets and nothing to collapse.
    pub fn new(
        locale: Entity<Locale>,
        theme: Theme,
        tab_icons: TabIconConfig,
        hooks: CollapsedTabsHooks,
        _cx: &mut Context<Self>,
    ) -> Self {
        Self {
            sets: Vec::new(),
            can_collapse: false,
            open: false,
            locale,
            theme,
            tab_icons,
            hooks,
            scroll: ScrollHandle::new(),
        }
    }

    /// Replaces the sets the panel lists.
    pub fn set_sets(&mut self, sets: Vec<CollapsedSet>, cx: &mut Context<Self>) {
        if self.sets == sets {
            return;
        }
        self.sets = sets;
        cx.notify();
    }

    /// The sets the panel lists, newest first.
    pub fn sets(&self) -> &[CollapsedSet] {
        &self.sets
    }

    /// Sets whether Collapse All can put anything away.
    pub fn set_can_collapse(&mut self, can_collapse: bool, cx: &mut Context<Self>) {
        if self.can_collapse == can_collapse {
            return;
        }
        self.can_collapse = can_collapse;
        cx.notify();
    }

    /// Repaints with a new palette without touching any set.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Sets the icon settings the rows resolve their icons with.
    pub fn set_tab_icons(&mut self, tab_icons: TabIconConfig, cx: &mut Context<Self>) {
        if self.tab_icons == tab_icons {
            return;
        }
        self.tab_icons = tab_icons;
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

    /// Closes the panel and reports it through the close hook.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
    }

    /// Handles one key while the window routes it here.
    ///
    /// Returns whether the key was consumed, so the window can hand Escape to
    /// the focused pane when the panel was not open.
    pub fn handle_key_down(
        &mut self,
        event: &gpui_kit::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open || event.keystroke.key.as_str() != "escape" {
            return false;
        }
        self.close(window, cx);
        true
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &Context<Self>, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a collapsed-tabs label: {error}");
            key.as_str().to_owned()
        })
    }

    /// Translates one plural label with its count.
    pub(super) fn text_count(
        &self,
        cx: &Context<Self>,
        key: TranslationKey,
        count: usize,
    ) -> String {
        let request = TranslationRequest::new(key).count(count as f64);
        self.text_with(cx, request)
    }

    /// Translates one request with its plural count and arguments.
    pub(super) fn text_with(&self, cx: &Context<Self>, request: TranslationRequest<'_>) -> String {
        let key = request.key;
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a collapsed-tabs label: {error}");
                key.as_str().to_owned()
            })
    }

    /// The `3 tabs · 08-14 09:30` heading of one set.
    pub(super) fn set_title(&self, set: &CollapsedSet, now: i64, cx: &Context<Self>) -> String {
        let time = format_collapsed_at(set.collapsed_at, now);
        let arguments = [("time", ArgumentValue::Text(time.as_str()))];
        let request = TranslationRequest::new(keys::collapsed_tabs::SET_TITLE)
            .count(set.groups.len() as f64)
            .arguments(&arguments);
        self.text_with(cx, request)
    }
}

impl Render for CollapsedTabsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let trigger = self.trigger_element(cx);
        let overlay = self.overlay_element(window, cx);
        div()
            .size_full()
            .relative()
            .child(trigger)
            .children(overlay)
    }
}

/// When a set was put away, as the WebView writes it: month-day and 24-hour
/// time, with the year in front when it is not the current year.
pub(crate) fn format_collapsed_at(collapsed_at: i64, now: i64) -> String {
    let Some(date) = Local.timestamp_millis_opt(collapsed_at).single() else {
        return String::new();
    };
    let current_year = Local
        .timestamp_millis_opt(now)
        .single()
        .map(|current| current.year());
    let year = if current_year != Some(date.year()) {
        format!("{}-", date.year())
    } else {
        String::new()
    };
    format!(
        "{year}{:02}-{:02} {:02}:{:02}",
        date.month(),
        date.day(),
        date.hour(),
        date.minute()
    )
}
