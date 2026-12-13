//! Catalogue keys for session logging's tab rows, tab mark and failures.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    START => "contextMenu.startLogging",
    STOP => "contextMenu.stopLogging",
    TAB_RECORDING => "terminalLogging.tabRecording",
    START_FAILED => "terminalLogging.startFailed",
    STOP_FAILED => "terminalLogging.stopFailed",
    SESSION_FAILED => "terminalLogging.sessionLogFailed",
    WRITE_FAILED => "terminalLogging.writeFailed",
}
