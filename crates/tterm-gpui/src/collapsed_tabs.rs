//! The collapsed-tabs panel: the title-bar funnel button and the floating list
//! of the sets behind it, OneTab style.
//!
//! A set is a snapshot `tterm-core` keeps under `collapsed_tabs`, so the panel never owns
//! one: the window replaces the list through [`CollapsedTabsView::set_sets`]
//! and every action goes back through [`CollapsedTabsHooks`]. The trigger and
//! the panel are separate elements because the panel is mounted at the window
//! root, above the title bar that owns the button.

use std::cell::Cell;
use std::rc::Rc;

use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, Entity, FocusHandle, Pixels, Render, ScrollHandle, Subscription, Window,
    div,
};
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

const COLLAPSED_TABS_ICON: &[u8] = include_bytes!("../assets/collapsed-tabs.svg");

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
/// Drops every unpinned set and its saved content.
pub type ClearAllHook = Rc<dyn Fn(&mut Window, &mut App) + 'static>;
/// Flips whether one set is pinned, keeping its content for later restores.
pub type TogglePinSetHook = Rc<dyn Fn(String, &mut Window, &mut App) + 'static>;
/// Flips whether one group of a set is pinned; the set id and group id come
/// first.
pub type TogglePinGroupHook = Rc<dyn Fn(String, String, &mut Window, &mut App) + 'static>;
/// Renames one set; `None` clears the name back to the timestamp title.
pub type RenameSetHook = Rc<dyn Fn(String, Option<String>, &mut Window, &mut App) + 'static>;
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
    /// Removes every unpinned set.
    pub on_clear_all: ClearAllHook,
    /// Pins or unpins one set.
    pub on_toggle_pin_set: TogglePinSetHook,
    /// Pins or unpins one group of a set.
    pub on_toggle_pin_group: TogglePinGroupHook,
    /// Renames one set.
    pub on_rename_set: RenameSetHook,
    /// Runs after the panel closes. The hook must not update the panel again.
    pub on_close: Option<CloseHook>,
}

/// Which items the collapsed-tabs panel lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollapsedTabsFilter {
    /// Every set and group.
    #[default]
    All,
    /// Whole pinned sets and individually pinned groups only.
    Pinned,
}

/// The set whose inline rename field is open, and that field's state.
pub(super) struct RenamingSet {
    pub(super) set_id: String,
    pub(super) input: Entity<InputState>,
    restore_focus: Option<FocusHandle>,
}

