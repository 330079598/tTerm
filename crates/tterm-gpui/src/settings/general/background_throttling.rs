//! The macOS background throttling row of the General page, and the restart
//! row it asks for once the saved policy differs from the one the window was
//! built with.
//!
//! The reference page only offers the row on macOS, because that is where the
//! hidden-window policy is applied; the row's state and its restart predicate
//! stay testable on every platform.
//!
//! The row lives here because `view.rs` is at its size limit.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Role, div, px};
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::REFRESH_CW;
use tterm_ui::tokens::gpui::hsla;

use super::choice_row::{Choice, ChoiceOption, ControlRow};
use super::{GeneralSetting, GeneralValues};

/// The debug selector of the throttling choice.
pub(crate) const BACKGROUND_THROTTLE_ID: &str = "settings-general-background-throttle";
/// The debug selector of the keep-running choice.
pub(crate) const BACKGROUND_DISABLED_ID: &str = "settings-general-background-disabled";
/// The debug selector of the suspend choice.
pub(crate) const BACKGROUND_SUSPEND_ID: &str = "settings-general-background-suspend";
/// The debug selectors of the restart row, its button and its error.
pub(crate) const BACKGROUND_RESTART_ROW_ID: &str = "settings-general-background-restart";
/// The debug selector of the Restart now button.
pub(crate) const BACKGROUND_RESTART_ID: &str = "settings-general-background-restart-now";
/// The debug selector of the message a failed restart reported.
pub(crate) const BACKGROUND_RESTART_ERROR_ID: &str = "settings-general-background-restart-error";

/// The three throttling modes, from the stored value to its label.
const BACKGROUND_THROTTLING_CHOICES: [(&str, &str, TranslationKey); 3] = [
    (
        "throttle",
        BACKGROUND_THROTTLE_ID,
        keys::general::BACKGROUND_THROTTLING_THROTTLE,
    ),
    (
        "disabled",
        BACKGROUND_DISABLED_ID,
        keys::general::BACKGROUND_THROTTLING_DISABLED,
    ),
    (
        "suspend",
        BACKGROUND_SUSPEND_ID,
        keys::general::BACKGROUND_THROTTLING_SUSPEND,
    ),
];

/// The mode a stored value means.
///
/// An unknown value falls back to throttling, exactly as the config writer
/// normalizes it, so the page always shows one active choice.
pub(super) fn normalize_background_throttling(value: &str) -> &'static str {
    match value {
        "disabled" => "disabled",
        "suspend" => "suspend",
        _ => "throttle",
    }
}

impl GeneralSetting {
    /// Whether the saved policy differs from the one the page opened with, so
    /// the window only applies it after a restart.
    pub(crate) fn background_throttling_needs_restart(&self, cx: &App) -> bool {
        self.values(cx).background_throttling != self.initial_background_throttling
    }

    /// The throttling choices, with the restart row the reference page shows
    /// once the saved policy needs one.
    pub(super) fn background_throttling_row(
        &self,
        values: &GeneralValues,
        cx: &mut Context<Self>,
    ) -> Div {
        let options = BACKGROUND_THROTTLING_CHOICES
            .into_iter()
            .map(|(mode, id, key)| ChoiceOption {
                id,
                label: self.text(cx, key),
                active: values.background_throttling == mode,
                choice: Choice::BackgroundThrottling(mode),
            })
            .collect();
        self.control_row(
            ControlRow {
                label: self.text(cx, keys::general::BACKGROUND_THROTTLING),
                description: self.text(cx, keys::general::BACKGROUND_THROTTLING_DESC),
                focus: &self.background_throttling_focus,
                options,
            },
            cx,
        )
    }

    /// The "Restart to apply" row and the message a failed restart left.
    pub(super) fn background_restart_row(
        &self,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let label = self.text(cx, keys::SETTINGS_RESTART_TO_APPLY);
        let restart = self.text(cx, keys::general::RESTART_NOW);
        let action = button(
            BACKGROUND_RESTART_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| BACKGROUND_RESTART_ID.to_string())
        .role(Role::Button)
        .aria_label(restart.clone())
        .on_click(cx.listener(|this, _, _, cx| this.restart_now(cx)))
        .action_icon(REFRESH_CW, hsla(self.theme.colors.foreground, 1.0), 14.0)
        .child(restart)
        .test_support();
        let error = self.background_restart_error.as_deref().map(|message| {
            div()
                .id(BACKGROUND_RESTART_ERROR_ID)
                .debug_selector(|| BACKGROUND_RESTART_ERROR_ID.to_string())
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(self.theme.colors.destructive, 1.0))
                .child(message.to_string())
        });
        div()
            .id(BACKGROUND_RESTART_ROW_ID)
            .debug_selector(|| BACKGROUND_RESTART_ROW_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(self.field_label(label))
                    .child(action),
            )
            .children(error)
            .test_support()
    }

    /// Saves one throttling mode through the shared General settings write.
    pub(crate) fn save_background_throttling(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.background_restart_error = None;
        self.save_edit(
            GeneralSettingsEdit {
                background_throttling: Some(mode.to_string()),
                ..GeneralSettingsEdit::default()
            },
            cx,
        );
    }

    /// Restarts the application so the saved policy applies to the next window.
    pub(crate) fn restart_now(&mut self, cx: &mut Context<Self>) {
        self.background_restart_error = None;
        if let Err(message) = self.maintenance.restart() {
            self.background_restart_error = Some(message);
        }
        cx.notify();
    }
}

/// Test access to the message a failed restart reported.
#[cfg(test)]
impl GeneralSetting {
    /// The message the restart row shows, if a restart failed.
    pub(crate) fn background_restart_error(&self) -> Option<&str> {
        self.background_restart_error.as_deref()
    }
}
