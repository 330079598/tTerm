//! The settings page tab: open, close and the title-bar entry.
//!
//! Opening the tab hides the visible panes but keeps every tab, split and
//! session alive, so closing it returns to the exact pane that had focus.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, MouseButton, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::icons::{SETTINGS, icon};
use tterm_ui::tokens::gpui::hsla;

use super::super::Prototype;
use super::tabs::SettingsTab;
use super::{SETTINGS_CLOSE_BUTTON_ID, SETTINGS_OPEN_BUTTON_ID, SETTINGS_TAB_ID, SettingsPage};
use crate::app_window::chrome::actions::action_button;

impl Prototype {
    /// Opens the settings tab, or refreshes it when it is already showing.
    pub(in super::super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_active_search(window, cx);
        if self.settings_open {
            self.ui
                .settings_page
                .update(cx, |page, cx| page.open(window, cx));
            return;
        }
        let resuming = self.settings_tab_open;
        if self.tunnel_page_is_open() {
            self.close_tunnel_page(window, cx);
        }
        self.picker = None;
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.dismiss(cx));
        let previous = self.visible_ids();
        for id in previous {
            if let Some(tab) = self.tabs.get(id) {
                tab.leave(cx);
            }
        }
        self.ui
            .settings_page
            .update(cx, |page, cx| page.open(window, cx));
        if resuming {
            self.ui
                .settings_page
                .update(cx, |page, cx| page.focus(window, cx));
        }
        self.settings_tab_open = true;
        self.settings_open = true;
        cx.notify();
    }

    /// Hides the settings page while keeping its tab and draft state.
    pub(in super::super) fn deactivate_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings_open {
            return true;
        }
        self.settings_open = false;
        self.refresh_panes(Vec::new(), window, cx);
        cx.notify();
        true
    }

    /// Closes the settings tab and restores the workspace's visible panes.
    ///
    /// Returns `false` while a settings write is in flight so the route does
    /// not discard a pending write.
    pub(in super::super) fn close_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.settings_tab_open {
            return true;
        }
        let closed = self
            .ui
            .settings_page
            .update(cx, |page, cx| page.close(window, cx));
        if !closed {
            return false;
        }
        let was_active = self.settings_open;
        self.settings_open = false;
        self.settings_tab_open = false;
        if was_active {
            self.refresh_panes(Vec::new(), window, cx);
        }
        cx.notify();
        true
    }

    /// Whether the settings tab exists, whether or not it is active.
    pub(in super::super) fn settings_tab_is_open(&self) -> bool {
        self.settings_tab_open
    }

    /// Whether the settings tab owns the window content.
    pub(in super::super) fn settings_is_open(&self) -> bool {
        self.settings_open
    }

    /// The title-bar entry that opens or focuses the settings tab.
    pub(in super::super) fn settings_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.settings_text(cx, keys::SETTINGS_OPEN);
        action_button(SETTINGS_OPEN_BUTTON_ID, label, SETTINGS, self.ui.theme)
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
    }

    /// Draws the singleton page as a tab beside the workspace tabs.
    pub(in crate::terminal_demo::window) fn settings_page_tab(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.ui.theme.colors;
        let active = self.settings_is_open();
        let label = self.settings_text(cx, keys::SETTINGS_TITLE);
        let group = "settings-page-tab-group";
        div()
            .id(SETTINGS_TAB_ID)
            .debug_selector(|| SETTINGS_TAB_ID.to_string())
            .group(group)
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .pl(px(9.0))
            .pr(px(7.0))
            .rounded(px(5.0))
            .min_w(px(112.0))
            .max_w(px(220.0))
            .cursor_pointer()
            .bg(hsla(
                if active {
                    colors.tab_active
                } else {
                    colors.tab_background
                },
                1.0,
            ))
            .when(!active, |tab| {
                tab.hover(|style| style.bg(hsla(colors.tab_hover, 1.0)))
            })
            .when(active, |tab| {
                tab.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(5.0))
                        .right(px(5.0))
                        .h(px(2.5))
                        .bg(hsla(colors.tab_active_border, 1.0)),
                )
            })
            .child(icon(SETTINGS, hsla(colors.foreground, 0.72), 13.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.0))
                    .child(label.clone()),
            )
            .child(self.settings_close_button(active, group, label, cx))
            .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
    }

    fn settings_close_button(
        &self,
        active: bool,
        group: &'static str,
        label: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let muted = self.ui.theme.colors.muted;
        div()
            .id(SETTINGS_CLOSE_BUTTON_ID)
            .debug_selector(|| SETTINGS_CLOSE_BUTTON_ID.to_string())
            .aria_label(label)
            .size(px(18.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .when(!active, |button| {
                button
                    .opacity(0.0)
                    .group_hover(group, |style| style.opacity(1.0))
            })
            .hover(move |style| style.bg(hsla(muted, 0.82)))
            .child("×")
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_settings(window, cx);
            }))
    }

    /// Renders the page content; the title bar and tab strip stay mounted above it.
    pub(in super::super) fn settings_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        self.ui
            .settings_page
            .update(cx, |page, cx| page.render_page(window, cx))
    }

    fn settings_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a settings label: {error}");
            key.as_str().to_string()
        })
    }
}

