//! The rows of the terminal pane's context menu.
//!
//! The order, the icons, the chords and the rules that disable a row come from
//! `useTerminalContextMenu.ts`. The menu draws a separator as its own row, so
//! a divider is an extra entry rather than a flag.

use gpui_kit::{App, SharedString};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::format_chord;
use tterm_ui::components::context_menu::{MenuAction, MenuIcon};

use crate::app::keymap::KeymapRouter;
use crate::locale::LocaleGlobal;

/// The action id of the Open Link row.
pub(super) const OPEN_LINK: &str = "open-link";
/// The action id of the Copy Link row.
pub(super) const COPY_LINK: &str = "copy-link";
/// The action id of the Copy row.
pub(super) const COPY: &str = "copy";
/// The action id of the Copy Command Output row.
pub(super) const COPY_COMMAND_OUTPUT: &str = "copy-command-output";
/// The action id of the Save Selected Command row.
pub(super) const SAVE: &str = "save";
/// The action id of the Paste row.
pub(super) const PASTE: &str = "paste";
/// The action id of the Find in Command Library row.
pub(super) const FIND: &str = "find";
/// The action id of the compose bar row, which shows or hides it.
pub(super) const TOGGLE_COMPOSER: &str = "toggle-composer";
/// The action id of the Send Files via ZMODEM row.
pub(super) const ZMODEM_SEND: &str = "zmodem-send";
/// The action id of the Receive Files via ZMODEM row.
pub(super) const ZMODEM_RECEIVE: &str = "zmodem-receive";
/// The action id of the Save Contents row.
pub(super) const SAVE_CONTENTS: &str = "save-contents";
/// The action id of the AI agent integration row.
pub(super) const AGENT_INTEGRATION: &str = "agent-integration";
/// The action id of the row that pauses or resumes keyword highlighting.
pub(super) const TOGGLE_KEYWORD_HIGHLIGHT: &str = "toggle-keyword-highlight";
/// The action id of the Reset Terminal row.
pub(super) const RESET_TERMINAL: &str = "reset-terminal";
/// The action id of the Clear History row.
pub(super) const CLEAR_HISTORY: &str = "clear-history";

/// The window facts the rows depend on, captured when the menu opens.
///
/// The menu acts on the state it was opened with, so a frame that arrives
/// while it is on screen cannot enable a row the click did not offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MenuState {
    /// The selected text, if the pane had any.
    pub(super) selection: Option<String>,
    /// The last finished command printed something the marks still cover.
    pub(super) has_command_output: bool,
    /// The pane has keyword rules to highlight.
    pub(super) highlight_available: bool,
    /// The user paused those rules.
    pub(super) highlight_paused: bool,
    /// The compose bar is on screen, so its row hides it.
    pub(super) composer_open: bool,
    /// The tab is an SSH session, which is the only one with a host to hook.
    pub(super) is_ssh: bool,
    /// A serial tab has a send bar of its own, so it gets no compose row.
    pub(super) is_serial: bool,
    pub(super) lacks_zmodem: bool,
    /// The chord each row shows beside its label.
    pub(super) shortcuts: MenuShortcuts,
}

impl MenuState {
    /// Whether Copy and Save Selected Command have text to act on.
    pub(super) fn has_selection(&self) -> bool {
        self.selection.as_ref().is_some_and(|text| !text.is_empty())
    }
}

/// The chords the pane menu shows, read from the window's keymap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct MenuShortcuts {
    pub(super) copy: Option<String>,
    pub(super) copy_command_output: Option<String>,
    pub(super) save: Option<String>,
    pub(super) paste: Option<String>,
    pub(super) find: Option<String>,
    pub(super) toggle_composer: Option<String>,
    pub(super) zmodem_send: Option<String>,
    pub(super) zmodem_receive: Option<String>,
    pub(super) reset: Option<String>,
    pub(super) clear: Option<String>,
}

impl MenuShortcuts {
    /// Reads the chords the shared keymap binds to each row's action.
    pub(super) fn read(keymap: &KeymapRouter) -> Self {
        Self {
            copy: chord(keymap, KeymapActionId::TerminalCopy),
            copy_command_output: chord(keymap, KeymapActionId::TerminalCopyLastCommandOutput),
            save: chord(keymap, KeymapActionId::TerminalSaveSelection),
            paste: chord(keymap, KeymapActionId::TerminalPaste),
            find: chord(keymap, KeymapActionId::CommandLibraryOpen),
            toggle_composer: chord(keymap, KeymapActionId::TerminalToggleComposer),
            zmodem_send: chord(keymap, KeymapActionId::ZmodemSendFiles),
            zmodem_receive: chord(keymap, KeymapActionId::ZmodemReceiveFiles),
            reset: chord(keymap, KeymapActionId::TerminalReset),
            clear: chord(keymap, KeymapActionId::TerminalClear),
        }
    }
}

/// The platform's label for one action's chord, when it has one.
fn chord(keymap: &KeymapRouter, action: KeymapActionId) -> Option<String> {
    keymap
        .chord_for(action)
        .map(|chord| format_chord(&chord, cfg!(target_os = "macos")))
}

