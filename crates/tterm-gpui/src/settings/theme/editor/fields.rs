//! The colour tables the theme editor offers.
//!
//! The interface table follows [`COLOR_GROUPS`] in
//! `src/components/ThemeEditor/themeEditorConstants.ts`: five tabs, with the
//! components tab split into the four sections the reference draws. The
//! palette table follows [`TERMINAL_GROUPS`] in the same file: the
//! surface colours, the eight ANSI colours and their bright pair.
//!
//! Every entry carries the label and description keys the reference passes to
//! its colour inputs, and reads and writes its own field on [`ThemeColors`] or
//! [`PaletteText`]. The editor only knows the tables, so a token cannot be
//! duplicated, dropped or offered on the wrong tab without a test failing.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_terminal::theme::{PaletteText, ThemeColors};

use super::EditorTab;

/// The placeholder the reference palette inputs show, from
/// `TERMINAL_PLACEHOLDER`.
pub(crate) const PALETTE_PLACEHOLDER: &str = "#000000 / rgba(...) / hsl(...)";

/// One interface colour the editor can change.
///
/// The variants are listed in the order the reference serializes the tokens,
/// which is also the order [`ALL_UI_FIELDS`] collects them in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum UiColorField {
    Background,
    Foreground,
    Card,
    CardForeground,
    Popover,
    PopoverForeground,
    Primary,
    PrimaryForeground,
    Secondary,
    SecondaryForeground,
    Muted,
    MutedForeground,
    Accent,
    AccentForeground,
    Destructive,
    DestructiveForeground,
    Success,
    SuccessForeground,
    Warning,
    WarningForeground,
    Border,
    Input,
    Ring,
    TabBackground,
    TabActive,
    TabActiveBorder,
    TabHover,
    Titlebar,
}

