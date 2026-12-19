//! Catalogue keys for the transfer manager panel and its title-bar button,
//! under `transfer` in the locale files.
//!
//! The plural keys carry no `_one`/`_other` suffix, as `SELECTION_COUNT` in
//! [`super::sftp`] does not; the catalogue matches their forms by base key.

use super::super::translate::TranslationKey;

translation_keys! {
    // The panel's own labels and the states a transfer can be in.
    TITLE => "transfer.title",
    ACTIVE => "transfer.active",
    HISTORY => "transfer.history",
    NO_TRANSFERS => "transfer.noTransfers",
    SIZE_UNKNOWN => "transfer.sizeUnknown",
    CANCEL => "transfer.cancel",
    PAUSE => "transfer.pause",
    RESUME => "transfer.resume",
    PAUSE_ALL => "transfer.pauseAll",
    RESUME_ALL => "transfer.resumeAll",
    PRIORITIZE => "transfer.prioritize",
    HIGH_PRIORITY => "transfer.highPriority",
    REMOVE => "transfer.remove",
    CLEAR_COMPLETED => "transfer.clearCompleted",
    PENDING => "transfer.pending",
    PAUSED => "transfer.paused",
    COMPLETED => "transfer.completed",
    FAILED => "transfer.failed",
    CANCELLED => "transfer.cancelled",
    RETRY => "transfer.retry",
    RESUMED => "transfer.resumed",
    SKIPPED => "transfer.skipped",
    RUNNING_ON_SERVER => "transfer.runningOnServer",
    // The short state labels a row appends to its name.
    COMPLETED_SHORT => "transfer.completedShort",
    PAUSED_SHORT => "transfer.pausedShort",
    FAILED_SHORT => "transfer.failedShort",
    CANCELLED_SHORT => "transfer.cancelledShort",
    SKIPPED_SHORT => "transfer.skippedShort",
    // Counted items, which are plural keys.
    ITEM_COUNT => "transfer.itemCount",
    FOLDER_ITEMS => "transfer.folderItems",
    // A folder row's disclosure control.
    COLLAPSE_FOLDER => "transfer.collapseFolder",
    EXPAND_FOLDER => "transfer.expandFolder",
    // Queue direction preference labels.
    PREF_BALANCED => "transfer.preference.balanced",
    PREF_UPLOAD_FIRST => "transfer.preference.uploadFirst",
    PREF_DOWNLOAD_FIRST => "transfer.preference.downloadFirst",
    // What a transfer moves.
    DIRECTION_UPLOAD => "transfer.direction.upload",
    DIRECTION_DOWNLOAD => "transfer.direction.download",
    DIRECTION_DELETE => "transfer.direction.delete",
    DIRECTION_COMPRESS => "transfer.direction.compress",
    DIRECTION_EXTRACT => "transfer.direction.extract",
    // Where a transfer is in its life.
    STATUS_PENDING => "transfer.status.pending",
    STATUS_TRANSFERRING => "transfer.status.transferring",
    STATUS_PAUSED => "transfer.status.paused",
    STATUS_COMPLETED => "transfer.status.completed",
    STATUS_FAILED => "transfer.status.failed",
    STATUS_CANCELLED => "transfer.status.cancelled",
    DIRECTION_STATUS => "transfer.directionStatus",
    // The title-bar button's tooltip, whose counts are plural keys.
    TRIGGER_ACTIVE => "transfer.trigger.active",
    TRIGGER_ACTIVE_WITH_PROGRESS => "transfer.trigger.activeWithProgress",
    TRIGGER_PAUSED => "transfer.trigger.paused",
    TRIGGER_FAILED => "transfer.trigger.failed",
    TRIGGER_IDLE => "transfer.trigger.idle",
}
