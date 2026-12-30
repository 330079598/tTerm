//! The Connection groups settings page: saved groups and the profiles filed
//! in them, with search, selection, drag and drop, and inline editing.
//!
//! The page reads and writes through [`ProfileGroupsBackend`], so its
//! behaviour is testable without the user's database. Group commands run one
//! at a time (`group_busy`), a batch delete runs alone (`selection_busy`), and
//! the settings route keeps the page open while either is in flight. Escape
//! closes the confirmation dialog and inline drafts before the route itself,
//! which the settings page asks for through
//! [`ProfileGroupsSetting::dismiss_dialog`].

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Subscription, Window};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::locale::Locale;

mod backend;
mod card;
mod deletes;
mod dialog;
mod drag;
mod operations;
mod row;
mod state;
#[cfg(test)]
mod tests;
mod toolbar;
mod view;

pub(crate) use self::backend::{LiveProfileGroupsBackend, ProfileGroupsBackend};
pub(crate) use self::drag::{ProfileGroupsDrag, ProfileGroupsDropTarget};
pub(crate) use self::state::ProfileGroupsState;
#[cfg(test)]
pub(crate) use self::state::UNGROUPED_KEY;

/// The page, its section and the controls the route tests look up.
pub(crate) const PAGE_ID: &str = "settings-profile-groups-page";
pub(crate) const SECTION_ID: &str = "settings-profile-groups";
pub(crate) const NEW_GROUP_INPUT_ID: &str = "settings-profile-groups-new-name";
pub(crate) const NEW_GROUP_CLEAR_ID: &str = "settings-profile-groups-new-clear";
pub(crate) const ADD_GROUP_ID: &str = "settings-profile-groups-add";
pub(crate) const SEARCH_FIELD_ID: &str = "settings-profile-groups-search";
pub(crate) const SEARCH_CLEAR_ID: &str = "profile-groups-search-clear";
pub(crate) const SELECT_MATCHES_ID: &str = "settings-profile-groups-select-matches";
pub(crate) const ROOT_DROP_ID: &str = "settings-profile-groups-root-drop";
pub(crate) const SELECTION_BAR_ID: &str = "settings-profile-groups-selection";
pub(crate) const CLEAR_SELECTION_ID: &str = "settings-profile-groups-clear-selection";
pub(crate) const DELETE_SELECTED_ID: &str = "settings-profile-groups-delete-selected";
pub(crate) const EMPTY_SEARCH_ID: &str = "settings-profile-groups-search-empty";
pub(crate) const LOAD_ERROR_ID: &str = "settings-profile-groups-load-error";
pub(crate) const STATUS_ID: &str = "settings-profile-groups-status";
pub(crate) const DELETE_DIALOG_ID: &str = "settings-profile-groups-delete-dialog";
pub(crate) const DELETE_TRAP_ID: &str = "settings-profile-groups-delete-focus-trap";
pub(crate) const DELETE_CANCEL_ID: &str = "settings-profile-groups-delete-cancel";
pub(crate) const DELETE_CONFIRM_ID: &str = "settings-profile-groups-delete-confirm";

/// The generated selector of one group card and its controls.
pub(crate) fn group_card_id(group_id: &str) -> String {
    format!("settings-profile-group-{group_id}")
}
pub(crate) fn group_toggle_id(group_id: &str) -> String {
    format!("settings-profile-group-toggle-{group_id}")
}
pub(crate) fn group_add_subgroup_id(group_id: &str) -> String {
    format!("settings-profile-group-add-{group_id}")
}
pub(crate) fn group_rename_id(group_id: &str) -> String {
    format!("settings-profile-group-rename-{group_id}")
}
pub(crate) fn group_delete_id(group_id: &str) -> String {
    format!("settings-profile-group-delete-{group_id}")
}
pub(crate) fn group_rename_input_id(group_id: &str) -> String {
    format!("settings-profile-group-rename-input-{group_id}")
}
pub(crate) fn group_rename_save_id(group_id: &str) -> String {
    format!("settings-profile-group-rename-save-{group_id}")
}
pub(crate) fn group_rename_cancel_id(group_id: &str) -> String {
    format!("settings-profile-group-rename-cancel-{group_id}")
}
pub(crate) fn group_subgroup_input_id(group_id: &str) -> String {
    format!("settings-profile-group-subgroup-input-{group_id}")
}
pub(crate) fn group_subgroup_add_id(group_id: &str) -> String {
    format!("settings-profile-group-subgroup-add-{group_id}")
}
pub(crate) fn group_drop_hint_id(key: &str) -> String {
    format!("settings-profile-group-drop-hint-{key}")
}

