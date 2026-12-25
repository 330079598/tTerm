//! What a committed text field does: refuse a draft the log manager cannot
//! use, rewrite a draft that normalizes to the saved value, or save a changed
//! one.
//!
//! The decision is pure so it can be tested without a window: the page only
//! translates the refusal and hands the edit to the shared save path.

use tterm_core::config::limits::TERMINAL_LOG_MAX_TOTAL_MB;
use tterm_core::config::logging_file::LoggingSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;

use super::fields::LoggingField;
use super::values::{MAX_RETENTION_DAYS, parse_file_size, parse_whole_number, template_error};

/// What one text field does with its draft when it is committed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Commit {
    /// The manager cannot use the draft; the field keeps its text and shows
    /// this message instead of saving.
    Refused(TranslationKey),
    /// The draft normalizes to the saved value, so only the text is rewritten.
    Unchanged(String),
    /// The normalized text and the edit that stores it.
    Save {
        text: String,
        edit: LoggingSettingsEdit,
    },
}

/// Decides what a field commit does, without touching the page.
///
/// The normalized text is what the field shows afterwards, so a trimmed
/// template or a clamped number never leaves the old draft behind.
pub(super) fn commit_for(field: LoggingField, draft: &str, saved: &str) -> Commit {
    match field {
        LoggingField::NameTemplate => {
            let trimmed = draft.trim();
            if let Some(error) = template_error(trimmed) {
                return Commit::Refused(error.key());
            }
            let text = trimmed.to_string();
            if text == saved {
                Commit::Unchanged(text)
            } else {
                Commit::Save {
                    edit: LoggingSettingsEdit {
                        terminal_log_name_template: Some(text.clone()),
                        ..LoggingSettingsEdit::default()
                    },
                    text,
                }
            }
        }
        LoggingField::MaxFileSize => match parse_file_size(draft) {
            Some(size) => number_commit(
                size.to_string(),
                saved,
                LoggingSettingsEdit {
                    terminal_log_max_file_size_mb: Some(size),
                    ..LoggingSettingsEdit::default()
                },
            ),
            None => Commit::Refused(keys::logging_settings::SIZE_RANGE),
        },
        LoggingField::RetentionDays => match parse_whole_number(draft, MAX_RETENTION_DAYS) {
            Some(days) => number_commit(
                days.to_string(),
                saved,
                LoggingSettingsEdit {
                    terminal_log_retention_days: Some(days),
                    ..LoggingSettingsEdit::default()
                },
            ),
            None => Commit::Refused(keys::logging_settings::RETENTION_DAYS_RANGE),
        },
        LoggingField::MaxTotalMb => match parse_whole_number(draft, TERMINAL_LOG_MAX_TOTAL_MB) {
            Some(total) => number_commit(
                total.to_string(),
                saved,
                LoggingSettingsEdit {
                    terminal_log_max_total_mb: Some(total),
                    ..LoggingSettingsEdit::default()
                },
            ),
            None => Commit::Refused(keys::logging_settings::MAX_TOTAL_SIZE_RANGE),
        },
    }
}

/// A parsed number commits only when it differs from the saved one.
fn number_commit(text: String, saved: &str, edit: LoggingSettingsEdit) -> Commit {
    if text == saved {
        Commit::Unchanged(text)
    } else {
        Commit::Save { text, edit }
    }
}

#[cfg(test)]
mod tests {
    use super::super::values::MAX_FILE_SIZE_MB;
    use super::*;

    fn saved_edit(field: LoggingField, draft: &str, saved: &str) -> Option<LoggingSettingsEdit> {
        match commit_for(field, draft, saved) {
            Commit::Save { edit, .. } => Some(edit),
            _ => None,
        }
    }

    #[test]
    fn a_trimmed_template_is_saved_as_typed() {
        let edit = saved_edit(LoggingField::NameTemplate, "  {host}/{date}  ", "{host}")
            .expect("the changed template saves");
        assert_eq!(
            edit.terminal_log_name_template.as_deref(),
            Some("{host}/{date}")
        );
    }

    #[test]
    fn a_template_that_normalizes_to_the_saved_one_skips_the_write() {
        assert_eq!(
            commit_for(LoggingField::NameTemplate, " {host} ", "{host}"),
            Commit::Unchanged("{host}".to_string())
        );
    }

    #[test]
    fn a_template_the_manager_refuses_keeps_its_draft() {
        assert_eq!(
            commit_for(LoggingField::NameTemplate, "   ", ""),
            Commit::Refused(keys::logging_settings::NAME_REQUIRED)
        );
        assert_eq!(
            commit_for(LoggingField::NameTemplate, "a/b/c/d/e/f/g", ""),
            Commit::Refused(keys::logging_settings::NAME_TOO_DEEP)
        );
    }

    #[test]
    fn a_file_size_outside_the_manager_range_is_refused() {
        assert_eq!(
            commit_for(LoggingField::MaxFileSize, "0", "64"),
            Commit::Refused(keys::logging_settings::SIZE_RANGE)
        );
        assert_eq!(
            commit_for(LoggingField::MaxFileSize, "64 MiB", "64"),
            Commit::Refused(keys::logging_settings::SIZE_RANGE)
        );
        let edit =
            saved_edit(LoggingField::MaxFileSize, " 128 ", "64").expect("a size in range saves");
        assert_eq!(edit.terminal_log_max_file_size_mb, Some(128));
        assert_eq!(
            commit_for(
                LoggingField::MaxFileSize,
                &MAX_FILE_SIZE_MB.to_string(),
                &MAX_FILE_SIZE_MB.to_string()
            ),
            Commit::Unchanged(MAX_FILE_SIZE_MB.to_string())
        );
    }

    #[test]
    fn a_whole_number_field_refuses_more_than_its_bound() {
        assert_eq!(
            commit_for(LoggingField::RetentionDays, "3651", "0"),
            Commit::Refused(keys::logging_settings::RETENTION_DAYS_RANGE)
        );
        assert_eq!(
            commit_for(LoggingField::MaxTotalMb, "many", "0"),
            Commit::Refused(keys::logging_settings::MAX_TOTAL_SIZE_RANGE)
        );
        let edit =
            saved_edit(LoggingField::RetentionDays, "30", "0").expect("a retention in range saves");
        assert_eq!(edit.terminal_log_retention_days, Some(30));
    }
}
