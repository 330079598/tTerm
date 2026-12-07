//! The settings search over the entries the native page implements.
//!
//! The ranking and the list of pages come from `tterm-core`'s settings
//! search index, shared with the Tauri client. A page is only listable here
//! when its setting is actually rendered; the rest of the shared index stays
//! out until those pages exist.

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::settings::search::{SettingsSearchResult, search_settings};
use tterm_core::settings::search_index::entries_for_page;

use crate::locale::Locale;

/// The profile groups page, the first page in the sidebar.
pub(super) const PROFILE_GROUPS_PAGE_VALUE: &str = "profile-groups";
/// The connection page.
pub(super) const CONNECTION_PAGE_VALUE: &str = "connection";
/// The proxies page.
pub(super) const PROXIES_PAGE_VALUE: &str = "proxies";
/// The appearance page.
pub(super) const APPEARANCE_PAGE_VALUE: &str = "appearance";
/// The Terminal page, the route's default.
pub(super) const TERMINAL_PAGE_VALUE: &str = "terminal";
/// The local-shells page.
pub(super) const LOCAL_SHELLS_PAGE_VALUE: &str = "shells";
/// The keyword highlighting page.
pub(super) const HIGHLIGHT_PAGE_VALUE: &str = "highlight";
/// The notifications page.
pub(super) const NOTIFICATIONS_PAGE_VALUE: &str = "notifications";
/// The keyboard shortcuts page.
pub(super) const KEYMAP_PAGE_VALUE: &str = "keymap";
/// The data migration page.
pub(super) const DATA_MIGRATION_PAGE_VALUE: &str = "data-migration";
/// The security page.
pub(super) const SECURITY_PAGE_VALUE: &str = "security";
/// The general page: language, SFTP defaults, startup restore and closing.
pub(super) const GENERAL_PAGE_VALUE: &str = "general";

/// Pages this client implements, in sidebar order.
const PAGES: &[(&str, TranslationKey)] = &[
    (PROFILE_GROUPS_PAGE_VALUE, keys::profile_groups::SIDEBAR),
    (CONNECTION_PAGE_VALUE, keys::connection::SETTINGS_CONNECTION),
    (PROXIES_PAGE_VALUE, keys::proxies::SIDEBAR),
    (APPEARANCE_PAGE_VALUE, keys::SETTINGS_APPEARANCE),
    (TERMINAL_PAGE_VALUE, keys::SETTINGS_TERMINAL),
    (LOCAL_SHELLS_PAGE_VALUE, keys::LOCAL_SHELLS_SIDEBAR),
    (HIGHLIGHT_PAGE_VALUE, keys::highlight::SIDEBAR),
    (NOTIFICATIONS_PAGE_VALUE, keys::notifications::SIDEBAR),
    (KEYMAP_PAGE_VALUE, keys::keymap::SIDEBAR),
    (DATA_MIGRATION_PAGE_VALUE, keys::DATA_MIGRATION_SIDEBAR),
    (SECURITY_PAGE_VALUE, keys::security::SIDEBAR),
    (GENERAL_PAGE_VALUE, keys::general::SIDEBAR),
];

