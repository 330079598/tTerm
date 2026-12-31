//! The settings page's tabs and the order they and their sections use.
//!
//! The sidebar, the arrow keys and the search all read one order from here,
//! so a new page or section cannot leave them disagreeing.

use tterm_ui::components::icons::{
    BELL, BOT, FOLDER_TREE, HARD_DRIVE_DOWNLOAD, HIGHLIGHTER, KEYBOARD, LOG_LINES, NETWORK,
    PALETTE, PLUG, REFRESH_CW, SHIELD, SLIDERS, SQUARE_TERMINAL, TERMINAL,
};

use super::search::{
    APPEARANCE_PAGE_VALUE, CONNECTION_PAGE_VALUE, DATA_MIGRATION_PAGE_VALUE, GENERAL_PAGE_VALUE,
    HIGHLIGHT_PAGE_VALUE, KEYMAP_PAGE_VALUE, LOCAL_SHELLS_PAGE_VALUE, LOGGING_PAGE_VALUE,
    MCP_PAGE_VALUE, NOTIFICATIONS_PAGE_VALUE, PROFILE_GROUPS_PAGE_VALUE, PROXIES_PAGE_VALUE,
    SECURITY_PAGE_VALUE, TERMINAL_PAGE_VALUE, UPDATES_PAGE_VALUE,
};

/// The page the settings route shows below its header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    ProfileGroups,
    Connection,
    Proxies,
    Appearance,
    Terminal,
    LocalShells,
    Highlight,
    Notifications,
    Keymap,
    Logging,
    DataMigration,
    Security,
    Mcp,
    General,
    Updates,
}

/// The sections of the Terminal page, in the order the reference page shows them.
///
/// The content loop and the search scroll use this one order, so adding a
/// section cannot leave a search result pointing at the wrong child index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Font,
    Cursor,
    Clipboard,
    CommandMarks,
    Scrollback,
    Padding,
    Preview,
    Save,
}

pub(super) const SETTINGS_SECTIONS: [SettingsSection; 8] = [
    SettingsSection::Font,
    SettingsSection::Cursor,
    SettingsSection::Clipboard,
    SettingsSection::CommandMarks,
    SettingsSection::Scrollback,
    SettingsSection::Padding,
    SettingsSection::Preview,
    SettingsSection::Save,
];

impl SettingsSection {
    pub(super) fn index(self) -> usize {
        SETTINGS_SECTIONS
            .iter()
            .position(|section| *section == self)
            .unwrap_or_default()
    }

    /// Whether this section continues the block above without a section gap.
    pub(super) fn continues_previous(self) -> bool {
        self == Self::CommandMarks
    }
}

/// The Appearance page's sections, in the order the page renders them.
///
/// The search scrolls to one of these, so the order here and the order in
/// `appearance::render` have to stay the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppearanceSection {
    Theme,
    Window,
    Tabs,
    Panes,
}

impl AppearanceSection {
    /// The panel child the section renders at.
    pub(super) fn index(self) -> usize {
        match self {
            Self::Theme => 0,
            Self::Window => 1,
            Self::Tabs => 2,
            Self::Panes => 3,
        }
    }
}

impl SettingsTab {
    pub(super) fn value(self) -> &'static str {
        match self {
            Self::ProfileGroups => PROFILE_GROUPS_PAGE_VALUE,
            Self::Connection => CONNECTION_PAGE_VALUE,
            Self::Proxies => PROXIES_PAGE_VALUE,
            Self::Appearance => APPEARANCE_PAGE_VALUE,
            Self::Terminal => TERMINAL_PAGE_VALUE,
            Self::LocalShells => LOCAL_SHELLS_PAGE_VALUE,
            Self::Highlight => HIGHLIGHT_PAGE_VALUE,
            Self::Notifications => NOTIFICATIONS_PAGE_VALUE,
            Self::Keymap => KEYMAP_PAGE_VALUE,
            Self::Logging => LOGGING_PAGE_VALUE,
            Self::DataMigration => DATA_MIGRATION_PAGE_VALUE,
            Self::Security => SECURITY_PAGE_VALUE,
            Self::Mcp => MCP_PAGE_VALUE,
            Self::General => GENERAL_PAGE_VALUE,
            Self::Updates => UPDATES_PAGE_VALUE,
        }
    }

    /// The same glyph identifies a page in the sidebar and search results.
    pub(super) fn icon(self) -> &'static [u8] {
        match self {
            Self::ProfileGroups => FOLDER_TREE,
            Self::Connection => PLUG,
            Self::Proxies => NETWORK,
            Self::Appearance => PALETTE,
            Self::Terminal => SQUARE_TERMINAL,
            Self::LocalShells => TERMINAL,
            Self::Highlight => HIGHLIGHTER,
            Self::Notifications => BELL,
            Self::Keymap => KEYBOARD,
            Self::Logging => LOG_LINES,
            Self::DataMigration => HARD_DRIVE_DOWNLOAD,
            Self::Security => SHIELD,
            Self::Mcp => BOT,
            Self::General => SLIDERS,
            Self::Updates => REFRESH_CW,
        }
    }

    /// The position of the tab among the implemented pages, which fixes the
    /// order arrow keys and the focus handles use.
    pub(super) fn index(self) -> usize {
        match self {
            Self::ProfileGroups => 0,
            Self::Connection => 1,
            Self::Proxies => 2,
            Self::Appearance => 3,
            Self::Terminal => 4,
            Self::LocalShells => 5,
            Self::Highlight => 6,
            Self::Notifications => 7,
            Self::Keymap => 8,
            Self::Logging => 9,
            Self::DataMigration => 10,
            Self::Security => 11,
            Self::Mcp => 12,
            Self::General => 13,
            Self::Updates => 14,
        }
    }

    /// The tab one step away, wrapping at either end.
    pub(super) fn next(self, forward: bool) -> Self {
        let tabs = ALL;
        let index = self.index();
        let next = if forward {
            (index + 1) % tabs.len()
        } else {
            (index + tabs.len() - 1) % tabs.len()
        };
        tabs[next]
    }

    pub(super) fn from_value(value: &str) -> Option<Self> {
        ALL.into_iter().find(|tab| tab.value() == value)
    }
}

/// Every tab in the order the sidebar shows them.
const ALL: [SettingsTab; 15] = [
    SettingsTab::ProfileGroups,
    SettingsTab::Connection,
    SettingsTab::Proxies,
    SettingsTab::Appearance,
    SettingsTab::Terminal,
    SettingsTab::LocalShells,
    SettingsTab::Highlight,
    SettingsTab::Notifications,
    SettingsTab::Keymap,
    SettingsTab::Logging,
    SettingsTab::DataMigration,
    SettingsTab::Security,
    SettingsTab::Mcp,
    SettingsTab::General,
    SettingsTab::Updates,
];
