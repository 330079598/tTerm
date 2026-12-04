//! The SFTP drawer's place in the window: its title-bar button, the docked
//! row it shares with the panes, and the keys that drive it.
//!
//! The panes are rendered exactly as before. The drawer is only appended to
//! their row, so opening or closing it never rebuilds a terminal view or
//! changes a split.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, KeyDownEvent, Stateful, Window, div};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::services::AppServices;
use tterm_ui::components::icons::FOLDER;
use tterm_ui::tokens::theme::Theme;

use crate::app_window::chrome::actions::action_button;
use crate::locale::Locale;
use crate::sftp_drawer::panel::{CloseHook, SftpDrawerView};

use super::Prototype;

/// The title-bar button that toggles the active SSH tab's drawer.
pub const TOGGLE_BUTTON_ID: &str = "sftp-toggle-button";

impl Prototype {
    /// The title-bar entry beside Port Forwarding. It is dimmed on a tab that
    /// has no SSH session, because only an SSH tab can open a drawer.
    pub(super) fn sftp_toggle_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.sftp_text(cx, keys::sftp::TOGGLE_TOOLTIP);
        let button = action_button(TOGGLE_BUTTON_ID, label, FOLDER, self.ui.theme);
        if self.sftp_target().is_none() {
            return button.opacity(0.4);
        }
        button.on_click(cx.listener(|this, _, window, cx| this.toggle_active_sftp(window, cx)))
    }

    /// Points the drawer at the active tab before the row is drawn.
    pub(super) fn sync_sftp_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        let target = self.sftp_target();
        drawer.update(cx, |drawer, cx| drawer.sync_tab(target, cx));
    }

    /// Opens or closes the active SSH tab's drawer. Closing returns the
    /// keyboard to the pane that had it, so typing continues where it left off.
    pub(super) fn toggle_active_sftp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((tab_id, connection)) = self.sftp_target() else {
            return;
        };
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        let open = drawer.update(cx, |drawer, cx| {
            drawer.toggle(tab_id, connection, window, cx)
        });
        if !open {
            self.focus_active_pane(window, cx);
        }
        cx.notify();
    }

    /// Returns the keyboard to the active pane after the drawer closed
    /// itself. The drawer already updated its controller, so this must not
    /// update the drawer again.
    pub(super) fn restore_sftp_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Draws the panes beside the drawer while the active tab has one open.
    pub(super) fn workspace_with_sftp(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.sync_sftp_active_tab(cx);
        let row = div().size_full().flex().min_w_0().min_h_0().child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(self.workspace_panes(window, cx)),
        );
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return row;
        };
        if drawer.read(cx).is_open() {
            row.child(drawer)
        } else {
            row
        }
    }

    /// Routes one SFTP event to the drawer. The window forwards every event the
    /// core runtime emits, so a deletion's progress and completion reach the
    /// drawer that started it even while another tab is in sight.
    pub(super) fn handle_sftp_event(&mut self, event: &SftpEvent, cx: &mut Context<Self>) {
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        drawer.update(cx, |drawer, cx| {
            drawer.handle_sftp_event(event, cx);
        });
    }

    /// The window-level layer with the open SFTP dialog or row menu, if any.
    ///
    /// It is mounted at the window root rather than beside the drawer, because
    /// a modal must cover the whole window and a menu opened near the drawer's
    /// edge must not be clipped by its width.
    pub(super) fn sftp_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let drawer = self.ui.sftp_drawer.clone()?;
        drawer.update(cx, |drawer, cx| drawer.overlay(window, cx))
    }

    /// Handles the SFTP chords the drawer owns, returning whether the key was
    /// consumed. The drawer takes its navigation chords only while it has
    /// focus, because a terminal binds the same combinations.
    pub(super) fn handle_sftp_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return false;
        };
        // A dialog or menu above the drawer takes Escape before the drawer
        // does; otherwise Escape would return the keyboard to the pane while
        // a modal is still on screen.
        if event.keystroke.key == "escape"
            && drawer.update(cx, |drawer, cx| drawer.dismiss_overlay(window, cx))
        {
            return true;
        }
        let focused = drawer.read(cx).has_focus(window);
        if event.keystroke.key == "escape" && focused {
            // The path field closes itself; Escape only leaves the drawer
            // when the field is not the thing being edited. Selection mode
            // is left next, matching the WebView's Escape order, and only
            // then does the keyboard return to the pane.
            if drawer.read(cx).is_editing_path() {
                return false;
            }
            if drawer.update(cx, |drawer, cx| drawer.exit_selection_mode(cx)) {
                return true;
            }
            self.focus_active_pane(window, cx);
            return true;
        }
        let Some(action) = self.factory.keymap.action_for(event) else {
            return false;
        };
        match action {
            KeymapActionId::SftpToggle => {
                self.toggle_active_sftp(window, cx);
                true
            }
            KeymapActionId::SftpFocusPath
            | KeymapActionId::SftpBack
            | KeymapActionId::SftpForward
            | KeymapActionId::SftpUp
            | KeymapActionId::SftpSelectAll
            | KeymapActionId::SftpPasteUpload => {
                if !focused || drawer.read(cx).is_editing_path() {
                    return false;
                }
                drawer.update(cx, |drawer, cx| drawer.handle_action(action, window, cx))
            }
            _ => false,
        }
    }

    fn sftp_target(&self) -> Option<(String, PtyConnectionOptions)> {
        let binding = self.tabs.active().binding.as_ref()?;
        let connection = binding.sftp_connection()?;
        Some((binding.tab_id().to_owned(), connection))
    }

    fn focus_active_pane(&self, window: &mut Window, cx: &mut App) {
        let focus = self.tabs.active().view.read(cx).focus_handle();
        focus.focus(window, cx);
    }

    fn sftp_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an SFTP label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Builds the window's drawer and points its close button back at the window,
/// which is the only place that can restore the pane's focus.
pub(super) fn new_drawer(
    locale: Entity<Locale>,
    theme: Theme,
    services: Arc<AppServices>,
    cx: &mut Context<Prototype>,
) -> Entity<SftpDrawerView> {
    let drawer = cx.new(|cx| SftpDrawerView::live(locale, theme, services, cx));
    let workspace = cx.weak_entity();
    let hook: CloseHook = Rc::new(move |window, cx| {
        let _ = workspace.update(cx, |prototype, cx| {
            prototype.restore_sftp_focus(window, cx);
        });
    });
    drawer.update(cx, |drawer, _| drawer.set_close_hook(hook));
    drawer
}
