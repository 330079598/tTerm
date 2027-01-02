//! Recording settings travel with settings backups and sync. Samples stay local.
use super::ConnectionSetting;
use crate::server_monitor::archive::{Recording, recorder};
use crate::server_monitor::recording::{MODES, mode_key, picker};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, div, px};
use tterm_core::i18n::keys::server_monitor as k;
use tterm_core::monitor::archive::recording::{Defaults, Mode};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::settings_layout::{SettingsRowSpec, settings_row};

impl ConnectionSetting {
    pub(super) fn recording_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = cx.try_global::<Recording>();
        let disabled = self.saving || prefs.is_none();
        let defaults = prefs.map(|p| p.0.defaults).unwrap_or_default();
        let typography = self.typography(cx);
        let row = |id, title, description, action| {
            settings_row(SettingsRowSpec {
                id,
                title,
                description,
                icon: None,
                action: Some(action),
                body: None,
                theme: self.theme,
                typography,
            })
            .into_any_element()
        };
        let hint = if disabled && recorder(cx).is_none() {
            k::UNAVAILABLE
        } else {
            match defaults.mode {
                Mode::Live => k::MODE_LIVE_HINT,
                Mode::Foreground => k::MODE_FOREGROUND_HINT,
                Mode::Continuous => k::MODE_CONTINUOUS_HINT,
            }
        };
        let modes = MODES
            .map(|mode| (mode, self.text(cx, mode_key(mode))))
            .to_vec();
        let mode = picker(
            "recording-mode",
            defaults.mode,
            modes,
            disabled,
            self.theme,
            cx,
            move |view, mode, cx| view.save_recording(Defaults { mode, ..defaults }, cx),
        );
        let mut rows = vec![row(
            "monitor-recording-row",
            self.text(cx, k::STORAGE),
            Some(self.text(cx, hint)),
            mode.into_any_element(),
        )];
        if defaults.mode == Mode::Continuous {
            let unit = self.text(cx, k::SECOND_UNIT);
            let seconds = [15, 30, 60, 120]
                .map(|s| (s, format!("{s} {unit}")))
                .to_vec();
            let interval = picker(
                "recording-interval",
                defaults.seconds,
                seconds,
                disabled,
                self.theme,
                cx,
                move |view, seconds, cx| {
                    view.save_recording(
                        Defaults {
                            seconds,
                            ..defaults
                        },
                        cx,
                    )
                },
            );
            rows.push(row(
                "monitor-background-row",
                self.text(cx, k::BACKGROUND_INTERVAL),
                None,
                interval.into_any_element(),
            ));
        }
        if defaults.mode != Mode::Live {
            let unit = self.text(cx, k::DAY_UNIT);
            let values = [1, 7, 30].map(|n| (n, format!("{n} {unit}"))).to_vec();
            let mut description = None;
            let action = if let Some(days) = self.pending_retention {
                description = Some(self.text(cx, k::CONFIRM_GLOBAL_KEEP));
                let cancel = button(
                    "recording-cancel",
                    self.text(cx, k::CANCEL),
                    Variant::Ghost,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    self.theme,
                )
                .on_click(cx.listener(|v, _, _, cx| {
                    v.pending_retention = None;
                    cx.notify();
                }));
                let confirm = button(
                    "recording-confirm",
                    format!("{} · {days} {unit}", self.text(cx, k::CONFIRM)),
                    Variant::Destructive,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    self.theme,
                )
                .on_click(cx.listener(move |v, _, _, cx| {
                    v.save_recording(Defaults { days, ..defaults }, cx)
                }));
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(cancel)
                    .child(confirm)
            } else {
                picker(
                    "recording-retention",
                    defaults.days,
                    values,
                    disabled,
                    self.theme,
                    cx,
                    move |view, days, cx| {
                        if days < defaults.days {
                            view.pending_retention = Some(days);
                            cx.notify();
                        } else {
                            view.save_recording(Defaults { days, ..defaults }, cx);
                        }
                    },
                )
            };
            rows.push(row(
                "monitor-retention-row",
                self.text(cx, k::HISTORY_KEEP),
                description,
                action.into_any_element(),
            ));
        }
        rows
    }

    fn save_recording(&mut self, next: Defaults, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(recorder) = recorder(cx) else {
            return;
        };
        self.pending_retention = None;
        self.begin_save();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = recorder.set_defaults(next).await;
            let _ = this.update(cx, |v, cx| v.finish_save(result, cx));
        })
        .detach();
    }
}
