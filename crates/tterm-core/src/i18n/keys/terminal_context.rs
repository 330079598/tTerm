//! Catalogue keys for the terminal's context menu and its save dialog.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists. The copy, paste and
//! link keys live in the registry itself.

use super::super::translate::TranslationKey;

translation_keys! {
    COPY_COMMAND_OUTPUT => "terminalContext.copyCommandOutput",
    COMMAND_OUTPUT_EMPTY => "terminalContext.commandOutputEmpty",
    SAVE_COMMAND => "terminalContext.saveCommand",
    FIND_COMMAND => "terminalContext.findCommand",
    RESET_TERMINAL => "terminalContext.resetTerminal",
    RESET_DONE_TITLE => "terminalContext.resetDoneTitle",
    RESET_DONE_DESCRIPTION => "terminalContext.resetDoneDescription",
    RESET_FAILED_TITLE => "terminalContext.resetFailedTitle",
    RESET_SHELL_INTEGRATION_HINT => "terminalContext.resetShellIntegrationHint",
    CLEAR_HISTORY => "terminalContext.clearHistory",
    COPY_FAILED_TITLE => "terminalContext.copyFailedTitle",
    COPY_FAILED_DESCRIPTION => "terminalContext.copyFailedDescription",
    SAVE_CONTENTS => "terminalContext.saveContents",
    PAUSE_KEYWORD_HIGHLIGHT => "terminalContext.pauseKeywordHighlight",
    RESUME_KEYWORD_HIGHLIGHT => "terminalContext.resumeKeywordHighlight",
    TEXT_FILES => "terminalContext.textFiles",
    CONTENTS_FILE_NAME => "terminalContext.contentsFileName",
    CONTENTS_SAVED => "terminalContext.contentsSaved",
    CONTENTS_SAVE_FAILED => "terminalContext.contentsSaveFailed",
    SHOW_COMPOSER => "terminalContext.showComposer",
    HIDE_COMPOSER => "terminalContext.hideComposer",
    ZMODEM_SEND => "terminalContext.zmodemSend",
    ZMODEM_RECEIVE => "terminalContext.zmodemReceive",
}
