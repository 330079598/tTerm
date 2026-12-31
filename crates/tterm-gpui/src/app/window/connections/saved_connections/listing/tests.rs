//! Regressions for saved-connection grouping, search and visible selection.

use std::time::Duration;

use gpui_kit::InputEvent as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Entity, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, px,
    size,
};
use tterm_core::config::AppConfig;
use tterm_core::connections::profile_recents::RecentProfile;
use tterm_core::distro::DistroId;
use tterm_core::i18n::keys;
use tterm_core::profiles::launch::{SavedProfileSummary, SavedSshProfileSummary};
use tterm_core::profiles::types::ProfileGroup;

use super::super::delete_selected::{
    DELETE_BUTTON_ID, DELETE_CANCEL_ID, DELETE_CLOSE_ID, DELETE_CONFIRM_ID, DELETE_PANEL_ID,
};
use super::super::move_to_group::{MOVE_BUTTON_ID, MOVE_GROUP_PREFIX, ROW_TOGGLE_PREFIX};
use super::super::{
    CLOSE_BUTTON_ID, DESCRIPTION_ID, DIALOG_ID, EDIT_BUTTON_ID, FOOTER_ID, HEADER_ID, LIST_ID,
    NEW_BUTTON_ID, OPEN_BUTTON_ID, ROW_CONNECT_PREFIX, ROW_DELETE_PREFIX, ROW_EDIT_PREFIX,
    ROW_ID_PREFIX, SavedConnectionsUi, TITLE_ID,
};
use super::row::{ROW_METADATA_PREFIX, RowIcon, row_icon};
use super::{
    GROUP_ID_PREFIX, ListingOptions, ProfileListing, ProfileSort, SEARCH_EMPTY_ID, SORT_GROUP_ID,
    SORT_RECENT_ID, UNGROUPED_KEY,
};
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

fn summary(
    id: &str,
    name: &str,
    host: &str,
    username: &str,
    group: Option<&str>,
) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some(username.to_string()),
        host: Some(host.to_string()),
        port: Some(22),
        group_path: group.map(str::to_string),
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn listing<T: Clone + Into<SavedProfileSummary>>(profiles: &[T]) -> ProfileListing {
    let mut listing = ProfileListing::default();
    listing.replace_profiles(profiles);
    listing
}

/// A saved serial profile summary with its framing, as the picker reads it.
fn serial_summary(id: &str, name: &str, port: &str) -> SavedProfileSummary {
    SavedProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        connection_type: "serial".to_string(),
        distro: None,
        username: None,
        host: None,
        port: None,
        group_path: None,
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
        serial_port: Some(port.to_string()),
        serial_summary: Some("115200 8N1".to_string()),
    }
}

fn ids(listing: &ProfileListing) -> Vec<&str> {
    listing.visible_ids().iter().map(String::as_str).collect()
}

#[test]
fn row_indices_follow_visibility_and_reloads_without_changing_saved_order() {
    let web = summary("web", "Web", "web.example", "deploy", Some("Prod"));
    let api = summary("api", "API", "api.example", "alice", Some("Dev"));
    let mut listing = listing(&[web.clone(), api]);
    assert_eq!(listing.row_index("api"), Some(0));
    assert_eq!(listing.row_index("web"), Some(1));
    listing.toggle_group("Dev");
    assert_eq!(listing.row_index("api"), None);
    assert_eq!(listing.row_index("web"), Some(0));
    listing.set_query("alice".into());
    assert_eq!(listing.row_index("api"), Some(0));
    assert_eq!(listing.row_index("web"), None);
    listing.replace_profiles(&[web]);
    assert!(listing.profile("api").is_none());
    assert_eq!(listing.row_index("web"), None);
    listing.set_query(String::new());
    assert_eq!(listing.row_index("web"), Some(0));
    listing.clear_profiles();
    assert!(listing.profile("web").is_none());
}

#[test]
fn nests_group_paths_and_counts_every_profile_inside() {
    let listing = listing(&[
        summary("web", "Web", "web.example", "deploy", Some("Prod / Web")),
        summary("api", "API", "api.example", "deploy", Some("Prod / API")),
        summary("dev", "Dev", "dev.example", "me", Some("Dev")),
        summary("loose", "Loose", "loose.example", "me", None),
    ]);

    let roots: Vec<&str> = listing
        .roots()
        .iter()
        .map(|node| node.group.name.as_str())
        .collect();
    assert_eq!(roots, ["Dev", "Prod"]);

    let prod = &listing.roots()[1];
    assert_eq!(prod.total, 2);
    assert_eq!(prod.path, "Prod");
    let children: Vec<&str> = prod
        .children
        .iter()
        .map(|node| node.group.name.as_str())
        .collect();
    assert_eq!(children, ["API", "Web"]);
    assert_eq!(prod.children[0].path, "Prod / API");
    assert_eq!(ids(&listing), ["dev", "api", "web", "loose"]);
    assert_eq!(
        listing
            .ungrouped()
            .iter()
            .map(|profile| profile.id.as_str())
            .collect::<Vec<_>>(),
        ["loose"]
    );
}