impl UiColorField {
    /// The camel-case token name, which is also the CSS variable without its
    /// leading dashes.
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Foreground => "foreground",
            Self::Card => "card",
            Self::CardForeground => "cardForeground",
            Self::Popover => "popover",
            Self::PopoverForeground => "popoverForeground",
            Self::Primary => "primary",
            Self::PrimaryForeground => "primaryForeground",
            Self::Secondary => "secondary",
            Self::SecondaryForeground => "secondaryForeground",
            Self::Muted => "muted",
            Self::MutedForeground => "mutedForeground",
            Self::Accent => "accent",
            Self::AccentForeground => "accentForeground",
            Self::Destructive => "destructive",
            Self::DestructiveForeground => "destructiveForeground",
            Self::Success => "success",
            Self::SuccessForeground => "successForeground",
            Self::Warning => "warning",
            Self::WarningForeground => "warningForeground",
            Self::Border => "border",
            Self::Input => "input",
            Self::Ring => "ring",
            Self::TabBackground => "tabBackground",
            Self::TabActive => "tabActive",
            Self::TabActiveBorder => "tabActiveBorder",
            Self::TabHover => "tabHover",
            Self::Titlebar => "titlebar",
        }
    }

    /// The row label.
    pub(crate) const fn label(self) -> TranslationKey {
        match self {
            Self::Background => keys::theme_editor::THEME_EDITOR_COLORS_BACKGROUND_LABEL,
            Self::Foreground => keys::theme_editor::THEME_EDITOR_COLORS_FOREGROUND_LABEL,
            Self::Card => keys::theme_editor::THEME_EDITOR_COLORS_CARD_LABEL,
            Self::CardForeground => keys::theme_editor::THEME_EDITOR_COLORS_CARD_FOREGROUND_LABEL,
            Self::Popover => keys::theme_editor::THEME_EDITOR_COLORS_POPOVER_LABEL,
            Self::PopoverForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_POPOVER_FOREGROUND_LABEL
            }
            Self::Primary => keys::theme_editor::THEME_EDITOR_COLORS_PRIMARY_LABEL,
            Self::PrimaryForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_PRIMARY_FOREGROUND_LABEL
            }
            Self::Secondary => keys::theme_editor::THEME_EDITOR_COLORS_SECONDARY_LABEL,
            Self::SecondaryForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_SECONDARY_FOREGROUND_LABEL
            }
            Self::Muted => keys::theme_editor::THEME_EDITOR_COLORS_MUTED_LABEL,
            Self::MutedForeground => keys::theme_editor::THEME_EDITOR_COLORS_MUTED_FOREGROUND_LABEL,
            Self::Accent => keys::theme_editor::THEME_EDITOR_COLORS_ACCENT_LABEL,
            Self::AccentForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_ACCENT_FOREGROUND_LABEL
            }
            Self::Destructive => keys::theme_editor::THEME_EDITOR_COLORS_DESTRUCTIVE_LABEL,
            Self::DestructiveForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_DESTRUCTIVE_FOREGROUND_LABEL
            }
            Self::Success => keys::theme_editor::THEME_EDITOR_COLORS_SUCCESS_LABEL,
            Self::SuccessForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_SUCCESS_FOREGROUND_LABEL
            }
            Self::Warning => keys::theme_editor::THEME_EDITOR_COLORS_WARNING_LABEL,
            Self::WarningForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_WARNING_FOREGROUND_LABEL
            }
            Self::Border => keys::theme_editor::THEME_EDITOR_COLORS_BORDER_LABEL,
            Self::Input => keys::theme_editor::THEME_EDITOR_COLORS_INPUT_LABEL,
            Self::Ring => keys::theme_editor::THEME_EDITOR_COLORS_RING_LABEL,
            Self::TabBackground => keys::theme_editor::THEME_EDITOR_COLORS_TAB_BACKGROUND_LABEL,
            Self::TabActive => keys::theme_editor::THEME_EDITOR_COLORS_TAB_ACTIVE_LABEL,
            Self::TabActiveBorder => {
                keys::theme_editor::THEME_EDITOR_COLORS_TAB_ACTIVE_BORDER_LABEL
            }
            Self::TabHover => keys::theme_editor::THEME_EDITOR_COLORS_TAB_HOVER_LABEL,
            Self::Titlebar => keys::theme_editor::THEME_EDITOR_COLORS_TITLEBAR_LABEL,
        }
    }

    /// The one-line hint under the row label.
    pub(crate) const fn description(self) -> TranslationKey {
        match self {
            Self::Background => keys::theme_editor::THEME_EDITOR_COLORS_BACKGROUND_DESCRIPTION,
            Self::Foreground => keys::theme_editor::THEME_EDITOR_COLORS_FOREGROUND_DESCRIPTION,
            Self::Card => keys::theme_editor::THEME_EDITOR_COLORS_CARD_DESCRIPTION,
            Self::CardForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_CARD_FOREGROUND_DESCRIPTION
            }
            Self::Popover => keys::theme_editor::THEME_EDITOR_COLORS_POPOVER_DESCRIPTION,
            Self::PopoverForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_POPOVER_FOREGROUND_DESCRIPTION
            }
            Self::Primary => keys::theme_editor::THEME_EDITOR_COLORS_PRIMARY_DESCRIPTION,
            Self::PrimaryForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_PRIMARY_FOREGROUND_DESCRIPTION
            }
            Self::Secondary => keys::theme_editor::THEME_EDITOR_COLORS_SECONDARY_DESCRIPTION,
            Self::SecondaryForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_SECONDARY_FOREGROUND_DESCRIPTION
            }
            Self::Muted => keys::theme_editor::THEME_EDITOR_COLORS_MUTED_DESCRIPTION,
            Self::MutedForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_MUTED_FOREGROUND_DESCRIPTION
            }
            Self::Accent => keys::theme_editor::THEME_EDITOR_COLORS_ACCENT_DESCRIPTION,
            Self::AccentForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_ACCENT_FOREGROUND_DESCRIPTION
            }
            Self::Destructive => keys::theme_editor::THEME_EDITOR_COLORS_DESTRUCTIVE_DESCRIPTION,
            Self::DestructiveForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_DESTRUCTIVE_FOREGROUND_DESCRIPTION
            }
            Self::Success => keys::theme_editor::THEME_EDITOR_COLORS_SUCCESS_DESCRIPTION,
            Self::SuccessForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_SUCCESS_FOREGROUND_DESCRIPTION
            }
            Self::Warning => keys::theme_editor::THEME_EDITOR_COLORS_WARNING_DESCRIPTION,
            Self::WarningForeground => {
                keys::theme_editor::THEME_EDITOR_COLORS_WARNING_FOREGROUND_DESCRIPTION
            }
            Self::Border => keys::theme_editor::THEME_EDITOR_COLORS_BORDER_DESCRIPTION,
            Self::Input => keys::theme_editor::THEME_EDITOR_COLORS_INPUT_DESCRIPTION,
            Self::Ring => keys::theme_editor::THEME_EDITOR_COLORS_RING_DESCRIPTION,
            Self::TabBackground => {
                keys::theme_editor::THEME_EDITOR_COLORS_TAB_BACKGROUND_DESCRIPTION
            }
            Self::TabActive => keys::theme_editor::THEME_EDITOR_COLORS_TAB_ACTIVE_DESCRIPTION,
            Self::TabActiveBorder => {
                keys::theme_editor::THEME_EDITOR_COLORS_TAB_ACTIVE_BORDER_DESCRIPTION
            }
            Self::TabHover => keys::theme_editor::THEME_EDITOR_COLORS_TAB_HOVER_DESCRIPTION,
            Self::Titlebar => keys::theme_editor::THEME_EDITOR_COLORS_TITLEBAR_DESCRIPTION,
        }
    }

    /// The tab that lists this colour.
    pub(crate) const fn tab(self) -> EditorTab {
        match self {
            Self::Background | Self::Foreground | Self::Border | Self::Input | Self::Ring => {
                EditorTab::Basic
            }
            Self::TabBackground
            | Self::TabActive
            | Self::TabActiveBorder
            | Self::TabHover
            | Self::Titlebar => EditorTab::Tabs,
            Self::Destructive
            | Self::DestructiveForeground
            | Self::Success
            | Self::SuccessForeground
            | Self::Warning
            | Self::WarningForeground => EditorTab::Status,
            Self::Card
            | Self::CardForeground
            | Self::Popover
            | Self::PopoverForeground
            | Self::Primary
            | Self::PrimaryForeground
            | Self::Secondary
            | Self::SecondaryForeground
            | Self::Muted
            | Self::MutedForeground
            | Self::Accent
            | Self::AccentForeground => EditorTab::Components,
        }
    }

    /// The stored HSL token of this colour.
    pub(crate) fn value(self, colors: &ThemeColors) -> &str {
        match self {
            Self::Background => &colors.background,
            Self::Foreground => &colors.foreground,
            Self::Card => &colors.card,
            Self::CardForeground => &colors.card_foreground,
            Self::Popover => &colors.popover,
            Self::PopoverForeground => &colors.popover_foreground,
            Self::Primary => &colors.primary,
            Self::PrimaryForeground => &colors.primary_foreground,
            Self::Secondary => &colors.secondary,
            Self::SecondaryForeground => &colors.secondary_foreground,
            Self::Muted => &colors.muted,
            Self::MutedForeground => &colors.muted_foreground,
            Self::Accent => &colors.accent,
            Self::AccentForeground => &colors.accent_foreground,
            Self::Destructive => &colors.destructive,
            Self::DestructiveForeground => &colors.destructive_foreground,
            Self::Success => &colors.success,
            Self::SuccessForeground => &colors.success_foreground,
            Self::Warning => &colors.warning,
            Self::WarningForeground => &colors.warning_foreground,
            Self::Border => &colors.border,
            Self::Input => &colors.input,
            Self::Ring => &colors.ring,
            Self::TabBackground => &colors.tab_background,
            Self::TabActive => &colors.tab_active,
            Self::TabActiveBorder => &colors.tab_active_border,
            Self::TabHover => &colors.tab_hover,
            Self::Titlebar => &colors.titlebar,
        }
    }

    /// Stores this colour's new token.
    pub(crate) fn store(self, colors: &mut ThemeColors, value: String) {
        let slot = match self {
            Self::Background => &mut colors.background,
            Self::Foreground => &mut colors.foreground,
            Self::Card => &mut colors.card,
            Self::CardForeground => &mut colors.card_foreground,
            Self::Popover => &mut colors.popover,
            Self::PopoverForeground => &mut colors.popover_foreground,
            Self::Primary => &mut colors.primary,
            Self::PrimaryForeground => &mut colors.primary_foreground,
            Self::Secondary => &mut colors.secondary,
            Self::SecondaryForeground => &mut colors.secondary_foreground,
            Self::Muted => &mut colors.muted,
            Self::MutedForeground => &mut colors.muted_foreground,
            Self::Accent => &mut colors.accent,
            Self::AccentForeground => &mut colors.accent_foreground,
            Self::Destructive => &mut colors.destructive,
            Self::DestructiveForeground => &mut colors.destructive_foreground,
            Self::Success => &mut colors.success,
            Self::SuccessForeground => &mut colors.success_foreground,
            Self::Warning => &mut colors.warning,
            Self::WarningForeground => &mut colors.warning_foreground,
            Self::Border => &mut colors.border,
            Self::Input => &mut colors.input,
            Self::Ring => &mut colors.ring,
            Self::TabBackground => &mut colors.tab_background,
            Self::TabActive => &mut colors.tab_active,
            Self::TabActiveBorder => &mut colors.tab_active_border,
            Self::TabHover => &mut colors.tab_hover,
            Self::Titlebar => &mut colors.titlebar,
        };
        *slot = value;
    }
}

