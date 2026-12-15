//! Catalogue keys for the startup error page and the warnings it lists.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    TITLE => "startupError.title",
    DATABASE_DESC => "startupError.databaseDesc",
    CONFIG_DIR_DESC => "startupError.configDirDesc",
    RUNTIME_DESC => "startupError.runtimeDesc",
    SINGLE_INSTANCE_DESC => "startupError.singleInstanceDesc",
    OTHER_CLIENT_RUNNING_DESC => "startupError.otherClientRunningDesc",
    DATA_DIR => "startupError.dataDir",
    LOG_DIR => "startupError.logDir",
    OPEN_DATA_DIR => "startupError.openDataDir",
    RETRY => "startupError.retry",
    QUIT => "startupError.quit",
    WARNING_TITLE => "startupError.warningTitle",
    WARNING_DISMISS => "startupError.warningDismiss",
    WARNINGS_SUMMARY => "startupError.warningsSummary",
    TRANSITION_SKIPPED_WARNING => "startupError.transitionSkippedWarning",
}
