//! Searchable settings entries for each page of the settings sidebar.
//!
//! The arrays live in this submodule so the parent stays inside the file-size
//! limit; the public types, page list and lookup function stay there.

use super::SettingsSearchEntry;

/// The searchable settings of the `profile-groups` page, in display order.
pub(super) const PROFILE_GROUPS: &[SettingsSearchEntry] = &[SettingsSearchEntry {
    title: "profileGroups.title",
    description: Some("profileGroups.pageDescription"),
}];

/// The searchable settings of the `connection` page, in display order.
pub(super) const CONNECTION: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "settings.reconnect",
        description: Some("settings.reconnectDesc"),
    },
    SettingsSearchEntry {
        title: "settings.autoReconnect",
        description: Some("settings.autoReconnectDesc"),
    },
    SettingsSearchEntry {
        title: "settings.reconnectMaxAttempts",
        description: Some("settings.reconnectMaxAttemptsDesc"),
    },
    SettingsSearchEntry {
        title: "settings.typing",
        description: Some("settings.typingDesc"),
    },
    SettingsSearchEntry {
        title: "settings.predictiveEcho",
        description: Some("settings.predictiveEchoDesc"),
    },
    SettingsSearchEntry {
        title: "settings.predictiveEchoThreshold",
        description: Some("settings.predictiveEchoThresholdDesc"),
    },
    SettingsSearchEntry {
        title: "settings.shellIntegration",
        description: Some("settings.shellIntegrationDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sshShellIntegration",
        description: Some("settings.sshShellIntegrationDesc"),
    },
    SettingsSearchEntry {
        title: "settings.jumpHost",
        description: Some("settings.connectionDesc"),
    },
    SettingsSearchEntry {
        title: "settings.showJumpHostConnectionInfo",
        description: Some("settings.showJumpHostConnectionInfoDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sudoAutofill",
        description: Some("settings.sudoAutofillDesc"),
    },
    SettingsSearchEntry {
        title: "settings.passwordFeedback",
        description: Some("settings.passwordFeedbackDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sudoPromptPatterns",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.monitor",
        description: Some("settings.monitorDesc"),
    },
    SettingsSearchEntry {
        title: "settings.monitorRefreshInterval",
        description: Some("settings.monitorRefreshIntervalDesc"),
    },
    SettingsSearchEntry {
        title: "settings.monitorVisibleMetrics",
        description: Some("settings.monitorVisibleMetricsDesc"),
    },
];

/// The searchable settings of the `proxies` page, in display order.
pub(super) const PROXIES: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "proxies.title",
        description: Some("proxies.description"),
    },
    SettingsSearchEntry {
        title: "proxies.defaultTitle",
        description: None,
    },
];

