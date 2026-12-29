//! The command library's tests: the list logic and the modal's actions,
//! driven over an isolated in-memory backend.
//!
//! Nothing here touches the app database: every test hands the library a
//! [`MemoryBackend`] it owns, and the window hooks record what the library
//! asked the shell to do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Entity, IntoElement, MouseButton, Render, TestAppContext, VisualTestContext, Window, div, px,
    size,
};
use tterm_core::command_library::models::{SaveCommandInput, SavedCommand};
use tterm_core::command_library::recent::{CommandDraft, RecentCommand};
use tterm_core::i18n::language::Language;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::palette::DARK;

use super::editor_dialog::{
    EDITOR_CANCEL_ID, EDITOR_COMMAND_ID, EDITOR_MCP_ID, EDITOR_NAME_ID, EDITOR_SAVE_ID,
    editor_tag_add_id, editor_tag_remove_id, variable_row_id,
};
use super::tag_manager_dialog;
use super::tag_manager_dialog::{
    TAG_MANAGER_INPUT_ID, TAG_MANAGER_SAVE_ID, tag_delete_id, tag_rename_id,
};
use super::variables_dialog::{
    VARIABLES_PREVIEW_ID, VARIABLES_SUBMIT_ID, variable_error_id, variable_input_id,
};
use super::*;
use crate::locale::Locale;

/// One saved command's state kept in memory.
#[derive(Default)]
struct MemoryState {
    commands: Vec<SavedCommand>,
    tags: Vec<String>,
    used: Vec<String>,
    mcp_enabled_snippets: Vec<String>,
    /// A load failure the next list calls report.
    fail_load: Option<String>,
    /// A monotonic clock, so saved commands order deterministically.
    clock: i64,
}

/// The isolated backend every test injects in place of the app database.
#[derive(Default)]
struct MemoryBackend {
    state: RefCell<MemoryState>,
}

impl MemoryBackend {
    fn with_commands(commands: Vec<SavedCommand>, tags: Vec<String>) -> Self {
        let backend = Self::default();
        {
            let mut state = backend.state.borrow_mut();
            state.commands = commands;
            state.tags = tags;
            state.clock = 1_000;
        }
        backend
    }

    fn commands(&self) -> Vec<SavedCommand> {
        let mut commands = self.state.borrow().commands.clone();
        super::data::sort_saved_commands(&mut commands);
        commands
    }

    fn tags(&self) -> Vec<String> {
        self.state.borrow().tags.clone()
    }

    fn used(&self) -> Vec<String> {
        self.state.borrow().used.clone()
    }

    fn mcp_enabled(&self) -> Vec<String> {
        self.state.borrow().mcp_enabled_snippets.clone()
    }

    fn fail_load(&self, message: &str) {
        self.state.borrow_mut().fail_load = Some(message.to_owned());
    }
}

impl CommandLibraryBackend for MemoryBackend {
    fn list_commands(&self) -> Result<Vec<SavedCommand>, String> {
        let state = self.state.borrow();
        if let Some(error) = &state.fail_load {
            return Err(error.clone());
        }
        let mut commands = state.commands.clone();
        super::data::sort_saved_commands(&mut commands);
        Ok(commands)
    }

    fn list_tags(&self) -> Result<Vec<String>, String> {
        let state = self.state.borrow();
        if let Some(error) = &state.fail_load {
            return Err(error.clone());
        }
        Ok(state.tags.clone())
    }

