use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Entity, ExternalPaths, FileDropEvent, MouseButton, PlatformInput, ScrollHandle,
    TestAppContext, VisualTestContext, Window, div, point, px,
};
use tterm_core::config::AppConfig;

use super::advance_scroll;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::test_support::quiet_child;
use crate::app::window::Prototype;
use crate::app::window::session::split_session_tests::make_workspace_with;

struct Preview;
impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct Strip(ScrollHandle);
impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if cx.has_active_drag() {
            advance_scroll(&self.0, window);
        }
        div()
            .id("viewport")
            .w(px(300.))
            .h(px(40.))
            .flex()
            .overflow_x_scroll()
            .track_scroll(&self.0)
            .children((0usize..8).map(|index| {
                div()
                    .id(("slot", index))
                    .w(px(120.))
                    .h_full()
                    .flex_shrink_0()
                    .on_drag(index, |_, _, _, cx| cx.new(|_| Preview))
            }))
    }
}

struct WorkspaceHarness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for WorkspaceHarness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn open_two_tab_workspace<'a>(cx: &'a mut TestAppContext) -> WorkspaceHarness<'a> {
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
        make_workspace_with(&runtime, events, quiet_child(), AppConfig::default(), cx)
    });
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, quiet_child(), &workspace.ui.locale, cx)
            });
            workspace.splits.open(2);
            workspace.select_tab(1, window, cx);
        });
        window.render_frame(cx);
    });
    WorkspaceHarness {
        _runtime: runtime,
        root,
        visual,
    }
}

#[gpui_kit::test]
fn stationary_drag_keeps_scrolling_across_frames_and_release_stops_it(cx: &mut TestAppContext) {
    let scroll = ScrollHandle::new();
    let (_, visual) = cx.add_window_view(|_, _| Strip(scroll.clone()));
    visual.update(|window, cx| window.render_frame(cx));
    let start = scroll.bounds_for_item(0).unwrap().center();
    let edge = point(scroll.bounds().right() - px(2.), start.y);
    visual.simulate_mouse_down(start, MouseButton::Left, Default::default());
    visual.simulate_mouse_move(
        point(start.x + px(10.), start.y),
        MouseButton::Left,
        Default::default(),
    );
    visual.simulate_mouse_move(edge, MouseButton::Left, Default::default());
    let draw = |visual: &mut gpui_kit::VisualTestContext| {
        let scheduled = visual.update(|window, cx| window.simulate_next_frame(cx));
        visual.update(|window, cx| window.render_frame(cx));
        scheduled
    };
    for _ in 0..3 {
        let before = scroll.offset().x;
        assert!(draw(visual) > 0);
        assert!(scroll.offset().x < before);
    }
    let outside = point(edge.x, scroll.bounds().bottom() + px(10.));
    visual.simulate_mouse_move(outside, MouseButton::Left, Default::default());
    let stopped = scroll.offset();
    draw(visual);
    assert_eq!(scroll.offset(), stopped);
    visual.simulate_mouse_up(edge, MouseButton::Left, Default::default());
    let released = scroll.offset();
    draw(visual);
    assert_eq!(scroll.offset(), released);
}

#[gpui_kit::test]
fn moving_after_a_lost_mouse_up_does_not_start_a_tab_drag(cx: &mut TestAppContext) {
    let harness = open_two_tab_workspace(cx);
    let tab = harness
        .visual
        .debug_bounds("session-tab-1")
        .expect("session tab 1 is laid out")
        .center();

    // Simulate a press whose matching mouse-up was swallowed by the OS
    // (such as a Windows non-client resize/move modal loop).
    harness
        .visual
        .simulate_mouse_down(tab, MouseButton::Left, Default::default());
    harness.visual.simulate_mouse_move(
        point(tab.x + px(24.), tab.y + px(20.)),
        None,
        Default::default(),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));

    harness.visual.update(|_, cx| {
        assert!(
            !cx.has_active_drag(),
            "releasing the mouse before moving must not leave an active drag"
        );
        assert!(
            harness.root.read(cx).drag_layout.gesture.get().is_none(),
            "a stale press must not arm the tab drag layout"
        );
    });

    // A normal press-and-drag with the left button held still starts and ends cleanly.
    harness
        .visual
        .simulate_mouse_down(tab, MouseButton::Left, Default::default());
    harness.visual.simulate_mouse_move(
        point(tab.x + px(24.), tab.y),
        MouseButton::Left,
        Default::default(),
    );
    harness.visual.update(|_, cx| {
        assert!(
            cx.has_active_drag(),
            "holding the left button still starts a real tab drag"
        );
        assert!(harness.root.read(cx).drag_layout.gesture.get().is_some());
    });
    harness.visual.simulate_mouse_up(
        point(tab.x + px(24.), tab.y),
        MouseButton::Left,
        Default::default(),
    );
    harness.visual.update(|_, cx| {
        assert!(!cx.has_active_drag());
        assert!(harness.root.read(cx).drag_layout.gesture.get().is_none());
    });
}

