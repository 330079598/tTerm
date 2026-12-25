//! Remote file editor tabs in the native workspace.
//!
//! A tab is opened from the SFTP drawer's shared open action. It keeps the
//! source session and the file's metadata, but starts no session of its own:
//! the file is read through the source tab's connection, as the WebView's
//! `RemoteFileEditor` does. The drawer asks for an editor by the connection
//! identity, the sudo mode and the path, so opening the same file again
//! focuses its tab instead of making a second one.
//!
//! The editors are a collection of their own rather than session tabs: they
//! have no PTY, no binding and no pane tree. The strip, the content area and
//! the keyboard all go through the collection's active tab, so an editor
//! behaves like any other tab without pretending to be a `TerminalView`.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, Window};
use serde_json::{Map, Value};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::view::format::{MAX_EDIT_FILE_BYTES, format_bytes};
use tterm_core::workspace::remote_file_editor::{
    connection_key, connection_label, is_editor_for, remote_file_tab,
};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::Prototype;
use crate::app::window::remote::remote_editor_pane::{
    RemoteEditorMetadataUpdate, RemoteFileEditorInit, RemoteFileEditorView,
};
use crate::sftp_drawer::controller::edit::RemoteFileEditorOperations;

mod card;
mod hooks;

/// The tab that owns the window's content area and keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum FrontTab {
    /// One of the session cards.
    Session(usize),
    /// One of the remote file editor tabs.
    RemoteEditor(usize),
    /// The Port Forwarding page.
    Tunnels,
    /// The Settings page.
    Settings,
}

/// One remote file open in a tab of the workspace.
pub(in crate::app::window) struct RemoteEditorTab {
    /// The workspace's own key for the tab.
    pub(in crate::app::window) id: usize,
    /// The canonical tab, including its connection and `remoteFile` metadata.
    pub(in crate::app::window) saved: Tab,
    /// The session the drawer opened the file from, which the close guard
    /// counts the tab's unsaved text against.
    pub(in crate::app::window) source_tab_id: String,
    /// The connection the file is read and saved over, which the drawer's
    /// refresh repeats after a save.
    pub(in crate::app::window) connection: PtyConnectionOptions,
    /// The text, the code editor and the caret, which belong to this tab.
    pub(in crate::app::window) view: Entity<RemoteFileEditorView>,
}

impl RemoteEditorTab {
    /// The file's path on the server, as the tab last named it.
    pub(in crate::app::window) fn path(&self, cx: &App) -> String {
        self.view.read(cx).path().to_owned()
    }

    /// The file's path as the canonical tab last named it.
    ///
    /// Reading the saved tab instead of the view keeps a hook that runs inside
    /// the view's own update from borrowing the entity twice.
    pub(in crate::app::window) fn saved_path(&self) -> Option<&str> {
        self.saved.remote_file.as_ref()?.get("path")?.as_str()
    }
}

/// The remote file editor tabs of one window, and the one in front.
#[derive(Default)]
pub(in crate::app::window) struct RemoteEditorTabs {
    entries: Vec<RemoteEditorTab>,
    active_id: Option<usize>,
    last_id: usize,
}

/// What closing one editor left the content area to show.
struct RemovedEditor {
    /// The neighbouring editor to put in front, when the closed editor was in
    /// front and another one follows or precedes it.
    next: Option<usize>,
    /// Whether the closed editor was the one in front, so the content area has
    /// to fall back to its source session.
    left_front: bool,
    /// The session the closed editor came from.
    source_tab_id: Option<String>,
}

impl RemoteEditorTabs {
    /// The editor for `path` over `connection`, if one is open.
    fn find_matching(&self, connection: &TabConnection, path: &str) -> Option<usize> {
        let key = connection_key(connection);
        self.entries
            .iter()
            .find(|entry| is_editor_for(&entry.saved, &key, path))
            .map(|entry| entry.id)
    }