    fn create_tag(&self, tag: &str) -> Result<String, String> {
        let mut state = self.state.borrow_mut();
        let tag = tag.trim();
        if tag.is_empty() || tag.chars().count() > 64 {
            return Err("Tag must contain between 1 and 64 characters".to_owned());
        }
        if !state
            .tags
            .iter()
            .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            state.tags.push(tag.to_owned());
        }
        Ok(tag.to_owned())
    }

    fn rename_tag(&self, old_tag: &str, new_tag: &str) -> Result<Vec<String>, String> {
        let new_tag = new_tag.trim();
        if new_tag.is_empty() {
            return Err("Tag must contain between 1 and 64 characters".to_owned());
        }
        let mut state = self.state.borrow_mut();
        for command in &mut state.commands {
            for tag in &mut command.tags {
                if tag.to_lowercase() == old_tag.to_lowercase() {
                    *tag = new_tag.to_owned();
                }
            }
        }
        state
            .tags
            .retain(|tag| tag.to_lowercase() != old_tag.to_lowercase());
        if !state
            .tags
            .iter()
            .any(|tag| tag.to_lowercase() == new_tag.to_lowercase())
        {
            state.tags.push(new_tag.to_owned());
        }
        Ok(state.tags.clone())
    }

    fn delete_tag(&self, tag: &str) -> Result<Vec<String>, String> {
        let mut state = self.state.borrow_mut();
        for command in &mut state.commands {
            command
                .tags
                .retain(|candidate| candidate.to_lowercase() != tag.to_lowercase());
        }
        state
            .tags
            .retain(|candidate| candidate.to_lowercase() != tag.to_lowercase());
        Ok(state.tags.clone())
    }

    fn save_command(&self, input: SaveCommandInput) -> Result<SavedCommand, String> {
        let mut state = self.state.borrow_mut();
        let existing = input.id.as_ref().and_then(|id| {
            state
                .commands
                .iter()
                .find(|command| &command.id == id)
                .cloned()
        });
        state.clock += 1;
        let now = state.clock;
        let tags = state_normalize_tags(input.tags);
        let command = SavedCommand {
            id: existing
                .as_ref()
                .map(|command| command.id.clone())
                .unwrap_or_else(|| format!("cmd-{now}")),
            name: input.name.trim().to_owned(),
            command_text: input.command_text,
            description: input.description.trim().to_owned(),
            scope_type: input.scope_type.trim().to_owned(),
            scope_id: input
                .scope_id
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty()),
            shell_type: "any".to_owned(),
            platform: "any".to_owned(),
            is_favorite: input.is_favorite,
            confirm_before_run: input.confirm_before_run.unwrap_or_else(|| {
                existing
                    .as_ref()
                    .is_some_and(|command| command.confirm_before_run)
            }),
            sort_order: existing.as_ref().map_or(0, |command| command.sort_order),
            use_count: existing.as_ref().map_or(0, |command| command.use_count),
            last_used_at: existing.as_ref().and_then(|command| command.last_used_at),
            created_at: existing.as_ref().map_or(now, |command| command.created_at),
            updated_at: now,
            tags: tags.clone(),
            variables: input.variables.unwrap_or_else(|| {
                existing
                    .map(|command| command.variables)
                    .unwrap_or_default()
            }),
        };
        for tag in &tags {
            if !state
                .tags
                .iter()
                .any(|existing| existing.to_lowercase() == tag.to_lowercase())
            {
                state.tags.push(tag.clone());
            }
        }
        match state
            .commands
            .iter_mut()
            .find(|candidate| candidate.id == command.id)
        {
            Some(slot) => *slot = command.clone(),
            None => state.commands.push(command.clone()),
        }
        Ok(command)
    }

    fn delete_command(&self, id: &str) -> Result<bool, String> {
        let mut state = self.state.borrow_mut();
        let before = state.commands.len();
        state.commands.retain(|command| command.id != id);
        state.mcp_enabled_snippets.retain(|snippet| snippet != id);
        Ok(state.commands.len() != before)
    }

    fn set_favorite(&self, id: &str, favorite: bool) -> Result<SavedCommand, String> {
        let mut state = self.state.borrow_mut();
        state.clock += 1;
        let now = state.clock;
        let Some(command) = state.commands.iter_mut().find(|command| command.id == id) else {
            return Err("Saved command not found".to_owned());
        };
        command.is_favorite = favorite;
        command.updated_at = now;
        Ok(command.clone())
    }

    fn record_use(&self, id: &str) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.used.push(id.to_owned());
        if let Some(command) = state.commands.iter_mut().find(|command| command.id == id) {
            command.use_count += 1;
        }
        Ok(())
    }

    fn mcp_enabled_snippet_ids(&self) -> Result<Vec<String>, String> {
        Ok(self.state.borrow().mcp_enabled_snippets.clone())
    }

    fn set_mcp_enabled_snippet(&self, id: &str, enabled: bool) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        state.mcp_enabled_snippets.retain(|snippet| snippet != id);
        if enabled {
            state.mcp_enabled_snippets.push(id.to_owned());
        }
        Ok(())
    }
}

