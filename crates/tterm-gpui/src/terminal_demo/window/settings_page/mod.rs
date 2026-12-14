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
mod logging;
mod logging_route;
mod notifications;
mod profile_groups;
mod proxies;
mod results;
mod route;
mod search;
mod security;
mod shell;
mod sidebar;
pub(super) mod tabs;
#[cfg(test)]
mod test_access;
mod theme;
mod updates;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription, Window,
};
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::i18n::keys;
use tterm_core::settings::search::SettingsSearchResult;
use tterm_core::update_state::UpdateChannel;
use tterm_terminal::palette::TerminalPalette;
use tterm_ui::tokens::theme::Theme;

use std::sync::Arc;

use tterm_core::services::AppServices;

use self::tabs::SettingsTab;
use crate::appearance_setting::{AppearancePageSubmit, AppearanceSetting};
use crate::clipboard_setting::ClipboardSetting;
use crate::command_marks_setting::CommandMarksSetting;
use crate::config_state::ConfigState;
use crate::connection_setting::ConnectionSetting;
use crate::data_migration_setting::DataMigrationSetting;
use crate::font_setting::{FontPageSubmit, FontSetting};
use crate::general_setting::{GeneralSetting, GeneralSettingEvent};
use crate::highlight_setting::HighlightSetting;
use crate::keymap_setting::KeymapSetting;
use crate::local_shells_setting::LocalShellsSetting;
use crate::locale::Locale;
use crate::notification_setting::NotificationSetting;
use crate::pane_appearance_setting::PaneAppearanceSetting;
use crate::profile_groups_setting::{ProfileGroupsEvent, ProfileGroupsSetting};
use crate::proxy_setting::ProxySetting;
use crate::scrollback_setting::{ScrollbackPageSubmit, ScrollbackSetting};
use crate::security_setting::SecuritySetting;
use crate::tab_appearance_setting::TabAppearanceSetting;
use crate::theme_setting::{ThemeSetting, ThemeSettingEvent};
use crate::updates_setting::UpdatesSetting;
use crate::window_appearance_setting::WindowAppearanceSetting;

pub(super) const SETTINGS_PAGE_ID: &str = "settings-page";
pub(super) const SETTINGS_OPEN_BUTTON_ID: &str = "settings-page-open";
pub(super) const SETTINGS_TAB_ID: &str = "settings-page-tab";
pub(super) const SETTINGS_CLOSE_BUTTON_ID: &str = "settings-page-close";
pub(super) const SETTINGS_HEADER_ID: &str = "settings-header";
pub(super) const SETTINGS_TITLE_ID: &str = "settings-title";
pub(super) const SETTINGS_SIDEBAR_ID: &str = "settings-sidebar";
pub(super) const SETTINGS_TAB_PROFILE_GROUPS_ID: &str = "settings-tab-profile-groups";
pub(super) const SETTINGS_TAB_CONNECTION_ID: &str = "settings-tab-connection";
pub(super) const SETTINGS_TAB_PROXIES_ID: &str = "settings-tab-proxies";
pub(super) const SETTINGS_TAB_APPEARANCE_ID: &str = "settings-tab-appearance";
pub(super) const SETTINGS_TAB_TERMINAL_ID: &str = "settings-tab-terminal";
pub(super) const SETTINGS_TAB_LOCAL_SHELLS_ID: &str = "settings-tab-local-shells";
pub(super) const SETTINGS_TAB_HIGHLIGHT_ID: &str = "settings-tab-highlight";
pub(super) const SETTINGS_TAB_NOTIFICATIONS_ID: &str = "settings-tab-notifications";
pub(super) const SETTINGS_TAB_KEYMAP_ID: &str = "settings-tab-keymap";
pub(super) const SETTINGS_TAB_LOGGING_ID: &str = "settings-tab-logging";
pub(super) const SETTINGS_TAB_DATA_MIGRATION_ID: &str = "settings-tab-data-migration";
pub(super) const SETTINGS_TAB_SECURITY_ID: &str = "settings-tab-security";
pub(super) const SETTINGS_TAB_GENERAL_ID: &str = "settings-tab-general";
pub(super) const SETTINGS_TAB_UPDATES_ID: &str = "settings-tab-updates";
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