#[test]
fn searching_matches_name_host_username_and_the_full_group_path() {
    let mut listing = listing(&[
        summary("web", "Web", "web.example", "deploy", Some("Prod / Web")),
        summary("api", "API", "api.example", "alice", Some("Prod / API")),
        summary("dev", "Dev", "dev.example", "me", None),
    ]);

    let cases = [
        ("WEB", vec!["web"]),
        ("api.example", vec!["api"]),
        ("ALICE", vec!["api"]),
        ("prod / web", vec!["web"]),
        ("  prod   web  ", vec!["web"]),
        ("nothing", Vec::new()),
    ];
    for (query, expected) in cases {
        listing.set_query(query.to_string());
        assert_eq!(ids(&listing), expected, "query {query:?}");
    }
}

#[test]
fn an_exact_name_outranks_a_prefix_and_a_username_match() {
    let mut listing = listing(&[
        summary("user", "gateway", "gateway.example", "web", None),
        summary("prefix", "web-02", "web.example", "me", None),
        summary("exact", "web", "exact.example", "me", None),
    ]);
    listing.set_query("web".to_string());
    assert_eq!(ids(&listing), ["exact", "prefix", "user"]);
}

#[test]
fn collapsing_groups_and_ungrouped_hides_their_rows() {
    let mut listing = listing(&[
        summary("web", "Web", "web.example", "deploy", Some("Prod / Web")),
        summary("api", "API", "api.example", "deploy", Some("Prod / API")),
        summary("dev", "Dev", "dev.example", "me", Some("Dev")),
        summary("loose", "Loose", "loose.example", "me", None),
    ]);

    assert!(listing.toggle_group("Prod"));
    assert_eq!(ids(&listing), ["dev", "loose"]);
    assert_eq!(listing.active_id(Some("web")).as_deref(), Some("dev"));

    assert!(listing.toggle_group(UNGROUPED_KEY));
    assert_eq!(ids(&listing), ["dev"]);
    assert!(listing.toggle_group("Prod"));
    assert_eq!(ids(&listing), ["dev", "api", "web"]);
    assert_eq!(listing.active_id(Some("loose")).as_deref(), Some("dev"));
}

#[test]
fn a_hidden_selection_moves_to_the_nearest_row_after_a_toggle() {
    let mut listing = listing(&[
        summary("alpha", "Alpha", "alpha.example", "me", Some("A")),
        summary("beta", "Beta", "beta.example", "me", Some("B")),
        summary("beta-2", "Beta 2", "beta2.example", "me", Some("B")),
        summary("gamma", "Gamma", "gamma.example", "me", Some("C")),
    ]);
    assert_eq!(ids(&listing), ["alpha", "beta", "beta-2", "gamma"]);

    let before = listing.visible_ids().to_vec();
    assert!(listing.toggle_group("B"));
    assert_eq!(
        listing.nearby_id(Some("beta-2"), &before).as_deref(),
        Some("gamma"),
        "the row after the collapsed group is taken first"
    );
    assert_eq!(
        listing.nearby_id(Some("alpha"), &before).as_deref(),
        Some("alpha"),
        "a row that is still visible keeps the selection"
    );

    let before = listing.visible_ids().to_vec();
    assert!(listing.toggle_group("C"));
    assert_eq!(
        listing.nearby_id(Some("gamma"), &before).as_deref(),
        Some("alpha"),
        "with nothing after it, the nearest earlier row is taken"
    );

    let before = listing.visible_ids().to_vec();
    assert!(listing.toggle_group("A"));
    assert_eq!(listing.nearby_id(Some("alpha"), &before), None);
}

#[test]
fn no_search_results_leave_no_visible_target() {
    let mut listing = listing(&[summary(
        "web",
        "Web",
        "web.example",
        "deploy",
        Some("Prod / Web"),
    )]);
    listing.set_query("zzz".to_string());
    assert!(listing.visible_is_empty());
    assert_eq!(listing.active_id(Some("web")), None);
}

#[test]
fn recent_order_puts_the_last_used_first_and_wins_over_groups() {
    let mut listing = listing(&[
        summary("web", "Web", "web.example", "deploy", Some("Prod / Web")),
        summary("api", "API", "api.example", "alice", Some("Prod / API")),
    ]);
    listing.set_recents(&[
        RecentProfile {
            profile_id: "api".to_string(),
            last_used_at: 2,
        },
        RecentProfile {
            profile_id: "web".to_string(),
            last_used_at: 1,
        },
    ]);
    listing.set_sort(ProfileSort::Recent);
    assert_eq!(ids(&listing), ["api", "web"]);
    assert!(listing.is_flat());
    assert_eq!(listing.active_id(Some("web")).as_deref(), Some("web"));
}

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for Harness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn shell() -> CommandSpec {
    #[cfg(windows)]
    let (program, args) = ("cmd.exe", vec!["/d".into(), "/q".into()]);
    #[cfg(not(windows))]
    let (program, args) = ("/bin/sh", vec!["-i".into()]);
    CommandSpec::Program {
        program: program.into(),
        args,
    }
}

