use gpui_kit::{InputEvent as _, ScrollDelta, ScrollEvent, point};

use super::*;
use crate::settings::data_migration::{
    BACKUP_NOW_BUTTON_ID, BACKUP_VIEW_ID, BusyAction, CONFIRMATION_ID, DataMigrationSetting,
    HISTORY_VIEW_ID, IMPORT_BUTTON_ID, IMPORT_VIEW_ID, NOTICE_ID, PendingConfirmation,
    REMOTE_BACKUPS_CARD_ID, REMOTE_DELETE_PREFIX, REMOTE_DELETE_SELECTED_ID,
    REMOTE_DOWNLOAD_PREFIX, REMOTE_EMPTY_ID, REMOTE_LIST_ERROR_ID, REMOTE_LOCKED_ID,
    REMOTE_REFRESH_ID, REMOTE_RESTORE_PREFIX, REMOTE_ROW_PREFIX, REMOTE_SELECT_ALL_ID,
    REMOTE_SELECT_PREFIX, REMOTE_UNCONFIGURED_ID, WEBDAV_VIEW_ID,
};
use tterm_core::backup::remote::{RemoteBackupEntry, WebDavBackupSettings, WebDavBackupStatus};

/// The two server files the remote list shows in these tests.
const FIRST_REMOTE: &str = "tterm-test-device-20260101-120000.tterm-backup";
const SECOND_REMOTE: &str = "tterm-other-device-20260102-120000.tterm-backup";

#[gpui_kit::test]
fn migration_tabs_load_core_services_from_window_clicks(cx: &mut TestAppContext) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    wait_until("the automatic backup controls to replace Loading", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds("settings-data-migration-auto-Settings")
            .is_some()
    });
    let tabs = page_bounds(harness.visual, "settings-data-migration-tabs");
    let frequency = page_bounds(harness.visual, "settings-data-migration-frequency");
    assert_eq!(tabs.size.height, gpui_kit::px(36.0));
    assert_eq!(frequency.size.height, gpui_kit::px(30.0));
    for (tab, panel) in [
        ("settings-data-migration-view-webdav", WEBDAV_VIEW_ID),
        ("settings-data-migration-view-import", IMPORT_VIEW_ID),
        ("settings-data-migration-view-history", HISTORY_VIEW_ID),
        ("settings-data-migration-view-backup", BACKUP_VIEW_ID),
    ] {
        click(harness.visual, tab);
        assert!(harness.visual.debug_bounds(panel).is_some());
        harness.visual.update(|window, _| {
            assert_eq!(window.find(tab).selected(), Some(true));
        });
    }
    press(harness.visual, "escape");
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(harness.visual.debug_bounds(BACKUP_VIEW_ID).is_some());
    harness.visual.update(|window, _| window.remove_window());
}

/// Opens settings on the WebDAV view with the remote card laid out and its
/// stored status settled. The taller window keeps the confirmation card and
/// both rows on screen, so every click lands on its element.
fn open_webdav_remote_page<'a>(
    cx: &'a mut TestAppContext,
) -> (Harness<'a>, Entity<DataMigrationSetting>) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1920.0), gpui_kit::px(2400.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    click_id(harness.visual, "settings-data-migration-view-webdav");
    wait_until("the WebDAV status to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds(REMOTE_BACKUPS_CARD_ID)
            .is_some()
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
    wait_until("the remote list to settle", || {
        harness.visual.run_until_parked();
        harness
            .visual
            .update(|_, cx| data.read(cx).webdav.is_some() && data.read(cx).busy.is_none())
    });
    // The vault banner appears once its passive status load finishes; wait for
    // it so its height cannot shift a click target mid-test. The status comes
    // from the installed fixture, never from the machine's credential store.
    wait_until("the vault status fixture to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            data.read(cx)
                .vault
                .status()
                .is_some_and(is_vault_status_fixture)
        })
    });
    (harness, data)
}

