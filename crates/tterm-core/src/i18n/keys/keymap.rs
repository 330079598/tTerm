//! Catalogue keys for the Keyboard Shortcuts settings page: its labels, the
//! action names and the advisory hints for shortcuts a remote shell uses.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;
use crate::keymap::actions::{KeymapActionGroup, KeymapActionId};

translation_keys! {
    // The page's sidebar entry and its own labels.
    SIDEBAR => "settings.keymap",
    TITLE => "keymap.title",
    DESCRIPTION => "keymap.description",
    RESET_OVERRIDES => "keymap.resetOverrides",
    CONFLICT_TITLE => "keymap.conflictTitle",
    CONFLICT_DESCRIPTION => "keymap.conflictDescription",
    RECORDING => "keymap.recording",
    RECORDING_HELP => "keymap.recordingHelp",
    NUMBER_REQUIRED => "keymap.numberRequired",
    HELP => "keymap.help",
    RECORD_FOR => "keymap.recordFor",
    UNBOUND => "keymap.unbound",
    CLEAR => "keymap.clear",
    RESTORE_DEFAULT => "keymap.restoreDefault",
    // The group headings.
    GROUP_WORKSPACE => "keymap.groups.workspace",
    GROUP_TABS => "keymap.groups.tabs",
    GROUP_TERMINAL => "keymap.groups.terminal",
    GROUP_SFTP => "keymap.groups.sftp",
    GROUP_ZMODEM => "keymap.groups.zmodem",
    GROUP_EDITOR => "keymap.groups.editor",
    // The name of every bindable action.
    ACTION_WORKSPACE_NEW_TAB => "keymap.actions.workspace.newTab",
    ACTION_WORKSPACE_SPLIT_RIGHT => "keymap.actions.workspace.splitRight",
    ACTION_WORKSPACE_SPLIT_BELOW => "keymap.actions.workspace.splitBelow",
    ACTION_WORKSPACE_FOCUS_NEXT_PANE => "keymap.actions.workspace.focusNextPane",
    ACTION_WORKSPACE_FOCUS_PREV_PANE => "keymap.actions.workspace.focusPrevPane",
    ACTION_WORKSPACE_FOCUS_PANE_LEFT => "keymap.actions.workspace.focusPaneLeft",
    ACTION_WORKSPACE_FOCUS_PANE_RIGHT => "keymap.actions.workspace.focusPaneRight",
    ACTION_WORKSPACE_FOCUS_PANE_UP => "keymap.actions.workspace.focusPaneUp",
    ACTION_WORKSPACE_FOCUS_PANE_DOWN => "keymap.actions.workspace.focusPaneDown",
    ACTION_WORKSPACE_RESTORE_SINGLE_GROUP => "keymap.actions.workspace.restoreSingleGroup",
    ACTION_WORKSPACE_TOGGLE_PANE_ZOOM => "keymap.actions.workspace.togglePaneZoom",
    ACTION_WORKSPACE_MOVE_PANE_TO_NEW_TAB => "keymap.actions.workspace.movePaneToNewTab",
    ACTION_WORKSPACE_CHOOSE_LAYOUT => "keymap.actions.workspace.chooseLayout",
    ACTION_COMMAND_LIBRARY_OPEN => "keymap.actions.commandLibrary.open",
    ACTION_BROADCAST_TOGGLE_PANEL => "keymap.actions.broadcast.togglePanel",
    ACTION_TABS_NEXT => "keymap.actions.tabs.next",
    ACTION_TABS_PREV => "keymap.actions.tabs.prev",
    ACTION_TABS_SWITCH_TO_NTH => "keymap.actions.tabs.switchToNth",
    ACTION_TABS_RENAME_ACTIVE => "keymap.actions.tabs.renameActive",
    ACTION_TABS_DUPLICATE_ACTIVE => "keymap.actions.tabs.duplicateActive",
    ACTION_TABS_CLOSE_ACTIVE => "keymap.actions.tabs.closeActive",
    ACTION_TABS_REOPEN_CLOSED => "keymap.actions.tabs.reopenClosed",
    ACTION_TABS_SAVE_CONNECTION => "keymap.actions.tabs.saveConnection",
    ACTION_TERMINAL_FIND => "keymap.actions.terminal.find",
    ACTION_TERMINAL_CLEAR => "keymap.actions.terminal.clear",
    ACTION_TERMINAL_RESET => "keymap.actions.terminal.reset",
    ACTION_TERMINAL_SAVE_SELECTION => "keymap.actions.terminal.saveSelection",
    ACTION_TERMINAL_FILL_SAVED_PASSWORD =>
        "keymap.actions.terminal.fillSavedPassword",
    ACTION_TERMINAL_ZOOM_IN => "keymap.actions.terminal.zoomIn",
    ACTION_TERMINAL_ZOOM_OUT => "keymap.actions.terminal.zoomOut",
    ACTION_TERMINAL_ZOOM_RESET => "keymap.actions.terminal.zoomReset",
    ACTION_TERMINAL_PREVIOUS_COMMAND =>
        "keymap.actions.terminal.previousCommand",
    ACTION_TERMINAL_NEXT_COMMAND => "keymap.actions.terminal.nextCommand",
    ACTION_TERMINAL_COPY_LAST_COMMAND_OUTPUT =>
        "keymap.actions.terminal.copyLastCommandOutput",
    ACTION_TERMINAL_COPY => "keymap.actions.terminal.copy",
    ACTION_TERMINAL_PASTE => "keymap.actions.terminal.paste",
    ACTION_TERMINAL_TOGGLE_COMPOSER =>
        "keymap.actions.terminal.toggleComposer",
    ACTION_SFTP_TOGGLE => "keymap.actions.sftp.toggle",
    ACTION_SFTP_TOGGLE_TRANSFERS => "keymap.actions.sftp.toggleTransfers",
    ACTION_SFTP_SELECT_ALL => "keymap.actions.sftp.selectAll",
    ACTION_SFTP_FOCUS_PATH => "keymap.actions.sftp.focusPath",
    ACTION_SFTP_PASTE_UPLOAD => "keymap.actions.sftp.pasteUpload",
    ACTION_SFTP_BACK => "keymap.actions.sftp.back",
    ACTION_SFTP_FORWARD => "keymap.actions.sftp.forward",
    ACTION_SFTP_UP => "keymap.actions.sftp.up",
    ACTION_ZMODEM_SEND_FILES => "keymap.actions.zmodem.sendFiles",
    ACTION_ZMODEM_RECEIVE_FILES => "keymap.actions.zmodem.receiveFiles",
    ACTION_EDITOR_SAVE => "keymap.actions.editor.save",
    ACTION_SETTINGS_OPEN => "keymap.actions.settings.open",
    ACTION_WORKSPACE_OPEN_SAVED_CONNECTIONS => "keymap.actions.workspace.openSavedConnections",
    ACTION_WORKSPACE_OPEN_TUNNELS => "keymap.actions.workspace.openTunnels",
    ACTION_WORKSPACE_OPEN_LOG_LIBRARY => "keymap.actions.workspace.openLogLibrary",
    ACTION_TABS_TOGGLE_COLLAPSED => "keymap.actions.tabs.toggleCollapsed",
    ACTION_TABS_OPEN_PICKER => "keymap.actions.tabs.openPicker",
    // The advisory hints `get_cli_conflict_hint` returns.
    CLI_HINT_XOFF => "keymap.cliHints.xoff",
    CLI_HINT_XON => "keymap.cliHints.xon",
    CLI_HINT_READLINE_HOME => "keymap.cliHints.readlineHome",
    CLI_HINT_READLINE_END => "keymap.cliHints.readlineEnd",
    CLI_HINT_READLINE_KILL_LINE_START => "keymap.cliHints.readlineKillLineStart",
    CLI_HINT_READLINE_KILL_LINE_END => "keymap.cliHints.readlineKillLineEnd",
    CLI_HINT_READLINE_DELETE_WORD => "keymap.cliHints.readlineDeleteWord",
    CLI_HINT_CLEAR_SCREEN => "keymap.cliHints.clearScreen",
    CLI_HINT_HISTORY_SEARCH => "keymap.cliHints.historySearch",
    CLI_HINT_READLINE_TRANSPOSE_CHARS => "keymap.cliHints.readlineTransposeChars",
    CLI_HINT_READLINE_FORWARD_CHAR => "keymap.cliHints.readlineForwardChar",
    CLI_HINT_TMUX_PREFIX => "keymap.cliHints.tmuxPrefix",
    CLI_HINT_SUSPEND => "keymap.cliHints.suspend",
    CLI_HINT_EOF => "keymap.cliHints.eof",
    CLI_HINT_QUOTED_INSERT => "keymap.cliHints.quotedInsert",
    CLI_HINT_HISTORY_NEXT => "keymap.cliHints.historyNext",
    CLI_HINT_HISTORY_PREVIOUS => "keymap.cliHints.historyPrevious",
    CLI_HINT_OPERATE_AND_GET_NEXT => "keymap.cliHints.operateAndGetNext",
    CLI_HINT_WORD_BACK => "keymap.cliHints.wordBack",
    CLI_HINT_WORD_FORWARD => "keymap.cliHints.wordForward",
    CLI_HINT_WORD_KILL => "keymap.cliHints.wordKill",
}