fn harness<'a>(cx: &'a mut TestAppContext) -> Harness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, shell(), AppConfig::default(), cx)
    });
    Harness {
        _runtime: runtime,
        root,
        visual,
    }
}

fn picker<'a>(root: &'a Entity<Prototype>, cx: &'a App) -> &'a SavedConnectionsUi {
    root.read(cx).ui.saved_connections.read(cx)
}

fn with_picker(
    root: &Entity<Prototype>,
    cx: &mut App,
    update: impl FnOnce(&mut SavedConnectionsUi, &mut gpui_kit::Context<SavedConnectionsUi>),
) {
    let picker = root.read(cx).ui.saved_connections.clone();
    picker.update(cx, update);
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    // Dispatch both halves of the click in one update so no background task
    // can run between mouse-down and mouse-up and change the row under it.
    visual.update(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

/// Dispatches one press and release with an explicit click count, because the
/// simulated click helpers always send a single click.
fn click_with_count(visual: &mut VisualTestContext, selector: &str, click_count: usize) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let center = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"))
        .center();
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            gpui_kit::MouseUpEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Default::default(),
                click_count,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

#[gpui_kit::test]
fn the_dialog_uses_the_production_geometry_and_keeps_the_list_and_footer_usable(
    cx: &mut TestAppContext,
) {
    let mut harness = harness(cx);
    harness.visual.simulate_resize(size(px(800.0), px(600.0)));
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let dialog = harness
        .visual
        .debug_bounds(DIALOG_ID)
        .expect("the dialog should be laid out");
    // Tauri uses min(768px, viewport - 32px) by min(720px, 85vh).
    assert!(
        (dialog.size.width - px(768.0)).abs() < px(0.5),
        "the dialog should take the production width, got {}",
        dialog.size.width
    );
    assert!(
        (dialog.size.height - px(510.0)).abs() < px(0.5),
        "the dialog should take 85% of the viewport, got {}",
        dialog.size.height
    );
    assert!(
        (dialog.origin.x - px(16.0)).abs() < px(0.5)
            && (dialog.origin.y - px(45.0)).abs() < px(0.5),
        "the dialog should keep the 16px horizontal margin and stay centered, got {:?}",
        dialog.origin
    );

    let header = harness
        .visual
        .debug_bounds(HEADER_ID)
        .expect("the production header should be laid out");
    let title = harness
        .visual
        .debug_bounds(TITLE_ID)
        .expect("the title should be visible");
    let description = harness
        .visual
        .debug_bounds(DESCRIPTION_ID)
        .expect("the description should be visible");
    let list = harness
        .visual
        .debug_bounds(LIST_ID)
        .expect("the list should be laid out");
    let footer = harness
        .visual
        .debug_bounds(FOOTER_ID)
        .expect("the footer should stay clickable");
    assert!(
        title.bottom() <= description.top(),
        "the title should sit above its description"
    );
    assert!(
        list.top() >= header.bottom() - px(0.5),
        "the list should begin below the header"
    );
    assert!(
        list.bottom() <= footer.top() + px(0.5),
        "the footer should not cover the list"
    );
    assert!(
        footer.bottom() <= dialog.bottom() + px(0.5),
        "the footer should stay inside the dialog"
    );
    assert!(
        list.size.height > px(280.0),
        "the list should fill the dialog instead of leaving one row, got {}",
        list.size.height
    );
    for selector in [NEW_BUTTON_ID, CLOSE_BUTTON_ID] {
        assert!(
            harness.visual.debug_bounds(selector).is_some(),
            "{selector} should be a real header control"
        );
    }
    let second_selector: &'static str = Box::leak(format!("{ROW_ID_PREFIX}1").into_boxed_str());
    let second = harness
        .visual
        .debug_bounds(second_selector)
        .expect("a second row should fit inside the list");
    assert!(
        second.bottom() <= list.bottom() + px(0.5),
        "the second row should be inside the list viewport"
    );

    click(harness.visual, CLOSE_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert!(
            !picker(&root, cx).is_open(),
            "the header close control should close the dialog"
        );
    });
}

#[gpui_kit::test]
fn the_dialog_clamps_inside_a_narrow_viewport(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    harness.visual.simulate_resize(size(px(420.0), px(500.0)));
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| window.render_frame(cx));

    let dialog = harness
        .visual
        .debug_bounds(DIALOG_ID)
        .expect("the clamped dialog should be laid out");
    assert!(
        (dialog.size.width - px(388.0)).abs() < px(0.5),
        "the dialog should leave 32px for the viewport, got {}",
        dialog.size.width
    );
    assert!(
        (dialog.size.height - px(425.0)).abs() < px(0.5),
        "the dialog should stay at 85% of the short viewport, got {}",
        dialog.size.height
    );
    assert!(
        dialog.origin.x >= px(15.5) && dialog.right() <= px(404.5),
        "the clamped dialog should stay centered and inside the viewport"
    );
    let list = harness
        .visual
        .debug_bounds(LIST_ID)
        .expect("a narrow dialog still shows the list");
    let footer = harness
        .visual
        .debug_bounds(FOOTER_ID)
        .expect("a narrow dialog keeps the footer");
    assert!(
        list.size.height > px(60.0),
        "the list should keep a usable height"
    );
    assert!(footer.bottom() <= dialog.bottom() + px(0.5));
    for selector in [NEW_BUTTON_ID, CLOSE_BUTTON_ID] {
        assert!(
            harness.visual.debug_bounds(selector).is_some(),
            "{selector} should remain reachable when the header wraps"
        );
    }
}