/// Stores a configured server and two listed files without a network round
/// trip, so the card renders its rows.
fn seed_remote_rows(harness: &mut Harness<'_>, data: &Entity<DataMigrationSetting>) {
    set_remote_state(harness, data, |setting| {
        setting.webdav = Some(WebDavBackupStatus {
            settings: WebDavBackupSettings {
                url: "https://dav.example.test/".to_string(),
                username: "tester".to_string(),
                ..WebDavBackupSettings::default()
            },
            has_password: true,
            has_backup_password: true,
            device_name: "test-device".to_string(),
        });
        setting.remote_backups = Some(vec![
            RemoteBackupEntry {
                file_name: FIRST_REMOTE.to_string(),
                size_bytes: 2048,
                created_at: Some(1_767_268_800_000),
                device: Some("test-device".to_string()),
                current_device: true,
            },
            RemoteBackupEntry {
                file_name: SECOND_REMOTE.to_string(),
                size_bytes: 4096,
                created_at: Some(1_767_355_200_000),
                device: Some("other-device".to_string()),
                current_device: false,
            },
        ]);
        setting.remote_list_error = None;
        setting.remote_vault_locked = false;
    });
}

/// Applies a state change to the page and renders the card again.
fn set_remote_state(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
    apply: impl FnOnce(&mut DataMigrationSetting),
) {
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            apply(setting);
            cx.notify();
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
}

/// The list shows both rows with their checkbox, download, restore and delete
/// affordances, plus the selection bar.
fn assert_remote_rows_shown(harness: &mut Harness<'_>) {
    assert!(harness.visual.debug_bounds(REMOTE_EMPTY_ID).is_none());
    assert!(harness.visual.debug_bounds(REMOTE_SELECT_ALL_ID).is_some());
    assert!(
        harness
            .visual
            .debug_bounds(REMOTE_DELETE_SELECTED_ID)
            .is_some()
    );
    for (prefix, name) in [
        (REMOTE_ROW_PREFIX, FIRST_REMOTE),
        (REMOTE_DOWNLOAD_PREFIX, FIRST_REMOTE),
        (REMOTE_RESTORE_PREFIX, FIRST_REMOTE),
        (REMOTE_DELETE_PREFIX, SECOND_REMOTE),
        (REMOTE_SELECT_PREFIX, SECOND_REMOTE),
    ] {
        let id: &'static str = Box::leak(format!("{prefix}{name}").into_boxed_str());
        assert!(harness.visual.debug_bounds(id).is_some(), "missing {id}");
    }
}

/// The card stays in place while the list reports empty, locked and failed
/// states.
fn assert_remote_card_states(harness: &mut Harness<'_>, data: &Entity<DataMigrationSetting>) {
    set_remote_state(harness, data, |setting| {
        setting.remote_backups = Some(Vec::new());
        setting.remote_selection.clear();
    });
    assert!(harness.visual.debug_bounds(REMOTE_EMPTY_ID).is_some());
    assert!(
        harness
            .visual
            .debug_bounds(REMOTE_BACKUPS_CARD_ID)
            .is_some()
    );

    set_remote_state(harness, data, |setting| {
        setting.remote_vault_locked = true;
        setting.remote_backups = None;
    });
    assert!(harness.visual.debug_bounds(REMOTE_LOCKED_ID).is_some());
    assert!(
        harness
            .visual
            .debug_bounds(REMOTE_BACKUPS_CARD_ID)
            .is_some()
    );

    set_remote_state(harness, data, |setting| {
        setting.remote_vault_locked = false;
        setting.remote_list_error = Some("the server refused the request".to_string());
    });
    assert!(harness.visual.debug_bounds(REMOTE_LIST_ERROR_ID).is_some());
    assert!(
        harness
            .visual
            .debug_bounds(REMOTE_BACKUPS_CARD_ID)
            .is_some()
    );
}

