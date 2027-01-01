use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{TestAppContext, VisualTestContext, px, size};
use tterm_terminal::grid::GridSize;

use super::{Reflow, SETTLE};
use crate::view::TerminalViewConfig;
use crate::view::input_tests::Harness;

fn drag(h: &Harness, cx: &mut TestAppContext, width: f32) {
    VisualTestContext::from_window(h.window, cx).simulate_resize(size(px(width), px(600.0)));
    h.draw(cx);
}

fn settle(cx: &mut TestAppContext) {
    cx.executor().advance_clock(SETTLE);
    cx.run_until_parked();
}

fn fill(h: &Harness, cx: &mut TestAppContext) {
    drag(h, cx, 1200.0);
    h.output(cx, &b"retained\r\n".repeat(9000));
    h.draw(cx);
}

#[gpui_kit::test]
fn drag_commits_only_the_final_width_and_keeps_live_output(cx: &mut TestAppContext) {
    let reports = Rc::new(RefCell::new(Vec::new()));
    let sink = Rc::clone(&reports);
    let h = Harness::with_view_config(
        cx,
        TerminalViewConfig {
            resize: Some(Rc::new(move |grid, _| sink.borrow_mut().push(grid))),
            ..Default::default()
        },
    );
    fill(&h, cx);
    reports.borrow_mut().clear();
    let initial = h.terminal.grid_size();
    drag(&h, cx, 1100.0);
    cx.executor().advance_clock(SETTLE / 2);
    drag(&h, cx, 900.0);
    h.output(cx, b"live-marker");
    cx.executor().advance_clock(SETTLE / 2);
    h.draw(cx);
    let target = h.view.read_with(cx, |v, _| {
        let Reflow::Waiting { target, .. } = v.reflow else {
            panic!("expected a pending width")
        };
        let snap = &v.last_frame.as_ref().unwrap().snapshot;
        assert_eq!(snap.grid(), initial);
        assert!(snap.rows().iter().any(|row| {
            row.cells()
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .contains("live-marker")
        }));
        target
    });
    assert!(target.columns < initial.columns);
    assert!(reports.borrow().is_empty());
    // Output and redraws at the same size must not restart the delay.
    cx.executor().advance_clock(SETTLE / 2);
    cx.run_until_parked();
    h.draw(cx);
    assert_eq!(reports.borrow().as_slice(), &[target]);
    assert_eq!(h.terminal.grid_size(), target);
    h.view.read_with(cx, |v, _| {
        assert_eq!(v.last_frame.as_ref().unwrap().grid(), target);
        assert!(matches!(v.reflow, Reflow::Idle));
    });
}

#[gpui_kit::test]
fn returning_to_the_old_size_or_hiding_cancels_the_timer(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    fill(&h, cx);
    let before = h.view.read_with(cx, |v, _| v.stats().resizes);
    drag(&h, cx, 800.0);
    drag(&h, cx, 1200.0);
    settle(cx);
    assert_eq!(before, h.view.read_with(cx, |v, _| v.stats().resizes));
    drag(&h, cx, 800.0);
    h.update(cx, |v, _, cx| v.set_visible(false, cx));
    settle(cx);
    assert_eq!(before, h.view.read_with(cx, |v, _| v.stats().resizes));
    h.update(cx, |v, _, cx| v.set_visible(true, cx));
    h.draw(cx);
    settle(cx);
    assert_eq!(before + 1, h.view.read_with(cx, |v, _| v.stats().resizes));
}

#[gpui_kit::test]
fn a_running_resize_paints_a_snapshot_without_touching_the_grid(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    fill(&h, cx);
    let original = h.terminal.grid_size();
    h.update(cx, |view, window, cx| {
        let bounds = view.last_bounds.unwrap();
        let before = view.stats().snapshots;
        view.start_reflow(
            GridSize::new(original.columns - 5, original.screen_lines),
            cx,
        );
        h.terminal.write(b"queued-output");
        view.notify_output(cx);
        view.prepare(bounds, window, cx);
        assert_eq!(view.stats().snapshots, before);
    });
    cx.run_until_parked();
    h.draw(cx);
    settle(cx);
    h.draw(cx);
    assert_eq!(h.terminal.grid_size(), original);
    h.view.read_with(cx, |v, _| {
        let frame = v.last_frame.as_ref().unwrap();
        assert_eq!(frame.grid(), original);
        assert!(frame.snapshot.rows().iter().any(|row| {
            row.cells()
                .iter()
                .map(|c| c.ch)
                .collect::<String>()
                .contains("queued-output")
        }));
    });
}

#[gpui_kit::test]
fn small_history_and_height_only_changes_still_resize_immediately(cx: &mut TestAppContext) {
    let h = Harness::new(cx);
    drag(&h, cx, 1200.0);
    let first = h.terminal.grid_size();
    drag(&h, cx, 900.0);
    assert!(h.terminal.grid_size().columns < first.columns);
    fill(&h, cx);
    assert_eq!(h.terminal.grid_size(), first);
    VisualTestContext::from_window(h.window, cx).simulate_resize(size(px(1200.0), px(400.0)));
    h.draw(cx);
    let shorter = h.terminal.grid_size();
    assert_eq!(shorter.columns, first.columns);
    assert!(shorter.screen_lines < first.screen_lines);
    h.view.read_with(cx, |v, _| {
        assert!(matches!(v.reflow, Reflow::Idle));
    });
}