/// The generated selector of one profile row and its controls.
pub(crate) fn profile_row_id(profile_id: &str) -> String {
    format!("settings-profile-row-{profile_id}")
}
pub(crate) fn profile_select_id(profile_id: &str) -> String {
    format!("settings-profile-row-select-{profile_id}")
}
pub(crate) fn profile_connect_id(profile_id: &str) -> String {
    format!("settings-profile-row-connect-{profile_id}")
}
pub(crate) fn profile_edit_id(profile_id: &str) -> String {
    format!("settings-profile-row-edit-{profile_id}")
}
pub(crate) fn profile_delete_id(profile_id: &str) -> String {
    format!("settings-profile-row-delete-{profile_id}")
}
pub(crate) fn profile_drag_count_id(profile_id: &str) -> String {
    format!("settings-profile-row-drag-count-{profile_id}")
}

/// What the page tells the rest of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProfileGroupsEvent {
    /// Open a saved SSH profile's connection.
    ConnectProfile(String),
    /// Edit a saved profile in the connection dialog.
    EditProfile(String),
    /// Saved profiles were deleted, so open tabs of them must close or unlink.
    ProfilesDeleted(Vec<String>),
    /// A message the window's toast center should show.
    Toast { message: String, destructive: bool },
}

/// The Connection groups preferences.
pub(crate) struct ProfileGroupsSetting {
    pub(crate) backend: Arc<dyn ProfileGroupsBackend>,
    pub(crate) locale: Entity<Locale>,
    pub(crate) theme: Theme,
    pub(crate) state: ProfileGroupsState,
    /// Where MCP policy files live, set by the live page for move notices.
    config_dir: Option<PathBuf>,
    pub(crate) focus: FocusHandle,
    search_input: Option<Entity<InputState>>,
    new_group_input: Option<Entity<InputState>>,
    rename_input: Option<Entity<InputState>>,
    subgroup_input: Option<Entity<InputState>>,
    open: bool,
    /// Bumped whenever the page closes, so a late answer is discarded.
    generation: u64,
    _search_events: Option<Subscription>,
    _locale_observer: Option<Subscription>,
}

impl EventEmitter<ProfileGroupsEvent> for ProfileGroupsSetting {}

