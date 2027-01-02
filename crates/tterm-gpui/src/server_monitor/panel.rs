//! The expandable server monitor panel, drawn above the status bar.
//!
//! It shows seven tabs of figures the bar has no room for, a drag handle that
//! resizes it and the same translated labels the WebView panel uses. The
//! panel only exists while a supported sample is ready, so every body works
//! on a borrowed snapshot without checking for one.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, DispatchPhase, Div, FontWeight, KeyDownEvent,
    MouseButton, MouseMoveEvent, MouseUpEvent, Role, canvas, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::monitor::compute::format_bytes;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{CHEVRON_DOWN, MAXIMIZE_2, MINIMIZE_2, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::tabs::{self, TriggerState};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::ServerMonitorView;
use crate::app_window::chrome::shell;

/// The height a panel opens at.
pub const DEFAULT_PANEL_HEIGHT: f32 = 228.0;
/// The shortest the panel may be dragged.
pub const MIN_PANEL_HEIGHT: f32 = 160.0;
/// The tallest the panel may be dragged.
pub const MAX_PANEL_HEIGHT: f32 = 420.0;
/// The panel's debug selector.
pub const PANEL_ID: &str = "server-monitor-panel";
/// The header that holds the tab list and the collapse button.
pub const PANEL_HEADER_ID: &str = "server-monitor-panel-header";
/// The scrolling body below the header.
pub const PANEL_BODY_ID: &str = "server-monitor-panel-body";
/// The top drag-resize handle.
pub const PANEL_RESIZE_ID: &str = "server-monitor-panel-resize";
/// The header's collapse button.
pub const PANEL_COLLAPSE_ID: &str = "server-monitor-panel-collapse";
/// The overview tab's body.
pub const PANEL_OVERVIEW_ID: &str = "server-monitor-panel-overview";
/// The CPU tab's body.
pub const PANEL_CPU_ID: &str = "server-monitor-panel-cpu";
/// The memory tab's body.
pub const PANEL_MEMORY_ID: &str = "server-monitor-panel-memory";
/// The network tab's body.
pub const PANEL_NETWORK_ID: &str = "server-monitor-panel-network";
/// The disk tab's body.
pub const PANEL_DISK_ID: &str = "server-monitor-panel-disk";
/// The disk tab's scrolling list.
pub const PANEL_DISK_LIST_ID: &str = "server-monitor-disk-list";
/// The empty-state text a body shows instead of a chart or list.
pub const PANEL_EMPTY_ID: &str = "server-monitor-panel-empty";

/// One of the detail panel's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MonitorTab {
    /// The six headline figures.
    #[default]
    Overview,
    /// Processor use over time.
    Cpu,
    /// Memory and swap.
    Memory,
    /// Throughput and counters.
    Network,
    /// Every filesystem.
    Disk,
    /// Ranked processes on Linux.
    Processes,
    /// Server history retained locally across sessions.
    Archive,
}

impl MonitorTab {
    /// Every tab, in header order.
    pub const ALL: [MonitorTab; 7] = [
        MonitorTab::Overview,
        MonitorTab::Cpu,
        MonitorTab::Memory,
        MonitorTab::Network,
        MonitorTab::Disk,
        MonitorTab::Processes,
        MonitorTab::Archive,
    ];

    /// The catalogue key the tab's label uses.
    pub fn label_key(self) -> TranslationKey {
        match self {
            MonitorTab::Archive => keys::server_monitor::ARCHIVE,
            MonitorTab::Overview => keys::server_monitor::TAB_OVERVIEW,
            MonitorTab::Cpu => keys::server_monitor::TAB_CPU,
            MonitorTab::Memory => keys::server_monitor::TAB_MEMORY,
            MonitorTab::Network => keys::server_monitor::TAB_NETWORK,
            MonitorTab::Processes => keys::server_monitor::PROCESSES,
            MonitorTab::Disk => keys::server_monitor::TAB_DISK,
        }
    }

