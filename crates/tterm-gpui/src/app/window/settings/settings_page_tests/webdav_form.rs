use super::*;
use crate::settings::data_migration::{
    BusyAction, DataMigrationSetting, WEBDAV_FREQUENCY_SELECT_ID, WEBDAV_INSECURE_URL_ID,
    WEBDAV_LOCATION_ID,
};
use gpui_kit::test::TestQueryExt as _;
use tterm_core::backup::AutomaticBackupSettings;
use tterm_core::backup::remote::{WebDavBackupSettings, WebDavBackupStatus};

/// The schedule labels the WebDAV frequency select and its menu render.
struct FrequencyLabels {
    off: String,
    daily: String,
    weekly: String,
}

fn migration(root: &Entity<Prototype>, cx: &App) -> Entity<DataMigrationSetting> {
    root.read(cx)
        .ui
        .settings_page
        .read(cx)
        .data_migration()
        .cloned()
        .expect("the data migration page is available")
}

fn status(frequency: &str) -> WebDavBackupStatus {
    WebDavBackupStatus {
        settings: WebDavBackupSettings {
            frequency: frequency.to_string(),
            remote_directory: "backups".to_string(),
            ..WebDavBackupSettings::default()
        },
        has_password: false,
        has_backup_password: false,
        device_name: "test-device".to_string(),
    }
}

fn render(harness: &mut Harness<'_>) {
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn webdav_frequency(data: &Entity<DataMigrationSetting>, cx: &App) -> String {
    data.read(cx)
        .webdav
        .as_ref()
        .map(|status| status.settings.frequency.clone())
        .unwrap_or_default()
}

/// Opens the settings page on the WebDAV view and waits for the stored status.
fn open_webdav_page<'a>(cx: &'a mut TestAppContext) -> (Harness<'a>, Entity<DataMigrationSetting>) {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    install_vault_status_fixture(&mut harness);
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_DATA_MIGRATION_ID,
    );
    click_id(harness.visual, "settings-data-migration-view-webdav");
    wait_until("the WebDAV frequency select to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds(WEBDAV_FREQUENCY_SELECT_ID)
            .is_some()
    });
    let root = harness.root.clone();
    let data = harness.visual.update(|_, cx| migration(&root, cx));
    wait_until("the WebDAV status to load", || {
        harness.visual.run_until_parked();
        harness
            .visual
            .update(|_, cx| data.read(cx).webdav.is_some() && data.read(cx).busy.is_none())
    });
    (harness, data)
}

/// Stores a WebDAV schedule of `off` next to a weekly local backup schedule.
fn seed_off_schedule(harness: &mut Harness<'_>, data: &Entity<DataMigrationSetting>) {
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.webdav = Some(status("off"));
            setting.automatic = Some(AutomaticBackupSettings {
                frequency: "weekly".to_string(),
                ..AutomaticBackupSettings::default()
            });
            cx.notify();
        });
    });
    render(harness);
}

fn frequency_labels(data: &Entity<DataMigrationSetting>, cx: &App) -> FrequencyLabels {
    let setting = data.read(cx);
    FrequencyLabels {
        off: setting.text(cx, keys::DATA_MIGRATION_FREQUENCY_OFF),
        daily: setting.text(cx, keys::DATA_MIGRATION_FREQUENCY_DAILY),
        weekly: setting.text(cx, keys::DATA_MIGRATION_FREQUENCY_WEEKLY),
    }
}

/// The three radio buttons give way to one select that shows the stored value.
fn assert_radios_replaced_by_single_select(harness: &mut Harness<'_>, labels: &FrequencyLabels) {
    for id in [
        "settings-data-migration-frequency-off",
        "settings-data-migration-frequency-daily",
        "settings-data-migration-frequency-weekly",
    ] {
        assert!(
            harness.visual.debug_bounds(id).is_none(),
            "{id} should be replaced by the single WebDAV frequency select"
        );
    }
    harness.visual.update(|window, _| {
        assert!(window.find_by_label(&labels.off).visible());
        assert!(window.try_find_by_label(&labels.daily).is_none());
    });
}

/// Picks `daily` from the frequency menu, which lists every schedule.
fn select_daily_from_the_frequency_menu(harness: &mut Harness<'_>, labels: &FrequencyLabels) {
    click(harness.visual, WEBDAV_FREQUENCY_SELECT_ID);
    harness.visual.update(|window, _| {
        assert!(window.try_find("popup-menu").is_some());
        assert!(window.find_by_label(&labels.weekly).visible());
    });
    press(harness.visual, "down");
    press(harness.visual, "down");
    press(harness.visual, "enter");
    wait_until("the frequency menu to close", || {
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            window.try_find("popup-menu").is_none()
        })
    });
    harness.visual.update(|window, _| {
        assert!(window.find_by_label(&labels.daily).visible());
        assert!(window.try_find_by_label(&labels.off).is_none());
    });
}

