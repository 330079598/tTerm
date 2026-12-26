//! Split cards render the whole pane tree, and a tab drop moves the existing
//! terminal view beside the leaf under the pointer.

use std::{cell::Cell, rc::Rc};

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Bounds, Context, Div, Hsla, Pixels, Point, Stateful, Window, canvas, div,
    fill, outline, px,
};
use tterm_core::workspace::{
    pane_layout::{PaneMinimum, minimum_extent},
    tab_groups::{PaneNode, SplitOrientation, get_pane_ids},
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;

use super::super::chrome::live_theme::terminal_background_hsla;

use super::super::{
    Prototype, notifications,
    tabs::drag::{PaneDrag, TabDrag},
};
use super::split_state::Edge;
use crate::app_window::chrome::{island_cutout, shell};
mod grip;
mod sash;
pub(in crate::app::window) mod sftp_clip;

#[cfg(test)]
mod tests;

fn edge_at(bounds: Bounds<Pixels>, point: Point<Pixels>) -> Option<Edge> {
    if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) || !bounds.contains(&point) {
        return None;
    }
    let horizontal = f32::from(point.x - bounds.left()) / f32::from(bounds.size.width) - 0.5;
    let vertical = f32::from(point.y - bounds.top()) / f32::from(bounds.size.height) - 0.5;
    if horizontal.abs() > vertical.abs() {
        Some(if horizontal < 0. {
            Edge::Left
        } else {
            Edge::Right
        })
    } else {
        Some(if vertical < 0. {
            Edge::Top
        } else {
            Edge::Bottom
        })
    }
}

fn preview_bounds(mut bounds: Bounds<Pixels>, edge: Edge) -> Bounds<Pixels> {
    match edge {
        Edge::Left | Edge::Right => {
            bounds.size.width *= 0.5;
            if edge == Edge::Right {
                bounds.origin.x += bounds.size.width;
            }
        }
        Edge::Top | Edge::Bottom => {
            bounds.size.height *= 0.5;
            if edge == Edge::Bottom {
                bounds.origin.y += bounds.size.height;
            }
        }
    }
    bounds.inset(
        px(6.)
            .min(bounds.size.width * 0.25)
            .min(bounds.size.height * 0.25),
    )
}

