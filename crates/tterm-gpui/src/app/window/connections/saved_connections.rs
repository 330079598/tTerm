//! The singleton saved-connection profile picker and its connection editor.
//!
//! Reading and selecting only change this overlay. A profile connects when the
//! user presses Open or Enter, clicks a row's Connect action or double-clicks
//! the row, and then it opens in a new tab without replacing or reflowing the
//! current pane tree. New and Edit stay inside the overlay: saving returns to
//! the refreshed list and selects the saved id instead of opening a session.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, FocusHandle, KeyDownEvent, ScrollHandle, Subscription, WeakEntity, Window,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::profiles::launch::SavedProfileSummary;
#[cfg(test)]
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::app::window::session::profile_launch;
use crate::app::window::{Locale, Prototype};

mod delete_selected;
mod editor;
mod group_admin;
mod import;
mod listing;
mod move_to_group;
mod profile;
mod view;
mod wiring;

pub(in crate::app::window) const OPEN_BUTTON_ID: &str = "saved-connections-open";
pub(in crate::app::window) const DIALOG_ID: &str = "saved-connections-dialog";
pub(in crate::app::window) const HEADER_ID: &str = "saved-connections-header";
pub(in crate::app::window) const TITLE_ID: &str = "saved-connections-title";
pub(in crate::app::window) const DESCRIPTION_ID: &str = "saved-connections-description";
pub(in crate::app::window) const CLOSE_BUTTON_ID: &str = "saved-connections-close";
pub(in crate::app::window) const FOOTER_ID: &str = "saved-connections-footer";
pub(in crate::app::window) const LIST_ID: &str = "saved-connections-list";
pub(in crate::app::window) const CONFIRM_BUTTON_ID: &str = "saved-connections-confirm";
pub(in crate::app::window) const CANCEL_BUTTON_ID: &str = "saved-connections-cancel";
pub(in crate::app::window) const ERROR_ID: &str = "saved-connections-error";
pub(in crate::app::window) const EMPTY_ID: &str = "saved-connections-empty";
pub(in crate::app::window) const LOADING_ID: &str = "saved-connections-loading";
pub(in crate::app::window) const NOTICE_ID: &str = "saved-connections-notice";
pub(in crate::app::window) const ROW_ID_PREFIX: &str = "saved-connections-row-";
pub(in crate::app::window) const NEW_BUTTON_ID: &str = "saved-connections-new";
pub(in crate::app::window) const EMPTY_NEW_BUTTON_ID: &str = "saved-connections-empty-new";
pub(in crate::app::window) const EDIT_BUTTON_ID: &str = "saved-connections-edit";
pub(in crate::app::window) const ROW_EDIT_PREFIX: &str = "saved-connections-row-edit-";
pub(in crate::app::window) const ROW_DUPLICATE_PREFIX: &str = "saved-connections-row-duplicate-";
pub(in crate::app::window) const ROW_CONNECT_PREFIX: &str = "saved-connections-row-connect-";
pub(in crate::app::window) const ROW_DELETE_PREFIX: &str = "saved-connections-row-delete-";
pub(in crate::app::window) const EDITOR_DIALOG_ID: &str = "saved-connections-editor-dialog";
pub(in crate::app::window) const EDITOR_NAME_ID: &str = "saved-connections-editor-name";
pub(in crate::app::window) const EDITOR_HOST_ID: &str = "saved-connections-editor-host";
pub(in crate::app::window) const EDITOR_PORT_ID: &str = "saved-connections-editor-port";
pub(in crate::app::window) const EDITOR_USERNAME_ID: &str = "saved-connections-editor-username";
pub(in crate::app::window) const EDITOR_AUTH_PASSWORD_ID: &str =
    "saved-connections-editor-auth-password";
