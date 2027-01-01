//! The SFTP drawer's place in the window: the keys that drive it and the
//! strip of terminal that stays visible above it.
//!
//! The panes are rendered exactly as before. The drawer is an overlay inside
//! the active SSH pane, so opening or closing it never rebuilds a terminal
//! view or changes a split.

use std::rc::Rc;
use std::sync::Arc;

use crate::sftp_drawer::dialog_state::SftpDialogState;
use crate::sftp_drawer::external_state::ExternalEditConfirmKind;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, KeyDownEvent, Window, div, px, relative};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::events::sftp::SftpEvent;
use tterm_core::events::sftp::external::EditStatus;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::services::AppServices;
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::app::injection::{InjectionPayload, InjectionScope};
use crate::app_window::chrome::shell;
use crate::locale::Locale;
use crate::sftp_drawer::panel::{CdHook, CloseHook, OpenRemoteFileHook, SftpDrawerView, ToastHook};

use crate::app::window::Prototype;
use crate::app::window::chrome::toast::ToastCenter;
use crate::app::window::remote::remote_editor_tabs::FrontTab;

/// The transparent strip of terminal left above an open drawer.
pub const PEEK_BACKDROP_ID: &str = "sftp-peek-backdrop";
/// The box the open drawer fills, below that strip.
pub const DRAWER_OVERLAY_ID: &str = "sftp-drawer-overlay";

impl Prototype {
    /// Points the drawer at the active tab before the row is drawn.
    ///
    /// The shell's newest directory report is forwarded on every render, so
    /// follow mode moves the drawer as soon as the terminal changes
    /// directory. The drawer stores it and repaints only when it changed.
    pub(in crate::app::window) fn sync_sftp_active_tab(&mut self, cx: &mut Context<Self>) {
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        let target = self.sftp_target();
        let cwd = self
            .tabs
            .active()
            .binding
            .as_ref()
            .and_then(|binding| binding.remote_cwd());
        // The row menu names the configured editor and the spinners follow the
        // agent indicator, so the drawer follows the settings on every render
        // rather than only when a tab changes.
        let config = self.factory.config.read(cx).config();
        let editor = config.sftp_external_editor.clone();
        let working = WorkingStyle::from_id(&config.tab_agent_indicator.working);
        drawer.update(cx, |drawer, cx| {
            drawer.sync_tab(target, cx);
            drawer.sync_terminal_cwd(cwd, cx);
            drawer.set_external_editor(&editor, cx);
            drawer.set_working_style(working, cx);
        });
    }

