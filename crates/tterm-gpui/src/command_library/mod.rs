//! The saved-command library: the modal, its list and detail panes, the
//! editor, the tag manager and the variables a command asks for on insert.
//!
//! The library is one entity mounted as a window overlay. It reads its data
//! through [`CommandLibraryBackend`], so the production client runs the core
//! service against the app database while the tests hand it an isolated
//! in-memory backend. Everything the library does to the terminal — typing
//! the command into the focused session, handing it to the compose bar,
//! showing a toast, returning focus — goes through [`CommandLibraryHooks`], so
//! the view never reaches into the window's tab bindings.

use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, ScrollHandle, Subscription, Window, div,
};
use tterm_core::command_library::models::{SaveCommandInput, SavedCommand};
use tterm_core::command_library::recent::{CommandDraft, RecentCommand};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use self::editor_dialog::EditorState;
use self::tag_manager_dialog::TagManagerState;
use self::variables_dialog::VariablesState;
use crate::locale::Locale;

mod actions;
pub mod data;
mod detail_pane;
mod dialog;
pub(crate) mod editor_dialog;
mod list_pane;
mod modal;
mod tag_manager_dialog;
pub(crate) mod variables_dialog;

#[cfg(test)]
mod tests;

/// The modal's own selector, used by the app shell to mount it.
pub const COMMAND_LIBRARY_ID: &str = "command-library";
/// The modal's focus trap.
pub const COMMAND_LIBRARY_TRAP_ID: &str = "command-library-trap";
/// The header's Tag Manager button.
pub const COMMAND_LIBRARY_TAGS_ID: &str = "command-library-tags";
/// The header's New Command button.
pub const COMMAND_LIBRARY_NEW_ID: &str = "command-library-new";
/// The header's close button.
pub const COMMAND_LIBRARY_CLOSE_ID: &str = "command-library-close";
/// The search field.
pub const COMMAND_LIBRARY_SEARCH_ID: &str = "command-library-search";
/// The search field's clear button.
pub(crate) const COMMAND_LIBRARY_SEARCH_CLEAR_ID: &str = "command-library-search-clear";
/// The scrolling list of saved or recent commands.
pub const COMMAND_LIBRARY_LIST_ID: &str = "command-library-list";
/// The loading, empty and failure states under the filters.
pub const COMMAND_LIBRARY_STATUS_ID: &str = "command-library-status";
/// The message of a failed load.
pub const COMMAND_LIBRARY_ERROR_ID: &str = "command-library-error";
/// The button that reads the list again.
pub const COMMAND_LIBRARY_RETRY_ID: &str = "command-library-retry";
/// The empty state's New Command button.
pub const COMMAND_LIBRARY_EMPTY_NEW_ID: &str = "command-library-empty-new";
/// The detail pane.
pub const COMMAND_LIBRARY_DETAIL_ID: &str = "command-library-detail";
/// The monospace command preview.
pub const COMMAND_LIBRARY_PREVIEW_ID: &str = "command-library-preview";
/// The Insert to terminal button.
pub const COMMAND_LIBRARY_INSERT_ID: &str = "command-library-insert";
/// The Send to Composer button.
pub const COMMAND_LIBRARY_COMPOSER_ID: &str = "command-library-composer";
/// The Copy to Clipboard button.
pub const COMMAND_LIBRARY_COPY_ID: &str = "command-library-copy";
/// The Edit button.
pub const COMMAND_LIBRARY_EDIT_ID: &str = "command-library-edit";
/// The Delete button, which opens the confirmation.
pub const COMMAND_LIBRARY_DELETE_ID: &str = "command-library-delete";
/// The recent pane's Save to Library button.
pub const COMMAND_LIBRARY_RECENT_SAVE_ID: &str = "command-library-recent-save";
/// The delete or confirm-before-run card.
pub const COMMAND_LIBRARY_CONFIRM_ID: &str = "command-library-confirm";
/// The confirmation's accept button.
pub const COMMAND_LIBRARY_CONFIRM_ACCEPT_ID: &str = "command-library-confirm-accept";
/// The confirmation's cancel button.
pub const COMMAND_LIBRARY_CONFIRM_CANCEL_ID: &str = "command-library-confirm-cancel";

/// The tag filter pill for one tag.
pub fn tag_filter_id(tag: &str) -> String {
    format!("command-library-tag-{}", tag.to_lowercase())
}

