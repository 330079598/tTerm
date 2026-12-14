//! Regressions for the group panel: create, subgroup, move, rename, delete and
//! cancel, plus the pure move-cycle rules.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{App, Context, Entity, MouseButton, TestAppContext, VisualTestContext, Window};
use tterm_core::config::AppConfig;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::profiles::types::ProfileGroup;

use super::super::{OPEN_BUTTON_ID, SavedConnectionsUi};
use super::{
    GROUP_ADMIN_BUTTON_ID, GROUP_ADMIN_CLEAR_PARENT_ID, GROUP_ADMIN_CREATE_ID,
    GROUP_ADMIN_DELETE_CANCEL_ID, GROUP_ADMIN_DELETE_CONFIRM_ID, GROUP_ADMIN_DELETE_DIALOG_ID,
    GROUP_ADMIN_DELETE_ID, GROUP_ADMIN_MOVE_ID, GROUP_ADMIN_MOVE_PANEL_ID,
    GROUP_ADMIN_MOVE_TARGET_PREFIX, GROUP_ADMIN_MOVE_TOP_ID, GROUP_ADMIN_NEW_SUBGROUP_ID,
    GROUP_ADMIN_PANEL_ID, GROUP_ADMIN_PARENT_ID, GROUP_ADMIN_RENAME_ID, GROUP_ADMIN_ROW_PREFIX,
    GroupChange, can_move_group_to, valid_move_parents,
};
use crate::terminal_demo::command::CommandSpec;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::window::Prototype;
use crate::terminal_demo::window::split_session_tests::make_workspace_with;

struct Harness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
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

/// Leaks one selector for the test's lifetime, as `debug_bounds` wants a
/// `'static` one.
fn selector(value: String) -> &'static str {
    Box::leak(value.into_boxed_str())
}

fn click(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.simulate_mouse_down(center, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(center, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn open_picker(harness: &mut Harness<'_>) {
    click(harness.visual, OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
}

fn group(id: &str, name: &str) -> ProfileGroup {
    ProfileGroup {
        id: id.to_string(),
        name: name.to_string(),
        parent_id: None,
    }
}

fn child_group(id: &str, name: &str, parent_id: &str) -> ProfileGroup {
    ProfileGroup {
        id: id.to_string(),
        name: name.to_string(),
        parent_id: Some(parent_id.to_string()),
    }
}

/// `prod -> api`, with `dev` at the top level.
fn tree_groups() -> Vec<ProfileGroup> {
    vec![
        group("prod", "Prod"),
        child_group("api", "Api", "prod"),
        group("dev", "Dev"),
    ]
}

fn summary(id: &str, name: &str, group_path: Option<&str>) -> SavedSshProfileSummary {
    SavedSshProfileSummary {
        id: id.to_string(),
        name: name.to_string(),
        username: Some("me".to_string()),
        host: Some("host.example".to_string()),
        port: Some(22),
        group_path: group_path.map(str::to_string),
        auth_method: None,
        use_jump_host: None,
        jump_hosts: Vec::new(),
    }
}

fn open_group_panel(
    harness: &mut Harness<'_>,
    groups: Vec<ProfileGroup>,
    profiles: Vec<SavedSshProfileSummary>,
    change: Vec<ProfileGroup>,
) {
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_profiles_for_test(Ok(profiles), cx);
            picker.set_group_admin_groups_for_test(Ok(groups), cx);
            picker.set_group_change_for_test(Ok(change));
        });
    });
    open_picker(harness);
    click(harness.visual, GROUP_ADMIN_BUTTON_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(GROUP_ADMIN_PANEL_ID).is_some(),
        "the group panel should be open"
    );
}