/// Tags deduplicated by spelling, as the core service stores them.
fn state_normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if !tag.is_empty()
            && !normalized
                .iter()
                .any(|existing| existing.to_lowercase() == tag.to_lowercase())
        {
            normalized.push(tag.to_owned());
        }
    }
    normalized
}

/// What the library asked the shell to do.
#[derive(Default)]
struct HookLog {
    inserts: RefCell<Vec<(String, Option<String>)>>,
    composers: RefCell<Vec<(String, bool)>>,
    closes: Cell<usize>,
    toasts: RefCell<Vec<(ToastVariant, String)>>,
}

impl HookLog {
    fn inserted(&self) -> Vec<(String, Option<String>)> {
        self.inserts.borrow().clone()
    }
}

fn hooks(log: Rc<HookLog>) -> CommandLibraryHooks {
    let insert_log = log.clone();
    let composer_log = log.clone();
    let close_log = log.clone();
    let toast_log = log.clone();
    CommandLibraryHooks {
        on_insert_command: Rc::new(move |text, id, _, _| {
            insert_log.inserts.borrow_mut().push((text, id));
            true
        }),
        on_load_in_composer: Some(Rc::new(move |text, guarded, _, _| {
            composer_log.composers.borrow_mut().push((text, guarded));
        })),
        on_close: Some(Rc::new(move |_, _| {
            close_log.closes.set(close_log.closes.get() + 1);
        })),
        on_toast: Some(Rc::new(move |variant, title, _, _| {
            toast_log.toasts.borrow_mut().push((variant, title));
        })),
    }
}

struct Probe {
    library: Entity<CommandLibraryView>,
}

impl Probe {
    fn new(library: Entity<CommandLibraryView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        Self { library }
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay = self
            .library
            .update(cx, |library, cx| library.overlay(window, cx));
        div().relative().size_full().children(overlay)
    }
}

type PinnedBackend = Rc<MemoryBackend>;

struct Harness<'a> {
    _root: Entity<gpui_kit::base::Root>,
    library: Entity<CommandLibraryView>,
    _backend: PinnedBackend,
    log: Rc<HookLog>,
    profile: Option<ActiveProfile>,
    recent: Vec<RecentCommand>,
    can_insert: bool,
    visual: &'a mut VisualTestContext,
}

impl<'a> Harness<'a> {
    fn new(
        cx: &'a mut TestAppContext,
        backend: PinnedBackend,
        can_insert: bool,
        recent: Vec<RecentCommand>,
    ) -> Self {
        cx.update(gpui_kit::init);
        let log = Rc::new(HookLog::default());
        let hooks = hooks(log.clone());
        let backend_for_window: Rc<dyn CommandLibraryBackend> = backend.clone();
        let mut built = None;
        let (root, visual) = cx.add_window_view(|window, cx| {
            let locale = cx.new(|_| Locale::new(Language::En));
            let library =
                cx.new(|cx| CommandLibraryView::new(backend_for_window, locale, DARK, hooks, cx));
            built = Some(library.clone());
            let probe = cx.new(|cx| Probe::new(library, cx));
            gpui_kit::base::Root::new(probe, window, cx)
        });
        visual.simulate_resize(size(px(1200.0), px(900.0)));
        Self {
            _root: root,
            library: built.expect("the library is built with the window"),
            _backend: backend,
            log,
            profile: Some(ActiveProfile {
                id: "profile-1".to_owned(),
                name: "Office".to_owned(),
            }),
            recent,
            can_insert,
            visual,
        }
    }

    fn open(&mut self) {
        let profile = self.profile.clone();
        let recent = self.recent.clone();
        let can_insert = self.can_insert;
        let library = self.library.clone();
        self.visual.update(|window, cx| {
            library.update(cx, |library, cx| {
                library.open("", profile, can_insert, recent, window, cx)
            });
        });
        self.render();
    }

    fn render(&mut self) {
        // The focus trap mounts its contents on the frame after the dialog
        // opens, so a test renders a couple of frames before looking.
        for _ in 0..3 {
            self.visual.update(|window, cx| window.render_frame(cx));
        }
    }

