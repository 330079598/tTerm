//! The three numeric Connection fields: the reconnect attempt limit, the
//! predictive echo threshold and the server monitor refresh interval.
//!
//! Each field commits on Enter or blur instead of every keystroke, because a
//! reconnect limit or a refresh interval reaches running sessions as soon as it
//! is stored: typing `99` must not set a limit of 9 on the way. Text that is not
//! a number restores the saved value, and a number outside the accepted range is
//! clamped to the nearest end, the way the reference page's inputs do it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use super::{ConnectionSetting, ConnectionValues};
use tterm_core::config::connection_file::{ConnectionSettingsEdit, MONITOR_REFRESH_INTERVAL_RANGE};
use tterm_core::config::limits::{
    PREDICTIVE_ECHO_THRESHOLD_MAX_MS, PREDICTIVE_ECHO_THRESHOLD_MIN_MS, RECONNECT_MAX_ATTEMPTS_MAX,
    RECONNECT_MAX_ATTEMPTS_MIN,
};

/// The debug selector of the reconnect attempt field.
pub(crate) const RECONNECT_ATTEMPTS_INPUT_ID: &str = "settings-connection-reconnect-attempts";
/// The debug selector of the predictive echo threshold field.
pub(crate) const PREDICTIVE_ECHO_THRESHOLD_INPUT_ID: &str = "settings-connection-echo-threshold";
/// The debug selector of the monitor refresh interval field.
pub(crate) const MONITOR_INTERVAL_INPUT_ID: &str = "settings-connection-monitor-interval";

/// One numeric field the page commits on Enter or blur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NumericFieldId {
    /// How many automatic reconnect attempts a dropped session may make.
    ReconnectMaxAttempts,
    /// The round trip above which typing shows before its echo.
    PredictiveEchoThreshold,
    /// How often the server monitor samples the host.
    MonitorRefreshInterval,
}

impl NumericFieldId {
    /// Every field, in the order the page renders them.
    pub(crate) const ALL: [NumericFieldId; 3] = [
        NumericFieldId::ReconnectMaxAttempts,
        NumericFieldId::PredictiveEchoThreshold,
        NumericFieldId::MonitorRefreshInterval,
    ];

    /// The debug selector of the field's number input.
    pub(crate) fn input_id(self) -> &'static str {
        match self {
            Self::ReconnectMaxAttempts => RECONNECT_ATTEMPTS_INPUT_ID,
            Self::PredictiveEchoThreshold => PREDICTIVE_ECHO_THRESHOLD_INPUT_ID,
            Self::MonitorRefreshInterval => MONITOR_INTERVAL_INPUT_ID,
        }
    }

    /// The smallest and largest value the field stores.
    pub(crate) fn range(self) -> (u32, u32) {
        match self {
            Self::ReconnectMaxAttempts => (RECONNECT_MAX_ATTEMPTS_MIN, RECONNECT_MAX_ATTEMPTS_MAX),
            Self::PredictiveEchoThreshold => (
                u32::from(PREDICTIVE_ECHO_THRESHOLD_MIN_MS),
                u32::from(PREDICTIVE_ECHO_THRESHOLD_MAX_MS),
            ),
            Self::MonitorRefreshInterval => (
                u32::from(*MONITOR_REFRESH_INTERVAL_RANGE.start()),
                u32::from(*MONITOR_REFRESH_INTERVAL_RANGE.end()),
            ),
        }
    }

    /// The saved value the field shows.
    pub(crate) fn saved(self, values: &ConnectionValues) -> u32 {
        match self {
            Self::ReconnectMaxAttempts => values.reconnect_max_attempts,
            Self::PredictiveEchoThreshold => u32::from(values.predictive_echo_threshold_ms),
            Self::MonitorRefreshInterval => u32::from(values.monitor_refresh_interval_secs),
        }
    }

    /// Whether the field accepts a value, given the choice it depends on.
    ///
    /// Both the reconnect limit and the echo threshold only mean something
    /// while the switch or mode above them is on, so the reference page greys
    /// them out instead of storing a value nothing reads.
    pub(crate) fn enabled(self, values: &ConnectionValues) -> bool {
        match self {
            Self::ReconnectMaxAttempts => values.reconnect_enabled,
            Self::PredictiveEchoThreshold => {
                values.predictive_echo == super::PredictiveEchoMode::Auto
            }
            Self::MonitorRefreshInterval => true,
        }
    }

    /// Whether the field is greyed out, which is the opposite of accepting a
    /// value.
    pub(crate) fn disabled(self, values: &ConnectionValues) -> bool {
        !self.enabled(values)
    }

    /// The value the field stores, clamped to its range.
    pub(crate) fn clamp(self, value: u32) -> u32 {
        let (min, max) = self.range();
        value.clamp(min, max)
    }

    /// The one-field edit this value writes.
    pub(crate) fn edit(self, value: u32) -> ConnectionSettingsEdit {
        match self {
            Self::ReconnectMaxAttempts => ConnectionSettingsEdit {
                reconnect_max_attempts: Some(value),
                ..ConnectionSettingsEdit::default()
            },
            Self::PredictiveEchoThreshold => ConnectionSettingsEdit {
                predictive_echo_threshold_ms: Some(value as u16),
                ..ConnectionSettingsEdit::default()
            },
            Self::MonitorRefreshInterval => ConnectionSettingsEdit {
                monitor_refresh_interval_secs: Some(value as u16),
                ..ConnectionSettingsEdit::default()
            },
        }
    }
}

