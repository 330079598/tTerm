//! Catalogue keys for the System integration page (the shell command and the
//! folder menu), for the AI agents installed on a remote host, and for the
//! terminal context menu's entry that opens the agent settings.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The category heading and the page's sidebar entry.
    TITLE => "systemIntegration.title",
    DESCRIPTION => "systemIntegration.description",
    // The `tterm` command.
    SHELL_COMMAND => "systemIntegration.shellCommand",
    SHELL_COMMAND_DESC => "systemIntegration.shellCommandDesc",
    SHELL_COMMAND_FAILED => "systemIntegration.shellCommandFailed",
    SHELL_COMMAND_DESC_MACOS => "systemIntegration.shellCommandDescMacos",
    ADMIN_PROMPT => "systemIntegration.adminPrompt",
    // The file manager's folder menu.
    FOLDER_MENU => "systemIntegration.folderMenu",
    FOLDER_MENU_DESC => "systemIntegration.folderMenuDesc",
    FOLDER_MENU_DESC_MACOS => "systemIntegration.folderMenuDescMacos",
    FOLDER_MENU_FAILED => "systemIntegration.folderMenuFailed",
    // Reading the current state.
    LOAD_FAILED => "systemIntegration.loadFailed",
    RETRY => "systemIntegration.retry",
    // The agents installed on an SSH host.
    REMOTE_AGENTS_TITLE => "remoteAgents.title",
    REMOTE_AGENTS_DESCRIPTION => "remoteAgents.description",
    REMOTE_AGENTS_LOADING => "remoteAgents.loading",
    REMOTE_AGENTS_LOAD_FAILED => "remoteAgents.loadFailed",
    REMOTE_AGENTS_RETRY => "remoteAgents.retry",
    REMOTE_AGENTS_NOT_DETECTED_DESC => "remoteAgents.notDetectedDesc",
    REMOTE_AGENTS_ENVIRONMENT_SOURCE => "remoteAgents.environmentSource",
    REMOTE_AGENTS_CHANGES_DESC => "remoteAgents.changesDesc",
    REMOTE_AGENTS_CHANGES_PLUGIN_DESC => "remoteAgents.changesPluginDesc",
    // The context menu entry that opens the agent settings.
    TERMINAL_CONTEXT_AGENT_INTEGRATION => "terminalContext.agentIntegration",
}