pub(in crate::app::window) const EDITOR_AUTH_KEY_ID: &str = "saved-connections-editor-auth-key";
pub(in crate::app::window) const EDITOR_KEY_PATH_ID: &str = "saved-connections-editor-key-path";
pub(in crate::app::window) const EDITOR_SAVE_ID: &str = "saved-connections-editor-save";
pub(in crate::app::window) const EDITOR_CANCEL_ID: &str = "saved-connections-editor-cancel";
pub(in crate::app::window) const EDITOR_ERROR_ID: &str = "saved-connections-editor-error";
pub(in crate::app::window) const EDITOR_LOADING_ID: &str = "saved-connections-editor-loading";

const DIALOG_MAX_WIDTH: f32 = 768.0;
const DIALOG_MAX_HEIGHT: f32 = 720.0;
const DIALOG_VIEWPORT_MARGIN: f32 = 32.0;
const DIALOG_HEIGHT_RATIO: f32 = 0.85;
const DIALOG_RADIUS: f32 = 8.0;

/// The saved-profile picker owned by one workspace window.
pub(in crate::app::window) struct SavedConnectionsUi {
    workspace: WeakEntity<Prototype>,
    services: Arc<AppServices>,
    #[cfg(test)]
    injected: Option<Result<Vec<SavedProfileSummary>, String>>,
    locale: Entity<Locale>,
    theme: Theme,
    focus_handle: FocusHandle,
    profiles: Vec<SavedProfileSummary>,
    selected_id: Option<String>,
    open: bool,
    loading: bool,
    opening: bool,
    error: Option<String>,
    /// The result of the last SSH config import, shown until the picker closes.
    notice: Option<String>,
    restore_focus: Option<FocusHandle>,
    generation: u64,
    scroll_handle: ScrollHandle,
    navigation: listing::navigation::ListingNavigation,
    listing: listing::ProfileListing,
    search: Option<Entity<InputState>>,
    _search_events: Option<Subscription>,
    _search_observer: Option<Subscription>,
    _key_interceptor: Option<Subscription>,
    /// One tab stop per group heading, keyed by its canonical path.
    group_focus: HashMap<String, FocusHandle>,
    /// A sort chosen in this opening must not be overwritten by the stored one
    /// when its asynchronous read finishes.
    sort_touched: bool,
    /// A group toggled in this opening must not be overwritten by the stored
    /// collapsed set when its asynchronous read finishes.
    collapsed_touched: bool,
    #[cfg(test)]
    injected_listing_options: Option<listing::ListingOptions>,
    editor: Option<editor::state::Editor>,
    /// Invalidates an editor load or save that finishes after it was replaced.
    editor_generation: u64,
    /// The id a finished save should select once the list is read again.
    select_after_load: Option<String>,
    /// The id the next finished read should open for editing. The groups page
    /// asks for it before the picker has read its list, so the request has to
    /// survive the read instead of being dropped.
    edit_after_load: Option<String>,
    #[cfg(test)]
    injected_editor_load: Option<Result<profile::ProfileDraft, String>>,
    #[cfg(test)]
    injected_editor_save: Option<Result<String, String>>,
    /// The port list the next serial editor read delivers instead of the
    /// machine's own, so a test needs no serial hardware.
    #[cfg(test)]
    injected_serial_ports: Option<Result<Vec<tterm_core::serial::SerialPortEntry>, String>>,
    /// The answer the next saved-profile open reports without dialling a host.
    #[cfg(test)]
    injected_profile_open: Option<Result<(), String>>,
    /// The saved id the picker last asked the workspace to open.
    #[cfg(test)]
    last_opened_profile: Option<String>,
    /// The draft the last Save submitted, so a test can check what an edit
    /// writes without a database.
    #[cfg(test)]
    submitted_editor_draft: Option<profile::ProfileDraft>,
    import: Option<import::ImportDialog>,
    /// A counter that outlives each dialog, so a request from a closed dialog
    /// cannot be mistaken for one from the dialog opened after it.
    import_generation: u64,
    #[cfg(test)]
    injected_import_preview:
        Option<Result<tterm_core::profiles::types::SshConfigImportPreview, String>>,
    #[cfg(test)]
    injected_import_result:
        Option<Result<tterm_core::profiles::types::SshConfigImportResult, String>>,
    #[cfg(test)]
    import_options_for_test: Option<tterm_core::profiles::types::SshConfigImportOptions>,
    /// The rows checked for a group move, and the open target list.
    move_selection: move_to_group::MoveSelection,
    /// The group management panel and its name field.
    group_admin: group_admin::GroupAdmin,
    /// The pending confirmation for deleting the checked rows.
    delete_confirm: delete_selected::DeleteConfirm,
}