impl ProfileGroupsSetting {
    /// Creates the page over the backend a caller supplies.
    pub(crate) fn new(
        backend: Arc<dyn ProfileGroupsBackend>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            backend,
            locale,
            theme,
            state: ProfileGroupsState::default(),
            config_dir: None,
            focus: cx.focus_handle(),
            search_input: None,
            new_group_input: None,
            rename_input: None,
            subgroup_input: None,
            open: false,
            generation: 0,
            _search_events: None,
            _locale_observer: None,
        }
    }

    /// Creates the page over the live services.
    pub(crate) fn live(
        services: Arc<AppServices>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        let config_dir = services.shared.paths.config_dir.clone();
        let mut setting = Self::new(
            Arc::new(LiveProfileGroupsBackend::new(services)),
            locale,
            theme,
            cx,
        );
        setting.config_dir = Some(config_dir);
        setting
    }

    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Loads the groups, the profiles and the folded cards each time the page
    /// opens, so a change made elsewhere is never shown stale.
    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_locale_observer(window, cx);
        self.ensure_inputs(window, cx);
        if self.open {
            return;
        }
        self.open = true;
        self.generation = self.generation.wrapping_add(1);
        self.state = ProfileGroupsState::default();
        self.load(cx);
        cx.notify();
    }

    /// Whether a write is running, so the route keeps the page open.
    pub(crate) fn can_close(&self) -> bool {
        !self.state.group_busy && !self.state.selection_busy && !self.state.delete_preparing
    }

    /// Closes the page, dropping every draft and dialog once nothing runs.
    pub(crate) fn close_page(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if !self.can_close() {
            return false;
        }
        self.generation = self.generation.wrapping_add(1);
        self.open = false;
        self.state = ProfileGroupsState::default();
        self.search_input = None;
        self.new_group_input = None;
        self.rename_input = None;
        self.subgroup_input = None;
        self._search_events = None;
        self._locale_observer = None;
        cx.notify();
        true
    }

    /// Closes the confirmation dialog or inline draft Escape should dismiss.
    pub(crate) fn dismiss_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.state.pending_delete.is_some() {
            if !self.state.group_busy && !self.state.selection_busy {
                self.state.pending_delete = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            return true;
        }
        if self.state.rename_group.is_some() {
            if !self.state.group_busy {
                self.state.rename_group = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            return true;
        }
        if self.state.subgroup_parent.is_some() {
            if !self.state.group_busy {
                self.state.subgroup_parent = None;
                self.focus.focus(window, cx);
                cx.notify();
            }
            return true;
        }
        false
    }

    /// Whether a dialog or an inline draft is open.
    pub(crate) fn dialog_open(&self) -> bool {
        self.state.pending_delete.is_some()
            || self.state.rename_group.is_some()
            || self.state.subgroup_parent.is_some()
    }

    pub(crate) fn render(&mut self, cx: &mut Context<Self>) -> AnyElement {
        view::render(self, cx)
    }

    /// Empties the search field, clears its filter and puts the caret back.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.search_input {
            field.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        self.set_query(String::new(), cx);
        cx.notify();
    }

    /// Empties the new group field and puts the caret back.
    pub(super) fn clear_new_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.new_group_input {
            field.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// The modal layer the settings page mounts above its content.
    pub(crate) fn dialog(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.state.pending_delete.as_ref()?;
        Some(dialog::render(self, cx))
    }

    pub(crate) fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a profile groups label: {error}");
            key.as_str().to_string()
        })
    }

    pub(crate) fn translated(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a profile groups message: {error}");
                request.key.as_str().to_string()
            })
    }

    /// Creates the fields the page keeps for its whole visit.
    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_none() {
            let placeholder = self.text(cx, keys::PROFILES_SEARCH_PLACEHOLDER);
            let field = cx.new(|cx| InputState::new(window, cx));
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
            let events = cx.subscribe_in(&field, window, |this, field, event, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = field.read(cx).value().to_string();
                    this.set_query(query, cx);
                }
            });
            self._search_events = Some(events);
            self.search_input = Some(field);
        }
        if self.new_group_input.is_none() {
            let placeholder = self.text(cx, keys::profile_groups::NAME_PLACEHOLDER);
            let field = cx.new(|cx| InputState::new(window, cx));
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
            cx.observe(&field, |_, _, cx| cx.notify()).detach();
            self.new_group_input = Some(field);
        }
    }

    fn ensure_locale_observer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._locale_observer.is_some() {
            return;
        }
        let observer = cx.observe_in(&self.locale, window, |this, _, window, cx| {
            this.refresh_placeholders(window, cx);
            cx.notify();
        });
        self._locale_observer = Some(observer);
    }

    /// Keeps the fields' placeholders in the language the page now shows.
    fn refresh_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.search_input {
            let placeholder = self.text(cx, keys::PROFILES_SEARCH_PLACEHOLDER);
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
        if let Some(field) = &self.new_group_input {
            let placeholder = self.text(cx, keys::profile_groups::NAME_PLACEHOLDER);
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
        if let Some(field) = &self.subgroup_input {
            let placeholder = self.text(cx, keys::profile_groups::SUBGROUP_PLACEHOLDER);
            field.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
    }
}