#[gpui_kit::test]
fn remote_backups_card_stays_visible_and_switches_through_its_states(cx: &mut TestAppContext) {
    let (mut harness, data) = open_webdav_remote_page(cx);
    let first = FIRST_REMOTE;
    let second = SECOND_REMOTE;

    assert!(
        harness
            .visual
            .debug_bounds(REMOTE_UNCONFIGURED_ID)
            .is_some()
    );
    assert!(harness.visual.debug_bounds(REMOTE_REFRESH_ID).is_some());

    seed_remote_rows(&mut harness, &data);
    assert_remote_rows_shown(&mut harness);

    // The row checkbox is the normal entry point into the checked set.
    click_id(harness.visual, &format!("{REMOTE_SELECT_PREFIX}{second}"));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| data.read(cx).remote_selection.clone()),
        std::collections::HashSet::from([second.to_string()])
    );

    // Delete-selected asks for exactly the checked row.
    click_id(harness.visual, REMOTE_DELETE_SELECTED_ID);
    assert_eq!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.clone()),
        Some(PendingConfirmation::DeleteRemoteSelected {
            file_names: vec![second.to_string()]
        })
    );
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_some());

    // Cancelling closes the confirmation and keeps the checked row.
    click_id(harness.visual, "settings-data-migration-confirm-cancel");
    assert!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.is_none())
    );
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_none());
    assert!(
        harness
            .visual
            .update(|_, cx| data.read(cx).remote_selection.contains(second))
    );

    // Select-all checks every listed row, and the next click clears them.
    click_id(harness.visual, REMOTE_SELECT_ALL_ID);
    assert!(harness.visual.update(|_, cx| {
        let setting = data.read(cx);
        setting.all_remote_selected() && setting.remote_selection.len() == 2
    }));
    assert!(harness.visual.update(|_, cx| {
        let setting = data.read(cx);
        setting.remote_selection.contains(first) && setting.remote_selection.contains(second)
    }));
    click_id(harness.visual, REMOTE_SELECT_ALL_ID);
    assert!(
        harness
            .visual
            .update(|_, cx| data.read(cx).remote_selection.is_empty())
    );

    // A row delete asks for that row alone.
    click_id(harness.visual, &format!("{REMOTE_DELETE_PREFIX}{first}"));
    assert_eq!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.clone()),
        Some(PendingConfirmation::DeleteRemote {
            file_name: first.to_string()
        })
    );

    // A confirmation stays pending while another action holds the page busy.
    set_remote_state(&mut harness, &data, |setting| {
        setting.busy = Some(BusyAction::ListWebDav);
    });
    click_id(harness.visual, "settings-data-migration-confirm-ok");
    assert_eq!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.clone()),
        Some(PendingConfirmation::DeleteRemote {
            file_name: first.to_string()
        })
    );
    set_remote_state(&mut harness, &data, |setting| setting.busy = None);
    click_id(harness.visual, "settings-data-migration-confirm-cancel");
    assert!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.is_none())
    );

    assert_remote_card_states(&mut harness, &data);

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_webdav_upload_with_an_invalid_form_keeps_the_draft(cx: &mut TestAppContext) {
    use crate::settings::data_migration::ERROR_ID;

    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    click_id(harness.visual, "settings-data-migration-view-webdav");
    wait_until("the WebDAV view to load", || {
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
    wait_until("the WebDAV status to settle", || {
        harness.visual.run_until_parked();
        harness.visual.update(|_, cx| {
            let setting = data.read(cx);
            setting.webdav.is_some() && setting.busy.is_none()
        })
    });

    let url = "https://dav.example.test/backups".to_string();
    let password = "{{SECRET_5c8x81h0}}".to_string();
    let backup_password = "{{SECRET_5c8x81h0}}".to_string();
    harness.visual.update(|window, cx| {
        data.update(cx, |setting, cx| {
            let inputs = setting.inputs.as_ref().expect("the WebDAV form is open");
            inputs
                .webdav_url
                .update(cx, |input, cx| input.set_value(url.clone(), window, cx));
            inputs
                .webdav_username
                .update(cx, |input, cx| input.set_value("tester", window, cx));
            inputs.webdav_password.update(cx, |input, cx| {
                input.set_value(password.clone(), window, cx)
            });
            inputs.webdav_backup_password.update(cx, |input, cx| {
                input.set_value(backup_password.clone(), window, cx)
            });
            inputs.webdav_confirm_password.update(cx, |input, cx| {
                input.set_value(backup_password.clone(), window, cx)
            });
            inputs
                .webdav_retention
                .update(cx, |input, cx| input.set_value("0", window, cx));
            setting.upload_webdav(window, cx);
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    let (busy, error, notice, values) = harness.visual.update(|_, cx| {
        let setting = data.read(cx);
        let inputs = setting.inputs.as_ref().expect("the WebDAV form is open");
        (
            setting.busy,
            setting.error.clone(),
            setting.notice.clone(),
            (
                inputs.webdav_url.read(cx).value().to_string(),
                inputs.webdav_password.read(cx).value().to_string(),
                inputs.webdav_backup_password.read(cx).value().to_string(),
                inputs.webdav_retention.read(cx).value().to_string(),
            ),
        )
    });
    assert_eq!(busy, None);
    assert!(error.is_some(), "the invalid retention must be reported");
    assert_eq!(notice, None);
    assert_eq!(values, (url, password, backup_password, "0".to_string()));
    assert!(harness.visual.debug_bounds(ERROR_ID).is_some());
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn clicking_import_selected_data_shows_confirmation_and_runs_import(cx: &mut TestAppContext) {
    use tterm_core::backup::{BackupExportOptions, BackupSelection, service as backup_service};

    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1920.0), gpui_kit::px(1400.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    click_id(harness.visual, "settings-data-migration-view-import");
    wait_until("the import view to render", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.debug_bounds(IMPORT_VIEW_ID).is_some()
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

    let archive_path = std::env::temp_dir().join(format!(
        "tterm-gpui-import-confirm-test-{}.tterm-backup",
        std::process::id()
    ));
    let archive_path_string = archive_path.to_string_lossy().into_owned();
    let services = harness
        .visual
        .update(|_, cx| data.read(cx).services.clone());
    let secrets = services.shared.secrets.clone();
    let export_path = archive_path_string.clone();
    let export_result = services.shared.runtime.block_on(async move {
        backup_service::export_backup(
            "0.0.0-test".to_string(),
            export_path,
            BackupExportOptions {
                selection: BackupSelection {
                    settings: false,
                    profiles: false,
                    session: false,
                    known_hosts: false,
                    sftp_directories: false,
                    command_library: true,
                    themes: false,
                    logs: false,
                    secrets: false,
                },
                backup_password: None,
                frontend_state: None,
            },
            &secrets,
        )
        .await
    });
    assert!(
        export_result.is_ok(),
        "exporting test archive failed: {export_result:?}"
    );

    harness.visual.update(|window, cx| {
        data.update(cx, |setting, cx| {
            setting.import_path = archive_path_string.clone();
            setting.inspect(archive_path_string, String::new(), false, None, window, cx);
        });
    });
    wait_until("the archive inspection to complete", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let setting = data.read(cx);
            setting.busy.is_none() && setting.inspect_result.is_some()
        })
    });

    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_none());
    click_id(harness.visual, IMPORT_BUTTON_ID);
    assert_eq!(
        harness
            .visual
            .update(|_, cx| data.read(cx).confirmation.clone()),
        Some(PendingConfirmation::Import)
    );
    assert!(
        harness.visual.debug_bounds(CONFIRMATION_ID).is_some(),
        "clicking Import selected data must show the confirmation card"
    );

    // Cancelling dismisses the confirmation card without importing.
    click_id(harness.visual, "settings-data-migration-confirm-cancel");
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_none());
    assert!(
        harness
            .visual
            .update(|_, cx| data.read(cx).import_result.is_none())
    );

    // Clicking again and confirming runs the import and reports completion.
    click_id(harness.visual, IMPORT_BUTTON_ID);
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_some());
    click_id(harness.visual, "settings-data-migration-confirm-ok");
    wait_until("the backup import to complete", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let setting = data.read(cx);
            setting.busy.is_none() && setting.import_result.is_some()
        })
    });
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_none());
    assert!(harness.visual.debug_bounds(NOTICE_ID).is_some());
    assert!(harness.visual.update(|_, cx| data.read(cx).error.is_none()));

    let _ = std::fs::remove_file(&archive_path);
    harness.visual.update(|window, _| window.remove_window());
}

