//! Catalogue keys for the Connection settings page and the session header
//! states it configures: reconnect progress, the shell integration fallback,
//! the jump-host notice, sudo autofill and a failed local shell.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The page itself and the bounds it prints next to its fields.
    SETTINGS_CONNECTION => "settings.connection",
    RECONNECT_MAX_ATTEMPTS_RANGE => "settings.reconnectMaxAttemptsRange",
    PREDICTIVE_ECHO_THRESHOLD_RANGE => "settings.predictiveEchoThresholdRange",
    SUDO_PROMPT_PATTERNS_SUMMARY_COUNT => "settings.sudoPromptPatternsSummaryCount",
    SUDO_PROMPT_PATTERNS_SHOW => "settings.sudoPromptPatternsShow",
    SUDO_PROMPT_PATTERNS_HIDE => "settings.sudoPromptPatternsHide",
    SUDO_PROMPT_PATTERNS_INVALID => "settings.sudoPromptPatternsInvalid",
    MONITOR_REFRESH_INTERVAL_RANGE => "settings.monitorRefreshIntervalRange",
    MONITOR_RESET_METRICS => "settings.monitorResetMetrics",
    MONITOR_METRIC_DRAG_LABEL => "settings.monitorMetricDragLabel",
    // The shell integration fallback and why it was not used.
    SHELL_INTEGRATION_FALLBACK => "sessionHeader.shellIntegrationFallback",
    SHELL_INTEGRATION_REASON_SHELL => "sessionHeader.shellIntegrationReasons.shell",
    SHELL_INTEGRATION_REASON_NO_REPLY => "sessionHeader.shellIntegrationReasons.noReply",
    SHELL_INTEGRATION_REASON_WRITE_FAILED => "sessionHeader.shellIntegrationReasons.writeFailed",
    SHELL_INTEGRATION_REASON_PATH => "sessionHeader.shellIntegrationReasons.path",
    SHELL_INTEGRATION_REASON_REJECTED => "sessionHeader.shellIntegrationReasons.rejected",
    SHELL_INTEGRATION_REASON_TIMED_OUT => "sessionHeader.shellIntegrationReasons.timedOut",
    SHELL_INTEGRATION_REASON_FAILED => "sessionHeader.shellIntegrationReasons.failed",
    SESSION_UNKNOWN_SHELL => "sessionHeader.unknownShell",
    // Reconnect progress.
    SESSION_RECONNECT_RETRY_STATUS => "sessionHeader.reconnectRetryStatus",
    SESSION_RECONNECT_EXHAUSTED => "sessionHeader.reconnectExhausted",
    SESSION_RECONNECT_RESTORED => "sessionHeader.reconnectRestored",
    // A serial port that dropped and is expected back.
    SERIAL_CONTROLS_WAITING => "serialControls.waiting",
    // The route a session through jump hosts takes while it connects.
    SESSION_JUMP_HOST_INDEXED => "sessionHeader.jumpHostIndexed",
    SESSION_JUMP_HOST_FALLBACK => "sessionHeader.jumpHostFallback",
    SESSION_RESOLVING_CREDENTIALS => "sessionHeader.resolvingCredentials",
    SESSION_JUMP_CONNECTING => "sessionHeader.jumpConnecting",
    SESSION_JUMP_HOST_KEY_CHECKING => "sessionHeader.jumpHostKeyChecking",
    SESSION_JUMP_AUTHENTICATING => "sessionHeader.jumpAuthenticating",
    SESSION_JUMP_CONNECTED => "sessionHeader.jumpConnected",
    SESSION_TUNNEL_OPENING => "sessionHeader.tunnelOpening",
    SESSION_TARGET_CONNECTING => "sessionHeader.targetConnecting",
    SESSION_TARGET_HOST_KEY_CHECKING => "sessionHeader.targetHostKeyChecking",
    SESSION_TARGET_AUTHENTICATING => "sessionHeader.targetAuthenticating",
    SESSION_CONNECTION_READY => "sessionHeader.connectionReady",
    // A local tab's header.
    SESSION_LOCAL_SHELL => "sessionHeader.localShell",
    SESSION_UNKNOWN_HOST => "sessionHeader.unknownHost",
    SESSION_PROTOCOL_LOCAL => "sessionHeader.protocolLocal",
    // The one-time route summary and the toast it copies through.
    JUMP_HOST_TOAST_TITLE => "jumpHostInfo.toastTitle",
    JUMP_HOST_TOAST_DESCRIPTION => "jumpHostInfo.toastDescription",
    JUMP_HOST_COPY_SUCCESS_TITLE => "jumpHostInfo.copySuccessTitle",
    JUMP_HOST_COPY_SUCCESS_DESCRIPTION => "jumpHostInfo.copySuccessDescription",
    JUMP_HOST_COPY_FAILED_TITLE => "jumpHostInfo.copyFailedTitle",
    JUMP_HOST_COPY_FAILED_DESCRIPTION => "jumpHostInfo.copyFailedDescription",
    // A local shell that would not start.
    LOCAL_SHELL_START_FAILED => "localShells.startFailed",
    LOCAL_SHELL_EDIT_THIS => "localShells.editThis",
    LOCAL_SHELL_EDIT_TITLE => "localShells.editTitle",
    LOCAL_SHELL_RETRY => "localShells.retry",
    LOCAL_SHELL_OPEN_DEFAULT => "localShells.openDefault",
    LOCAL_SHELL_OPEN_AUTO => "localShells.openAuto",
    LOCAL_SHELL_AUTO_DETAIL_WINDOWS => "localShells.autoDetailWindows",
    LOCAL_SHELL_AUTO_DETAIL_UNIX => "localShells.autoDetailUnix",
    LOCAL_SHELL_IS_DEFAULT => "localShells.isDefault",
    LOCAL_SHELL_MAKE_DEFAULT_SHELL => "localShells.makeDefaultShell",
    LOCAL_SHELL_SAVE_TO_LIST => "localShells.saveToList",
    LOCAL_SHELL_ADD_NEW => "localShells.addNew",
    LOCAL_SHELL_PROGRAMS => "localShells.programs",
    // Sudo autofill, which answers a prompt from a saved password.
    SUDO_AUTOFILL_PROMPT_FOR_USER => "sudoAutofill.promptForUser",
    SUDO_AUTOFILL_PROMPT_GENERIC => "sudoAutofill.promptGeneric",
    SUDO_AUTOFILL_SOURCE_SUDO => "sudoAutofill.sourceSudo",
    SUDO_AUTOFILL_SOURCE_LOGIN => "sudoAutofill.sourceLogin",
    SUDO_AUTOFILL_FILL => "sudoAutofill.fill",
    SUDO_AUTOFILL_DISMISS => "sudoAutofill.dismiss",
    SUDO_AUTOFILL_REJECTED_TITLE => "sudoAutofill.rejectedTitle",
    SUDO_AUTOFILL_REJECTED_DESCRIPTION => "sudoAutofill.rejectedDescription",
    SUDO_AUTOFILL_TAB_WAITING => "sudoAutofill.tabWaiting",
    SUDO_AUTOFILL_TAB_WAITING_CAPS_LOCK => "sudoAutofill.tabWaitingCapsLock",
    SUDO_AUTOFILL_CURSOR_WAITING => "sudoAutofill.cursorWaiting",
    SUDO_AUTOFILL_NOT_SENT_TITLE => "sudoAutofill.notSentTitle",
    SUDO_AUTOFILL_NOT_SENT_DESCRIPTION => "sudoAutofill.notSentDescription",
    // Caps Lock, which a password prompt warns about.
    COMMON_CAPS_LOCK_ON => "common.capsLockOn",
}
