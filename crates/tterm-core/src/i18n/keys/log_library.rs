//! Catalogue keys for the session log library: the list, the text view and the
//! rows that open it.
//!
//! The messages live under `terminalLogs`, the namespace the WebView's Logs panel already
//! uses, so both clients say the same things. The row that opens the library
//! comes from the tab menu's own namespace.

use super::super::translate::TranslationKey;

translation_keys! {
    // The library and the entry that opens it.
    TITLE => "terminalLogs.title",
    DESCRIPTION => "terminalLogs.description",
    VIEW_LOGS => "contextMenu.viewLogs",
    // The list's filter, states and rows.
    REFRESH => "terminalLogs.refresh",
    FILTER => "terminalLogs.filter",
    EMPTY => "terminalLogs.empty",
    NO_MATCH => "terminalLogs.noMatch",
    NO_LOGS_FOR_TAB => "terminalLogs.noLogsForTab",
    RECORDING => "terminalLogs.recording",
    LOCAL => "terminalLogs.local",
    UNKNOWN_TIME => "terminalLogs.unknownTime",
    // Selecting rows and deleting several sessions at once.
    SELECT => "terminalLogs.select",
    SELECT_ALL => "terminalLogs.selectAll",
    SELECTED_COUNT => "terminalLogs.selectedCount",
    DELETE_SELECTED => "terminalLogs.deleteSelected",
    DELETE_MANY_TITLE => "terminalLogs.deleteManyTitle",
    DELETE_MANY_DESCRIPTION => "terminalLogs.deleteManyDescription",
    DELETED_MANY => "terminalLogs.deletedMany",
    DELETE_MANY_PARTIAL => "terminalLogs.deleteManyPartial",
    // Searching the log content.
    SEARCH_CONTENT => "terminalLogs.searchContent",
    SEARCHING_CONTENT => "terminalLogs.searchingContent",
    // Choosing how the selected session is shown.
    VIEW => "terminalLogs.view",
    VIEW_REPLAY => "terminalLogs.views.replay",
    VIEW_TEXT => "terminalLogs.views.text",
    // The replay: what it says when there is nothing to play, its transport
    // and the font it draws at.
    REPLAY_MISSING => "terminalLogs.replayMissing",
    PLAY => "terminalLogs.play",
    PAUSE => "terminalLogs.pause",
    RESTART => "terminalLogs.restart",
    SKIP_TO_END => "terminalLogs.skipToEnd",
    POSITION => "terminalLogs.position",
    SPEED => "terminalLogs.speed",
    SKIP_IDLE => "terminalLogs.skipIdle",
    SKIP_IDLE_DESC => "terminalLogs.skipIdleDesc",
    FIT_PANEL => "terminalLogs.fitPanel",
    FIT_PANEL_DESC => "terminalLogs.fitPanelDesc",
    FONT_SIZE => "terminalLogs.fontSize",
    FONT_SMALLER => "terminalLogs.fontSmaller",
    FONT_LARGER => "terminalLogs.fontLarger",
    // The text view.
    SELECT_SESSION => "terminalLogs.selectSession",
    TEXT_MISSING => "terminalLogs.textMissing",
    LOADING => "terminalLogs.loading",
    TEXT_TRUNCATED => "terminalLogs.textTruncated",
    COPY_SCREEN => "terminalLogs.copyScreen",
    SCREEN_COPIED => "terminalLogs.screenCopied",
    // Exporting and revealing the files.
    EXPORT_CAST => "terminalLogs.exportCast",
    EXPORT_TEXT => "terminalLogs.exportText",
    EXPORTING => "terminalLogs.exporting",
    REDACT_SECRETS => "terminalLogs.redactSecrets",
    EXPORTED => "terminalLogs.exported",
    EXPORT_FAILED => "terminalLogs.exportFailed",
    REVEAL => "terminalLogs.reveal",
    REVEAL_FAILED => "terminalLogs.revealFailed",
    // Deleting one session.
    DELETE_TITLE => "terminalLogs.deleteTitle",
    DELETE_DESCRIPTION => "terminalLogs.deleteDescription",
    DELETE_FAILED => "terminalLogs.deleteFailed",
    DELETE_RECORDING => "terminalLogs.deleteRecording",
    // The shared actions a dialog and a row borrow.
    DELETE => "common.delete",
    RETRY => "common.retry",
    CANCEL => "common.cancel",
    CLOSE => "common.close",
}
