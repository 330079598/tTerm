//! Catalogue keys for the compose bar above a terminal: its input,
//! the target it sends to and the line-by-line run it reports.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.
//!
//! The keys that name a count are plural keys registered by their base name,
//! as `SELECTION_COUNT` in [`super::sftp`] is.

use super::super::translate::TranslationKey;

translation_keys! {
    // The bar itself.
    TITLE => "composer.title",
    PLACEHOLDER => "composer.placeholder",
    UNAVAILABLE => "composer.unavailable",
    KEYS_HINT => "composer.keysHint",
    PLACEHOLDER_BROADCAST => "composer.placeholderBroadcast",
    // Where the input goes.
    TARGET => "composer.target",
    TARGET_PANE => "composer.targetPane",
    TARGET_BROADCAST => "composer.targetBroadcast",
    // A broadcast run under the input.
    BROADCAST_RUNS_STARTED => "composer.broadcastRunsStarted",
    BROADCAST_RUNS_HINT => "composer.broadcastRunsHint",
    BROADCAST_RUNS_SKIPPED => "composer.broadcastRunsSkipped",
    BROADCAST_NONE_STARTED => "composer.broadcastNoneStarted",
    SEND => "composer.send",
    CLOSE => "composer.close",
    // Sending several lines one at a time.
    LINE_BY_LINE => "composer.lineByLine",
    LINE_BY_LINE_HINT => "composer.lineByLineHint",
    CONFIRM_SEND_TITLE => "composer.confirmSendTitle",
    CONFIRM_SEND_DESCRIPTION => "composer.confirmSendDescription",
    BROADCAST_RUN_CONFIRM_TITLE => "composer.broadcastRunConfirmTitle",
    BROADCAST_RUN_CONFIRM_DESCRIPTION => "composer.broadcastRunConfirmDescription",
    // Why line-by-line cannot start.
    UNMARKED_REMOTE => "composer.unmarkedRemote",
    UNMARKED_LOCAL => "composer.unmarkedLocal",
    SHELL_BUSY => "composer.shellBusy",
    // The run's own line.
    RUN_RUNNING => "composer.run.running",
    RUN_FAILED => "composer.run.failed",
    RUN_DONE => "composer.run.done",
    RUN_DONE_WITH_FAILURES => "composer.run.doneWithFailures",
    RUN_STOPPED => "composer.run.stopped",
    RUN_RETRY => "composer.run.retry",
    RUN_CONTINUE => "composer.run.continue",
    RUN_STOP => "composer.run.stop",
    RUN_DISMISS => "composer.run.dismiss",
}