    fn selector(id: &str) -> &'static str {
        Box::leak(id.to_owned().into_boxed_str())
    }

    fn find(&mut self, id: impl AsRef<str>) -> bool {
        self.render();
        self.visual
            .debug_bounds(Self::selector(id.as_ref()))
            .is_some()
    }

    fn click(&mut self, id: impl AsRef<str>) -> bool {
        self.render();
        let Some(bounds) = self.visual.debug_bounds(Self::selector(id.as_ref())) else {
            return false;
        };
        let center = bounds.center();
        self.visual
            .simulate_mouse_down(center, MouseButton::Left, Default::default());
        self.visual
            .simulate_mouse_up(center, MouseButton::Left, Default::default());
        self.render();
        true
    }

    fn click_or_panic(&mut self, id: impl AsRef<str>) {
        let id = id.as_ref().to_owned();
        assert!(self.click(&id), "{id} is on screen");
    }

    fn type_into(&mut self, id: impl AsRef<str>, text: &str) {
        self.click_or_panic(id);
        self.visual.simulate_input(text);
        self.render();
    }

    fn replace_into(&mut self, id: impl AsRef<str>, text: &str) {
        self.click_or_panic(id);
        self.press(modifier_a());
        self.visual.simulate_input(text);
        self.render();
    }

    fn press(&mut self, chord: &str) {
        self.render();
        self.visual.simulate_keystrokes(chord);
        self.render();
    }

    fn read<R>(&mut self, f: impl FnOnce(&CommandLibraryView) -> R) -> R {
        self.library.read_with(self.visual, |library, _| f(library))
    }

    fn dismiss_escape(&mut self) -> bool {
        let library = self.library.clone();
        let dismissed = self.visual.update(|window, cx| {
            library.update(cx, |library, cx| library.dismiss_escape(window, cx))
        });
        self.render();
        dismissed
    }

    fn set_editor_mcp(&mut self, enabled: bool) {
        let library = self.library.clone();
        self.visual.update(|_, cx| {
            library.update(cx, |library, cx| {
                if let Some(editor) = library.editor.as_mut() {
                    editor.mcp_enabled = enabled;
                }
                cx.notify();
            });
        });
        self.render();
    }
}

/// The modifier that selects a field's whole text on this platform.
fn modifier_a() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    }
}

fn saved_command(id: &str, name: &str, command_text: &str) -> SavedCommand {
    SavedCommand {
        id: id.to_owned(),
        name: name.to_owned(),
        command_text: command_text.to_owned(),
        description: String::new(),
        scope_type: "global".to_owned(),
        scope_id: None,
        shell_type: "any".to_owned(),
        platform: "any".to_owned(),
        is_favorite: false,
        confirm_before_run: false,
        sort_order: 0,
        use_count: 0,
        last_used_at: None,
        created_at: 1,
        updated_at: 1,
        tags: Vec::new(),
        variables: Vec::new(),
    }
}

fn recent_command(id: &str, command_text: &str) -> RecentCommand {
    RecentCommand {
        id: id.to_owned(),
        command_text: command_text.to_owned(),
        profile_id: None,
        profile_name: None,
        last_used_at: 1,
        use_count: 2,
    }
}

#[gpui_kit::test]
fn loading_search_tag_filter_and_modes_narrow_the_list(cx: &mut TestAppContext) {
    let mut deploy = saved_command("deploy", "Deploy API", "kubectl apply -f k8s.yaml");
    deploy.is_favorite = true;
    deploy.tags = vec!["prod".to_owned()];
    let mut logs = saved_command("logs", "Tail logs", "kubectl logs -f api");
    logs.tags = vec!["prod".to_owned()];
    let uptime = saved_command("uptime", "Uptime", "uptime");
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![deploy, logs, uptime],
        vec!["prod".to_owned(), "ops".to_owned()],
    ));
    let mut harness = Harness::new(
        cx,
        backend.clone(),
        true,
        vec![recent_command("recent", "git status")],
    );
    harness.open();

    assert!(harness.find(COMMAND_LIBRARY_ID));
    assert!(harness.find(row_id("deploy")));
    assert!(harness.find(row_id("logs")));
    assert!(harness.find(row_id("uptime")));

    harness.type_into(COMMAND_LIBRARY_SEARCH_ID, "logs");
    assert!(harness.find(row_id("logs")));
    assert!(!harness.find(row_id("deploy")));
    assert!(!harness.find(row_id("uptime")));

    harness.click_or_panic(COMMAND_LIBRARY_SEARCH_ID);
    harness.press(modifier_a());
    harness.press("backspace");
    harness.click_or_panic(mode_id(CommandLibraryMode::Favorites));
    assert!(harness.find(row_id("deploy")));
    assert!(!harness.find(row_id("logs")));

    harness.click_or_panic(mode_id(CommandLibraryMode::All));
    harness.click_or_panic(tag_filter_id("prod"));
    assert!(harness.find(row_id("deploy")));
    assert!(harness.find(row_id("logs")));
    assert!(!harness.find(row_id("uptime")));

    harness.click_or_panic(tag_filter_id("prod"));
    harness.click_or_panic(mode_id(CommandLibraryMode::Recent));
    assert!(harness.find(row_id("recent")));
    assert!(!harness.find(row_id("deploy")));
    assert!(harness.find(COMMAND_LIBRARY_INSERT_ID));
}