/// The mode switcher's button for one mode.
pub fn mode_id(mode: CommandLibraryMode) -> String {
    format!("command-library-mode-{}", mode.key())
}

/// One saved or recent command's row.
pub fn row_id(id: &str) -> String {
    format!("command-library-row-{id}")
}

/// One row's favorite star.
pub fn favorite_id(id: &str) -> String {
    format!("command-library-favorite-{id}")
}

/// The profile whose terminal can take a command, as the library names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveProfile {
    /// The profile row's id, which scopes a command saved to it.
    pub id: String,
    /// The profile's display name.
    pub name: String,
}

/// Which list the library shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommandLibraryMode {
    /// Every saved command.
    #[default]
    All,
    /// Only the saved commands marked as favorites.
    Favorites,
    /// The commands the terminal ran lately, including unsaved ones.
    Recent,
}

impl CommandLibraryMode {
    /// The catalogue key naming the mode in the switcher.
    pub fn label_key(self) -> TranslationKey {
        match self {
            Self::All => keys::command_library::FILTER_ALL,
            Self::Favorites => keys::command_library::FILTER_FAVORITES,
            Self::Recent => keys::command_library::FILTER_RECENT,
        }
    }

    /// The segment of the mode's element selector.
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Favorites => "favorites",
            Self::Recent => "recent",
        }
    }

    /// Whether the list shows recent runs rather than saved commands.
    pub fn is_recent(self) -> bool {
        self == Self::Recent
    }
}

/// Everything the library reads and writes, so the tests can stand in for the
/// app database.
pub trait CommandLibraryBackend {
    /// Every saved command, favorites first.
    fn list_commands(&self) -> Result<Vec<SavedCommand>, String>;
    /// The tags the saved commands carry.
    fn list_tags(&self) -> Result<Vec<String>, String>;
    /// Files a new tag under `tag` and returns its spelling.
    fn create_tag(&self, tag: &str) -> Result<String, String>;
    /// Renames a tag on the catalog and on every command, returning the tags.
    fn rename_tag(&self, old_tag: &str, new_tag: &str) -> Result<Vec<String>, String>;
    /// Deletes a tag from the catalog and from every command.
    fn delete_tag(&self, tag: &str) -> Result<Vec<String>, String>;
    /// Creates or updates a saved command.
    fn save_command(&self, input: SaveCommandInput) -> Result<SavedCommand, String>;
    /// Deletes a saved command, reporting whether it existed.
    fn delete_command(&self, id: &str) -> Result<bool, String>;
    /// Marks a saved command as a favorite, or clears the mark.
    fn set_favorite(&self, id: &str, favorite: bool) -> Result<SavedCommand, String>;
    /// Counts one insertion of a saved command.
    fn record_use(&self, id: &str) -> Result<(), String>;
    /// The saved-command ids the user marked available to MCP.
    fn mcp_enabled_snippet_ids(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    /// Marks or unmarks a saved command as available to MCP.
    fn set_mcp_enabled_snippet(&self, _id: &str, _enabled: bool) -> Result<(), String> {
        Ok(())
    }
}

/// Types `command_text` into the focused terminal, attributed to the saved command
/// when there is one, and reports whether it went in.
pub type InsertCommandHook = Rc<dyn Fn(String, Option<String>, &mut Window, &mut App) -> bool>;
/// Puts `command_text` in the compose bar, guarded when the saved command asks
/// for confirmation before it runs.
pub type LoadInComposerHook = Rc<dyn Fn(String, bool, &mut Window, &mut App)>;
/// Returns focus to the terminal after the library closes.
pub type LibraryCloseHook = Rc<dyn Fn(&mut Window, &mut App)>;
/// Shows one toast above the workspace.
pub type LibraryToastHook = Rc<dyn Fn(ToastVariant, String, Option<String>, &mut App)>;

/// What the window does when the library acts.
///
/// The view never talks to the terminal or the toast centre itself: the window
/// owns the tab bindings and hands them to the library as these callbacks.
#[derive(Clone)]
pub struct CommandLibraryHooks {
    /// Types the substituted command into the focused terminal.
    pub on_insert_command: InsertCommandHook,
    /// Sends the command to the compose bar instead.
    pub on_load_in_composer: Option<LoadInComposerHook>,
    /// Runs after the library closes. The hook must not update the library again.
    pub on_close: Option<LibraryCloseHook>,
    /// Shows a toast.
    pub on_toast: Option<LibraryToastHook>,
}

/// A confirmation the library asks before it acts.
enum LibraryConfirm {
    /// Insert a command that asks for a confirmation before it runs.
    Insert(SavedCommand),
    /// Delete a saved command.
    Delete(SavedCommand),
}

/// The saved-command library and the dialogs above it.
pub struct CommandLibraryView {
    backend: Rc<dyn CommandLibraryBackend>,
    locale: Entity<Locale>,
    theme: Theme,
    hooks: CommandLibraryHooks,