    /// Opens or closes the active SSH tab's drawer. Closing returns the
    /// keyboard to the pane that had it, so typing continues where it left off.
    pub(in crate::app::window) fn toggle_active_sftp(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(in crate::app::window) fn restore_sftp_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    /// Closes the active tab's drawer and gives the keyboard back to its
    /// pane. A drawer that is already closed only takes the focus.
    pub(in crate::app::window) fn close_active_sftp(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sftp_drawer_open(cx) {
            self.toggle_active_sftp(window, cx);
        }
        self.focus_active_pane(window, cx);
    }

    /// Whether the active tab's drawer is on screen.
    pub(in crate::app::window) fn sftp_drawer_open(&self, cx: &App) -> bool {
        self.ui
            .sftp_drawer
            .as_ref()
            .is_some_and(|drawer| drawer.read(cx).is_open())
    }

    /// Whether `tab_id` shows the drawer. A pane that is not the active tab
    /// never does, because the drawer follows the tab in sight.
    pub(in crate::app::window) fn sftp_drawer_open_for(&self, tab_id: usize, cx: &App) -> bool {
        self.tabs.active_id() == tab_id && self.sftp_drawer_open(cx)
    }

    /// The transparent strip of terminal above an open drawer. A click on it
    /// closes the drawer and returns the keyboard to the terminal, which is
    /// what the WebView's `terminal-host` mouse-down handler does.
    pub(in crate::app::window) fn sftp_peek_backdrop(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(PEEK_BACKDROP_ID)
            .debug_selector(|| PEEK_BACKDROP_ID.to_string())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(relative(0.05))
            // The terminal behind the strip must not see this click too: it
            // would start a selection and take the keyboard before the handler
            // below returns the keyboard itself.
            .occlude()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus_pane(tab_id, window, cx);
                this.close_active_sftp(window, cx);
            }))
    }

    /// The box an open drawer fills: the pane's full width, from just below
    /// the strip of terminal down to the bottom, as `.sftp-drawer` sits.
    ///
    /// When the window blurs, the box records its top edge so the terminal
    /// behind it can mask out everything the drawer covers.
    pub(in crate::app::window) fn sftp_drawer_overlay(
        &self,
        drawer: Entity<SftpDrawerView>,
        top_edge: Option<crate::app::window::session::split_ui::sftp_clip::TopEdgeSlot>,
        cx: &App,
    ) -> impl IntoElement {
        let (window_blur, window_blur_cells, opacity_percent) = {
            let saved = self.factory.config.read(cx).config();
            (
                saved.window_blur,
                saved.window_blur_cells,
                saved.window_opacity_percent,
            )
        };
        let overlay = div()
            .debug_selector(|| DRAWER_OVERLAY_ID.to_string())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .top(relative(0.05))
            // The sheet covers the terminal, so a click, a wheel or a drag on
            // it belongs to the drawer and never reaches the view below.
            .occlude()
            .when(window_blur && window_blur_cells, |overlay| {
                // The pane underneath no longer paints a background and the
                // terminal is masked out below the drawer, so the sheet carries the
                // blur tint itself.
                overlay.bg(hsla(
                    self.ui.theme.colors.background,
                    shell::content_alpha(true, opacity_percent),
                ))
            })
            .child(drawer);
        match top_edge {
            Some(slot) => {
                crate::app::window::session::split_ui::sftp_clip::track_top_edge(overlay, slot)
                    .into_any_element()
            }
            None => overlay.into_any_element(),
        }
    }

    /// Draws the panes. The open drawer is an overlay inside the active pane,
    /// so this only points the drawer at the tab in sight.
    ///
    /// A remote editor in front replaces the panes instead of covering them,
    /// so the session behind it keeps its PTY, its binding and its scrollback
    /// without anything of its own being rebuilt.
    pub(in crate::app::window) fn workspace_with_sftp(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        if let FrontTab::RemoteEditor(id) = self.front_tab()
            && let Some(view) = self.remote_editors.active_view()
        {
            // The editor replaces the panes instead of covering them, so the
            // session behind it keeps every byte it already showed.
            return div()
                .debug_selector(move || format!("workspace-remote-editor-{id}"))
                .size_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .child(view);
        }
        self.sync_sftp_active_tab(cx);
        // The strip's own band has to be reserved in the terminal view before the
        // panes draw it, so a pin or unpin lands on the same frame as the strip.
        self.sync_connection_header_insets(cx);
        self.workspace_panes(window, cx)
    }

    /// Routes one SFTP event to the drawer and to the window's transfer
    /// manager. The window forwards every event the core runtime emits, so a
    /// deletion's progress and completion reach the drawer that started it even
    /// while another tab is in sight, and the manager keeps the transfer when
    /// the drawer that started it is closed.
    pub(in crate::app::window) fn handle_sftp_event(
        &mut self,
        event: &SftpEvent,
        cx: &mut Context<Self>,
    ) {
        self.handle_transfer_sftp_event(event, cx);
        let Some(drawer) = self.ui.sftp_drawer.clone() else {
            return;
        };
        // A remote conflict reverts Uploading to Modified. Only a filesystem
        // change may start an upload, or a conflict would retry indefinitely.
        let reverted_upload = matches!(event,SftpEvent::ExternalEditChanged(edit)
            if edit.status==EditStatus::Modified && drawer.read(cx).controller()
                .with_state(&edit.tab_id,|state|state.external.find(&edit.id)
                    .is_some_and(|previous|previous.status==EditStatus::Uploading))==Some(true));
        let handled = drawer.update(cx, |drawer, cx| drawer.handle_sftp_event(event, cx));
        if handled
            && !reverted_upload
            && let SftpEvent::ExternalEditChanged(edit) = event
            && edit.status == EditStatus::Modified
        {
            let controller = drawer.read(cx).controller();
            // A background editor belongs to its original session even after a tab switch.
            if self.factory.config.read(cx).config().sftp_external_upload == "auto" {
                if let Some(connection) = self
                    .tabs
                    .ordered()
                    .filter_map(|(_, tab)| tab.binding.as_ref())
                    .find(|binding| binding.tab_id() == edit.tab_id)
                    .and_then(|binding| binding.sftp_connection())
                {
                    controller.upload_external_edit(
                        &edit.tab_id,
                        connection,
                        edit.id.clone(),
                        false,
                    );
                }
            } else if controller.with_state(&edit.tab_id, |state| state.dialog.is_none())
                == Some(true)
            {
                controller.open_dialog(
                    &edit.tab_id,
                    SftpDialogState::external_confirm(ExternalEditConfirmKind::UploadModified {
                        edit: edit.clone(),
                    }),
                );
            }
        }
    }

    /// The window-level layer with the open SFTP dialog or row menu, if any.
    ///
    /// It is mounted at the window root rather than beside the drawer, because
    /// a modal must cover the whole window and a menu opened near the drawer's
    /// edge must not be clipped by its width.
    pub(in crate::app::window) fn sftp_overlay(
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
    pub(in crate::app::window) fn handle_sftp_key(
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
        // A focused search field owns Escape: it closes the box instead of
        // handing the keyboard back to the pane.
        if event.keystroke.key == "escape" && drawer.read(cx).is_editing_search(window, cx) {
            drawer.update(cx, |drawer, cx| drawer.close_search(window, cx));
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
                if !focused
                    || drawer.read(cx).is_editing_path()
                    || (action == KeymapActionId::SftpPasteUpload
                        && (!self
                            .factory
                            .config
                            .read(cx)
                            .config()
                            .sftp_paste_upload_enabled
                            || drawer.read(cx).is_editing_search(window, cx)))
                {
                    return false;
                }
                drawer.update(cx, |drawer, cx| drawer.handle_action(action, window, cx))
            }
            _ => false,
        }
    }

    /// Writes `cd <path>` into the active tab's shell, which is what the
    /// drawer's open-in-terminal button asks for.
    ///
    /// A program holding the shell would read the line as its own input, so a
    /// shell that has reported its directory and is not at a prompt refuses.
    /// A shell that never reported a directory most likely runs without shell
    /// integration, and its prompt is exactly where the line belongs, so it is
    /// never blocked on that account.
    fn cd_in_terminal(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), String> {
        let tab = self.tabs.active();
        let Some(binding) = tab.binding.as_ref() else {
            return Err("The terminal is no longer open.".to_owned());
        };
        if binding.remote_cwd().is_some() && !binding.is_at_prompt() {
            return Err(self.sftp_text(cx, keys::sftp::ERROR_TERMINAL_BUSY));
        }
        binding.inject_input(
            InjectionPayload::CdDirectory(path),
            InjectionScope::LocalOnly,
        )?;
        // The drawer closes itself once the line is written, so the shell that
        // is about to change directory already holds the keyboard.
        let focus = tab.view.read(cx).focus_handle();
        focus.focus(window, cx);
        Ok(())
    }

    fn sftp_target(&self) -> Option<(String, PtyConnectionOptions)> {
        let binding = self.tabs.active().binding.as_ref()?;
        let connection = binding.sftp_connection()?;
        Some((binding.tab_id().to_owned(), connection))
    }

    /// Gives the keyboard to the active pane's terminal.
    pub(in crate::app::window) fn focus_active_pane(&self, window: &mut Window, cx: &mut App) {
        let focus = self.tabs.active().view.read(cx).focus_handle();
        focus.focus(window, cx);
    }

    /// Translates one SFTP label in the window's current language.
    pub(in crate::app::window) fn sftp_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an SFTP label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Builds the window's drawer and points its close button back at the window,
