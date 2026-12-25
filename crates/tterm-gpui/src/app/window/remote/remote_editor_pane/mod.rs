//! One remote file, edited in a workspace tab of its own.
//!
//! The tab reuses the SFTP drawer's open and save requests through
//! [`RemoteFileEditorOperations`], but it keeps its text and its code editor
//! to itself: the drawer's dialog state is not involved, so a tab switch
//! leaves the file, its unsaved text and its caret exactly where they were.
//! The tab starts no session, so reading or saving it never opens a PTY.
//!
//! The text the tab holds is normalized: no leading byte-order mark and `\n`
//! between lines. A load records the format the file used, so the tab compares
//! its text against the text the server sent without a `\r\n` file looking
//! edited, and a save writes the file's own mark and endings back.

use std::sync::Arc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{EditorState, InputEvent};
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, DismissEvent, Entity, FocusHandle, Focusable as _, Render, Subscription, Task,
    Window, div, px,
};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::keymap::config::with_shortcut;
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Locale;
use crate::sftp_drawer::controller::edit::RemoteFileEditorOperations;
use crate::sftp_drawer::edit_state::{LoadedRemoteFile, RemoteFileEditState};
use crate::sftp_drawer::operations::extra::{
    SftpOpenFileForEditRequest, SftpSaveEditedFileRequest,
};
use crate::sftp_drawer::syntax;

mod format;
mod language;
#[cfg(test)]
mod tests;
mod view;

use format::DocumentFormat;
use language::{
    EditorLanguage, LanguageMode, LanguageSelectEvent, LanguageSelectState, language_options,
};

/// The editor pane's automation selector.
pub(in crate::app::window) const REMOTE_EDITOR_PANE_ID: &str = "remote-editor-pane";
/// The pane's code-editor selector.
pub(in crate::app::window) const REMOTE_EDITOR_EDITOR_ID: &str = "remote-editor-editor";
/// The pane's save-button selector.
pub(in crate::app::window) const REMOTE_EDITOR_SAVE_ID: &str = "remote-editor-save";
/// The pane's reload-button selector.
pub(in crate::app::window) const REMOTE_EDITOR_RELOAD_ID: &str = "remote-editor-reload";
/// The pane's language-menu selector.
pub(in crate::app::window) const REMOTE_EDITOR_LANGUAGE_ID: &str = "remote-editor-language";

/// Everything a new editor tab needs before it can read its file.
pub(in crate::app::window) struct RemoteFileEditorInit {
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
    /// The label the editor's connection shows beside the path, when the
    /// connection has one.
    pub connection_label: Option<String>,
    /// The spinner style the loading and saving marks animate with.
    pub working_style: WorkingStyle,
    /// The chord that saves the file, as the Save button's tooltip spells it.
    pub save_shortcut: Option<String>,
    /// The window's language.
    pub locale: Entity<Locale>,
    /// The window's theme.
    pub theme: Theme,
    /// Whether the window blurs behind the tab when it is first drawn.
    pub window_blur: bool,
    /// The requests the tab runs, and the runtime they run on.
    pub operations: RemoteFileEditorOperations,
    /// The workspace's answer to the close question's Discard.
    pub close: RemoteEditorCloseHook,
    /// Tells the workspace what the tab's canonical metadata now says.
    pub metadata: RemoteEditorMetadataHook,
    /// Shows the toasts a load or a save raises, and the one a refused open
    /// raises before any tab exists.
    pub toast: RemoteEditorToastHook,
}

/// Removes the editor tab the close question asked about.
pub(in crate::app::window) type RemoteEditorCloseHook = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// Shows one toast, so a tab never keeps the window strongly.
pub(in crate::app::window) type RemoteEditorToastHook =
    std::rc::Rc<dyn Fn(ToastVariant, String, Option<String>, &mut App)>;

/// Writes one change of a tab's canonical metadata into the saved tab the
/// workspace keeps.
///
/// The workspace is held weakly, so a tab cannot keep it alive through the
/// collection that owns the tab.
pub(in crate::app::window) type RemoteEditorMetadataHook =
    std::rc::Rc<dyn Fn(RemoteEditorMetadataUpdate, &mut App)>;