    /// The tab's debug selector.
    pub fn debug_id(self) -> &'static str {
        match self {
            MonitorTab::Archive => "server-monitor-tab-history",
            MonitorTab::Overview => "server-monitor-tab-overview",
            MonitorTab::Cpu => "server-monitor-tab-cpu",
            MonitorTab::Memory => "server-monitor-tab-memory",
            MonitorTab::Network => "server-monitor-tab-network",
            MonitorTab::Processes => "server-monitor-tab-processes",
            MonitorTab::Disk => "server-monitor-tab-disk",
        }
    }
}

/// The detail panel above the bar.
mod controls;
mod cpu;
mod disk;
mod listeners;
mod memory;
mod network;
mod overview;
mod processes;
pub(super) mod trend;

pub struct ServerMonitorPanel<'a> {
    /// The tab whose newest sample the panel shows.
    pub(super) view: &'a ServerMonitorView,
}

impl ServerMonitorPanel<'_> {
    /// Renders the panel, clamped to the height its drag handle allows.
    pub fn render(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let view = self.view;
        let colors = view.theme.colors;
        let height = view.panel_height.clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT);
        div()
            .id(PANEL_ID)
            .debug_selector(|| PANEL_ID.to_string())
            .relative()
            .flex_none()
            .flex()
            .flex_col()
            .when(!view.maximized, |panel| {
                panel
                    .h(px(height))
                    .min_h(px(MIN_PANEL_HEIGHT))
                    .max_h(px(MAX_PANEL_HEIGHT))
            })
            .when(view.maximized, |panel| panel.flex_1().min_h_0())
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .when(!view.window_blur || view.window_blur_cells, |panel| {
                panel.bg(hsla(
                    colors.background,
                    shell::content_alpha(view.window_blur, view.window_opacity_percent),
                ))
            })
            .text_color(hsla(colors.foreground, 1.0))
            .overflow_hidden()
            .child(self.header(cx))
            .child(self.body(cx))
            .when(!view.maximized, |panel| {
                panel
                    .child(self.resize_handle(cx))
                    .child(self.resize_tracker(cx))
            })
            .into_any_element()
    }

    /// Whether the active snapshot came from a Linux host.
    fn is_linux(&self) -> bool {
        self.view
            .state
            .snapshot
            .as_ref()
            .is_some_and(|s| s.kernel.as_deref().is_some_and(|k| k.starts_with("Linux")))
    }

    /// The tab list and the collapse button.
    fn header(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let geometry = tabs::style(true);
        let linux = self.is_linux();
        let mut row = div().flex().items_center();
        for tab in MonitorTab::ALL {
            if tab == MonitorTab::Processes && !linux {
                continue;
            }
            let active = self.view.active_tab == tab;
            let label = self.view.text(cx, tab.label_key());
            let owner = cx.weak_entity();
            let trigger = tabs::trigger(
                tab.debug_id(),
                label,
                TriggerState {
                    active,
                    ..TriggerState::default()
                },
                theme,
                move |_, _, app| {
                    let _ = owner.update(app, |view, cx| view.set_active_tab(tab, cx));
                },
            )
            .geometry(geometry);
            row = row.child(
                div()
                    .flex_none()
                    .debug_selector(move || tab.debug_id().to_string())
                    .child(trigger),
            );
        }
        let list = tabs::list(theme, geometry, row);
        div()
            .id(PANEL_HEADER_ID)
            .debug_selector(|| PANEL_HEADER_ID.to_string())
            .flex_none()
            .h(px(38.0))
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.0))
            .pt(px(5.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.72))
            .bg(hsla(
                colors.titlebar,
                if self.view.window_blur { 0.45 } else { 1.0 },
            ))
            .child(
                div()
                    .flex_1()
                    .id("monitor-tabs-scroll")
                    .min_w_0()
                    .overflow_x_scroll()
                    .child(list),
            )
            .child(self.controls(cx))
            .child(self.maximize_button(cx))
            .child(self.collapse_button(cx))
            .into_any_element()
    }

    fn maximize_button(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let colors = self.view.theme.colors;
        let (key, glyph) = if self.view.maximized {
            (keys::server_monitor::RESTORE, MINIMIZE_2)
        } else {
            (keys::server_monitor::MAXIMIZE, MAXIMIZE_2)
        };
        div()
            .id("monitor-maximize")
            .debug_selector(|| "monitor-maximize".to_owned())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(4.))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(self.view.text(cx, key))
            .hover(move |s| s.bg(hsla(colors.muted, 1.)))
            .on_click(cx.listener(|view, _, window, cx| {
                if view.maximized {
                    view.restore_panel(window, cx);
                } else {
                    view.previous_focus = window.focused(cx).map(|h| h.downgrade());
                    view.maximized = true;
                    window.focus(&view.panel_focus, cx);
                    cx.notify();
                }
            }))
            .action_icon(glyph, hsla(colors.muted_foreground, 1.), 15.)
            .into_any_element()
    }

    /// The small button that closes the panel.
    fn collapse_button(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let colors = self.view.theme.colors;
        let label = self.view.text(cx, keys::server_monitor::COLLAPSE);
        div()
            .id(PANEL_COLLAPSE_ID)
            .debug_selector(|| PANEL_COLLAPSE_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.restore_panel(window, cx);
                this.set_panel_expanded(false, cx);
            }))
            .action_icon(CHEVRON_DOWN, hsla(colors.muted_foreground, 1.0), 15.0)
            .into_any_element()
    }

    /// The selected tab's body, which scrolls rather than clipping when the
    /// panel is dragged down to its shortest height.
    fn body(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let Some(snapshot) = self.view.state.snapshot.as_ref() else {
            return div().into_any_element();
        };
        let mut section = div()
            .id(PANEL_BODY_ID)
            .debug_selector(|| PANEL_BODY_ID.to_string())
            .flex_1()
            .min_h(px(0.0))
            .px(px(16.0))
            .py(px(14.0));
        section = match self.view.active_tab {
            MonitorTab::Archive => section.child(self.view.archive_page(cx)),
            MonitorTab::Overview => section.child(self.overview(snapshot, cx)),
            MonitorTab::Cpu => section.child(self.cpu_body(snapshot, cx)),
            MonitorTab::Memory => section.child(self.memory_body(snapshot, cx)),
            MonitorTab::Network => section.child(self.network_body(snapshot, cx)),
            MonitorTab::Disk => section.child(self.disk_page(snapshot, cx)),
            MonitorTab::Processes if self.is_linux() => {
                section.child(self.processes(snapshot, false, cx))
            }
            MonitorTab::Processes => section.child(self.overview(snapshot, cx)),
        };
        ScrollContainer::with_vertical_scrollbar("server-monitor-panel-body-scroll", section)
            .into_any_element()
    }

    /// One `Label: value` pair, with the value in the foreground colour.
    fn value_label(&self, cx: &App, key: TranslationKey, value: String) -> Div {
        let colors = self.view.theme.colors;
        div()
            .flex()
            .gap(px(4.0))
            .child(format!("{}:", self.view.text(cx, key)))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(value),
            )
    }

    /// A translated empty-state line.
    fn empty_label(&self, cx: &App, key: TranslationKey) -> AnyElement {
        let colors = self.view.theme.colors;
        div()
            .id(PANEL_EMPTY_ID)
            .debug_selector(|| PANEL_EMPTY_ID.to_string())
            .flex()
            .h(px(94.0))
            .items_center()
            .justify_center()
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(self.view.text(cx, key))
            .into_any_element()
    }

    /// The handle along the panel's top edge, which drags it or takes arrow
    /// keys.
    fn resize_handle(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let colors = self.view.theme.colors;
        let label = self.view.text(cx, keys::server_monitor::RESIZE);
        div()
            .id(PANEL_RESIZE_ID)
            .debug_selector(|| PANEL_RESIZE_ID.to_string())
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(6.0))
            .flex()
            .justify_center()
            .cursor(CursorStyle::ResizeUpDown)
            .track_focus(&self.view.resize_focus)
            .role(Role::Button)
            .aria_label(label)
            .hover(move |style| style.bg(hsla(colors.muted, 0.8)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &gpui_kit::MouseDownEvent, window, cx| {
                    this.begin_panel_resize(f32::from(event.position.y));
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "up" => 20.0,
                    "down" => -20.0,
                    _ => return,
                };
                window.prevent_default();
                cx.stop_propagation();
                this.nudge_panel_height(delta, cx);
            }))
            .child(
                div()
                    .mt(px(1.0))
                    .w(px(36.0))
                    .h(px(2.0))
                    .rounded(px(2.0))
                    .bg(hsla(colors.border, 1.0)),
            )
            .into_any_element()
    }

    /// Tracks a drag outside the six-pixel handle and ends it on release.
    fn resize_tracker(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moving = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let y = f32::from(event.position.y);
                    let pressed = event.pressed_button == Some(MouseButton::Left);
                    let _ = moving.update(cx, |view, cx| {
                        view.drag_panel_resize(y, pressed, cx);
                    });
                });
                let releasing = owner.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = releasing.update(cx, |view, cx| {
                            view.end_panel_resize(cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }
}

impl ServerMonitorView {
    /// Records where the panel's drag started.
    pub(super) fn begin_panel_resize(&mut self, pointer_y: f32) {
        self.resize_origin = Some((pointer_y, self.panel_height));
    }

    /// Grows or shrinks the panel by how far the pointer moved since the
    /// drag started, and clears the drag once the button is released.
    pub(super) fn drag_panel_resize(
        &mut self,
        pointer_y: f32,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            self.resize_origin = None;
            return;
        }
        let Some((start_y, start_height)) = self.resize_origin else {
            return;
        };
        let height = (start_height + start_y - pointer_y).clamp(MIN_PANEL_HEIGHT, MAX_PANEL_HEIGHT);
        self.set_panel_height(height, cx);
    }

    /// Finishes a drag, repainting the handle when one was in progress.
    pub(super) fn end_panel_resize(&mut self, cx: &mut Context<Self>) {
        if self.resize_origin.take().is_some() {
            cx.notify();
        }
    }
}

