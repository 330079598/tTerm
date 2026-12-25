//! The theme editor modal: the five-tab colour form and its live preview.
//!
//! The editor mirrors `src/components/ThemeEditor/index.tsx`. It opens either
//! on a saved theme (a custom theme, or a built-in preset whose saved override
//! is merged in) or on a copy of a base theme to create. The interface colours
//! and the terminal palette live in one draft, every field commits as the user
//! edits it, and the preview beside the fields repaints from that same draft,
//! so nothing touches the window's own theme until Save.
//!
//! [`EditorTab`] is the tab the form is showing; [`draft`] holds the values the
//! editor starts from and the props its rows paint, [`fields`] the two colour
//! tables and their accessors, [`state`] the live draft and its writes, and
//! [`view`] the painted dialog. The module holds the mode, the selectors the
//! tests look up and the constants the halves share.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;

mod draft;
pub(crate) mod fields;
mod state;
#[cfg(test)]
mod test_access;
#[cfg(test)]
mod tests;
mod view;

pub(crate) use fields::TerminalColorField;
pub(crate) use fields::UiColorField;
pub(crate) use state::{ThemeEditor, ThemeEditorEvent, ThemeEditorStart};

/// What the editor opens on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ThemeEditorMode {
    /// Build a new custom theme from `base_theme_id`, or from the default
    /// theme when the caller named none.
    Create { base_theme_id: Option<String> },
    /// Edit the saved theme or preset override `theme_id` names.
    Edit { theme_id: String },
}

impl ThemeEditorMode {
    /// Whether the editor changes a saved theme rather than creating one.
    pub(crate) fn is_edit(&self) -> bool {
        matches!(self, Self::Edit { .. })
    }

    /// The header title key.
    pub(crate) fn title_key(&self) -> TranslationKey {
        if self.is_edit() {
            keys::theme_editor::THEME_EDITOR_EDIT_THEME
        } else {
            keys::theme_editor::THEME_EDITOR_CREATE_THEME
        }
    }
}

/// The five tabs of the colour form, in the reference order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditorTab {
    Basic,
    Components,
    Status,
    Tabs,
    Terminal,
}

impl EditorTab {
    /// Every tab, in the order the strip shows them.
    pub(crate) const ALL: [Self; 5] = [
        Self::Basic,
        Self::Components,
        Self::Status,
        Self::Tabs,
        Self::Terminal,
    ];

    /// The persisted tab name, used inside debug selectors.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Components => "components",
            Self::Status => "status",
            Self::Tabs => "tabs",
            Self::Terminal => "terminal",
        }
    }

    /// The tab strip label.
    pub(crate) const fn label(self) -> TranslationKey {
        match self {
            Self::Basic => keys::theme_editor::THEME_EDITOR_BASIC,
            Self::Components => keys::theme_editor::THEME_EDITOR_COMPONENTS,
            Self::Status => keys::theme_editor::THEME_EDITOR_STATUS,
            Self::Tabs => keys::theme_editor::THEME_EDITOR_TABS,
            Self::Terminal => keys::theme_editor::THEME_EDITOR_TERMINAL,
        }
    }

    /// The debug selector of the tab's button.
    pub(crate) fn selector(self) -> String {
        format!("{TAB_PREFIX}{}", self.key())
    }

    /// The debug selector of the tab's body.
    pub(crate) fn body_selector(self) -> String {
        format!("{TAB_BODY_PREFIX}{}", self.key())
    }
}

/// The dialog and its controls, as the tests look them up.
pub(crate) const EDITOR_DIALOG_ID: &str = "settings-theme-editor";
pub(crate) const EDITOR_TRAP_ID: &str = "settings-theme-editor-trap";
pub(crate) const EDITOR_TITLE_ID: &str = "settings-theme-editor-title";
pub(crate) const EDITOR_CLOSE_ID: &str = "settings-theme-editor-close";
pub(crate) const EDITOR_NAME_ID: &str = "settings-theme-editor-name";
pub(crate) const EDITOR_DESCRIPTION_ID: &str = "settings-theme-editor-description";
pub(crate) const EDITOR_GENERATE_ID: &str = "settings-theme-editor-generate";
pub(crate) const EDITOR_DERIVE_ID: &str = "settings-theme-editor-derive";
pub(crate) const EDITOR_PREVIEW_ID: &str = "settings-theme-editor-preview";
pub(crate) const EDITOR_ERROR_ID: &str = "settings-theme-editor-error";
pub(crate) const EDITOR_CANCEL_ID: &str = "settings-theme-editor-cancel";
pub(crate) const EDITOR_SAVE_ID: &str = "settings-theme-editor-save";

const TAB_PREFIX: &str = "settings-theme-editor-tab-";
const TAB_BODY_PREFIX: &str = "settings-theme-editor-body-";
const COLOR_PREFIX: &str = "settings-theme-editor-color-";
/// The reference editor names its palette fields `terminal-{key}`; the prefix
/// keeps them apart from the interface colour of the same name.
const PALETTE_PREFIX: &str = "terminal-";

/// The debug selector of one interface colour row.
pub(crate) fn ui_field_selector(field: UiColorField) -> String {
    format!("{COLOR_PREFIX}{}", field.token())
}

/// The debug selector of one terminal colour row.
pub(crate) fn terminal_field_selector(field: TerminalColorField) -> String {
    format!("{COLOR_PREFIX}{PALETTE_PREFIX}{}", field.token())
}