/// One section of the components tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UiColorSection {
    /// The section heading.
    pub(crate) title: TranslationKey,
    /// The colours drawn under it.
    pub(crate) fields: &'static [UiColorField],
}

/// The components tab's four sections, in the reference order.
pub(crate) const COMPONENT_SECTIONS: [UiColorSection; 4] = [
    UiColorSection {
        title: keys::theme_editor::THEME_EDITOR_SECTIONS_CARD,
        fields: &[
            UiColorField::Card,
            UiColorField::CardForeground,
            UiColorField::Popover,
            UiColorField::PopoverForeground,
        ],
    },
    UiColorSection {
        title: keys::theme_editor::THEME_EDITOR_SECTIONS_PRIMARY,
        fields: &[UiColorField::Primary, UiColorField::PrimaryForeground],
    },
    UiColorSection {
        title: keys::theme_editor::THEME_EDITOR_SECTIONS_SECONDARY,
        fields: &[UiColorField::Secondary, UiColorField::SecondaryForeground],
    },
    UiColorSection {
        title: keys::theme_editor::THEME_EDITOR_SECTIONS_ACCENT_MUTED,
        fields: &[
            UiColorField::Accent,
            UiColorField::AccentForeground,
            UiColorField::Muted,
            UiColorField::MutedForeground,
        ],
    },
];

