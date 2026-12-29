//! Test access to the settings page's drafts, focus and search results.

use super::tabs::SettingsTab;
use super::*;
use crate::settings::clipboard::ClipboardDraft;
use crate::settings::command_marks::CommandMarksDraft;
use crate::settings::general::GeneralSetting;
use crate::settings::mcp::McpSetting;
use crate::settings::notification::NotificationSetting;
use crate::settings::profile_groups::ProfileGroupsSetting;
use crate::settings::proxy::ProxySetting;
use crate::settings::security::SecuritySetting;
use tterm_core::config::theme_file::ThemeSettings;

impl SettingsPage {
    #[cfg(test)]
    pub(crate) fn active_tab(&self) -> SettingsTab {
        self.active_tab
    }

    /// The General page, for the maintenance and About route tests.
    #[cfg(test)]
    pub(crate) fn general_setting(&self) -> &Entity<GeneralSetting> {
        &self.general
    }

    /// Replaces the Notifications page's OS and agent backends with ones that
    /// touch nothing, so a route test never reads the machine's notifications
    /// or rewrites a real agent's config.
    #[cfg(test)]
    pub(crate) fn use_offline_notifications(&self, cx: &mut Context<Self>) {
        self.notification
            .update(cx, |setting, cx| setting.use_offline_backends(cx));
    }

    /// The Notifications page, for the route tests' own assertions.
    #[cfg(test)]
    pub(crate) fn notification_setting(&self) -> &Entity<NotificationSetting> {
        &self.notification
    }

    /// The Updates page, for the route tests' own assertions.
    #[cfg(test)]
    pub(crate) fn updates_setting(&self) -> &Entity<crate::settings::updates::UpdatesSetting> {
        &self.updates
    }

