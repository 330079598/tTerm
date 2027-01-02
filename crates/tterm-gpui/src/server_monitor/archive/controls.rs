use super::{Change, Range, ServerMonitorView, k};
use crate::server_monitor::panel::controls::{
    action_chip, destructive_chip, panel_card, segment_button, segment_track,
};
use crate::server_monitor::recording::{MODES, mode_key, picker};
use gpui_kit::component::input::Input;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, div, px};
use tterm_core::monitor::archive::recording::{Mode, Policy};
use tterm_ui::tokens::gpui::hsla;

impl ServerMonitorView {
    pub(in crate::server_monitor) fn archive_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let screen = &self.archive.screen;
        let mut body = div()
            .id("monitor-history")
            .debug_selector(|| "monitor-history".into())
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(px(12.));
        body = body.child(self.archive_toolbar(cx));
        if let Some(fields) = &screen.inputs {
            let mut editor = div().flex().flex_wrap().items_center().gap(px(8.0));
            for (field, key) in fields.iter().zip([k::ARCHIVE_FROM, k::ARCHIVE_TO]) {
                editor = editor.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(self.text(cx, key)),
                        )
                        .child(
                            div()
                                .w(px(168.0))
                                .child(Input::new(field).text_size(px(12.))),
                        ),
                );
            }
            editor = editor
                .child(
                    action_chip(
                        "archive-apply",
                        "archive-apply".to_owned(),
                        self.text(cx, k::APPLY_RANGE),
                        true,
                        self.theme,
                    )
                    .on_click(cx.listener(|v, _, _, cx| v.custom_range(cx))),
                )
                .child(self.cancel_history(cx));
            body = body.child(editor);
        }
        if let Some(error) = &screen.error {
            body = body.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(hsla(colors.destructive, 0.1))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error.clone()),
            );
        }
        if self.archive.dropped {
            body = body.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(hsla(colors.warning, 0.12))
                    .text_color(hsla(colors.warning, 1.0))
                    .child(self.text(cx, k::GAPS)),
            );
        }
        if screen.request.is_some() && screen.page.is_none() {
            body = body.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(hsla(colors.muted, 0.35))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, k::LOADING)),
            );
        }
        if screen.exported {
            body = body.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(hsla(colors.primary, 0.1))
                    .text_color(hsla(colors.primary, 1.0))
                    .child(self.text(cx, k::EXPORTED)),
            );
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

    fn archive_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let screen = &self.archive.screen;
        let mut range_track = segment_track(self.theme);
        for (id, hours, label) in [
            ("archive-1h", 1, "1h"),
            ("archive-6h", 6, "6h"),
            ("archive-24h", 24, "24h"),
            ("archive-7d", 168, "7d"),
            ("archive-30d", 720, "30d"),
        ] {
            let range = Range::Hours(hours);
            range_track = range_track.child(
                segment_button(
                    id,
                    id.to_owned(),
                    label.to_owned(),
                    self.archive.range == range,
                    self.theme,
                )
                .on_click(cx.listener(move |v, _, _, cx| v.set_archive_range(range, cx))),
            );
        }
        range_track = range_track.child(
            segment_button(
                "archive-custom",
                "archive-custom".to_owned(),
                self.text(cx, k::CUSTOM),
                screen.inputs.is_some() || matches!(self.archive.range, Range::Custom(..)),
                self.theme,
            )
            .on_click(cx.listener(|v, _, window, cx| v.edit_range(window, cx))),
        );
        let mut actions = div().flex().items_center().gap(px(6.0)).child(
            action_chip(
                "archive-refresh",
                "archive-refresh".to_owned(),
                self.text(cx, k::REFRESH),
                false,
                self.theme,
            )
            .on_click(cx.listener(|v, _, _, cx| v.load_archive(Change::Read, cx))),
        );
        if screen.page.as_ref().is_some_and(|p| !p.rows.is_empty()) {
            actions = actions.child(
                action_chip(
                    "archive-export",
                    "archive-export".to_owned(),
                    self.text(cx, k::EXPORT_CSV),
                    false,
                    self.theme,
                )
                .on_click(cx.listener(|v, _, _, cx| v.export_archive(cx))),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(range_track)
            .child(actions)
    }

    fn cancel_history(&self, cx: &mut Context<Self>) -> AnyElement {
        action_chip(
            "archive-cancel",
            "archive-cancel".to_owned(),
            self.text(cx, k::CANCEL),
            false,
            self.theme,
        )
        .on_click(cx.listener(|v, _, _, cx| {
            v.archive.screen.inputs = None;
            v.archive.screen.confirm = None;
            v.archive.screen.error = None;
            cx.notify();
        }))
        .into_any_element()
    }

    fn archive_options(&self, policy: Policy, cx: &mut Context<Self>) -> Div {
        let screen = &self.archive.screen;
        let colors = self.theme.colors;
        if let Some(change) = screen.confirm {
            let key = if matches!(change, Change::Clear) {
                k::CONFIRM_CLEAR
            } else {
                k::CONFIRM_KEEP
            };
            return panel_card(self.theme)
                .py(px(8.0))
                .px(px(12.0))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_color(hsla(colors.warning, 1.0))
                        .child(self.text(cx, key)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            destructive_chip(
                                "archive-confirm",
                                "archive-confirm".to_owned(),
                                self.text(cx, k::CONFIRM),
                                true,
                                self.theme,
                            )
                            .on_click(cx.listener(move |v, _, _, cx| v.load_archive(change, cx))),
                        )
                        .child(self.cancel_history(cx)),
                );
        }
        let inherited = self.text(cx, k::FOLLOW_GLOBAL);
        let mut modes = vec![(
            None,
            format!(
                "{} · {}",
                inherited,
                self.text(cx, mode_key(policy.defaults.mode))
            ),
        )];
        modes.extend(MODES.map(|m| (Some(m), self.text(cx, mode_key(m)))));
        let mode = picker(
            "archive-toggle",
            policy.mode,
            modes,
            screen.request.is_some(),
            self.theme,
            cx,
            |v, mode, cx| v.load_archive(Change::Mode(mode), cx),
        );
        let mut left = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(self.text(cx, k::STORAGE))
            .child(mode);
        if policy.effective_mode() != Mode::Live {
            let unit = self.text(cx, k::DAY_UNIT);
            let mut days = vec![(
                None,
                format!("{} · {} {}", inherited, policy.defaults.days, unit),
            )];
            days.extend([1, 7, 30].map(|d| (Some(d), format!("{d} {unit}"))));
            left = left.child(self.text(cx, k::KEEP)).child(picker(
                "archive-retention",
                policy.days,
                days,
                screen.request.is_some(),
                self.theme,
                cx,
                move |v, days, cx| {
                    if days.unwrap_or(policy.defaults.days) < policy.retention() {
                        v.archive.screen.inputs = None;
                        v.archive.screen.confirm = Some(Change::Retain(days));
                        cx.notify();
                    } else {
                        v.load_archive(Change::Retain(days), cx);
                    }
                },
            ));
        }
        div()
            .border_t_1()
            .border_color(hsla(colors.border, 0.6))
            .pt(px(10.0))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(left)
            .child(
                destructive_chip(
                    "archive-clear",
                    "archive-clear".to_owned(),
                    self.text(cx, k::CLEAR_ARCHIVE),
                    false,
                    self.theme,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.archive.screen.inputs = None;
                    v.archive.screen.confirm = Some(Change::Clear);
                    cx.notify();
                })),
            )
    }
}
