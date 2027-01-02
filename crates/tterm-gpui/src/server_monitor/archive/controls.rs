use super::{Change, Range, ServerMonitorView, k};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_ui::tokens::gpui::hsla;

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap(px(5.))
}

impl ServerMonitorView {
    fn chip(&self, id: &'static str, label: impl Into<String>, active: bool) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = label.into();
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .role(Role::Button)
            .aria_label(label.clone())
            .cursor_pointer()
            .px(px(7.))
            .py(px(3.))
            .rounded(px(4.))
            .hover(move |d| d.bg(hsla(colors.muted, 1.)))
            .when(active, |d| {
                d.bg(hsla(colors.primary, 0.14))
                    .text_color(hsla(colors.primary, 1.))
            })
            .child(label)
    }

    pub(in crate::server_monitor) fn archive_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let screen = &self.archive.screen;
        let mut body = div()
            .id("monitor-history")
            .debug_selector(|| "monitor-history".into())
            .flex()
            .flex_col()
            .gap(px(9.))
            .text_size(px(12.));
        let mut ranges = row();
        for (id, hours, label) in [
            ("archive-1h", 1, "1h"),
            ("archive-6h", 6, "6h"),
            ("archive-24h", 24, "24h"),
            ("archive-7d", 168, "7d"),
            ("archive-30d", 720, "30d"),
        ] {
            let range = Range::Hours(hours);
            ranges = ranges.child(
                self.chip(id, label, self.archive.range == range)
                    .on_click(cx.listener(move |v, _, _, cx| v.set_archive_range(range, cx))),
            );
        }
        ranges = ranges
            .child(
                self.chip(
                    "archive-custom",
                    self.text(cx, k::CUSTOM),
                    screen.inputs.is_some() || matches!(self.archive.range, Range::Custom(..)),
                )
                .on_click(cx.listener(|v, _, window, cx| v.edit_range(window, cx))),
            )
            .child(
                self.chip("archive-refresh", self.text(cx, k::REFRESH), false)
                    .on_click(cx.listener(|v, _, _, cx| v.load_archive(Change::Read, cx))),
            );
        if screen.page.as_ref().is_some_and(|p| !p.rows.is_empty()) {
            ranges = ranges.child(
                self.chip("archive-export", self.text(cx, k::EXPORT_CSV), false)
                    .on_click(cx.listener(|v, _, _, cx| v.export_archive(cx))),
            );
        }
        body = body.child(ranges);
        if let Some(fields) = &screen.inputs {
            let mut editor = row();
            for (field, key) in fields.iter().zip([k::ARCHIVE_FROM, k::ARCHIVE_TO]) {
                editor = editor.child(self.text(cx, key)).child(
                    div()
                        .w(px(168.))
                        .child(Input::new(field).text_size(px(12.))),
                );
            }
            body = body.child(
                editor
                    .child(
                        self.chip("archive-apply", self.text(cx, k::APPLY_RANGE), true)
                            .on_click(cx.listener(|v, _, _, cx| v.custom_range(cx))),
                    )
                    .child(self.cancel_history(cx)),
            );
        }
        if let Some(error) = &screen.error {
            body = body.child(
                div()
                    .text_color(hsla(colors.destructive, 1.))
                    .child(error.clone()),
            );
        }
        if self.archive.dropped {
            body = body.child(
                div()
                    .text_color(hsla(colors.warning, 1.))
                    .child(self.text(cx, k::GAPS)),
            );
        }
        if screen.request.is_some() && screen.page.is_none() {
            body = body.child(self.text(cx, k::LOADING));
        }
        if screen.exported {
            body = body.child(self.text(cx, k::EXPORTED));
        }
        if let Some(page) = &screen.page {
            body = body
                .child(self.archive_plot(page, cx))
                .child(self.archive_options(page.policy, cx))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(hsla(colors.muted_foreground, 1.))
                        .child(self.text(cx, k::ARCHIVE_HINT)),
                );
        }
        body.into_any_element()
    }

    fn cancel_history(&self, cx: &mut Context<Self>) -> AnyElement {
        self.chip("archive-cancel", self.text(cx, k::CANCEL), false)
            .on_click(cx.listener(|v, _, _, cx| {
                v.archive.screen.inputs = None;
                v.archive.screen.confirm = None;
                v.archive.screen.error = None;
                cx.notify();
            }))
            .into_any_element()
    }

    fn archive_options(
        &self,
        policy: tterm_core::monitor::archive::Policy,
        cx: &mut Context<Self>,
    ) -> Div {
        let screen = &self.archive.screen;
        if let Some(change) = screen.confirm {
            let key = if matches!(change, Change::Clear) {
                k::CONFIRM_CLEAR
            } else {
                k::CONFIRM_KEEP
            };
            return row()
                .child(self.text(cx, key))
                .child(
                    self.chip("archive-confirm", self.text(cx, k::CONFIRM), false)
                        .text_color(hsla(self.theme.colors.destructive, 1.))
                        .on_click(cx.listener(move |v, _, _, cx| v.load_archive(change, cx))),
                )
                .child(self.cancel_history(cx));
        }
        let enabled = policy.enabled;
        let key = if enabled { k::RECORD_ON } else { k::RECORD_OFF };
        let mut controls =
            row()
                .child(
                    self.chip("archive-toggle", self.text(cx, key), enabled)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.load_archive(Change::Enable(!enabled), cx)
                        })),
                )
                .child(self.text(cx, k::KEEP));
        for (id, days) in [("retain-1", 1), ("retain-7", 7), ("retain-30", 30)] {
            controls = controls.child(
                self.chip(id, format!("{days}d"), policy.days == days)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if days < policy.days {
                            v.archive.screen.inputs = None;
                            v.archive.screen.confirm = Some(Change::Retain(days));
                            cx.notify();
                        } else if days != policy.days {
                            v.load_archive(Change::Retain(days), cx);
                        }
                    })),
            );
        }
        controls.child(
            self.chip("archive-clear", self.text(cx, k::CLEAR_ARCHIVE), false)
                .on_click(cx.listener(|v, _, _, cx| {
                    v.archive.screen.inputs = None;
                    v.archive.screen.confirm = Some(Change::Clear);
                    cx.notify();
                })),
        )
    }
}