fn grouped_profiles() -> Vec<SavedSshProfileSummary> {
    vec![
        summary("web", "Web", "web.example", "deploy", Some("Prod / Web")),
        summary("api", "API", "api.example", "alice", Some("Prod / API")),
        summary("loose", "Loose", "loose.example", "me", None),
    ]
}

#[gpui_kit::test]
fn search_and_collapse_keep_keyboard_on_a_visible_row(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            // Injected options keep the group toggle from writing the shared
            // app state this test does not own.
            picker.set_listing_options_for_test(ListingOptions::default(), cx);
        });
    });
    open_picker(&mut harness);

    harness.visual.update(|window, cx| {
        let picker = picker(&root, cx);
        assert!(picker.search_focused_for_test(window, cx));
        assert_eq!(picker.selected_profile_id(), Some("api"));
    });

    harness.visual.simulate_input("alice");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.visible_ids_for_test(), vec!["api".to_string()]);
        assert_eq!(picker.selected_profile_id(), Some("api"));
        assert_eq!(picker.search_value_for_test(cx), "alice");
    });
    click(harness.visual, &format!("{ROW_ID_PREFIX}0"));
    harness.visual.update(|_, cx| {
        assert_eq!(picker(&root, cx).selected_profile_id(), Some("api"));
        assert_eq!(
            picker(&root, cx).visible_ids_for_test(),
            vec!["api".to_string()]
        );
    });

    harness.visual.simulate_input("zzz");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.visible_ids_for_test().is_empty());
        assert_eq!(picker.selected_profile_id(), None);
        assert!(picker.active_profile_id().is_none());
    });
    assert!(harness.visual.debug_bounds(SEARCH_EMPTY_ID).is_some());
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|_, cx| {
        assert!(picker(&root, cx).is_open());
        assert!(!picker(&root, cx).is_opening());
    });

    for _ in 0.."alicezzz".len() {
        harness.visual.simulate_keystrokes("backspace");
    }
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.search_value_for_test(cx), "");
        assert!(!picker.visible_ids_for_test().is_empty());
        assert_eq!(
            picker.selected_profile_id(),
            picker.visible_ids_for_test().first().map(String::as_str)
        );
    });

    // A hidden selected row must not survive collapsing its group.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.select_profile("web", cx);
        });
    });
    click(harness.visual, &format!("{GROUP_ID_PREFIX}Prod"));
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let visible = picker.visible_ids_for_test();
        assert!(!visible.iter().any(|id| id == "web"));
        assert_eq!(picker.selected_profile_id(), Some("loose"));
    });
    let edit_selector: &'static str = Box::leak(format!("{ROW_EDIT_PREFIX}0").into_boxed_str());
    assert!(
        harness.visual.debug_bounds(edit_selector).is_some(),
        "the visible fallback row keeps its edit action"
    );
}

#[gpui_kit::test]
fn a_group_heading_toggles_from_the_keyboard(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            // Injected options keep the group toggle from writing the shared
            // app state this test does not own.
            picker.set_listing_options_for_test(ListingOptions::default(), cx);
        });
    });
    open_picker(&mut harness);
    harness.visual.update(|window, cx| {
        let picker = root.read(cx).ui.saved_connections.clone();
        picker.update(cx, |picker, cx| {
            picker.focus_group_for_test("Prod", window, cx);
        });
    });
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        let visible = picker.visible_ids_for_test();
        assert!(!visible.iter().any(|id| id == "web" || id == "api"));
        assert_eq!(picker.selected_profile_id(), Some("loose"));
    });
    harness.visual.update(|window, cx| {
        let picker = root.read(cx).ui.saved_connections.clone();
        picker.update(cx, |picker, cx| {
            picker.focus_group_for_test("Prod", window, cx);
        });
    });
    harness.visual.simulate_keystrokes("space");
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.visible_ids_for_test().iter().any(|id| id == "web"));
    });
}

