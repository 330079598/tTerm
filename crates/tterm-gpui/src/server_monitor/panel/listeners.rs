//! On-demand local TCP listeners. Each action opens an editable draft.
use super::{ServerMonitorPanel, ServerMonitorView};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::types::ServerMetricsSnapshot;
use tterm_ui::tokens::gpui::hsla;

impl ServerMonitorPanel<'_> {
    pub(super) fn listeners(
        &self,
        s: &ServerMetricsSnapshot,
        cx: &mut Context<ServerMonitorView>,
    ) -> AnyElement {
        let colors = self.view.theme.colors;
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
        let mut table = div().text_size(px(12.)).pt(px(8.)).child(
            div()
                .text_size(px(11.))
                .text_color(hsla(colors.muted_foreground, 1.))
                .child(self.view.text(cx, k::PORT_LIMIT)),
        );
        for (i, endpoint) in items.iter().copied().enumerate() {
            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .py(px(5.))
                    .border_b_1()
                    .border_color(hsla(colors.border, 0.5))
                    .child(div().min_w_0().truncate().child(endpoint.to_string()))
                    .when_some(self.view.forward.clone(), |row, open| {
                        row.child(
                            div()
                                .id(("monitor-forward", i))
                                .debug_selector(move || format!("monitor-forward-{i}"))
                                .cursor_pointer()
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(4.))
                                .hover(move |d| d.bg(hsla(colors.muted, 1.)))
                                .text_color(hsla(colors.primary, 1.))
                                .child(label.clone())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    let open = open.clone();
                                    let profile = view.target.connection.profile_id.clone();
                                    window.defer(cx, move |window, cx| {
                                        open(endpoint, profile, window, cx)
                                    });
                                })),
                        )
                    }),
            );
        }
        table.into_any_element()
    }
}
