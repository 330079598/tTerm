//! The settings search over the entries the native page implements.
//!
//! The ranking and the list of pages come from `tterm-core`'s settings
//! search index, shared with the Tauri client. A page is only listable here
//! when its setting is actually rendered; the rest of the shared index stays
//! out until those pages exist.

mod implemented;

use implemented::IMPLEMENTED;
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
/// The logging page.
pub(super) const LOGGING_PAGE_VALUE: &str = "logging";
/// The data migration page.
pub(super) const DATA_MIGRATION_PAGE_VALUE: &str = "data-migration";
/// The security page.
pub(super) const SECURITY_PAGE_VALUE: &str = "security";
/// The AI access (MCP) page.
pub(super) const MCP_PAGE_VALUE: &str = "mcp";
/// The general page: language, SFTP defaults and editor, ZMODEM, startup
/// restore, closing and the hidden-window policy.
pub(super) const GENERAL_PAGE_VALUE: &str = "general";
/// The updates page: the release channel, automatic checks and the manual
/// check.
pub(super) const UPDATES_PAGE_VALUE: &str = "updates";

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
    (LOGGING_PAGE_VALUE, keys::logging_settings::SIDEBAR),
    (DATA_MIGRATION_PAGE_VALUE, keys::DATA_MIGRATION_SIDEBAR),
    (SECURITY_PAGE_VALUE, keys::security::SIDEBAR),
    (MCP_PAGE_VALUE, keys::mcp::SIDEBAR),
    (GENERAL_PAGE_VALUE, keys::general::SIDEBAR),
    (UPDATES_PAGE_VALUE, keys::updates::SETTINGS_UPDATES),
];

/// Settings this client renders that the shared index does not list yet.
///
/// The index mirrors the search the Tauri client offers, which does not
/// include these rows, so they are added beside it instead of being dropped
/// by its membership filter.
const NATIVE_ONLY: &[(&str, TranslationKey, Option<TranslationKey>)] = &[
    (
        GENERAL_PAGE_VALUE,
        keys::general::RESUME_AGENT_SESSIONS,
        Some(keys::general::RESUME_AGENT_SESSIONS_DESC),
    ),
    (
        GENERAL_PAGE_VALUE,
        keys::general::TRAY_AGENT_ANIMATION,
        Some(keys::general::TRAY_AGENT_ANIMATION_DESC),
    ),
    (
        DATA_MIGRATION_PAGE_VALUE,
        keys::DATA_MIGRATION_SYNC_CATEGORY_COLLAPSED_TABS,
        Some(keys::DATA_MIGRATION_SYNC_COLLAPSED_SCOPE),
    ),
];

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
        // The throttling policy only exists on macOS, where the window applies
        // it, so the other platforms must not list a row they never render.
        if *title == keys::general::BACKGROUND_THROTTLING && !macos {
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
    fn smooth_cursor_animation_and_trail_are_searchable() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let titles = |query: &str| {
            results(&locale, query)
                .into_iter()
                .map(|result| result.title)
                .collect::<Vec<_>>()
        };

        assert!(
            titles("smooth cursor").contains(&"Smooth Cursor Movement".to_string()),
            "the smooth cursor mode is searchable: {:?}",
            titles("smooth cursor")
        );
        assert!(
            titles("cursor trail").contains(&"Cursor Trail".to_string()),
            "the cursor trail switch is searchable: {:?}",
            titles("cursor trail")
        );
        assert!(
            titles("cursor blink").contains(&"Cursor Blink".to_string()),
            "the cursor blink switch is searchable: {:?}",
            titles("cursor blink")
        );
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
    fn the_zmodem_and_external_editor_settings_are_searchable() {
        use tterm_core::i18n::language::Language;

        let titles = |locale: &Locale, query: &str| {
            results(locale, query)
                .into_iter()
                .map(|result| result.title)
                .collect::<Vec<_>>()
        };
        let english = Locale::new(Language::En);
        assert!(titles(&english, "zmodem").contains(&"ZMODEM".to_string()));
        assert!(
            titles(&english, "auto-detect zmodem")
                .contains(&"Auto-detect ZMODEM transfers".to_string())
        );
        assert!(titles(&english, "download directory").contains(&"Download directory".to_string()));
        assert!(titles(&english, "external editor").contains(&"External editor".to_string()));

        let chinese = Locale::new(Language::Zh);
        assert!(titles(&chinese, "ZMODEM").contains(&"ZMODEM".to_string()));
        assert!(titles(&chinese, "外部编辑器").contains(&"外部编辑器".to_string()));
        assert!(titles(&chinese, "下载目录").contains(&"下载目录".to_string()));
    }

    #[test]
    fn collapsed_and_pinned_tabs_sync_is_searchable() {
        use tterm_core::i18n::language::Language;

        let english = Locale::new(Language::En);
        for query in ["collapsed", "pinned"] {
            let found = results(&english, query).into_iter().any(|result| {
                result.tab == DATA_MIGRATION_PAGE_VALUE && result.title == "Collapsed & pinned tabs"
            });
            assert!(
                found,
                "searching {query:?} finds the collapsed tabs sync setting"
            );
        }

        let chinese = Locale::new(Language::Zh);
        for query in ["收起", "收藏"] {
            let found = results(&chinese, query).into_iter().any(|result| {
                result.tab == DATA_MIGRATION_PAGE_VALUE && result.title == "已收起与收藏的标签页"
            });
            assert!(
                found,
                "searching {query:?} finds the collapsed tabs sync setting"
            );
        }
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
    fn background_throttling_is_only_searchable_on_macos() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let title = text(&locale, keys::general::BACKGROUND_THROTTLING);
        assert!(
            items_on_platform(&locale, true, false)
                .iter()
                .any(|item| item.title == title)
        );
        assert!(
            !items_on_platform(&locale, false, false)
                .iter()
                .any(|item| item.title == title),
            "a platform without the row must not list it"
        );
    }

    #[test]
    fn the_tray_animation_switch_is_searchable_on_every_platform() {
        use tterm_core::i18n::language::Language;

        let locale = Locale::new(Language::En);
        let title = text(&locale, keys::general::TRAY_AGENT_ANIMATION);
        let listed = |macos, windows| {
            items_on_platform(&locale, macos, windows)
                .iter()
                .any(|item| item.title == title)
        };
        assert!(listed(true, false) && listed(false, true) && listed(false, false));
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