/// What the page asks the window that mounts it to do.
///
/// The page owns the editors but not the About dialog, the saved-profile picker
/// or the workspace tabs, so it forwards those requests instead of opening
/// them itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SettingsPageEvent {
    /// The General page's About row asks for the window's About dialog.
    OpenAbout,
    /// A groups row asks to open a saved SSH profile in a new tab.
    ConnectProfile(String),
    /// A groups row asks to edit a saved SSH profile.
    EditProfile(String),
    /// A page operation wants its message shown as a window toast.
    Toast {
        message: String,
        description: Option<String>,
        destructive: bool,
    },
    /// The Appearance page asks the system browser to open a URL.
    OpenUrl(String),
    /// The Logging page asks for the saved-log library.
    OpenLogLibrary,
    /// The Updates page asks the window's updater for a check.
    CheckForUpdates,
    /// The Updates page asks for the release a check found.
    DownloadAndInstallUpdate,
    /// The Updates page asks to install the release downloaded for a channel.
    InstallDownloadedUpdate(UpdateChannel),
    /// The Updates page asks to repeat the operation that failed.
    RetryUpdate,
    /// The Updates page asks for the relaunch that applies the new release.
    RequestAppRestart,
}

impl EventEmitter<SettingsPageEvent> for SettingsPage {}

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
    logging: Entity<logging::LoggingSetting>,
    general: Entity<GeneralSetting>,
    updates: Entity<UpdatesSetting>,
    connection: Entity<ConnectionSetting>,
    profile_groups: Option<Entity<ProfileGroupsSetting>>,
    proxies: Option<Entity<ProxySetting>>,
    data_migration: Option<Entity<DataMigrationSetting>>,
    security: Option<Entity<SecuritySetting>>,
    search_input: Option<Entity<InputState>>,
    /// One focus stop per implemented tab, in sidebar order.
    tab_focus: [FocusHandle; 14],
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
    /// The requests the General page, the groups page and the Appearance
    /// page raise for the window.
    _general_events: Option<Subscription>,
    _profile_groups_events: Option<Subscription>,
    _theme_events: Option<Subscription>,
    _logging_events: Option<Subscription>,
    _updates_events: Option<Subscription>,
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
        let updates = cx.new(|cx| UpdatesSetting::new(config.clone(), locale.clone(), theme, cx));
        let connection =
            cx.new(|cx| ConnectionSetting::new(config.clone(), locale.clone(), theme, cx));
        let highlight = cx.new(|cx| {
            HighlightSetting::new(config.clone(), locale.clone(), theme, terminal_palette, cx)
        });
        let keymap = cx.new(|cx| KeymapSetting::new(config.clone(), locale.clone(), theme, cx));
        let notification = cx.new(|cx| {
            NotificationSetting::new(config.clone(), locale.clone(), theme, services.clone(), cx)
        });
        let logging = cx.new(|cx| {
            logging::LoggingSetting::new(
                config.clone(),
                locale.clone(),
                theme,
                services.clone(),
                cx,
            )
        });
        let profile_groups = services.as_ref().map(|services| {
            cx.new(|cx| ProfileGroupsSetting::live(Arc::clone(services), locale.clone(), theme, cx))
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
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        cx.observe(&connection, |_, _, cx| cx.notify()).detach();
        if let Some(profile_groups) = &profile_groups {
            cx.observe(profile_groups, |_, _, cx| cx.notify()).detach();
        }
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
        cx.observe(&logging, |_, _, cx| cx.notify()).detach();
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
            logging,
            general,
            updates,
            connection,
            profile_groups,
            proxies,
            data_migration,
            security,
            search_input: None,
            tab_focus: std::array::from_fn(|_| cx.focus_handle()),
            _search_events: None,
            _search_observer: None,
            query: String::new(),
            active_index: 0,
            active_tab: SettingsTab::General,
            content_scroll,
            open: false,
            page_saving: false,
            page_saved: false,
            page_error: None,
            _locale_observer: None,
            _font_submit: None,
            _scrollback_submit: None,
            _appearance_submit: None,
            _general_events: None,
            _profile_groups_events: None,
            _theme_events: None,
            _logging_events: None,
            _updates_events: None,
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
            // The Clear Session confirmation sits above the page, so Escape
            // closes it before it can mean "leave settings".
            if self.general.update(cx, |setting, cx| {
                setting.dismiss_maintenance_dialog(window, cx)
            }) {
                return true;
            }
            if self.dismiss_profile_groups_dialog(window, cx) {
                return true;
            }
            if self.dismiss_security_dialog(window, cx) {
                return true;
            }
            if self.dismiss_proxies_dialog(window, cx) {
                return true;
            }
            if self.dismiss_theme_dialog(window, cx) {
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

    /// Subscribes the page to the requests its editors raise for the window.
    ///
    /// The events are re-emitted with the page as their source, so the window
    /// has one place to answer them and the editors stay unaware of it.
    fn ensure_window_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._general_events.is_none() {
            let general = self.general.clone();
            self._general_events = Some(cx.subscribe_in(
                &general,
                window,
                |_page, _, _: &GeneralSettingEvent, _window, cx| {
                    cx.emit(SettingsPageEvent::OpenAbout);
                },
            ));
        }
        if self._theme_events.is_none() {
            let theme_setting = self.theme_setting.clone();
            self._theme_events = Some(cx.subscribe_in(
                &theme_setting,
                window,
                |_page, _, event: &ThemeSettingEvent, _window, cx| {
                    cx.emit(match event {
                        ThemeSettingEvent::Toast {
                            title,
                            description,
                            destructive,
                        } => SettingsPageEvent::Toast {
                            message: title.clone(),
                            description: description.clone(),
                            destructive: *destructive,
                        },
                        ThemeSettingEvent::OpenUrl(url) => SettingsPageEvent::OpenUrl(url.clone()),
                    });
                },
            ));
        }
        self.ensure_logging_events(window, cx);
        self.ensure_updates_events(window, cx);
        let Some(profile_groups) = self.profile_groups.clone() else {
            return;
        };
        if self._profile_groups_events.is_none() {
            self._profile_groups_events = Some(cx.subscribe_in(
                &profile_groups,
                window,
                |_page, _, event: &ProfileGroupsEvent, _window, cx| {
                    cx.emit(match event {
                        ProfileGroupsEvent::ConnectProfile(id) => {
                            SettingsPageEvent::ConnectProfile(id.clone())
                        }
                        ProfileGroupsEvent::EditProfile(id) => {
                            SettingsPageEvent::EditProfile(id.clone())
                        }
                        ProfileGroupsEvent::Toast {
                            message,
                            destructive,
                        } => SettingsPageEvent::Toast {
                            message: message.clone(),
                            description: None,
                            destructive: *destructive,
                        },
                    });
                },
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

    pub(super) fn results(&self, cx: &App) -> Vec<SettingsSearchResult> {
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

    pub(super) fn activate_tab(
        &mut self,
        tab: SettingsTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_tab = tab;
        if tab == SettingsTab::ProfileGroups {
            self.open_profile_groups(window, cx);
        }
        if tab == SettingsTab::Notifications {
            // The permission and the agents' configs change outside the page,
            // so every visit reads them again.
            self.open_notifications(cx);
        }
        if tab == SettingsTab::Logging {
            // The manager's status changes outside the page, so every visit
            // reads it again.
            self.open_logging(cx);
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
        if tab == SettingsTab::Updates {
            self.open_updates(cx);
        }
    }

    fn select_tab(&mut self, tab: SettingsTab, window: &mut Window, cx: &mut Context<Self>) {
        self.activate_tab(tab, window, cx);
        self.content_scroll.set_offset(Default::default());
        self.clear_search(window, cx);
        self.tab_focus[tab.index()].focus(window, cx);
        cx.notify();
    }

    /// The tab one step from `tab`, skipping the optional pages this window
    /// does not have, so arrow keys never land on a tab the sidebar omits.
    pub(super) fn next_tab(&self, tab: SettingsTab, forward: bool) -> SettingsTab {
        let mut next = tab.next(forward);
        while !self.tab_available(next) && next != tab {
            next = next.next(forward);
        }
        next
    }

    /// Whether the sidebar lists `tab` in this window.
    fn tab_available(&self, tab: SettingsTab) -> bool {
        match tab {
            SettingsTab::ProfileGroups => self.profile_groups.is_some(),
            SettingsTab::Proxies => self.proxies.is_some(),
            _ => true,
        }
    }

    /// The first tab the sidebar actually shows.
    pub(super) fn first_tab(&self) -> SettingsTab {
        if self.profile_groups.is_some() {
            SettingsTab::ProfileGroups
        } else {
            SettingsTab::Connection
        }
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