#[cfg(test)]
fn leaf_drop_surface(
    tab_id: usize,
    foreground: Hsla,
    background: Hsla,
    armed: bool,
    commit: impl Fn(&TabDrag, Edge, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    leaf_drop_surface_with_pane(
        tab_id,
        foreground,
        background,
        armed,
        commit,
        |_, _, _, _| {},
    )
}

fn leaf_drop_surface_with_pane(
    tab_id: usize,
    foreground: Hsla,
    background: Hsla,
    armed: bool,
    tab_commit: impl Fn(&TabDrag, Edge, &mut Window, &mut App) + 'static,
    pane_commit: impl Fn(&PaneDrag, Edge, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    named_drop_surface(
        format!("split-drop-surface-{tab_id}"),
        format!("workspace-pane-drop-{tab_id}"),
        foreground,
        background,
        armed,
        tab_commit,
        pane_commit,
    )
}

fn named_drop_surface(
    id: String,
    selector: String,
    foreground: Hsla,
    background: Hsla,
    armed: bool,
    tab_commit: impl Fn(&TabDrag, Edge, &mut Window, &mut App) + 'static,
    pane_commit: impl Fn(&PaneDrag, Edge, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let measured = Rc::new(Cell::new(None::<Bounds<Pixels>>));
    let target = measured.clone();
    let pane_target = measured.clone();
    let mut surface = div().id(id).absolute().inset_0();
    if armed {
        surface = surface.debug_selector(move || selector).occlude();
    }
    surface
        .child(
            canvas(
                move |bounds, _, _| measured.set(Some(bounds)),
                move |bounds, (), window, _| {
                    if armed && let Some(edge) = edge_at(bounds, window.mouse_position()) {
                        let preview = preview_bounds(bounds, edge);
                        window.paint_quad(fill(preview, background));
                        window.paint_quad(outline(preview, foreground, Default::default()));
                    }
                },
            )
            .absolute()
            .inset_0()
            .size_full(),
        )
        .on_drop(move |drag: &TabDrag, window, cx| {
            if let Some(edge) = target
                .get()
                .and_then(|bounds| edge_at(bounds, window.mouse_position()))
            {
                tab_commit(drag, edge, window, cx);
            }
        })
        .on_drop(move |drag: &PaneDrag, window, cx| {
            if let Some(edge) = pane_target
                .get()
                .and_then(|bounds| edge_at(bounds, window.mouse_position()))
            {
                pane_commit(drag, edge, window, cx);
            }
        })
}

/// The look every pane of one window shares while a frame is drawn.
#[derive(Clone, Copy, Debug)]
struct PaneLook {
    /// The islands style floats the panes on the title bar's colour.
    islands: bool,
    /// The window shows tiled panes, each of which paints its own card.
    split: bool,
    /// The alpha of a pane's own background over the window blur.
    background_alpha: f32,
    /// Whether the panes sit over the system blur.
    window_blur: bool,
    /// Whether each view paints its own background at the saved opacity.
    window_blur_cells: bool,
    /// How much a pane without the keyboard fades toward the background.
    dim_percent: u8,
    /// The saved islands gap, which sizes split gaps and corner radii.
    island_gap: f32,
}

/// The details one split node and its leaves share, including the path the
/// sashes report their drags under.
struct PaneFrame {
    /// The split path of this node, outermost first.
    path: Vec<usize>,
    /// The tab that owns the keyboard.
    active: usize,
    /// The tab being dragged over the workspace, when there is one.
    source: Option<usize>,
    /// The pane being dragged over the workspace, when there is one.
    pane_source: Option<usize>,
    look: PaneLook,
}

impl Prototype {
    pub(in crate::app::window) fn workspace_panes(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if !cx.has_active_drag() {
            self.drag_layout.gesture.set(None);
            self.drag_layout.pane_gesture.set(None);
        }
        self.sync_pane_grip_state(cx);
        let active = self.tabs.active_id();
        let source = self.drag_layout.gesture.get().and_then(|(id, _)| {
            (cx.has_active_drag() && self.tabs.get(id).is_some()).then_some(id)
        });
        let pane_source = if cx.has_active_drag() && source.is_none() {
            self.drag_layout
                .pane_gesture
                .get()
                .filter(|id| self.tabs.get(*id).is_some())
        } else {
            None
        };
        let look = self.pane_look(cx);
        let holes =
            (look.islands && look.window_blur && look.split).then(island_cutout::new_island_holes);
        *self.drag_layout.island_holes.borrow_mut() = holes;
        let root = div().size_full().relative().flex().min_w_0().min_h_0();
        let frame = PaneFrame {
            path: Vec::new(),
            active,
            source,
            pane_source,
            look,
        };
        let Some(tree) = self.splits.root(active).cloned() else {
            return root.child(self.render_pane(active, &frame, window, cx));
        };
        if let Some(zoomed) = self.splits.zoomed(active) {
            return root.child(self.render_pane(zoomed, &frame, window, cx));
        }
        root.child(self.render_node(&tree, &frame, window, cx))
    }

    /// The look every pane of this window shares for the frame being drawn.
    fn pane_look(&self, cx: &App) -> PaneLook {
        let (window_blur, window_blur_cells, opacity_percent, dim_percent, island_gap) = {
            let config = self.factory.config.read(cx).config();
            (
                config.window_blur,
                config.window_blur_cells,
                config.window_opacity_percent,
                config.panes.dim_inactive_percent,
                config.ui_island_gap,
            )
        };
        PaneLook {
            islands: self.uses_islands(cx),
            split: self.is_split_workspace(),
            background_alpha: shell::content_alpha(window_blur, opacity_percent),
            window_blur,
            window_blur_cells,
            dim_percent,
            island_gap: f32::from(island_gap),
        }
    }

    fn render_node(
        &self,
        node: &PaneNode,
        frame: &PaneFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            PaneNode::Pane { tab_id } => tab_id.parse::<usize>().ok().map_or_else(
                || div().size_full().into_any_element(),
                |id| self.render_pane(id, frame, window, cx),
            ),
            PaneNode::Split {
                orientation,
                children,
                sizes,
            } => {
                let horizontal = *orientation == SplitOrientation::Horizontal;
                let count = children.len();
                let resolved = resolve_sizes(sizes, count);
                let minimum = PaneMinimum {
                    width: 220.,
                    height: 140.,
                };
                let gap = if frame.look.islands {
                    sash::island_sash_gap(frame.look.island_gap)
                } else {
                    sash::GAP
                };
                let minimums = children
                    .iter()
                    .map(|child| minimum_extent(child, *orientation, minimum, f64::from(gap)))
                    .collect();
                let sashes = sash::Sashes::new(
                    sash::SplitSpec {
                        tab: frame.active,
                        path: &frame.path,
                        orientation: *orientation,
                        sizes: &resolved,
                        minimums,
                        signature: get_pane_ids(node),
                        gap,
                    },
                    window,
                    cx,
                );
                let mut split = div().size_full().relative().flex().min_w_0().min_h_0();
                if !horizontal {
                    split = split.flex_col();
                }
                for (index, child) in children.iter().enumerate() {
                    let mut child_path = frame.path.clone();
                    child_path.push(index);
                    let child_frame = PaneFrame {
                        path: child_path,
                        active: frame.active,
                        source: frame.source,
                        pane_source: frame.pane_source,
                        look: frame.look,
                    };
                    let pane = self.render_node(child, &child_frame, window, cx);
                    split = split.child(
                        div()
                            .flex_basis(px(0.))
                            .flex_grow(resolved.get(index).copied().unwrap_or(0.) as f32)
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(pane),
                    );
                    if index + 1 < count {
                        split =
                            split.child(sashes.divider(index, self.ui.theme, frame.look.islands));
                    }
                }
                split.child(sashes.tracker()).into_any_element()
            }
        }
    }

    /// The inactive tile's dim veil and the focused tile's accent frame.
    ///
    /// Both are inert: neither occludes nor handles the mouse, so a click on a
    /// dimmed pane still focuses it. `Workspace.css` marks the pane with the
    /// keyboard with a thin accent frame, so it is found at a glance.
    fn pane_frame_overlays(&self, tab_id: usize, frame: &PaneFrame, window: &Window) -> Div {
        let mut overlays = div().absolute().inset_0();
        if frame.look.split && tab_id != frame.active && frame.look.dim_percent > 0 {
            let dim = f32::from(frame.look.dim_percent.min(60)) / 100.0;
            overlays = overlays.child(
                div()
                    .debug_selector(|| format!("workspace-pane-dim-{tab_id}"))
                    .absolute()
                    .inset_0()
                    .bg(hsla(self.ui.theme.colors.background, dim)),
            );
        }
        if frame.look.split && tab_id == frame.active {
            overlays = overlays.child(active_pane_frame(
                tab_id,
                frame.look,
                self.ui.theme.colors.primary,
                window.is_window_active(),
            ));
        }
        overlays
    }

    /// Gives a split tile its own card background and rounded corners.
    ///
    /// With the cell background switch on, the view inside paints its own
    /// background at the saved opacity, so the tile adds no second layer over
    /// the blur.
    fn split_pane_frame(
        &self,
        mut pane: Div,
        saved: &tterm_core::workspace::tab::Tab,
        look: PaneLook,
        cx: &App,
    ) -> Div {
        if !(look.split && (look.islands || look.window_blur)) {
            return pane;
        }
        if !(look.window_blur && look.window_blur_cells) {
            let palette = self.tab_palette(saved, cx);
            pane = pane.bg(terminal_background_hsla(
                palette.background,
                look.background_alpha,
            ));
        }
        if look.islands {
            pane = pane.rounded(px(shell::island_corner_radius(look.island_gap)));
        }
        pane
    }

    fn render_pane(
        &self,
        tab_id: usize,
        frame: &PaneFrame,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(tab) = self.tabs.get(tab_id) else {
            return div().size_full().into_any_element();
        };
        let source = frame.source;
        let pane_source = frame.pane_source;
        let owner = cx.entity_id();
        let workspace = cx.weak_entity();
        let armed = source.is_some_and(|source| self.splits.can_split(source, tab_id))
            || pane_source.is_some_and(|source| self.splits.can_split(source, tab_id));
        let show_grip = self.pane_grip_visible(tab_id, cx);
        let header = self.connection_header(tab_id, cx);
        let drawer_open = self.sftp_drawer_open_for(tab_id, cx);
        let restore = self
            .connection_header_restore(tab_id, cx)
            .filter(|_| !drawer_open);
        let mut surface = div()
            .debug_selector(|| format!("workspace-pane-surface-{tab_id}"))
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .children(tab.context_menu.clone())
            .children(
                tab.search_bar
                    .as_ref()
                    .filter(|search| search.read(cx).is_open())
                    .cloned(),
            )
            .children(restore)
            .children(self.local_shell_failed_bar(tab_id, cx))
            .children(self.local_shell_exited_bar(tab_id, cx))
            .children(self.reconnect_hint_bar(tab_id, cx))
            .children(self.password_feedback_overlay(tab_id, cx))
            .children(self.saved_password_prompt_bar(tab_id, cx));
        // A visual bell paints a brief veil over the pane it rang in, below
        // the drawer and the drop surface so neither is tinted.
        if let Some(binding) = &tab.binding
            && self
                .notifications
                .bell_flash_active(binding.tab_id(), notifications::now_ms())
        {
            surface = surface.child(notifications::bell_flash_overlay(tab_id, self.ui.theme));
        }
        // Over the window blur the terminal pixels under the drawer are masked
        // out, so the drawer's translucency shows the system glass instead of
        // text through it. The terminal keeps its layout bounds, so its PTY
        // size never changes.
        let clip_slot = (drawer_open && frame.look.window_blur).then(sftp_clip::new_top_edge_slot);
        // An open drawer covers all but the strip of terminal above it, so the
        // strip is its own target: a click there closes the drawer and gives
        // the keyboard back to the terminal behind it.
        if drawer_open && let Some(drawer) = self.ui.sftp_drawer.clone() {
            surface = surface
                .child(self.sftp_peek_backdrop(tab_id, cx))
                .child(self.sftp_drawer_overlay(drawer, clip_slot.clone(), cx));
        }
        surface = surface.children(self.jump_route_popover_overlay(tab_id, cx));
        // The terminal keeps the whole stage, while the strip and the overlays
        // float above it.
        let stage = pane_stage(tab.view.clone(), header, surface, show_grip, clip_slot);
        let grip = show_grip.then(|| self.pane_grip_overlay(tab_id, cx));
        let mut pane = div()
            .debug_selector(|| format!("workspace-pane-{tab_id}"))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden();
        pane = self.split_pane_frame(pane, &tab.saved, frame.look, cx);
        pane = pane
            .children(tab.serial_bar.clone())
            .children(self.broadcast_source_controls(tab_id, cx))
            // The stage wrapper starts below the serial bar and broadcast
            // controls so the grip and veils sit over the stage, not them.
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(stage)
                    // The monitor bar and its panel sit under the pane's terminal,
                    // drawn before the dim veil and the drop surface like the
                    // WebView's.
                    .children(tab.server_monitor.clone())
                    // The veils belong to the pane's frame rather than its
                    // content, and stay below the drop surface so a drag
                    // preview is never dimmed.
                    .child(self.pane_frame_overlays(tab_id, frame, window))
                    .children(grip),
            );
        let pane_owner = owner;
        let pane_workspace = workspace.clone();
        let mut pane = pane.capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
            if this.tabs.active_id() != tab_id {
                if this
                    .tabs
                    .active()
                    .search_bar
                    .as_ref()
                    .is_some_and(|bar| bar.read(cx).owns_pointer())
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                this.focus_pane(tab_id, window, cx);
            }
        }));
        let primary = self.ui.theme.colors.primary;
        // The surface must already be in the rendered hit-test tree when the
        // release arrives, because macOS can deliver it before the frame that
        // sees the active drag.
        pane = pane.child(leaf_drop_surface_with_pane(
            tab_id,
            hsla(primary, 0.9),
            hsla(primary, 0.18),
            armed,
            move |drag, edge, window, cx| {
                if drag.owner != owner {
                    return;
                }
                let _ = workspace.update(cx, |this, cx| {
                    let source = this.drag_layout.gesture.get().map(|(id, _)| id);
                    if source == Some(drag.id) {
                        this.split_tab(drag.id, tab_id, edge, window, cx);
                    }
                });
            },
            move |drag, edge, window, cx| {
                if drag.owner != pane_owner || drag.id == tab_id {
                    return;
                }
                let _ = pane_workspace.update(cx, |this, cx| {
                    this.drag_layout.pane_gesture.set(None);
                    if this.splits.can_split(drag.id, tab_id) {
                        this.split_tab(drag.id, tab_id, edge, window, cx);
                    }
                    cx.notify();
                });
            },
        ));
        let holes = self.drag_layout.island_holes.borrow().clone();
        if let Some(holes) = holes
            && frame.look.islands
            && frame.look.window_blur
            && frame.look.split
        {
            island_cutout::record_island_hole(pane, holes).into_any_element()
        } else {
            pane.into_any_element()
        }
    }
}

