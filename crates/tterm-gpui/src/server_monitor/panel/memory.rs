//! The panel's physical memory and swap cards.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::monitor::compute::{format_bytes, usage_bar_severity};
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::components::icons::{DATABASE, MEMORY_STICK, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::{ServerMonitorView, rounded_percent};
use super::{PANEL_MEMORY_ID, ServerMonitorPanel, kib_bytes};

/// One memory or swap card's figures.
struct MemorySection {
    debug_id: &'static str,
    title_key: TranslationKey,
    icon_data: &'static [u8],
    used_kib: u64,
    available_kib: u64,
    total_kib: u64,
    percent: Option<f64>,
    configured: bool,
    leading_separator: bool,
}

impl ServerMonitorPanel<'_> {
    /// Physical memory and swap.
    pub(super) fn memory_body(
        &self,
        snapshot: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let memory = snapshot.memory.as_ref();
        let physical = MemorySection {
            debug_id: "server-monitor-memory-physical",
            title_key: keys::server_monitor::PHYSICAL_MEMORY,
            icon_data: MEMORY_STICK,
            used_kib: memory.map_or(0, |memory| memory.used_kib),
            available_kib: memory.map_or(0, |memory| memory.available_kib),
            total_kib: memory.map_or(0, |memory| memory.total_kib),
            percent: memory.map(|memory| memory.used_percent),
            configured: memory.is_some(),
            leading_separator: false,
        };
        let swap_configured = memory.is_some_and(|memory| memory.swap_total_kib > 0);
        let swap = MemorySection {
            debug_id: "server-monitor-memory-swap",
            title_key: keys::server_monitor::SWAP,
            icon_data: DATABASE,
            used_kib: memory.map_or(0, |memory| memory.swap_used_kib),
            available_kib: memory.map_or(0, |memory| memory.swap_free_kib),
            total_kib: memory.map_or(0, |memory| memory.swap_total_kib),
            percent: swap_configured.then(|| memory.map_or(0.0, |memory| memory.swap_used_percent)),
            configured: swap_configured,
            leading_separator: true,
        };
        div()
            .id(PANEL_MEMORY_ID)
            .debug_selector(|| PANEL_MEMORY_ID.to_string())
            .grid()
            .grid_cols(2)
            .gap(px(0.0))
            .h_full()
            .child(self.memory_section(theme, &physical, cx))
            .child(self.memory_section(theme, &swap, cx))
            .into_any_element()
    }

    /// One memory card's head, usage bar and three values.
    fn memory_section(
        &self,
        theme: Theme,
        section: &MemorySection,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = theme.colors;
        let debug_id = section.debug_id;
        let severity = usage_bar_severity(section.percent);
        let percent_text = if section.configured {
            rounded_percent(section.percent)
        } else {
            self.view.text(cx, keys::server_monitor::NOT_CONFIGURED)
        };
        let values = [
            (
                keys::server_monitor::USED,
                format_bytes(kib_bytes(section.used_kib), false),
            ),
            (
                keys::server_monitor::AVAILABLE,
                format_bytes(kib_bytes(section.available_kib), false),
            ),
            (
                keys::server_monitor::TOTAL,
                format_bytes(kib_bytes(section.total_kib), false),
            ),
        ];
        let mut value_row = div()
            .flex()
            .flex_wrap()
            .gap(px(24.0))
            .text_size(px(11.0))
            .text_color(hsla(colors.muted_foreground, 1.0));
        for (key, value) in values {
            value_row = value_row.child(self.value_label(cx, key, value));
        }
        div()
            .debug_selector(move || debug_id.to_string())
            .flex()
            .flex_col()
            .justify_center()
            .gap(px(14.0))
            .px(px(24.0))
            .h_full()
            .when(section.leading_separator, |card| {
                card.border_l(px(1.0))
                    .border_color(hsla(colors.border, 0.68))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(icon(
                                section.icon_data,
                                hsla(colors.muted_foreground, 1.0),
                                16.0,
                            ))
                            .child(self.view.text(cx, section.title_key)),
                    )
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight(700.0))
                            // Only the usage bar carries the severity's shade;
                            // the figure stays in the foreground colour.
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(percent_text),
                    ),
            )
            .child(super::super::charts::usage_bar(
                section.percent,
                severity,
                theme,
            ))
            .child(value_row)
            .into_any_element()
    }
}