/// The file metadata a load put in the tab, mirroring the answer the
/// WebView's `sftp_open_file_for_edit` call receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::window) struct RemoteEditorFileMetadata {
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
pub(in crate::app::window) enum RemoteEditorMetadataUpdate {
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
pub(in crate::app::window) struct RemoteFileEditorView {
    source_tab_id: String,
    connection: PtyConnectionOptions,
    /// The label the editor's connection shows beside the path, when it has
    /// one.
    connection_label: Option<String>,
    state: RemoteFileEditState,
    /// The byte-order mark and line endings the file had when it was read,
    /// which a save writes back.
    format: DocumentFormat,
    editor: Entity<EditorState>,
    /// The text last written into the code editor, so a frame that changed
    /// nothing copies nothing and the caret stays put.
    synced: String,
    /// The language choice and detection of this editor.
    language: EditorLanguage,
    /// The searchable language menu shown beside the status pill.
    language_select: Entity<LanguageSelectState>,
    /// The locale and detected grammar the menu labels were built for, so
    /// labels are rebuilt only when one of them changes.
    language_menu_key: (Language, &'static str),
    /// Repaints the tab when the window's language changes.
    _locale_observer: Subscription,
    /// The focus of the loading line, before the code editor is on screen.
    focus: FocusHandle,
    /// Whether this tab is the one the workspace shows.
    active: bool,
    locale: Entity<Locale>,
    theme: Theme,
    /// Whether the window blurs behind it, which makes the pane ground clear.
    window_blur: bool,
    /// The requests the tab runs, and the runtime they run on.
    operations: RemoteFileEditorOperations,
    /// The spinner style the loading and saving marks animate with.
    working_style: WorkingStyle,
    /// The chord that saves the file, as the Save button's tooltip spells it.
    save_shortcut: Option<String>,
    /// Removes this tab when the close question's Discard is chosen.
    close: RemoteEditorCloseHook,
    /// Writes the tab's canonical metadata in the workspace.
    metadata: RemoteEditorMetadataHook,
    /// Shows the toasts a load or a save raises.
    toast: RemoteEditorToastHook,
    /// The `isModified` the canonical tab already carries, so a keystroke
    /// that leaves the answer as it was publishes nothing.
    reported_dirty: bool,
    /// The load or save whose answer is still expected; dropping one cancels
    /// the wait for its answer.
    load_task: Option<Task<()>>,
    save_task: Option<Task<()>>,
    _editor_events: Subscription,
    _language_events: Subscription,
    _language_dismiss: Subscription,
}

impl RemoteFileEditorView {
    /// Builds the tab and starts reading its file.
    pub(in crate::app::window) fn new(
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
            connection_label,
            working_style,
            save_shortcut,
            locale,
            theme,
            window_blur,
            operations,
            close,
            metadata,
            toast,
        } = init;
        syntax::ensure_registered();
        let language = EditorLanguage::new(&path);
        let (menu_items, language_menu_key) = {
            let locale = locale.read(cx);
            (
                language_options(locale, language.detected()),
                (locale.language(), language.detected()),
            )
        };
        let language_select = cx.new(|cx| {
            SelectState::new(menu_items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language.resolved())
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
        let language_events = cx.subscribe_in(
            &language_select,
            window,
            |this, _, event: &LanguageSelectEvent, _, cx| {
                let SelectEvent::Confirm(Some(mode)) = event else {
                    return;
                };
                this.choose_language(LanguageMode::clone(mode), cx);
            },
        );
        let language_dismiss = cx.subscribe_in(
            &language_select,
            window,
            |_, _, _: &DismissEvent, window, cx| {
                // Select emits Dismiss after Confirm too, so this is the one
                // place a menu close returns the keyboard. The check after
                // the defer keeps a late focus from stealing another tab or
                // a control the user clicked instead.
                cx.defer_in(window, |this, window, cx| {
                    if !this.active {
                        return;
                    }
                    if !this
                        .language_select
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                    {
                        return;
                    }
                    this.restore_focus(window, cx);
                });
            },
        );
        let locale_observer = cx.observe_in(&locale, window, |_, _, _, cx| cx.notify());
        let focus = cx.focus_handle();
        let mut view = Self {
            source_tab_id,
            connection,
            connection_label,
            state: RemoteFileEditState::loading(path, file_name, as_root),
            format: DocumentFormat::default(),
            editor,
            synced: String::new(),
            language,
            language_select,
            language_menu_key,
            _locale_observer: locale_observer,
            focus,
            active: false,
            locale,
            theme,
            window_blur,
            operations,
            working_style,
            save_shortcut,
            close,
            metadata,
            toast,
            reported_dirty: false,
            load_task: None,
            save_task: None,
            _editor_events: subscription,
            _language_events: language_events,
            _language_dismiss: language_dismiss,
        };
        view.start_load(window, cx);
        view
    }

    /// The file's path on the server, as the last load named it.
    pub(in crate::app::window) fn path(&self) -> &str {
        &self.state.path
    }

    /// The file's own name, without its folder.
    pub(in crate::app::window) fn file_name(&self) -> &str {
        &self.state.file_name
    }

    /// The connection the file is read and saved over, which a refresh of the
    /// source drawer repeats.
    pub(in crate::app::window) fn connection(&self) -> &PtyConnectionOptions {
        &self.connection
    }

    /// The second header line: the connection's label and the file's path,
    /// or just the path when the connection has no label.
    pub(in crate::app::window) fn subtitle(&self) -> String {
        match self.connection_label.as_deref() {
            Some(label) if !label.is_empty() => format!("{label} · {}", self.state.path),
            _ => self.state.path.clone(),
        }
    }

    /// The header's file name, marked when the tab holds changes the server
    /// does not have.
    pub(in crate::app::window) fn header_title(&self) -> String {
        if self.state.is_dirty() {
            format!("*{}", self.state.file_name)
        } else {
            self.state.file_name.clone()
        }
    }

    /// The Save button's tooltip, with the chord the window binds to saving.
    pub(in crate::app::window) fn save_tooltip(&self, cx: &App) -> String {
        let label = self.text(cx, keys::sftp::REMOTE_EDITOR_SAVE);
        with_shortcut(&label, self.save_shortcut.as_deref())
    }

    /// The root badge's label and tooltip, for the window tests.
    #[cfg(test)]
    pub(in crate::app::window) fn root_badge_labels(&self, cx: &App) -> Option<(String, String)> {
        self.state.as_root.then(|| {
            (
                self.text(cx, keys::sftp::SUDO_ROOT),
                self.text(cx, keys::sftp::REMOTE_EDITOR_AS_ROOT),
            )
        })
    }

    /// Whether the text has changes the server does not have.
    pub(in crate::app::window) fn is_dirty(&self) -> bool {
        self.state.is_dirty()
    }

    /// Whether the file was opened as root.
    #[cfg(test)]
    pub(in crate::app::window) fn as_root(&self) -> bool {
        self.state.as_root
    }

    /// Whether the file is still being read.
    #[cfg(test)]
    pub(in crate::app::window) fn is_loading(&self) -> bool {
        self.state.loading
    }

    /// The editor state this tab shows, which a test reads the text and the
    /// caret from.
    #[cfg(test)]
    pub(in crate::app::window) fn state(&self) -> &RemoteFileEditState {
        &self.state
    }

    /// The code editor this tab keeps.
    #[cfg(test)]
    pub(in crate::app::window) fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// The language state this tab keeps.
    #[cfg(test)]
    fn language(&self) -> &EditorLanguage {
        &self.language
    }

    /// The language menu this tab keeps.
    #[cfg(test)]
    fn language_select(&self) -> &Entity<LanguageSelectState> {
        &self.language_select
    }

    /// Makes this tab the workspace's content and gives it the keyboard.
    pub(in crate::app::window) fn activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.active = true;
        self.restore_focus(window, cx);
        cx.notify();
    }