/// which is the only place that can restore the pane's focus.
pub(in crate::app::window) fn new_drawer(
    locale: Entity<Locale>,
    theme: Theme,
    services: Arc<AppServices>,
    toast_center: Entity<ToastCenter>,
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
    let cd_workspace = cx.weak_entity();
    let cd_hook: CdHook = Rc::new(move |path, window, cx| {
        match cd_workspace.update(cx, |prototype, cx| {
            prototype.cd_in_terminal(path, window, cx)
        }) {
            Ok(result) => result,
            Err(_) => Err("The window that owns the terminal is gone.".to_owned()),
        }
    });
    drawer.update(cx, |drawer, _| drawer.set_cd_hook(cd_hook));
    let controller = drawer.read(cx).controller();
    let editor_workspace = cx.weak_entity();
    let editor_controller = Arc::clone(&controller);
    let open_remote_file_hook: OpenRemoteFileHook = Rc::new(move |request, window, cx| {
        // The operations are read when a file opens rather than when the
        // drawer is built, so a test that installed its own answers is what
        // the tab runs.
        let operations = editor_controller.editor_operations();
        editor_workspace
            .update(cx, |prototype, cx| {
                prototype.open_remote_editor_tab(
                    &request.source_tab_id,
                    &request.connection,
                    &request.entry,
                    operations,
                    window,
                    cx,
                )
            })
            .unwrap_or(false)
    });
    drawer.update(cx, |drawer, _| {
        drawer.set_open_remote_file_hook(open_remote_file_hook)
    });
    // The hook owns the window's toast stack rather than reaching back through
    // the prototype, which is already borrowed while the drawer is built.
    let toast_hook: ToastHook = Rc::new(move |variant, title, description, cx| {
        toast_center.update(cx, |center, cx| {
            center.push(variant, title, description, cx);
        });
    });
    drawer.update(cx, |drawer, _| drawer.set_toast_hook(toast_hook));
    drawer
}
