//! Opening a settings search result on the page that owns it.
//!
//! A page result focuses the search field, so the next keystroke edits the
//! query; a setting result focuses the control that edits it.

use gpui_kit::{App, Context, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::cursor_animation::{
    CURSOR_BLINK, CURSOR_SMOOTH_ANIMATION, CURSOR_TRAIL,
};
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::settings::search::SettingsSearchResult;

use super::SettingsPage;
use super::search;
use super::tabs::{AppearanceSection, SettingsSection, SettingsTab};
use crate::locale::Locale;

impl SettingsPage {
    pub(super) fn open_active_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(result) = self.results(cx).get(self.active_index).cloned() else {
            return;
        };
        self.open_result(result, window, cx);
    }

    /// Opens one search result: the query ends, its page is shown, and a
    /// setting row gives the page's editor focus while a page row keeps focus
    /// in the search field.
    pub(super) fn open_result(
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
                SettingsTab::ProfileGroups => {
                    // The page renders its own section inside the shared
                    // scroll area, so focusing its root and returning to the
                    // top is all a search result can do here.
                    if let Some(setting) = &self.profile_groups {
                        let focus = setting.read(cx).focus.clone();
                        focus.focus(window, cx);
                    }
                    self.content_scroll.set_offset(Default::default());
                }
                SettingsTab::Proxies => {
                    // The proxies page paints inside the shared scroll area
                    // and has no focusable root of its own, so the result
                    // returns to the top and leaves the query field focused.
                    self.content_scroll.set_offset(Default::default());
                }
                SettingsTab::Appearance => {
                    let focused = self.tab_appearance.update(cx, |setting, cx| {
                        setting.focus_search_result(&result.title, window, cx)
                    });
                    if focused {
                        self.scroll_to_appearance_section(AppearanceSection::Tabs, cx);
                    } else if result.title
                        == search::text(self.locale.read(cx), keys::THEME_FOLLOW_SYSTEM)
                    {
                        self.theme_setting.update(cx, |setting, cx| {
                            setting.focus_follow(window, cx);
                        });
                        self.scroll_to_appearance_section(AppearanceSection::Theme, cx);
                    } else {
                        match appearance_section(self.locale.read(cx), &result.title) {
                            AppearanceSection::Theme => {
                                self.theme_setting.update(cx, |setting, cx| {
                                    setting.focus_theme(window, cx);
                                });
                            }
                            // The window and pane rows have no focus handle of
                            // their own, so the result scrolls to its section
                            // instead of landing on the theme picker.
                            section => self.scroll_to_appearance_section(section, cx),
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
                    } else if self.is_cursor_title(&result.title, cx) {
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
                SettingsTab::Logging => {
                    self.focus_logging_search_result(&result.title, window, cx);
                }
                SettingsTab::DataMigration => {
                    self.focus_data_migration(window, cx);
                }
                SettingsTab::Security => {
                    self.focus_security(window, cx);
                }
                SettingsTab::Mcp => {
                    self.focus_mcp_search_result(&result.title, window, cx);
                    self.content_scroll.set_offset(Default::default());
                }
                SettingsTab::General | SettingsTab::Updates => {
                    self.focus_named_result(tab, &result.title, window, cx);
                }
            }
        }
        cx.notify();
    }

    /// Focuses the settings control one page's search result names.
    ///
    /// The General and Updates pages both own a list of labelled controls and
    /// report whether one matched, so the result opens on the control itself.
    fn focus_named_result(
        &mut self,
        tab: SettingsTab,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match tab {
            SettingsTab::General => {
                self.general.update(cx, |setting, cx| {
                    setting.focus_search_result(title, window, cx);
                });
            }
            _ => {
                self.focus_updates_search_result(title, window, cx);
            }
        }
    }

    /// Whether a search result names a control in the cursor section.
    fn is_cursor_title(&self, title: &str, cx: &App) -> bool {
        [
            keys::FONT_SETTINGS_CURSOR_STYLE,
            CURSOR_BLINK,
            CURSOR_SMOOTH_ANIMATION,
            CURSOR_TRAIL,
        ]
        .iter()
        .any(|key| title == search::text(self.locale.read(cx), *key))
    }

    /// Scrolls a section to the top using the shared section order, never a
    /// literal child index.
    fn scroll_to_section(&self, section: SettingsSection) {
        self.content_scroll.scroll_to_top_of_item(section.index());
    }

    /// Scrolls an Appearance section to the top using the shared order.
    ///
    /// The theme library replaces the sections below the theme, so a result
    /// for one of them cannot scroll to a child that is not rendered.
    fn scroll_to_appearance_section(&self, section: AppearanceSection, cx: &App) {
        if self.theme_setting.read(cx).library_open() && section != AppearanceSection::Theme {
            return;
        }
        self.content_scroll.scroll_to_top_of_item(section.index());
    }
}

/// The Appearance section a result title belongs to.
///
/// The theme and window groups have no focusable control of their own, so a
/// title that no editor claims is mapped to the section it renders in.
fn appearance_section(locale: &Locale, title: &str) -> AppearanceSection {
    const WINDOW_TITLES: [TranslationKey; 10] = [
        keys::window_appearance::INTERFACE,
        keys::window_appearance::INTERFACE_SCALE,
        keys::window_appearance::UI_STYLE,
        keys::window_appearance::UI_ISLAND_GAP,
        keys::window_appearance::WINDOW,
        keys::window_appearance::WINDOW_BLUR,
        keys::window_appearance::WINDOW_BLUR_MATERIAL,
        keys::window_appearance::WINDOW_BLUR_RADIUS,
        keys::window_appearance::WINDOW_OPACITY,
        keys::window_appearance::WINDOW_BLUR_CELLS,
    ];
    const PANE_TITLES: [TranslationKey; 4] = [
        keys::window_appearance::PANES,
        keys::window_appearance::PANE_HEADERS,
        keys::window_appearance::DIM_INACTIVE_PANES,
        keys::LAYOUT_TEMPLATES_SAVED,
    ];
    let named =
        |titles: &[TranslationKey]| titles.iter().any(|key| search::text(locale, *key) == title);
    if named(&WINDOW_TITLES) {
        AppearanceSection::Window
    } else if named(&PANE_TITLES) {
        AppearanceSection::Panes
    } else {
        AppearanceSection::Theme
    }
}
