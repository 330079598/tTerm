//! Lifecycle hooks for the optional data migration page.

use gpui_kit::{Context, Window};

use super::SettingsPage;

impl SettingsPage {
    pub(super) fn open_data_migration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.data_migration {
            setting.update(cx, |setting, cx| setting.open_page(window, cx));
        }
    }

    pub(super) fn data_migration_can_close(&self, cx: &gpui_kit::App) -> bool {
        self.data_migration
            .as_ref()
            .is_none_or(|setting| setting.read(cx).can_close())
    }

    pub(super) fn close_data_migration(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.data_migration
            .as_ref()
            .is_none_or(|setting| setting.update(cx, |setting, cx| setting.close_page(window, cx)))
    }

    pub(super) fn focus_data_migration(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setting) = &self.data_migration {
            setting.update(cx, |setting, cx| setting.focus_page_input(window, cx));
        }
    }
}