fn wheel_at(
    visual: &mut VisualTestContext,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    delta: ScrollDelta,
) {
    visual.update(|window, cx| {
        window.dispatch_event(
            ScrollEvent {
                position,
                delta,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

#[gpui_kit::test]
fn data_migration_scrolls_on_compact_windows_and_keeps_confirmation_above_content(
    cx: &mut TestAppContext,
) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(2400.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    wait_until("the automatic backup controls to replace Loading", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds("settings-data-migration-auto-Settings")
            .is_some()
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
    wait_until("the data migration page to settle", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let setting = data.read(cx);
            setting.busy.is_none() && setting.automatic.is_some()
        })
    });

    // A tall viewport fits the whole page, so the wheel cannot move it.
    let panel = page_bounds(harness.visual, settings_page::SETTINGS_PANEL_ID);
    let tall_before = page_bounds(harness.visual, BACKUP_NOW_BUTTON_ID);
    wheel_at(
        harness.visual,
        panel.center(),
        ScrollDelta::Pixels(point(gpui_kit::px(0.0), gpui_kit::px(-400.0))),
    );
    let tall_after = page_bounds(harness.visual, BACKUP_NOW_BUTTON_ID);
    assert!(
        (tall_after.origin.y - tall_before.origin.y).as_f32().abs() < 0.5,
        "a tall window should not overflow and scroll: before={}, after={}",
        tall_before.origin.y.as_f32(),
        tall_after.origin.y.as_f32()
    );

    // Shrinking the window makes the same content overflow and scroll.
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(500.0)));
    harness.visual.update(|window, cx| window.render_frame(cx));
    let panel = page_bounds(harness.visual, settings_page::SETTINGS_PANEL_ID);
    let compact_before = page_bounds(harness.visual, BACKUP_NOW_BUTTON_ID);
    wheel_at(
        harness.visual,
        panel.center(),
        ScrollDelta::Pixels(point(gpui_kit::px(0.0), gpui_kit::px(-300.0))),
    );
    let compact_after = page_bounds(harness.visual, BACKUP_NOW_BUTTON_ID);
    assert!(
        compact_after.origin.y < compact_before.origin.y - gpui_kit::px(40.0),
        "a compact window should scroll the lower backup controls up: before={}, after={}",
        compact_before.origin.y.as_f32(),
        compact_after.origin.y.as_f32()
    );

    // The confirmation still covers the whole page while the content is scrolled.
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.confirmation = Some(PendingConfirmation::ResetSync);
            cx.notify();
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    let page = page_bounds(harness.visual, settings_page::SETTINGS_PAGE_ID);
    let card = page_bounds(harness.visual, CONFIRMATION_ID);
    let page_center = page.center();
    let card_center = card.center();
    assert!(
        (card_center.x - page_center.x).as_f32().abs() < 1.5
            && (card_center.y - page_center.y).as_f32().abs() < 1.5,
        "the confirmation should be centered over the page: page={:?}, card={:?}",
        page_center,
        card_center
    );

    press(harness.visual, "escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(data.read(cx).confirmation.is_none());
        assert!(
            root.read(cx).settings_is_open(),
            "Escape should close only the confirmation, not leave Settings"
        );
    });
    assert!(harness.visual.debug_bounds(CONFIRMATION_ID).is_none());
    harness.visual.update(|window, _| window.remove_window());
}