    /// Gives the keyboard back to the part of the tab that can take it.
    ///
    /// While the file is still being read there is no text to type into, so
    /// the tab's own handle takes the keys; once it has text the code editor
    /// does.
    pub(in crate::app::window) fn restore_focus(&self, window: &mut Window, cx: &mut App) {
        if self.state.loading {
            self.focus.focus(window, cx);
        } else {
            self.focus_editor(window, cx);
        }
    }

    /// Whether the tab's own handle holds the keyboard, which it does while
    /// the file is still being read.
    #[cfg(test)]
    pub(in crate::app::window) fn has_tab_focus(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Notes that another tab is in front; the text and caret stay.
    pub(in crate::app::window) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.active = false;
        cx.notify();
    }

    /// Repaints the tab after the window's theme changed.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    /// Repaints the tab after the window's blur changed its ground.
    pub(in crate::app::window) fn set_window_blur(
        &mut self,
        window_blur: bool,
        cx: &mut Context<Self>,
    ) {
        if self.window_blur == window_blur {
            return;
        }
        self.window_blur = window_blur;
        cx.notify();
    }

    /// Reads the file again, keeping whatever the tab shows until the answer
    /// arrives.
    pub(in crate::app::window) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(in crate::app::window) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        let may_close = self.state.request_close();
        if !may_close {
            cx.notify();
        }
        may_close
    }

