//! Test-only access to the theme page's draft, choices and dialogs.

use gpui_kit::{App, Context, FocusHandle};
use tterm_core::config::theme_file::ThemeSettings;
use tterm_ui::tokens::theme::Theme;

use super::dialogs::ThemeDialog;
use super::library::ThemeFilter;
use super::slot_select;
use super::{ThemeSetting, ThemeSlot};

/// Test access to the staged theme and its save state.
#[cfg(test)]
impl ThemeSetting {
    pub(crate) fn theme(&self) -> Theme {
        self.theme
    }

    pub(crate) fn draft(&self) -> &ThemeSettings {
        &self.draft
    }

    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn system_dark(&self) -> bool {
        self.system_dark
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub(crate) fn follow_focus_handle(&self) -> FocusHandle {
        self.follow_focus.clone()
    }

    pub(crate) fn library_query(&self) -> &str {
        &self.library.query
    }

    pub(crate) fn library_filter(&self) -> ThemeFilter {
        self.library.filter
    }

    pub(crate) fn library_ids(&self) -> Vec<String> {
        self.library
            .visible()
            .iter()
            .map(|theme| theme.id.clone())
            .collect()
    }

    pub(crate) fn library_selected(&self) -> Option<String> {
        self.library.selected.clone()
    }

    pub(crate) fn show_all_presets(&self) -> bool {
        self.show_all_presets
    }

    /// The card ids the preset list shows, for the collapse tests.
    pub(crate) fn visible_preset_ids(&self, cx: &App) -> Vec<&'static str> {
        self.visible_presets(cx)
    }

    /// The choices both follow-system selects offer.
    pub(crate) fn slot_choices(&self) -> &slot_select::SlotOptions {
        &self.slot_selects.options
    }

    /// The row each slot select highlights.
    pub(crate) fn slot_selected(&self, slot: ThemeSlot, cx: &App) -> Option<usize> {
        let entity = match slot {
            ThemeSlot::Light => self.slot_selects.light.as_ref(),
            ThemeSlot::Dark => self.slot_selects.dark.as_ref(),
            ThemeSlot::Single => None,
        };
        entity.map(|select| select.read(cx).selected())
    }

    /// Chooses a follow-system slot row the way the dropdown does.
    pub(crate) fn choose_slot_for_test(
        &mut self,
        slot: ThemeSlot,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        self.choose_slot_option(slot, index, cx);
    }

    pub(crate) fn dialog_error(&self) -> Option<&str> {
        self.dialog.as_ref().and_then(ThemeDialog::error)
    }

    /// Whether the theme editor modal is open.
    pub(crate) fn editor_open(&self) -> bool {
        self.editor.is_some()
    }

    /// The editor entity, for the route tests.
    pub(crate) fn editor_entity(&self) -> Option<gpui_kit::Entity<super::editor::ThemeEditor>> {
        self.editor.clone()
    }

    /// Whether the import modal is open.
    pub(crate) fn import_open(&self) -> bool {
        self.import.is_some()
    }

    /// The import modal, for the route tests.
    pub(crate) fn import_entity(
        &self,
    ) -> Option<gpui_kit::Entity<super::import_dialog::ThemeImportDialog>> {
        self.import.clone()
    }
}
