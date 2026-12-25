//! The transient theme-library browsing session on the Appearance page.
//!
//! The browser owns only what the user is looking at: the catalog, the search
//! text, the filter and the highlighted entry. Applying an entry and the
//! transient preview both go through the theme setting, which owns the saved
//! draft and the window's palette.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, KeyDownEvent, Window};
use tterm_core::i18n::keys;

use super::library::ThemeFilter;
use super::{ThemePreviewRequested, ThemeSetting};
use crate::app_window::theme::{self, ResolvedTheme};

impl ThemeSetting {
    /// Opens the bundled library over the preset list.
    pub(super) fn open_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.library.open {
            return;
        }
        self.update_system_appearance(window);
        let effective = self.effective_theme(cx);
        self.library.open(Some(effective.id.as_str()));
        self.sync_library_favorites(cx);
        self.ensure_library_search(window, cx);
        if let Some(field) = &self.library.search {
            field.update(cx, |state, cx| state.focus(window, cx));
        }
        self.error = None;
        cx.notify();
    }

    /// Opens the bundled library from the headless gallery capture, which
    /// drives the setting without the route's keyboard path.
    #[cfg(all(debug_assertions, feature = "automation"))]
    pub(crate) fn open_library_for_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_library(window, cx);
    }

    /// Closes the library and restores the saved theme. Returns whether the
    /// library was open and could be closed.
    pub(super) fn close_library(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.saving || !self.library.open {
            return false;
        }
        let previewing = self.library.selected.is_some();
        self.library.close();
        self.focus.focus(window, cx);
        if previewing {
            self.restore_effective_theme(cx);
        }
        self.error = None;
        cx.notify();
        true
    }

    /// Closes the library from the route's Escape handling. The same path is
    /// used for the footer's Cancel button.
    pub(crate) fn cancel_library(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_library(window, cx)
    }

    /// Re-reads the bundled catalog after a load failure.
    pub(super) fn retry_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.library.open {
            return;
        }
        self.library.close();
        self.open_library(window, cx);
    }

    /// Applies the highlighted library entry through the shared save path.
    pub(super) fn apply_library(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(selected) = self.library.selected_theme() else {
            return;
        };
        self.update_system_appearance(window);
        let id = selected.id.clone();
        let slot = self.auto_slot(&id, cx);
        if !self.assign(slot, id) {
            self.library.close();
            self.restore_effective_theme(cx);
            cx.notify();
            return;
        }
        let inactive = self.slot_is_inactive(slot);
        self.persist(cx);
        if inactive {
            self.toast_for_inactive_slot(slot, cx);
        }
    }

    /// Keyboard handling for the library: arrows browse, Enter applies, and
    /// Escape cancels the transient preview.
    pub(super) fn library_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.library.open {
            return;
        }
        let handled = match event.keystroke.key.as_str() {
            "escape" if !event.prefer_character_input => self.close_library(window, cx),
            "enter" => {
                self.apply_library(window, cx);
                true
            }
            "down" => self.step_library(1, cx),
            "up" => self.step_library(-1, cx),
            "pagedown" => self.step_library(10, cx),
            "pageup" => self.step_library(-10, cx),
            "home" => self.jump_library(false, cx),
            "end" => self.jump_library(true, cx),
            _ => false,
        };
        if handled {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    fn step_library(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        if !self.library.open || self.saving {
            return false;
        }
        self.update_system_appearance_from_app(cx);
        if !self.library.step(delta) {
            return false;
        }
        if let Some(id) = self.library.selected.clone() {
            self.preview_theme_id(&id, cx);
        }
        cx.notify();
        true
    }

    fn jump_library(&mut self, to_last: bool, cx: &mut Context<Self>) -> bool {
        if !self.library.open || self.saving {
            return false;
        }
        if !self.library.jump(to_last) {
            return false;
        }
        if let Some(id) = self.library.selected.clone() {
            self.preview_theme_id(&id, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn select_library(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.library.select(theme_id);
        if let Some(id) = self.library.selected.clone() {
            self.preview_theme_id(&id, cx);
        }
        cx.notify();
    }

    pub(super) fn set_library_filter(&mut self, filter: ThemeFilter, cx: &mut Context<Self>) {
        if self.saving || self.library.filter == filter {
            return;
        }
        self.library.filter = filter;
        if self.library.settle_selection() {
            self.restore_effective_theme(cx);
        }
        cx.notify();
    }

    fn library_query_changed(&mut self, cx: &mut Context<Self>) {
        if self.library.settle_selection() {
            self.restore_effective_theme(cx);
        }
        cx.notify();
    }

    pub(super) fn clear_library_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.library.query.clear();
        if let Some(field) = &self.library.search {
            field.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        if self.library.settle_selection() {
            self.restore_effective_theme(cx);
        }
        cx.notify();
    }

    fn ensure_library_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.text(cx, keys::THEME_GALLERY_SEARCH);
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.library.query = field.read(cx).value().to_string();
                this.library_query_changed(cx);
            }
        });
        let observer = cx.observe(&field, |_, _, cx| cx.notify());
        self.library._search_events = Some(events);
        self.library._search_observer = Some(observer);
        self.library.search = Some(field);
    }

    /// Paints one library entry without writing the configuration.
    fn preview_theme_id(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        let resolved = {
            let config = self.config.read(cx);
            theme::resolve_theme_id(theme_id, config.custom_themes())
        };
        let Some(resolved) = resolved else {
            return;
        };
        self.theme = resolved.ui;
        cx.emit(ThemePreviewRequested { resolved });
        cx.notify();
    }

    /// Restores the palette the saved configuration selects.
    pub(super) fn restore_effective_theme(&mut self, cx: &mut Context<Self>) {
        let resolved = self.effective_theme(cx);
        self.theme = resolved.ui;
        cx.emit(ThemePreviewRequested { resolved });
        cx.notify();
    }

    pub(super) fn effective_theme(&self, cx: &App) -> ResolvedTheme {
        let config = self.config.read(cx);
        theme::resolve(config.config(), config.custom_themes(), self.system_dark)
    }

    /// The id of the theme the window shows now, which tints its card.
    pub(super) fn current_theme_id(&self, cx: &App) -> String {
        self.effective_theme(cx).id
    }

    /// Applies the highlighted library theme on a double click.
    pub(super) fn double_click_library(
        &mut self,
        theme_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_library(theme_id, cx);
        self.apply_library(window, cx);
    }

    /// Opens the name prompt to copy the highlighted library theme.
    pub(super) fn copy_library_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(selected) = self.library.selected.clone() else {
            return;
        };
        self.open_duplicate_dialog(selected, true, window, cx);
    }
}
