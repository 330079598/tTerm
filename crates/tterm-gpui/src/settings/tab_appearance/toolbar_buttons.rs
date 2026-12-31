//! The title-bar button catalogue and the edits the settings page saves.
//!
//! Each button owns one stable selector, one localized label, one glyph and,
//! except for Updates, one keymap action whose current chord the page shows
//! beside the name.

use gpui_kit::{App, Context};
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::config::titlebar_buttons as titlebar_config;
use tterm_core::config::titlebar_buttons::{
    TitleBarButtonEntry, TitleBarButtonId, TitleBarButtonZone, default_titlebar_buttons,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::format_chord;
use tterm_core::keymap::config::{KeymapConfig as ResolvedKeymapConfig, resolve_effective_keymap};
use tterm_ui::components::icons::{
    ARROW_DOWN_UP, CIRCLE_FADING_ARROW_UP, CODE, COMMAND_CARDS, LAYERS, LAYOUT_TEMPLATE, LOG_LINES,
    RADIO_TOWER, ROTATE_CCW, SEARCH, SERVER, SETTINGS, SPLIT_DOWN, SPLIT_RIGHT, WAYPOINTS,
};

use super::TabAppearanceSetting;

/// The section, its row, its reset button and the per-button controls.
pub(crate) const TITLEBAR_BUTTONS_SECTION_ID: &str = "settings-tab-titlebar-buttons";
/// The row that holds the button zones and the reset button.
pub(crate) const TITLEBAR_BUTTONS_ROW_ID: &str = "settings-tab-titlebar-buttons-row";
/// The Restore defaults button of the title-bar buttons list.
pub(crate) const TITLEBAR_BUTTONS_RESET_ID: &str = "settings-tab-titlebar-buttons-reset";

/// The collapsed-tabs funnel glyph, shared with the title bar's own button.
const COLLAPSED_TABS_ICON: &[u8] = include_bytes!("../../../assets/collapsed-tabs.svg");

/// What one title-bar button displays and which action it triggers.
pub(super) struct TitlebarButtonMeta {
    /// The catalogue key that names the button.
    pub(super) label: TranslationKey,
    /// The glyph the title bar draws for the button.
    pub(super) icon: &'static [u8],
    /// The keymap action the button runs, absent for Updates.
    pub(super) action: Option<KeymapActionId>,
}

/// The debug selector of one button's visibility checkbox.
pub(crate) fn titlebar_button_checkbox_id(id: TitleBarButtonId) -> String {
    format!("settings-tab-titlebar-buttons-{}-checkbox", id.as_str())
}

/// The debug selector of one button's zone switch.
pub(crate) fn titlebar_button_zone_id(id: TitleBarButtonId) -> String {
    format!("settings-tab-titlebar-buttons-{}-zone", id.as_str())
}

/// The debug selector of one button's move-up control.
pub(crate) fn titlebar_button_up_id(id: TitleBarButtonId) -> String {
    format!("settings-tab-titlebar-buttons-{}-up", id.as_str())
}

/// The debug selector of one button's move-down control.
pub(crate) fn titlebar_button_down_id(id: TitleBarButtonId) -> String {
    format!("settings-tab-titlebar-buttons-{}-down", id.as_str())
}

/// The debug selector of one button's draggable row.
pub(crate) fn titlebar_button_row_id(id: TitleBarButtonId) -> String {
    format!("settings-tab-titlebar-buttons-{}-row", id.as_str())
}

/// The debug selector of one title-bar button zone container.
pub(crate) fn titlebar_zone_id(zone: TitleBarButtonZone) -> &'static str {
    match zone {
        TitleBarButtonZone::AfterTabs => "settings-tab-titlebar-buttons-zone-after-tabs",
        TitleBarButtonZone::Right => "settings-tab-titlebar-buttons-zone-right",
    }
}