/// The hint ids the catalogue names, in [`crate::keymap::config::KNOWN_CLI_CONFLICT_HINTS`]
/// order.
const CLI_HINTS: &[(&str, TranslationKey)] = &[
    ("xoff", CLI_HINT_XOFF),
    ("xon", CLI_HINT_XON),
    ("readlineHome", CLI_HINT_READLINE_HOME),
    ("readlineEnd", CLI_HINT_READLINE_END),
    ("readlineKillLineStart", CLI_HINT_READLINE_KILL_LINE_START),
    ("readlineKillLineEnd", CLI_HINT_READLINE_KILL_LINE_END),
    ("readlineDeleteWord", CLI_HINT_READLINE_DELETE_WORD),
    ("clearScreen", CLI_HINT_CLEAR_SCREEN),
    ("historySearch", CLI_HINT_HISTORY_SEARCH),
    ("readlineTransposeChars", CLI_HINT_READLINE_TRANSPOSE_CHARS),
    ("readlineForwardChar", CLI_HINT_READLINE_FORWARD_CHAR),
    ("tmuxPrefix", CLI_HINT_TMUX_PREFIX),
    ("suspend", CLI_HINT_SUSPEND),
    ("eof", CLI_HINT_EOF),
    ("quotedInsert", CLI_HINT_QUOTED_INSERT),
    ("historyNext", CLI_HINT_HISTORY_NEXT),
    ("historyPrevious", CLI_HINT_HISTORY_PREVIOUS),
    ("operateAndGetNext", CLI_HINT_OPERATE_AND_GET_NEXT),
    ("wordBack", CLI_HINT_WORD_BACK),
    ("wordForward", CLI_HINT_WORD_FORWARD),
    ("wordKill", CLI_HINT_WORD_KILL),
];