/// The searchable settings of the `appearance` page, in display order.
pub(super) const APPEARANCE: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "theme.title",
        description: Some("theme.description"),
    },
    SettingsSearchEntry {
        title: "theme.followSystem",
        description: Some("theme.followSystemDesc"),
    },
    SettingsSearchEntry {
        title: "themeEditor.presetThemes",
        description: None,
    },
    SettingsSearchEntry {
        title: "themeEditor.customThemes",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.interface",
        description: Some("settings.interfaceScaleDesc"),
    },
    SettingsSearchEntry {
        title: "settings.interfaceScale",
        description: Some("settings.interfaceScaleRange"),
    },
    SettingsSearchEntry {
        title: "settings.uiStyle",
        description: Some("settings.uiStyleDesc"),
    },
    SettingsSearchEntry {
        title: "settings.uiIslandGap",
        description: Some("settings.uiIslandGapDesc"),
    },
    SettingsSearchEntry {
        title: "settings.window",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.windowBlur",
        description: Some("settings.windowBlurDesc"),
    },
    SettingsSearchEntry {
        title: "settings.windowBlurMaterial",
        description: Some("settings.windowBlurMaterialDesc"),
    },
    SettingsSearchEntry {
        title: "settings.windowBlurRadius",
        description: Some("settings.windowBlurRadiusDesc"),
    },
    SettingsSearchEntry {
        title: "settings.windowOpacity",
        description: Some("settings.windowOpacityDesc"),
    },
    SettingsSearchEntry {
        title: "settings.windowBlurCells",
        description: Some("settings.windowBlurCellsDesc"),
    },
    SettingsSearchEntry {
        title: "settings.tabWidth",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.tabWidthMode",
        description: Some("settings.tabWidthModeDesc"),
    },
    SettingsSearchEntry {
        title: "settings.tabStandardWidth",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.tabHoverTooltip",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.tabHoverTooltipShow",
        description: Some("settings.tabHoverTooltipShowDesc"),
    },
    SettingsSearchEntry {
        title: "settings.tabStyle",
        description: Some("settings.tabStyleDesc"),
    },
    SettingsSearchEntry {
        title: "settings.tabStyleMode",
        description: Some("settings.tabStyleModeDesc"),
    },
    SettingsSearchEntry {
        title: "settings.tabActiveIndicatorShow",
        description: Some("settings.tabActiveIndicatorShowDesc"),
    },
    SettingsSearchEntry {
        title: "settings.titlebarButtons",
        description: Some("settings.titlebarButtonsDesc"),
    },
    SettingsSearchEntry {
        title: "tabIcons.title",
        description: Some("tabIcons.description"),
    },
    SettingsSearchEntry {
        title: "tabIcons.show",
        description: Some("tabIcons.showDescription"),
    },
    SettingsSearchEntry {
        title: "tabIcons.agents",
        description: Some("tabIcons.agentsDescription"),
    },
    SettingsSearchEntry {
        title: "tabIcons.byShell",
        description: Some("tabIcons.byShellDescription"),
    },
    SettingsSearchEntry {
        title: "tabAgentIndicator.title",
        description: Some("tabAgentIndicator.description"),
    },
    SettingsSearchEntry {
        title: "tabAgentIndicator.working",
        description: Some("tabAgentIndicator.workingDescription"),
    },
    SettingsSearchEntry {
        title: "tabAgentIndicator.waiting",
        description: Some("tabAgentIndicator.waitingDescription"),
    },
    SettingsSearchEntry {
        title: "settings.panes",
        description: Some("settings.panesDesc"),
    },
    SettingsSearchEntry {
        title: "settings.paneHeaders",
        description: Some("settings.paneHeadersDesc"),
    },
    SettingsSearchEntry {
        title: "settings.dimInactivePanes",
        description: Some("settings.dimInactivePanesDesc"),
    },
    SettingsSearchEntry {
        title: "layoutTemplates.saved",
        description: Some("settings.layoutTemplatesDesc"),
    },
];

/// The searchable settings of the `terminal` page, in display order.
pub(super) const TERMINAL: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "fontSettings.textRendering",
        description: Some("fontSettings.textRenderingDesc"),
    },
    SettingsSearchEntry {
        title: "fontSettings.fontFamily",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.fontSize",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.lineHeight",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.letterSpacing",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.behavior",
        description: Some("fontSettings.behaviorDesc"),
    },
    SettingsSearchEntry {
        title: "fontSettings.cursorStyle",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.cursorBlink",
        description: Some("fontSettings.cursorBlinkDesc"),
    },
    SettingsSearchEntry {
        title: "fontSettings.cursorSmoothAnimation",
        description: Some("fontSettings.cursorSmoothAnimationDesc"),
    },
    SettingsSearchEntry {
        title: "fontSettings.cursorTrail",
        description: Some("fontSettings.cursorTrailDesc"),
    },
    SettingsSearchEntry {
        title: "fontSettings.scrollbackLines",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.macOptionIsMeta",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.confirmMultilinePaste",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.copyOnSelect",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.rightClickPaste",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.osc52ClipboardWrite",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.commandMarks",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.localShellIntegration",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.terminalPadding",
        description: None,
    },
    SettingsSearchEntry {
        title: "fontSettings.preview",
        description: Some("fontSettings.previewDesc"),
    },
];

/// The searchable settings of the `shells` page, in display order.
pub(super) const SHELLS: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "localShells.title",
        description: Some("localShells.description"),
    },
    SettingsSearchEntry {
        title: "localShells.listTitle",
        description: Some("localShells.listDescription"),
    },
];

/// The searchable settings of the `highlight` page, in display order.
pub(super) const HIGHLIGHT: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "keywordHighlight.title",
        description: Some("keywordHighlight.description"),
    },
    SettingsSearchEntry {
        title: "keywordHighlight.enabled",
        description: Some("keywordHighlight.enabledDesc"),
    },
    SettingsSearchEntry {
        title: "keywordHighlight.defaultSet",
        description: Some("keywordHighlight.defaultSetDesc"),
    },
    SettingsSearchEntry {
        title: "keywordHighlight.alternateScreen",
        description: Some("keywordHighlight.alternateScreenDesc"),
    },
    SettingsSearchEntry {
        title: "keywordHighlight.sets",
        description: Some("keywordHighlight.setsDesc"),
    },
    SettingsSearchEntry {
        title: "keywordHighlight.preview",
        description: Some("keywordHighlight.previewDesc"),
    },
];

