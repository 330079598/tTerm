//! The Connection groups page over the live settings route.

use gpui_kit::{InputEvent as _, ScrollDelta, ScrollEvent, point};

use super::*;
use crate::settings::profile_groups::{
    DELETE_DIALOG_ID, PAGE_ID, ProfileGroupsEvent, ProfileGroupsSetting, SECTION_ID, group_card_id,
};
use tterm_core::profiles::groups::create_group;
use tterm_core::profiles::storage::upsert_profile;
use tterm_core::profiles::types::{ProfileGroup, SavedProfile};

use crate::app::window::connections::saved_connections::EDITOR_DIALOG_ID;

/// Initializes the process-wide isolated database the profile services share.
fn ensure_storage() {
    crate::app::window::connections::saved_connections_tests::ensure_storage();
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
fn escape_closes_the_groups_drafts_but_keeps_the_settings_page_open(cx: &mut TestAppContext) {
    ensure_storage();
    let group = seed_group(&unique("groups"));
    seed_profile(&unique("profile"), &group.id);
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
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
        settings_page_visible(harness.visual),
        "once the drafts are gone Escape still keeps the settings page open"
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx).settings_is_open(),
            "Escape never leaves the settings page"
        );
    });

    press(harness.visual, &format!("{}-shift-w", modifier()));
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(
            pane_focus(workspace, 1, cx).is_focused(window),
            "closing Settings returns focus to the final pane"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

/// Opens Settings on the groups page and waits for its list to load.
fn open_groups(harness: &mut Harness<'_>) -> Entity<ProfileGroupsSetting> {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(
        harness.visual,
        settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID,
    );
    let page = groups_page(harness);
    wait_for_groups(harness, &page);
    page
}

#[gpui_kit::test]
fn editing_a_group_profile_opens_its_editor_after_settings_closes(cx: &mut TestAppContext) {
    ensure_storage();
    let group = seed_group(&unique("groups"));
    let profile = seed_profile(&unique("profile"), &group.id);
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let page = open_groups(&mut harness);

    harness.visual.update(|_, cx| {
        page.update(cx, |_, cx| {
            cx.emit(ProfileGroupsEvent::EditProfile(profile.id.clone()));
        });
    });

    wait_until("the saved connection editor", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            root.read(cx).ui.saved_connections.read(cx).is_open()
        }) && harness.visual.debug_bounds(EDITOR_DIALOG_ID).is_some()
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !root.read(cx).settings_is_open(),
            "the editor opens over the workspace, not under the page"
        );
        assert_eq!(
            root.read(cx)
                .ui
                .saved_connections
                .read(cx)
                .editor_id_for_test(),
            Some(profile.id.as_str()),
            "the editor edits the exact profile the groups row named"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn connecting_a_group_profile_closes_settings_and_reports_a_missing_profile(
    cx: &mut TestAppContext,
) {
    ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let page = open_groups(&mut harness);

    // A profile that was deleted elsewhere makes the load fail without ever
    // dialing, so the test proves the route and its failure report.
    let missing = unique("missing");
    harness.visual.update(|_, cx| {
        page.update(cx, |_, cx| {
            cx.emit(ProfileGroupsEvent::ConnectProfile(missing.clone()));
        });
    });

    wait_until("the missing-profile toast", || {
        harness.visual.run_until_parked();
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .iter()
                .any(|title| title.contains("no longer exists"))
        })
    });
    assert!(
        !harness
            .visual
            .update(|_, cx| root.read(cx).settings_is_open()),
        "the connect request leaves the settings page"
    );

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
fn groups_page_scrolls_when_the_window_is_compact(cx: &mut TestAppContext) {
    ensure_storage();
    let mut groups = Vec::new();
    for index in 0..10 {
        let group = seed_group(&unique(&format!("groups-scroll-{index}")));
        for profile_index in 0..2 {
            seed_profile(
                &unique(&format!("profile-{index}-{profile_index}")),
                &group.id,
            );
        }
        groups.push(group);
    }
    let mut harness = harness(cx, AppConfig::default());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1000.0), gpui_kit::px(450.0)));
    let _page = open_groups(&mut harness);

    let first_id: &'static str = Box::leak(group_card_id(&groups[0].id).into_boxed_str());
    let panel = page_bounds(harness.visual, settings_page::SETTINGS_PANEL_ID);
    let first_before = page_bounds(harness.visual, first_id);
    let mut lowest_id = first_id;
    let mut lowest_before = first_before;
    for group in &groups[1..] {
        let id: &'static str = Box::leak(group_card_id(&group.id).into_boxed_str());
        let bounds = page_bounds(harness.visual, id);
        if bounds.origin.y > lowest_before.origin.y {
            lowest_id = id;
            lowest_before = bounds;
        }
    }
    assert!(
        lowest_before.origin.y > panel.origin.y + panel.size.height,
        "the lower group rows should start below the compact panel"
    );

    wheel_at(
        harness.visual,
        panel.center(),
        ScrollDelta::Pixels(point(gpui_kit::px(0.0), gpui_kit::px(-500.0))),
    );

    let first_after = page_bounds(harness.visual, first_id);
    let lowest_after = page_bounds(harness.visual, lowest_id);
    assert!(
        first_after.origin.y < first_before.origin.y - gpui_kit::px(40.0),
        "the wheel should scroll the group tree up: before={}, after={}",
        first_before.origin.y.as_f32(),
        first_after.origin.y.as_f32()
    );
    assert!(
        lowest_after.origin.y < lowest_before.origin.y - gpui_kit::px(40.0),
        "the lower group rows should move into view: before={}, after={}",
        lowest_before.origin.y.as_f32(),
        lowest_after.origin.y.as_f32()
    );
    let panel_after = page_bounds(harness.visual, settings_page::SETTINGS_PANEL_ID);
    assert_eq!(
        panel_after.origin.y, panel.origin.y,
        "the scroll panel itself stays fixed in the viewport"
    );
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_group_operation_toast_reaches_the_window(cx: &mut TestAppContext) {
    ensure_storage();
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let page = open_groups(&mut harness);

    let message = unique("Group saved");
    harness.visual.update(|_, cx| {
        page.update(cx, |_, cx| {
            cx.emit(ProfileGroupsEvent::Toast {
                message: message.clone(),
                destructive: false,
            });
        });
    });
    harness.visual.run_until_parked();

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            root.read(cx)
                .ui
                .toast_center
                .read(cx)
                .titles()
                .contains(&message.as_str()),
            "the page's status message should show as a window toast"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}