#[gpui_kit::test]
fn the_sort_toggle_moves_between_groups_and_recently_used(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_listing_options_for_test(
                ListingOptions {
                    sort: ProfileSort::Group,
                    recents: vec![
                        RecentProfile {
                            profile_id: "loose".to_string(),
                            last_used_at: 9,
                        },
                        RecentProfile {
                            profile_id: "web".to_string(),
                            last_used_at: 3,
                        },
                    ],
                    collapsed_keys: Vec::new(),
                },
                cx,
            );
        });
    });
    open_picker(&mut harness);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(picker(&root, cx).sort_for_test(), ProfileSort::Group);
        assert_eq!(
            picker(&root, cx).visible_ids_for_test(),
            vec!["api".to_string(), "web".to_string(), "loose".to_string()]
        );
    });

    click(harness.visual, SORT_RECENT_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.sort_for_test(), ProfileSort::Recent);
        assert_eq!(
            picker.visible_ids_for_test(),
            vec!["loose".to_string(), "web".to_string(), "api".to_string()]
        );
        assert_eq!(picker.selected_profile_id(), Some("loose"));
    });

    click(harness.visual, SORT_GROUP_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.sort_for_test(), ProfileSort::Group);
        assert_eq!(
            picker.visible_ids_for_test(),
            vec!["api".to_string(), "web".to_string(), "loose".to_string()]
        );
        assert_eq!(picker.selected_profile_id(), Some("api"));
    });
}

#[gpui_kit::test]
fn edit_and_open_are_disabled_when_the_search_has_no_results(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
        });
    });
    open_picker(&mut harness);
    harness.visual.simulate_input("no such connection");

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.active_profile_id().is_none());
        assert_eq!(picker.selected_profile_id(), None);
        assert!(picker.error().is_none());
        assert!(picker.is_open());
    });
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.is_open(), "Enter must not open a hidden profile");
        assert!(!picker.is_opening());
        assert!(picker.active_profile_id().is_none());
    });
    assert!(harness.visual.debug_bounds(EDIT_BUTTON_ID).is_some());
    let edit_selector: &'static str = Box::leak(format!("{ROW_EDIT_PREFIX}0").into_boxed_str());
    assert!(harness.visual.debug_bounds(edit_selector).is_none());
}

#[gpui_kit::test]
fn checked_rows_move_to_the_chosen_existing_group(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_move_groups_for_test(
                Ok(vec![ProfileGroup {
                    id: "prod".to_string(),
                    name: "Prod".to_string(),
                    parent_id: None,
                }]),
                cx,
            );
            picker.set_move_result_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}0"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.checked_ids_for_test(), ["api"]);
        assert_eq!(
            picker.visible_ids_for_test(),
            vec!["api".to_string(), "web".to_string(), "loose".to_string()]
        );
    });
    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}1"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.checked_ids_for_test(), ["api", "web"]);
    });

    click(harness.visual, MOVE_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.move_picker_is_open());
        assert!(picker.last_move_request_for_test().is_none());
    });

    click(harness.visual, &format!("{MOVE_GROUP_PREFIX}prod"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_move_request_for_test(),
            Some((
                vec!["api".to_string(), "web".to_string()],
                Some("prod".to_string())
            ))
        );
        assert!(picker.checked_ids_for_test().is_empty());
        assert!(!picker.move_picker_is_open());
        assert!(picker.notice().is_some());
        assert!(picker.is_open());
    });
}

#[gpui_kit::test]
fn checked_rows_delete_only_after_the_confirmation(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_delete_result_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}0"));
    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}1"));
    harness.visual.update(|_, cx| {
        assert_eq!(picker(&root, cx).checked_ids_for_test(), ["api", "web"]);
        assert!(picker(&root, cx).last_delete_request_for_test().is_none());
    });

    click(harness.visual, DELETE_BUTTON_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(picker.delete_confirm_is_open());
        assert!(
            picker.last_delete_request_for_test().is_none(),
            "opening the confirmation must not delete anything"
        );
        assert_eq!(picker.checked_ids_for_test(), ["api", "web"]);
    });

    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _cx| {
            picker.set_next_load_for_test(Ok(vec![summary(
                "loose",
                "Loose",
                "loose.example",
                "me",
                None,
            )]));
        });
    });
    click(harness.visual, DELETE_CONFIRM_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_delete_request_for_test(),
            Some(vec!["api".to_string(), "web".to_string()])
        );
        assert!(picker.checked_ids_for_test().is_empty());
        assert!(!picker.delete_confirm_is_open());
        assert!(picker.notice().is_some());
        assert!(picker.is_open());
        assert_eq!(picker.visible_ids_for_test(), vec!["loose".to_string()]);
    });
}

#[gpui_kit::test]
fn cancelling_the_delete_confirmation_keeps_the_checked_rows(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_delete_result_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}0"));
    click(harness.visual, DELETE_BUTTON_ID);
    click(harness.visual, DELETE_CANCEL_ID);

    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert!(!picker.delete_confirm_is_open());
        assert_eq!(picker.checked_ids_for_test(), ["api"]);
        assert!(picker.last_delete_request_for_test().is_none());
    });
}

/// A summary with the metadata the Tauri row prints, in the same shape the
/// picker reads: an auth method, a port and the jump hosts it goes through.
fn rich_summary(
    id: &str,
    name: &str,
    port: u16,
    auth: &str,
    jumps: &[&str],
) -> SavedSshProfileSummary {
    let mut profile = summary(id, name, "rich.example", "deploy", None);
    profile.port = Some(port);
    profile.auth_method = Some(auth.to_string());
    profile.use_jump_host = Some(true);
    profile.jump_hosts = jumps.iter().map(|host| host.to_string()).collect();
    profile
}

