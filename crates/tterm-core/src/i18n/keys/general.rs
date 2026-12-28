//! Catalogue keys for the General settings page: the language, the SFTP
//! preferences, the startup restore switches and the close behavior.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The category heading and the page's sidebar entry.
    CATEGORIES_APPLICATION => "settings.categories.application",
    SIDEBAR => "settings.general",
    // The interface language.
    LANGUAGE_TITLE => "language.title",
    LANGUAGE_DESCRIPTION => "language.description",
    LANGUAGE_EN => "language.en",
    LANGUAGE_ZH => "language.zh",
    // The SFTP drawer's defaults.
    SFTP_TITLE => "settings.sftp",
    SFTP_DESC => "settings.sftpDesc",
    SFTP_START_DIRECTORY => "settings.sftpStartDirectory",
    SFTP_START_DIRECTORY_DESC => "settings.sftpStartDirectoryDesc",
    SFTP_START_HOME => "sftp.startDirectory.home",
    SFTP_START_LAST => "sftp.startDirectory.last",
    SFTP_START_TERMINAL => "sftp.startDirectory.terminal",
    SFTP_PASTE_UPLOAD => "settings.sftpPasteUpload",
    SFTP_PASTE_UPLOAD_DESC => "settings.sftpPasteUploadDesc",
    SFTP_EXTERNAL_UPLOAD => "settings.sftpExternalUpload",
    SFTP_EXTERNAL_UPLOAD_DESC => "settings.sftpExternalUploadDesc",
    SFTP_EXTERNAL_UPLOAD_ASK => "settings.sftpExternalUploadAsk",
    SFTP_EXTERNAL_UPLOAD_AUTO => "settings.sftpExternalUploadAuto",
    // The transfer channels and the per-direction bandwidth caps.
    SFTP_TRANSFER_PARALLELISM => "settings.sftpTransferParallelism",
    SFTP_TRANSFER_PARALLELISM_DESC => "settings.sftpTransferParallelismDesc",
    SFTP_MAX_CONCURRENT_TRANSFERS => "settings.sftpMaxConcurrentTransfers",
    SFTP_MAX_CONCURRENT_TRANSFERS_DESC => "settings.sftpMaxConcurrentTransfersDesc",
    SFTP_UPLOAD_LIMIT => "settings.sftpUploadLimit",
    SFTP_UPLOAD_LIMIT_DESC => "settings.sftpUploadLimitDesc",
    SFTP_DOWNLOAD_LIMIT => "settings.sftpDownloadLimit",
    SFTP_DOWNLOAD_LIMIT_DESC => "settings.sftpDownloadLimitDesc",
    SFTP_DELETE_COMMAND_THRESHOLD => "settings.sftpDeleteCommandThreshold",
    SFTP_DELETE_COMMAND_THRESHOLD_DESC => "settings.sftpDeleteCommandThresholdDesc",
    SFTP_BANDWIDTH_UNIT => "settings.sftpBandwidthUnit",
    // The program that opens a remote file for external editing.
    SFTP_EXTERNAL_EDITOR => "settings.sftpExternalEditor",
    SFTP_EXTERNAL_EDITOR_DESC => "settings.sftpExternalEditorDesc",
    SFTP_EXTERNAL_EDITOR_PLACEHOLDER => "settings.sftpExternalEditorPlaceholder",
    SFTP_EXTERNAL_EDITOR_CHOOSE => "settings.sftpExternalEditorChoose",
    SFTP_EXTERNAL_EDITOR_CLEAR => "settings.sftpExternalEditorClear",
    // The ZMODEM auto-detection switch and its download directory.
    ZMODEM_TITLE => "settings.zmodem",
    ZMODEM_DESC => "settings.zmodemDesc",
    ZMODEM_AUTO_DETECT => "settings.zmodemAutoDetect",
    ZMODEM_AUTO_DETECT_DESC => "settings.zmodemAutoDetectDesc",
    ZMODEM_DOWNLOAD_DIRECTORY => "settings.zmodemDownloadDirectory",
    ZMODEM_DOWNLOAD_DIRECTORY_DESC => "settings.zmodemDownloadDirectoryDesc",
    ZMODEM_DOWNLOAD_DIRECTORY_PLACEHOLDER => "settings.zmodemDownloadDirectoryPlaceholder",
    ZMODEM_DOWNLOAD_DIRECTORY_CLEAR => "settings.zmodemDownloadDirectoryClear",
    // What a hidden window does to its sessions, and the restart it needs.
    BACKGROUND_THROTTLING => "settings.backgroundThrottling",
    BACKGROUND_THROTTLING_DESC => "settings.backgroundThrottlingDesc",
    BACKGROUND_THROTTLING_THROTTLE => "settings.backgroundThrottlingThrottle",
    BACKGROUND_THROTTLING_DISABLED => "settings.backgroundThrottlingDisabled",
    BACKGROUND_THROTTLING_SUSPEND => "settings.backgroundThrottlingSuspend",
    RESTART_NOW => "settings.restartNow",
    // The button that opens the folder picker for a terminal's log directory.
    TERMINAL_LOGGING_CHOOSE => "terminalLogging.choose",
    // What a restart restores.
    STARTUP_TITLE => "settings.startup",
    RESTORE_ALL_CONNECTIONS => "settings.restoreAllSessionConnections",
    RESTORE_ALL_CONNECTIONS_DESC => "settings.restoreAllSessionConnectionsDesc",
    RESTORE_TERMINAL_CONTENT => "settings.restoreTerminalContent",
    RESTORE_TERMINAL_CONTENT_DESC => "settings.restoreTerminalContentDesc",
    RESUME_AGENT_SESSIONS => "settings.resumeAgentSessions",
    RESUME_AGENT_SESSIONS_DESC => "settings.resumeAgentSessionsDesc",
    // What closing the window does, which is the page's background section.
    BACKGROUND_TITLE => "settings.background",
    CLOSE_BEHAVIOR => "settings.closeBehavior",
    CLOSE_BEHAVIOR_DESC => "settings.closeBehaviorDesc",
    CLOSE_BEHAVIOR_LINUX_NOTE => "settings.closeBehaviorLinuxNote",
    // Whether the tray icon animates while an agent works or waits.
    TRAY_AGENT_ANIMATION => "settings.trayAgentAnimation",
    TRAY_AGENT_ANIMATION_DESC => "settings.trayAgentAnimationDesc",
    CLOSE_BEHAVIOR_ASK => "settings.closeBehaviorAsk",
    CLOSE_BEHAVIOR_TRAY => "settings.closeBehaviorTray",
    CLOSE_BEHAVIOR_QUIT => "settings.closeBehaviorQuit",
}
