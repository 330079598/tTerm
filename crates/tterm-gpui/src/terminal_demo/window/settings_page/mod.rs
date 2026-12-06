//! The singleton settings tab.
//!
//! Settings is a page tab beside the workspace tabs. Opening it hides the
//! visible panes but keeps every tab, split and session alive, so closing it
//! returns to the exact pane that had focus. The page only lists settings the
//! native client actually implements; unimplemented sections stay out rather
//! than appearing as dead entries.

mod appearance;
mod connection;
mod data_migration;
mod highlight;
mod keymap;
mod notifications;
mod proxies;
mod route;
mod search;
mod security;
mod shell;
mod sidebar;
pub(super) mod tabs;
#[cfg(test)]
mod test_access;
mod theme;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, Subscription, Window};
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::i18n::keys;
use tterm_core::settings::search::SettingsSearchResult;
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::theme::Theme;

use std::sync::Arc;

use tterm_core::services::AppServices;

use self::tabs::{SettingsSection, SettingsTab};
use crate::appearance_setting::{AppearancePageSubmit, AppearanceSetting};
use crate::clipboard_setting::ClipboardSetting;
use crate::command_marks_setting::CommandMarksSetting;
use crate::config_state::ConfigState;
use crate::connection_setting::ConnectionSetting;
use crate::data_migration_setting::DataMigrationSetting;
use crate::font_setting::{FontPageSubmit, FontSetting};
use crate::general_setting::GeneralSetting;
use crate::highlight_setting::HighlightSetting;
use crate::keymap_setting::KeymapSetting;
use crate::local_shells_setting::LocalShellsSetting;
use crate::locale::Locale;
use crate::notification_setting::NotificationSetting;
use crate::pane_appearance_setting::PaneAppearanceSetting;
use crate::proxy_setting::ProxySetting;
use crate::scrollback_setting::{ScrollbackPageSubmit, ScrollbackSetting};
use crate::security_setting::SecuritySetting;
use crate::tab_appearance_setting::TabAppearanceSetting;
use crate::theme_setting::ThemeSetting;
use crate::window_appearance_setting::WindowAppearanceSetting;

pub(super) const SETTINGS_PAGE_ID: &str = "settings-page";
pub(super) const SETTINGS_OPEN_BUTTON_ID: &str = "settings-page-open";
pub(super) const SETTINGS_TAB_ID: &str = "settings-page-tab";
pub(super) const SETTINGS_CLOSE_BUTTON_ID: &str = "settings-page-close";
pub(super) const SETTINGS_HEADER_ID: &str = "settings-header";
pub(super) const SETTINGS_TITLE_ID: &str = "settings-title";
pub(super) const SETTINGS_SIDEBAR_ID: &str = "settings-sidebar";
pub(super) const SETTINGS_TAB_CONNECTION_ID: &str = "settings-tab-connection";
pub(super) const SETTINGS_TAB_PROXIES_ID: &str = "settings-tab-proxies";
pub(super) const SETTINGS_TAB_APPEARANCE_ID: &str = "settings-tab-appearance";
pub(super) const SETTINGS_TAB_TERMINAL_ID: &str = "settings-tab-terminal";
pub(super) const SETTINGS_TAB_LOCAL_SHELLS_ID: &str = "settings-tab-local-shells";
pub(super) const SETTINGS_TAB_HIGHLIGHT_ID: &str = "settings-tab-highlight";
pub(super) const SETTINGS_TAB_NOTIFICATIONS_ID: &str = "settings-tab-notifications";
pub(super) const SETTINGS_TAB_KEYMAP_ID: &str = "settings-tab-keymap";
pub(super) const SETTINGS_TAB_DATA_MIGRATION_ID: &str = "settings-tab-data-migration";
pub(super) const SETTINGS_TAB_SECURITY_ID: &str = "settings-tab-security";
pub(super) const SETTINGS_TAB_GENERAL_ID: &str = "settings-tab-general";
pub(super) const SETTINGS_PANEL_ID: &str = "settings-panel";
pub(super) const SETTINGS_SEARCH_FIELD_ID: &str = "settings-search-field";
pub(super) const SETTINGS_SEARCH_CLEAR_ID: &str = "settings-search-clear";
pub(super) const SETTINGS_SEARCH_RESULTS_ID: &str = "settings-search-results";
pub(super) const SETTINGS_SEARCH_COUNT_ID: &str = "settings-search-count";
pub(super) const SETTINGS_SEARCH_EMPTY_ID: &str = "settings-search-empty";
pub(super) const SETTINGS_SEARCH_RESULT_0_ID: &str = "settings-search-result-0";
pub(super) const SETTINGS_SAVE_ID: &str = "settings-save";
pub(super) const SETTINGS_SAVE_ERROR_ID: &str = "settings-save-error";
pub(super) const SETTINGS_SAVE_CONFIRMATION_ID: &str = "settings-save-confirmation";
/// The scrollback section and its field, shared with the route tests.
#[cfg(test)]
pub(super) const SETTINGS_SCROLLBACK_SECTION_ID: &str = "settings-scrollback-lines";
#[cfg(test)]
pub(super) const SETTINGS_SCROLLBACK_INPUT_ID: &str = "settings-scrollback-input";
#[cfg(test)]
pub(super) const SETTINGS_SCROLLBACK_ERROR_ID: &str = "settings-scrollback-error";

