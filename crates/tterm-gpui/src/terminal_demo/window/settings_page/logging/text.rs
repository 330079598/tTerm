//! Catalogue text for the Logging page: one key, one template with named
//! arguments, and the refusal message a rejected field shows.
//!
//! Every string goes through the locale so a language switch repaints the page
//! with the catalogue's own wording; a key that is missing falls back to its
//! name and is logged, the way the other settings pages do it.

use gpui_kit::App;
use tterm_core::config::limits::TERMINAL_LOG_MAX_TOTAL_MB;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::session_log::library::MAX_FOLDER_DEPTH;

use super::LoggingSetting;
use super::fields::LoggingField;
use super::values::MAX_RETENTION_DAYS;

impl LoggingSetting {
    /// The catalogue text for one key in the current language.
    pub(super) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a logging label: {error}");
            key.as_str().to_string()
        })
    }

    /// One translated template with a single interpolated argument.
    pub(super) fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        let arguments = [(name, value)];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a logging template: {error}");
                key.as_str().to_string()
            })
    }

    /// The message a refused draft shows, with the field's bound filled in.
    pub(super) fn refusal_message(
        &self,
        cx: &App,
        field: LoggingField,
        key: TranslationKey,
    ) -> String {
        match field {
            LoggingField::NameTemplate if key == keys::logging_settings::NAME_TOO_DEEP => self
                .text_argument(
                    cx,
                    key,
                    "max",
                    ArgumentValue::Number(MAX_FOLDER_DEPTH as f64),
                ),
            LoggingField::RetentionDays => self.text_argument(
                cx,
                key,
                "max",
                ArgumentValue::Number(f64::from(MAX_RETENTION_DAYS)),
            ),
            LoggingField::MaxTotalMb => self.text_argument(
                cx,
                key,
                "max",
                ArgumentValue::Number(f64::from(TERMINAL_LOG_MAX_TOTAL_MB)),
            ),
            _ => self.text(cx, key),
        }
    }
}