#[gpui_kit::test]
fn moving_with_no_button_held_cancels_an_active_tab_drag(cx: &mut TestAppContext) {
    let harness = open_two_tab_workspace(cx);
    let tab = harness
        .visual
        .debug_bounds("session-tab-1")
        .expect("session tab 1 is laid out")
        .center();

    harness
        .visual
        .simulate_mouse_down(tab, MouseButton::Left, Default::default());
    harness.visual.simulate_mouse_move(
        point(tab.x + px(24.), tab.y),
        MouseButton::Left,
        Default::default(),
    );
    harness.visual.update(|_, cx| {
        assert!(cx.has_active_drag());
        assert!(harness.root.read(cx).drag_layout.gesture.get().is_some());
    });

    // Simulate the pointer returning after losing capture and releasing outside.
    harness.visual.simulate_mouse_move(
        point(tab.x + px(48.), tab.y + px(40.)),
        None,
        Default::default(),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));

    harness.visual.update(|_, cx| {
        assert!(
            !cx.has_active_drag(),
            "moving with no left button held must stop the stuck tab drag"
        );
        assert!(harness.root.read(cx).drag_layout.gesture.get().is_none());
    });
}

#[gpui_kit::test]
fn stale_tab_press_does_not_fire_on_a_later_press_elsewhere(cx: &mut TestAppContext) {
    let harness = open_two_tab_workspace(cx);
    let tab = harness
        .visual
        .debug_bounds("session-tab-1")
        .expect("session tab 1 is laid out")
        .center();

    // First press hits the tab and loses its mouse-up.
    harness
        .visual
        .simulate_mouse_down(tab, MouseButton::Left, Default::default());

    // Next press lands outside the tab strip, followed by a drag motion.
    let workspace_point = point(tab.x, tab.y + px(120.));
    harness
        .visual
        .simulate_mouse_down(workspace_point, MouseButton::Left, Default::default());
    harness.visual.simulate_mouse_move(
        point(workspace_point.x + px(24.), workspace_point.y + px(12.)),
        MouseButton::Left,
        Default::default(),
    );
    harness.visual.update(|window, cx| window.render_frame(cx));

    harness.visual.update(|_, cx| {
        assert!(
            !cx.has_active_drag(),
            "a stale pending mouse-down on a tab must not hijack a later drag"
        );
        assert!(harness.root.read(cx).drag_layout.gesture.get().is_none());
    });
}

#[gpui_kit::test]
fn pointer_guard_leaves_external_file_drags_alone(cx: &mut TestAppContext) {
    let harness = open_two_tab_workspace(cx);
    let target = point(px(120.), px(120.));

    harness.visual.update(|window, cx| {
        window.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered {
                position: target,
                paths: ExternalPaths::default(),
            }),
            cx,
        );
        assert!(cx.has_active_drag(), "external file drop activates a drag");
    });

    harness
        .visual
        .simulate_mouse_move(point(px(140.), px(140.)), None, Default::default());
    harness.visual.update(|window, cx| {
        let cancelled = harness.root.update(cx, |workspace, cx| {
            workspace.cancel_internal_drag(window, cx)
        });
        assert!(
            !cancelled,
            "internal drag cleanup must ignore external drops"
        );
        assert!(
            cx.has_active_drag(),
            "external file drag must stay active until the OS finishes it"
        );
    });
}