/// Every interface colour, in the order the reference serializes them.
pub(crate) const ALL_UI_FIELDS: [UiColorField; 28] = [
    UiColorField::Background,
    UiColorField::Foreground,
    UiColorField::Card,
    UiColorField::CardForeground,
    UiColorField::Popover,
    UiColorField::PopoverForeground,
    UiColorField::Primary,
    UiColorField::PrimaryForeground,
    UiColorField::Secondary,
    UiColorField::SecondaryForeground,
    UiColorField::Muted,
    UiColorField::MutedForeground,
    UiColorField::Accent,
    UiColorField::AccentForeground,
    UiColorField::Destructive,
    UiColorField::DestructiveForeground,
    UiColorField::Success,
    UiColorField::SuccessForeground,
    UiColorField::Warning,
    UiColorField::WarningForeground,
    UiColorField::Border,
    UiColorField::Input,
    UiColorField::Ring,
    UiColorField::TabBackground,
    UiColorField::TabActive,
    UiColorField::TabActiveBorder,
    UiColorField::TabHover,
    UiColorField::Titlebar,
];

/// The interface colours one tab lists, in display order.
///
/// The components tab keeps the section boundaries the reference draws; the
/// other four tabs are the table order filtered by [`UiColorField::tab`].
pub(crate) fn tab_fields(tab: EditorTab) -> Vec<UiColorField> {
    if tab == EditorTab::Components {
        return COMPONENT_SECTIONS
            .iter()
            .flat_map(|section| section.fields.iter().copied())
            .collect();
    }
    ALL_UI_FIELDS
        .iter()
        .copied()
        .filter(|field| field.tab() == tab)
        .collect()
}

