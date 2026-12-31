use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, Hsla, TestAppContext, VisualTestContext, point, px};
use tterm_core::config::AppConfig;
use tterm_core::config::panes::PaneConfig;
use tterm_ui::tokens::gpui::hsla;

use super::super::super::Prototype;
use super::super::split_session_tests::make_workspace_with;
use super::super::split_state::Edge;
use crate::app::command::CommandSpec;
use crate::app::runtime::{GpuiRuntime, test_runtime};
use crate::app::window::chrome::live_theme::terminal_background_hsla;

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

fn open(
    cx: &mut TestAppContext,
    dim_percent: u8,
) -> (GpuiRuntime, Entity<Prototype>, &mut VisualTestContext) {
    open_with(
        cx,
        AppConfig {
            panes: PaneConfig {
                dim_inactive_percent: dim_percent,
                ..PaneConfig::default()
            },
            ..AppConfig::default()
        },
    )
}

fn open_with(
    cx: &mut TestAppContext,
    config: AppConfig,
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
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, shell(), config, cx));
    (runtime, root, visual)
}

/// Opens a second tab and tiles it beside the first, which leaves the
/// second tab with the keyboard.
fn split_two(visual: &mut VisualTestContext, root: &Entity<Prototype>) {
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, shell(), &workspace.ui.locale, cx)
            });
            workspace.select_tab(1, window, cx);
            workspace.split_tab(2, 1, Edge::Right, window, cx);
        });
        window.render_frame(cx);
    });
}

fn dim_present(visual: &mut VisualTestContext, tab_id: usize) -> bool {
    let selector: &'static str = Box::leak(format!("workspace-pane-dim-{tab_id}").into_boxed_str());
    visual.debug_bounds(selector).is_some()
}

fn frame_present(visual: &mut VisualTestContext, tab_id: usize) -> bool {
    let selector: &'static str =
        Box::leak(format!("workspace-pane-frame-{tab_id}").into_boxed_str());
    visual.debug_bounds(selector).is_some()
}

#[gpui_kit::test]
fn a_single_tab_is_no_split_workspace_and_paints_no_frame(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open(cx, 0);
    visual.update(|window, cx| window.render_frame(cx));
    assert!(
        !visual.update(|_, cx| root.read(cx).is_split_workspace()),
        "the single-leaf card of an unsplit tab is not a tiled workspace"
    );
    assert!(
        !frame_present(visual, 1),
        "a single pane paints no active pane frame"
    );
}

#[gpui_kit::test]
fn only_the_active_tile_of_a_split_workspace_carries_the_frame(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open(cx, 0);
    split_two(visual, &root);
    assert!(
        visual.update(|_, cx| root.read(cx).is_split_workspace()),
        "two tiled panes make a split workspace"
    );
    assert!(
        frame_present(visual, 2),
        "the pane with the keyboard carries the frame"
    );
    assert!(
        !frame_present(visual, 1),
        "the pane without the keyboard carries no frame"
    );

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            assert!(workspace.splits.toggle_zoom(2));
            cx.notify();
        });
        window.render_frame(cx);
    });
    assert!(
        !visual.update(|_, cx| root.read(cx).is_split_workspace()),
        "a zoomed workspace shows one pane rather than tiles"
    );
    assert!(!frame_present(visual, 2), "a zoomed pane carries no frame");
}

#[gpui_kit::test]
fn only_the_pane_without_the_keyboard_dims(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open(cx, 30);
    split_two(visual, &root);
    assert!(
        dim_present(visual, 1),
        "the pane without the keyboard is dimmed"
    );
    assert!(!dim_present(visual, 2), "the focused pane stays clear");

    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx));
        window.render_frame(cx);
    });
    assert!(
        !dim_present(visual, 1),
        "focusing the pane takes its veil away"
    );
    assert!(
        dim_present(visual, 2),
        "the pane that lost the keyboard dims"
    );
}

#[gpui_kit::test]
fn a_zero_percent_setting_dims_no_pane(cx: &mut TestAppContext) {
    let (_runtime, root, visual) = open(cx, 0);
    split_two(visual, &root);
    assert!(!dim_present(visual, 1));
    assert!(!dim_present(visual, 2));
}

/// GPUI can split a rounded quad into strips. Check the actual clipped
/// primitives at the four corners, including the strip under the grip.
fn check_corners(visual: &mut VisualTestContext, pane: &'static str, color: Hsla, radius: f32) {
    let bounds = visual.debug_bounds(pane).expect("the pane is visible");
    visual.update(|window, _| {
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let inset = bounds.inset(px(0.5));
        for corner in [
            inset.origin,
            inset.top_right(),
            inset.bottom_left(),
            inset.bottom_right(),
        ] {
            let sample = corner.scale(scale);
            let mut fills = quads.iter().filter(|quad| {
                quad.background == color.into()
                    && quad.bounds.contains(&sample)
                    && quad.content_mask.bounds.contains(&sample)
            });
            let quad = fills.next().expect("the background reaches the corner");
            assert!(
                fills.next().is_none(),
                "each layer paints a corner only once"
            );
            assert_eq!(quad.corner_radii.top_left.as_f32(), radius * scale);
            if radius > 0. {
                assert_eq!(quad.bounds, bounds.scale(scale));
            }
        }
    });
}