#[gpui_kit::test]
fn the_distro_stays_centered_while_the_row_animates_at_120_hz(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let mut web = SavedProfileSummary::from(rich_summary("web", "Web", 22, "key", &[]));
    web.distro = Some(DistroId::Ubuntu);
    assert_eq!(row_icon(&web), RowIcon::Distro(DistroId::Ubuntu));
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_theme(tterm_ui::tokens::palette::DARK, cx);
            picker.set_connection_profiles_for_test(Ok(vec![web]), cx);
        });
    });
    open_picker(&mut harness);
    let visual = &mut *harness.visual;
    let advance = |visual: &mut VisualTestContext, elapsed| {
        visual.executor().advance_clock(elapsed);
        let callbacks = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.run_until_parked();
        callbacks
    };
    assert!(advance(visual, Duration::from_millis(300)) > 0);
    let icon = "saved-connections-row-icon-0";
    let metadata = "saved-connections-row-meta-web";
    let action = "saved-connections-row-connect-0";
    let logo = visual.debug_bounds(icon).expect("distro logo");
    let line = visual.debug_bounds(metadata).expect("connection details");
    let button = visual.debug_bounds(action).expect("connect button");
    let row = visual
        .debug_bounds("saved-connections-row-0")
        .expect("connection row");
    assert_eq!(logo.size, size(px(20.), px(20.)));
    assert!((logo.center().y - row.center().y).abs() <= px(0.5));
    visual.simulate_mouse_move(line.center(), None, Default::default());
    for _ in 0..8 {
        assert!(advance(visual, Duration::from_secs(1) / 120) > 0);
        assert_eq!(visual.debug_bounds(icon), Some(logo));
        assert_eq!(visual.debug_bounds(action), Some(button));
    }
    assert!(visual.debug_bounds(metadata).unwrap().left() > line.left());
    advance(visual, Duration::from_millis(350));
    assert_eq!(visual.debug_bounds(icon), Some(logo));
    assert_eq!(visual.debug_bounds(metadata), Some(line));
}

#[gpui_kit::test]
fn reduced_motion_keeps_the_default_icon_and_connection_details_still(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        cx.set_reduce_motion(true);
        with_picker(&root, cx, |picker, cx| {
            picker.set_theme(tterm_ui::tokens::palette::LIGHT, cx);
            picker.set_profiles_for_test(Ok(vec![rich_summary("web", "Web", 22, "key", &[])]), cx);
        });
    });
    open_picker(&mut harness);
    let visual = &mut *harness.visual;
    let icon = "saved-connections-row-icon-0";
    let metadata = "saved-connections-row-meta-web";
    let server = visual.debug_bounds(icon).expect("default server icon");
    let row = visual
        .debug_bounds("saved-connections-row-0")
        .expect("connection row");
    let line = visual.debug_bounds(metadata).expect("connection details");
    assert_eq!(server.size, size(px(16.), px(16.)));
    assert!((server.center().y - row.center().y).abs() <= px(0.5));
    visual.simulate_mouse_move(server.center(), None, Default::default());
    visual.executor().advance_clock(Duration::from_millis(65));
    visual.update(|window, cx| window.simulate_next_frame(cx));
    visual.run_until_parked();
    assert_eq!(visual.debug_bounds(icon), Some(server));
    assert_eq!(visual.debug_bounds(metadata), Some(line));
}

#[gpui_kit::test]
fn one_click_selects_and_a_double_click_connects(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_ID_PREFIX}1"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.selected_profile_id(), Some("web"));
        assert!(!picker.is_opening(), "one click only selects");
    });

    // The second click of a double click connects the row it lands on.
    click_with_count(harness.visual, &format!("{ROW_ID_PREFIX}0"), 2);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.selected_profile_id(), Some("api"));
        assert!(
            picker.is_opening(),
            "a double click connects without Enter or Open"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_row_connect_action_connects_without_the_open_button(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_profile_open_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_CONNECT_PREFIX}0"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_opened_profile_for_test(),
            Some("api"),
            "the row's connect action connects without the open button"
        );
        assert!(
            !picker.is_open(),
            "a successful connect dismisses the picker"
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_row_delete_confirms_and_deletes_only_that_profile(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_delete_result_for_test(Ok(()));
        });
    });
    open_picker(&mut harness);

    // One row is checked, so the single delete must be told apart from a bulk
    // one: it targets the row it was asked from and leaves the check alone.
    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}1"));
    click(harness.visual, &format!("{ROW_ID_PREFIX}0"));
    harness.visual.update(|_, cx| {
        assert_eq!(picker(&root, cx).checked_ids_for_test(), ["web"]);
    });

    click(harness.visual, &format!("{ROW_DELETE_PREFIX}0"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.delete_confirm_is_open());
        assert_eq!(picker.single_delete_target_for_test(), Some("api"));
        assert_eq!(
            picker.delete_question_for_test(cx),
            picker.text(cx, keys::connection::PROFILES_DELETE_CONFIRM),
            "a single delete asks the Tauri question, not the bulk count"
        );
        assert_eq!(picker.checked_ids_for_test(), ["web"]);
        assert!(
            picker.last_delete_request_for_test().is_none(),
            "opening the confirmation must not delete anything"
        );
    });

    click(harness.visual, DELETE_CONFIRM_ID);
    harness.visual.update(|_, cx| {
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_delete_request_for_test(),
            Some(vec!["api".to_string()]),
            "only the row's own profile is deleted"
        );
        assert_eq!(picker.single_delete_target_for_test(), None);
        assert_eq!(
            picker.checked_ids_for_test(),
            ["web"],
            "a single delete leaves the checked rows untouched"
        );
        assert!(!picker.delete_confirm_is_open());
        assert!(picker.notice().is_some());
        assert!(picker.is_open());
    });
}