#[gpui_kit::test]
fn the_search_clear_button_clears_the_query(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![
            saved_command("deploy", "Deploy API", "kubectl apply -f k8s.yaml"),
            saved_command("uptime", "Uptime", "uptime"),
        ],
        Vec::new(),
    ));
    let mut harness = Harness::new(cx, backend, true, Vec::new());
    harness.open();

    harness.type_into(COMMAND_LIBRARY_SEARCH_ID, "deploy");
    assert_eq!(
        harness.read(|library| library.search_text().to_owned()),
        "deploy"
    );
    assert!(harness.find(row_id("deploy")));
    assert!(!harness.find(row_id("uptime")));

    harness.click_or_panic(COMMAND_LIBRARY_SEARCH_CLEAR_ID);
    assert_eq!(harness.read(|library| library.search_text().to_owned()), "");
    assert!(harness.find(row_id("deploy")));
    assert!(harness.find(row_id("uptime")));
}

#[gpui_kit::test]
fn a_command_is_created_and_edited_from_the_editor(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::default());
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_NEW_ID);
    assert!(harness.read(|library| library.editor.is_some()));
    harness.type_into(EDITOR_NAME_ID, "Pod logs");
    harness.type_into(EDITOR_COMMAND_ID, "kubectl logs {{pod}}");
    harness.render();
    assert!(harness.find(variable_row_id("pod")));
    harness.click_or_panic(EDITOR_SAVE_ID);

    let commands = backend.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "Pod logs");
    assert_eq!(commands[0].command_text, "kubectl logs {{pod}}");
    assert_eq!(commands[0].variables.len(), 1);
    assert_eq!(commands[0].variables[0].name, "pod");
    assert!(commands[0].variables[0].is_required);
    assert!(!harness.read(|library| library.editor.is_some()));
    assert!(harness.find(row_id(&commands[0].id)));
    assert!(harness.find(COMMAND_LIBRARY_PREVIEW_ID));

    let id = commands[0].id.clone();
    harness.click_or_panic(COMMAND_LIBRARY_EDIT_ID);
    harness.replace_into(EDITOR_NAME_ID, "Pod follow logs");
    harness.click_or_panic(EDITOR_SAVE_ID);

    let commands = backend.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].id, id);
    assert_eq!(commands[0].name, "Pod follow logs");
}

#[gpui_kit::test]
fn the_mcp_switch_is_off_by_default_and_persists_across_reloads(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::default());
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_NEW_ID);
    assert!(harness.find(EDITOR_MCP_ID));
    assert!(!harness.read(|library| library.editor.as_ref().unwrap().mcp_enabled));
    harness.type_into(EDITOR_NAME_ID, "Disk usage");
    harness.type_into(EDITOR_COMMAND_ID, "df -h");
    harness.set_editor_mcp(true);
    harness.click_or_panic(EDITOR_SAVE_ID);

    let commands = backend.commands();
    assert_eq!(commands.len(), 1);
    let id = commands[0].id.clone();
    assert_eq!(backend.mcp_enabled(), vec![id.clone()]);

    let mut reloaded = Harness::new(cx, backend.clone(), true, Vec::new());
    reloaded.open();
    reloaded.click_or_panic(COMMAND_LIBRARY_EDIT_ID);
    assert!(reloaded.read(|library| library.editor.as_ref().unwrap().mcp_enabled));
    reloaded.set_editor_mcp(false);
    reloaded.click_or_panic(EDITOR_SAVE_ID);
    assert!(backend.mcp_enabled().is_empty());
}