impl SavedConnectionsUi {
    pub(in crate::app::window) fn for_workspace(
        services: Arc<AppServices>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Prototype>,
    ) -> Entity<Self> {
        let workspace = cx.weak_entity();
        cx.new(|cx| Self {
            workspace,
            services,
            #[cfg(test)]
            injected: None,
            locale,
            theme,
            focus_handle: cx.focus_handle().tab_stop(true),
            profiles: Vec::new(),
            selected_id: None,
            open: false,
            loading: false,
            opening: false,
            error: None,
            notice: None,
            restore_focus: None,
            generation: 0,
            scroll_handle: ScrollHandle::default(),
            navigation: listing::navigation::ListingNavigation::default(),
            listing: listing::ProfileListing::default(),
            search: None,
            _search_events: None,
            _search_observer: None,
            _key_interceptor: None,
            group_focus: HashMap::new(),
            sort_touched: false,
            collapsed_touched: false,
            #[cfg(test)]
            injected_listing_options: None,
            editor: None,
            editor_generation: 0,
            select_after_load: None,
            edit_after_load: None,
            #[cfg(test)]
            injected_editor_load: None,
            #[cfg(test)]
            injected_editor_save: None,
            #[cfg(test)]
            injected_serial_ports: None,
            #[cfg(test)]
            injected_profile_open: None,
            #[cfg(test)]
            last_opened_profile: None,
            #[cfg(test)]
            submitted_editor_draft: None,
            import: None,
            import_generation: 0,
            #[cfg(test)]
            injected_import_preview: None,
            #[cfg(test)]
            injected_import_result: None,
            #[cfg(test)]
            import_options_for_test: None,
            move_selection: move_to_group::MoveSelection::default(),
            group_admin: group_admin::GroupAdmin::default(),
            delete_confirm: delete_selected::DeleteConfirm::default(),
        })
    }

    /// Replaces the picker palette without closing it or discarding its draft.
    pub(in crate::app::window) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Whether the picker is on screen, as the window keys and tests read it.
    pub(in crate::app::window) fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub(in crate::app::window) fn selected_profile_id(&self) -> Option<&str> {
        self.selected_id.as_deref()
    }

    #[cfg(test)]
    pub(in crate::app::window) fn profiles(&self) -> &[SavedProfileSummary] {
        &self.profiles
    }

    /// The picker's visibility and row count for the visual-acceptance capture.
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(in crate::app::window) fn capture_state(&self, _cx: &App) -> (bool, bool, usize) {
        (self.open, self.loading, self.profiles.len())
    }

    #[cfg(test)]
    pub(in crate::app::window) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    #[cfg(test)]
    pub(in crate::app::window) fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    #[cfg(test)]
    pub(in crate::app::window) fn is_opening(&self) -> bool {
        self.opening
    }

    #[cfg(test)]
    pub(in crate::app::window) fn list_focus_for_test(&self) -> &FocusHandle {
        &self.focus_handle
    }