/// Builds the rows in the order the WebView shows them.
pub(super) fn rows(link_uri: Option<&str>, state: &MenuState, cx: &App) -> Vec<MenuAction> {
    let chords = &state.shortcuts;
    let mut rows = Vec::with_capacity(17);
    if link_uri.is_some() {
        rows.push(row(
            label(cx, keys::TERMINAL_CONTEXT_OPEN_LINK),
            OPEN_LINK,
            Some(MenuIcon::MoveOut),
            None,
        ));
        rows.push(row(
            label(cx, keys::TERMINAL_CONTEXT_COPY_LINK),
            COPY_LINK,
            Some(MenuIcon::Link),
            None,
        ));
        rows.push(separator());
    }
    rows.push(gated(
        label(cx, keys::TERMINAL_CONTEXT_COPY),
        COPY,
        Some(MenuIcon::Copy),
        chords.copy.as_deref(),
        !state.has_selection(),
    ));
    rows.push(gated(
        label(cx, keys::terminal_context::COPY_COMMAND_OUTPUT),
        COPY_COMMAND_OUTPUT,
        Some(MenuIcon::Copy),
        chords.copy_command_output.as_deref(),
        !state.has_command_output,
    ));
    rows.push(gated(
        label(cx, keys::terminal_context::SAVE_COMMAND),
        SAVE,
        Some(MenuIcon::Star),
        chords.save.as_deref(),
        !state.has_selection(),
    ));
    rows.push(separator());
    rows.push(row(
        label(cx, keys::TERMINAL_CONTEXT_PASTE),
        PASTE,
        Some(MenuIcon::Paste),
        chords.paste.as_deref(),
    ));
    rows.push(row(
        label(cx, keys::terminal_context::FIND_COMMAND),
        FIND,
        Some(MenuIcon::Search),
        chords.find.as_deref(),
    ));
    if !state.is_serial {
        rows.push(row(
            label(cx, composer_key(state.composer_open)),
            TOGGLE_COMPOSER,
            Some(MenuIcon::Edit),
            chords.toggle_composer.as_deref(),
        ));
    }
    if !state.lacks_zmodem {
        rows.push(separator());
        rows.push(row(
            label(cx, keys::terminal_context::ZMODEM_SEND),
            ZMODEM_SEND,
            Some(MenuIcon::Upload),
            chords.zmodem_send.as_deref(),
        ));
        rows.push(row(
            label(cx, keys::terminal_context::ZMODEM_RECEIVE),
            ZMODEM_RECEIVE,
            Some(MenuIcon::Download),
            chords.zmodem_receive.as_deref(),
        ));
    }
    rows.push(separator());
    rows.push(row(
        label(cx, keys::terminal_context::SAVE_CONTENTS),
        SAVE_CONTENTS,
        Some(MenuIcon::FileDown),
        None,
    ));
    if state.is_ssh {
        rows.push(row(
            label(
                cx,
                keys::system_integration::TERMINAL_CONTEXT_AGENT_INTEGRATION,
            ),
            AGENT_INTEGRATION,
            Some(MenuIcon::Bot),
            None,
        ));
    }
    if state.highlight_available {
        rows.push(row(
            label(cx, highlight_key(state.highlight_paused)),
            TOGGLE_KEYWORD_HIGHLIGHT,
            Some(MenuIcon::Highlighter),
            None,
        ));
    }
    rows.push(row(
        label(cx, keys::terminal_context::RESET_TERMINAL),
        RESET_TERMINAL,
        Some(MenuIcon::Reopen),
        chords.reset.as_deref(),
    ));
    rows.push(row(
        label(cx, keys::terminal_context::CLEAR_HISTORY),
        CLEAR_HISTORY,
        Some(MenuIcon::Close),
        chords.clear.as_deref(),
    ));
    rows
}

/// The catalogue key naming the compose bar row in its current state.
fn composer_key(composer_open: bool) -> TranslationKey {
    if composer_open {
        keys::terminal_context::HIDE_COMPOSER
    } else {
        keys::terminal_context::SHOW_COMPOSER
    }
}

/// The catalogue key naming the highlight row in its current state.
fn highlight_key(highlight_paused: bool) -> TranslationKey {
    if highlight_paused {
        keys::terminal_context::RESUME_KEYWORD_HIGHLIGHT
    } else {
        keys::terminal_context::PAUSE_KEYWORD_HIGHLIGHT
    }
}

/// One enabled row with its optional icon and shortcut.
fn row(
    label: SharedString,
    action: &str,
    icon: Option<MenuIcon>,
    shortcut: Option<&str>,
) -> MenuAction {
    MenuAction {
        label,
        action: action.into(),
        icon,
        separator: false,
        disabled: false,
        shortcut: shortcut.map(SharedString::from),
    }
}

/// One row that may start out disabled, as Copy does without a selection.
fn gated(
    label: SharedString,
    action: &str,
    icon: Option<MenuIcon>,
    shortcut: Option<&str>,
    disabled: bool,
) -> MenuAction {
    MenuAction {
        disabled,
        ..row(label, action, icon, shortcut)
    }
}

/// The divider between two groups of rows.
fn separator() -> MenuAction {
    MenuAction {
        label: SharedString::default(),
        action: SharedString::default(),
        icon: None,
        separator: true,
        disabled: false,
        shortcut: None,
    }
}

/// Reads one label in the window's language, falling back to the key name so
/// a missing catalogue entry is visible instead of blank.
fn label(cx: &App, key: TranslationKey) -> SharedString {
    LocaleGlobal::get(cx)
        .and_then(|locale| locale.read(cx).text(key).ok())
        .unwrap_or_else(|| key.as_str().to_string())
        .into()
}
