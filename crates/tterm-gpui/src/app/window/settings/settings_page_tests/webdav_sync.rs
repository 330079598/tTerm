//! Renders the sync card inside the WebDAV migration view and checks that its
//! body controls follow the enable switch.
//!
//! The stored statuses are seeded directly on the page entity, so the test
//! needs neither a server nor a database write.

use super::*;
use crate::settings::data_migration::{DataMigrationSetting, WEBDAV_VIEW_ID};
use tterm_core::backup::remote::{WebDavBackupSettings, WebDavBackupStatus};
use tterm_core::sync::collapsed_tabs::CollapsedTabsSyncScope;
use tterm_core::sync::{SyncSettings, SyncStatus};

/// The switch stays on the card whether sync is on or off.
const SYNC_SWITCH_ID: &str = "settings-data-migration-sync-enabled";

/// The body controls the card lays out only while sync is enabled.
const SYNC_BODY_IDS: [&str; 11] = [
    "settings-data-migration-sync-push-select",
    "settings-data-migration-sync-pull-select",
    "settings-data-migration-sync-info",
    "settings-data-migration-sync-Profiles",
    "settings-data-migration-sync-Secrets",
    "settings-data-migration-sync-Commands",
    "settings-data-migration-sync-KnownHosts",
    "settings-data-migration-sync-Settings",
    "settings-data-migration-sync-Themes",
    "settings-data-migration-sync-now",
    "settings-data-migration-sync-reset",
];

/// Opens settings on the WebDAV view and waits for the page to load both the
/// stored server and the stored sync status.
fn open_webdav_sync_page(cx: &mut TestAppContext) -> (Harness<'_>, Entity<DataMigrationSetting>) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    click_id(harness.visual, "settings-data-migration-view-webdav");
    wait_until("the WebDAV view to render", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.debug_bounds(WEBDAV_VIEW_ID).is_some()
    });
    let root = harness.root.clone();
    let data = harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .data_migration()
            .cloned()
            .expect("the data migration page is available")
    });
    wait_until("the WebDAV and sync status to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|_, cx| {
            let setting = data.read(cx);
            setting.webdav.is_some() && setting.sync.is_some() && setting.busy.is_none()
        })
    });
    (harness, data)
}

/// Stores a configured server and an enabled sync with representative
/// intervals, then renders the card.
fn seed_enabled_sync(harness: &mut Harness<'_>, data: &Entity<DataMigrationSetting>) {
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.webdav = Some(WebDavBackupStatus {
                settings: WebDavBackupSettings {
                    url: "https://dav.example.test/".to_string(),
                    username: "tester".to_string(),
                    ..Default::default()
                },
                has_password: true,
                has_backup_password: true,
                device_name: "test-device".to_string(),
            });
            setting.sync = Some(SyncStatus {
                settings: SyncSettings {
                    enabled: true,
                    push_interval_secs: 60,
                    pull_interval_mins: 15,
                    ..Default::default()
                },
                last_synced_at: Some(1_767_268_800_000),
                last_error: None,
            });
            cx.notify();
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn unconfigured_sync_card_explains_how_to_enable_sync(cx: &mut TestAppContext) {
    let (harness, _data) = open_webdav_sync_page(cx);

    assert!(
        harness
            .visual
            .debug_bounds("settings-data-migration-sync-unconfigured")
            .is_some(),
        "the unconfigured card explains how to enable sync"
    );
    assert!(
        harness.visual.debug_bounds(SYNC_SWITCH_ID).is_none(),
        "the enable switch is hidden until WebDAV is configured"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn sync_body_controls_follow_the_enabled_switch(cx: &mut TestAppContext) {
    let (mut harness, data) = open_webdav_sync_page(cx);
    seed_enabled_sync(&mut harness, &data);

    let missing = std::iter::once(SYNC_SWITCH_ID)
        .chain(SYNC_BODY_IDS)
        .filter(|id| harness.visual.debug_bounds(id).is_none())
        .collect::<Vec<_>>();
    assert!(
        missing.is_empty(),
        "the enabled sync card is missing {missing:?}"
    );

    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.sync.as_mut().unwrap().settings.enabled = false;
            cx.notify();
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert!(
        harness.visual.debug_bounds(SYNC_SWITCH_ID).is_some(),
        "the switch stays on the card while sync is off"
    );
    for id in SYNC_BODY_IDS {
        assert!(
            harness.visual.debug_bounds(id).is_none(),
            "{id} should be absent while sync is off"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn collapsed_tabs_category_and_scope_are_saved(cx: &mut TestAppContext) {
    let (mut harness, data) = open_webdav_sync_page(cx);
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1920.0), gpui_kit::px(2400.0)));
    seed_enabled_sync(&mut harness, &data);

    assert!(
        harness
            .visual
            .debug_bounds("settings-data-migration-sync-CollapsedTabs")
            .is_some(),
        "the Collapsed Tabs category chip is laid out"
    );
    assert!(
        harness
            .visual
            .debug_bounds("sync-collapsed-scope-pinned")
            .is_none(),
        "the scope row stays hidden until collapsed tabs are synced"
    );

    click_id(harness.visual, "settings-data-migration-sync-CollapsedTabs");
    wait_until("the Collapsed Tabs category to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.update(|_, cx| {
            data.read(cx).sync.as_ref().is_some_and(|sync| {
                sync.settings.selection.collapsed_tabs && data.read(cx).busy.is_none()
            })
        })
    });
    assert!(
        harness
            .visual
            .debug_bounds("sync-collapsed-scope-pinned")
            .is_some(),
        "the scope choices appear once collapsed tabs are synced"
    );
    assert!(
        harness
            .visual
            .debug_bounds("sync-collapsed-scope-all")
            .is_some(),
        "the All scope choice is laid out"
    );

    click_id(harness.visual, "sync-collapsed-scope-all");
    wait_until("the All collapsed-tabs scope to save", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.update(|_, cx| {
            data.read(cx).sync.as_ref().is_some_and(|sync| {
                sync.settings.selection.collapsed_tabs
                    && sync.settings.selection.collapsed_tabs_scope == CollapsedTabsSyncScope::All
                    && data.read(cx).busy.is_none()
            })
        })
    });

    harness.visual.update(|window, _| window.remove_window());
}