/// The inline search field at the top of the panel and its last query.
pub(super) struct SearchState {
    pub(super) input: Entity<InputState>,
    pub(super) query: String,
    restore_focus: Option<FocusHandle>,
    _subscription: Subscription,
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
    /// The filter view the panel body lists.
    pub(super) filter: CollapsedTabsFilter,
    /// Whether Clear All is waiting for a second click to confirm.
    pub(super) confirm_clear: bool,
    /// The set being renamed inline, if any.
    pub(super) renaming: Option<RenamingSet>,
    /// The inline search field while the search bar is open.
    pub(super) search: Option<SearchState>,
    /// The trigger's last laid-out bounds in window coordinates.
    pub(super) trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            filter: CollapsedTabsFilter::default(),
            confirm_clear: false,
            renaming: None,
            search: None,
            trigger_bounds: Rc::new(Cell::new(None)),
        }
    }

    /// Forgets the trigger bounds once its title-bar button is no longer shown.
    pub fn clear_trigger_bounds(&self) {
        self.trigger_bounds.set(None);
    }

    /// Replaces the sets the panel lists.
    pub fn set_sets(&mut self, sets: Vec<CollapsedSet>, cx: &mut Context<Self>) {
        if self.sets == sets {
            return;
        }
        self.sets = sets;
        self.confirm_clear = false;
        if self
            .renaming
            .as_ref()
            .is_some_and(|renaming| !self.sets.iter().any(|set| set.id == renaming.set_id))
        {
            self.renaming = None;
        }
        cx.notify();
    }

    /// The sets the panel lists, newest first.
    pub fn sets(&self) -> &[CollapsedSet] {
        &self.sets
    }

    /// The filter view the panel body lists.
    pub fn filter(&self) -> CollapsedTabsFilter {
        self.filter
    }

    /// Switches the panel body between every item and only pinned ones.
    pub fn set_filter(&mut self, filter: CollapsedTabsFilter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.confirm_clear = false;
        cx.notify();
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

    /// Whether the panel's inline search bar is open.
    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// The query currently typed into the inline search bar.
    pub fn search_query(&self) -> &str {
        self.search
            .as_ref()
            .map_or("", |search| search.query.as_str())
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
        self.confirm_clear = false;
        self.renaming = None;
        self.search = None;
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
    }

    /// Whether one set has its inline rename field open.
    pub fn is_renaming(&self) -> bool {
        self.renaming.is_some()
    }

    /// Opens the inline search bar, or closes it when it is already open.
    pub fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.close_search(window, cx);
            return;
        }
        self.open_search(window, cx);
    }

    /// Opens the inline search bar and focuses its field.
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = self.search.as_ref() {
            let input = search.input.clone();
            input.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
            return;
        }
        self.renaming = None;
        self.confirm_clear = false;
        let restore_focus = window.focused(cx);
        let placeholder = self.text(cx, keys::collapsed_tabs::SEARCH_PLACEHOLDER);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |this, field, event, _window, cx| match event {
                    InputEvent::Change => {
                        if let Some(search) = this.search.as_mut() {
                            search.query = field.read(cx).value().to_string();
                        }
                        cx.notify();
                    }
                    InputEvent::Focus | InputEvent::Blur => cx.notify(),
                    _ => {}
                },
            );
        input.update(cx, |state, cx| state.focus(window, cx));
        self.search = Some(SearchState {
            input,
            query: String::new(),
            restore_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Clears the inline search query while keeping the search bar open.
    pub fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_mut() else {
            return;
        };
        search.input.update(cx, |state, cx| {
            state.set_value("", window, cx);
            state.focus(window, cx);
        });
        search.query.clear();
        cx.notify();
    }

    /// Closes the inline search bar and restores the focus it took.
    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(search) = self.search.take() {
            if let Some(focus) = search.restore_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Whether Clear All is waiting for its second confirmation click.
    pub fn confirm_clear_armed(&self) -> bool {
        self.confirm_clear
    }

    /// Opens the inline rename field for the set `set_id`.
    pub fn start_rename(&mut self, set_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set) = self.sets.iter().find(|set| set.id == set_id) else {
            return;
        };
        let initial = set.name.clone().unwrap_or_default();
        let restore_focus = window.focused(cx);
        let placeholder = self.text(cx, keys::collapsed_tabs::RENAME_PLACEHOLDER);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        input.update(cx, |state, cx| {
            state.set_value(initial, window, cx);
            state.focus(window, cx);
        });
        self.confirm_clear = false;
        self.renaming = Some(RenamingSet {
            set_id: set_id.to_owned(),
            input,
            restore_focus,
        });
        cx.notify();
    }

    /// Closes the inline rename field without changing the set.
    pub fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(renaming) = self.renaming.take() {
            if let Some(focus) = renaming.restore_focus {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// Disarms Clear All without closing the panel.
    pub fn disarm_clear(&mut self, cx: &mut Context<Self>) {
        if self.confirm_clear {
            self.confirm_clear = false;
            cx.notify();
        }
    }

    /// Handles Escape: it cancels a rename, disarms Clear All, closes the
    /// search bar, or closes the panel in that order.
    pub fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        if self.renaming.is_some() {
            self.cancel_rename(window, cx);
            return true;
        }
        if self.confirm_clear {
            self.disarm_clear(cx);
            return true;
        }
        if self.search.is_some() {
            self.close_search(window, cx);
            return true;
        }
        self.close(window, cx);
        true
    }

    /// Commits the inline rename field, clearing the name when it is blank.
    pub fn commit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let trimmed = renaming.input.read(cx).value().trim().to_owned();
        let name = (!trimmed.is_empty()).then_some(trimmed);
        if let Some(focus) = renaming.restore_focus {
            focus.focus(window, cx);
        }
        cx.notify();
        let hook = self.hooks.on_rename_set.clone();
        hook(renaming.set_id, name, window, cx);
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
        if !self.open {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" if self.renaming.is_some() => {
                self.cancel_rename(window, cx);
                true
            }
            "enter" if self.renaming.is_some() => {
                self.commit_rename(window, cx);
                true
            }
            "escape" => self.handle_escape(window, cx),
            _ => false,
        }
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

    /// The `3 tabs · 08-14 09:30` heading of one set, or its name and count
    /// when the user named it.
    pub(super) fn set_title(&self, set: &CollapsedSet, now: i64, cx: &Context<Self>) -> String {
        if let Some(name) = set.name.as_deref() {
            let arguments = [("name", ArgumentValue::Text(name))];
            let request = TranslationRequest::new(keys::collapsed_tabs::SET_TITLE_NAMED)
                .count(set.groups.len() as f64)
                .arguments(&arguments);
            return self.text_with(cx, request);
        }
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
