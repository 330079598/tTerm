//! The settings page tab: open, close and the title-bar entry.
//!
//! Opening the tab hides the visible panes but keeps every tab, split and
//! session alive, so closing it returns to the exact pane that had focus.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, MouseButton, MouseDownEvent, Stateful, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_ui::components::icons::SETTINGS;

use super::tabs::SettingsTab;
use super::{SETTINGS_CLOSE_BUTTON_ID, SETTINGS_OPEN_BUTTON_ID, SETTINGS_TAB_ID, SettingsPage};
use crate::app::window::Prototype;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::tabs::tab_card::{self, CloseButtonSpec, PageTabSpec};
use crate::app::window::tabs::tab_context_menu::TabMenuTarget;
use crate::app_window::chrome::actions::action_button;

impl Prototype {
    /// Runs the settings shortcut: opens the tab, or flashes it when it
    /// already owns the window.
    pub(in crate::app::window) fn activate_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_front_tab(FrontTab::Settings, window, cx);
    }

    /// Opens the settings tab, or refreshes it when it is already showing.
    pub(in crate::app::window) fn open_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_active_search(window, cx);
        if self.settings_open {
            self.ui
                .settings_page
                .update(cx, |page, cx| page.open(window, cx));
            return;
        }
        self.clear_tab_flash();
        let resuming = self.settings_tab_open;
        let was_tunnel = self.hide_tunnel_page(cx);
        // The page takes the content area and the keyboard from an editor,
        // whose text and caret stay with its tab.
        self.deactivate_remote_editor(cx);
        self.picker = None;
        self.ui
            .template_ui
            .update(cx, |template_ui, cx| template_ui.dismiss(cx));
        if !was_tunnel {
            let previous = self.visible_ids();
            for id in previous {
                if let Some(tab) = self.tabs.get(id) {
                    tab.leave(window, cx);
                }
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
        // The panes stay mounted behind the page, so their monitors pause
        // without releasing their pooled sessions.
        self.sync_server_monitor_activity(cx);
        cx.notify();
    }

    /// Hides the settings page without re-entering workspace panes yet.
    ///
    /// Callers that immediately activate another tab or page use this so the
    /// previously active pane is not woken, resized and immediately torn down.
    pub(in crate::app::window) fn hide_settings_page(&mut self) -> bool {
        if !self.settings_open {
            return false;
        }
        self.settings_open = false;
        true
    }

    /// Hides the settings page while keeping its tab and draft state.
    pub(in crate::app::window) fn deactivate_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.hide_settings_page() {
            return true;
        }
        self.clear_tab_flash();
        self.refresh_panes(Vec::new(), window, cx);
        cx.notify();
        true
    }

    /// Closes the settings tab and restores the workspace's visible panes.
    ///
    /// Returns `false` while a settings write is in flight so the route does
    /// not discard a pending write.
    pub(in crate::app::window) fn close_settings(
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
            self.clear_tab_flash();
            self.refresh_panes(Vec::new(), window, cx);
        }
        self.sync_server_monitor_activity(cx);
        cx.notify();
        true
    }

    /// Whether the settings tab exists, whether or not it is active.
    pub(in crate::app::window) fn settings_tab_is_open(&self) -> bool {
        self.settings_tab_open
    }

    /// Whether the settings tab owns the window content.
    pub(in crate::app::window) fn settings_is_open(&self) -> bool {
        self.settings_open
    }

    /// The title-bar entry that opens or focuses the settings tab.
    pub(in crate::app::window) fn settings_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.settings_text(cx, keys::SETTINGS_OPEN);
        let hint = self.shortcut_hint(&label, KeymapActionId::SettingsOpen);
        action_button(SETTINGS_OPEN_BUTTON_ID, hint, SETTINGS, self.ui.theme)
            .on_click(cx.listener(|this, _, window, cx| this.activate_settings(window, cx)))
    }

    /// Draws the singleton page as a tab beside the workspace tabs.
    pub(in crate::app::window) fn settings_page_tab(
        &self,
        number: usize,
        width: Option<u16>,
        flash: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.settings_is_open();
        let tab_alpha = self.tab_alpha(cx);
        let label = self.settings_text(cx, keys::SETTINGS_TITLE);
        let close_label = self.settings_text(cx, keys::TAB_CLOSE);
        let group = "settings-page-tab-group";
        let close_button = tab_card::tab_close_button(
            CloseButtonSpec {
                id: SETTINGS_CLOSE_BUTTON_ID.into(),
                selector: SETTINGS_CLOSE_BUTTON_ID.to_string(),
                active,
                group: group.to_string(),
                label: close_label,
            },
            self.ui.theme,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.close_settings(window, cx);
        }));
        tab_card::page_tab_card(
            PageTabSpec {
                id: SETTINGS_TAB_ID,
                group,
                number,
                active,
                show_active_indicator: self.factory.config.read(cx).config().tab_active_indicator,
                style: tab_card::TabCardStyle::from_config(
                    &self.factory.config.read(cx).config().tab_style,
                ),
                width,
                icon_data: SETTINGS,
                label,
                close_button,
                flash,
            },
            self.ui.theme,
            tab_alpha,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.activate_front_tab(FrontTab::Settings, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open_tab_context_menu(
                    TabMenuTarget::Settings,
                    (event.position.x.as_f32(), event.position.y.as_f32()),
                    window,
                    cx,
                );
            }),
        )
    }

    /// Renders the page content; the title bar and tab strip stay mounted above it.
    pub(in crate::app::window) fn settings_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        self.ui
            .settings_page
            .update(cx, |page, cx| page.render_page(window, cx))
    }

    pub(in crate::app::window) fn settings_text(&self, cx: &App, key: TranslationKey) -> String {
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
        self.tab_appearance
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.appearance
            .update(cx, |setting, cx| setting.open_page(window, cx));
        self.clipboard
            .update(cx, |setting, cx| setting.open_page(cx));
        self.command_marks
            .update(cx, |setting, cx| setting.open_page(cx));
        self.local_shells
            .update(cx, |setting, cx| setting.open_page(cx));
        self.open_highlight(cx);
        self.open_keymap(cx);
        if self.active_tab == SettingsTab::Logging {
            self.open_logging(cx);
        }
        self.general.update(cx, |setting, cx| setting.open_page(cx));
        if self.active_tab == SettingsTab::Updates {
            self.open_updates(cx);
        }
        self.open_connection(cx);
        if self.active_tab == SettingsTab::ProfileGroups {
            self.open_profile_groups(window, cx);
        }
        if self.active_tab == SettingsTab::DataMigration {
            self.open_data_migration(window, cx);
        }
        if self.active_tab == SettingsTab::Proxies {
            self.open_proxies(window, cx);
        }
        if self.active_tab == SettingsTab::Security {
            self.open_security(window, cx);
        }
        if self.active_tab == SettingsTab::Mcp {
            self.open_mcp(window, cx);
        }
        self.page_saving = false;
        self.page_saved = false;
        self.page_error = None;
        let field = self.ensure_search_input(window, cx);
        self.ensure_locale_observer(window, cx);
        self.ensure_page_submit_events(window, cx);
        self.ensure_window_events(window, cx);
        field.update(cx, |state, cx| state.focus(window, cx));
        self.open = true;
        cx.notify();
    }

    /// Returns focus to an already-open page after its tab was hidden.
    pub(in crate::app::window) fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            || !self.theme_can_close(cx)
            || !self.tab_appearance.read(cx).can_close()
            || !self.appearance.read(cx).can_close()
            || !self.clipboard.read(cx).can_close()
            || !self.command_marks.read(cx).can_close()
            || !self.local_shells.read(cx).can_close()
            || !self.highlight_can_close(cx)
            || !self.notifications_can_close(cx)
            || !self.keymap_can_close(cx)
            || !self.logging_can_close(cx)
            || !self.general.read(cx).can_close(cx)
            || !self.updates_can_close(cx)
            || !self.connection_can_close(cx)
            || !self.profile_groups_can_close(cx)
            || !self.proxies_can_close(cx)
            || !self.data_migration_can_close(cx)
            || !self.security_can_close(cx)
            || !self.mcp_can_close(cx)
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
        let tab_appearance_closed = self
            .tab_appearance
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
        let general_closed = self
            .general
            .update(cx, |setting, cx| setting.close_page(cx));
        let updates_closed = self.close_updates(cx);
        let connection_closed = self.close_connection(cx);
        let highlight_closed = self.close_highlight(cx);
        let notifications_closed = self.close_notifications(cx);
        let keymap_closed = self.close_keymap(cx);
        let logging_closed = self.close_logging(cx);
        let profile_groups_closed = self.close_profile_groups(window, cx);
        let proxies_closed = self.close_proxies(window, cx);
        let data_migration_closed = self.close_data_migration(window, cx);
        let security_closed = self.close_security(window, cx);
        let mcp_closed = self.close_mcp(window, cx);
        if !scrollback_closed
            || !font_closed
            || !theme_closed
            || !tab_appearance_closed
            || !appearance_closed
            || !clipboard_closed
            || !command_marks_closed
            || !local_shells_closed
            || !connection_closed
            || !highlight_closed
            || !notifications_closed
            || !keymap_closed
            || !logging_closed
            || !general_closed
            || !updates_closed
            || !profile_groups_closed
            || !proxies_closed
            || !data_migration_closed
            || !security_closed
            || !mcp_closed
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
        self._general_events = None;
        self._profile_groups_events = None;
        self.search_input = None;
        self.page_saving = false;
        self.page_saved = false;
        self.page_error = None;
        cx.notify();
        true
    }
}