    open: bool,
    can_insert: bool,
    active_profile: Option<ActiveProfile>,
    recent_commands: Vec<RecentCommand>,

    commands: Vec<SavedCommand>,
    tags: Vec<String>,
    mcp_enabled_snippets: Vec<String>,
    loading: bool,
    load_error: Option<String>,
    search: String,
    mode: CommandLibraryMode,
    tag_filter: Option<String>,
    selected_saved: Option<String>,
    selected_recent: Option<String>,
    favorite_pending: Option<String>,
    inserting: bool,

    search_input: Option<Entity<InputState>>,
    input_subscriptions: Vec<Subscription>,

    editor: Option<EditorState>,
    variables: Option<VariablesState>,
    tag_manager: Option<TagManagerState>,
    confirm: Option<LibraryConfirm>,

    library_focus: FocusHandle,
    dialog_focus: FocusHandle,
    scroll: ScrollHandle,
}

impl CommandLibraryView {
    /// Builds the library over `backend` and the shared language.
    pub fn new(
        backend: Rc<dyn CommandLibraryBackend>,
        locale: Entity<Locale>,
        theme: Theme,
        hooks: CommandLibraryHooks,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            backend,
            locale,
            theme,
            hooks,
            open: false,
            can_insert: false,
            active_profile: None,
            recent_commands: Vec::new(),
            commands: Vec::new(),
            tags: Vec::new(),
            mcp_enabled_snippets: Vec::new(),
            loading: false,
            load_error: None,
            search: String::new(),
            mode: CommandLibraryMode::All,
            tag_filter: None,
            selected_saved: None,
            selected_recent: None,
            favorite_pending: None,
            inserting: false,
            search_input: None,
            input_subscriptions: Vec::new(),
            editor: None,
            variables: None,
            tag_manager: None,
            confirm: None,
            library_focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    /// Shows the library for this visit and reads the saved commands.
    pub fn open(
        &mut self,
        initial_search: impl Into<String>,
        active_profile: Option<ActiveProfile>,
        can_insert: bool,
        recent_commands: Vec<RecentCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        self.search = initial_search.into();
        if !self.search.is_empty() {
            self.mode = CommandLibraryMode::All;
        }
        self.active_profile = active_profile;
        self.can_insert = can_insert;
        self.recent_commands = recent_commands;
        self.tag_filter = None;
        self.editor = None;
        self.variables = None;
        self.tag_manager = None;
        self.confirm = None;
        self.inserting = false;
        self.favorite_pending = None;
        self.ensure_search_input(window, cx);
        self.load(window, cx);
        self.focus_search(window, cx);
    }

    /// Shows the editor pre-filled with a command the terminal ran.
    ///
    /// The terminal's context menu saves the command it is showing this way.
    pub fn open_create_draft(
        &mut self,
        draft: CommandDraft,
        active_profile: Option<ActiveProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            self.open(String::new(), active_profile, false, Vec::new(), window, cx);
        }
        self.editor = Some(EditorState::from_draft(&draft, window, cx));
        self.place_tag_placeholder(window, cx);
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Hides the library, its dialogs and the focus they held.
    ///
    /// Returns whether it was open, so the caller can let Escape fall through
    /// to the next surface.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return false;
        }
        self.open = false;
        self.editor = None;
        self.variables = None;
        self.tag_manager = None;
        self.confirm = None;
        self.search_input = None;
        self.input_subscriptions.clear();
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
        true
    }

    /// Whether the library is on screen.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The search text the library opened with, for the window's menu tests.
    #[cfg(test)]
    pub(crate) fn search_text(&self) -> &str {
        &self.search
    }

    /// The command the open editor holds, for the window's menu tests.
    #[cfg(test)]
    pub(crate) fn editor_command_text(&self) -> Option<&str> {
        self.editor
            .as_ref()
            .map(|editor| editor.command_value.as_str())
    }

