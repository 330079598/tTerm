//! The window's key handler: an open prompt takes the key first, then the
//! singleton pages, then the workspace and the active terminal.

use gpui_kit::{App, Context, KeyDownEvent, Window};
use tterm_core::keymap::actions::KeymapActionId;

use super::super::super::binding::scoped::ConnectionState;
use super::super::Prototype;
use super::split_state::{Edge, FOCUS_ACTIONS};
use super::terminal_font::FONT_ZOOM_STEP;
use crate::app::window::remote::remote_editor_tabs::FrontTab;
use crate::app::window::remote::zmodem::ZmodemManualDirection;
use crate::app::window::tabs::tab_close_guard::CloseKind;

/// Whether a key press is the one that reconnects a closed SSH tab.
///
/// A pure modifier only prepares a chord, so it never counts as the press; an
/// empty key is a platform event without a key. Everything else is a real
/// press the dead shell must not swallow.
pub(in crate::app::window) fn reconnects_on_key(key: &str) -> bool {
    !key.is_empty()
        && !matches!(
            key,
            "shift"
                | "control"
                | "ctrl"
                | "alt"
                | "option"
                | "platform"
                | "cmd"
                | "command"
                | "super"
                | "meta"
                | "function"
                | "fn"
                | "windows"
        )
}

/// Whether a keystroke is the one that reconnects a closed SSH tab.
///
/// A platform chord or a clipboard chord belongs to the window or to the
/// clipboard, not to the dead session: the user has to be able to copy the
/// error a disconnected pane left behind.
pub(in crate::app::window) fn reconnects_on_keystroke(keystroke: &gpui_kit::Keystroke) -> bool {
    if !reconnects_on_key(&keystroke.key) {
        return false;
    }
    if keystroke.modifiers.platform {
        return false;
    }
    // macOS reaches copy and paste through the platform modifier above;
    // elsewhere the terminal's chords are Ctrl+Shift+C and Ctrl+Shift+V.
    if !cfg!(target_os = "macos")
        && keystroke.modifiers.control
        && keystroke.modifiers.shift
        && !keystroke.modifiers.alt
        && matches!(keystroke.key.as_str(), "c" | "v")
    {
        return false;
    }
    true
}

/// The 1-based tab position a switch-to-nth chord names, taken from the key
/// that matched its binding.
pub(in crate::app::window) fn tab_position(key: &str) -> Option<usize> {
    key.parse().ok()
}

/// macOS delivers Cmd+Q to the window when no native menu owns it. Route the
/// chord through the shared quit policy instead of the close button's
/// `close_behavior`, so an explicit quit never minimizes to the tray or asks
/// the close preference again, but still runs the final save and exit guard.
fn is_system_quit(event: &KeyDownEvent) -> bool {
    cfg!(target_os = "macos")
        && event.keystroke.modifiers.platform
        && event.keystroke.key.eq_ignore_ascii_case("q")
}