    /// Reserves the workspace key the next editor tab takes.
    fn reserve_id(&mut self) -> Option<usize> {
        let id = self.last_id.checked_add(1)?;
        self.last_id = id;
        Some(id)
    }

    /// Adds a reserved editor tab without changing which one is in front.
    fn push(&mut self, entry: RemoteEditorTab) {
        self.entries.push(entry);
    }

    /// Takes an editor out and answers what to show instead, or `None` when
    /// no such editor is open.
    fn remove(&mut self, id: usize) -> Option<RemovedEditor> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        let removed = self.entries.remove(index);
        let left_front = self.active_id == Some(id);
        let next = left_front.then(|| {
            self.entries
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| self.entries.get(previous))
                })
                .map(|entry| entry.id)
        });
        let next = next.flatten();
        if left_front {
            self.active_id = next;
        }
        Some(RemovedEditor {
            next,
            left_front,
            source_tab_id: Some(removed.source_tab_id),
        })
    }

    /// The names of every editor tab whose text has changes the server does
    /// not have, for the quit guard.
    pub(in crate::app::window) fn unsaved_file_names(&self, cx: &App) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let view = entry.view.read(cx);
                view.is_dirty().then(|| view.file_name().to_owned())
            })
            .collect()
    }

    /// The source session and path of every dirty editor tab opened from one
    /// of `tab_ids`.
    ///
    /// The close guard compares these pairs with the drawer's own dirty
    /// dialogs, so a file open in both places is still one file.
    pub(in crate::app::window) fn dirty_entries_for_tabs(
        &self,
        tab_ids: &[String],
        cx: &App,
    ) -> Vec<(String, String)> {
        self.entries
            .iter()
            .filter_map(|entry| {
                if !tab_ids.contains(&entry.source_tab_id) {
                    return None;
                }
                let view = entry.view.read(cx);
                view.is_dirty()
                    .then(|| (entry.source_tab_id.clone(), view.path().to_owned()))
            })
            .collect()
    }

    /// Repaints every editor tab after the window's theme changed. Their text,
    /// caret and scroll position stay where they were.
    pub(in crate::app::window) fn set_theme(&self, theme: Theme, cx: &mut App) {
        for entry in &self.entries {
            entry.view.update(cx, |view, cx| view.set_theme(theme, cx));
        }
    }

    /// Applies the window's saved blur to every editor tab's ground.
    pub(in crate::app::window) fn set_window_blur(&self, window_blur: bool, cx: &mut App) {
        for entry in &self.entries {
            entry
                .view
                .update(cx, |view, cx| view.set_window_blur(window_blur, cx));
        }
    }

    /// Puts an existing editor in front, or answers `false` when it is gone.
    fn activate(&mut self, id: usize) -> bool {
        if self.get(id).is_none() {
            return false;
        }
        self.active_id = Some(id);
        true
    }

    /// Takes the editor in front out of the front, leaving it open.
    fn take_active(&mut self) -> Option<Entity<RemoteFileEditorView>> {
        let id = self.active_id.take()?;
        self.get(id).map(|entry| entry.view.clone())
    }

    /// Applies a change the editor published to its canonical tab, the way
    /// the WebView's `onTabUpdate` writes one. Answers whether the tab was
    /// still open, so a late answer for a closed tab changes nothing.
    fn apply_metadata(&mut self, id: usize, update: RemoteEditorMetadataUpdate) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        match update {
            RemoteEditorMetadataUpdate::Dirty { is_modified } => {
                entry.saved.set_is_modified(Some(is_modified));
            }
            RemoteEditorMetadataUpdate::Loaded(file) => {
                entry.saved.set_title(file.file_name.clone());
                entry.saved.set_is_modified(Some(false));
                write_remote_file(&mut entry.saved, |fields| {
                    fields.insert("path".into(), file.path.into());
                    fields.insert("fileName".into(), file.file_name.into());
                    write_remote_file_version(fields, file.modified_at, file.size);
                });
            }
            RemoteEditorMetadataUpdate::Saved {
                modified_at,
                size,
                is_modified,
            } => {
                entry.saved.set_is_modified(Some(is_modified));
                write_remote_file(&mut entry.saved, |fields| {
                    write_remote_file_version(fields, modified_at, size);
                });
            }
        }
        true
    }

    /// The saved ids of every editor tab, which a new tab must not take.
    pub(in crate::app::window) fn saved_ids(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.saved.id.as_str())
    }

    /// Every editor tab's workspace key, in strip order.
    pub(in crate::app::window) fn ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().map(|entry| entry.id)
    }

    /// The editor with the workspace key `id`, if it is open.
    pub(in crate::app::window) fn get(&self, id: usize) -> Option<&RemoteEditorTab> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The editor in front, if any.
    pub(in crate::app::window) fn active(&self) -> Option<&RemoteEditorTab> {
        let id = self.active_id?;
        self.get(id)
    }

    /// The workspace key of the editor in front, if any.
    pub(in crate::app::window) fn active_id(&self) -> Option<usize> {
        self.active_id
    }

    /// The view of the editor in front, if any.
    pub(in crate::app::window) fn active_view(&self) -> Option<Entity<RemoteFileEditorView>> {
        self.active().map(|entry| entry.view.clone())
    }

    #[cfg(test)]
    pub(in crate::app::window) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl Prototype {
    /// The tab in front: a session card, a remote editor or a page tab.
    ///
    /// A settings or tunnel page keeps its own flag and outranks both, so it
    /// reports itself rather than the session it covers. The same identity
    /// names the tab a shortcut flashes.
    pub(in crate::app::window) fn front_tab(&self) -> FrontTab {
        if self.settings_is_open() {
            FrontTab::Settings
        } else if self.tunnel_page_is_open() {
            FrontTab::Tunnels
        } else {
            match self.remote_editors.active_id() {
                Some(id) => FrontTab::RemoteEditor(id),
                None => FrontTab::Session(self.tabs.active_id()),
            }
        }
    }

    /// Whether a remote editor is the workspace's content.
    ///
    /// A settings or tunnel page outranks the editor, so an editor left in the
    /// collection is not in front while either page owns the window.
    pub(in crate::app::window) fn remote_editor_in_front(&self) -> bool {
        matches!(self.front_tab(), FrontTab::RemoteEditor(_))
    }

    /// The identity the tab strip scrolls to, which is the editor in front or
    /// the session in front.
    pub(in crate::app::window) fn strip_active_key(&self) -> usize {
        match self.remote_editors.active_id() {
            Some(id) => usize::MAX - id,
            None => self.tabs.active_id(),
        }
    }

    /// The position the strip scrolls to, counting the session cards, the
    /// editor cards and the page tabs.
    pub(in crate::app::window) fn strip_focus_index(&self, cards: &[usize]) -> usize {
        let editor_count = self.remote_editors.ids().count();
        let tunnel_open = self.tunnel_tab_is_open();
        if self.settings_is_open() {
            cards.len() + editor_count + usize::from(tunnel_open)
        } else if self.tunnel_page_is_open() {
            cards.len() + editor_count
        } else if let Some(id) = self.remote_editors.active_id() {
            cards.len()
                + self
                    .remote_editors
                    .ids()
                    .position(|editor| editor == id)
                    .unwrap_or(0)
        } else {
            cards
                .iter()
                .position(|card| *card == self.tabs.active_id())
                .unwrap_or(0)
        }
    }

    /// Opens `entry` in a workspace editor tab, or focuses the tab that
    /// already shows it through the same identity.
    ///
    /// The source tab is the one the drawer acts for. It keeps the editor's
    /// connection and scrollback; the editor itself only gets the metadata it
    /// needs, so opening a file never starts a PTY.
    pub(in crate::app::window) fn open_remote_editor_tab(
        &mut self,
        source_tab_id: &str,
        connection: &PtyConnectionOptions,
        entry: &SftpDirectoryEntry,
        operations: RemoteFileEditorOperations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The WebView refuses a file the editor cannot hold, so an oversized
        // file becomes no tab at all and the drawer does not fall back to its
        // own dialog for it either.
        let file_size = entry.size.unwrap_or(0);
        if file_size > MAX_EDIT_FILE_BYTES {
            let title = self.sftp_text(cx, keys::sftp::REMOTE_EDITOR_OPEN_FAILED);
            let description = format!(
                "Remote file is too large to edit in tTerm ({file_size} bytes, limit \
                 {MAX_EDIT_FILE_BYTES} bytes) ({}, limit {})",
                format_bytes(Some(file_size)),
                format_bytes(Some(MAX_EDIT_FILE_BYTES)),
            );
            self.push_toast(ToastVariant::Destructive, title, Some(description), cx);
            return true;
        }
        let Some(source_connection) = self
            .tabs
            .ordered()
            .find_map(|(_, tab)| {
                tab.binding
                    .as_ref()
                    .is_some_and(|binding| binding.tab_id() == source_tab_id)
                    .then_some(tab.saved.connection.as_ref())
            })
            .flatten()
        else {
            return false;
        };
        let tab_connection = connection_metadata(source_connection, connection);
        if let Some(id) = self
            .remote_editors
            .find_matching(&tab_connection, &entry.path)
        {
            self.select_remote_editor(id, window, cx);
            return true;
        }
        let saved_id = self.next_saved_id();
        let saved = remote_file_tab(saved_id, source_tab_id, &tab_connection, entry);
        let Some(id) = self.remote_editors.reserve_id() else {
            return false;
        };
        let close = hooks::close_hook(cx.weak_entity(), id);
        let metadata = hooks::metadata_hook(cx.weak_entity(), id);
        let toast = hooks::toast_hook(cx.weak_entity());
        let locale = self.ui.locale.clone();
        let theme = self.ui.theme;
        let config = self.factory.config.read(cx).config();
        let init = RemoteFileEditorInit {
            source_tab_id: source_tab_id.to_owned(),
            connection: connection.clone(),
            path: entry.path.clone(),
            file_name: entry.name.clone(),
            as_root: tab_connection.sftp_sudo == Some(true),
            connection_label: connection_label(&tab_connection),
            working_style: hooks::working_style(config),
            save_shortcut: hooks::save_shortcut(config),
            locale,
            theme,
            window_blur: config.window_blur,
            operations,
            close,
            metadata,
            toast,
        };
        let view = cx.new(|cx| RemoteFileEditorView::new(init, window, cx));
        // The tab records the connection its view saves over, so the refresh
        // a save triggers never borrows the view while it is being updated.
        let connection = view.read(cx).connection().clone();
        self.remote_editors.push(RemoteEditorTab {
            id,
            saved,
            source_tab_id: source_tab_id.to_owned(),
            connection,
            view,
        });
        self.select_remote_editor(id, window, cx);
        true
    }

    /// Closes the remote editor `id`, or asks first when it holds text the
    /// server does not have. The question is shown at the bottom of the tab
    /// that raised it, so the tab is brought in front to ask.
    pub(in crate::app::window) fn close_remote_editor(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.remote_editors.get(id) else {
            return;
        };
        let view = entry.view.clone();
        let may_close = view.update(cx, |view, cx| view.request_close(cx));
        if may_close {
            self.discard_remote_editor(id, window, cx);
            return;
        }
        if self.remote_editors.active_id() != Some(id) {
            self.select_remote_editor(id, window, cx);
        }
        cx.notify();
    }

    /// Removes a remote editor tab without asking, which is what the close
    /// question's Discard answers. The neighbour in the strip takes the
    /// content area; otherwise the tab returns to the session it came from.
    pub(in crate::app::window) fn discard_remote_editor(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(removed) = self.remote_editors.remove(id) else {
            return;
        };
        if !removed.left_front {
            cx.notify();
            return;
        }
        self.clear_tab_flash();
        if let Some(next) = removed.next {
            self.select_remote_editor(next, window, cx);
            return;
        }
        let source = removed
            .source_tab_id
            .as_deref()
            .and_then(|source_tab_id| self.tab_index_for(source_tab_id));
        let fallback = source.unwrap_or_else(|| self.tabs.active_id());
        self.select_tab(fallback, window, cx);
    }

    /// Writes the remote editor in front over its file, when a tab holds the
    /// keyboard. The stored answer leaves it editable afterwards.
    pub(in crate::app::window) fn save_remote_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.remote_editors.active_view() else {
            return false;
        };
        view.update(cx, |view, cx| view.save(window, cx));
        true
    }

    /// Makes a remote editor the workspace's content and gives it the
    /// keyboard. The session cards keep their sessions, their scrollback and
    /// their panes.
    pub(in crate::app::window) fn select_remote_editor(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.remote_editors.get(id).map(|entry| entry.view.clone()) else {
            return;
        };
        self.clear_tab_flash();
        // Leaving the pages and the previous editor first keeps a late load
        // from focusing a tab that is no longer in front. The session views
        // they covered stay mounted, with their PTYs and scrollback intact.
        let previous = self.leave_overlay_pages(cx);
        for id in previous {
            if let Some(tab) = self.tabs.get(id) {
                tab.leave(window, cx);
            }
        }
        self.remote_editors.activate(id);
        view.update(cx, |view, cx| view.activate(window, cx));
        self.clear_selected_tab_notifications(cx);
        self.mark_workspace_dirty(cx);
        cx.notify();
    }

    /// Notes that a session or a page is in front again, so the editor stops
    /// holding the keyboard. Its text, caret and scroll position stay.
    pub(in crate::app::window) fn deactivate_remote_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.remote_editors.take_active() {
            self.clear_tab_flash();
            view.update(cx, |view, cx| view.deactivate(cx));
        }
    }
}

