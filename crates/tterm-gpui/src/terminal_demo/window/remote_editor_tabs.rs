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

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, FontWeight, Stateful, Window, div, px};
use serde_json::{Map, Value};
use tterm_core::core::session::types::PtyConnectionOptions;
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::workspace::remote_file_editor::{connection_key, is_editor_for, remote_file_tab};
use tterm_core::workspace::tab::{ConnectionType, Tab, TabConnection};
use tterm_ui::components::icons::{FILE_PEN, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::Prototype;
use super::nudge::TabFlash;
use super::remote_editor_pane::{
    RemoteEditorCloseHook, RemoteEditorMetadataHook, RemoteEditorMetadataUpdate,
    RemoteFileEditorInit, RemoteFileEditorView,
};
use super::tab_card;
use crate::sftp_drawer::controller::edit::RemoteFileEditorOperations;

/// The tab that owns the window's content area and keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FrontTab {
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
pub(super) struct RemoteEditorTab {
    /// The workspace's own key for the tab.
    pub(super) id: usize,
    /// The canonical tab, including its connection and `remoteFile` metadata.
    pub(super) saved: Tab,
    /// The text, the code editor and the caret, which belong to this tab.
    pub(super) view: Entity<RemoteFileEditorView>,
}

impl RemoteEditorTab {
    /// The file's path on the server, as the tab last named it.
    pub(super) fn path(&self, cx: &App) -> String {
        self.view.read(cx).path().to_owned()
    }
}

/// The remote file editor tabs of one window, and the one in front.
#[derive(Default)]
pub(super) struct RemoteEditorTabs {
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
    fn push(&mut self, id: usize, saved: Tab, view: Entity<RemoteFileEditorView>) {
        self.entries.push(RemoteEditorTab { id, saved, view });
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
            source_tab_id: source_tab_id(&removed.saved),
        })
    }

    /// The names of every editor tab whose text has changes the server does
    /// not have, for the quit guard.
    pub(super) fn unsaved_file_names(&self, cx: &App) -> Vec<String> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let view = entry.view.read(cx);
                view.is_dirty().then(|| view.file_name().to_owned())
            })
            .collect()
    }

    /// Repaints every editor tab after the window's theme changed. Their text,
    /// caret and scroll position stay where they were.
    pub(super) fn set_theme(&self, theme: Theme, cx: &mut App) {
        for entry in &self.entries {
            entry.view.update(cx, |view, cx| view.set_theme(theme, cx));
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
    pub(super) fn saved_ids(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.saved.id.as_str())
    }

    /// Every editor tab's workspace key, in strip order.
    pub(super) fn ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries.iter().map(|entry| entry.id)
    }

    /// The editor with the workspace key `id`, if it is open.
    pub(super) fn get(&self, id: usize) -> Option<&RemoteEditorTab> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The editor in front, if any.
    pub(super) fn active(&self) -> Option<&RemoteEditorTab> {
        let id = self.active_id?;
        self.get(id)
    }

    /// The workspace key of the editor in front, if any.
    pub(super) fn active_id(&self) -> Option<usize> {
        self.active_id
    }

    /// The view of the editor in front, if any.
    pub(super) fn active_view(&self) -> Option<Entity<RemoteFileEditorView>> {
        self.active().map(|entry| entry.view.clone())
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl Prototype {
    /// The tab in front: a session card, a remote editor or a page tab.
    ///
    /// A settings or tunnel page keeps its own flag and outranks both, so it
    /// reports itself rather than the session it covers. The same identity
    /// names the tab a shortcut flashes.
    pub(super) fn front_tab(&self) -> FrontTab {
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
    pub(super) fn remote_editor_in_front(&self) -> bool {
        matches!(self.front_tab(), FrontTab::RemoteEditor(_))
    }

    /// The identity the tab strip scrolls to, which is the editor in front or
    /// the session in front.
    pub(super) fn strip_active_key(&self) -> usize {
        match self.remote_editors.active_id() {
            Some(id) => usize::MAX - id,
            None => self.tabs.active_id(),
        }
    }

    /// The position the strip scrolls to, counting the session cards, the
    /// editor cards and the page tabs.
    pub(super) fn strip_focus_index(&self, cards: &[usize]) -> usize {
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
    pub(super) fn open_remote_editor_tab(
        &mut self,
        source_tab_id: &str,
        connection: &PtyConnectionOptions,
        entry: &SftpDirectoryEntry,
        operations: RemoteFileEditorOperations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        // The answer to the close question's Discard removes this tab, which
        // is the one thing a tab cannot do to its own collection.
        let close: RemoteEditorCloseHook = {
            let workspace = cx.weak_entity();
            Rc::new(move |window, cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return;
                };
                workspace.update(cx, |prototype, cx| {
                    prototype.discard_remote_editor(id, window, cx);
                });
            })
        };
        let locale = self.ui.locale.clone();
        let theme = self.ui.theme;
        // The hook reaches the workspace weakly: the workspace owns this tab,
        // so a strong handle back from the tab would never be dropped.
        let metadata: RemoteEditorMetadataHook = {
            let workspace = cx.weak_entity();
            Rc::new(move |update, cx| {
                let Some(workspace) = workspace.upgrade() else {
                    return;
                };
                workspace.update(cx, |prototype, cx| {
                    if prototype.remote_editors.apply_metadata(id, update) {
                        cx.notify();
                    }
                });
            })
        };
        let init = RemoteFileEditorInit {
            source_tab_id: source_tab_id.to_owned(),
            connection: connection.clone(),
            path: entry.path.clone(),
            file_name: entry.name.clone(),
            as_root: tab_connection.sftp_sudo == Some(true),
            locale,
            theme,
            operations,
            close,
            metadata,
        };
        let view = cx.new(|cx| RemoteFileEditorView::new(init, window, cx));
        self.remote_editors.push(id, saved, view);
        self.select_remote_editor(id, window, cx);
        true
    }

    /// Closes the remote editor `id`, or asks first when it holds text the
    /// server does not have. The question is shown at the bottom of the tab
    /// that raised it, so the tab is brought in front to ask.
    pub(super) fn close_remote_editor(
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
    pub(super) fn discard_remote_editor(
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
    pub(super) fn save_remote_editor(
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
    pub(super) fn select_remote_editor(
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
    pub(super) fn deactivate_remote_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.remote_editors.take_active() {
            self.clear_tab_flash();
            view.update(cx, |view, cx| view.deactivate(cx));
        }
    }

    /// Appends one card per remote editor after the session cards.
    pub(super) fn remote_editor_cards(
        &self,
        mut strip: Div,
        sessions: usize,
        width: Option<u16>,
        flash: &mut Option<TabFlash>,
        cx: &mut Context<Self>,
    ) -> Div {
        let editor_ids = self.remote_editors.ids().collect::<Vec<_>>();
        for (offset, id) in editor_ids.iter().copied().enumerate() {
            let card_flash = flash
                .as_mut()
                .and_then(|flash| flash.take_for(FrontTab::RemoteEditor(id)));
            if let Some(card) =
                self.remote_editor_card(id, sessions + offset, width, card_flash, cx)
            {
                strip = strip.child(card);
            }
        }
        strip
    }

    /// One editor's card in the tab strip, drawn with the session cards'
    /// chrome.
    pub(super) fn remote_editor_card(
        &self,
        id: usize,
        position: usize,
        width: Option<u16>,
        flash: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let entry = self.remote_editors.get(id)?;
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let active = !page_open && self.remote_editors.active_id() == Some(id);
        let colors = self.ui.theme.colors;
        let title = entry.view.read(cx).file_name().to_owned();
        let path = entry.path(cx);
        let dirty = entry.view.read(cx).is_dirty();
        let number = position + 1;
        let title_selector = format!("tab-card-title-remote-editor-{id}-{title}");
        let number_selector = format!("tab-card-number-{number}-remote-editor-{id}");
        let foreground = hsla(colors.foreground, if active { 1. } else { 0.8 });
        let close_label = self
            .ui
            .locale
            .read(cx)
            .text(keys::TAB_CLOSE)
            .unwrap_or_else(|_| "×".into());
        let group = format!("remote-editor-group-{id}");
        let close = tab_card::tab_close_button(
            tab_card::CloseButtonSpec {
                id: ("close-remote-editor-tab", id).into(),
                selector: format!("close-remote-editor-tab-{id}"),
                active,
                group,
                label: close_label,
            },
            self.ui.theme,
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.close_remote_editor(id, window, cx);
        }));
        let card = div()
            .id(("remote-editor-tab", id))
            .debug_selector(move || format!("remote-editor-tab-{id}"))
            .group(format!("remote-editor-group-{id}"))
            .relative()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .h(px(30.))
            .pl(px(9.))
            .pr(px(7.))
            .rounded(px(5.))
            .border(px(1.))
            .border_color(gpui_kit::transparent_black())
            .min_w(px(96.))
            .max_w(px(220.))
            .text_color(foreground)
            .cursor_pointer()
            .bg(hsla(
                if active {
                    colors.tab_active
                } else {
                    colors.tab_background
                },
                1.,
            ))
            .when(!active, |card| {
                card.hover(|style| style.bg(hsla(colors.tab_hover, 1.)))
            })
            .when_some(width, |card, width| {
                let width = px(f32::from(width));
                card.w(width).min_w(width).max_w(width)
            })
            .when(active, |card| {
                card.children(flash).child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(5.))
                        .right(px(5.))
                        .h(px(2.5))
                        .bg(hsla(colors.tab_active_border, 1.)),
                )
            })
            .child(
                div()
                    .debug_selector(move || number_selector.clone())
                    .min_w(px(12.))
                    .text_size(px(11.))
                    .opacity(if active { 0.72 } else { 0.55 })
                    .child(number.to_string()),
            )
            .child(icon(FILE_PEN, foreground, 13.))
            .child(
                div()
                    .debug_selector(move || title_selector.clone())
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(13.))
                    .when(active, |label| label.font_weight(FontWeight(500.)))
                    .child(title.clone()),
            )
            .when(dirty, |card| {
                card.child(
                    div()
                        .debug_selector(move || format!("remote-editor-dirty-{id}"))
                        .size(px(6.))
                        .flex_shrink_0()
                        .rounded(px(3.))
                        .bg(hsla(colors.warning, 1.)),
                )
            })
            .child(close)
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(path.clone()).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate_front_tab(FrontTab::RemoteEditor(id), window, cx);
            }))
            .aria_label(title);
        Some(card)
    }
}

/// The session a remote editor tab was opened from.
fn source_tab_id(saved: &Tab) -> Option<String> {
    saved
        .remote_file
        .as_ref()?
        .get("sourceTabId")?
        .as_str()
        .map(str::to_owned)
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