    /// Repaints with a new palette.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        if let Some(variables) = &self.variables {
            variables.set_theme(theme, cx);
        }
        cx.notify();
    }

    /// Replaces the recent runs the Recent mode lists.
    pub fn set_recent_commands(&mut self, recent: Vec<RecentCommand>, cx: &mut Context<Self>) {
        self.recent_commands = recent;
        cx.notify();
    }

    /// Escape closes the topmost dialog first, then the library.
    ///
    /// Returns `false` when the library was already closed, so the caller can
    /// let Escape reach the terminal.
    pub fn dismiss_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.confirm.take().is_some()
            || self.variables.take().is_some()
            || self.editor.take().is_some()
            || self.tag_manager.take().is_some()
        {
            self.focus_search(window, cx);
            cx.notify();
            return true;
        }
        self.close(window, cx)
    }

    /// Renders the modal and every dialog above it, if the library is open.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        self.ensure_search_input(window, cx);
        let mut layer = div()
            .absolute()
            .inset_0()
            .occlude()
            .child(self.library_modal(window, cx));
        if let Some(dialog) = tag_manager_dialog::render(self, window, cx) {
            layer = layer.child(dialog);
        }
        if let Some(dialog) = editor_dialog::render(self, window, cx) {
            layer = layer.child(dialog);
        }
        if let Some(dialog) = variables_dialog::render(self, window, cx) {
            layer = layer.child(dialog);
        }
        if let Some(dialog) = self.confirm_modal(cx) {
            layer = layer.child(dialog);
        }
        Some(layer.into_any_element())
    }

    /// Reads the saved commands and tags, then keeps the selection on a
    /// visible command.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.load_error = None;
        match self.backend.list_commands() {
            Ok(commands) => self.commands = commands,
            Err(error) => {
                self.commands = Vec::new();
                self.load_error = Some(error);
            }
        }
        if self.load_error.is_none() {
            match self.backend.list_tags() {
                Ok(tags) => self.tags = tags,
                Err(error) => self.load_error = Some(error),
            }
        }
        self.mcp_enabled_snippets =
            self.backend
                .mcp_enabled_snippet_ids()
                .unwrap_or_else(|error| {
                    eprintln!("tterm-gpui: failed to load MCP snippet marks: {error}");
                    Vec::new()
                });
        self.loading = false;
        self.clamp_selection();
        self.focus_search(window, cx);
        cx.notify();
    }

    /// Reads the list again from the retry button.
    fn retry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(window, cx);
    }

    /// Moves the selection back to a command the current list still shows.
    fn clamp_selection(&mut self) {
        let visible = self.visible_saved();
        self.selected_saved =
            data::resolve_selected_saved(&visible, self.selected_saved.as_deref())
                .map(|command| command.id.clone());
        let visible = self.visible_recent();
        self.selected_recent =
            data::resolve_selected_recent(&visible, self.selected_recent.as_deref())
                .map(|command| command.id.clone());
    }

    /// The saved commands the current search and tag filter show.
    fn visible_saved(&self) -> Vec<SavedCommand> {
        let filtered = data::filter_saved_commands(&self.commands, &self.search, self.mode);
        match &self.tag_filter {
            Some(tag) => filtered
                .into_iter()
                .filter(|command| {
                    command
                        .tags
                        .iter()
                        .any(|candidate| candidate.to_lowercase() == tag.to_lowercase())
                })
                .collect(),
            None => filtered,
        }
    }

    /// The recent runs the current search shows.
    fn visible_recent(&self) -> Vec<RecentCommand> {
        if !self.mode.is_recent() {
            return Vec::new();
        }
        data::filter_recent_commands(&self.recent_commands, &self.search)
    }

    /// The id of the saved command the detail pane shows.
    fn selected_saved_id(&self) -> Option<String> {
        data::resolve_selected_saved(&self.visible_saved(), self.selected_saved.as_deref())
            .map(|command| command.id.clone())
    }

    /// The id of the recent run the detail pane shows.
    fn selected_recent_id(&self) -> Option<String> {
        data::resolve_selected_recent(&self.visible_recent(), self.selected_recent.as_deref())
            .map(|command| command.id.clone())
    }

    /// The saved command the detail pane shows.
    fn selected_saved_command(&self) -> Option<SavedCommand> {
        let id = self.selected_saved_id()?;
        self.commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
    }

    /// The recent run the detail pane shows.
    fn selected_recent_command(&self) -> Option<RecentCommand> {
        let id = self.selected_recent_id()?;
        self.recent_commands
            .iter()
            .find(|command| command.id == id)
            .cloned()
    }

    /// Whether the list is filtered, which the empty states distinguish.
    fn is_filtering(&self) -> bool {
        !self.search.trim().is_empty()
            || self.mode == CommandLibraryMode::Favorites
            || self.tag_filter.is_some()
    }

    /// Clears the search field and returns focus to it.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.clear();
        if let Some(input) = &self.search_input {
            input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        self.clamp_selection();
        cx.notify();
    }

    /// Focuses the search field.
    fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.search_input {
            input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.library_focus.focus(window, cx);
        }
    }

    /// Focuses the dialog layer.
    fn focus_dialog(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog_focus.focus(window, cx);
    }

    /// Creates the search field and mirrors its text into the search.
    fn ensure_search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_input.is_some() {
            return;
        }
        let initial = self.search.clone();
        let placeholder = self.text(cx, keys::command_library::SEARCH_PLACEHOLDER);
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx);
            state.set_value(initial, window, cx);
            state.set_placeholder(placeholder, window, cx);
            state
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                this.search = this
                    .search_input
                    .as_ref()
                    .map(|input| input.read(cx).value().to_string())
                    .unwrap_or_default();
                this.clamp_selection();
                cx.notify();
            }
        });
        self.input_subscriptions.push(subscription);
        self.search_input = Some(input);
    }

    /// Switches between the saved, favorite and recent lists.
    fn select_mode(&mut self, mode: CommandLibraryMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.clamp_selection();
        cx.notify();
    }

    /// Filters the list by one tag, or clears the filter when it is chosen
    /// again.
    fn toggle_tag_filter(&mut self, tag: &str, cx: &mut Context<Self>) {
        let chosen = self
            .tag_filter
            .as_deref()
            .is_some_and(|current| current.to_lowercase() == tag.to_lowercase());
        self.tag_filter = (!chosen).then(|| tag.to_owned());
        self.clamp_selection();
        cx.notify();
    }

    /// Selects one saved command.
    fn select_saved(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected_saved = Some(id.to_owned());
        cx.notify();
    }

    /// Selects one recent run.
    fn select_recent(&mut self, id: &str, cx: &mut Context<Self>) {
        self.selected_recent = Some(id.to_owned());
        cx.notify();
    }

    /// Opens the editor for `command`, or the new-command form for `None`.
    fn open_editor(
        &mut self,
        command: Option<&SavedCommand>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = self.active_profile.clone();
        let mcp_enabled = command
            .is_some_and(|command| self.mcp_enabled_snippets.iter().any(|id| id == &command.id));
        self.editor = Some(EditorState::new(command, mcp_enabled, profile, window, cx));
        self.place_tag_placeholder(window, cx);
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// Puts the "new tag" hint in the editor's tag field.
    fn place_tag_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.text(cx, keys::command_library::FORM_TAGS_PLACEHOLDER);
        if let Some(editor) = self.editor.as_ref() {
            editor.tag_input.update(cx, |state, cx| {
                state.set_placeholder(placeholder, window, cx);
            });
        }
    }

    /// Opens the tag manager.
    fn open_tag_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tag_manager = Some(TagManagerState::new(window, cx));
        self.focus_dialog(window, cx);
        cx.notify();
    }

    /// The catalogue text for one key in the current language.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a command library label: {error}");
            key.as_str().to_string()
        })
    }

    /// One translated template with a single interpolated argument.
    fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        let arguments = [(name, value)];
        let request = TranslationRequest::new(key).arguments(&arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a command library template: {error}");
                key.as_str().to_string()
            })
    }

    /// Shows one toast through the window's toast centre.
    fn toast(
        &self,
        variant: ToastVariant,
        title: TranslationKey,
        description: Option<String>,
        cx: &mut App,
    ) {
        if let Some(hook) = self.hooks.on_toast.clone() {
            hook(variant, self.text(cx, title), description, cx);
        }
    }
}

/// The badge type metrics, shared by the panes and the dialogs.
pub(super) fn typography() -> UiTypography {
    UiTypography::for_scale(100)
}