/// The searchable settings of the `notifications` page, in display order.
pub(super) const NOTIFICATIONS: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "notifications.title",
        description: Some("notifications.description"),
    },
    SettingsSearchEntry {
        title: "notifications.enabled",
        description: Some("notifications.enabledDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.sound",
        description: Some("notifications.soundDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.toastMaxVisible",
        description: Some("notifications.toastMaxVisibleDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.events",
        description: Some("notifications.eventsDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.commandFinishedSetting",
        description: Some("notifications.commandFinishedSettingDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.terminalRequests",
        description: Some("notifications.terminalRequestsDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.agents.title",
        description: Some("notifications.agents.description"),
    },
    SettingsSearchEntry {
        title: "notifications.agents.notifyWaiting",
        description: Some("notifications.agents.notifyWaitingDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.agents.notifyDone",
        description: Some("notifications.agents.notifyDoneDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.bellSection",
        description: None,
    },
    SettingsSearchEntry {
        title: "notifications.bellStyle",
        description: Some("notifications.bellStyleDesc"),
    },
    SettingsSearchEntry {
        title: "notifications.bellNotify",
        description: Some("notifications.bellNotifyDesc"),
    },
];

/// The searchable settings of the `keymap` page, in display order.
pub(super) const KEYMAP: &[SettingsSearchEntry] = &[SettingsSearchEntry {
    title: "keymap.title",
    description: Some("keymap.description"),
}];

/// The searchable settings of the `logging` page, in display order.
pub(super) const LOGGING: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "terminalLogging.title",
        description: Some("terminalLogging.description"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.enabled",
        description: Some("terminalLogging.enabledDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.recordInput",
        description: Some("terminalLogging.recordInputDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.browse",
        description: Some("terminalLogging.browseDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.storage",
        description: None,
    },
    SettingsSearchEntry {
        title: "terminalLogging.directory",
        description: Some("terminalLogging.directoryDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.format",
        description: Some("terminalLogging.formatDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.plainTimestamps",
        description: Some("terminalLogging.plainTimestampsDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.nameTemplate",
        description: Some("terminalLogging.nameTemplateDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.maxFileSize",
        description: Some("terminalLogging.maxFileSizeDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.compress",
        description: Some("terminalLogging.compressDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.cleanup",
        description: Some("terminalLogging.cleanupDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.retentionDays",
        description: Some("terminalLogging.retentionDaysDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.maxTotalSize",
        description: Some("terminalLogging.maxTotalSizeDesc"),
    },
    SettingsSearchEntry {
        title: "terminalLogging.status",
        description: None,
    },
];

/// The searchable settings of the `data-migration` page, in display order.
pub(super) const DATA_MIGRATION: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "dataMigration.automaticTitle",
        description: None,
    },
    SettingsSearchEntry {
        title: "dataMigration.exportTitle",
        description: None,
    },
    SettingsSearchEntry {
        title: "dataMigration.webdav.title",
        description: None,
    },
    SettingsSearchEntry {
        title: "dataMigration.sync.title",
        description: None,
    },
    SettingsSearchEntry {
        title: "dataMigration.importTitle",
        description: None,
    },
    SettingsSearchEntry {
        title: "dataMigration.historyTitle",
        description: Some("dataMigration.historyDescription"),
    },
];

/// The searchable settings of the `security` page, in display order.
pub(super) const SECURITY: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "secretStorage.title",
        description: Some("secretStorage.description"),
    },
    SettingsSearchEntry {
        title: "secretStorage.storageMode",
        description: None,
    },
    SettingsSearchEntry {
        title: "secretStorage.changePassword",
        description: None,
    },
    SettingsSearchEntry {
        title: "secretStorage.promptUnlockOnStartup",
        description: Some("secretStorage.promptUnlockOnStartupDesc"),
    },
    SettingsSearchEntry {
        title: "secretStorage.savedPasswords",
        description: Some("secretStorage.savedPasswordsDesc"),
    },
    SettingsSearchEntry {
        title: "keyVault.title",
        description: Some("keyVault.description"),
    },
    SettingsSearchEntry {
        title: "knownHosts.title",
        description: Some("knownHosts.description"),
    },
];

/// The searchable settings of the `mcp` page, in display order.
pub(super) const MCP: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "mcp.settings.title",
        description: Some("mcp.settings.description"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.masterTitle",
        description: Some("mcp.settings.masterDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.statusTitle",
        description: Some("mcp.settings.statusDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.setupTitle",
        description: Some("mcp.settings.setupDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.copyTitle",
        description: Some("mcp.settings.copyDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.policyTitle",
        description: Some("mcp.settings.policyDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.defaultAccess",
        description: Some("mcp.settings.defaultAccessDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.accessCeiling",
        description: Some("mcp.settings.accessCeilingDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.capabilitiesTitle",
        description: Some("mcp.settings.capabilitiesDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.localPathsTitle",
        description: Some("mcp.settings.localPathsDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.localSessionsVisible",
        description: Some("mcp.settings.localSessionsVisibleDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.exposeAddresses",
        description: Some("mcp.settings.exposeAddressesDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.approvalTimeout",
        description: Some("mcp.settings.approvalTimeoutDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.grantsTitle",
        description: Some("mcp.settings.grantsDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.auditTitle",
        description: Some("mcp.settings.auditDescription"),
    },
    SettingsSearchEntry {
        title: "mcp.settings.remoteTitle",
        description: Some("mcp.settings.remoteDescription"),
    },
];

/// The searchable settings of the `general` page, in display order.
pub(super) const GENERAL: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "language.title",
        description: Some("language.description"),
    },
    SettingsSearchEntry {
        title: "settings.sftp",
        description: Some("settings.sftpDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpStartDirectory",
        description: Some("settings.sftpStartDirectoryDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpPasteUpload",
        description: Some("settings.sftpPasteUploadDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpTransferParallelism",
        description: Some("settings.sftpTransferParallelismDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpUploadLimit",
        description: Some("settings.sftpUploadLimitDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpDownloadLimit",
        description: Some("settings.sftpDownloadLimitDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpDeleteCommandThreshold",
        description: Some("settings.sftpDeleteCommandThresholdDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpExternalEditor",
        description: Some("settings.sftpExternalEditorDesc"),
    },
    SettingsSearchEntry {
        title: "settings.sftpExternalUpload",
        description: Some("settings.sftpExternalUploadDesc"),
    },
    SettingsSearchEntry {
        title: "settings.zmodem",
        description: Some("settings.zmodemDesc"),
    },
    SettingsSearchEntry {
        title: "settings.zmodemAutoDetect",
        description: Some("settings.zmodemAutoDetectDesc"),
    },
    SettingsSearchEntry {
        title: "settings.zmodemDownloadDirectory",
        description: Some("settings.zmodemDownloadDirectoryDesc"),
    },
    SettingsSearchEntry {
        title: "settings.startup",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.restoreAllSessionConnections",
        description: Some("settings.restoreAllSessionConnectionsDesc"),
    },
    SettingsSearchEntry {
        title: "settings.restoreTerminalContent",
        description: Some("settings.restoreTerminalContentDesc"),
    },
    SettingsSearchEntry {
        title: "settings.background",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.closeBehavior",
        description: Some("settings.closeBehaviorDesc"),
    },
    SettingsSearchEntry {
        title: "settings.backgroundThrottling",
        description: Some("settings.backgroundThrottlingDesc"),
    },
    SettingsSearchEntry {
        title: "systemIntegration.title",
        description: Some("systemIntegration.description"),
    },
    SettingsSearchEntry {
        title: "systemIntegration.shellCommand",
        description: None,
    },
    SettingsSearchEntry {
        title: "systemIntegration.folderMenu",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.advanced",
        description: Some("settings.advancedDesc"),
    },
    SettingsSearchEntry {
        title: "settings.devtools",
        description: Some("settings.devtoolsDesc"),
    },
    SettingsSearchEntry {
        title: "settings.maintenance",
        description: None,
    },
    SettingsSearchEntry {
        title: "settings.clearSession",
        description: Some("settings.clearSessionDesc"),
    },
    SettingsSearchEntry {
        title: "settings.about",
        description: None,
    },
];

/// The searchable settings of the `updates` page, in display order.
pub(super) const UPDATES: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "updates.channel",
        description: Some("updates.channelDesc"),
    },
    SettingsSearchEntry {
        title: "updates.autoDownload",
        description: Some("updates.autoDownloadDesc"),
    },
    SettingsSearchEntry {
        title: "updates.checkFrequency",
        description: Some("updates.checkFrequencyDesc"),
    },
    SettingsSearchEntry {
        title: "updates.manualCheck",
        description: Some("updates.manualCheckDesc"),
    },
];
