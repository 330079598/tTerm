//! On-demand local TCP listeners. Each action opens an editable draft.
use super::{ServerMonitorPanel, ServerMonitorView};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;

use super::controls;

impl ServerMonitorPanel<'_> {
    pub(super) fn listeners(
        &self,
        s: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let theme = self.view.theme;
        let colors = theme.colors;
        let Some(items) = &s.diagnostics.listeners else {
            return self.empty_label(
                cx,
                if self.view.state.paused {
                    k::REFRESH
                } else {
                    k::LOADING
                },
            );
        };
        if items.is_empty() {
            return self.empty_label(cx, k::EMPTY_PORTS);
        }
        let label = self.view.text(cx, k::FORWARD);
        let mut rows = div().flex().flex_col();
        for (i, endpoint) in items.iter().copied().enumerate() {
            rows = rows.child(
                div()
                    .id(("monitor-listener", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(hsla(colors.border, 0.45))
                    .hover(move |row| row.bg(hsla(colors.muted, 0.45)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .child(endpoint.to_string()),
                    )
                    .when_some(self.view.forward.clone(), |row, open| {
                        row.child(
                            controls::action_chip(
                                ("monitor-forward", i),
                                format!("monitor-forward-{i}"),
                                label.clone(),
                                false,
                                theme,
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    let open = open.clone();
                                    let profile = view.target.connection.profile_id.clone();
                                    window.defer(cx, move |window, cx| {
                                        open(endpoint, profile, window, cx)
                                    });
                                },
                            )),
                        )
                    }),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(controls::section_header(
                self.view.text(cx, k::PORT_LIMIT),
                theme,
            ))
            .child(rows)
            .into_any_element()
    }
}
