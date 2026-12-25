//! The four text fields of the Logging page: the file name template, the file
//! size limit, the retention in days and the total size limit.
//!
//! Each field commits on Enter or blur instead of every keystroke, so typing
//! `180` into the template field never saves `1`. A draft the manager cannot
//! use keeps both the text and the message that says why, and nothing is
//! written; the saved text returns as soon as the field is committed again.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Entity, Window};

use super::LoggingSetting;
use super::values::LoggingValues;

/// The debug selectors of the fields and their messages.
pub(crate) const NAME_INPUT_ID: &str = "settings-logging-name-input";
pub(crate) const NAME_MESSAGE_ID: &str = "settings-logging-name-message";
pub(crate) const FILE_SIZE_INPUT_ID: &str = "settings-logging-file-size-input";
pub(crate) const FILE_SIZE_ERROR_ID: &str = "settings-logging-file-size-error";
pub(crate) const RETENTION_INPUT_ID: &str = "settings-logging-retention-input";
pub(crate) const RETENTION_ERROR_ID: &str = "settings-logging-retention-error";
pub(crate) const MAX_TOTAL_INPUT_ID: &str = "settings-logging-max-total-input";
pub(crate) const MAX_TOTAL_ERROR_ID: &str = "settings-logging-max-total-error";

/// One field the page commits on Enter or blur.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoggingField {
    /// The folders and file name of each session's log.
    NameTemplate,
    /// The size at which a log starts a new file, in MiB.
    MaxFileSize,
    /// How many days a log is kept, where `0` keeps it forever.
    RetentionDays,
    /// How many MiB all logs may take, where `0` is no limit.
    MaxTotalMb,
}

impl LoggingField {
    /// Every field, in the order the page renders them.
    pub(crate) const ALL: [LoggingField; 4] = [
        LoggingField::NameTemplate,
        LoggingField::MaxFileSize,
        LoggingField::RetentionDays,
        LoggingField::MaxTotalMb,
    ];

    /// The position of the field, which fixes its stored message.
    pub(crate) fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|field| *field == self)
            .unwrap_or_default()
    }

    /// The debug selector of the field's input.
    pub(crate) fn input_id(self) -> &'static str {
        match self {
            Self::NameTemplate => NAME_INPUT_ID,
            Self::MaxFileSize => FILE_SIZE_INPUT_ID,
            Self::RetentionDays => RETENTION_INPUT_ID,
            Self::MaxTotalMb => MAX_TOTAL_INPUT_ID,
        }
    }

    /// The debug selector of the message under the field, which reports the
    /// field's error instead of its saved value.
    pub(crate) fn error_id(self) -> &'static str {
        match self {
            Self::NameTemplate => NAME_MESSAGE_ID,
            Self::MaxFileSize => FILE_SIZE_ERROR_ID,
            Self::RetentionDays => RETENTION_ERROR_ID,
            Self::MaxTotalMb => MAX_TOTAL_ERROR_ID,
        }
    }

    /// The saved value the field shows.
    pub(crate) fn saved(self, values: &LoggingValues) -> String {
        match self {
            Self::NameTemplate => values.name_template.clone(),
            Self::MaxFileSize => values.max_file_size_mb.to_string(),
            Self::RetentionDays => values.retention_days.to_string(),
            Self::MaxTotalMb => values.max_total_mb.to_string(),
        }
    }
}

/// One text field and the saved value it last showed.
pub(super) struct LoggingInput {
    input: Entity<InputState>,
    /// The saved text the field last showed, so a save or another surface can
    /// be told from a draft the user is still typing.
    synced: String,
}

impl LoggingInput {
    /// Creates the field showing the saved value.
    fn new(
        field: LoggingField,
        values: &LoggingValues,
        window: &mut Window,
        cx: &mut Context<LoggingSetting>,
    ) -> Self {
        let saved = field.saved(values);
        let input = cx.new(|cx| InputState::new(window, cx));
        write_text(&input, saved.clone(), window, cx);
        Self {
            input,
            synced: saved,
        }
    }
}

/// The four fields the page commits.
pub(super) struct LoggingInputs {
    name_template: LoggingInput,
    max_file_size: LoggingInput,
    retention_days: LoggingInput,
    max_total_mb: LoggingInput,
}

impl LoggingInputs {
    /// Creates every field from the saved values.
    pub(super) fn new(
        values: &LoggingValues,
        window: &mut Window,
        cx: &mut Context<LoggingSetting>,
    ) -> Self {
        Self {
            name_template: LoggingInput::new(LoggingField::NameTemplate, values, window, cx),
            max_file_size: LoggingInput::new(LoggingField::MaxFileSize, values, window, cx),
            retention_days: LoggingInput::new(LoggingField::RetentionDays, values, window, cx),
            max_total_mb: LoggingInput::new(LoggingField::MaxTotalMb, values, window, cx),
        }
    }

    /// The input of one field.
    pub(super) fn input(&self, field: LoggingField) -> &Entity<InputState> {
        &self.field(field).input
    }

    /// Follows every saved value that changed since the last render.
    pub(super) fn sync(
        &mut self,
        values: &LoggingValues,
        window: &mut Window,
        cx: &mut Context<LoggingSetting>,
    ) {
        for field in LoggingField::ALL {
            let saved = field.saved(values);
            let editable = self.field_mut(field);
            if editable.synced == saved {
                continue;
            }
            editable.synced = saved.clone();
            write_text(&editable.input, saved, window, cx);
        }
    }

    fn field(&self, field: LoggingField) -> &LoggingInput {
        match field {
            LoggingField::NameTemplate => &self.name_template,
            LoggingField::MaxFileSize => &self.max_file_size,
            LoggingField::RetentionDays => &self.retention_days,
            LoggingField::MaxTotalMb => &self.max_total_mb,
        }
    }

    fn field_mut(&mut self, field: LoggingField) -> &mut LoggingInput {
        match field {
            LoggingField::NameTemplate => &mut self.name_template,
            LoggingField::MaxFileSize => &mut self.max_file_size,
            LoggingField::RetentionDays => &mut self.retention_days,
            LoggingField::MaxTotalMb => &mut self.max_total_mb,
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
    cx: &mut Context<LoggingSetting>,
) {
    input.update(cx, |state, cx| state.set_value(value, window, cx));
}