fn ids<'a>(groups: &'a [&'a ProfileGroup]) -> Vec<&'a str> {
    groups.iter().map(|group| group.id.as_str()).collect()
}

/// Test scaffolding for seeding the group panel's reads and writes and for
/// reading back the state its buttons leave behind.
impl SavedConnectionsUi {
    fn set_group_admin_groups_for_test(
        &mut self,
        result: Result<Vec<ProfileGroup>, String>,
        cx: &mut Context<Self>,
    ) {
        self.group_admin.injected_groups = Some(result.clone());
        let instance = self.group_admin.instance;
        if self.group_admin.panel.is_some() {
            self.finish_group_admin_load(instance, result, cx);
        }
    }

    fn set_group_change_for_test(&mut self, result: Result<Vec<ProfileGroup>, String>) {
        self.group_admin.injected_change = Some(result);
    }

    fn group_admin_selected_for_test(&self) -> Option<&str> {
        self.group_admin.panel.as_ref()?.selected.as_deref()
    }

    fn group_admin_create_parent_for_test(&self) -> Option<&str> {
        self.group_admin.panel.as_ref()?.create_parent.as_deref()
    }

    fn group_admin_confirming_delete_for_test(&self) -> bool {
        self.group_admin_delete_is_open()
    }

    fn group_admin_error_for_test(&self) -> Option<&str> {
        self.group_admin.panel.as_ref()?.error.as_deref()
    }

    fn last_group_change_for_test(&self) -> Option<GroupChange> {
        self.group_admin.last_change.clone()
    }

    fn group_admin_names_for_test(&self) -> Vec<String> {
        let Some(panel) = self.group_admin.panel.as_ref() else {
            return Vec::new();
        };
        panel
            .groups
            .iter()
            .map(|group| group.name.clone())
            .collect()
    }

    fn group_admin_name_value_for_test(&self, cx: &App) -> String {
        self.group_admin_name(cx)
    }

    fn set_group_admin_name_for_test(
        &mut self,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self
            .group_admin
            .panel
            .as_ref()
            .and_then(|panel| panel.name.clone());
        if let Some(name) = name {
            name.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }
}

/// `root -> child -> grandchild`, plus another top-level group.
fn nested_groups() -> Vec<ProfileGroup> {
    vec![
        group("root", "Root"),
        child_group("child", "Child", "root"),
        child_group("grandchild", "Grandchild", "child"),
        group("other", "Other"),
    ]
}

#[test]
fn a_top_level_group_only_moves_under_another_top_level_group() {
    let groups = nested_groups();

    assert!(!can_move_group_to(&groups, "root", None));
    assert!(!can_move_group_to(&groups, "root", Some("root")));
    assert!(!can_move_group_to(&groups, "root", Some("child")));
    assert!(!can_move_group_to(&groups, "root", Some("grandchild")));
    assert!(can_move_group_to(&groups, "root", Some("other")));
    assert_eq!(ids(&valid_move_parents(&groups, "root")), ["other"]);
}

#[test]
fn a_nested_group_cannot_move_under_itself_its_parent_or_a_descendant() {
    let groups = nested_groups();

    assert!(can_move_group_to(&groups, "child", None));
    assert!(!can_move_group_to(&groups, "child", Some("child")));
    assert!(!can_move_group_to(&groups, "child", Some("root")));
    assert!(!can_move_group_to(&groups, "child", Some("grandchild")));
    assert_eq!(ids(&valid_move_parents(&groups, "child")), ["other"]);

    assert!(can_move_group_to(&groups, "grandchild", None));
    assert!(can_move_group_to(&groups, "grandchild", Some("root")));
    assert!(!can_move_group_to(
        &groups,
        "grandchild",
        Some("grandchild")
    ));
    assert!(!can_move_group_to(&groups, "grandchild", Some("child")));
    assert_eq!(
        ids(&valid_move_parents(&groups, "grandchild")),
        ["root", "other"]
    );

    assert!(!can_move_group_to(&groups, "missing", None));
    assert!(!can_move_group_to(&groups, "child", Some("missing")));
}

#[test]
fn malformed_groups_end_the_parent_walk_without_hanging() {
    let groups = vec![
        child_group("a", "A", "b"),
        child_group("b", "B", "a"),
        child_group("c", "C", "b"),
        group("d", "D"),
    ];

    assert!(can_move_group_to(&groups, "a", None));
    assert!(!can_move_group_to(&groups, "a", Some("a")));
    assert!(!can_move_group_to(&groups, "a", Some("b")));
    assert!(!can_move_group_to(&groups, "a", Some("c")));
    assert!(can_move_group_to(&groups, "a", Some("d")));
    assert_eq!(ids(&valid_move_parents(&groups, "a")), ["d"]);

    // A group outside the cycle may still move into it: the walk repeats an id
    // and stops instead of following the cycle forever.
    assert!(can_move_group_to(&groups, "d", Some("a")));
    assert_eq!(ids(&valid_move_parents(&groups, "d")), ["a", "b", "c"]);
}

#[gpui_kit::test]
fn creating_a_group_sends_the_trimmed_name_and_keeps_the_panel_open(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        Vec::new(),
        Vec::new(),
        vec![group("prod", "Prod")],
    );

    harness.visual.simulate_input("  Prod  ");
    click(harness.visual, GROUP_ADMIN_CREATE_ID);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Create {
                name: "Prod".to_string(),
                parent_id: None,
            })
        );
        assert_eq!(picker.group_admin_names_for_test(), ["Prod"]);
        assert_eq!(picker.group_admin_name_value_for_test(cx), "");
        assert_eq!(picker.group_admin_selected_for_test(), None);
        assert!(picker.group_admin_is_open());
    });
    assert!(harness.visual.debug_bounds(GROUP_ADMIN_PANEL_ID).is_some());
}