fn assert_local_backup_schedule_is_untouched(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
) {
    harness.visual.update(|_, cx| {
        assert_eq!(webdav_frequency(data, cx), "daily");
        assert_eq!(
            data.read(cx)
                .automatic
                .as_ref()
                .map(|automatic| automatic.frequency.as_str()),
            Some("weekly"),
            "the WebDAV schedule must not change the local backup schedule"
        );
    });
}

/// A busy page shows the chosen schedule disabled and opens no menu.
fn assert_busy_page_keeps_the_menu_closed(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
    labels: &FrequencyLabels,
) {
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.busy = Some(BusyAction::SaveWebDav);
            cx.notify();
        });
    });
    render(harness);
    harness.visual.update(|window, _| {
        assert_eq!(window.find_by_label(&labels.daily).disabled(), Some(true));
    });
    click(harness.visual, WEBDAV_FREQUENCY_SELECT_ID);
    harness.visual.update(|window, _| {
        assert!(
            window.try_find("popup-menu").is_none(),
            "a busy page must not open the schedule menu"
        );
    });
    harness
        .visual
        .update(|_, cx| assert_eq!(webdav_frequency(data, cx), "daily"));
    harness.visual.update(|_, cx| {
        data.update(cx, |setting, cx| {
            setting.busy = None;
            cx.notify();
        });
    });
    render(harness);
}

/// The insecure-transport warning follows the URL scheme.
fn assert_url_warning_follows_the_scheme(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
) {
    harness.visual.update(|window, cx| {
        let url = data
            .read(cx)
            .inputs
            .as_ref()
            .map(|inputs| inputs.webdav_url.clone())
            .expect("the WebDAV URL field is open");
        url.update(cx, |input, cx| input.focus(window, cx));
    });
    harness.visual.simulate_input("http://dav.example.com/dav/");
    render(harness);
    wait_until("the HTTP warning", || {
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds(WEBDAV_INSECURE_URL_ID)
            .is_some()
    });
    replace_focused_text(harness, "https://dav.example.com/dav/");
    wait_until("the HTTPS warning to clear", || {
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness
            .visual
            .debug_bounds(WEBDAV_INSECURE_URL_ID)
            .is_none()
    });
}

fn set_remote_directory(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
    value: &str,
) {
    harness.visual.update(|window, cx| {
        let directory = data
            .read(cx)
            .inputs
            .as_ref()
            .map(|inputs| inputs.webdav_remote_directory.clone())
            .expect("the WebDAV folder field is open");
        directory.update(cx, |input, cx| input.set_value(value, window, cx));
    });
    render(harness);
}

/// A folder outside the remote root clears the preview; a valid one restores it.
fn assert_remote_folder_must_stay_inside_the_root(
    harness: &mut Harness<'_>,
    data: &Entity<DataMigrationSetting>,
) {
    set_remote_directory(harness, data, "../outside");
    wait_until("the invalid folder preview to clear", || {
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.debug_bounds(WEBDAV_LOCATION_ID).is_none()
    });
    set_remote_directory(harness, data, "backups");
    wait_until("the HTTPS backup location preview", || {
        harness.visual.update(|window, cx| window.render_frame(cx));
        harness.visual.debug_bounds(WEBDAV_LOCATION_ID).is_some()
    });
}

#[gpui_kit::test]
fn webdav_frequency_is_a_single_select_and_url_warnings_follow_the_fields(cx: &mut TestAppContext) {
    let (mut harness, data) = open_webdav_page(cx);
    seed_off_schedule(&mut harness, &data);
    let labels = harness.visual.update(|_, cx| frequency_labels(&data, cx));
    assert_radios_replaced_by_single_select(&mut harness, &labels);
    select_daily_from_the_frequency_menu(&mut harness, &labels);
    assert_local_backup_schedule_is_untouched(&mut harness, &data);
    assert_busy_page_keeps_the_menu_closed(&mut harness, &data, &labels);
    assert_url_warning_follows_the_scheme(&mut harness, &data);
    assert_remote_folder_must_stay_inside_the_root(&mut harness, &data);

    harness.visual.update(|window, _| window.remove_window());
}