/// One terminal colour the editor can change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TerminalColorField {
    Background,
    Foreground,
    Cursor,
    SelectionBackground,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    BrightBlack,
    BrightRed,
    BrightGreen,
    BrightYellow,
    BrightBlue,
    BrightMagenta,
    BrightCyan,
    BrightWhite,
}

impl TerminalColorField {
    /// The camel-case palette key, which the row selector keeps in its id.
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Background => "background",
            Self::Foreground => "foreground",
            Self::Cursor => "cursor",
            Self::SelectionBackground => "selectionBackground",
            Self::Black => "black",
            Self::Red => "red",
            Self::Green => "green",
            Self::Yellow => "yellow",
            Self::Blue => "blue",
            Self::Magenta => "magenta",
            Self::Cyan => "cyan",
            Self::White => "white",
            Self::BrightBlack => "brightBlack",
            Self::BrightRed => "brightRed",
            Self::BrightGreen => "brightGreen",
            Self::BrightYellow => "brightYellow",
            Self::BrightBlue => "brightBlue",
            Self::BrightMagenta => "brightMagenta",
            Self::BrightCyan => "brightCyan",
            Self::BrightWhite => "brightWhite",
        }
    }

    /// The row label.
    pub(crate) const fn label(self) -> TranslationKey {
        match self {
            Self::Background => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BACKGROUND,
            Self::Foreground => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_FOREGROUND,
            Self::Cursor => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_CURSOR,
            Self::SelectionBackground => {
                keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_SELECTION_BACKGROUND
            }
            Self::Black => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BLACK,
            Self::Red => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_RED,
            Self::Green => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_GREEN,
            Self::Yellow => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_YELLOW,
            Self::Blue => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BLUE,
            Self::Magenta => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_MAGENTA,
            Self::Cyan => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_CYAN,
            Self::White => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_WHITE,
            Self::BrightBlack => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_BLACK,
            Self::BrightRed => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_RED,
            Self::BrightGreen => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_GREEN,
            Self::BrightYellow => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_YELLOW,
            Self::BrightBlue => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_BLUE,
            Self::BrightMagenta => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_MAGENTA,
            Self::BrightCyan => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_CYAN,
            Self::BrightWhite => keys::theme_editor::THEME_EDITOR_TERMINAL_COLORS_BRIGHT_WHITE,
        }
    }

    /// The stored `#rrggbb` value of this colour.
    pub(crate) fn value(self, palette: &PaletteText) -> &str {
        match self {
            Self::Background => &palette.background,
            Self::Foreground => &palette.foreground,
            Self::Cursor => &palette.cursor,
            Self::SelectionBackground => &palette.selection_background,
            Self::Black => &palette.black,
            Self::Red => &palette.red,
            Self::Green => &palette.green,
            Self::Yellow => &palette.yellow,
            Self::Blue => &palette.blue,
            Self::Magenta => &palette.magenta,
            Self::Cyan => &palette.cyan,
            Self::White => &palette.white,
            Self::BrightBlack => &palette.bright_black,
            Self::BrightRed => &palette.bright_red,
            Self::BrightGreen => &palette.bright_green,
            Self::BrightYellow => &palette.bright_yellow,
            Self::BrightBlue => &palette.bright_blue,
            Self::BrightMagenta => &palette.bright_magenta,
            Self::BrightCyan => &palette.bright_cyan,
            Self::BrightWhite => &palette.bright_white,
        }
    }

    /// Stores this colour's new `#rrggbb` value.
    pub(crate) fn store(self, palette: &mut PaletteText, value: String) {
        let slot = match self {
            Self::Background => &mut palette.background,
            Self::Foreground => &mut palette.foreground,
            Self::Cursor => &mut palette.cursor,
            Self::SelectionBackground => &mut palette.selection_background,
            Self::Black => &mut palette.black,
            Self::Red => &mut palette.red,
            Self::Green => &mut palette.green,
            Self::Yellow => &mut palette.yellow,
            Self::Blue => &mut palette.blue,
            Self::Magenta => &mut palette.magenta,
            Self::Cyan => &mut palette.cyan,
            Self::White => &mut palette.white,
            Self::BrightBlack => &mut palette.bright_black,
            Self::BrightRed => &mut palette.bright_red,
            Self::BrightGreen => &mut palette.bright_green,
            Self::BrightYellow => &mut palette.bright_yellow,
            Self::BrightBlue => &mut palette.bright_blue,
            Self::BrightMagenta => &mut palette.bright_magenta,
            Self::BrightCyan => &mut palette.bright_cyan,
            Self::BrightWhite => &mut palette.bright_white,
        };
        *slot = value;
    }
}