/// The strip and the pane's overlays, stacked over a full-height terminal.
///
/// The terminal keeps the stage's whole height, so it paints one continuous
/// background and its scrollbar runs to the pane's top edge. The strip and the
/// surface sit above it in a transparent column: the column holds no hitbox,
/// and the strip leaves the scrollbar's gutter uncovered, so a click in that
/// gutter reaches the terminal underneath.
fn pane_stage(
    view: impl IntoElement,
    header: Option<Stateful<Div>>,
    surface: Div,
    grip_band: bool,
    clip_slot: Option<sftp_clip::TopEdgeSlot>,
) -> Div {
    let view = match clip_slot {
        Some(slot) => sftp_clip::clip_below_edge(view, slot).into_any_element(),
        None => view.into_any_element(),
    };
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(div().absolute().inset_0().size_full().child(view))
        .child(
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .min_w_0()
                .min_h_0()
                .children(grip_band.then(|| div().flex_none().h(px(grip::GRIP_BAND_HEIGHT))))
                .children(header)
                .child(surface),
        )
}

/// The thin accent frame marking the pane with the keyboard, faint while
/// another app is in front so the user still sees where typing will go.
fn active_pane_frame(tab_id: usize, look: PaneLook, primary: Hsl, window_active: bool) -> Div {
    let alpha = if window_active { 0.75 } else { 0.35 };
    let marker = div()
        .debug_selector(|| format!("workspace-pane-frame-{tab_id}"))
        .absolute()
        .inset_0()
        .border(px(1.0))
        .border_color(hsla(primary, alpha));
    if look.islands {
        // `islands.css` gives the frame the corners of the card it marks.
        marker.rounded(px(shell::island_corner_radius(look.island_gap)))
    } else {
        marker
    }
}

fn resolve_sizes(sizes: &[f64], count: usize) -> Vec<f64> {
    if count == 0 {
        return Vec::new();
    }
    let fallback = 1. / count as f64;
    let mut resolved = (0..count)
        .map(|index| {
            sizes
                .get(index)
                .copied()
                .filter(|size| size.is_finite() && *size > 0.)
                .unwrap_or(fallback)
        })
        .collect::<Vec<_>>();
    let total: f64 = resolved.iter().sum();
    if !total.is_finite() || total <= 0. {
        resolved.fill(fallback);
    }
    resolved
}

#[cfg(test)]
mod dim_tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Entity, TestAppContext, VisualTestContext};
    use tterm_core::config::AppConfig;
    use tterm_core::config::panes::PaneConfig;

    use super::super::super::Prototype;
    use super::super::split_session_tests::make_workspace_with;
    use super::super::split_state::Edge;
    use crate::app::command::CommandSpec;
    use crate::app::runtime::{GpuiRuntime, test_runtime};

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
                dim_inactive_percent: dim_percent,
                ..PaneConfig::default()
            },
            ..AppConfig::default()
        };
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
        let selector: &'static str =
            Box::leak(format!("workspace-pane-dim-{tab_id}").into_boxed_str());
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
}
