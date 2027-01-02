//! Rendering for the connection recovery, typing, shell integration and
//! jump-host cards, plus the pieces every card shares.
//!
//! Every row is the shared `SettingsRow` card inside a `SettingsSection`, so the
//! page keeps the reference layout: a titled card over full-width rows with the
//! control on the right and the numeric fields below their labels.

use gpui_kit::component::Size;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FocusHandle, Role, Stateful, TestSupportExt as _, div, px};
use tterm_core::config::connection_file::ConnectionSettingsEdit;
use tterm_core::config::limits::{
    PREDICTIVE_ECHO_THRESHOLD_MAX_MS, PREDICTIVE_ECHO_THRESHOLD_MIN_MS,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::icons::{
    CHECK, REFRESH_CW, ROUTE, SQUARE_TERMINAL, TERMINAL, TRIANGLE_ALERT, icon,
};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::numeric::NumericFieldId;
use super::{
    ATTEMPTS_ROW_ID, ConnectionSection, ConnectionSetting, ConnectionValues, ECHO_ROW_ID,
    ECHO_THRESHOLD_ROW_ID, JUMP_HOST_SECTION_ID, PredictiveEchoMode, RECONNECT_ROW_ID,
    RECONNECT_SWITCH_ID, RECOVERY_SECTION_ID, SHELL_INTEGRATION_SECTION_ID, SHOW_JUMP_HOST_ROW_ID,
    SHOW_JUMP_HOST_SWITCH_ID, SSH_SHELL_INTEGRATION_SWITCH_ID, SSH_SHELL_ROW_ID, TYPING_SECTION_ID,
};

/// The width a numeric field and its range note share, like the reference
/// page's `max-w-xs`.
const NUMERIC_CONTROL_WIDTH: f32 = 320.0;
/// The height of a numeric field, which the reference page sets to `h-8`.
const NUMERIC_FIELD_HEIGHT: f32 = 32.0;

/// A labelled row whose control is a switch.
pub(super) struct SwitchRow<'a> {
    /// The row's own selector.
    pub(super) row_id: &'static str,
    /// The switch's selector.
    pub(super) switch_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) checked: bool,
    pub(super) disabled: bool,
    pub(super) toggle: Toggle,
    pub(super) focus: &'a FocusHandle,
}

/// The save a switch performs when its value changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Toggle {
    ReconnectEnabled,
    SshShellIntegration,
    ShowJumpHost,
    PasswordFeedback,
}

impl Toggle {
    /// The one-field edit this switch writes.
    pub(super) fn edit(self, checked: bool) -> ConnectionSettingsEdit {
        match self {
            Self::ReconnectEnabled => ConnectionSettingsEdit {
                reconnect_enabled: Some(checked),
                ..ConnectionSettingsEdit::default()
            },
            Self::SshShellIntegration => ConnectionSettingsEdit {
                ssh_shell_integration: Some(checked),
                ..ConnectionSettingsEdit::default()
            },
            Self::ShowJumpHost => ConnectionSettingsEdit {
                show_jump_host_connection_info: Some(checked),
                ..ConnectionSettingsEdit::default()
            },
            Self::PasswordFeedback => ConnectionSettingsEdit {
                password_feedback: Some(checked),
                ..ConnectionSettingsEdit::default()
            },
        }
    }
}

