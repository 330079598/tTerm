//! The Logging page's saved values, its format choices, and the parsing and
//! validation its text fields share.
//!
//! The page never re-implements what the log manager accepts: the ranges and
//! folders below come from the same constants the manager enforces, so a value
//! the page accepts is one the file and the manager accept too.

use tterm_core::config::AppConfig;
use tterm_core::config::limits::TERMINAL_LOG_MAX_RETENTION_DAYS;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::session_log::library::MAX_FOLDER_DEPTH;

/// The smallest log file size the manager accepts, in MiB.
pub(crate) const MIN_FILE_SIZE_MB: u32 = 1;
/// The largest log file size the manager accepts, in MiB.
pub(crate) const MAX_FILE_SIZE_MB: u32 = 1024;
/// The folders below the log directory a name template may use; the same bound
/// the log manager enforces when it writes a file.
pub(crate) const MAX_LOG_FOLDERS: usize = MAX_FOLDER_DEPTH;
/// The longest name template the manager accepts, in characters.
pub(crate) const MAX_NAME_TEMPLATE_CHARS: usize = 180;
/// The oldest a log may be before cleanup deletes it, in days.
pub(crate) const MAX_RETENTION_DAYS: u32 = TERMINAL_LOG_MAX_RETENTION_DAYS;

/// The saved Logging choices the page renders, read once per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LoggingValues {
    pub(crate) enabled: bool,
    pub(crate) directory: String,
    pub(crate) format: LogFormat,
    pub(crate) name_template: String,
    pub(crate) max_file_size_mb: u32,
    pub(crate) compress: bool,
    pub(crate) plain_timestamps: bool,
    pub(crate) record_input: bool,
    pub(crate) retention_days: u32,
    pub(crate) max_total_mb: u32,
}

impl From<&AppConfig> for LoggingValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            enabled: config.terminal_log_enabled,
            directory: config.terminal_log_directory.clone(),
            format: LogFormat::parse(&config.terminal_log_format),
            name_template: config.terminal_log_name_template.clone(),
            max_file_size_mb: config.terminal_log_max_file_size_mb,
            compress: config.terminal_log_compress,
            plain_timestamps: config.terminal_log_plain_timestamps,
            record_input: config.terminal_log_record_input,
            retention_days: config.terminal_log_retention_days,
            max_total_mb: config.terminal_log_max_total_mb,
        }
    }
}

/// Which files a logged session writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LogFormat {
    /// Every byte with its timing, for exact replay.
    Raw,
    /// Each line as it finally appeared on screen.
    Plain,
    /// Both files for one session.
    Both,
}

impl LogFormat {
    /// Every format, in the order the page offers them.
    pub(crate) const ALL: [LogFormat; 3] = [LogFormat::Raw, LogFormat::Plain, LogFormat::Both];

    /// The format a stored value means; an unknown value falls back to the
    /// default the reference page shows an active choice for.
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "plain" => Self::Plain,
            "both" => Self::Both,
            _ => Self::Raw,
        }
    }

    /// The value the edit stores, which is also the value in the config file.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Plain => "plain",
            Self::Both => "both",
        }
    }

    /// The label the choice button shows.
    pub(crate) fn label_key(self) -> TranslationKey {
        match self {
            Self::Raw => keys::logging_settings::FORMATS_RAW,
            Self::Plain => keys::logging_settings::FORMATS_PLAIN,
            Self::Both => keys::logging_settings::FORMATS_BOTH,
        }
    }
}

/// Why a name template cannot be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TemplateError {
    /// The template is blank.
    Required,
    /// The template is longer than [`MAX_NAME_TEMPLATE_CHARS`].
    TooLong,
    /// The template names more folders than [`MAX_LOG_FOLDERS`].
    TooDeep,
}

impl TemplateError {
    /// The message the field shows under its input.
    pub(crate) fn key(self) -> TranslationKey {
        match self {
            Self::Required => keys::logging_settings::NAME_REQUIRED,
            Self::TooLong => keys::logging_settings::NAME_TOO_LONG,
            Self::TooDeep => keys::logging_settings::NAME_TOO_DEEP,
        }
    }
}

/// Why a template cannot be saved, or `None` when the manager can use it.
pub(crate) fn template_error(template: &str) -> Option<TemplateError> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Some(TemplateError::Required);
    }
    if trimmed.chars().count() > MAX_NAME_TEMPLATE_CHARS {
        return Some(TemplateError::TooLong);
    }
    if template_parts(trimmed).len() > MAX_LOG_FOLDERS + 1 {
        return Some(TemplateError::TooDeep);
    }
    None
}

/// The template's folders and file name; `/` and `\` both separate them and
/// empty parts are dropped, as the log manager does when it writes a file.
pub(crate) fn template_parts(template: &str) -> Vec<&str> {
    template
        .split(['/', '\\'])
        .filter(|part| !part.trim().is_empty())
        .collect()
}

/// The tokens a template may use and what the reference page shows for each.
const TEMPLATE_VALUES: [(&str, &str); 12] = [
    ("{profile}", "production"),
    ("{host}", "10.0.0.8"),
    ("{port}", "22"),
    ("{username}", "root"),
    ("{type}", "ssh"),
    ("{year}", "2026"),
    ("{month}", "07"),
    ("{day}", "29"),
    ("{date}", "20260729"),
    ("{time}", "153012"),
    ("{yyyyMMdd-HHmmss}", "20260729-153012"),
    ("{sessionId}", "a83f"),
];

/// What a session's file would be called, with every token filled in, so the
/// template's effect is visible while it is typed.
pub(crate) fn template_example(template: &str) -> String {
    let joined = template_parts(template).join("/");
    TEMPLATE_VALUES
        .iter()
        .fold(joined, |value, (token, filled)| {
            value.replace(token, filled)
        })
}