#[gpui_kit::test]
fn transparent_terminals_and_inactive_veils_share_the_card_corners(cx: &mut TestAppContext) {
    let config = AppConfig {
        window_blur: true,
        window_blur_cells: true,
        window_opacity_percent: 50,
        panes: PaneConfig {
            dim_inactive_percent: 30,
            ..PaneConfig::default()
        },
        ..AppConfig::default()
    };
    let (_runtime, root, visual) = open_with(cx, config);
    let (background, veil) = visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let color = workspace.tabs.active().view.read(cx).palette().background;
        assert_eq!(color.a, 128);
        (
            terminal_background_hsla(color, 128. / 255.),
            hsla(workspace.ui.theme.colors.background, 0.3),
        )
    });
    check_corners(visual, "workspace-pane-1", background, 8.);
    split_two(visual, &root);
    check_corners(visual, "workspace-pane-1", background, 8.);
    check_corners(visual, "workspace-pane-2", background, 8.);
    check_corners(visual, "workspace-pane-1", veil, 8.);
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx));
        window.render_frame(cx);
    });
    check_corners(visual, "workspace-pane-2", veil, 8.);
}

#[gpui_kit::test]
fn a_gapless_split_keeps_square_translucent_backgrounds(cx: &mut TestAppContext) {
    let config = AppConfig {
        window_blur: true,
        window_blur_cells: true,
        window_opacity_percent: 50,
        ui_island_gap: 0,
        ..AppConfig::default()
    };
    let (_runtime, root, visual) = open_with(cx, config);
    split_two(visual, &root);
    let background = visual.update(|_, cx| {
        let color = root
            .read(cx)
            .tabs
            .active()
            .view
            .read(cx)
            .palette()
            .background;
        terminal_background_hsla(color, 128. / 255.)
    });
    check_corners(visual, "workspace-pane-1", background, 0.);
    check_corners(visual, "workspace-pane-2", background, 0.);
}

#[gpui_kit::test]
fn translucent_lower_arcs_interpolate_the_gap_and_cell_alpha(cx: &mut TestAppContext) {
    let config = AppConfig {
        window_blur: true,
        window_blur_cells: true,
        window_opacity_percent: 85,
        panes: PaneConfig {
            dim_inactive_percent: 0,
            ..PaneConfig::default()
        },
        ..AppConfig::default()
    };
    let (_runtime, root, visual) = open_with(cx, config);
    split_two(visual, &root);
    for scale in [1.25, 2.] {
        visual.update(|window, cx| {
            window.set_scale_factor(scale);
            window.render_frame(cx);
        });
        let bounds = visual.debug_bounds("workspace-pane-1").expect("left pane");
        visual.update(|window, cx| {
            let gap = root.read(cx).frame_surface(cx).titlebar.a;
            let cell = 217. / 255.;
            let radius = 8. * scale;
            let quads = window.painted_quads();
            let bottom = window.pixel_snap(bounds.bottom());
            for (edge, sign) in [(bounds.left(), 1.), (bounds.right(), -1.)] {
                let edge = window.pixel_snap(edge);
                for y in 0..radius as usize {
                    for x in 0..radius as usize {
                        let dx = x as f32 + 0.5;
                        let dy = y as f32 + 0.5;
                        let coverage = radius + 0.5 - (radius - dx).hypot(radius - dy);
                        if !(0.0..1.0).contains(&coverage) {
                            continue;
                        }
                        let sample = point(edge + px(sign * dx / scale), bottom - px(dy / scale))
                            .scale(scale);
                        let mut ground = quads.iter().filter(|q| {
                            q.bounds.contains(&sample)
                                && q.content_mask.bounds.contains(&sample)
                                && q.corner_radii == Default::default()
                                && !q.background.is_transparent()
                        });
                        let base = ground.next().expect("the edge pixel has a ground fill");
                        assert!(ground.next().is_none(), "overlapping edge fills");
                        let alpha = base.background.as_solid().expect("solid ground").a;
                        let composed = coverage * cell + alpha * (1. - coverage * cell);
                        let expected = gap + coverage * (cell - gap);
                        assert!((composed - expected).abs() < 1e-5, "{sample:?}");
                    }
                }
            }
        });
    }
}