#[gpui_kit::test]
fn a_subgroup_is_created_under_the_selected_parent(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(&mut harness, tree_groups(), Vec::new(), tree_groups());

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}prod"));
    click(harness.visual, GROUP_ADMIN_NEW_SUBGROUP_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.group_admin_create_parent_for_test(), Some("prod"));
        assert_eq!(picker.group_admin_name_value_for_test(cx), "");
    });
    assert!(
        harness.visual.debug_bounds(GROUP_ADMIN_PARENT_ID).is_some(),
        "the parent banner should be visible"
    );

    harness.visual.simulate_input("Api");
    click(harness.visual, GROUP_ADMIN_CREATE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Create {
                name: "Api".to_string(),
                parent_id: Some("prod".to_string()),
            })
        );
        assert_eq!(picker.group_admin_create_parent_for_test(), None);
        assert_eq!(picker.group_admin_selected_for_test(), None);
        assert_eq!(picker.group_admin_name_value_for_test(cx), "");
    });

    // Clearing the parent turns the same flow back into a top-level create.
    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}prod"));
    click(harness.visual, GROUP_ADMIN_NEW_SUBGROUP_ID);
    click(harness.visual, GROUP_ADMIN_CLEAR_PARENT_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(picker(&root, cx).group_admin_create_parent_for_test(), None);
    });
    assert!(harness.visual.debug_bounds(GROUP_ADMIN_PARENT_ID).is_none());

    harness.visual.simulate_input("Web");
    click(harness.visual, GROUP_ADMIN_CREATE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            picker(&root, cx).last_group_change_for_test(),
            Some(GroupChange::Create {
                name: "Web".to_string(),
                parent_id: None,
            })
        );
    });
}

#[gpui_kit::test]
fn moving_a_subgroup_to_the_top_level_keeps_it_selected(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        tree_groups(),
        Vec::new(),
        vec![
            group("api", "Api"),
            group("prod", "Prod"),
            group("dev", "Dev"),
        ],
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}api"));
    click(harness.visual, GROUP_ADMIN_MOVE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(GROUP_ADMIN_MOVE_PANEL_ID)
            .is_some()
    );
    assert!(
        harness
            .visual
            .debug_bounds(GROUP_ADMIN_MOVE_TOP_ID)
            .is_some()
    );
    for hidden in ["api", "prod"] {
        assert!(
            harness
                .visual
                .debug_bounds(selector(format!(
                    "{GROUP_ADMIN_MOVE_TARGET_PREFIX}{hidden}"
                )))
                .is_none(),
            "{hidden} must not be offered as a target"
        );
    }
    assert!(
        harness
            .visual
            .debug_bounds(selector(format!("{GROUP_ADMIN_MOVE_TARGET_PREFIX}dev")))
            .is_some()
    );

    click(harness.visual, GROUP_ADMIN_MOVE_TOP_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Move {
                id: "api".to_string(),
                parent_id: None,
            })
        );
        assert_eq!(picker.group_admin_selected_for_test(), Some("api"));
    });
    assert!(
        harness
            .visual
            .debug_bounds(GROUP_ADMIN_MOVE_PANEL_ID)
            .is_none(),
        "a finished move closes the target picker"
    );
    assert!(harness.visual.debug_bounds(GROUP_ADMIN_PANEL_ID).is_some());
}

