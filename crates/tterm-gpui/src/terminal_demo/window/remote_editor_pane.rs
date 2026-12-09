//! One remote file, edited in a workspace tab of its own.
//!
//! The tab reuses the SFTP drawer's open and save requests through
//! [`RemoteFileEditorOperations`], but it keeps its text and its code editor
//! to itself: the drawer's dialog state is not involved, so a tab switch
//! leaves the file, its unsaved text and its caret exactly where they were.
//! The tab starts no session, so reading or saving it never opens a PTY.

use std::sync::Arc;

use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Div, Entity, FocusHandle, FontWeight, Render, Role, Stateful, Subscription, Task,
    Window, div, px,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{ROTATE_CCW, SAVE, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::Locale;
use crate::sftp_drawer::controller::edit::RemoteFileEditorOperations;
use crate::sftp_drawer::edit_state::{
    LoadedRemoteFile, RemoteFileEditState, RemoteFileEditStatus, language_for,
};
use crate::sftp_drawer::operations::extra::{
    SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};

/// The editor pane's automation selector.
pub(super) const REMOTE_EDITOR_PANE_ID: &str = "remote-editor-pane";
/// The pane's code-editor selector.
pub(super) const REMOTE_EDITOR_EDITOR_ID: &str = "remote-editor-editor";
/// The pane's save-button selector.
pub(super) const REMOTE_EDITOR_SAVE_ID: &str = "remote-editor-save";
/// The pane's reload-button selector.
pub(super) const REMOTE_EDITOR_RELOAD_ID: &str = "remote-editor-reload";

const ICON_SIZE: f32 = 14.0;
const CODE_TEXT_SIZE: f32 = 13.0;
const BADGE_TEXT: f32 = 11.0;

/// Everything a new editor tab needs before it can read its file.
pub(super) struct RemoteFileEditorInit {
    /// The session whose connection reads and saves the file.
    pub source_tab_id: String,
    /// The connection as the drawer acts as it, root through sudo included.
    pub connection: PtyConnectionOptions,
    /// The file's path on the server.
    pub path: String,
    /// The file's own name, without its folder.
    pub file_name: String,
    /// Whether the file is read and saved as root.
    pub as_root: bool,
    /// The window's language.
    pub locale: Entity<Locale>,
    /// The window's theme.
    pub theme: Theme,
    /// The requests the tab runs, and the runtime they run on.
    pub operations: RemoteFileEditorOperations,
    /// The workspace's answer to the close question's Discard.
    pub close: RemoteEditorCloseHook,
    /// Tells the workspace what the tab's canonical metadata now says.
    pub metadata: RemoteEditorMetadataHook,
}

/// Removes the editor tab the close question asked about.
pub(super) type RemoteEditorCloseHook = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// Writes one change of a tab's canonical metadata into the saved tab the
/// workspace keeps.
///
/// The workspace is held weakly, so a tab cannot keep it alive through the
/// collection that owns the tab.
pub(super) type RemoteEditorMetadataHook =
    std::rc::Rc<dyn Fn(RemoteEditorMetadataUpdate, &mut App)>;

/// The file metadata a load put in the tab, mirroring the answer the
/// WebView's `sftp_open_file_for_edit` call receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteEditorFileMetadata {
    /// The file's own name, which also becomes the tab's title.
    pub file_name: String,
    /// The path the server normalized the file to.
    pub path: String,
    /// When the server last changed the file, in milliseconds.
    pub modified_at: Option<i64>,
    /// The file's size in bytes.
    pub size: u64,
}

/// One change to a remote editor tab's canonical metadata, as the WebView's
/// `onTabUpdate` calls make it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum RemoteEditorMetadataUpdate {
    /// The text changed, so `isModified` follows it. Typing says nothing
    /// about the file on the server, so its size stays where it was.
    Dirty {
        /// Whether the text has changes the server does not have.
        is_modified: bool,
    },
    /// A load succeeded: the tab takes the file's name, path and version.
    Loaded(RemoteEditorFileMetadata),
    /// A save succeeded: the file's version moved, and `isModified` follows
    /// the text that was left when the answer arrived.
    Saved {
        /// When the server last changed the file, in milliseconds.
        modified_at: Option<i64>,
        /// The file's size in bytes after the write.
        size: u64,
        /// Whether the text still has changes the server does not have.
        is_modified: bool,
    },
}

