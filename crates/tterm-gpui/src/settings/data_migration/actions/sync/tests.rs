use std::collections::HashSet;

use tterm_core::i18n::catalogue::Catalogue;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::sync::SyncSettings;
use tterm_core::sync::collapsed_tabs::CollapsedTabsSyncScope;

use super::{
    changed_categories_text, sync_category_name_key, sync_locked_retry, toggled_enabled_settings,
    toggled_sync_category_settings, with_collapsed_scope, with_pull_interval, with_push_interval,
};
use crate::settings::data_migration::SyncCategory;
use crate::settings::data_migration::vault::VaultRetry;

#[test]
fn toggling_categories_keeps_passwords_with_their_profiles() {
    let saved = SyncSettings::default();

    let without_profiles = toggled_sync_category_settings(&saved, SyncCategory::Profiles);
    assert!(!without_profiles.selection.profiles);
    assert!(!without_profiles.selection.secrets);

    let with_secrets = toggled_sync_category_settings(&without_profiles, SyncCategory::Secrets);
    assert!(with_secrets.selection.secrets);
    assert!(with_secrets.selection.profiles);

    let without_secrets = toggled_sync_category_settings(&with_secrets, SyncCategory::Secrets);
    assert!(!without_secrets.selection.secrets);
    assert!(
        without_secrets.selection.profiles,
        "removing passwords keeps the profiles they needed"
    );
}

#[test]
fn a_category_toggle_leaves_the_saved_settings_alone() {
    let saved = SyncSettings::default();

    let next = toggled_sync_category_settings(&saved, SyncCategory::Commands);

    assert!(!next.selection.commands);
    assert!(next.selection.profiles);
    assert!(next.selection.secrets);
    assert!(saved.selection.commands);
    assert!(saved.selection.profiles);
    assert!(saved.selection.secrets);
}

#[test]
fn collapsed_tabs_category_and_scope_keep_their_selection() {
    let saved = SyncSettings::default();
    assert!(!saved.selection.collapsed_tabs);
    assert_eq!(
        saved.selection.collapsed_tabs_scope,
        CollapsedTabsSyncScope::Pinned
    );

    let enabled = toggled_sync_category_settings(&saved, SyncCategory::CollapsedTabs);
    assert!(enabled.selection.collapsed_tabs);
    assert!(!saved.selection.collapsed_tabs);

    let all = with_collapsed_scope(&enabled, CollapsedTabsSyncScope::All);
    assert_eq!(
        all.selection.collapsed_tabs_scope,
        CollapsedTabsSyncScope::All
    );
    assert_eq!(
        enabled.selection.collapsed_tabs_scope,
        CollapsedTabsSyncScope::Pinned
    );
}

#[test]
fn enabling_sync_syncs_after_the_save_and_disabling_does_not() {
    let disabled = SyncSettings::default();
    assert!(!disabled.enabled);

    let (enabled, sync_after_save) = toggled_enabled_settings(&disabled);
    assert!(enabled.enabled);
    assert!(sync_after_save);
    assert!(!disabled.enabled);

    let (disabled_again, sync_after_save) = toggled_enabled_settings(&enabled);
    assert!(!disabled_again.enabled);
    assert!(!sync_after_save);
    assert!(enabled.enabled);
}

#[test]
fn interval_changes_leave_the_saved_settings_alone() {
    let saved = SyncSettings::default();

    let pushed = with_push_interval(&saved, 900);
    assert_eq!(pushed.push_interval_secs, 900);
    assert_eq!(pushed.pull_interval_mins, saved.pull_interval_mins);
    assert_eq!(saved.push_interval_secs, 30);

    let pulled = with_pull_interval(&saved, 60);
    assert_eq!(pulled.pull_interval_mins, 60);
    assert_eq!(pulled.push_interval_secs, saved.push_interval_secs);
    assert_eq!(saved.pull_interval_mins, 5);
}

#[test]
fn every_sync_outcome_category_has_its_own_label_key() {
    let categories = [
        "profiles",
        "profileGroups",
        "tunnels",
        "proxies",
        "secrets",
        "commands",
        "knownHosts",
        "settings",
        "monitorRecording",
        "themes",
        "serialSends",
        "collapsedTabsPinned",
        "collapsedTabsRecent",
    ];
    let keys = categories
        .into_iter()
        .map(|category| {
            sync_category_name_key(category)
                .unwrap_or_else(|| panic!("{category} has no label key"))
        })
        .collect::<Vec<_>>();

    let distinct = keys.iter().copied().collect::<HashSet<_>>();
    assert_eq!(distinct.len(), categories.len());
    for (category, key) in categories.into_iter().zip(keys) {
        assert_eq!(
            key.as_str(),
            format!("dataMigration.sync.categoryNames.{category}")
        );
    }
    assert_eq!(sync_category_name_key("somethingNew"), None);
}

#[test]
fn changed_categories_join_their_labels_and_keep_unknown_names() {
    let changed = [
        "profiles".to_string(),
        "somethingNew".to_string(),
        "themes".to_string(),
    ];

    let text = changed_categories_text(&changed, ", ", |key| key.as_str().to_string());

    assert_eq!(
        text,
        "dataMigration.sync.categoryNames.profiles, somethingNew, \
         dataMigration.sync.categoryNames.themes"
    );
}

#[test]
fn a_locked_outcome_keeps_the_sync_retry() {
    assert_eq!(sync_locked_retry("locked"), Some(VaultRetry::Sync));
    for state in ["synced", "busy", "unchanged", "idle", ""] {
        assert_eq!(sync_locked_retry(state), None, "{state}");
    }
}

#[test]
fn no_changed_categories_produce_no_list() {
    assert_eq!(
        changed_categories_text(&[], ", ", |key| key.as_str().to_string()),
        ""
    );
}

#[test]
fn collapsed_tabs_changed_names_use_their_labels() {
    let catalogue = Catalogue::embedded().expect("embedded catalogue");
    let changed = [
        "collapsedTabsPinned".to_string(),
        "collapsedTabsRecent".to_string(),
    ];
    let text = changed_categories_text(&changed, ", ", |key| {
        catalogue
            .translate(Language::En, TranslationRequest::new(key))
            .expect("category label")
    });
    assert_eq!(text, "Favorite collapsed tabs, Collapsed tabs");
}

#[test]
fn the_changed_message_names_the_categories_the_outcome_reported() {
    let catalogue = Catalogue::embedded().expect("embedded catalogue");
    let changed = ["profiles".to_string(), "proxies".to_string()];
    let categories = changed_categories_text(&changed, ", ", |key| {
        catalogue
            .translate(Language::En, TranslationRequest::new(key))
            .expect("category label")
    });
    let arguments = [("categories", ArgumentValue::Text(&categories))];

    let message = catalogue
        .translate(
            Language::En,
            TranslationRequest::new(keys::DATA_MIGRATION_SYNC_CHANGED).arguments(&arguments),
        )
        .expect("changed message");

    assert_eq!(message, "Updated from other devices: profiles, proxies.");
}