#[gpui_kit::test]
fn a_command_is_favorited_and_deleted_after_a_confirmation(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![saved_command("uptime", "Uptime", "uptime")],
        Vec::new(),
    ));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(favorite_id("uptime"));
    assert!(backend.commands()[0].is_favorite);

    harness.click_or_panic(COMMAND_LIBRARY_DELETE_ID);
    assert!(harness.find(COMMAND_LIBRARY_CONFIRM_ID));
    harness.click_or_panic(COMMAND_LIBRARY_CONFIRM_CANCEL_ID);
    assert!(harness.read(|library| library.confirm.is_none()));
    assert_eq!(backend.commands().len(), 1);

    harness.click_or_panic(COMMAND_LIBRARY_DELETE_ID);
    harness.click_or_panic(COMMAND_LIBRARY_CONFIRM_ACCEPT_ID);
    assert!(backend.commands().is_empty());
    assert!(!harness.find(row_id("uptime")));
    assert!(harness.read(|library| library.confirm.is_none()));
}

#[gpui_kit::test]
fn the_tag_manager_creates_renames_and_deletes_tags(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![saved_command("deploy", "Deploy", "kubectl apply")],
        Vec::new(),
    ));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_TAGS_ID);
    assert!(harness.read(|library| library.tag_manager.is_some()));
    harness.type_into(TAG_MANAGER_INPUT_ID, "prod");
    harness.click_or_panic(TAG_MANAGER_SAVE_ID);
    assert_eq!(backend.tags(), ["prod"]);

    harness.click_or_panic(tag_rename_id("prod"));
    harness.replace_into(TAG_MANAGER_INPUT_ID, "production");
    harness.press("enter");
    assert_eq!(backend.tags(), ["production"]);

    harness.click_or_panic(tag_delete_id("production"));
    assert!(backend.tags().is_empty());
    assert!(harness.find(tag_manager_dialog::TAG_MANAGER_EMPTY_ID));
}

#[gpui_kit::test]
fn the_variables_dialog_prefills_validates_and_inserts_the_exact_text(cx: &mut TestAppContext) {
    use tterm_core::command_library::models::CommandVariable;

    let mut command = saved_command(
        "ssh",
        "SSH",
        "ssh {{user}}@{{host}} -p {{port}} {{token}} {{env}} '{{other}}'",
    );
    command.variables = vec![
        CommandVariable {
            name: "user".to_owned(),
            label: "User".to_owned(),
            value_type: "text".to_owned(),
            default_value: Some("root".to_owned()),
            options_json: None,
            is_required: true,
            position: 0,
        },
        CommandVariable {
            name: "host".to_owned(),
            label: "Host".to_owned(),
            value_type: "text".to_owned(),
            default_value: None,
            options_json: None,
            is_required: true,
            position: 1,
        },
        CommandVariable {
            name: "port".to_owned(),
            label: "Port".to_owned(),
            value_type: "number".to_owned(),
            default_value: Some("22".to_owned()),
            options_json: None,
            is_required: true,
            position: 2,
        },
        CommandVariable {
            name: "token".to_owned(),
            label: "Token".to_owned(),
            value_type: "secret".to_owned(),
            default_value: Some("never-prefilled".to_owned()),
            options_json: None,
            is_required: true,
            position: 3,
        },
        CommandVariable {
            name: "env".to_owned(),
            label: "Environment".to_owned(),
            value_type: "choice".to_owned(),
            default_value: Some("prod".to_owned()),
            options_json: Some(r#"["dev","prod"]"#.to_owned()),
            is_required: false,
            position: 4,
        },
    ];
    let backend = Rc::new(MemoryBackend::with_commands(vec![command], Vec::new()));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_INSERT_ID);
    assert!(harness.read(|library| library.variables.is_some()));
    assert_eq!(
        harness.read(|library| library
            .variables
            .as_ref()
            .map(|state| state.value("user").to_owned())),
        Some("root".to_owned())
    );
    assert_eq!(
        harness.read(|library| library
            .variables
            .as_ref()
            .map(|state| state.value("token").to_owned())),
        Some(String::new()),
        "a secret never starts pre-filled"
    );
    assert_eq!(
        harness.read(|library| library
            .variables
            .as_ref()
            .map(|state| state.value("env").to_owned())),
        Some("prod".to_owned()),
        "an optional choice starts on its valid default"
    );

    harness.click_or_panic(VARIABLES_SUBMIT_ID);
    assert!(harness.find(variable_error_id("host")));
    assert!(harness.log.inserted().is_empty());

    harness.type_into(variable_input_id("host"), "example.com");
    harness.replace_into(variable_input_id("port"), "not-a-number");
    harness.click_or_panic(VARIABLES_SUBMIT_ID);
    assert!(harness.find(variable_error_id("port")));
    assert!(harness.log.inserted().is_empty());

    harness.replace_into(variable_input_id("port"), "2222");
    harness.type_into(variable_input_id("token"), "s3cret");
    assert!(harness.find(VARIABLES_PREVIEW_ID));
    let (masked, exact) = harness
        .read(|library| {
            library
                .variables
                .as_ref()
                .map(|state| (state.rendered(true), state.rendered(false)))
        })
        .expect("the variables dialog is open");
    assert!(
        masked.contains("••••••") && !masked.contains("s3cret"),
        "the preview masks the secret: {masked}"
    );
    assert!(exact.contains("s3cret") && !exact.contains('•'), "{exact}");
    assert!(exact.ends_with("'{{other}}'"), "{exact}");

    harness.click_or_panic(VARIABLES_SUBMIT_ID);
    assert_eq!(
        harness.log.inserted(),
        vec![(
            "ssh root@example.com -p 2222 s3cret prod '{{other}}'".to_owned(),
            Some("ssh".to_owned()),
        )]
    );
    assert_eq!(backend.used(), ["ssh"]);
    assert!(!harness.read(CommandLibraryView::is_open));
    assert_eq!(harness.log.closes.get(), 1);
}