/// Settings that exist in this client, with the page that owns them.
///
/// Each key must also appear in the shared index; the test below keeps the
/// lists from drifting apart.
const IMPLEMENTED: &[(&str, TranslationKey, Option<TranslationKey>)] = &[
    (
        PROFILE_GROUPS_PAGE_VALUE,
        keys::profile_groups::TITLE,
        Some(keys::profile_groups::PAGE_DESCRIPTION),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_RECONNECT,
        Some(keys::CONNECTION_RECONNECT_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_AUTO_RECONNECT,
        Some(keys::CONNECTION_AUTO_RECONNECT_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_MAX_ATTEMPTS,
        Some(keys::CONNECTION_MAX_ATTEMPTS_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_TYPING,
        Some(keys::CONNECTION_TYPING_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_PREDICTIVE_ECHO,
        Some(keys::CONNECTION_PREDICTIVE_ECHO_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD,
        Some(keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_SHELL_INTEGRATION,
        Some(keys::CONNECTION_SHELL_INTEGRATION_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_SSH_SHELL_INTEGRATION,
        Some(keys::CONNECTION_SSH_SHELL_INTEGRATION_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_JUMP_HOST,
        Some(keys::CONNECTION_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_SHOW_JUMP_HOST,
        Some(keys::CONNECTION_SHOW_JUMP_HOST_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_SUDO_AUTOFILL,
        Some(keys::CONNECTION_SUDO_AUTOFILL_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_PASSWORD_FEEDBACK,
        Some(keys::CONNECTION_PASSWORD_FEEDBACK_DESC),
    ),
    (CONNECTION_PAGE_VALUE, keys::CONNECTION_SUDO_PATTERNS, None),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_MONITOR,
        Some(keys::CONNECTION_MONITOR_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_MONITOR_INTERVAL,
        Some(keys::CONNECTION_MONITOR_INTERVAL_DESC),
    ),
    (
        CONNECTION_PAGE_VALUE,
        keys::CONNECTION_MONITOR_METRICS,
        Some(keys::CONNECTION_MONITOR_METRICS_DESC),
    ),
    (
        PROXIES_PAGE_VALUE,
        keys::proxies::TITLE,
        Some(keys::proxies::DESCRIPTION),
    ),
    (PROXIES_PAGE_VALUE, keys::proxies::DEFAULT_TITLE, None),
    (
        APPEARANCE_PAGE_VALUE,
        keys::THEME_TITLE,
        Some(keys::THEME_DESCRIPTION),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::THEME_FOLLOW_SYSTEM,
        Some(keys::THEME_FOLLOW_SYSTEM_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::THEME_PRESETS,
        None,
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::INTERFACE,
        Some(keys::window_appearance::INTERFACE_SCALE_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::INTERFACE_SCALE,
        Some(keys::window_appearance::INTERFACE_SCALE_RANGE),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::UI_STYLE,
        Some(keys::window_appearance::UI_STYLE_DESC),
    ),
    (APPEARANCE_PAGE_VALUE, keys::window_appearance::WINDOW, None),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::WINDOW_BLUR,
        Some(keys::window_appearance::WINDOW_BLUR_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::WINDOW_BLUR_MATERIAL,
        Some(keys::window_appearance::WINDOW_BLUR_MATERIAL_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::WINDOW_BLUR_RADIUS,
        Some(keys::window_appearance::WINDOW_BLUR_RADIUS_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::WINDOW_OPACITY,
        Some(keys::window_appearance::WINDOW_OPACITY_DESC),
    ),
    (APPEARANCE_PAGE_VALUE, keys::tab_appearance::TAB_WIDTH, None),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_WIDTH_MODE,
        Some(keys::tab_appearance::TAB_WIDTH_MODE_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_STANDARD_WIDTH,
        None,
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_HOVER_TOOLTIP,
        None,
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW,
        Some(keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_ICONS_TITLE,
        Some(keys::tab_appearance::TAB_ICONS_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_ICONS_SHOW,
        Some(keys::tab_appearance::TAB_ICONS_SHOW_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_ICONS_AGENTS,
        Some(keys::tab_appearance::TAB_ICONS_AGENTS_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::TAB_ICONS_BY_SHELL,
        Some(keys::tab_appearance::TAB_ICONS_BY_SHELL_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::AGENT_INDICATOR_TITLE,
        Some(keys::tab_appearance::AGENT_INDICATOR_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::AGENT_INDICATOR_WORKING,
        Some(keys::tab_appearance::AGENT_INDICATOR_WORKING_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::tab_appearance::AGENT_INDICATOR_WAITING,
        Some(keys::tab_appearance::AGENT_INDICATOR_WAITING_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::PANES,
        Some(keys::window_appearance::PANES_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::PANE_HEADERS,
        Some(keys::window_appearance::PANE_HEADERS_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::window_appearance::DIM_INACTIVE_PANES,
        Some(keys::window_appearance::DIM_INACTIVE_PANES_DESC),
    ),
    (
        APPEARANCE_PAGE_VALUE,
        keys::LAYOUT_TEMPLATES_SAVED,
        Some(keys::window_appearance::LAYOUT_TEMPLATES_DESC),
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_TEXT_RENDERING,
        Some(keys::FONT_SETTINGS_TEXT_RENDERING_DESC),
    ),
    (TERMINAL_PAGE_VALUE, keys::FONT_SETTINGS_FONT_FAMILY, None),
    (TERMINAL_PAGE_VALUE, keys::FONT_SETTINGS_FONT_SIZE, None),
    (TERMINAL_PAGE_VALUE, keys::FONT_SETTINGS_LINE_HEIGHT, None),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_LETTER_SPACING,
        Some(keys::FONT_SETTINGS_SPACING_DESC),
    ),
    (TERMINAL_PAGE_VALUE, keys::FONT_SETTINGS_CURSOR_STYLE, None),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_MAC_OPTION_IS_META,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_CONFIRM_MULTILINE_PASTE,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_COPY_ON_SELECT,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_RIGHT_CLICK_PASTE,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_OSC52_CLIPBOARD_WRITE,
        None,
    ),
    (TERMINAL_PAGE_VALUE, keys::FONT_SETTINGS_COMMAND_MARKS, None),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_LOCAL_SHELL_INTEGRATION,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_SCROLLBACK_LINES,
        None,
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_TERMINAL_PADDING,
        Some(keys::FONT_SETTINGS_TERMINAL_PADDING_DESC),
    ),
    (
        TERMINAL_PAGE_VALUE,
        keys::FONT_SETTINGS_PREVIEW,
        Some(keys::FONT_SETTINGS_PREVIEW_DESC),
    ),
    (
        LOCAL_SHELLS_PAGE_VALUE,
        keys::LOCAL_SHELLS_TITLE,
        Some(keys::LOCAL_SHELLS_DESCRIPTION),
    ),
    (
        LOCAL_SHELLS_PAGE_VALUE,
        keys::LOCAL_SHELLS_LIST_TITLE,
        Some(keys::LOCAL_SHELLS_LIST_DESCRIPTION),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::TITLE,
        Some(keys::highlight::DESCRIPTION),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::ENABLED,
        Some(keys::highlight::ENABLED_DESC),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::DEFAULT_SET,
        Some(keys::highlight::DEFAULT_SET_DESC),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::ALTERNATE_SCREEN,
        Some(keys::highlight::ALTERNATE_SCREEN_DESC),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::SETS,
        Some(keys::highlight::SETS_DESC),
    ),
    (
        HIGHLIGHT_PAGE_VALUE,
        keys::highlight::PREVIEW,
        Some(keys::highlight::PREVIEW_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::TITLE,
        Some(keys::notifications::DESCRIPTION),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::ENABLED,
        Some(keys::notifications::ENABLED_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::SOUND,
        Some(keys::notifications::SOUND_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::TOAST_MAX_VISIBLE,
        Some(keys::notifications::TOAST_MAX_VISIBLE_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::EVENTS,
        Some(keys::notifications::EVENTS_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::COMMAND_FINISHED_SETTING,
        Some(keys::notifications::COMMAND_FINISHED_SETTING_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::TERMINAL_REQUESTS,
        Some(keys::notifications::TERMINAL_REQUESTS_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::AGENTS_TITLE,
        Some(keys::notifications::AGENTS_DESCRIPTION),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::AGENTS_NOTIFY_WAITING,
        Some(keys::notifications::AGENTS_NOTIFY_WAITING_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::AGENTS_NOTIFY_DONE,
        Some(keys::notifications::AGENTS_NOTIFY_DONE_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::BELL_SECTION,
        None,
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::BELL_STYLE,
        Some(keys::notifications::BELL_STYLE_DESC),
    ),
    (
        NOTIFICATIONS_PAGE_VALUE,
        keys::notifications::BELL_NOTIFY,
        Some(keys::notifications::BELL_NOTIFY_DESC),
    ),
    (
        KEYMAP_PAGE_VALUE,
        keys::keymap::TITLE,
        Some(keys::keymap::DESCRIPTION),
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_AUTOMATIC_TITLE,
        None,
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_EXPORT_TITLE,
        None,
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_WEBDAV_TITLE,
        None,
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_SYNC_TITLE,
        None,
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_IMPORT_TITLE,
        None,
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_HISTORY_TITLE,
        Some(keys::DATA_MIGRATION_HISTORY_DESCRIPTION),
    ),
    (
        SECURITY_PAGE_VALUE,
        keys::security::VAULT_TITLE,
        Some(keys::security::VAULT_DESCRIPTION),
    ),
    (SECURITY_PAGE_VALUE, keys::security::STORAGE_MODE, None),
    (SECURITY_PAGE_VALUE, keys::security::CHANGE_PASSWORD, None),
    (
        SECURITY_PAGE_VALUE,
        keys::security::PROMPT_UNLOCK_ON_STARTUP,
        Some(keys::security::PROMPT_UNLOCK_ON_STARTUP_DESCRIPTION),
    ),
    (
        SECURITY_PAGE_VALUE,
        keys::security::SAVED_PASSWORDS,
        Some(keys::security::SAVED_PASSWORDS_DESCRIPTION),
    ),
    (
        SECURITY_PAGE_VALUE,
        keys::security::KEYS_TITLE,
        Some(keys::security::KEYS_DESCRIPTION),
    ),
    (
        SECURITY_PAGE_VALUE,
        keys::security::KNOWN_HOSTS_TITLE,
        Some(keys::security::KNOWN_HOSTS_DESCRIPTION),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::LANGUAGE_TITLE,
        Some(keys::general::LANGUAGE_DESCRIPTION),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_TITLE,
        Some(keys::general::SFTP_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_START_DIRECTORY,
        Some(keys::general::SFTP_START_DIRECTORY_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_PASTE_UPLOAD,
        Some(keys::general::SFTP_PASTE_UPLOAD_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_TRANSFER_PARALLELISM,
        Some(keys::general::SFTP_TRANSFER_PARALLELISM_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_UPLOAD_LIMIT,
        Some(keys::general::SFTP_UPLOAD_LIMIT_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_DOWNLOAD_LIMIT,
        Some(keys::general::SFTP_DOWNLOAD_LIMIT_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::SFTP_EXTERNAL_UPLOAD,
        Some(keys::general::SFTP_EXTERNAL_UPLOAD_DESC),
    ),
    (GENERAL_PAGE_VALUE, keys::general::STARTUP_TITLE, None),
    (
        GENERAL_PAGE_VALUE,
        keys::general::RESTORE_ALL_CONNECTIONS,
        Some(keys::general::RESTORE_ALL_CONNECTIONS_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::RESTORE_TERMINAL_CONTENT,
        Some(keys::general::RESTORE_TERMINAL_CONTENT_DESC),
    ),
    (GENERAL_PAGE_VALUE, keys::general::BACKGROUND_TITLE, None),
    (
        GENERAL_PAGE_VALUE,
        keys::general::CLOSE_BEHAVIOR,
        Some(keys::general::CLOSE_BEHAVIOR_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::system_integration::TITLE,
        Some(keys::system_integration::DESCRIPTION),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::system_integration::SHELL_COMMAND,
        None,
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::system_integration::FOLDER_MENU,
        None,
    ),
    (GENERAL_PAGE_VALUE, keys::about::SETTINGS_MAINTENANCE, None),
    (
        GENERAL_PAGE_VALUE,
        keys::about::SETTINGS_CLEAR_SESSION,
        Some(keys::about::SETTINGS_CLEAR_SESSION_DESC),
    ),
    (GENERAL_PAGE_VALUE, keys::about::SETTINGS_ABOUT, None),
];

/// Settings this client renders that the shared index does not list yet.
///
/// The index mirrors the search the Tauri client offers, which does not
/// include these rows, so they are added beside it instead of being dropped
/// by its membership filter.
const NATIVE_ONLY: &[(&str, TranslationKey, Option<TranslationKey>)] = &[(
    GENERAL_PAGE_VALUE,
    keys::general::RESUME_AGENT_SESSIONS,
    Some(keys::general::RESUME_AGENT_SESSIONS_DESC),
)];

/// The System integration entries, which only macOS and Windows offer.
const SYSTEM_INTEGRATION_ENTRIES: [TranslationKey; 3] = [
    keys::system_integration::TITLE,
    keys::system_integration::SHELL_COMMAND,
    keys::system_integration::FOLDER_MENU,
];

/// The pages and settings a search may list.
pub(super) fn items(locale: &Locale) -> Vec<SettingsSearchResult> {
    items_on_platform(
        locale,
        cfg!(target_os = "macos"),
        cfg!(target_os = "windows"),
    )
}

fn items_on_platform(locale: &Locale, macos: bool, windows: bool) -> Vec<SettingsSearchResult> {
    let mut items = Vec::new();
    for (page, label) in PAGES {
        let label = text(locale, *label);
        items.push(SettingsSearchResult {
            tab: (*page).to_string(),
            tab_label: label.clone(),
            title: label,
            description: None,
            is_page: true,
        });
    }
    // The shared index decides which page owns an entry and in what order.
    // Only the entries that this client implements survive the filter; the
    // native-only rows are already known to be rendered here.
    let indexed = IMPLEMENTED.iter().map(|entry| (entry, true));
    let native = NATIVE_ONLY.iter().map(|entry| (entry, false));
    for ((page, title, description), shared) in indexed.chain(native) {
        if *title == keys::FONT_SETTINGS_MAC_OPTION_IS_META && !macos {
            continue;
        }
        if *title == keys::FONT_SETTINGS_LOCAL_SHELL_INTEGRATION && windows {
            continue;
        }
        if SYSTEM_INTEGRATION_ENTRIES.contains(title) && !(macos || windows) {
            continue;
        }
        if shared
            && !entries_for_page(page)
                .iter()
                .any(|entry| entry.title == title.as_str())
        {
            continue;
        }
        let Some(tab_label) = items
            .iter()
            .find(|item| item.is_page && item.tab == *page)
            .map(|item| item.tab_label.clone())
        else {
            continue;
        };
        items.push(SettingsSearchResult {
            tab: (*page).to_string(),
            tab_label,
            title: text(locale, *title),
            description: description.map(|key| text(locale, key)),
            is_page: false,
        });
    }
    items
}

/// Ranks the implemented settings for a query.
pub(super) fn results(locale: &Locale, query: &str) -> Vec<SettingsSearchResult> {
    search_settings(&items(locale), query)
}

/// The translated result count.
pub(super) fn count_text(locale: &Locale, count: usize) -> String {
    let request = TranslationRequest::new(keys::SETTINGS_SEARCH_COUNT).count(count as f64);
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate the settings result count: {error}");
        count.to_string()
    })
}

/// The translated no-match message with the query filled in.
pub(super) fn empty_text(locale: &Locale, query: &str) -> String {
    let query = query.trim();
    let arguments = [("query", ArgumentValue::Text(query))];
    let request = TranslationRequest::new(keys::SETTINGS_SEARCH_EMPTY).arguments(&arguments);
    locale.translate(request).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate the empty settings search: {error}");
        keys::SETTINGS_SEARCH_EMPTY.as_str().to_string()
    })
}

pub(super) fn text(locale: &Locale, key: TranslationKey) -> String {
    locale.text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a settings label: {error}");
        key.as_str().to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tterm_core::settings::search_index::SETTINGS_PAGES;

    #[test]
    fn every_searchable_setting_exists_in_the_shared_index() {
        for (page, title, _) in IMPLEMENTED {
            assert!(
                entries_for_page(page)
                    .iter()
                    .any(|entry| entry.title == title.as_str()),
                "{} is not in the shared settings index",
                title.as_str()
            );
        }
    }

    #[test]
    fn the_transfer_settings_are_searchable() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let titles = |query: &str| {
            results(&locale, query)
                .into_iter()
                .map(|result| result.title)
                .collect::<Vec<_>>()
        };

        assert!(titles("parallel transfer").contains(&"Parallel transfer channels".to_string()));
        let limits = titles("speed limit");
        assert!(limits.contains(&"Upload speed limit".to_string()));
        assert!(limits.contains(&"Download speed limit".to_string()));
    }

    #[test]
    fn resume_agent_sessions_is_searchable() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let titles = results(&locale, "resume ai")
            .into_iter()
            .map(|result| result.title)
            .collect::<Vec<_>>();
        assert!(
            titles.contains(&"Resume AI sessions after a restart".to_string()),
            "the General page's resume row is searchable: {titles:?}"
        );
    }

    #[test]
    fn mac_option_is_only_searchable_on_macos() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let title = "Use Option as Meta key";
        assert!(
            items_on_platform(&locale, true, false)
                .iter()
                .any(|item| item.title == title)
        );
        assert!(
            !items_on_platform(&locale, false, false)
                .iter()
                .any(|item| item.title == title)
        );
    }

    #[test]
    fn every_page_is_in_the_shared_sidebar() {
        for (value, label_key) in PAGES {
            let page = SETTINGS_PAGES
                .iter()
                .find(|page| page.value == *value)
                .expect("the implemented page is missing from the shared sidebar");
            assert_eq!(page.label_key, label_key.as_str());
        }
    }
}