/// The settings page entity. It owns the live search and delegates each
/// implemented page to its own setting editor.
pub(super) struct SettingsPage {
    locale: Entity<Locale>,
    theme: Theme,
    /// The live configuration, read for the interface scale and written by the
    /// page editors through their own save paths.
    config: Entity<ConfigState>,
    scrollback: Entity<ScrollbackSetting>,
    font: Entity<FontSetting>,
    theme_setting: Entity<ThemeSetting>,
    window_appearance: Entity<WindowAppearanceSetting>,
    tab_appearance: Entity<TabAppearanceSetting>,
    pane_appearance: Entity<PaneAppearanceSetting>,
    appearance: Entity<AppearanceSetting>,
    clipboard: Entity<ClipboardSetting>,
    command_marks: Entity<CommandMarksSetting>,
    local_shells: Entity<LocalShellsSetting>,
    highlight: Entity<HighlightSetting>,
    notification: Entity<NotificationSetting>,
    keymap: Entity<KeymapSetting>,
    general: Entity<GeneralSetting>,
    connection: Entity<ConnectionSetting>,
    proxies: Option<Entity<ProxySetting>>,
    data_migration: Option<Entity<DataMigrationSetting>>,
    security: Option<Entity<SecuritySetting>>,
    search_input: Option<Entity<InputState>>,
    /// One focus stop per implemented tab, in sidebar order.
    tab_focus: [FocusHandle; 11],
    _search_events: Option<Subscription>,
    _search_observer: Option<Subscription>,
    query: String,
    active_index: usize,
    active_tab: SettingsTab,
    content_scroll: gpui_kit::ScrollHandle,
    open: bool,
    page_saving: bool,
    page_saved: bool,
    page_error: Option<String>,
    _locale_observer: Option<Subscription>,
    _font_submit: Option<Subscription>,
    _scrollback_submit: Option<Subscription>,
    _appearance_submit: Option<Subscription>,
}

impl SettingsPage {
    #[cfg(any(test, all(debug_assertions, feature = "automation")))]
    pub(super) fn set_font_system_fonts(&self, fonts: Vec<String>, cx: &mut App) {
        self.font
            .update(cx, |setting, _| setting.set_system_fonts(fonts));
    }