#[gpui_kit::test]
fn a_variable_command_fills_and_inserts_into_the_compose_bar(cx: &mut TestAppContext) {
    use tterm_core::command_library::models::CommandVariable;

    let mut command = saved_command("ssh", "SSH", "ssh {{host}}");
    command.confirm_before_run = true;
    command.variables = vec![CommandVariable {
        name: "host".to_owned(),
        label: "Host".to_owned(),
        value_type: "text".to_owned(),
        default_value: None,
        options_json: None,
        is_required: true,
        position: 0,
    }];
    let backend = Rc::new(MemoryBackend::with_commands(vec![command], Vec::new()));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_COMPOSER_ID);
    assert!(
        harness.read(|library| library.variables.is_some()),
        "the variables dialog comes before the compose bar"
    );
    assert!(harness.log.composers.borrow().is_empty());

    harness.type_into(variable_input_id("host"), "example.com");
    harness.click_or_panic(VARIABLES_SUBMIT_ID);
    assert_eq!(
        &*harness.log.composers.borrow(),
        &[("ssh example.com".to_owned(), true)],
        "the filled command keeps the confirmation guard"
    );
    assert!(harness.log.inserted().is_empty());
    assert_eq!(backend.used(), ["ssh"]);
    assert_eq!(backend.commands()[0].use_count, 1);
    assert!(!harness.read(CommandLibraryView::is_open));
}

#[gpui_kit::test]
fn a_command_that_confirms_before_running_inserts_only_after_the_confirmation(
    cx: &mut TestAppContext,
) {
    let mut command = saved_command("drop", "Drop table", "dropdb production");
    command.confirm_before_run = true;
    let backend = Rc::new(MemoryBackend::with_commands(vec![command], Vec::new()));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_INSERT_ID);
    assert!(harness.read(|library| library.confirm.is_some()));
    harness.click_or_panic(COMMAND_LIBRARY_CONFIRM_CANCEL_ID);
    assert!(harness.log.inserted().is_empty());
    assert!(harness.read(CommandLibraryView::is_open));

    harness.click_or_panic(COMMAND_LIBRARY_INSERT_ID);
    harness.click_or_panic(COMMAND_LIBRARY_CONFIRM_ACCEPT_ID);
    assert_eq!(
        harness.log.inserted(),
        vec![("dropdb production".to_owned(), Some("drop".to_owned()))]
    );
    assert_eq!(backend.used(), ["drop"]);
    assert!(!harness.read(CommandLibraryView::is_open));

    let mut harness = Harness::new(cx, backend.clone(), false, Vec::new());
    harness.open();
    assert!(harness.click(COMMAND_LIBRARY_INSERT_ID));
    assert!(
        harness.log.inserted().is_empty(),
        "Insert does nothing without a terminal"
    );
}

