//! Catalogue keys for the broadcast panel: its modes, the targets it lists,
//! its confirmations and the per-target write status.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.
//!
//! The keys that name a count are plural keys registered by their base name,
//! as `SELECTION_COUNT` in [`super::sftp`] is.

use super::super::translate::TranslationKey;
use crate::core::batch_write::PtyWriteStatus;

translation_keys! {
    // The panel and its modes.
    TITLE => "broadcast.title",
    SELECTED => "broadcast.selected",
    COMMAND_MODE => "broadcast.commandMode",
    LIVE_MODE => "broadcast.liveMode",
    LIVE_BADGE => "broadcast.liveBadge",
    // Picking the targets.
    SELECT_VISIBLE => "broadcast.selectVisible",
    SELECT_ALL => "broadcast.selectAll",
    CLEAR => "broadcast.clear",
    CLOSE => "broadcast.close",
    // Reconnecting the targets that dropped.
    RECONNECT_SELECTED => "broadcast.reconnectSelected",
    RECONNECT_ALL => "broadcast.reconnectAll",
    RECONNECT_CONFIRM_TITLE => "broadcast.reconnectConfirmTitle",
    RECONNECT_CONFIRM_DESCRIPTION => "broadcast.reconnectConfirmDescription",
    RECONNECT_CONFIRM_ACTION => "broadcast.reconnectConfirmAction",
    AUTO_RECONNECT_CONFIRM_TITLE => "broadcast.autoReconnectConfirmTitle",
    AUTO_RECONNECT_CONFIRM_DESCRIPTION => "broadcast.autoReconnectConfirmDescription",
    WAITING_FOR_CONNECTIONS => "broadcast.waitingForConnections",
    RECONNECT_FAILED_TITLE => "broadcast.reconnectFailedTitle",
    RECONNECT_TARGET_FAILED => "broadcast.reconnectTargetFailed",
    RECONNECT_TARGET_MISSING => "broadcast.reconnectTargetMissing",
    RECONNECT_TARGET_CHANGED => "broadcast.reconnectTargetChanged",
    TARGETS_CHANGED => "broadcast.targetsChanged",
    // The target list.
    NO_TERMINALS => "broadcast.noTerminals",
    LOCAL => "broadcast.local",
    CONNECTED => "broadcast.connected",
    CONNECTING => "broadcast.connecting",
    UNAVAILABLE => "broadcast.unavailable",
    // Command mode.
    COMMAND_PLACEHOLDER => "broadcast.commandPlaceholder",
    SEND => "broadcast.send",
    // Live mode.
    LIVE_SOURCE => "broadcast.liveSource",
    PRIMARY_INPUT => "broadcast.primaryInput",
    PRIMARY_INPUT_DESCRIPTION => "broadcast.primaryInputDescription",
    LIVE_READY_DESCRIPTION => "broadcast.liveReadyDescription",
    LIVE_ACTIVE => "broadcast.liveActive",
    LIVE_PAUSED => "broadcast.livePaused",
    PAUSE_LIVE => "broadcast.pauseLive",
    RESUME_LIVE => "broadcast.resumeLive",
    STOP_LIVE => "broadcast.stopLive",
    SOURCE_TERMINAL => "broadcast.sourceTerminal",
    LIVE_CONFIRM_TITLE => "broadcast.liveConfirmTitle",
    LIVE_CONFIRM_DESCRIPTION => "broadcast.liveConfirmDescription",
    START_LIVE => "broadcast.startLive",
    // The multiline confirmations.
    MULTILINE_PASTE_TITLE => "broadcast.multilinePasteTitle",
    MULTILINE_PASTE_DESCRIPTION => "broadcast.multilinePasteDescription",
    MULTILINE_COMMAND_TITLE => "broadcast.multilineCommandTitle",
    MULTILINE_COMMAND_DESCRIPTION => "broadcast.multilineCommandDescription",
    SEND_ANYWAY => "broadcast.sendAnyway",
    // What a send reports.
    SENT_TITLE => "broadcast.sentTitle",
    SEND_FAILED_TITLE => "broadcast.sendFailedTitle",
    SENT_DESCRIPTION => "broadcast.sentDescription",
    PARTIAL_FAILURE_TITLE => "broadcast.partialFailureTitle",
    PARTIAL_FAILURE_DESCRIPTION => "broadcast.partialFailureDescription",
    STOPPED_FOR_PROMPT_TITLE => "broadcast.stoppedForPromptTitle",
    STOPPED_FOR_PROMPT_DESCRIPTION => "broadcast.stoppedForPromptDescription",
    SOURCE_UNAVAILABLE_TITLE => "broadcast.sourceUnavailableTitle",
    SOURCE_UNAVAILABLE_DESCRIPTION => "broadcast.sourceUnavailableDescription",
    // What became of one target's write.
    STATUS_WRITTEN => "broadcast.status.written",
    STATUS_STALE => "broadcast.status.stale",
    STATUS_MISSING => "broadcast.status.missing",
    STATUS_RECONNECTING => "broadcast.status.reconnecting",
    STATUS_FAILED => "broadcast.status.failed",
}

/// The label for what became of one target's write.
pub fn write_status_key(status: PtyWriteStatus) -> TranslationKey {
    match status {
        PtyWriteStatus::Written => STATUS_WRITTEN,
        PtyWriteStatus::Stale => STATUS_STALE,
        PtyWriteStatus::Missing => STATUS_MISSING,
        PtyWriteStatus::Reconnecting => STATUS_RECONNECTING,
        PtyWriteStatus::Failed => STATUS_FAILED,
    }
}