/// Rewrites the fields of the tab's `remoteFile` object, keeping the source
/// session, the connection identity and every other key it was opened with.
fn write_remote_file(saved: &mut Tab, apply: impl FnOnce(&mut Map<String, Value>)) {
    let Some(Value::Object(mut remote_file)) = saved.remote_file.clone() else {
        return;
    };
    apply(&mut remote_file);
    saved.set_remote_file(Some(Value::Object(remote_file)));
}

/// Writes the version a load or a save reported. A server that gave no time
/// leaves the key out, as the WebView's JSON does.
fn write_remote_file_version(fields: &mut Map<String, Value>, modified_at: Option<i64>, size: u64) {
    match modified_at {
        Some(modified_at) => {
            fields.insert("modifiedAt".into(), modified_at.into());
        }
        None => {
            fields.remove("modifiedAt");
        }
    }
    fields.insert("size".into(), size.into());
}

/// The connection a remote editor keeps: the source tab's metadata, with the
/// account and the root identity the drawer is acting as filled in.
fn connection_metadata(source: &TabConnection, options: &PtyConnectionOptions) -> TabConnection {
    let mut connection = source.clone();
    connection.set_connection_type(Some(ConnectionType::Ssh));
    if let Some(profile_id) = options.profile_id.clone() {
        connection.set_profile_id(Some(profile_id));
    }
    if let Some(profile_name) = options.profile_name.clone() {
        connection.set_profile_name(Some(profile_name));
    }
    if let Some(host) = options.host.clone() {
        connection.set_host(Some(host));
    }
    if let Some(username) = options.username.clone() {
        connection.set_username(Some(username));
    }
    if let Some(port) = options.port {
        connection.set_port(Some(u32::from(port)));
    }
    connection.set_sftp_sudo(options.sftp_sudo.then_some(true));
    connection
}
