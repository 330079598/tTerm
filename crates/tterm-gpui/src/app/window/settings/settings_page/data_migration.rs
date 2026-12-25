//! Lifecycle hooks for the optional data migration page.

use gpui_kit::{AnyElement, Context, Window};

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

    /// Closes the pending confirmation on the data migration page. Returns
    /// whether Escape was consumed.
    pub(super) fn dismiss_data_migration_dialog(&self, cx: &mut Context<Self>) -> bool {
        if self.active_tab != super::SettingsTab::DataMigration {
            return false;
        }
        let Some(setting) = &self.data_migration else {
            return false;
        };
        setting.update(cx, |setting, cx| setting.dismiss_dialog(cx))
    }
}

/// The data migration confirmation modal, mounted above the page only while its
/// tab is showing.
pub(super) fn data_migration_dialog(
    page: &mut SettingsPage,
    cx: &mut Context<SettingsPage>,
) -> Option<AnyElement> {
    if page.active_tab != super::SettingsTab::DataMigration {
        return None;
    }
    let setting = page.data_migration.as_ref()?;
    setting.update(cx, |setting, cx| setting.dialog(cx))
}