impl Prototype {
    /// Routes a keydown through every layer that may own it, in the order the
    /// window shows them: prompts, pages, then the workspace.
    pub(in crate::app::window) fn workspace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.handle_modal_key(event, window, cx) {
            return;
        }
        // The command library is a modal: Escape closes its topmost dialog and
        // every other key belongs to its own fields, never to the workspace.
        if self.command_library_is_open(cx) {
            if event.keystroke.key == "escape" {
                self.dismiss_command_library_escape(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        // A rename field in the collapsed-tabs panel owns every key while it
        // is open: Escape cancels it and Enter commits it, and no other key
        // may trigger a workspace shortcut behind the panel.
        if self.collapsed_tabs_renaming(cx) {
            if matches!(event.keystroke.key.as_str(), "escape" | "enter") {
                self.handle_collapsed_tabs_key(event, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        // The collapsed-tabs search field owns every key while it is open:
        // Escape closes the search bar, and no other key may trigger a
        // workspace shortcut behind the panel.
        if self.collapsed_tabs_searching(cx) {
            if event.keystroke.key == "escape" {
                self.handle_collapsed_tabs_key(event, window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        // The collapsed-tabs panel occludes the window while it is open, so
        // Escape disarms Clear All or closes it before any surface it covers
        // sees the key.
        if event.keystroke.key == "escape" && self.dismiss_collapsed_tabs_overlay(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The broadcast panel floats above every page, so Escape closes its
        // confirmation first and the panel second.
        if event.keystroke.key == "escape" && self.dismiss_broadcast_escape(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The transfer panel floats above every page, so Escape closes it
        // before it reaches the workspace, the settings page or the tunnels.
        if event.keystroke.key == "escape" && self.dismiss_transfer_overlay(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // An open jump-host route popover closes on Escape before the terminal
        // sees the key.
        if event.keystroke.key == "escape" && self.dismiss_jump_route_popover(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // An Escape that closed neither overlay falls through to the pane,
        // which keeps it while an IME composition is live.
        if is_system_quit(event) {
            self.handle_quit_requested(cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        // The saved-connections picker floats above the pages and the
        // workspace, so every key reaches it before either page sees it.
        if self.ui.saved_connections.read(cx).is_open() {
            if event.keystroke.key == "escape" {
                let page_open = self.settings_is_open() || self.tunnel_page_is_open();
                let active_focus =
                    (!page_open).then(|| self.tabs.active().view.read(cx).focus_handle());
                self.ui
                    .saved_connections
                    .update(cx, |ui, cx| ui.dismiss_escape(active_focus, window, cx));
                if !self.ui.saved_connections.read(cx).is_open() && page_open {
                    self.focus_front_tab(window, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        // An SFTP overlay and a paste confirmation paint above the pages and
        // the workspace, so every key reaches them before it can fall through
        // to the workspace.
        if !self.settings_is_open() && !self.tunnel_page_is_open() {
            if event.keystroke.key == "escape"
                && self.ui.sftp_drawer.clone().is_some_and(|drawer| {
                    drawer.update(cx, |drawer, cx| drawer.dismiss_overlay(window, cx))
                })
            {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            let paste = self.tabs.active().paste_controller.clone();
            if let Some(controller) = paste
                && controller.read(cx).is_open(cx)
            {
                if event.keystroke.key == "escape" {
                    controller.update(cx, |controller, cx| controller.cancel(window, cx));
                    window.prevent_default();
                    cx.stop_propagation();
                }
                return;
            }
        }
        // Either picker (the tab picker or the launcher search) owns the
        // keyboard while it is open, so Escape and page or terminal shortcuts
        // do not reach Settings, Port Forwarding, or the terminal behind it.
        if self.picker.is_some() {
            return;
        }
        // The tab context menu floats above the pages and the terminal but
        // below the picker, so Escape closes it before any page sees the key.
        if event.keystroke.key == "escape" && self.ui.tab_context_menu.dismiss_escape(window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.tunnel_page_is_open() {
            self.handle_tunnel_page_key(event, window, cx);
            return;
        }
        if self.settings_open {
            self.handle_settings_page_key(event, window, cx);
            return;
        }
        self.handle_terminal_key(event, window, cx);
    }

    /// Offers the key to the open prompts. A prompt consumes the keys it
    /// answers, so nothing behind it reacts to the same press.
    fn handle_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The About dialog floats above every page and prompt, so it sees the
        // key before the surface it was opened over.
        if self.ui.about_dialog.read(cx).is_open() {
            self.ui.about_dialog.update(cx, |dialog, cx| {
                dialog.handle_key_down(event, window, cx);
            });
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        // The update modal sits below About but above the pages and prompts,
        // so it answers Escape before whatever it covers.
        if self
            .ui
            .update_manager
            .update(cx, |manager, cx| manager.handle_modal_key(event, cx))
        {
            window.prevent_default();
            cx.stop_propagation();
            return true;
        }
        // The startup unlock prompt holds the keyboard while it is open, so
        // nothing reaches the restored SSH tabs it waits for.
        if self.startup_unlock_modal_key(event, window, cx) {
            return true;
        }
        self.tab_actions_modal_key(event, window, cx)
            || self.remote_agent_modal_key(event, window, cx)
            || self.background_modal_key(event, window, cx)
            || self.mcp_approval_modal_key(event, window, cx)
            || self.proxy_command_modal_key(event, window, cx)
            || self.tunnel_host_key_modal_key(event, window, cx)
            || self.host_key_modal_key(event, window, cx)
            || self.auth_modal_key(event, window, cx)
            || self.jump_info_modal_key(event, window, cx)
    }

    /// Escape dismisses an open Port Forwarding dialog without leaving the tab;
    /// the close chord closes the tab itself.
    fn handle_tunnel_page_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            if self.ui.tunnel_page.dismiss_dialog(window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        // The router only looks its bindings up, so one dispatch serves both
        // the close chord and the actions the page leaves to the workspace.
        let Some(action) = self.factory.keymap.dispatch(event, false) else {
            return;
        };
        match action {
            KeymapActionId::TabsCloseActive => {
                if !self.ui.tunnel_page.dismiss_dialog(window, cx) {
                    self.close_tunnel_page(window, cx);
                }
            }
            KeymapActionId::SettingsOpen => self.activate_settings(window, cx),
            KeymapActionId::SftpToggleTransfers => {
                self.toggle_transfer_overlay(window, cx);
            }
            KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                self.navigate_tab_or_nudge(action == KeymapActionId::TabsNext, window, cx);
            }
            KeymapActionId::WorkspaceNewTab => self.new_tab(window, cx),
            KeymapActionId::TabsSwitchToNth => self.switch_to_nth_or_nudge(event, window, cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Escape dismisses the page's topmost dialog, editor, or search query
    /// without leaving the tab, and a chord recorder keeps every key while it
    /// listens.
    fn handle_settings_page_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A recorder owns the keyboard: the chord it captures must reach no
        // action, so nothing below sees the keydown.
        if self.ui.settings_page.read(cx).is_recording_keymap(cx) {
            self.ui
                .settings_page
                .update(cx, |page, cx| page.handle_keymap_record_key(event, cx));
            self.sync_keymap_suppression(cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" {
            if self
                .ui
                .settings_page
                .update(cx, |page, cx| page.dismiss_escape(window, cx))
            {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        let Some(action) = self.factory.keymap.dispatch(event, false) else {
            return;
        };
        match action {
            KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                self.navigate_tab_or_nudge(action == KeymapActionId::TabsNext, window, cx);
            }
            KeymapActionId::TabsCloseActive => {
                self.close_settings(window, cx);
            }
            KeymapActionId::TabsSwitchToNth => self.switch_to_nth_or_nudge(event, window, cx),
            KeymapActionId::WorkspaceNewTab => self.new_tab(window, cx),
            KeymapActionId::SftpToggleTransfers => {
                self.toggle_transfer_overlay(window, cx);
            }
            // Settings is already the active tab, so the chord only flashes
            // it, the way naming the active session card does.
            KeymapActionId::SettingsOpen => self.activate_settings(window, cx),
            // Finding belongs to a terminal pane; the settings page has
            // its own search field, so leave that chord alone there.
            KeymapActionId::TerminalFind => return,
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Moves to the next or previous tab; with nowhere to go, the flash still
    /// shows the chord was received.
    fn navigate_tab_or_nudge(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.navigate_tab(forward, window, cx) {
            self.nudge_active_tab(cx);
        }
    }

    /// Selects the tab a switch chord names. Naming the active tab, or no tab
    /// at all, leaves focus where it is and flashes the active tab instead.
    fn switch_to_nth_or_nudge(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = tab_position(&event.keystroke.key);
        if !position.is_some_and(|position| self.select_tab_at_position(position, window, cx)) {
            self.nudge_active_tab(cx);
        }
    }

    /// Whether the focused terminal pane owns a live IME composition.
    ///
    /// A composing pane sees every key so the platform can commit or cancel
    /// the preedit; a workspace chord must never take one of those keys first.
    fn active_terminal_is_composing(&self, window: &Window, cx: &App) -> bool {
        let view = self.tabs.active().view.read(cx);
        view.is_composing() && view.focus_handle().is_focused(window)
    }

    /// Whether the active tab's search box is on screen.
    pub(in crate::app::window) fn active_search_is_open(&self, cx: &App) -> bool {
        self.tabs
            .active()
            .search_bar
            .as_ref()
            .is_some_and(|bar| bar.read(cx).is_open())
    }

    /// Whether the active pane may take a key as the press that reconnects it.
    ///
    /// A focused pane always may. A window that lost its focus still lets the
    /// press through when no other surface owns the keyboard, because the key
    /// arrived before the focus moved and nothing else would take it.
    fn can_reconnect_active_tab(
        &self,
        pane_focused: bool,
        composer_focused: bool,
        window: &Window,
        cx: &App,
    ) -> bool {
        pane_focused
            || (window.focused(cx).is_none()
                && !composer_focused
                && !self.sftp_drawer_open_for(self.tabs.active_id(), cx)
                && !self.active_search_is_open(cx))
    }

    /// The workspace's own keys, once no prompt or page owns the window.
    fn handle_terminal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Character input and a live composition belong to the platform's
        // input method. Letting them through untouched is what puts the
        // preedit, its candidate window and the committed text in this pane
        // instead of in a workspace action.
        let composing = self.active_terminal_is_composing(window, cx);
        if composing {
            return;
        }
        // A character key on a live pane belongs to the platform's input
        // method, so it passes through untouched. A pane that waits for a
        // reconnect has no input path, so the same key may be the press that
        // opens a fresh generation.
        if event.prefer_character_input {
            if !self.remote_editor_in_front()
                && !self.sftp_drawer_open_for(self.tabs.active_id(), cx)
            {
                let pane_focused = self
                    .tabs
                    .active()
                    .view
                    .read(cx)
                    .focus_handle()
                    .is_focused(window);
                let composer_focused = self
                    .ui
                    .command_tools
                    .composer
                    .read(cx)
                    .has_focus(window, cx);
                if self.can_reconnect_active_tab(pane_focused, composer_focused, window, cx)
                    && self.reconnect_waiting_tab(&event.keystroke, window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }
            return;
        }
        // Caps Lock can be turned on between two prompts; a key press is the
        // event that reveals it.
        self.sync_caps_lock_notice(window, cx);
        // A remote editor in front keeps the keyboard, so the chords it owns
        // never reach the hidden session or SFTP drawer, and every other key
        // (such as Find/Replace and Escape) flows straight into the editor.
        if self.remote_editor_in_front() {
            if self.handle_remote_editor_key(event, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.handle_sftp_key(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if !event.prefer_character_input
            && event.keystroke.key == "escape"
            && self.close_active_search(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" {
            let stopped_drag = cx.stop_active_drag(window);
            let unpinned = self.unpin_pane_grip(cx);
            if stopped_drag || unpinned {
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
        }
        // A chord belongs to the workspace only while a terminal holds focus.
        // The compose bar may also own the keyboard, and the three chords that
        // open or close a window surface must still reach them from there.
        let pane_focused = self
            .tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window);
        let composer_focused = self
            .ui
            .command_tools
            .composer
            .read(cx)
            .has_focus(window, cx);
        let Some(action) = self.factory.keymap.dispatch(event, composing) else {
            // No shortcut owns the key, so a waiting SSH tab takes any press to
            // reconnect and an ended local tab takes a plain Enter to restart.
            if self.can_reconnect_active_tab(pane_focused, composer_focused, window, cx)
                && (self.reconnect_waiting_tab(&event.keystroke, window, cx)
                    || self.restart_waiting_local_tab(event, window, cx))
            {
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        };
        if action == KeymapActionId::SftpToggleTransfers {
            self.toggle_transfer_overlay(window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let from_composer = matches!(
            action,
            KeymapActionId::TerminalToggleComposer
                | KeymapActionId::CommandLibraryOpen
                | KeymapActionId::BroadcastTogglePanel
        );
        if !pane_focused && !(composer_focused && from_composer) {
            return;
        }
        if self.run_workspace_action(action, event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// The chords a remote editor in front owns: writing its file, closing
    /// its tab, walking the tab strip, and opening a new session or the
    /// settings page. Find, Replace and Escape are deliberately absent: they
    /// belong to the code editor and its own search panel.
    fn handle_remote_editor_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.remote_editor_in_front() {
            return false;
        }
        let Some(action) = self.factory.keymap.dispatch(event, false) else {
            return false;
        };
        match action {
            KeymapActionId::EditorSave => self.save_remote_editor(window, cx),
            KeymapActionId::TabsCloseActive => {
                let Some(id) = self.remote_editors.active_id() else {
                    return false;
                };
                self.close_remote_editor(id, window, cx);
                true
            }
            // The strip holds sessions and editors alike, so the navigation
            // chords leave an editor the same way they leave a session.
            KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                self.navigate_tab_or_nudge(action == KeymapActionId::TabsNext, window, cx);
                true
            }
            KeymapActionId::TabsSwitchToNth => {
                self.switch_to_nth_or_nudge(event, window, cx);
                true
            }
            // These window actions take the content area from the editor, so
            // they must reach the workspace even though it does not hold the
            // pane focus.
            KeymapActionId::WorkspaceNewTab => {
                self.new_tab(window, cx);
                true
            }
            KeymapActionId::SettingsOpen => {
                self.activate_settings(window, cx);
                true
            }
            KeymapActionId::SftpToggleTransfers => self.toggle_transfer_overlay(window, cx),
            _ => false,
        }
    }

    /// Reconnects the focused SSH or serial tab when a key is pressed while
    /// it waits.
    ///
    /// The tab's session ended and its pane says so; the next real press opens
    /// a fresh generation instead of reaching the dead session's input path.
    fn reconnect_waiting_tab(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !reconnects_on_keystroke(keystroke) {
            return false;
        }
        let tab_id = self.tabs.active_id();
        let Some(binding) = self.tabs.active().binding.clone() else {
            return false;
        };
        let scoped = binding.scoped_state();
        if !(binding.is_ssh() || binding.is_serial()) || !scoped.waiting_for_reconnect() {
            return false;
        }
        binding.set_waiting_for_reconnect(scoped.session_nonce(), false);
        binding.set_connection_state(scoped.session_nonce(), ConnectionState::Connecting);
        self.reconnect_tab(tab_id, Some(window), cx);
        true
    }

    /// Runs one workspace chord and reports whether it consumed the key.
    fn run_workspace_action(
        &mut self,
        action: KeymapActionId,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match action {
            KeymapActionId::WorkspaceTogglePaneZoom => self.toggle_pane_zoom(window, cx),
            KeymapActionId::WorkspaceNewTab => self.new_tab(window, cx),
            KeymapActionId::WorkspaceSplitRight => self.split_shell(Edge::Right, window, cx),
            KeymapActionId::WorkspaceSplitBelow => self.split_shell(Edge::Bottom, window, cx),
            KeymapActionId::WorkspaceRestoreSingleGroup => self.restore_single_group(window, cx),
            KeymapActionId::WorkspaceChooseLayout => self.open_layout_templates(window, cx),
            KeymapActionId::SettingsOpen => self.activate_settings(window, cx),
            KeymapActionId::SavedConnectionsOpen => {
                self.open_saved_connections(window, cx);
            }
            KeymapActionId::TunnelsOpen => {
                self.activate_front_tab(FrontTab::Tunnels, window, cx);
            }
            KeymapActionId::LogLibraryOpen => self.open_log_library(None, cx),
            KeymapActionId::CollapsedTabsToggle => {
                self.sync_collapsed_tabs(cx);
                self.ui
                    .collapsed_tabs
                    .view
                    .update(cx, |view, cx| view.toggle(window, cx));
            }
            KeymapActionId::TabPickerOpen => self.toggle_tab_picker(window, cx),
            KeymapActionId::CommandLibraryOpen => self.toggle_command_library(window, cx),
            KeymapActionId::BroadcastTogglePanel => {
                self.toggle_broadcast_panel(window, cx);
            }
            KeymapActionId::TerminalToggleComposer => self.toggle_command_composer(window, cx),
            KeymapActionId::TerminalFind => self.open_search(window, cx),
            // The ZMODEM actions arm detection for the active pane's next
            // `rz`/`sz` invite; the backend does the rest on its own.
            KeymapActionId::ZmodemSendFiles => {
                let active = self.tabs.active_id();
                self.arm_zmodem_manual_detect(active, ZmodemManualDirection::Send, cx);
            }
            KeymapActionId::ZmodemReceiveFiles => {
                let active = self.tabs.active_id();
                self.arm_zmodem_manual_detect(active, ZmodemManualDirection::Receive, cx);
            }
            KeymapActionId::TerminalClear => {
                let active = self.tabs.active_id();
                self.clear_terminal_history(active, window, cx);
            }
            KeymapActionId::TerminalReset => {
                let active = self.tabs.active_id();
                self.reset_terminal(active, window, cx);
            }
            // The rows below consume their chord only when the pane had
            // something to act on; otherwise the key keeps going to the shell.
            KeymapActionId::TerminalSaveSelection => {
                let active = self.tabs.active_id();
                if !self.save_selected_command(active, None, window, cx) {
                    return false;
                }
            }
            KeymapActionId::TerminalPreviousCommand => {
                let active = self.tabs.active_id();
                if !self.scroll_to_previous_command(active, cx) {
                    return false;
                }
            }
            KeymapActionId::TerminalNextCommand => {
                let active = self.tabs.active_id();
                if !self.scroll_to_next_command(active, cx) {
                    return false;
                }
            }
            KeymapActionId::TerminalCopyLastCommandOutput => {
                let active = self.tabs.active_id();
                if !self.copy_last_command_output(active, cx) {
                    return false;
                }
            }
            KeymapActionId::TerminalFillSavedPassword => {
                let active = self.tabs.active_id();
                if !self.fill_saved_password(active, cx) {
                    return false;
                }
            }
            KeymapActionId::TerminalZoomIn => self.zoom_font(FONT_ZOOM_STEP, cx),
            KeymapActionId::TerminalZoomOut => self.zoom_font(-FONT_ZOOM_STEP, cx),
            KeymapActionId::TerminalZoomReset => self.reset_font_zoom(cx),
            KeymapActionId::TabsCloseActive => {
                let active = self.tabs.active_id();
                if !self.request_close_panes(CloseKind::SinglePane, vec![active], window, cx) {
                    return false;
                }
            }
            KeymapActionId::TabsSaveConnection => return self.edit_active_connection(window, cx),
            KeymapActionId::TabsRenameActive => {
                let active = self.tabs.active_id();
                if !self.open_tab_rename(active, window, cx) {
                    return false;
                }
            }
            KeymapActionId::TabsDuplicateActive => {
                let active = self.tabs.active_id();
                if self.duplicate_tab(active, window, cx).is_none() {
                    return false;
                }
            }
            KeymapActionId::TabsReopenClosed => {
                if !self.reopen_closed_tab(window, cx) {
                    return false;
                }
            }
            KeymapActionId::WorkspaceMovePaneToNewTab => {
                let active = self.tabs.active_id();
                if !self.move_pane_to_new_tab(active, window, cx) {
                    return false;
                }
            }
            KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                self.navigate_tab_or_nudge(action == KeymapActionId::TabsNext, window, cx);
            }
            KeymapActionId::TabsSwitchToNth => self.switch_to_nth_or_nudge(event, window, cx),
            focus if FOCUS_ACTIONS.contains(&focus) => {
                let active = self.tabs.active_id();
                if let Some(id) = self.splits.focus_target(active, focus) {
                    self.focus_pane(id, window, cx);
                } else {
                    self.nudge_active_tab(cx);
                }
            }
            _ => return false,
        }
        true
    }
}
