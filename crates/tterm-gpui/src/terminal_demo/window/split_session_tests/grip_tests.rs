//! The split-pane grip, its floating action row and pane dragging.

use std::time::Duration;

use gpui_kit::{Entity, MouseButton, TestAppContext, VisualTestContext, point, px};
use tterm_core::config::AppConfig;
use tterm_core::config::panes::PaneConfig;
use tterm_core::workspace::tab_groups::get_pane_ids;

use super::*;

fn selector(id: String) -> &'static str {
    Box::leak(id.into_boxed_str())
}

fn open_workspace(
    cx: &mut TestAppContext,
    show_headers: bool,
) -> (GpuiRuntime, Entity<Prototype>, &mut VisualTestContext) {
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
    let config = AppConfig {
        panes: PaneConfig {
            show_headers,
            ..PaneConfig::default()
        },
        ..AppConfig::default()
    };
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, CommandSpec::Shell, config, cx)
    });
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.select_tab(1, window, cx);
        });
        window.render_frame(cx);
    });
    (runtime, root, visual)
}

fn open_split(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, CommandSpec::Shell, &workspace.ui.locale, cx)
            });
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Right, window, cx);
        });
        window.render_frame(cx);
    });
}

fn grip_present(visual: &mut VisualTestContext, tab_id: usize) -> bool {
    visual
        .debug_bounds(selector(format!("workspace-pane-grip-{tab_id}")))
        .is_some()
}

fn click_at(visual: &mut VisualTestContext, position: gpui_kit::Point<gpui_kit::Pixels>) {
    visual.simulate_mouse_down(position, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(position, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
}

fn session_is_live(workspace: &Prototype, id: usize) -> bool {
    workspace
        .tabs
        .get(id)
        .and_then(|tab| tab.binding.as_ref())
        .and_then(|binding| binding.session())
        .is_some_and(|session| session.is_live())
}

#[gpui_kit::test]
fn an_unsplit_tab_paints_no_grip(cx: &mut TestAppContext) {
    let (_runtime, _root, visual) = open_workspace(cx, true);
    assert!(!grip_present(visual, 1), "a single pane shows no grip");
}

#[gpui_kit::test]
fn splitting_a_card_paints_a_grip_on_each_pane(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    assert!(grip_present(visual, 1), "the first pane shows its grip");
    assert!(grip_present(visual, 2), "the second pane shows its grip");
}

#[gpui_kit::test]
fn hidden_headers_paint_no_grip_or_grip_inset(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, false);
    open_split(visual, &root);
    assert!(!grip_present(visual, 1));
    assert!(!grip_present(visual, 2));
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        let tab = workspace.tabs.get(1).expect("the first tab exists");
        assert_eq!(
            tab.view.read(cx).top_inset(),
            0.0,
            "the terminal does not reserve a hidden grip band"
        );
    });
}

#[gpui_kit::test]
fn a_visible_grip_reserves_its_band_above_the_terminal(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        let tab = workspace.tabs.get(1).expect("the first tab exists");
        assert!(
            tab.view.read(cx).top_inset() > 0.0,
            "the terminal reserves the split card's grip band"
        );
    });
}

#[gpui_kit::test]
fn a_zoomed_split_pane_still_paints_its_grip(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(workspace.splits.toggle_zoom(2));
            cx.notify();
        });
        window.render_frame(cx);
    });
    assert!(
        grip_present(visual, 2),
        "the zoomed pane belongs to a split card and keeps its grip"
    );
}

#[gpui_kit::test]
fn clicking_split_right_on_a_split_shell_grip_creates_another_pane(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.split_shell(Edge::Right, window, cx);
        });
        window.render_frame(cx);
    });
    visual.update(|_, cx| {
        assert_eq!(root.read(cx).splits.card_panes(1).len(), 2);
    });

    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    click_at(visual, grip);
    let action = visual
        .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
        .expect("pinning the grip shows its action row");
    assert!(action.size.width > px(0.0));

    let split_right = visual
        .debug_bounds(selector("workspace-pane-grip-split-right-1".to_string()))
        .expect("the pinned row shows Split Right")
        .center();
    click_at(visual, split_right);
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(
            workspace.splits.card_panes(1).len(),
            3,
            "Split Right adds a pane to the split card"
        );
        assert!(matches!(
            workspace.splits.root(1),
            Some(tterm_core::workspace::tab_groups::PaneNode::Split { .. })
        ));
    });
}