#[gpui_kit::test]
fn checked_rows_still_use_the_bulk_delete_question(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
        });
    });
    open_picker(&mut harness);
    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}0"));
    click(harness.visual, &format!("{ROW_TOGGLE_PREFIX}1"));
    click(harness.visual, DELETE_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.delete_confirm_is_open());
        assert_eq!(picker.single_delete_target_for_test(), None);
        assert_eq!(
            picker.delete_title_for_test(cx),
            picker.text(cx, keys::SAVED_CONNECTIONS_DELETE_SELECTED)
        );
        let description = picker.delete_description_for_test(cx);
        assert!(description.contains("2 connections"), "{description}");
        assert_ne!(
            picker.delete_question_for_test(cx),
            picker.text(cx, keys::connection::PROFILES_DELETE_CONFIRM),
            "the bulk confirmation keeps its counted question"
        );
        assert_eq!(picker.checked_ids_for_test(), ["api", "web"]);
    });
}

#[gpui_kit::test]
fn the_delete_modal_warns_about_tunnels_using_the_profile(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_delete_result_for_test(Ok(()));
            picker.set_delete_tunnels_for_test(vec![
                "Web tunnel".to_string(),
                "DB tunnel".to_string(),
                "Metrics tunnel".to_string(),
                "Extra tunnel".to_string(),
            ]);
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{ROW_DELETE_PREFIX}0"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.delete_confirm_is_open());
        assert_eq!(
            picker.delete_title_for_test(cx),
            picker.text(cx, keys::connection::PROFILES_DELETE)
        );
        let description = picker.delete_description_for_test(cx);
        assert!(description.contains("API"), "{description}");
        assert!(
            description.contains("4 port-forwarding tunnel(s)"),
            "{description}"
        );
        assert!(
            description.contains("Web tunnel, DB tunnel, Metrics tunnel (+1)"),
            "{description}"
        );
        assert_eq!(
            picker.delete_tunnel_names_for_test(),
            vec![
                "Web tunnel".to_string(),
                "DB tunnel".to_string(),
                "Metrics tunnel".to_string(),
                "Extra tunnel".to_string(),
            ]
        );
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(harness.visual.debug_bounds(DELETE_PANEL_ID).is_some());
    assert!(harness.visual.debug_bounds(DELETE_CLOSE_ID).is_some());

    click(harness.visual, DELETE_CANCEL_ID);
    harness.visual.update(|_, cx| {
        assert!(!picker(&root, cx).delete_confirm_is_open());
    });
}

#[gpui_kit::test]
fn row_metadata_names_the_auth_method_port_and_jumps(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    let profiles = vec![
        rich_summary("key", "Key Auth", 22, "key", &[]),
        rich_summary("port", "Custom Port", 2222, "password", &[]),
        rich_summary("via-one", "One Jump", 22, "agent", &["bastion.example"]),
        rich_summary(
            "via-two",
            "Two Jumps",
            22,
            "interactive",
            &["bastion.example", "inner.example"],
        ),
        summary("plain", "Plain", "plain.example", "me", None),
    ];
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(profiles), cx);
        });
    });
    open_picker(&mut harness);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.metadata_items_for_test("key", cx),
            ["SSH".to_string(), "Key auth".to_string()]
        );
        assert_eq!(
            picker.metadata_items_for_test("port", cx),
            [
                "SSH".to_string(),
                "Password auth".to_string(),
                "Port 2222".to_string()
            ]
        );
        assert_eq!(
            picker.metadata_items_for_test("via-one", cx),
            [
                "SSH".to_string(),
                "Agent auth".to_string(),
                "via bastion.example".to_string()
            ]
        );
        assert_eq!(
            picker.metadata_items_for_test("via-two", cx),
            [
                "SSH".to_string(),
                "Interactive auth".to_string(),
                "via 2 jumps".to_string()
            ]
        );
        assert_eq!(
            picker.metadata_items_for_test("plain", cx),
            ["SSH".to_string()],
            "a default connection adds nothing to the SSH badge"
        );
    });

    // Every extra item is painted, while a plain row keeps its short height.
    for id in ["key", "port", "via-one", "via-two"] {
        let selector: &'static str =
            Box::leak(format!("{ROW_METADATA_PREFIX}{id}").into_boxed_str());
        assert!(
            harness.visual.debug_bounds(selector).is_some(),
            "{id} should show its metadata line"
        );
    }
    let plain: &'static str = Box::leak(format!("{ROW_METADATA_PREFIX}plain").into_boxed_str());
    assert!(
        harness.visual.debug_bounds(plain).is_none(),
        "a plain row should not draw an empty metadata line"
    );
}