/// A whole number from `0` to `max`, or `None` when the field holds anything
/// else.
pub(crate) fn parse_whole_number(value: &str, max: u32) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|number| *number <= max)
}

/// A log file size from [`MIN_FILE_SIZE_MB`] to [`MAX_FILE_SIZE_MB`], or
/// `None` when the field holds anything else.
pub(crate) fn parse_file_size(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|size| (MIN_FILE_SIZE_MB..=MAX_FILE_SIZE_MB).contains(size))
}

/// A byte count in the units the reference page prints.
pub(crate) fn format_log_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut index = 0;
    let mut value = bytes as f64;
    while value >= 1024.0 && index + 1 < UNITS.len() {
        value /= 1024.0;
        index += 1;
    }
    if value >= 10.0 || index == 0 {
        format!("{value:.0} {}", UNITS[index])
    } else {
        format!("{value:.1} {}", UNITS[index])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_values_mirror_the_configuration() {
        let config = AppConfig {
            terminal_log_enabled: true,
            terminal_log_directory: "D:\\logs".to_string(),
            terminal_log_format: "both".to_string(),
            terminal_log_name_template: "{host}/{date}".to_string(),
            terminal_log_max_file_size_mb: 64,
            terminal_log_compress: true,
            terminal_log_plain_timestamps: false,
            terminal_log_record_input: true,
            terminal_log_retention_days: 7,
            terminal_log_max_total_mb: 1_024,
            ..AppConfig::default()
        };

        let values = LoggingValues::from(&config);

        assert!(values.enabled);
        assert_eq!(values.directory, "D:\\logs");
        assert_eq!(values.format, LogFormat::Both);
        assert_eq!(values.name_template, "{host}/{date}");
        assert_eq!(values.max_file_size_mb, 64);
        assert!(values.compress);
        assert!(!values.plain_timestamps);
        assert!(values.record_input);
        assert_eq!(values.retention_days, 7);
        assert_eq!(values.max_total_mb, 1_024);
    }

    #[test]
    fn every_format_round_trips_through_its_stored_value() {
        for format in LogFormat::ALL {
            assert_eq!(LogFormat::parse(format.as_str()), format);
        }
        assert_eq!(LogFormat::parse("asciinema"), LogFormat::Raw);
        assert_eq!(LogFormat::parse(""), LogFormat::Raw);
    }

    #[test]
    fn a_template_is_refused_when_the_manager_cannot_use_it() {
        assert_eq!(template_error("   "), Some(TemplateError::Required));
        assert_eq!(template_error(""), Some(TemplateError::Required));
        assert_eq!(template_error("{host}/{date}"), None);
        assert_eq!(
            template_error(&"a".repeat(MAX_NAME_TEMPLATE_CHARS)),
            None,
            "a template of exactly the limit is accepted"
        );
        assert_eq!(
            template_error(&"a".repeat(MAX_NAME_TEMPLATE_CHARS + 1)),
            Some(TemplateError::TooLong)
        );
        assert_eq!(template_error("a/b/c/d/e/f"), None);
        assert_eq!(
            template_error("a/b/c/d/e/f/g"),
            Some(TemplateError::TooDeep)
        );
    }

    #[test]
    fn both_separators_split_a_template() {
        assert_eq!(template_parts("{year}/{month}"), vec!["{year}", "{month}"]);
        assert_eq!(
            template_parts("{year}\\\\{month}"),
            vec!["{year}", "{month}"]
        );
        assert_eq!(
            template_parts("/{host}//{date}/"),
            vec!["{host}", "{date}"],
            "empty parts are dropped"
        );
    }

    #[test]
    fn the_example_fills_every_token() {
        assert_eq!(template_example("{profile}/{date}"), "production/20260729");
        assert_eq!(
            template_example("{host}:{port}-{username}-{type}"),
            "10.0.0.8:22-root-ssh"
        );
        assert_eq!(
            template_example("{yyyyMMdd-HHmmss}/{sessionId}"),
            "20260729-153012/a83f"
        );
        assert_eq!(
            template_example("{year}/{month}/{day}/{time}"),
            "2026/07/29/153012"
        );
        assert_eq!(template_example("untokened"), "untokened");
    }

    #[test]
    fn a_whole_number_field_keeps_only_values_in_range() {
        assert_eq!(parse_whole_number("0", 10), Some(0));
        assert_eq!(parse_whole_number(" 10 ", 10), Some(10));
        assert_eq!(parse_whole_number("11", 10), None);
        assert_eq!(parse_whole_number("-1", 10), None);
        assert_eq!(parse_whole_number("1.5", 10), None);
        assert_eq!(parse_whole_number("", 10), None);
        assert_eq!(parse_whole_number("many", 10), None);
    }

    #[test]
    fn a_file_size_field_accepts_the_manager_range_only() {
        assert_eq!(parse_file_size("1"), Some(MIN_FILE_SIZE_MB));
        assert_eq!(parse_file_size("1024"), Some(MAX_FILE_SIZE_MB));
        assert_eq!(parse_file_size("0"), None);
        assert_eq!(parse_file_size("1025"), None);
        assert_eq!(parse_file_size(" 64 "), Some(64));
        assert_eq!(parse_file_size("64 MiB"), None);
    }

    #[test]
    fn the_stored_size_reads_in_the_reference_units() {
        assert_eq!(format_log_size(0), "0 B");
        assert_eq!(format_log_size(512), "512 B");
        assert_eq!(format_log_size(2_048), "2.0 KiB");
        assert_eq!(format_log_size(15 * 1024 * 1024), "15 MiB");
        assert_eq!(format_log_size(1536 * 1024), "1.5 MiB");
        assert_eq!(format_log_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
    }
}