/// One group of the palette tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TerminalColorGroup {
    /// The group heading.
    pub(crate) title: TranslationKey,
    /// The colours drawn under it.
    pub(crate) fields: &'static [TerminalColorField],
}

/// The palette tab's three groups, in the reference order.
pub(crate) const TERMINAL_GROUPS: [TerminalColorGroup; 3] = [
    TerminalColorGroup {
        title: keys::theme_editor::THEME_EDITOR_TERMINAL_GROUPS_SURFACE,
        fields: &[
            TerminalColorField::Background,
            TerminalColorField::Foreground,
            TerminalColorField::Cursor,
            TerminalColorField::SelectionBackground,
        ],
    },
    TerminalColorGroup {
        title: keys::theme_editor::THEME_EDITOR_TERMINAL_GROUPS_ANSI,
        fields: &[
            TerminalColorField::Black,
            TerminalColorField::Red,
            TerminalColorField::Green,
            TerminalColorField::Yellow,
            TerminalColorField::Blue,
            TerminalColorField::Magenta,
            TerminalColorField::Cyan,
            TerminalColorField::White,
        ],
    },
    TerminalColorGroup {
        title: keys::theme_editor::THEME_EDITOR_TERMINAL_GROUPS_BRIGHT_ANSI,
        fields: &[
            TerminalColorField::BrightBlack,
            TerminalColorField::BrightRed,
            TerminalColorField::BrightGreen,
            TerminalColorField::BrightYellow,
            TerminalColorField::BrightBlue,
            TerminalColorField::BrightMagenta,
            TerminalColorField::BrightCyan,
            TerminalColorField::BrightWhite,
        ],
    },
];

/// Every terminal colour, in the reference order.
pub(crate) const ALL_TERMINAL_FIELDS: [TerminalColorField; 20] = [
    TerminalColorField::Background,
    TerminalColorField::Foreground,
    TerminalColorField::Cursor,
    TerminalColorField::SelectionBackground,
    TerminalColorField::Black,
    TerminalColorField::Red,
    TerminalColorField::Green,
    TerminalColorField::Yellow,
    TerminalColorField::Blue,
    TerminalColorField::Magenta,
    TerminalColorField::Cyan,
    TerminalColorField::White,
    TerminalColorField::BrightBlack,
    TerminalColorField::BrightRed,
    TerminalColorField::BrightGreen,
    TerminalColorField::BrightYellow,
    TerminalColorField::BrightBlue,
    TerminalColorField::BrightMagenta,
    TerminalColorField::BrightCyan,
    TerminalColorField::BrightWhite,
];
