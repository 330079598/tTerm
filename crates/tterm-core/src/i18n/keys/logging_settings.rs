//! Catalogue keys for the Logging settings page: whether sessions are logged,
//! where the files go, how they are named and when they are cleaned up.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The page's sidebar entry and its heading.
    SIDEBAR => "terminalLogging.title",
    TITLE => "terminalLogging.title",
    DESCRIPTION => "terminalLogging.description",
    // The two switches that decide what is written at all.
    ENABLED => "terminalLogging.enabled",
    ENABLED_DESC => "terminalLogging.enabledDesc",
    RECORD_INPUT => "terminalLogging.recordInput",
    RECORD_INPUT_DESC => "terminalLogging.recordInputDesc",
    // The row that opens the saved-log library, where old sessions are read.
    BROWSE => "terminalLogging.browse",
    BROWSE_DESC => "terminalLogging.browseDesc",
    BROWSE_BUTTON => "terminalLogging.browseButton",
    // Enabling input recording asks first, because it writes secrets.
    RECORD_INPUT_CONFIRM_TITLE => "terminalLogging.recordInputConfirmTitle",
    RECORD_INPUT_CONFIRM_DESCRIPTION => "terminalLogging.recordInputConfirmDescription",
    RECORD_INPUT_CONFIRM => "terminalLogging.recordInputConfirm",
    // The notice that stays on the page, whichever way input recording is set.
    SECURITY_TITLE => "terminalLogging.securityTitle",
    SECURITY_DESCRIPTION => "terminalLogging.securityDescription",
    SECURITY_DESCRIPTION_INPUT => "terminalLogging.securityDescriptionInput",
    // Where and how the files are written.
    STORAGE => "terminalLogging.storage",
    DIRECTORY => "terminalLogging.directory",
    DIRECTORY_DESC => "terminalLogging.directoryDesc",
    CHOOSE => "terminalLogging.choose",
    OPEN_DIRECTORY => "terminalLogging.openDirectory",
    FORMAT => "terminalLogging.format",
    FORMAT_DESC => "terminalLogging.formatDesc",
    FORMATS_RAW => "terminalLogging.formats.raw",
    FORMATS_PLAIN => "terminalLogging.formats.plain",
    FORMATS_BOTH => "terminalLogging.formats.both",
    PLAIN_TIMESTAMPS => "terminalLogging.plainTimestamps",
    PLAIN_TIMESTAMPS_DESC => "terminalLogging.plainTimestampsDesc",
    NAME_TEMPLATE => "terminalLogging.nameTemplate",
    NAME_TEMPLATE_DESC => "terminalLogging.nameTemplateDesc",
    NAME_EXAMPLE => "terminalLogging.nameExample",
    NAME_REQUIRED => "terminalLogging.nameRequired",
    NAME_TOO_LONG => "terminalLogging.nameTooLong",
    NAME_TOO_DEEP => "terminalLogging.nameTooDeep",
    MAX_FILE_SIZE => "terminalLogging.maxFileSize",
    MAX_FILE_SIZE_DESC => "terminalLogging.maxFileSizeDesc",
    SIZE_RANGE => "terminalLogging.sizeRange",
    COMPRESS => "terminalLogging.compress",
    COMPRESS_DESC => "terminalLogging.compressDesc",
    // When old files are deleted.
    CLEANUP => "terminalLogging.cleanup",
    CLEANUP_DESC => "terminalLogging.cleanupDesc",
    RETENTION_DAYS => "terminalLogging.retentionDays",
    RETENTION_DAYS_DESC => "terminalLogging.retentionDaysDesc",
    RETENTION_DAYS_RANGE => "terminalLogging.retentionDaysRange",
    DAYS_UNIT => "terminalLogging.daysUnit",
    MAX_TOTAL_SIZE => "terminalLogging.maxTotalSize",
    MAX_TOTAL_SIZE_DESC => "terminalLogging.maxTotalSizeDesc",
    MAX_TOTAL_SIZE_RANGE => "terminalLogging.maxTotalSizeRange",
    // What the manager is doing right now.
    STATUS => "terminalLogging.status",
    STATE => "terminalLogging.state",
    RECORDING => "terminalLogging.recording",
    STOPPED => "terminalLogging.stopped",
    ACTIVE_SESSIONS => "terminalLogging.activeSessions",
    DISK_USAGE => "terminalLogging.diskUsage",
    RETRY => "terminalLogging.retry",
}