/// One number input and the saved value it last showed.
pub(super) struct NumericField {
    input: Entity<InputState>,
    /// The saved value the field last showed, so a save or another surface can
    /// be told from a draft the user is still typing.
    synced: u32,
}

/// The three numeric fields the page commits.
pub(super) struct NumericInputs {
    reconnect_max_attempts: NumericField,
    predictive_echo_threshold: NumericField,
    monitor_refresh_interval_secs: NumericField,
}

impl NumericInputs {
    /// Creates every field from the saved values.
    pub(super) fn new(
        values: &ConnectionValues,
        window: &mut Window,
        cx: &mut Context<ConnectionSetting>,
    ) -> Self {
        Self {
            reconnect_max_attempts: NumericField::new(
                NumericFieldId::ReconnectMaxAttempts,
                values,
                window,
                cx,
            ),
            predictive_echo_threshold: NumericField::new(
                NumericFieldId::PredictiveEchoThreshold,
                values,
                window,
                cx,
            ),
            monitor_refresh_interval_secs: NumericField::new(
                NumericFieldId::MonitorRefreshInterval,
                values,
                window,
                cx,
            ),
        }
    }

    /// The number input of one field.
    pub(super) fn input(&self, field: NumericFieldId) -> &Entity<InputState> {
        &self.field(field).input
    }

    /// Follows every stored value that changed since the last render.
    pub(super) fn sync(
        &mut self,
        values: &ConnectionValues,
        window: &mut Window,
        cx: &mut Context<ConnectionSetting>,
    ) {
        for field in NumericFieldId::ALL {
            let saved = field.saved(values);
            let numeric = self.field_mut(field);
            if numeric.synced == saved {
                continue;
            }
            numeric.synced = saved;
            write_text(&numeric.input, saved.to_string(), window, cx);
        }
    }

    fn field(&self, field: NumericFieldId) -> &NumericField {
        match field {
            NumericFieldId::ReconnectMaxAttempts => &self.reconnect_max_attempts,
            NumericFieldId::PredictiveEchoThreshold => &self.predictive_echo_threshold,
            NumericFieldId::MonitorRefreshInterval => &self.monitor_refresh_interval_secs,
        }
    }

    fn field_mut(&mut self, field: NumericFieldId) -> &mut NumericField {
        match field {
            NumericFieldId::ReconnectMaxAttempts => &mut self.reconnect_max_attempts,
            NumericFieldId::PredictiveEchoThreshold => &mut self.predictive_echo_threshold,
            NumericFieldId::MonitorRefreshInterval => &mut self.monitor_refresh_interval_secs,
        }
    }
}

impl NumericField {
    /// Creates the field showing the saved value.
    fn new(
        field: NumericFieldId,
        values: &ConnectionValues,
        window: &mut Window,
        cx: &mut Context<ConnectionSetting>,
    ) -> Self {
        let saved = field.saved(values);
        let input = cx.new(|cx| InputState::new(window, cx));
        write_text(&input, saved.to_string(), window, cx);
        Self {
            input,
            synced: saved,
        }
    }
}

/// Whether an input event asks the field to commit its draft.
pub(super) fn commits(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
}

/// Replaces a field's text without moving focus or saving.
pub(super) fn write_text(
    input: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<ConnectionSetting>,
) {
    input.update(cx, |state, cx| state.set_value(value, window, cx));
}