/// The label key, glyph and keymap action of one title-bar button.
pub(super) fn titlebar_button_meta(id: TitleBarButtonId) -> TitlebarButtonMeta {
    match id {
        TitleBarButtonId::SavedConnections => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_SAVED_CONNECTIONS,
            icon: SERVER,
            action: Some(KeymapActionId::SavedConnectionsOpen),
        },
        TitleBarButtonId::CommandLibrary => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_COMMAND_LIBRARY,
            icon: COMMAND_CARDS,
            action: Some(KeymapActionId::CommandLibraryOpen),
        },
        TitleBarButtonId::Tunnels => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_TUNNELS,
            icon: WAYPOINTS,
            action: Some(KeymapActionId::TunnelsOpen),
        },
        TitleBarButtonId::Transfers => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_TRANSFERS,
            icon: ARROW_DOWN_UP,
            action: Some(KeymapActionId::SftpToggleTransfers),
        },
        TitleBarButtonId::Broadcast => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_BROADCAST,
            icon: RADIO_TOWER,
            action: Some(KeymapActionId::BroadcastTogglePanel),
        },
        TitleBarButtonId::LogLibrary => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_LOG_LIBRARY,
            icon: LOG_LINES,
            action: Some(KeymapActionId::LogLibraryOpen),
        },
        TitleBarButtonId::LayoutTemplates => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_LAYOUT_TEMPLATES,
            icon: LAYOUT_TEMPLATE,
            action: Some(KeymapActionId::WorkspaceChooseLayout),
        },
        TitleBarButtonId::CommandComposer => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_COMMAND_COMPOSER,
            icon: CODE,
            action: Some(KeymapActionId::TerminalToggleComposer),
        },
        TitleBarButtonId::TerminalFind => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_TERMINAL_FIND,
            icon: SEARCH,
            action: Some(KeymapActionId::TerminalFind),
        },
        TitleBarButtonId::SplitRight => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_SPLIT_RIGHT,
            icon: SPLIT_RIGHT,
            action: Some(KeymapActionId::WorkspaceSplitRight),
        },
        TitleBarButtonId::SplitDown => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_SPLIT_DOWN,
            icon: SPLIT_DOWN,
            action: Some(KeymapActionId::WorkspaceSplitBelow),
        },
        TitleBarButtonId::ReopenClosedTab => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_REOPEN_CLOSED_TAB,
            icon: ROTATE_CCW,
            action: Some(KeymapActionId::TabsReopenClosed),
        },
        TitleBarButtonId::CollapsedTabs => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_COLLAPSED_TABS,
            icon: COLLAPSED_TABS_ICON,
            action: Some(KeymapActionId::CollapsedTabsToggle),
        },
        TitleBarButtonId::TabPicker => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_TAB_PICKER,
            icon: LAYERS,
            action: Some(KeymapActionId::TabPickerOpen),
        },
        TitleBarButtonId::Updates => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_UPDATES,
            icon: CIRCLE_FADING_ARROW_UP,
            action: None,
        },
        TitleBarButtonId::Settings => TitlebarButtonMeta {
            label: keys::tab_appearance::TITLEBAR_BUTTON_SETTINGS,
            icon: SETTINGS,
            action: Some(KeymapActionId::SettingsOpen),
        },
    }
}

impl TabAppearanceSetting {
    /// Shows or hides one title-bar button, keeping Settings visible.
    pub(crate) fn toggle_titlebar_button(&mut self, id: TitleBarButtonId, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let current = self.config.read(cx).config().titlebar_buttons.clone();
        let next = titlebar_config::toggle_titlebar_button(&current, id);
        self.save_titlebar_buttons(current, next, cx);
    }

    /// Moves one title-bar button to the end of `zone`.
    pub(crate) fn set_titlebar_button_zone(
        &mut self,
        id: TitleBarButtonId,
        zone: TitleBarButtonZone,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let current = self.config.read(cx).config().titlebar_buttons.clone();
        let next = titlebar_config::set_titlebar_button_zone(&current, id, zone);
        self.save_titlebar_buttons(current, next, cx);
    }

    /// Moves one title-bar button to `target_zone`, placed relative to `target`.
    pub(crate) fn reorder_titlebar_button(
        &mut self,
        dragged: TitleBarButtonId,
        target_zone: TitleBarButtonZone,
        target: Option<TitleBarButtonId>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let current = self.config.read(cx).config().titlebar_buttons.clone();
        let next = titlebar_config::reorder_titlebar_button(&current, dragged, target_zone, target);
        self.save_titlebar_buttons(current, next, cx);
    }

    /// Moves one title-bar button `delta` places within its own zone.
    pub(crate) fn move_titlebar_button(
        &mut self,
        id: TitleBarButtonId,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let current = self.config.read(cx).config().titlebar_buttons.clone();
        let next = titlebar_config::move_titlebar_button_in_zone(&current, id, delta);
        self.save_titlebar_buttons(current, next, cx);
    }

    /// Restores the title-bar layout the application starts from.
    pub(crate) fn reset_titlebar_buttons(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let current = self.config.read(cx).config().titlebar_buttons.clone();
        let next = default_titlebar_buttons();
        self.save_titlebar_buttons(current, next, cx);
    }

    /// Saves the new title-bar layout unless it already matches the stored one.
    fn save_titlebar_buttons(
        &mut self,
        current: Vec<TitleBarButtonEntry>,
        next: Vec<TitleBarButtonEntry>,
        cx: &mut Context<Self>,
    ) {
        if next == current {
            return;
        }
        self.save(
            TabAppearanceEdit {
                titlebar_buttons: Some(next),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// The formatted chord currently bound to `id`'s action, if any.
    pub(super) fn titlebar_shortcut(&self, id: TitleBarButtonId, cx: &App) -> Option<String> {
        let action = titlebar_button_meta(id).action?;
        let mac = cfg!(target_os = "macos");
        let bindings = ResolvedKeymapConfig {
            bindings: self.config.read(cx).config().keymap.bindings.clone(),
        };
        let effective = resolve_effective_keymap(&bindings, mac);
        let chord = effective
            .get(&action)
            .and_then(|binding| binding.as_ref())
            .and_then(|chords| chords.first())?;
        Some(format_chord(chord, mac))
    }
}
