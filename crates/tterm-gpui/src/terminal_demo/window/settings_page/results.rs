//! Opening a settings search result on the page that owns it.
//!
//! A page result focuses the search field, so the next keystroke edits the
//! query; a setting result focuses the control that edits it.

use gpui_kit::{Context, Window};
use tterm_core::i18n::keys;
use tterm_core::settings::search::SettingsSearchResult;

use super::SettingsPage;
use super::search;
use super::tabs::{SettingsSection, SettingsTab};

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
                SettingsTab::ProfileGroups => {}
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
}