#[gpui_kit::test]
fn moving_a_group_offers_only_destinations_outside_its_subtree(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        tree_groups(),
        Vec::new(),
        vec![
            group("dev", "Dev"),
            child_group("prod", "Prod", "dev"),
            child_group("api", "Api", "prod"),
        ],
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}prod"));
    click(harness.visual, GROUP_ADMIN_MOVE_ID);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(GROUP_ADMIN_MOVE_TOP_ID)
            .is_none(),
        "a top-level group has no top-level move"
    );
    for hidden in ["prod", "api"] {
        assert!(
            harness
                .visual
                .debug_bounds(selector(format!(
                    "{GROUP_ADMIN_MOVE_TARGET_PREFIX}{hidden}"
                )))
                .is_none(),
            "{hidden} must not be offered as a target"
        );
    }

    click(
        harness.visual,
        selector(format!("{GROUP_ADMIN_MOVE_TARGET_PREFIX}dev")),
    );
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Move {
                id: "prod".to_string(),
                parent_id: Some("dev".to_string()),
            })
        );
        assert_eq!(picker.group_admin_selected_for_test(), Some("prod"));
    });
}

#[gpui_kit::test]
fn a_failed_move_keeps_the_selection_and_reports_the_error(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(&mut harness, tree_groups(), Vec::new(), tree_groups());
    harness.visual.update(|_, cx| {
        with_picker(&root, cx, |picker, _| {
            picker.set_group_change_for_test(Err("boom".to_string()));
        });
    });

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}api"));
    click(harness.visual, GROUP_ADMIN_MOVE_ID);
    click(harness.visual, GROUP_ADMIN_MOVE_TOP_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Move {
                id: "api".to_string(),
                parent_id: None,
            })
        );
        assert_eq!(picker.group_admin_selected_for_test(), Some("api"));
        assert!(picker.group_admin_error_for_test().is_some());
        assert!(picker.group_admin_is_open());
    });
    assert!(harness.visual.debug_bounds(GROUP_ADMIN_PANEL_ID).is_some());
}

#[gpui_kit::test]
fn an_invalid_move_target_sends_no_request(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(&mut harness, tree_groups(), Vec::new(), tree_groups());

    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.select_group_for_admin("api", window, cx);
            picker.move_group_from_admin(Some("api".to_string()), window, cx);
            picker.move_group_from_admin(Some("prod".to_string()), window, cx);
            picker.select_group_for_admin("prod", window, cx);
            picker.move_group_from_admin(Some("api".to_string()), window, cx);
        });
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.last_group_change_for_test(), None);
        assert_eq!(picker.group_admin_selected_for_test(), Some("prod"));
    });
}

#[gpui_kit::test]
fn selecting_a_group_fills_the_name_field_and_rename_uses_it(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        vec![group("prod", "Prod"), group("dev", "Dev")],
        Vec::new(),
        vec![group("prod", "Production"), group("dev", "Dev")],
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}prod"));
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(picker.group_admin_selected_for_test(), Some("prod"));
        assert_eq!(picker.group_admin_name_value_for_test(cx), "Prod");
    });
    harness.visual.update(|window, cx| {
        with_picker(&root, cx, |picker, cx| {
            picker.set_group_admin_name_for_test("Production", window, cx);
        });
    });

    click(harness.visual, GROUP_ADMIN_RENAME_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Rename {
                id: "prod".to_string(),
                name: "Production".to_string()
            })
        );
        assert_eq!(picker.group_admin_names_for_test(), ["Production", "Dev"]);
        assert_eq!(picker.group_admin_selected_for_test(), Some("prod"));
    });
}