/// One overview or network statistic.
///
/// `divider` draws the vertical rule the stylesheet puts between the cells of
/// a row; the last cell of each row leaves it off.
pub(super) fn stat_card(
    theme: Theme,
    debug_id: &'static str,
    icon_data: &'static [u8],
    label: String,
    value: String,
    divider: bool,
) -> Div {
    let colors = theme.colors;
    div()
        .debug_selector(move || debug_id.to_string())
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(10.0))
        .when(divider, |card| {
            card.border_r(px(1.0))
                .border_color(hsla(colors.border, 0.5))
        })
        .child(icon(icon_data, hsla(colors.muted_foreground, 1.0), 15.0))
        .child(
            div()
                .flex()
                .min_w(px(0.0))
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .truncate()
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight(600.0))
                        .truncate()
                        .child(value),
                ),
        )
}

/// A rate in the panel's `2.00 MB/s` style, or a dash.
pub(super) fn format_rate(rate: Option<f64>) -> String {
    rate.map_or_else(|| "--".to_owned(), |rate| format_bytes(rate, true))
}

/// A counter total in the panel's byte style, or a dash when the host did not
/// report the interface at all.
pub(super) fn format_total(bytes: Option<u64>) -> String {
    bytes.map_or_else(
        || "--".to_owned(),
        |bytes| format_bytes(bytes as f64, false),
    )
}

/// KiB as bytes, which the shared formatter prints.
pub(super) fn kib_bytes(kib: u64) -> f64 {
    kib as f64 * 1024.0
}

impl ServerMonitorView {
    /// Return focus to the originating pane unless another control already took it.
    pub(super) fn restore_panel(&mut self, window: &mut gpui_kit::Window, cx: &mut Context<Self>) {
        if !self.maximized {
            return;
        }
        self.maximized = false;
        let previous = self.previous_focus.take().and_then(|f| f.upgrade());
        if (self.panel_focus.is_focused(window) || self.panel_focus.contains_focused(window, cx))
            && let Some(focus) = previous
        {
            window.focus(&focus, cx);
        }
        cx.notify();
    }
}
