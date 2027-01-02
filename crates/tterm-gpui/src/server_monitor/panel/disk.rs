//! The panel's filesystem cards.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::monitor::compute::{format_bytes, select_most_used_disk, usage_bar_severity};
use tterm_core::monitor::types::{DiskMetrics, ServerMetricsSnapshot};
use tterm_ui::components::icons::{HARD_DRIVE, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, rounded_percent};
use super::{PANEL_DISK_ID, PANEL_DISK_LIST_ID, ServerMonitorPanel, kib_bytes};

/// The widest the centred card grid may grow before the cards stop filling it.
const DISK_LIST_MAX_WIDTH: f32 = 920.0;
/// The narrowest a filesystem card may be.
const DISK_CARD_MIN_WIDTH: f32 = 280.0;
/// The widest a filesystem card may be.
const DISK_CARD_MAX_WIDTH: f32 = 300.0;

impl ServerMonitorPanel<'_> {
    pub(super) fn io_summary(&self, cx: &mut Context<ServerMonitorView>) -> AnyElement {
        let rate = self.view.state.io;
        let colors = self.view.theme.colors;
        div()
            .id("monitor-io")
            .flex()
            .flex_wrap()
            .gap(px(18.))
            .text_size(px(12.))
            .cursor_pointer()
            .on_click(
                cx.listener(|view, _, _, cx| view.set_active_tab(super::MonitorTab::Disk, cx)),
            )
            .child(div().text_color(hsla(colors.primary, 1.)).child(format!(
                "{}  {}",
                self.view.text(cx, keys::server_monitor::READ),
                super::format_rate(rate.map(|r| r.read))
            )))
            .child(div().text_color(hsla(colors.warning, 1.)).child(format!(
                "{}  {}",
                self.view.text(cx, keys::server_monitor::WRITE),
                super::format_rate(rate.map(|r| r.write))
            )))
            .child(format!(
                "IOPS  {}",
                rate.map_or_else(|| "--".to_owned(), |r| format!("{:.1}", r.iops))
            ))
            .child(format!(
                "Await  {}",
                rate.and_then(|r| r.await_ms)
                    .map_or_else(|| "—".to_owned(), |v| format!("{v:.1} ms"))
            ))
            .child(format!(
                "{}  {}",
                self.view.text(cx, keys::server_monitor::BUSY),
                rounded_percent(rate.and_then(|r| r.peak_util))
            ))
            .into_any_element()
    }

    pub(super) fn disk_page(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .when(
                snapshot
                    .kernel
                    .as_deref()
                    .is_some_and(|k| k.starts_with("Linux")),
                |page| page.child(self.io_summary(cx)).child(self.trend(cx)),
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
            .justify_center()
            .gap(px(10.0))
            .w_full()
            .max_w(px(DISK_LIST_MAX_WIDTH));
        for disk in disks {
            let is_primary = primary.is_some_and(|primary| primary.mount == disk.mount);
            list = list.child(self.disk_card(theme, disk, is_primary, cx));
        }
        div()
            .id(PANEL_DISK_ID)
            .debug_selector(|| PANEL_DISK_ID.to_string())
            .flex()
            .justify_center()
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
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .w(px(DISK_CARD_MIN_WIDTH))
            .min_w(px(DISK_CARD_MIN_WIDTH))
            .max_w(px(DISK_CARD_MAX_WIDTH))
            .p(px(12.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 0.68))
            .bg(hsla(colors.background, 0.48))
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
                                div()
                                    .debug_selector(move || selector.clone())
                                    .id(gpui_kit::SharedString::from(format!("mount-{mount}")))
                                    .cursor_pointer()
                                    .text_color(hsla(colors.primary, 1.))
                                    .child(self.view.text(cx, keys::server_monitor::SFTP_OPEN))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        let open = open.clone();
                                        let path = mount.clone();
                                        view.restore_panel(window, cx);
                                        view.set_panel_expanded(false, cx);
                                        window.defer(cx, move |window, cx| open(path, window, cx));
                                    })),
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
            .py(px(2.0))
            .text_size(px(9.0))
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