/// One remote file open in a workspace tab.
///
/// The text belongs to this tab, not to the drawer: the drawer only hands the
/// tab its connection when the file is opened.
pub(super) struct RemoteFileEditorView {
    source_tab_id: String,
    connection: PtyConnectionOptions,
    state: RemoteFileEditState,
    editor: Entity<EditorState>,
    /// The text last written into the code editor, so a frame that changed
    /// nothing copies nothing and the caret stays put.
    synced: String,
    /// The focus of the loading line, before the code editor is on screen.
    focus: FocusHandle,
    /// Whether this tab is the one the workspace shows.
    active: bool,
    locale: Entity<Locale>,
    theme: Theme,
    /// The requests the tab runs, and the runtime they run on.
    operations: RemoteFileEditorOperations,
    /// Removes this tab when the close question's Discard is chosen.
    close: RemoteEditorCloseHook,
    /// Writes the tab's canonical metadata in the workspace.
    metadata: RemoteEditorMetadataHook,
    /// The `isModified` the canonical tab already carries, so a keystroke
    /// that leaves the answer as it was publishes nothing.
    reported_dirty: bool,
    /// The load or save whose answer is still expected; dropping one cancels
    /// the wait for its answer.
    load_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    _editor_events: Subscription,
}

impl RemoteFileEditorView {
    /// Builds the tab and starts reading its file.
    pub(super) fn new(
        init: RemoteFileEditorInit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let RemoteFileEditorInit {
            source_tab_id,
            connection,
            path,
            file_name,
            as_root,
            locale,
            theme,
            operations,
            close,
            metadata,
        } = init;
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language_for(&file_name))
                .default_value(String::new())
        });
        let subscription = cx.subscribe_in(
            &editor,
            window,
            |this, editor, event: &InputEvent, _window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let content = editor.read(cx).value().to_string();
                this.state.set_content(content.clone());
                // The editor holds the newest text, so the next frame pushes
                // nothing back into it and the caret stays where it was.
                this.synced = content;
                this.publish_dirty(cx);
                cx.notify();
            },
        );
        let focus = cx.focus_handle();
        let mut view = Self {
            source_tab_id,
            connection,
            state: RemoteFileEditState::loading(path, file_name, as_root),
            editor,
            synced: String::new(),
            focus,
            active: false,
            locale,
            theme,
            operations,
            close,
            metadata,
            reported_dirty: false,
            load_task: None,
            save_task: None,
            _editor_events: subscription,
        };
        view.start_load(window, cx);
        view
    }

    /// The file's path on the server, as the last load named it.
    pub(super) fn path(&self) -> &str {
        &self.state.path
    }

    /// The file's own name, without its folder.
    pub(super) fn file_name(&self) -> &str {
        &self.state.file_name
    }

    /// Whether the text has changes the server does not have.
    pub(super) fn is_dirty(&self) -> bool {
        self.state.is_dirty()
    }

    /// Whether the file was opened as root.
    #[cfg(test)]
    pub(super) fn as_root(&self) -> bool {
        self.state.as_root
    }

    /// Whether the file is still being read.
    #[cfg(test)]
    pub(super) fn is_loading(&self) -> bool {
        self.state.loading
    }

    /// The editor state this tab shows, which a test reads the text and the
    /// caret from.
    #[cfg(test)]
    pub(super) fn state(&self) -> &RemoteFileEditState {
        &self.state
    }

    /// The code editor this tab keeps.
    #[cfg(test)]
    pub(super) fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// Makes this tab the workspace's content and gives it the keyboard.
    pub(super) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = true;
        self.restore_focus(window, cx);
        cx.notify();
    }

    /// Gives the keyboard back to the part of the tab that can take it.
    ///
    /// While the file is still being read there is no text to type into, so
    /// the tab's own handle takes the keys; once it has text the code editor
    /// does.
    pub(super) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if self.state.loading {
            self.focus.focus(window, cx);
        } else {
            self.focus_editor(window, cx);
        }
    }

    /// Whether the tab's own handle holds the keyboard, which it does while
    /// the file is still being read.
    #[cfg(test)]
    pub(super) fn has_tab_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Notes that another tab is in front; the text and caret stay.
    pub(super) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.active = false;
        cx.notify();
    }

    /// Repaints the tab after the window's theme changed.
    pub(super) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Reads the file again, keeping whatever the tab shows until the answer
    /// arrives.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.loading || self.state.saving {
            return;
        }
        self.state.loading = true;
        self.state.error = None;
        self.start_load(window, cx);
        cx.notify();
    }

    /// Asks to close the tab: `true` when it may go, `false` when unsaved
    /// changes raised the question [`Self::cancel_close`] drops.
    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        let may_close = self.state.request_close();
        if !may_close {
            cx.notify();
        }
        may_close
    }

    /// Drops the question a close raised, so the tab and its text stay.
    pub(super) fn cancel_close(&mut self, cx: &mut Context<Self>) {
        self.state.cancel_close();
        cx.notify();
    }

    /// Writes the tab's text over its remote file.
    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(baseline) = self.state.begin_save() else {
            return;
        };
        let request = SftpSaveEditedFileRequest {
            tab_id: self.source_tab_id.clone(),
            connection: self.connection.clone(),
            path: self.state.path.clone(),
            content: self.state.content.clone(),
            baseline,
        };
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let save = Arc::clone(&self.operations.save);
        self.operations.runtime.spawn(async move {
            let outcome = (save)(request).await;
            let _ = sender.send(outcome);
        });
        self.save_task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |view, _, cx| {
                match outcome {
                    Ok(version) => {
                        view.state.apply_saved_version(version);
                        let is_modified = view.state.is_dirty();
                        view.publish(
                            RemoteEditorMetadataUpdate::Saved {
                                modified_at: version.modified_at,
                                size: version.size,
                                is_modified,
                            },
                            cx,
                        );
                    }
                    // A failed save leaves the changes unsaved, so the
                    // canonical tab keeps the marker the text already set.
                    Err(error) => view.state.apply_save_error(error),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Starts a read of the file the tab names.
    fn start_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let request = SftpOpenFileForEditRequest {
            tab_id: self.source_tab_id.clone(),
            connection: self.connection.clone(),
            path: self.state.path.clone(),
        };
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let load = Arc::clone(&self.operations.load);
        self.operations.runtime.spawn(async move {
            let outcome = (load)(request).await;
            let _ = sender.send(outcome);
        });
        self.load_task = Some(cx.spawn_in(window, async move |this, cx| {
            let Ok(outcome) = receiver.await else {
                return;
            };
            let _ = this.update_in(cx, |view, window, cx| {
                view.apply_loaded(outcome, window, cx)
            });
        }));
    }

    /// Takes the file the backend read, or why it could not be read.
    fn apply_loaded(
        &mut self,
        outcome: Result<LoadedRemoteFile, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match outcome {
            Ok(file) => {
                let metadata = RemoteEditorFileMetadata {
                    file_name: file.file_name.clone(),
                    path: file.path.clone(),
                    modified_at: file.modified_at,
                    size: file.size,
                };
                self.state.apply_loaded_file(file);
                self.publish(RemoteEditorMetadataUpdate::Loaded(metadata), cx);
                let content = self.state.content.clone();
                self.synced.clone_from(&content);
                self.editor
                    .update(cx, |editor, cx| editor.set_value(content, window, cx));
                if self.active {
                    self.focus_editor(window, cx);
                }
            }
            Err(error) => self.state.apply_load_error(error),
        }
        cx.notify();
    }

    /// Writes one change of the canonical metadata into the workspace that
    /// owns the saved tab, and remembers the unsaved marker it now carries.
    fn publish(&mut self, update: RemoteEditorMetadataUpdate, cx: &mut App) {
        self.reported_dirty = match &update {
            RemoteEditorMetadataUpdate::Dirty { is_modified } => *is_modified,
            RemoteEditorMetadataUpdate::Loaded(_) => false,
            RemoteEditorMetadataUpdate::Saved { is_modified, .. } => *is_modified,
        };
        (self.metadata)(update, cx);
    }

    /// Publishes the unsaved marker once a change moved it, leaving the size
    /// the server last reported alone.
    fn publish_dirty(&mut self, cx: &mut App) {
        let is_modified = self.state.is_dirty();
        if self.reported_dirty == is_modified {
            return;
        }
        self.publish(RemoteEditorMetadataUpdate::Dirty { is_modified }, cx);
    }

    /// Gives the keyboard to the code editor.
    fn focus_editor(&self, window: &mut Window, cx: &mut App) {
        self.editor
            .update(cx, |editor, cx| editor.focus(window, cx));
    }

    /// Writes the tab's text into the editor when the tab changed it itself,
    /// as a load or a reload does.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.loading || self.state.content == self.synced {
            return;
        }
        self.synced.clone_from(&self.state.content);
        let content = self.synced.clone();
        self.editor
            .update(cx, |editor, cx| editor.set_value(content, window, cx));
    }

    /// Translates one label in the window's current language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale
            .read(cx)
            .text(key)
            .unwrap_or_else(|_| key.as_str().to_owned())
    }

    /// Whether the save button may write the file: it needs changes the
    /// server does not have and a version to write over.
    fn can_save(&self) -> bool {
        self.state.is_dirty()
            && !self.state.loading
            && !self.state.saving
            && self.state.baseline.is_some()
    }

    /// The header's buttons, which start a request on the tab's own file.
    fn tools(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let reload_label = self.text(cx, keys::sftp::REMOTE_EDITOR_RELOAD);
        let save_label = self.text(cx, keys::sftp::REMOTE_EDITOR_SAVE);
        let save_allowed = self.can_save();
        let mut reload = self
            .header_button(
                REMOTE_EDITOR_RELOAD_ID,
                &reload_label,
                Variant::Outline,
                self.state.loading,
            )
            .role(Role::Button)
            .aria_label(reload_label)
            .child(icon(ROTATE_CCW, hsla(colors.foreground, 1.0), ICON_SIZE));
        if !self.state.loading {
            reload = reload
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.reload(window, cx)));
        }
        let mut save = self
            .header_button(
                REMOTE_EDITOR_SAVE_ID,
                &save_label,
                Variant::Default,
                !save_allowed,
            )
            .role(Role::Button)
            .aria_label(save_label)
            .child(icon(SAVE, hsla(colors.primary_foreground, 1.0), ICON_SIZE));
        if save_allowed {
            save = save
                .cursor_pointer()
                .on_click(cx.listener(|this, _, window, cx| this.save(window, cx)));
        }
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0))
            .child(self.status_pill(cx))
            .child(reload)
            .child(save)
    }

    /// One header button, faded while it does nothing.
    fn header_button(
        &self,
        id: &'static str,
        label: &str,
        variant: Variant,
        disabled: bool,
    ) -> Stateful<Div> {
        button(
            id,
            label.to_owned(),
            variant,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .opacity(if disabled { 0.5 } else { 1.0 })
    }

    /// The line that says whether the server has what the tab holds.
    fn status_pill(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let (text, color) = match self.state.status() {
            RemoteFileEditStatus::Saving => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_SAVING),
                colors.primary,
            ),
            RemoteFileEditStatus::Loading => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_LOADING_SHORT),
                colors.muted_foreground,
            ),
            RemoteFileEditStatus::Dirty => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_UNSAVED),
                colors.warning,
            ),
            RemoteFileEditStatus::Saved => (
                self.text(cx, keys::sftp::REMOTE_EDITOR_SAVED),
                colors.success,
            ),
        };
        div()
            .id("remote-editor-status")
            .debug_selector(|| "remote-editor-status".to_owned())
            .flex_none()
            .min_w(px(84.0))
            .flex()
            .justify_end()
            .text_size(px(12.0))
            .text_color(hsla(color, 1.0))
            .child(text)
    }

    /// The file's name and path, the root badge and the tab's tools.
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let title = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_1()
            .min_w(px(0.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .debug_selector(|| "remote-editor-title".to_owned())
                            .truncate()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(600.0))
                            .child(self.state.file_name.clone()),
                    )
                    .children(self.state.as_root.then(|| {
                        div()
                            .flex_none()
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .bg(hsla(colors.destructive, 0.15))
                            .text_size(px(BADGE_TEXT))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.destructive, 1.0))
                            .child(self.text(cx, keys::sftp::REMOTE_EDITOR_AS_ROOT))
                    })),
            )
            .child(
                div()
                    .debug_selector(|| "remote-editor-path".to_owned())
                    .truncate()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.state.path.clone()),
            );
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(title)
            .child(self.tools(cx))
    }

    /// The loading line, or the code itself.
    fn body(&self, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let body = div().min_h(px(0.0)).flex_1().flex().flex_col();
        if self.state.loading {
            return body.items_center().justify_center().child(
                div()
                    .text_size(px(CODE_TEXT_SIZE))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::sftp::REMOTE_EDITOR_LOADING)),
            );
        }
        body.child(
            div()
                .id(REMOTE_EDITOR_EDITOR_ID)
                .debug_selector(|| REMOTE_EDITOR_EDITOR_ID.to_owned())
                .flex_1()
                .min_h(px(0.0))
                .child(
                    Editor::new(&self.editor)
                        .size_full()
                        .appearance(false)
                        .text_size(px(CODE_TEXT_SIZE)),
                ),
        )
    }

    /// The Keep/Discard question a close with unsaved changes shows below
    /// the text, or `None` when no close waits for an answer.
    fn close_guard(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.state.confirm_close {
            return None;
        }
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_TITLE);
        let description = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_DESCRIPTION);
        let keep_label = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_KEEP);
        let discard_label = self.text(cx, keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_CONFIRM);
        let keep = button(
            "remote-editor-close-keep",
            keep_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| "remote-editor-close-keep".to_owned())
        .role(Role::Button)
        .aria_label(keep_label)
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.cancel_close(cx)));
        let close = self.close.clone();
        let discard = button(
            "remote-editor-close-discard",
            discard_label.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| "remote-editor-close-discard".to_owned())
        .role(Role::Button)
        .aria_label(discard_label)
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, window, cx| (close)(window, cx)));
        Some(
            div()
                .id("remote-editor-close-guard")
                .debug_selector(|| "remote-editor-close-guard".to_owned())
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(16.0))
                .py(px(10.0))
                .border_t(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .bg(hsla(colors.warning, 0.12))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .flex_1()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight(600.0))
                                .text_color(hsla(colors.warning_foreground, 1.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(description),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(8.0))
                        .child(keep)
                        .child(discard),
                ),
        )
    }

    /// The band that shows why the last load or save failed.
    fn error_strip(&self) -> Option<Stateful<Div>> {
        let message = self.state.error.clone()?;
        let colors = self.theme.colors;
        Some(
            div()
                .id("remote-editor-error")
                .debug_selector(|| "remote-editor-error".to_owned())
                .flex_none()
                .role(Role::Alert)
                .px(px(16.0))
                .py(px(8.0))
                .border_b(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message),
        )
    }
}

impl Render for RemoteFileEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editor(window, cx);
        let colors = self.theme.colors;
        div()
            .debug_selector(|| REMOTE_EDITOR_PANE_ID.to_owned())
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .track_focus(&self.focus)
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(self.header(cx))
            .children(self.error_strip())
            .child(self.body(cx))
            .children(self.close_guard(cx))
    }
}
