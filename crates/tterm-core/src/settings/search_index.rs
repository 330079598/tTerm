//! The settings pages and their entries for settings search, derived from
//! `src/components/SettingsDialog/settingsSearchIndex.ts`.
//!
//! Both fields of an entry are i18n keys. A client translates them and
//! builds its search results; this module keeps the list of settings that
//! belong to pages it does not currently have open.
//!
//! GPUI renders terminals natively, so the WebView-only renderer choice and
//! hidden-renderer release delay are deliberately absent even though the
//! Tauri client still lists them.

mod entries;
#[cfg(test)]
mod tests;

/// One setting the settings search can find.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsSearchEntry {
    /// The i18n key whose translation is the setting's title.
    pub title: &'static str,
    /// The i18n key for the setting's description.
    pub description: Option<&'static str>,
}

/// One page in the settings sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsPage {
    /// The stable id used by search results and by the page's entries.
    pub value: &'static str,
    /// The i18n key for the page's sidebar label.
    pub label_key: &'static str,
    /// The fallback English label used until the translation is available.
    pub default_label: Option<&'static str>,
}

/// The pages in sidebar order.
pub const SETTINGS_PAGES: [SettingsPage; 15] = [
    SettingsPage {
        value: "profile-groups",
        label_key: "settings.profileGroups",
        default_label: Some("Groups"),
    },
    SettingsPage {
        value: "connection",
        label_key: "settings.connection",
        default_label: None,
    },
    SettingsPage {
        value: "proxies",
        label_key: "proxies.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "appearance",
        label_key: "settings.appearance",
        default_label: None,
    },
    SettingsPage {
        value: "terminal",
        label_key: "settings.terminal",
        default_label: Some("Terminal"),
    },
    SettingsPage {
        value: "shells",
        label_key: "localShells.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "highlight",
        label_key: "keywordHighlight.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "notifications",
        label_key: "notifications.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "keymap",
        label_key: "settings.keymap",
        default_label: None,
    },
    SettingsPage {
        value: "logging",
        label_key: "terminalLogging.title",
        default_label: None,
    },
    SettingsPage {
        value: "data-migration",
        label_key: "dataMigration.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "security",
        label_key: "settings.security",
        default_label: None,
    },
    SettingsPage {
        value: "mcp",
        label_key: "mcp.settings.sidebar",
        default_label: None,
    },
    SettingsPage {
        value: "general",
        label_key: "settings.general",
        default_label: None,
    },
    SettingsPage {
        value: "updates",
        label_key: "settings.updates",
        default_label: Some("Updates"),
    },
];

/// The settings each page holds, in the order the page shows them.
#[derive(Debug, Clone, Copy)]
pub struct SettingsPageIndex {
    /// The page id from [`SETTINGS_PAGES`].
    pub page: &'static str,
    /// The page's searchable settings.
    pub entries: &'static [SettingsSearchEntry],
}

/// The setting entries for every page the sidebar lists.
pub const SETTINGS_SEARCH_INDEX: [SettingsPageIndex; 15] = [
    SettingsPageIndex {
        page: "profile-groups",
        entries: entries::PROFILE_GROUPS,
    },
    SettingsPageIndex {
        page: "connection",
        entries: entries::CONNECTION,
    },
    SettingsPageIndex {
        page: "proxies",
        entries: entries::PROXIES,
    },
    SettingsPageIndex {
        page: "appearance",
        entries: entries::APPEARANCE,
    },
    SettingsPageIndex {
        page: "terminal",
        entries: entries::TERMINAL,
    },
    SettingsPageIndex {
        page: "shells",
        entries: entries::SHELLS,
    },
    SettingsPageIndex {
        page: "highlight",
        entries: entries::HIGHLIGHT,
    },
    SettingsPageIndex {
        page: "notifications",
        entries: entries::NOTIFICATIONS,
    },
    SettingsPageIndex {
        page: "keymap",
        entries: entries::KEYMAP,
    },
    SettingsPageIndex {
        page: "logging",
        entries: entries::LOGGING,
    },
    SettingsPageIndex {
        page: "data-migration",
        entries: entries::DATA_MIGRATION,
    },
    SettingsPageIndex {
        page: "security",
        entries: entries::SECURITY,
    },
    SettingsPageIndex {
        page: "mcp",
        entries: entries::MCP,
    },
    SettingsPageIndex {
        page: "general",
        entries: entries::GENERAL,
    },
    SettingsPageIndex {
        page: "updates",
        entries: entries::UPDATES,
    },
];

/// The searchable entries of one page, or an empty slice for an unknown id.
pub fn entries_for_page(page: &str) -> &'static [SettingsSearchEntry] {
    SETTINGS_SEARCH_INDEX
        .iter()
        .find(|index| index.page == page)
        .map_or(&[], |index| index.entries)
}