#[gpui_kit::test]
fn escape_closes_the_topmost_dialog_before_the_library(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![saved_command("uptime", "Uptime", "uptime")],
        Vec::new(),
    ));
    let mut harness = Harness::new(cx, backend, true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_NEW_ID);
    assert!(harness.read(|library| library.editor.is_some()));
    assert!(harness.dismiss_escape());
    assert!(harness.read(|library| library.editor.is_none()));
    assert!(harness.read(CommandLibraryView::is_open));
    assert_eq!(harness.log.closes.get(), 0);

    assert!(harness.dismiss_escape());
    assert!(!harness.read(CommandLibraryView::is_open));
    assert_eq!(harness.log.closes.get(), 1);
    assert!(!harness.dismiss_escape());
}

#[gpui_kit::test]
fn a_draft_from_the_terminal_opens_the_editor_prefilled(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::default());
    let mut harness = Harness::new(cx, backend.clone(), false, Vec::new());
    harness.open();
    let draft = CommandDraft {
        name: "docker ps".to_owned(),
        command_text: "docker ps --format '{{.Names}}'".to_owned(),
        description: String::new(),
        tags: vec!["docker".to_owned()],
        scope_type: "profile".to_owned(),
        scope_id: Some("profile-1".to_owned()),
        is_favorite: true,
    };
    let library = harness.library.clone();
    harness.visual.update(|window, cx| {
        library.update(cx, |library, cx| {
            library.open_create_draft(draft.clone(), None, window, cx)
        });
    });
    harness.render();
    assert!(harness.read(|library| library.editor.is_some()));
    assert!(
        harness.find("command-library-editor-scope-profile"),
        "a saved profile scope stays visible without an active connection"
    );
    harness.click_or_panic(EDITOR_SAVE_ID);

    let commands = backend.commands();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].name, "docker ps");
    assert_eq!(commands[0].scope_type, "profile");
    assert_eq!(commands[0].scope_id.as_deref(), Some("profile-1"));
    assert_eq!(commands[0].tags, ["docker"]);
}

#[gpui_kit::test]
fn a_failed_load_shows_its_message_and_retries(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![saved_command("uptime", "Uptime", "uptime")],
        Vec::new(),
    ));
    backend.fail_load("the database is locked");
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    assert!(harness.find(COMMAND_LIBRARY_ERROR_ID));
    assert!(harness.find(COMMAND_LIBRARY_RETRY_ID));
    assert!(!harness.find(row_id("uptime")));
    assert!(!harness.find(COMMAND_LIBRARY_LIST_ID));

    backend.state.borrow_mut().fail_load = None;
    harness.click_or_panic(COMMAND_LIBRARY_RETRY_ID);
    assert!(!harness.find(COMMAND_LIBRARY_ERROR_ID));
    assert!(harness.find(row_id("uptime")));
}

#[gpui_kit::test]
fn the_tags_editor_adds_and_removes_the_commands_tags(cx: &mut TestAppContext) {
    let backend = Rc::new(MemoryBackend::with_commands(
        vec![saved_command("deploy", "Deploy", "kubectl apply")],
        vec!["ops".to_owned()],
    ));
    let mut harness = Harness::new(cx, backend.clone(), true, Vec::new());
    harness.open();

    harness.click_or_panic(COMMAND_LIBRARY_EDIT_ID);
    harness.click_or_panic(editor_tag_add_id("ops"));
    harness.render();
    assert!(harness.find(editor_tag_remove_id("ops")));
    harness.click_or_panic(editor_tag_remove_id("ops"));
    assert!(!harness.find(editor_tag_remove_id("ops")));
    harness.click_or_panic(EDITOR_CANCEL_ID);
    assert!(harness.read(|library| library.editor.is_none()));
}