    pub(in crate::app::window) fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.restore_focus = window.focused(cx);
        self.open = true;
        self.loading = true;
        self.opening = false;
        self.profiles.clear();
        self.listing.clear_profiles();
        self.listing.set_query(String::new());
        self.navigation.clear_rows();
        self.selected_id = None;
        self.error = None;
        self.notice = None;
        self.editor = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.import = None;
        self.import_generation = self.import_generation.wrapping_add(1);
        self.move_selection.reset();
        self.group_admin.reset();
        self.delete_confirm.reset();
        self.select_after_load = None;
        self.edit_after_load = None;
        self.sort_touched = false;
        self.collapsed_touched = false;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.open_search(window, cx);
        self.install_list_key_interceptor(window, cx);
        cx.notify();
        self.load(window, cx);
        self.load_listing_options(generation, window, cx);
        self.load_collapsed_groups(generation, window, cx);
    }

    /// Hides the overlay without restoring focus, for another route taking over.
    pub(in crate::app::window) fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.opening {
            return;
        }
        self.open = false;
        self.loading = false;
        self.opening = false;
        self._key_interceptor = None;
        self.group_focus.clear();
        self.profiles.clear();
        self.listing.clear_profiles();
        self.listing.set_query(String::new());
        self.selected_id = None;
        self.error = None;
        self.notice = None;
        self.restore_focus = None;
        self.editor = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.import = None;
        self.import_generation = self.import_generation.wrapping_add(1);
        self.move_selection.reset();
        self.group_admin.reset();
        self.delete_confirm.reset();
        self.select_after_load = None;
        self.edit_after_load = None;
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_with_focus(None, window, cx);
    }

    fn close_with_focus(
        &mut self,
        active_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.opening || self.editor_saving() {
            return;
        }
        self.open = false;
        self.loading = false;
        self.opening = false;
        self._key_interceptor = None;
        self.group_focus.clear();
        self.profiles.clear();
        self.listing.clear_profiles();
        self.listing.set_query(String::new());
        self.selected_id = None;
        self.error = None;
        self.notice = None;
        self.editor = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.import = None;
        self.import_generation = self.import_generation.wrapping_add(1);
        self.move_selection.reset();
        self.group_admin.reset();
        self.delete_confirm.reset();
        self.select_after_load = None;
        self.edit_after_load = None;
        self.generation = self.generation.wrapping_add(1);
        let active_focus = active_focus.or_else(|| {
            self.workspace.upgrade().map(|workspace| {
                workspace
                    .read(cx)
                    .tabs
                    .active()
                    .view
                    .read(cx)
                    .focus_handle()
            })
        });
        let previous_focus = self.restore_focus.take();
        if let Some(focus) = active_focus.or(previous_focus) {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let generation = self.generation;
        #[cfg(test)]
        if let Some(result) = self.injected.clone() {
            self.finish_load(generation, result, window, cx);
            return;
        }
        let services = Arc::clone(&self.services);
        let load = async move { profile_launch::load_saved_profiles(services.as_ref()).await };
        cx.spawn_in(window, async move |this, cx| {
            let result = load.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    this.finish_load(generation, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn finish_load(
        &mut self,
        generation: u64,
        result: Result<Vec<SavedProfileSummary>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || generation != self.generation {
            return;
        }
        self.loading = false;
        let requested = self.select_after_load.take();
        let edit_after_load = self.edit_after_load.take();
        match result {
            Ok(profiles) => {
                self.profiles = profiles;
                self.listing.replace_profiles(&self.profiles);
                let existing: std::collections::HashSet<&str> = self
                    .profiles
                    .iter()
                    .map(|profile| profile.id.as_str())
                    .collect();
                self.move_selection.retain_existing(&existing);
                if !self.has_checked() {
                    self.delete_confirm.reset();
                }
                self.settle_after_load(requested);
                self.sync_group_focus(cx);
            }
            Err(error) => {
                eprintln!("tterm-gpui: failed to read saved connection profiles: {error}");
                self.profiles.clear();
                self.listing.clear_profiles();
                self.group_focus.clear();
                self.selected_id = None;
                self.error = Some(self.text(cx, keys::SAVED_CONNECTIONS_LOAD_FAILED));
            }
        }
        if let Some(id) = edit_after_load {
            self.open_edit_editor_for(id, window, cx);
        }
        cx.notify();
    }

    /// Closes the topmost surface inside the picker on Escape, in the same
    /// topmost-first order the key handler uses.
    ///
    /// Returns whether the picker was open. Every Escape while it is open is
    /// consumed, even when a pending operation ignores it, so the key never
    /// reaches the workspace behind the modal.
    pub(in crate::app::window) fn dismiss_escape(
        &mut self,
        active_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open {
            return false;
        }
        if self.import.is_some() {
            self.cancel_import(window, cx);
            return true;
        }
        if self.move_picker_is_open() {
            self.cancel_move(cx);
            return true;
        }
        if self.group_admin_is_open() {
            if self.group_admin_delete_is_open() {
                self.cancel_group_delete(cx);
            } else {
                self.close_group_admin(cx);
            }
            return true;
        }
        if self.delete_confirm_is_open() {
            self.cancel_delete(cx);
            return true;
        }
        if self.editor.is_some() {
            // An open hex field in the tab-icon picker closes before the form
            // it sits in, so the first Escape only leaves the field.
            if !self.dismiss_editor_tab_icon_hex(window, cx) {
                self.cancel_editor(window, cx);
            }
            return true;
        }
        self.close_with_focus(active_focus, window, cx);
        true
    }

    /// Closes an open hex field on the editor's tab-icon picker, returning
    /// whether one was open.
    fn dismiss_editor_tab_icon_hex(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.dismiss_tab_icon_hex(window, cx))
    }

    pub(in crate::app::window) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            return;
        }
        if event.keystroke.key == "escape" {
            self.dismiss_escape(None, window, cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.import.is_some() {
            return;
        }
        if self.move_picker_is_open() {
            return;
        }
        if self.group_admin_is_open() {
            if self.group_admin_delete_is_open() {
                if self.group_admin_delete_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
                return;
            }
            return;
        }
        if self.delete_confirm_is_open() {
            if event.keystroke.key == "enter" {
                self.confirm_delete(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.editor.is_some() {
            // Up, Down, Home and End belong to the focused text field while
            // the editor is open, so the list must not act on them.
            if event.keystroke.key == "enter" {
                self.submit_editor(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if event.keystroke.key == "enter"
            && (self.group_header_focused(window, cx)
                || self.navigation.sort_control_focused(window))
        {
            return;
        }
        let handled = match event.keystroke.key.as_str() {
            "up" => {
                self.step_selection(-1, cx);
                true
            }
            "down" => {
                self.step_selection(1, cx);
                true
            }
            "home" => {
                self.select_index(0, cx);
                true
            }
            "end" => {
                self.select_index(self.listing.visible_ids().len().saturating_sub(1), cx);
                true
            }
            "tab" => {
                listing::navigation::step_focus(window, cx, !event.keystroke.modifiers.shift);
                true
            }
            "enter" => {
                self.confirm_selection(window, cx);
                true
            }
            _ => false,
        };
        if handled {
            window.prevent_default();
            cx.stop_propagation();
        }
    }

    /// Confirms the selected profile once and keeps the dialog open until the
    /// lookup succeeds, so a failure is visible and can be retried.
    fn confirm_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self.loading
            || self.opening
            || self.import.is_some()
            || self.move_picker_is_open()
            || self.group_admin_is_open()
            || self.delete_confirm_is_open()
        {
            return;
        }
        let Some(id) = self.active_profile_id() else {
            return;
        };
        self.open_profile_in_tab(id, false, window, cx);
    }

    /// Opens a saved id in a new tab and dismisses the picker on success.
    ///
    /// A failure keeps the picker open with an actionable message. The
    /// `reload_on_failure` caller re-reads the list, because its row may have
    /// changed underneath it, such as a profile that was just saved.
    fn open_profile_in_tab(
        &mut self,
        id: String,
        reload_on_failure: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(test)]
        {
            self.last_opened_profile = Some(id.clone());
        }
        #[cfg(test)]
        if let Some(result) = self.injected_profile_open.take() {
            self.opening = false;
            match result {
                Ok(()) => self.dismiss(cx),
                Err(_) => {
                    self.error = Some(self.text(cx, keys::SAVED_CONNECTIONS_OPEN_FAILED));
                    if reload_on_failure {
                        self.loading = true;
                        self.load(window, cx);
                    }
                    cx.notify();
                }
            }
            return;
        }
        let Some(workspace) = self.workspace.upgrade() else {
            self.error = Some(self.text(cx, keys::SAVED_CONNECTIONS_OPEN_FAILED));
            cx.notify();
            return;
        };
        let generation = self.generation;
        let task = workspace.update(cx, |workspace, cx| {
            workspace.open_saved_profile(id, window, cx)
        });
        self.opening = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| {
                    if !this.open || this.generation != generation {
                        return;
                    }
                    this.opening = false;
                    if let Err(error) = result {
                        eprintln!(
                            "tterm-gpui: failed to open the saved connection profile: {error}"
                        );
                        this.error = Some(this.text(cx, keys::SAVED_CONNECTIONS_OPEN_FAILED));
                        if reload_on_failure {
                            this.loading = true;
                            this.load(window, cx);
                        }
                        cx.notify();
                    } else {
                        this.dismiss(cx);
                    }
                });
            });
        })
        .detach();
    }

    pub(in crate::app::window) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a saved-connections label: {error}");
            key.as_str().to_string()
        })
    }

    /// Translates a request with arguments, falling back to its key.
    pub(in crate::app::window) fn translated(
        &self,
        cx: &App,
        request: TranslationRequest<'_>,
    ) -> String {
        let key = request.key;
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a saved-connections message: {error}");
                key.as_str().to_string()
            })
    }

    #[cfg(test)]
    pub(in crate::app::window) fn set_next_load_for_test(
        &mut self,
        result: Result<Vec<SavedSshProfileSummary>, String>,
    ) {
        self.injected = Some(as_connection_summaries(result));
    }

    #[cfg(test)]
    pub(in crate::app::window) fn set_profiles_for_test(
        &mut self,
        result: Result<Vec<SavedSshProfileSummary>, String>,
        cx: &mut Context<Self>,
    ) {
        self.set_connection_profiles_for_test(as_connection_summaries(result), cx);
    }

    /// Answers the next read with a list that already mixes SSH and serial
    /// summaries, leaving the list in sight untouched.
    #[cfg(test)]
    pub(in crate::app::window) fn set_next_connection_load_for_test(
        &mut self,
        result: Result<Vec<SavedProfileSummary>, String>,
    ) {
        self.injected = Some(result);
    }

    /// Delivers a list that already mixes SSH and serial summaries.
    #[cfg(test)]
    pub(in crate::app::window) fn set_connection_profiles_for_test(
        &mut self,
        result: Result<Vec<SavedProfileSummary>, String>,
        cx: &mut Context<Self>,
    ) {
        self.injected = Some(result);
        self.profiles.clear();
        self.listing.clear_profiles();
        self.selected_id = None;
        self.error = None;
        self.loading = false;
        self.opening = false;
        cx.notify();
    }
}

/// Turns the SSH-only summaries a test installs into the mixed list the
/// picker reads.
#[cfg(test)]
fn as_connection_summaries(
    result: Result<Vec<SavedSshProfileSummary>, String>,
) -> Result<Vec<SavedProfileSummary>, String> {
    result.map(|profiles| {
        profiles
            .into_iter()
            .map(SavedProfileSummary::from)
            .collect()
    })
}