/// The heading key for one action group.
pub fn group_key(group: KeymapActionGroup) -> TranslationKey {
    match group {
        KeymapActionGroup::Workspace => GROUP_WORKSPACE,
        KeymapActionGroup::Tabs => GROUP_TABS,
        KeymapActionGroup::Terminal => GROUP_TERMINAL,
        KeymapActionGroup::Sftp => GROUP_SFTP,
        KeymapActionGroup::Zmodem => GROUP_ZMODEM,
        KeymapActionGroup::Editor => GROUP_EDITOR,
    }
}

/// The catalogue key that names one bindable action.
pub fn action_key(action: KeymapActionId) -> TranslationKey {
    match action {
        KeymapActionId::WorkspaceNewTab => ACTION_WORKSPACE_NEW_TAB,
        KeymapActionId::WorkspaceSplitRight => ACTION_WORKSPACE_SPLIT_RIGHT,
        KeymapActionId::WorkspaceSplitBelow => ACTION_WORKSPACE_SPLIT_BELOW,
        KeymapActionId::WorkspaceFocusNextPane => ACTION_WORKSPACE_FOCUS_NEXT_PANE,
        KeymapActionId::WorkspaceFocusPrevPane => ACTION_WORKSPACE_FOCUS_PREV_PANE,
        KeymapActionId::WorkspaceFocusPaneLeft => ACTION_WORKSPACE_FOCUS_PANE_LEFT,
        KeymapActionId::WorkspaceFocusPaneRight => ACTION_WORKSPACE_FOCUS_PANE_RIGHT,
        KeymapActionId::WorkspaceFocusPaneUp => ACTION_WORKSPACE_FOCUS_PANE_UP,
        KeymapActionId::WorkspaceFocusPaneDown => ACTION_WORKSPACE_FOCUS_PANE_DOWN,
        KeymapActionId::WorkspaceRestoreSingleGroup => ACTION_WORKSPACE_RESTORE_SINGLE_GROUP,
        KeymapActionId::WorkspaceTogglePaneZoom => ACTION_WORKSPACE_TOGGLE_PANE_ZOOM,
        KeymapActionId::WorkspaceMovePaneToNewTab => ACTION_WORKSPACE_MOVE_PANE_TO_NEW_TAB,
        KeymapActionId::WorkspaceChooseLayout => ACTION_WORKSPACE_CHOOSE_LAYOUT,
        KeymapActionId::CommandLibraryOpen => ACTION_COMMAND_LIBRARY_OPEN,
        KeymapActionId::BroadcastTogglePanel => ACTION_BROADCAST_TOGGLE_PANEL,
        KeymapActionId::TabsNext => ACTION_TABS_NEXT,
        KeymapActionId::TabsPrev => ACTION_TABS_PREV,
        KeymapActionId::TabsSwitchToNth => ACTION_TABS_SWITCH_TO_NTH,
        KeymapActionId::TabsRenameActive => ACTION_TABS_RENAME_ACTIVE,
        KeymapActionId::TabsDuplicateActive => ACTION_TABS_DUPLICATE_ACTIVE,
        KeymapActionId::TabsCloseActive => ACTION_TABS_CLOSE_ACTIVE,
        KeymapActionId::TabsReopenClosed => ACTION_TABS_REOPEN_CLOSED,
        KeymapActionId::TabsSaveConnection => ACTION_TABS_SAVE_CONNECTION,
        KeymapActionId::TerminalFind => ACTION_TERMINAL_FIND,
        KeymapActionId::TerminalClear => ACTION_TERMINAL_CLEAR,
        KeymapActionId::TerminalReset => ACTION_TERMINAL_RESET,
        KeymapActionId::TerminalSaveSelection => ACTION_TERMINAL_SAVE_SELECTION,
        KeymapActionId::TerminalFillSavedPassword => ACTION_TERMINAL_FILL_SAVED_PASSWORD,
        KeymapActionId::TerminalZoomIn => ACTION_TERMINAL_ZOOM_IN,
        KeymapActionId::TerminalZoomOut => ACTION_TERMINAL_ZOOM_OUT,
        KeymapActionId::TerminalZoomReset => ACTION_TERMINAL_ZOOM_RESET,
        KeymapActionId::TerminalPreviousCommand => ACTION_TERMINAL_PREVIOUS_COMMAND,
        KeymapActionId::TerminalNextCommand => ACTION_TERMINAL_NEXT_COMMAND,
        KeymapActionId::TerminalCopyLastCommandOutput => ACTION_TERMINAL_COPY_LAST_COMMAND_OUTPUT,
        KeymapActionId::TerminalCopy => ACTION_TERMINAL_COPY,
        KeymapActionId::TerminalPaste => ACTION_TERMINAL_PASTE,
        KeymapActionId::TerminalToggleComposer => ACTION_TERMINAL_TOGGLE_COMPOSER,
        KeymapActionId::SftpToggle => ACTION_SFTP_TOGGLE,
        KeymapActionId::SftpToggleTransfers => ACTION_SFTP_TOGGLE_TRANSFERS,
        KeymapActionId::SftpSelectAll => ACTION_SFTP_SELECT_ALL,
        KeymapActionId::SftpFocusPath => ACTION_SFTP_FOCUS_PATH,
        KeymapActionId::SftpPasteUpload => ACTION_SFTP_PASTE_UPLOAD,
        KeymapActionId::SftpBack => ACTION_SFTP_BACK,
        KeymapActionId::SftpForward => ACTION_SFTP_FORWARD,
        KeymapActionId::SftpUp => ACTION_SFTP_UP,
        KeymapActionId::ZmodemSendFiles => ACTION_ZMODEM_SEND_FILES,
        KeymapActionId::ZmodemReceiveFiles => ACTION_ZMODEM_RECEIVE_FILES,
        KeymapActionId::EditorSave => ACTION_EDITOR_SAVE,
        KeymapActionId::SettingsOpen => ACTION_SETTINGS_OPEN,
        KeymapActionId::SavedConnectionsOpen => ACTION_WORKSPACE_OPEN_SAVED_CONNECTIONS,
        KeymapActionId::TunnelsOpen => ACTION_WORKSPACE_OPEN_TUNNELS,
        KeymapActionId::LogLibraryOpen => ACTION_WORKSPACE_OPEN_LOG_LIBRARY,
        KeymapActionId::CollapsedTabsToggle => ACTION_TABS_TOGGLE_COLLAPSED,
        KeymapActionId::TabPickerOpen => ACTION_TABS_OPEN_PICKER,
    }
}

/// The advisory hint for a remote-side conflict id, if the catalogue names it.
pub fn cli_hint_key(hint: &str) -> Option<TranslationKey> {
    CLI_HINTS
        .iter()
        .find(|(id, _)| *id == hint)
        .map(|(_, key)| *key)
}
