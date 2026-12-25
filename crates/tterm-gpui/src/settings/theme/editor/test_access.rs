//! Test-only access to the editor's draft, its rows and its mode.

use gpui_kit::{App, Entity};

use super::EditorTab;
use super::ThemeEditorMode;
use super::fields::{TerminalColorField, UiColorField};
use super::state::ThemeEditor;
use crate::settings::theme::color_picker::ColorPicker;

#[cfg(test)]
impl ThemeEditor {
    /// The tab the form shows.
    pub(crate) fn tab(&self) -> EditorTab {
        self.active_tab
    }

    /// The mode the editor opened on.
    pub(crate) fn mode(&self) -> &ThemeEditorMode {
        &self.mode
    }

    /// The typed name.
    pub(crate) fn name_text(&self) -> &str {
        &self.name
    }

    /// The typed description.
    pub(crate) fn description_text(&self) -> &str {
        &self.description
    }

    /// The mode the editor opened on.
    pub(crate) fn mode_for_test(&self) -> &ThemeEditorMode {
        &self.mode
    }

    /// How many picker panels are showing.
    pub(crate) fn open_picker_count(&self, cx: &App) -> usize {
        self.ui_pickers
            .iter()
            .map(|(_, picker)| picker)
            .chain(self.terminal_pickers.iter().map(|(_, picker)| picker))
            .filter(|picker| picker.read(cx).is_open())
            .count()
    }

    /// The row of one interface colour.
    pub(crate) fn ui_picker_entity(&self, field: UiColorField) -> Option<Entity<ColorPicker>> {
        self.ui_pickers
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, picker)| picker.clone())
    }

    /// The row of one palette colour.
    pub(crate) fn terminal_picker_entity(
        &self,
        field: TerminalColorField,
    ) -> Option<Entity<ColorPicker>> {
        self.terminal_pickers
            .iter()
            .find(|(candidate, _)| *candidate == field)
            .map(|(_, picker)| picker.clone())
    }
}