#[gpui_kit::test]
fn deleting_a_group_opens_a_confirmation_modal(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        vec![group("prod", "Prod"), group("dev", "Dev")],
        vec![summary("web", "Web", Some("Prod"))],
        vec![group("prod", "Prod")],
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}dev"));
    click(harness.visual, GROUP_ADMIN_DELETE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.group_admin_confirming_delete_for_test());
        assert_eq!(
            picker.group_admin_delete_target_for_test(),
            Some(("Dev", None, 0))
        );
        assert_eq!(picker.last_group_change_for_test(), None);
    });
    assert!(
        harness
            .visual
            .debug_bounds(GROUP_ADMIN_DELETE_DIALOG_ID)
            .is_some()
    );

    click(harness.visual, GROUP_ADMIN_DELETE_CANCEL_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.group_admin_confirming_delete_for_test());
        assert_eq!(picker.last_group_change_for_test(), None);
        assert!(picker.group_admin_is_open());
    });

    click(harness.visual, GROUP_ADMIN_DELETE_ID);
    click(harness.visual, GROUP_ADMIN_DELETE_CONFIRM_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Delete {
                id: "dev".to_string()
            })
        );
        assert_eq!(picker.group_admin_names_for_test(), ["Prod"]);
        assert_eq!(picker.group_admin_selected_for_test(), None);
        assert!(!picker.group_admin_confirming_delete_for_test());
    });
}

#[gpui_kit::test]
fn a_nested_group_delete_modal_names_its_parent_path_and_profile_count(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        tree_groups(),
        vec![
            summary("one", "One", Some("Prod / Api")),
            summary("two", "Two", Some("Prod / Api")),
            summary("three", "Three", Some("Prod")),
        ],
        tree_groups(),
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}api"));
    click(harness.visual, GROUP_ADMIN_DELETE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.group_admin_delete_target_for_test(),
            Some(("Api", Some("Prod"), 2))
        );
    });
}

#[gpui_kit::test]
fn an_empty_name_reports_the_required_error_without_a_request(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(&mut harness, Vec::new(), Vec::new(), Vec::new());

    click(harness.visual, GROUP_ADMIN_CREATE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(picker.group_admin_error_for_test().is_some());
        assert_eq!(picker.last_group_change_for_test(), None);
        assert!(picker.group_admin_is_open());
    });
}

#[gpui_kit::test]
fn escape_closes_the_group_panel_and_keeps_the_picker_open(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        vec![group("prod", "Prod")],
        Vec::new(),
        Vec::new(),
    );

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.group_admin_is_open());
        assert!(picker.is_open());
    });
    assert!(harness.visual.debug_bounds(GROUP_ADMIN_PANEL_ID).is_none());
}

#[gpui_kit::test]
fn escape_enters_and_confirm_dismiss_or_run_the_group_delete_modal(cx: &mut TestAppContext) {
    let mut harness = harness(cx);
    let root = harness.root.clone();
    open_group_panel(
        &mut harness,
        vec![group("prod", "Prod"), group("dev", "Dev")],
        Vec::new(),
        vec![group("prod", "Prod")],
    );

    click(harness.visual, &format!("{GROUP_ADMIN_ROW_PREFIX}dev"));
    click(harness.visual, GROUP_ADMIN_DELETE_ID);
    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert!(!picker.group_admin_confirming_delete_for_test());
        assert!(picker.group_admin_is_open());
        assert_eq!(picker.last_group_change_for_test(), None);
    });

    click(harness.visual, GROUP_ADMIN_DELETE_ID);
    harness.visual.simulate_keystrokes("enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let picker = picker(&root, cx);
        assert_eq!(
            picker.last_group_change_for_test(),
            Some(GroupChange::Delete {
                id: "dev".to_string()
            })
        );
        assert!(!picker.group_admin_confirming_delete_for_test());
    });
}