    pub(super) fn new(
        locale: Entity<Locale>,
        theme: Theme,
        terminal_palette: TerminalPalette,
        scrollback: Entity<ScrollbackSetting>,
        local_shells: Entity<LocalShellsSetting>,
        services: Option<Arc<AppServices>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = scrollback.read(cx).config_entity();
        let font = cx.new(|cx| FontSetting::new(config.clone(), locale.clone(), theme, cx));
        let theme_setting =
            cx.new(|cx| ThemeSetting::new(config.clone(), locale.clone(), theme, cx));
        let window_appearance =
            cx.new(|cx| WindowAppearanceSetting::new(config.clone(), locale.clone(), theme, cx));
        let tab_appearance =
            cx.new(|cx| TabAppearanceSetting::new(config.clone(), locale.clone(), theme, cx));
        let pane_appearance =
            cx.new(|cx| PaneAppearanceSetting::new(config.clone(), locale.clone(), theme, cx));
        let appearance =
            cx.new(|cx| AppearanceSetting::new(config.clone(), locale.clone(), theme, cx));
        let clipboard =
            cx.new(|cx| ClipboardSetting::new(config.clone(), locale.clone(), theme, cx));
        let command_marks =
            cx.new(|cx| CommandMarksSetting::new(config.clone(), locale.clone(), theme, cx));
        let general = cx.new(|cx| {
            GeneralSetting::new(config.clone(), locale.clone(), theme, services.clone(), cx)
        });
        let connection =
            cx.new(|cx| ConnectionSetting::new(config.clone(), locale.clone(), theme, cx));
        let highlight = cx.new(|cx| {
            HighlightSetting::new(config.clone(), locale.clone(), theme, terminal_palette, cx)
        });
        let keymap = cx.new(|cx| KeymapSetting::new(config.clone(), locale.clone(), theme, cx));
        let notification = cx.new(|cx| {
            NotificationSetting::new(config.clone(), locale.clone(), theme, services.clone(), cx)
        });
        let proxies = services.as_ref().map(|services| {
            cx.new(|cx| {
                ProxySetting::new(
                    Arc::clone(services),
                    config.clone(),
                    locale.clone(),
                    theme,
                    cx,
                )
            })
        });
        let data_migration = services.as_ref().map(|services| {
            cx.new(|cx| DataMigrationSetting::new(Arc::clone(services), locale.clone(), theme, cx))
        });
        let security = services.map(|services| {
            cx.new(|cx| SecuritySetting::new(services, config.clone(), locale.clone(), theme, cx))
        });
        cx.observe(&scrollback, |_, _, cx| cx.notify()).detach();
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&font, |_, _, cx| cx.notify()).detach();
        cx.observe(&theme_setting, |_, _, cx| cx.notify()).detach();
        cx.observe(&window_appearance, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&tab_appearance, |_, _, cx| cx.notify()).detach();
        cx.observe(&pane_appearance, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&appearance, |_, _, cx| cx.notify()).detach();
        cx.observe(&clipboard, |_, _, cx| cx.notify()).detach();
        cx.observe(&command_marks, |_, _, cx| cx.notify()).detach();
        cx.observe(&general, |_, _, cx| cx.notify()).detach();
        cx.observe(&connection, |_, _, cx| cx.notify()).detach();
        if let Some(proxies) = &proxies {
            cx.observe(proxies, |_, _, cx| cx.notify()).detach();
        }
        if let Some(data_migration) = &data_migration {
            cx.observe(data_migration, |_, _, cx| cx.notify()).detach();
        }
        if let Some(security) = &security {
            cx.observe(security, |_, _, cx| cx.notify()).detach();
        }
        let content_scroll = gpui_kit::ScrollHandle::new();
        cx.observe(&local_shells, |_, _, cx| cx.notify()).detach();
        cx.observe(&highlight, |_, _, cx| cx.notify()).detach();
        cx.observe(&keymap, |_, _, cx| cx.notify()).detach();
        cx.observe(&notification, |_, _, cx| cx.notify()).detach();
        Self {
            locale,
            theme,
            config,
            scrollback,
            font,
            theme_setting,
            window_appearance,
            tab_appearance,
            pane_appearance,
            appearance,
            clipboard,
            command_marks,
            local_shells,
            highlight,
            notification,
            keymap,
            general,
            connection,
            proxies,
            data_migration,
            security,
            search_input: None,
            tab_focus: [
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
                cx.focus_handle(),
            ],
            _search_events: None,
            _search_observer: None,
            query: String::new(),
            active_index: 0,
            active_tab: SettingsTab::Terminal,
            content_scroll,
            open: false,
            page_saving: false,
            page_saved: false,
            page_error: None,
            _locale_observer: None,
            _font_submit: None,
            _scrollback_submit: None,
            _appearance_submit: None,
        }
    }

    /// Whether the Terminal page's font picker has loaded its fonts.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(super) fn capture_fonts_loaded(&self, cx: &App) -> bool {
        self.font.read(cx).capture_fonts_loaded()
    }

    /// Clears the settings search first, then closes the theme library. Both
    /// happen before the route handles Escape, so a later Escape can leave the
    /// page. Returns whether it changed anything.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.query.is_empty() {
            if self.dismiss_security_dialog(window, cx) {
                return true;
            }
            if self.dismiss_proxies_dialog(window, cx) {
                return true;
            }
            if self.theme_setting.read(cx).library_open() {
                return self
                    .theme_setting
                    .update(cx, |setting, cx| setting.cancel_library(window, cx));
            }
            return false;
        }
        self.query.clear();
        self.active_index = 0;
        if let Some(field) = &self.search_input {
            field.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
        true
    }

    /// Renders the page body. The title bar stays mounted above it.
    pub(super) fn render_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        shell::page(self, window, cx)
    }

    fn ensure_locale_observer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._locale_observer.is_some() {
            return;
        }
        let observer = cx.observe_in(&self.locale, window, |this, _, window, cx| {
            this.refresh_placeholders(window, cx);
            cx.notify();
        });
        self._locale_observer = Some(observer);
    }

    fn ensure_page_submit_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._font_submit.is_none() {
            let font = self.font.clone();
            self._font_submit = Some(cx.subscribe_in(
                &font,
                window,
                |this, _, _: &FontPageSubmit, window, cx| this.submit_page(window, cx),
            ));
        }
        if self._scrollback_submit.is_none() {
            let scrollback = self.scrollback.clone();
            self._scrollback_submit = Some(cx.subscribe_in(
                &scrollback,
                window,
                |this, _, _: &ScrollbackPageSubmit, window, cx| this.submit_page(window, cx),
            ));
        }
        if self._appearance_submit.is_none() {
            let appearance = self.appearance.clone();
            self._appearance_submit = Some(cx.subscribe_in(
                &appearance,
                window,
                |this, _, _: &AppearancePageSubmit, window, cx| this.submit_page(window, cx),
            ));
        }
    }

    /// Saves every Terminal draft as one configuration edit.
    ///
    /// Both editors validate before the write starts, so an invalid font or
    /// scrollback field keeps every draft and no field is written on its own.
    /// While the write is in flight the Save button is disabled and the route
    /// refuses to close.
    pub(super) fn submit_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.page_saving {
            return;
        }
        // A new attempt replaces the previous outcome before validation, so a
        // stale write error cannot sit beside a draft the user has changed.
        self.page_saved = false;
        self.page_error = None;
        let Some((family, size, line_height, letter_spacing)) = self
            .font
            .update(cx, |font, cx| font.page_values(window, cx))
        else {
            return;
        };
        let Some(scrollback_lines) = self
            .scrollback
            .update(cx, |scrollback, cx| scrollback.page_value(window, cx))
        else {
            return;
        };
        let Some((cursor_style, padding_left, padding_right, padding_bottom)) = self
            .appearance
            .update(cx, |appearance, cx| appearance.page_values(window, cx))
        else {
            return;
        };
        let clipboard = self
            .clipboard
            .update(cx, |clipboard, cx| clipboard.page_values(cx));
        let command_marks = self
            .command_marks
            .update(cx, |setting, cx| setting.page_values(cx));
        self.page_saving = true;
        self.page_saved = false;
        self.page_error = None;
        cx.notify();
        let settings = TerminalPageSettings {
            family,
            size,
            line_height,
            letter_spacing,
            scrollback_lines,
            cursor_style,
            padding_left,
            padding_right,
            padding_bottom,
            confirm_multiline_paste: clipboard.confirm_multiline_paste,
            copy_on_select: clipboard.copy_on_select,
            right_click_paste: clipboard.right_click_paste,
            osc52_clipboard_write: clipboard.osc52_clipboard_write,
            mac_option_is_meta: clipboard.mac_option_is_meta,
            command_marks: command_marks.command_marks,
            local_unix_shell_integration: command_marks.local_unix_shell_integration,
        };
        let config = self.config.clone();
        let task = config.update(cx, |config, cx| config.save_terminal_page(settings, cx));
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| this.finish_page_save(result, window, cx));
            });
        })
        .detach();
    }

    fn finish_page_save(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_saving = false;
        self.page_saved = result.is_ok();
        self.page_error = result.as_ref().err().cloned();
        self.font.update(cx, |font, cx| {
            font.page_save_result(result.clone(), window, cx)
        });
        self.appearance.update(cx, |appearance, cx| {
            appearance.page_save_result(result.clone(), window, cx)
        });
        self.clipboard.update(cx, |clipboard, cx| {
            clipboard.page_save_result(result.clone(), cx)
        });
        self.command_marks.update(cx, |setting, cx| {
            setting.page_save_result(result.clone(), cx)
        });
        self.scrollback.update(cx, |scrollback, cx| {
            scrollback.page_save_result(result, window, cx)
        });
        cx.notify();
    }

    fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.search_input {
            let placeholder = search::text(self.locale.read(cx), keys::SETTINGS_SEARCH_PLACEHOLDER);
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
        self.scrollback.update(cx, |setting, cx| {
            setting.refresh_placeholder(window, cx);
        });
        self.font.update(cx, |setting, cx| {
            setting.refresh_placeholders(window, cx);
        });
        self.local_shells.update(cx, |setting, cx| {
            setting.refresh_placeholders(window, cx);
        });
    }

    fn ensure_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(field) = &self.search_input {
            return field.clone();
        }
        let placeholder = search::text(self.locale.read(cx), keys::SETTINGS_SEARCH_PLACEHOLDER);
        let field = cx.new(|cx| InputState::new(window, cx));
        field.update(cx, |state, cx| {
            state.set_placeholder(placeholder, window, cx);
        });
        let events = cx.subscribe_in(&field, window, |this, field, event, _window, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = field.read(cx).value().to_string();
                this.active_index = 0;
                cx.notify();
            }
        });
        let observer = cx.observe(&field, |_, _, cx| cx.notify());
        self._search_events = Some(events);
        self._search_observer = Some(observer);
        self.search_input = Some(field.clone());
        field
    }

    fn results(&self, cx: &App) -> Vec<SettingsSearchResult> {
        search::results(self.locale.read(cx), &self.query)
    }

    fn has_query(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn move_selection(&mut self, forward: bool, cx: &App) {
        let count = self.results(cx).len();
        if count == 0 {
            return;
        }
        self.active_index = if forward {
            (self.active_index + 1) % count
        } else {
            (self.active_index + count - 1) % count
        };
    }

    fn open_active_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.results(cx).get(self.active_index).cloned() else {
            return;
        };
        self.open_result(result, window, cx);
    }

    /// Opens one search result: the query ends, its page is shown, and a
    /// setting row gives the page's editor focus while a page row keeps focus
    /// in the search field.
    fn open_result(
        &mut self,
        result: SettingsSearchResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = SettingsTab::from_value(&result.tab) else {
            return;
        };
        self.activate_tab(tab, window, cx);
        self.content_scroll.set_offset(Default::default());
        self.query.clear();
        self.active_index = 0;
        if let Some(field) = &self.search_input {
            field.update(cx, |state, cx| state.set_value("", window, cx));
            if result.is_page {
                field.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        if !result.is_page {
            match tab {
                SettingsTab::Connection => {
                    let section = self.focus_connection_search_result(&result.title, window, cx);
                    if let Some(index) = section {
                        self.content_scroll.scroll_to_top_of_item(index);
                    }
                }
                SettingsTab::Proxies => {}
                SettingsTab::Appearance => {
                    let focused = self.tab_appearance.update(cx, |setting, cx| {
                        setting.focus_search_result(&result.title, window, cx)
                    });
                    if !focused {
                        if result.title
                            == search::text(self.locale.read(cx), keys::THEME_FOLLOW_SYSTEM)
                        {
                            self.theme_setting.update(cx, |setting, cx| {
                                setting.focus_follow(window, cx);
                            });
                        } else {
                            self.theme_setting.update(cx, |setting, cx| {
                                setting.focus_theme(window, cx);
                            });
                        }
                    }
                }
                SettingsTab::Terminal => {
                    if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_FONT_SIZE)
                    {
                        self.font.update(cx, |setting, cx| {
                            setting.focus_size(window, cx);
                        });
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_LINE_HEIGHT)
                    {
                        self.font.update(cx, |setting, cx| {
                            setting.focus_line_height(window, cx);
                        });
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_LETTER_SPACING)
                    {
                        self.font.update(cx, |setting, cx| {
                            setting.focus_letter_spacing(window, cx);
                        });
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_FONT_FAMILY)
                        || result.title
                            == search::text(
                                self.locale.read(cx),
                                keys::FONT_SETTINGS_TEXT_RENDERING,
                            )
                    {
                        self.font.update(cx, |setting, cx| {
                            setting.focus_family(window, cx);
                        });
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_CURSOR_STYLE)
                    {
                        self.appearance.update(cx, |setting, cx| {
                            setting.focus_cursor(window, cx);
                        });
                        self.scroll_to_section(SettingsSection::Cursor);
                    } else if self.command_marks.update(cx, |setting, cx| {
                        setting.focus_search_result(&result.title, window, cx)
                    }) {
                        self.scroll_to_section(SettingsSection::CommandMarks);
                    } else if self.clipboard.update(cx, |editor, cx| {
                        editor.focus_search_result(&result.title, window, cx)
                    }) {
                        self.scroll_to_section(SettingsSection::Clipboard);
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_TERMINAL_PADDING)
                    {
                        self.appearance.update(cx, |setting, cx| {
                            setting.focus_padding_left(window, cx);
                        });
                        self.scroll_to_section(SettingsSection::Padding);
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::FONT_SETTINGS_PREVIEW)
                    {
                        self.scroll_to_section(SettingsSection::Preview);
                    } else {
                        self.scroll_to_section(SettingsSection::Scrollback);
                        self.scrollback.update(cx, |setting, cx| {
                            setting.focus_page_input(window, cx);
                        });
                    }
                }
                SettingsTab::LocalShells => {
                    self.local_shells.update(cx, |setting, cx| {
                        setting.focus_page_input(window, cx);
                    });
                }
                SettingsTab::Highlight => {
                    self.focus_highlight_search_result(&result.title, window, cx);
                }
                SettingsTab::Notifications => {
                    self.focus_notifications_search_result(&result.title, window, cx);
                }
                SettingsTab::Keymap => {
                    self.focus_keymap_search_result(&result.title, window, cx);
                }
                SettingsTab::DataMigration => {
                    self.focus_data_migration(window, cx);
                }
                SettingsTab::Security => {
                    self.focus_security(window, cx);
                }
                SettingsTab::General => {
                    self.general.update(cx, |setting, cx| {
                        setting.focus_search_result(&result.title, window, cx);
                    });
                }
            }
        }
        cx.notify();
    }

    /// Scrolls a section to the top using the shared section order, never a
    /// literal child index.
    fn scroll_to_section(&self, section: SettingsSection) {
        self.content_scroll.scroll_to_top_of_item(section.index());
    }

    fn activate_tab(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.active_tab = tab;
        if tab == SettingsTab::Notifications {
            // The permission and the agents' configs change outside the page,
            // so every visit reads them again.
            self.open_notifications(cx);
        }
        if tab == SettingsTab::DataMigration {
            self.open_data_migration(window, cx);
        }
        if tab == SettingsTab::Proxies {
            self.open_proxies(window, cx);
        }
        if tab == SettingsTab::Security {
            self.open_security(window, cx);
        }
    }

    fn select_tab(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_tab(tab, window, cx);
        self.content_scroll.set_offset(Default::default());
        self.clear_search(window, cx);
        self.tab_focus[tab.index()].focus(window, cx);
        cx.notify();
    }

    /// The tab one step from `tab`, skipping proxies when this window has no
    /// proxy page, so arrow keys never land on a tab the sidebar omits.
    pub(super) fn next_tab(&self, tab: SettingsTab, forward: bool) -> SettingsTab {
        let next = tab.next(forward);
        if next == SettingsTab::Proxies && self.proxies.is_none() {
            return next.next(forward);
        }
        next
    }

    /// The first tab the sidebar actually shows.
    pub(super) fn first_tab(&self) -> SettingsTab {
        SettingsTab::Connection
    }

    /// The focus stop for one sidebar tab.
    pub(super) fn tab_focus(&self, tab: SettingsTab) -> FocusHandle {
        self.tab_focus[tab.index()].clone()
    }

    fn search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" if self.has_query() => {
                window.prevent_default();
                cx.stop_propagation();
                self.clear_search(window, cx);
            }
            "down" => {
                window.prevent_default();
                cx.stop_propagation();
                self.move_selection(true, cx);
                cx.notify();
            }
            "up" => {
                window.prevent_default();
                cx.stop_propagation();
                self.move_selection(false, cx);
                cx.notify();
            }
            "enter" if self.has_query() => {
                window.prevent_default();
                cx.stop_propagation();
                self.open_active_result(window, cx);
            }
            "tab" => {
                // A single-line input shadows the root Tab binding, so the
                // page advances its own order here. It still has to leave the
                // field and eventually cycle back.
                window.prevent_default();
                cx.stop_propagation();
                if event.keystroke.modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
            }
            _ => {}
        }
    }
}