impl ConnectionSetting {
    /// The connection recovery card: the automatic reconnect switch and the
    /// attempt limit that only applies while it is on.
    pub(super) fn recovery_section(
        &mut self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::Recovery);
        let reconnect = self.switch_row(
            SwitchRow {
                row_id: RECONNECT_ROW_ID,
                switch_id: RECONNECT_SWITCH_ID,
                title: self.text(cx, keys::CONNECTION_AUTO_RECONNECT),
                description: self.text(cx, keys::CONNECTION_AUTO_RECONNECT_DESC),
                checked: values.reconnect_enabled,
                disabled: self.saving,
                toggle: Toggle::ReconnectEnabled,
                focus: &focus,
            },
            typography,
            cx,
        );
        let attempts = self.numeric_row(
            NumericRow {
                row_id: ATTEMPTS_ROW_ID,
                field: NumericFieldId::ReconnectMaxAttempts,
                title: self.text(cx, keys::CONNECTION_MAX_ATTEMPTS),
                description: self.text(cx, keys::CONNECTION_MAX_ATTEMPTS_DESC),
                unit: self.text(cx, keys::CONNECTION_MAX_ATTEMPTS_TIMES),
                range: self.text(cx, keys::connection::RECONNECT_MAX_ATTEMPTS_RANGE),
                focus: &focus,
            },
            values,
            typography,
        );
        let rows = vec![reconnect.into_any_element(), attempts.into_any_element()];
        settings_section(
            SettingsSectionSpec {
                id: RECOVERY_SECTION_ID,
                icon: Some(REFRESH_CW),
                title: self.text(cx, keys::CONNECTION_RECONNECT),
                description: Some(self.text(cx, keys::CONNECTION_RECONNECT_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .track_focus(&focus)
    }

    /// The typing card: when typing shows before its echo, and the round trip
    /// that decides it in automatic mode.
    pub(super) fn typing_section(
        &mut self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::Typing);
        let mode = self.echo_row(values, typography, &focus, cx);
        let threshold = self.numeric_row(
            NumericRow {
                row_id: ECHO_THRESHOLD_ROW_ID,
                field: NumericFieldId::PredictiveEchoThreshold,
                title: self.text(cx, keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD),
                description: self.text(cx, keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD_DESC),
                unit: self.text(cx, keys::CONNECTION_PREDICTIVE_ECHO_THRESHOLD_MS),
                range: self.predictive_echo_range(cx),
                focus: &focus,
            },
            values,
            typography,
        );
        let rows = vec![mode.into_any_element(), threshold.into_any_element()];
        settings_section(
            SettingsSectionSpec {
                id: TYPING_SECTION_ID,
                icon: Some(TERMINAL),
                title: self.text(cx, keys::CONNECTION_TYPING),
                description: Some(self.text(cx, keys::CONNECTION_TYPING_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .track_focus(&focus)
    }

    /// The shell integration card, whose one switch applies to new sessions.
    pub(super) fn shell_integration_section(
        &mut self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::ShellIntegration);
        let row = self.switch_row(
            SwitchRow {
                row_id: SSH_SHELL_ROW_ID,
                switch_id: SSH_SHELL_INTEGRATION_SWITCH_ID,
                title: self.text(cx, keys::CONNECTION_SSH_SHELL_INTEGRATION),
                description: self.text(cx, keys::CONNECTION_SSH_SHELL_INTEGRATION_DESC),
                checked: values.ssh_shell_integration,
                disabled: self.saving,
                toggle: Toggle::SshShellIntegration,
                focus: &focus,
            },
            typography,
            cx,
        );
        settings_section(
            SettingsSectionSpec {
                id: SHELL_INTEGRATION_SECTION_ID,
                icon: Some(SQUARE_TERMINAL),
                title: self.text(cx, keys::CONNECTION_SHELL_INTEGRATION),
                description: Some(self.text(cx, keys::CONNECTION_SHELL_INTEGRATION_DESC)),
                theme: self.theme,
                typography,
            },
            vec![row.into_any_element()],
        )
        .track_focus(&focus)
    }

    /// The jump hosts card, whose switch decides whether a ready session shows
    /// its route the first time.
    pub(super) fn jump_host_section(
        &mut self,
        values: &ConnectionValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let focus = self.focus_for(ConnectionSection::JumpHosts);
        let row = self.switch_row(
            SwitchRow {
                row_id: SHOW_JUMP_HOST_ROW_ID,
                switch_id: SHOW_JUMP_HOST_SWITCH_ID,
                title: self.text(cx, keys::CONNECTION_SHOW_JUMP_HOST),
                description: self.text(cx, keys::CONNECTION_SHOW_JUMP_HOST_DESC),
                checked: values.show_jump_host_connection_info,
                disabled: self.saving,
                toggle: Toggle::ShowJumpHost,
                focus: &focus,
            },
            typography,
            cx,
        );
        settings_section(
            SettingsSectionSpec {
                id: JUMP_HOST_SECTION_ID,
                icon: Some(ROUTE),
                title: self.text(cx, keys::CONNECTION_JUMP_HOST),
                description: Some(self.text(cx, keys::CONNECTION_DESC)),
                theme: self.theme,
                typography,
            },
            vec![row.into_any_element()],
        )
        .track_focus(&focus)
    }

    /// A labelled row whose control is a switch.
    pub(super) fn switch_row(
        &self,
        row: SwitchRow<'_>,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let SwitchRow {
            row_id,
            switch_id,
            title,
            description,
            checked,
            disabled,
            toggle,
            focus,
        } = row;
        let entity = cx.entity().downgrade();
        let control = switch(
            switch_id,
            SwitchState {
                checked,
                disabled,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.apply_toggle(toggle, next, cx));
            },
        )
        .track_focus(focus)
        .flex_shrink_0()
        .debug_selector(move || switch_id.to_string())
        .accessibility_label(title.clone());
        settings_row(SettingsRowSpec {
            id: row_id,
            title,
            description: Some(description),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// Runs the one-field save a switch selects.
    fn apply_toggle(&mut self, toggle: Toggle, checked: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save_edit(toggle.edit(checked), cx);
    }

    /// The accepted threshold range, with both bounds filled in.
    fn predictive_echo_range(&self, cx: &mut Context<Self>) -> String {
        let arguments = [
            (
                "min",
                ArgumentValue::Number(f64::from(PREDICTIVE_ECHO_THRESHOLD_MIN_MS)),
            ),
            (
                "max",
                ArgumentValue::Number(f64::from(PREDICTIVE_ECHO_THRESHOLD_MAX_MS)),
            ),
        ];
        self.text_arguments(
            cx,
            keys::connection::PREDICTIVE_ECHO_THRESHOLD_RANGE,
            &arguments,
        )
    }

    /// The predictive echo mode row: three choice buttons, one active.
    fn echo_row(
        &self,
        values: &ConnectionValues,
        typography: UiTypography,
        focus: &FocusHandle,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut options = div().flex().flex_shrink_0().gap(px(8.0)).track_focus(focus);
        for mode in [
            PredictiveEchoMode::Auto,
            PredictiveEchoMode::Always,
            PredictiveEchoMode::Off,
        ] {
            options = options.child(self.echo_choice(mode, values.predictive_echo, cx));
        }
        settings_row(SettingsRowSpec {
            id: ECHO_ROW_ID,
            title: self.text(cx, keys::CONNECTION_PREDICTIVE_ECHO),
            description: Some(self.text(cx, keys::CONNECTION_PREDICTIVE_ECHO_DESC)),
            icon: None,
            action: Some(options.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// One button of the predictive echo chooser.
    fn echo_choice(
        &self,
        mode: PredictiveEchoMode,
        current: PredictiveEchoMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let active = current == mode;
        let disabled = self.saving;
        let label = self.text(cx, mode.label_key());
        let id = mode.selector();
        let mut choice = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if active {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
            .cursor_pointer()
            .role(Role::Button)
            .aria_selected(active)
            .aria_label(label.clone())
            .when(!disabled, |choice| {
                choice.on_click(cx.listener(move |this, _, _, cx| {
                    this.save_edit(
                        ConnectionSettingsEdit {
                            predictive_echo: Some(mode.as_str().to_string()),
                            ..ConnectionSettingsEdit::default()
                        },
                        cx,
                    );
                }))
            })
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(
                        if active {
                            colors.primary
                        } else {
                            colors.foreground
                        },
                        1.0,
                    ))
                    .child(label),
            );
        if active {
            choice = choice.child(div().flex_shrink_0().child(icon(
                CHECK,
                hsla(colors.primary, 1.0),
                14.0,
            )));
        } else {
            choice = choice.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        choice.test_support()
    }

    /// A labelled row whose control is one numeric field.
    pub(super) fn numeric_row(
        &mut self,
        row: NumericRow<'_>,
        values: &ConnectionValues,
        typography: UiTypography,
    ) -> Stateful<Div> {
        let NumericRow {
            row_id,
            field,
            title,
            description,
            unit,
            range,
            focus,
        } = row;
        let control = self.numeric_control(field, values, &unit, &range, typography, focus);
        settings_row(SettingsRowSpec {
            id: row_id,
            title,
            description: Some(description),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// One numeric field: its unit label above the input, with the accepted
    /// range beside it the way the reference page prints it.
    pub(super) fn numeric_control(
        &self,
        field: NumericFieldId,
        values: &ConnectionValues,
        unit: &str,
        range: &str,
        typography: UiTypography,
        focus: &FocusHandle,
    ) -> Div {
        let colors = self.theme.colors;
        let (label_size, label_line) = typography.xs();
        let disabled = field.disabled(values) || self.saving;
        let input_view = self.numeric.as_ref().map(|fields| {
            let id = field.input_id();
            input(
                fields.input(field),
                InputOptions {
                    disabled,
                    theme: Some(self.theme),
                    size: Size::Small,
                    height: NUMERIC_FIELD_HEIGHT,
                    ..InputOptions::default()
                },
            )
            .id(id)
            .debug_selector(move || id.to_string())
            .test_support()
        });
        let mut field_column = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(label_size)
                    .line_height(label_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(unit.to_string()),
            );
        if let Some(input_view) = input_view {
            field_column = field_column.child(input_view);
        }
        div()
            .flex()
            .items_end()
            .gap(px(12.0))
            .w(px(NUMERIC_CONTROL_WIDTH))
            .child(field_column)
            .child(
                div()
                    .pb(px(6.0))
                    .flex_shrink_0()
                    .text_size(label_size)
                    .line_height(label_line)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(range.to_string()),
            )
            .track_focus(focus)
    }
}
/// A labelled row whose control is one numeric field.
pub(super) struct NumericRow<'a> {
    pub(super) row_id: &'static str,
    pub(super) field: NumericFieldId,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) unit: String,
    pub(super) range: String,
    pub(super) focus: &'a FocusHandle,
}

/// The banner that shows a failed write above the cards.
pub(super) fn error_banner(
    theme: Theme,
    typography: UiTypography,
    message: &str,
) -> impl IntoElement {
    let colors = theme.colors;
    let (body_size, line) = typography.xs();
    div()
        .id(super::ERROR_ID)
        .debug_selector(|| super::ERROR_ID.to_string())
        .flex()
        .items_start()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .px(px(12.0))
        .py(px(8.0))
        .child(div().flex_shrink_0().child(icon(
            TRIANGLE_ALERT,
            hsla(colors.destructive, 1.0),
            14.0,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_size(body_size)
                .line_height(line)
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
        .test_support()
}
