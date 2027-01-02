//! The panel's filesystem cards.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, Hsla, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::{format_bytes, select_most_used_disk, usage_bar_severity};
use tterm_core::monitor::types::{DiskMetrics, ServerMetricsSnapshot};
use tterm_ui::components::icons::{HARD_DRIVE, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, rounded_percent};
use super::controls;
use super::{PANEL_DISK_ID, PANEL_DISK_LIST_ID, ServerMonitorPanel, kib_bytes};

/// Prefer this width while still allowing one card to fit a narrow pane.
const DISK_CARD_MIN_WIDTH: f32 = 260.0;
/// The widest a filesystem card may be.
const DISK_CARD_MAX_WIDTH: f32 = 360.0;

impl ServerMonitorPanel<'_> {
    pub(super) fn io_summary(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let rate = self.view.state.io;
        let theme = self.view.theme;
        let colors = theme.colors;
        let muted = hsla(colors.muted_foreground, 1.0);
        let foreground = hsla(colors.foreground, 1.0);
        let item = |label: String, value: String, dot: Option<Hsla>| {
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .when_some(dot, |d, color| d.child(controls::color_dot(color)))
                .child(div().text_color(muted).child(label))
                .child(
                    div()
                        .font_weight(FontWeight(600.0))
                        .text_color(foreground)
                        .child(value),
                )
        };
        div()
            .id("monitor-io")
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(14.0))
            .text_size(px(12.0))
            .child(item(
                self.view.text(cx, keys::server_monitor::READ),
                super::format_rate(rate.map(|r| r.read)),
                Some(hsla(colors.primary, 1.0)),
            ))
            .child(item(
                self.view.text(cx, keys::server_monitor::WRITE),
                super::format_rate(rate.map(|r| r.write)),
                Some(hsla(colors.warning, 1.0)),
            ))
            .child(item(
                "IOPS".to_owned(),
                rate.map_or_else(|| "--".to_owned(), |r| format!("{:.1}", r.iops)),
                None,
            ))
            .child(item(
                "Await".to_owned(),
                rate.and_then(|r| r.await_ms)
                    .map_or_else(|| "—".to_owned(), |v| format!("{v:.1} ms")),
                None,
            ))
            .child(item(
                self.view.text(cx, keys::server_monitor::BUSY),
                rounded_percent(rate.and_then(|r| r.peak_util)),
                None,
            ))
            .into_any_element()
    }

    pub(super) fn disk_page(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .when(
                snapshot
                    .kernel
                    .as_deref()
                    .is_some_and(|k| k.starts_with("Linux")),
                |page| {
                    page.child(
                        controls::panel_card(theme)
                            .flex()
                            .flex_col()
                            .gap(px(10.0))
                            .child(self.io_summary(cx))
                            .child(self.trend(cx)),
                    )
                },
            )
            .child(self.disk_body(snapshot, cx))
            .into_any_element()
    }

    /// Every filesystem the host reported.
    pub(super) fn disk_body(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let primary = select_most_used_disk(snapshot);
        let disks: Vec<&DiskMetrics> = if snapshot.disks.is_empty() {
            snapshot.disk.iter().collect()
        } else {
            snapshot.disks.iter().collect()
        };
        if disks.is_empty() {
            return div()
                .id(PANEL_DISK_ID)
                .debug_selector(|| PANEL_DISK_ID.to_string())
                .child(self.empty_label(cx, keys::server_monitor::NO_DISKS))
                .into_any_element();
        }
        let mut list = div()
            .id(PANEL_DISK_LIST_ID)
            .debug_selector(|| PANEL_DISK_LIST_ID.to_string())
            .flex()
            .flex_wrap()
            .items_stretch()
            .gap(px(10.0))
            .w_full();
        for disk in disks {
            let is_primary = primary.is_some_and(|primary| primary.mount == disk.mount);
            list = list.child(self.disk_card(theme, disk, is_primary, cx));
        }
        div()
            .id(PANEL_DISK_ID)
            .debug_selector(|| PANEL_DISK_ID.to_string())
            .flex()
            .flex_col()
            .w_full()
            .child(list)
            .into_any_element()
    }

    /// One filesystem's card.
    fn disk_card(
        &self,
        theme: Theme,
        disk: &DiskMetrics,
        is_primary: bool,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = theme.colors;
        let severity = usage_bar_severity(Some(disk.used_percent));
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(7.0))
                    .child(icon(HARD_DRIVE, hsla(colors.muted_foreground, 1.0), 16.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(FontWeight(600.0))
                            .child(disk.mount.clone()),
                    )
                    .children(is_primary.then(|| self.primary_badge(cx))),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.0))
                    .font_weight(FontWeight(700.0))
                    // Only the usage bar carries the severity's shade; the
                    // figure stays in the foreground colour.
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(rounded_percent(Some(disk.used_percent))),
            );
        let values = [
            (
                keys::server_monitor::USED,
                format_bytes(kib_bytes(disk.used_kib), false),
            ),
            (
                keys::server_monitor::AVAILABLE,
                format_bytes(kib_bytes(disk.available_kib), false),
            ),
            (
                keys::server_monitor::TOTAL,
                format_bytes(kib_bytes(disk.total_kib), false),
            ),
            (keys::server_monitor::FILESYSTEM, filesystem_text(disk)),
        ];
        let mut value_row = div()
            .grid()
            .grid_cols(2)
            .gap(px(4.0))
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0));
        for (index, (key, value)) in values.into_iter().enumerate() {
            let mut item = self.value_label(cx, key, value);
            if index == 3 {
                item = item.col_span(2);
            }
            value_row = value_row.child(item);
        }
        controls::panel_card(theme)
            .flex()
            .flex_col()
            .gap(px(9.0))
            .flex_grow(1.0)
            .flex_basis(px(DISK_CARD_MIN_WIDTH))
            .min_w_0()
            .max_w(px(DISK_CARD_MAX_WIDTH))
            .child(head)
            .child(super::super::charts::usage_bar(
                Some(disk.used_percent),
                severity,
                theme,
            ))
            .child(value_row)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(11.))
                    .children(
                        self.view
                            .state
                            .snapshot
                            .as_ref()
                            .and_then(|s| s.diagnostics.inodes.get(&disk.mount))
                            .map(|v| format!("Inode  {v}%")),
                    )
                    .when_some(
                        self.view
                            .open_mount
                            .clone()
                            .filter(|_| disk.mount.starts_with('/')),
                        |row, open| {
                            let mount = disk.mount.clone();
                            let selector = format!("mount-{mount}");
                            row.child(
                                controls::action_chip(
                                    gpui_kit::SharedString::from(selector.clone()),
                                    selector,
                                    self.view.text(cx, keys::server_monitor::SFTP_OPEN),
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(
                                    move |view, _, window, cx| {
                                        let open = open.clone();
                                        let path = mount.clone();
                                        view.restore_panel(window, cx);
                                        view.set_panel_expanded(false, cx);
                                        window.defer(cx, move |window, cx| open(path, window, cx));
                                    },
                                )),
                            )
                        },
                    ),
            )
            .into_any_element()
    }

    /// The small badge marking the filesystem the bar reports.
    fn primary_badge(&self, cx: &App) -> AnyElement {
        let colors = self.view.theme.colors;
        div()
            .flex_none()
            .px(px(5.0))
            .flex()
            .items_center()
            .justify_center()
            .h(px(20.0))
            .text_size(px(11.0))
            .line_height(px(14.0))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.primary, 0.32))
            .text_color(hsla(colors.primary, 1.0))
            .bg(hsla(colors.primary, 0.08))
            .child(self.view.text(cx, keys::server_monitor::PRIMARY_DISK))
            .into_any_element()
    }
}

/// A disk's `filesystem (type)` line.
fn filesystem_text(disk: &DiskMetrics) -> String {
    if disk.filesystem.is_empty() {
        return "--".to_owned();
    }
    if disk.filesystem_type.is_empty() {
        return disk.filesystem.clone();
    }
    format!("{} ({})", disk.filesystem, disk.filesystem_type)
}