    /// Drops the question a close raised, so the tab and its text stay.
    pub(in crate::app::window) fn cancel_close(&mut self, cx: &mut Context<Self>) {
        self.state.cancel_close();
        cx.notify();
    }

    /// Writes the tab's text over its remote file.
    pub(in crate::app::window) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(baseline) = self.state.begin_save() else {
            return;
        };
        // The editor holds normalized text, so the save writes the format the
        // load recorded rather than the editor's own line endings.
        let sent_normalized = self.state.content.clone();
        let sent_raw = self.format.encode(&sent_normalized);
        let request = SftpSaveEditedFileRequest {
            tab_id: self.source_tab_id.clone(),
            connection: self.connection.clone(),
            path: self.state.path.clone(),
            content: sent_raw.clone(),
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
                        // What the server holds is the bytes that were sent,
                        // whatever the text says now, so the format follows
                        // those bytes.
                        view.format.mark_saved(&sent_normalized, &sent_raw);
                        view.state.apply_saved_version(version);
                        let is_modified = view.state.is_dirty();
                        let title = view.text(cx, keys::sftp::REMOTE_EDITOR_SAVE_SUCCESS);
                        let path = view.state.path.clone();
                        (view.toast)(ToastVariant::Default, title, Some(path), cx);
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
                    Err(error) => {
                        view.state.apply_save_error(error.clone());
                        let title = view.text(cx, keys::sftp::REMOTE_EDITOR_SAVE_FAILED);
                        (view.toast)(ToastVariant::Destructive, title, Some(error), cx);
                    }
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
            Ok(mut file) => {
                let metadata = RemoteEditorFileMetadata {
                    file_name: file.file_name.clone(),
                    path: file.path.clone(),
                    modified_at: file.modified_at,
                    size: file.size,
                };
                // Both the shown text and the text a change is measured from
                // are normalized, so the file's own line endings and mark
                // never make an untouched file look edited.
                let (format, normalized) = DocumentFormat::decode(&file.content);
                self.format = format;
                file.content = normalized;
                self.state.apply_loaded_file(file);
                self.publish(RemoteEditorMetadataUpdate::Loaded(metadata), cx);
                self.language
                    .refresh_detection(&self.state.path, &self.state.content);
                let language = self.language.resolved();
                let content = self.state.content.clone();
                self.synced.clone_from(&content);
                self.editor
                    .update(cx, |editor, cx| editor.set_value(content, window, cx));
                self.set_editor_language(language, cx);
                if self.active {
                    self.focus_editor(window, cx);
                }
            }
            Err(error) => {
                self.state.apply_load_error(error.clone());
                let title = self.text(cx, keys::sftp::REMOTE_EDITOR_OPEN_FAILED);
                (self.toast)(ToastVariant::Destructive, title, Some(error), cx);
            }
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

    /// Applies one choice from the language menu without touching the text,
    /// selection, undo history or unsaved state.
    fn choose_language(&mut self, mode: LanguageMode, cx: &mut Context<Self>) {
        let resolved = self
            .language
            .choose(mode, &self.state.path, &self.state.content);
        self.set_editor_language(resolved, cx);
        cx.notify();
    }

    /// Gives the code editor the resolved grammar only when it differs from
    /// the one the editor already names.
    fn set_editor_language(&mut self, resolved: &'static str, cx: &mut Context<Self>) {
        if self.editor.read(cx).language_name().as_ref() == resolved {
            return;
        }
        self.editor
            .update(cx, |editor, cx| editor.set_highlighter(resolved, cx));
    }

    /// Rebuilds the language menu labels when the locale or detected grammar
    /// moved. It runs at most once per such change, never per frame.
    fn sync_language_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = {
            let locale = self.locale.read(cx);
            (locale.language(), self.language.detected())
        };
        if key == self.language_menu_key {
            return;
        }
        self.language_menu_key = key;
        let items = language_options(self.locale.read(cx), self.language.detected());
        let selected = self.language.mode().clone();
        self.language_select.update(cx, |select, cx| {
            select.set_items(items, window, cx);
            select.set_selected_value(&selected, window, cx);
        });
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
}

impl Render for RemoteFileEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_editor(window, cx);
        self.sync_language_menu(window, cx);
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
            .when(!self.window_blur, |pane| {
                pane.bg(hsla(colors.background, 1.0))
            })
            .text_color(hsla(colors.foreground, 1.0))
            .child(self.header(cx))
            .children(self.error_strip())
            .child(self.body(cx))
            .children(self.close_guard(cx))
    }
}