#[gpui_kit::test]
fn the_stored_collapsed_groups_open_collapsed(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_listing_options_for_test(
                ListingOptions {
                    sort: ProfileSort::Group,
                    recents: Vec::new(),
                    collapsed_keys: vec!["Prod".to_string()],
                },
                cx,
            );
        });
    });
    open_picker(&mut harness);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.collapsed_keys_for_test(),
            vec!["Prod".to_string()],
            "the stored collapsed group is applied on open"
        );
        assert_eq!(
            picker.visible_ids_for_test(),
            vec!["loose".to_string()],
            "the collapsed group hides its rows"
        );
    });
}

#[gpui_kit::test]
fn a_group_toggled_before_the_stored_groups_arrive_is_kept(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(grouped_profiles()), cx);
            picker.set_listing_options_for_test(
                ListingOptions {
                    sort: ProfileSort::Group,
                    recents: Vec::new(),
                    collapsed_keys: Vec::new(),
                },
                cx,
            );
        });
    });
    open_picker(&mut harness);

    click(harness.visual, &format!("{GROUP_ID_PREFIX}Prod"));
    harness.visual.update(|_, cx| {
        assert_eq!(
            picker(&root, cx).collapsed_keys_for_test(),
            vec!["Prod".to_string()]
        );
    });

    // The stored set read when the picker opened arrives now; the toggle the
    // user made first must win over it.
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.load_collapsed_keys_for_test(Vec::new(), cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.collapsed_keys_for_test(),
            vec!["Prod".to_string()],
            "a late read must not expand the group"
        );
        assert_eq!(picker.visible_ids_for_test(), vec!["loose".to_string()]);
    });
}

#[test]
fn a_serial_profile_lists_its_port_and_framing_beside_ssh_rows() {
    let listing = listing(&[
        SavedProfileSummary::from(summary("web", "Web", "web.example", "deploy", None)),
        serial_summary("console", "Console", "/dev/ttyUSB0"),
    ]);
    let console = listing
        .profile("console")
        .expect("the serial profile should be listed");
    assert!(console.summary().is_serial());
    assert_eq!(console.summary().endpoint(), "/dev/ttyUSB0");
    assert_eq!(
        console.summary().serial_summary.as_deref(),
        Some("115200 8N1")
    );
    assert_eq!(console.summary().connection_type, "serial");
    // The row chooses its icon and its search projection from the summary.
    assert_eq!(
        row_icon(console.summary()),
        RowIcon::Glyph(tterm_ui::components::icons::USB)
    );
    let web = listing
        .profile("web")
        .expect("the SSH profile should be listed");
    assert_eq!(
        row_icon(web.summary()),
        RowIcon::Glyph(tterm_ui::components::icons::SERVER)
    );
}

#[test]
fn a_serial_profile_is_found_by_its_port_name_and_group() {
    let mut item = serial_summary("console", "Console", "/dev/ttyUSB0");
    item.group_path = Some("Field / Boards".to_string());
    let mut listing = listing(&[
        item,
        SavedProfileSummary::from(summary("web", "Web", "web.example", "deploy", None)),
    ]);

    assert!(listing.set_query("ttyusb0".to_string()));
    assert_eq!(ids(&listing), ["console"]);
    assert!(listing.set_query("console".to_string()));
    assert_eq!(ids(&listing), ["console"]);
    assert!(listing.set_query("boards".to_string()));
    assert_eq!(ids(&listing), ["console"]);
    assert!(listing.set_query("missing".to_string()));
    assert!(listing.visible_is_empty());
}

#[test]
fn a_recent_serial_profile_leads_the_recent_order() {
    let mut listing = listing(&[
        SavedProfileSummary::from(summary("web", "Web", "web.example", "deploy", None)),
        serial_summary("console", "Console", "/dev/ttyUSB0"),
    ]);
    assert!(listing.set_sort(ProfileSort::Recent));
    listing.set_recents(&[
        RecentProfile {
            profile_id: "web".to_string(),
            last_used_at: 1,
        },
        RecentProfile {
            profile_id: "console".to_string(),
            last_used_at: 5,
        },
    ]);
    assert_eq!(listing.visible_ids()[0], "console");
}

#[gpui_kit::test]
fn a_serial_row_shows_the_serial_badge_and_its_framing(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_connection_profiles_for_test(
                Ok(vec![serial_summary("console", "Console", "/dev/ttyUSB0")]),
                cx,
            );
        });
    });
    open_picker(&mut harness);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.selected_profile_id(), Some("console"));
        assert_eq!(
            picker.metadata_items_for_test("console", cx),
            ["Serial".to_string(), "115200 8N1".to_string()]
        );
    });
    harness.visual.update(|window, _| window.remove_window());
}