impl SettingsPage {
    /// Opens the route, rebuilds the search field for this window and focuses
    /// it the way the reference page does.
    pub(super) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            // Opening the same route again is a no-op: it must not discard a
            // draft or steal focus from the field the user is editing.
            return;
        }
        self.query.clear();
        self.active_index = 0;
        self.scrollback
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.font
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.theme_setting
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.appearance
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.clipboard
            .update(cx, |setting, cx| setting.open_page(cx));
        self.command_marks
            .update(cx, |setting, cx| setting.open_page(cx));
        self.local_shells
            .update(cx, |setting, cx| setting.open_page(cx));
        if self.active_tab == SettingsTab::DataMigration {
            self.open_data_migration(window, cx);
        }
        if self.active_tab == SettingsTab::Proxies {
            self.open_proxies(window, cx);
        }
        if self.active_tab == SettingsTab::Security {
            self.open_security(window, cx);
        }
        self.page_saving = false;
        self.page_saved = false;
        self.page_error = None;
        let field = self.ensure_search_input(window, cx);
        self.ensure_locale_observer(window, cx);
        self.ensure_page_submit_events(window, cx);
        field.update(cx, |state, cx| state.focus(window, cx));
        self.open = true;
        cx.notify();
    }

    /// Returns focus to an already-open page after its tab was hidden.
    pub(super) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.ensure_search_input(window, cx);
        field.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    /// Closes the route. Returns `false` while a settings write is in flight
    /// so the page is not discarded mid-save.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.page_saving
            || !self.scrollback.read(cx).can_close()
            || !self.font.read(cx).can_close()
            || !self.theme_setting.read(cx).can_close()
            || !self.appearance.read(cx).can_close()
            || !self.clipboard.read(cx).can_close()
            || !self.command_marks.read(cx).can_close()
            || !self.local_shells.read(cx).can_close()
            || !self.proxies_can_close(cx)
            || !self.data_migration_can_close(cx)
            || !self.security_can_close(cx)
        {
            return false;
        }
        let scrollback_closed = self
            .scrollback
            .update(cx, |setting, cx| setting.close_page(cx));
        let font_closed = self.font.update(cx, |setting, cx| setting.close_page(cx));
        let theme_closed = self
            .theme_setting
            .update(cx, |setting, cx| setting.close_page(cx));
        let appearance_closed = self
            .appearance
            .update(cx, |setting, cx| setting.close_page(cx));
        let clipboard_closed = self
            .clipboard
            .update(cx, |setting, cx| setting.close_page(cx));
        let command_marks_closed = self
            .command_marks
            .update(cx, |setting, cx| setting.close_page(cx));
        let local_shells_closed = self
            .local_shells
            .update(cx, |setting, cx| setting.close_page(cx));
        let proxies_closed = self.close_proxies(window, cx);
        let data_migration_closed = self.close_data_migration(window, cx);
        let security_closed = self.close_security(window, cx);
        if !scrollback_closed
            || !font_closed
            || !theme_closed
            || !appearance_closed
            || !clipboard_closed
            || !command_marks_closed
            || !local_shells_closed
            || !proxies_closed
            || !data_migration_closed
            || !security_closed
        {
            return false;
        }
        self.open = false;
        self.query.clear();
        self.active_index = 0;
        self._search_events = None;
        self._search_observer = None;
        self._locale_observer = None;
        self._font_submit = None;
        self._scrollback_submit = None;
        self._appearance_submit = None;
        self.search_input = None;
        self.page_saving = false;
        self.page_saved = false;
        self.page_error = None;
        cx.notify();
        true
    }
}
