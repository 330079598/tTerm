//! The Connection groups page over the live settings route.

use super::*;
use crate::profile_groups_setting::{DELETE_DIALOG_ID, PAGE_ID, ProfileGroupsSetting, SECTION_ID};
use tterm_core::profiles::groups::create_group;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

/// Initializes the process-wide isolated database the profile services share.
fn ensure_storage() {
    super::super::saved_connections_tests::ensure_storage();
}

/// A name or id no other test or previous run shares.
fn unique(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4())
}

fn seed_group(name: &str) -> ProfileGroup {
    tterm_core::db::write(|transaction| create_group(transaction, name, None))
        .expect("seed the group")
}

fn seed_profile(name: &str, group_id: &str) -> SavedProfile {
    let profile: SavedProfile = serde_json::from_value(serde_json::json!({
        "id": unique("profile"),
        "name": name,
        "group_id": group_id,
        "connection_type": "ssh",
        "host": "127.0.0.1",
        "port": 22,
        "username": "user",
        "auth_method": "password",
        "keepalive_interval_secs": 15,
        "keepalive_count_max": 3
    }))
    .expect("a seeded profile");
    tterm_core::db::write(|transaction| upsert_profile(transaction, &profile))
        .expect("store the seeded profile");
    profile
}

fn groups_page(harness: &mut Harness<'_>) -> Entity<ProfileGroupsSetting> {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        root.read(cx)
            .ui
            .settings_page
            .read(cx)
            .profile_groups()
            .cloned()
            .expect("the groups page is available with services")
    })
}

fn wait_for_groups(harness: &mut Harness<'_>, page: &Entity<ProfileGroupsSetting>) {
    wait_until("the groups page to load", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            page.read(cx).state.loaded
        })
    });
}

#[gpui_kit::test]
fn the_sidebar_lists_groups_first_and_opens_the_page(cx: &mut TestAppContext) {
    ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let groups = harness
        .visual
        .debug_bounds(settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID)
        .expect("the Groups tab is listed");
    let connection = harness
        .visual
        .debug_bounds(settings_page::SETTINGS_TAB_CONNECTION_ID)
        .expect("the Connection tab is listed");
    assert!(
        groups.origin.y < connection.origin.y,
        "the Workspace group lists Groups above Connection"
    );

    click(
        harness.visual,
        settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID,
    );
    let page = groups_page(&mut harness);
    wait_for_groups(&mut harness, &page);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::ProfileGroups
        );
    });
    assert!(
        harness.visual.debug_bounds(PAGE_ID).is_some(),
        "the groups page is laid out on its tab"
    );
    assert!(harness.visual.debug_bounds(SECTION_ID).is_some());

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_groups_page_and_opens_it(cx: &mut TestAppContext) {
    ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
    type_search(&mut harness, "groups");
    press(harness.visual, "enter");

    let page = groups_page(&mut harness);
    wait_for_groups(&mut harness, &page);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let settings = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(settings.search_query(), "");
        assert_eq!(settings.active_tab(), SettingsTab::ProfileGroups);
    });
    assert!(harness.visual.debug_bounds(PAGE_ID).is_some());
    assert!(
        harness
            .visual
            .debug_bounds(settings_page::SETTINGS_SEARCH_RESULTS_ID)
            .is_none()
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn escape_closes_the_groups_drafts_before_the_settings_page(cx: &mut TestAppContext) {
    ensure_storage();
    let group = seed_group(&unique("groups"));
    seed_profile(&unique("profile"), &group.id);
    let mut harness = harness(cx, AppConfig::default());
    let page = {
        click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
        click(
            harness.visual,
            settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID,
        );
        groups_page(&mut harness)
    };
    wait_for_groups(&mut harness, &page);

    harness.visual.update(|window, cx| {
        page.update(cx, |setting, cx| {
            setting.start_rename(&group.id, window, cx)
        });
    });
    assert!(
        harness
            .visual
            .update(|_, cx| page.read(cx).state.rename_group.clone())
            .is_some()
    );
    press(harness.visual, "escape");
    assert!(
        harness
            .visual
            .update(|_, cx| page.read(cx).state.rename_group.clone())
            .is_none(),
        "Escape cancels the rename draft"
    );
    assert!(settings_page_visible(harness.visual));

    harness.visual.update(|_window, cx| {
        page.update(cx, |setting, cx| {
            setting.request_delete_group(&group.id, cx)
        });
    });
    wait_until("the delete confirmation", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            page.read(cx).state.pending_delete.is_some()
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DELETE_DIALOG_ID).is_some());
    press(harness.visual, "escape");
    assert!(
        harness
            .visual
            .update(|_, cx| page.read(cx).state.pending_delete.clone())
            .is_none(),
        "Escape closes the confirmation dialog"
    );
    assert!(settings_page_visible(harness.visual));

    press(harness.visual, "escape");
    assert!(
        !settings_page_visible(harness.visual),
        "once the drafts are gone Escape leaves the settings page"
    );
    harness.visual.update(|window, _| window.remove_window());
}