#[gpui_kit::test]
fn dragging_a_pane_grip_onto_the_other_pane_keeps_both_sessions_live(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(grip.x + px(10.), grip.y),
        MouseButton::Left,
        Default::default(),
    );
    visual.update(|window, cx| window.render_frame(cx));
    let drop = visual
        .debug_bounds(selector("workspace-pane-drop-2".to_string()))
        .expect("the other pane arms its drop surface");
    let right = point(drop.right() - px(8.), drop.center().y);
    visual.simulate_mouse_move(right, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(right, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));

    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.len(), 2, "no duplicate session is opened");
        let panes = workspace
            .splits
            .root(1)
            .map(get_pane_ids)
            .unwrap_or_default();
        assert_eq!(panes.len(), 2, "the card still holds two panes");
        assert_eq!(
            panes,
            vec!["2".to_string(), "1".to_string()],
            "dropping pane 1 on the right edge of pane 2 puts pane 1 on the right"
        );
        assert!(session_is_live(workspace, 1), "pane 1 stays live");
        assert!(session_is_live(workspace, 2), "pane 2 stays live");
    });
    let left = visual
        .debug_bounds(selector("workspace-pane-2".to_string()))
        .expect("pane 2 is laid out");
    let right = visual
        .debug_bounds(selector("workspace-pane-1".to_string()))
        .expect("pane 1 is laid out");
    assert!(
        left.right() <= right.left() + px(1.0),
        "the rearranged panes sit side by side with pane 1 on the right"
    );
}

#[gpui_kit::test]
fn hovering_the_grip_shows_its_action_row(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_move(grip, None, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
            .is_some(),
        "hovering the grip reveals its action row"
    );
}

#[gpui_kit::test]
fn hovering_then_clicking_split_right_does_not_require_pinning_the_grip(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_move(grip, None, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
    let split_right = visual
        .debug_bounds(selector("workspace-pane-grip-split-right-1".to_string()))
        .expect("hovering the grip shows Split Right")
        .center();
    visual.simulate_mouse_move(split_right, None, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
            .is_some(),
        "moving from the bar onto the action row keeps the row open"
    );
    click_at(visual, split_right);
    visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).splits.card_panes(1).len(),
            3,
            "Split Right runs from a hovered grip without a pinning click"
        );
    });
}

#[gpui_kit::test]
fn leaving_the_grip_hides_its_action_row_after_a_short_delay(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_move(grip, None, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
            .is_some(),
        "hovering the grip reveals its action row"
    );

    let pane = visual
        .debug_bounds(selector("workspace-pane-1".to_string()))
        .expect("the first pane is laid out")
        .center();
    visual.simulate_mouse_move(pane, None, Default::default());
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
            .is_some(),
        "the action row stays briefly after the pointer leaves"
    );

    visual.executor().advance_clock(Duration::from_millis(181));
    visual.run_until_parked();
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        visual
            .debug_bounds(selector("workspace-pane-grip-actions-1".to_string()))
            .is_none(),
        "the action row hides after the hover delay"
    );
}

#[gpui_kit::test]
fn mouse_down_on_the_grip_focuses_that_pane_immediately(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(
            workspace.tabs.active_id(),
            1,
            "the grip's pane takes the keyboard on mouse down"
        );
        assert!(
            workspace
                .tabs
                .active()
                .view
                .read(cx)
                .focus_handle()
                .is_focused(window),
            "the grip's terminal is focused without waiting for mouse up"
        );
    });
    visual.simulate_mouse_up(grip, MouseButton::Left, Default::default());
}

#[gpui_kit::test]
fn dragging_a_pane_grip_onto_the_tab_bar_breaks_it_into_its_own_tab(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open_workspace(cx, true);
    open_split(visual, &root);
    let grip = visual
        .debug_bounds(selector("workspace-pane-grip-1".to_string()))
        .expect("the first pane shows its grip")
        .center();
    visual.simulate_mouse_down(grip, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(grip.x + px(10.), grip.y),
        MouseButton::Left,
        Default::default(),
    );
    visual.update(|window, cx| window.render_frame(cx));
    let tab = visual
        .debug_bounds("session-tab-1")
        .expect("the split card is on the tab bar")
        .center();
    visual.simulate_mouse_move(tab, MouseButton::Left, Default::default());
    visual.simulate_mouse_up(tab, MouseButton::Left, Default::default());
    visual.update(|window, cx| window.render_frame(cx));

    visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(
            workspace.splits.card_active_ids().len(),
            2,
            "the dragged pane becomes its own tab"
        );
        assert!(!workspace.splits.is_split(1));
        assert!(!workspace.splits.is_split(2));
        assert!(session_is_live(workspace, 1), "pane 1 stays live");
        assert!(session_is_live(workspace, 2), "pane 2 stays live");
    });
}