    #[cfg(test)]
    pub(crate) fn data_migration(&self) -> Option<&Entity<DataMigrationSetting>> {
        self.data_migration.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn profile_groups(&self) -> Option<&Entity<ProfileGroupsSetting>> {
        self.profile_groups.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn proxies(&self) -> Option<&Entity<ProxySetting>> {
        self.proxies.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn security(&self) -> Option<&Entity<SecuritySetting>> {
        self.security.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn mcp(&self) -> Option<&Entity<McpSetting>> {
        self.mcp.as_ref()
    }

    #[cfg(test)]
    pub(crate) fn local_shells_editor(&self, cx: &App) -> Option<(String, String, String)> {
        self.local_shells.read(cx).editor_values(cx)
    }

    #[cfg(test)]
    pub(crate) fn local_shells_error(&self, cx: &App) -> Option<String> {
        self.local_shells.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn local_shells_saving(&self, cx: &App) -> bool {
        self.local_shells.read(cx).is_saving()
    }

    #[cfg(test)]
    pub(crate) fn font_values(&self, cx: &App) -> (String, String) {
        let font = self.font.read(cx);
        (font.family(cx), font.size(cx))
    }

    #[cfg(test)]
    pub(crate) fn font_error(&self, cx: &App) -> Option<String> {
        self.font.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn font_saved(&self, cx: &App) -> bool {
        self.font.read(cx).saved()
    }

    #[cfg(test)]
    pub(crate) fn font_preview(&self, cx: &App) -> (String, u16) {
        let font = self.font.read(cx);
        (font.preview_family(cx), font.preview_size(cx))
    }

    #[cfg(test)]
    pub(crate) fn font_family_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.font.read(cx).family_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn font_size_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.font.read(cx).size_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn font_line_height_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.font.read(cx).line_height_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn font_letter_spacing_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.font.read(cx).letter_spacing_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn font_spacing_values(&self, cx: &App) -> (String, String) {
        let font = self.font.read(cx);
        (font.line_height(cx), font.letter_spacing(cx))
    }

    #[cfg(test)]
    pub(crate) fn font_family_placeholder(&self, cx: &App) -> String {
        self.font.read(cx).family_placeholder(cx)
    }

    #[cfg(test)]
    pub(crate) fn font_system_fonts(&self, cx: &App) -> Vec<String> {
        self.font.read(cx).system_fonts().to_vec()
    }

    #[cfg(test)]
    pub(crate) fn search_query(&self) -> &str {
        &self.query
    }

    #[cfg(test)]
    pub(crate) fn search_value(&self, cx: &App) -> String {
        self.search_input
            .as_ref()
            .map(|field| field.read(cx).value().to_string())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn search_placeholder(&self, cx: &App) -> String {
        self.search_input
            .as_ref()
            .map(|field| field.read(cx).presentation().placeholder().to_string())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn search_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.search_input
            .as_ref()
            .map(|field| field.read(cx).presentation().focus_handle().clone())
    }

    #[cfg(test)]
    pub(crate) fn scrollback_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.scrollback.read(cx).page_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn scrollback_placeholder(&self, cx: &App) -> String {
        self.scrollback.read(cx).page_placeholder(cx)
    }

    #[cfg(test)]
    pub(crate) fn search_result_count(&self, cx: &App) -> usize {
        self.results(cx).len()
    }

    #[cfg(test)]
    pub(crate) fn active_index(&self) -> usize {
        self.active_index
    }

    #[cfg(test)]
    pub(crate) fn page_saving(&self) -> bool {
        self.page_saving
    }

    #[cfg(test)]
    pub(crate) fn page_saved(&self) -> bool {
        self.page_saved
    }

    #[cfg(test)]
    pub(crate) fn page_error(&self) -> Option<&str> {
        self.page_error.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn scrollback_value(&self, cx: &App) -> String {
        self.scrollback.read(cx).value(cx)
    }

    #[cfg(test)]
    pub(crate) fn appearance_cursor(&self, cx: &App) -> String {
        self.appearance.read(cx).cursor_style().to_string()
    }

    #[cfg(test)]
    pub(crate) fn appearance_cursor_smooth_animation(&self, cx: &App) -> String {
        self.appearance
            .read(cx)
            .cursor_smooth_animation()
            .to_string()
    }

    #[cfg(test)]
    pub(crate) fn appearance_cursor_trail(&self, cx: &App) -> bool {
        self.appearance.read(cx).cursor_trail()
    }

    #[cfg(test)]
    pub(crate) fn appearance_cursor_blink(&self, cx: &App) -> bool {
        self.appearance.read(cx).cursor_blink()
    }

    #[cfg(test)]
    pub(crate) fn appearance_padding(&self, cx: &App) -> (String, String, String) {
        self.appearance.read(cx).padding_values(cx)
    }

    #[cfg(test)]
    pub(crate) fn appearance_error(&self, cx: &App) -> Option<String> {
        self.appearance.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn clipboard_values(&self, cx: &App) -> ClipboardDraft {
        self.clipboard.read(cx).values()
    }

    #[cfg(test)]
    pub(crate) fn clipboard_error(&self, cx: &App) -> Option<String> {
        self.clipboard.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn command_marks_values(&self, cx: &App) -> CommandMarksDraft {
        self.command_marks.read(cx).values()
    }

    #[cfg(test)]
    pub(crate) fn command_marks_error(&self, cx: &App) -> Option<String> {
        self.command_marks.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn appearance_cursor_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        Some(self.appearance.read(cx).cursor_focus())
    }

    #[cfg(test)]
    pub(crate) fn appearance_padding_left_focus(&self, cx: &App) -> Option<gpui_kit::FocusHandle> {
        self.appearance.read(cx).padding_left_focus(cx)
    }

    #[cfg(test)]
    pub(crate) fn empty_message(&self, cx: &App) -> String {
        search::empty_text(self.locale.read(cx), &self.query)
    }

    #[cfg(test)]
    pub(crate) fn result_titles(&self, cx: &App) -> Vec<String> {
        self.results(cx)
            .into_iter()
            .map(|result| result.title)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn theme_settings(&self, cx: &App) -> ThemeSettings {
        self.theme_setting.read(cx).draft().clone()
    }

    #[cfg(test)]
    pub(crate) fn theme(&self) -> Theme {
        self.theme
    }

    #[cfg(test)]
    pub(crate) fn theme_setting_theme(&self, cx: &App) -> Theme {
        self.theme_setting.read(cx).theme()
    }

    #[cfg(test)]
    pub(crate) fn theme_saving(&self, cx: &App) -> bool {
        self.theme_setting.read(cx).is_saving()
    }

    #[cfg(test)]
    pub(crate) fn theme_editor_open(&self, cx: &App) -> bool {
        self.theme_setting.read(cx).editor_open()
    }

    #[cfg(test)]
    pub(crate) fn theme_import_open(&self, cx: &App) -> bool {
        self.theme_setting.read(cx).import_open()
    }

    #[cfg(test)]
    pub(crate) fn theme_import(
        &self,
        cx: &App,
    ) -> Option<gpui_kit::Entity<crate::settings::theme::import_dialog::ThemeImportDialog>> {
        self.theme_setting.read(cx).import_entity()
    }

    #[cfg(test)]
    pub(crate) fn theme_editor(
        &self,
        cx: &App,
    ) -> Option<gpui_kit::Entity<crate::settings::theme::editor::ThemeEditor>> {
        self.theme_setting.read(cx).editor_entity()
    }

    #[cfg(test)]
    pub(crate) fn theme_error(&self, cx: &App) -> Option<String> {
        self.theme_setting.read(cx).error().map(str::to_string)
    }

    #[cfg(test)]
    pub(crate) fn theme_system_dark(&self, cx: &App) -> bool {
        self.theme_setting.read(cx).system_dark()
    }

    #[cfg(test)]
    pub(crate) fn theme_focus(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.theme_setting.read(cx).focus_handle()
    }

    #[cfg(test)]
    pub(crate) fn theme_follow_focus(&self, cx: &App) -> gpui_kit::FocusHandle {
        self.theme_setting.read(cx).follow_focus_handle()
    }

    #[cfg(test)]
    pub(crate) fn theme_library_open(&self, cx: &App) -> bool {
        self.theme_setting.read(cx).library_open()
    }

    #[cfg(test)]
    pub(crate) fn theme_library_query(&self, cx: &App) -> String {
        self.theme_setting.read(cx).library_query().to_string()
    }

    #[cfg(test)]
    pub(crate) fn theme_library_filter(
        &self,
        cx: &App,
    ) -> crate::settings::theme::library::ThemeFilter {
        self.theme_setting.read(cx).library_filter()
    }

    #[cfg(test)]
    pub(crate) fn theme_library_ids(&self, cx: &App) -> Vec<String> {
        self.theme_setting.read(cx).library_ids()
    }

    #[cfg(test)]
    pub(crate) fn theme_library_selected(&self, cx: &App) -> Option<String> {
        self.theme_setting.read(cx).library_selected()
    }

    #[cfg(test)]
    pub(crate) fn theme_dialog_error(&self, cx: &App) -> Option<String> {
        self.theme_setting
            .read(cx)
            .dialog_error()
            .map(str::to_string)
    }
}
