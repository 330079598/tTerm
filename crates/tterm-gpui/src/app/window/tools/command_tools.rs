//! The command library and the compose bar in the window.
//!
//! Both surfaces share one list of recent commands, the window's tab bindings
//! and the broadcast manager. The library types a saved command into the active
//! terminal or hands it to the compose bar; the bar sends one command to the
//! active pane or to the broadcast targets. Every effect goes through the tab
//! binding's single injection path, so a library insert, a composed command and
//! the SFTP drawer's `cd` cannot take different routes to the same PTY.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Stateful, Window};
use tterm_core::command_library::recent::{
    ExecutedCommand, RecentCommand, add_recent_command, create_command_draft,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::chord::format_chord;
use tterm_core::keymap::config::with_shortcut;
use tterm_core::services::AppServices;
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::theme::Theme;

use crate::app::injection::{InjectionPayload, InjectionScope};
use crate::app::window::Prototype;
use crate::app_window::chrome::actions::action_button;
use crate::broadcast::BroadcastManagerView;
use crate::command_composer::{
    CommandComposerView, ComposerCloseHook, ComposerHooks, ComposerTargetInfo, RecordRecentHook,
    SendBroadcastHook, SendRawHook, SendSingleHook, SubscribePromptsHook,
};
#[cfg(not(test))]
use crate::command_library::data::ServiceCommandLibraryBackend;
use crate::command_library::{
    ActiveProfile, CommandLibraryBackend, CommandLibraryHooks, CommandLibraryView,
    InsertCommandHook, LibraryCloseHook, LibraryToastHook, LoadInComposerHook,
};
use crate::locale::Locale;
use tterm_ui::components::icons::COMMAND_CARDS;

/// The title-bar button that opens the command library.
pub(in crate::app::window) const COMMAND_LIBRARY_BUTTON_ID: &str = "command-library-open";

/// The message a send reports when the active tab has no session left.
const SESSION_GONE: &str = "The terminal session is no longer running";

#[cfg(test)]
mod test_backend;

/// The command library, the compose bar and the recent list they share.
pub(in crate::app::window) struct CommandTools {
    /// The saved-command modal, painted at the window root.
    pub(in crate::app::window) library: Entity<CommandLibraryView>,
    /// The compose bar under the workspace.
    pub(in crate::app::window) composer: Entity<CommandComposerView>,
    /// The commands this window ran, newest first.
    recent: RefCell<Vec<RecentCommand>>,
    /// The target the bar was last told about, so an unchanged frame does not
    /// re-mark it dirty.
    last_target: RefCell<Option<ComposerTargetInfo>>,
    /// The resolved family last handed to the compose bar, recorded so tests
    /// can assert the CSS chain never reaches GPUI.
    #[cfg(test)]
    font_family: RefCell<Option<String>>,
}

/// Builds the library and the compose bar over the window's own state.
///
/// The bar is built first because the library hands it a command; both keep
/// weak handles on the window, so a closed window releases them.
pub(in crate::app::window) fn new_surfaces(
    locale: Entity<Locale>,
    theme: Theme,
    services: Arc<AppServices>,
    broadcast: Entity<BroadcastManagerView>,
    cx: &mut Context<Prototype>,
) -> CommandTools {
    let composer = new_composer(locale.clone(), theme, broadcast, cx);
    let library = new_library(locale, theme, composer.clone(), services, cx);
    CommandTools {
        library,
        composer,
        recent: RefCell::new(Vec::new()),
        last_target: RefCell::new(None),
        #[cfg(test)]
        font_family: RefCell::new(None),
    }
}

impl CommandTools {
    /// Gives the compose bar the single installed family the panes draw with.
    pub(in crate::app::window) fn set_font_family(&self, family: String, cx: &mut App) {
        #[cfg(test)]
        self.font_family.replace(Some(family.clone()));
        self.composer
            .update(cx, |composer, cx| composer.set_font_family(family, cx));
    }

    /// The family the compose bar was last given.
    #[cfg(test)]
    pub(in crate::app::window) fn font_family_for_test(&self) -> Option<String> {
        self.font_family.borrow().clone()
    }
}

/// Builds the compose bar with the hooks that write to the window.
fn new_composer(
    locale: Entity<Locale>,
    theme: Theme,
    broadcast: Entity<BroadcastManagerView>,
    cx: &mut Context<Prototype>,
) -> Entity<CommandComposerView> {
    let workspace = cx.weak_entity();
    let sending = workspace.clone();
    let on_send_single: SendSingleHook = Rc::new(move |text, _window, cx| {
        sending
            .update(cx, |prototype, _| prototype.send_composed_command(&text))
            .unwrap_or_else(|_| Err(SESSION_GONE.to_owned()))
    });
    let sending = workspace.clone();
    let on_send_raw: SendRawHook = Rc::new(move |bytes, _window, cx| {
        sending
            .update(cx, |prototype, _| prototype.send_raw_input(&bytes))
            .unwrap_or_else(|_| Err(SESSION_GONE.to_owned()))
    });
    let on_send_broadcast: SendBroadcastHook = Rc::new(move |command, _window, cx| {
        broadcast.update(cx, |manager, cx| manager.send_command_now(command, cx))
    });
    let subscribing = workspace.clone();
    let on_subscribe_prompts: SubscribePromptsHook = Rc::new(move |tab_id, cx| {
        subscribing
            .read_with(cx, |prototype, _| prototype.tab_binding(tab_id))
            .ok()
            .flatten()
            .and_then(|binding| binding.subscribe_composer_prompts())
    });
    let recording = workspace.clone();
    let on_record_recent: RecordRecentHook = Rc::new(move |command, cx| {
        let _ = recording.update(cx, |prototype, cx| {
            prototype.record_recent_command(command, cx);
        });
    });
    let closing = workspace;
    let on_close: ComposerCloseHook = Rc::new(move |window, cx| {
        defer_focus(closing.clone(), window, cx);
    });
    let hooks = ComposerHooks {
        on_send_single,
        on_send_raw,
        on_send_broadcast,
        on_subscribe_prompts: Some(on_subscribe_prompts),
        on_record_recent: Some(on_record_recent),
        on_close: Some(on_close),
    };
    cx.new(|cx| CommandComposerView::new(locale, theme, hooks, cx))
}

/// Builds the command library with the hooks that type into the window.
fn new_library(
    locale: Entity<Locale>,
    theme: Theme,
    composer: Entity<CommandComposerView>,
    services: Arc<AppServices>,
    cx: &mut Context<Prototype>,
) -> Entity<CommandLibraryView> {
    // A close that follows a hand-off to the compose bar must not take the
    // keyboard back from the bar it just focused.
    let handed_to_composer = Rc::new(Cell::new(false));
    let workspace = cx.weak_entity();
    let handoff = Rc::clone(&handed_to_composer);
    let on_load_in_composer: LoadInComposerHook = Rc::new(move |text, guarded, window, cx| {
        handoff.set(true);
        composer.update(cx, |composer, cx| {
            composer.load_text(text, guarded, window, cx);
        });
    });
    let inserting = workspace.clone();
    let on_insert_command: InsertCommandHook = Rc::new(move |text, _id, window, cx| {
        inserting
            .update(cx, |prototype, cx| {
                prototype.insert_library_command(&text, window, cx)
            })
            .unwrap_or_default()
    });
    let toasting = workspace.clone();
    let on_toast: LibraryToastHook = Rc::new(move |variant, title, description, cx| {
        let _ = toasting.update(cx, |prototype, cx| {
            prototype.push_toast(variant, title, description, cx);
        });
    });
    let closing = workspace;
    let close_after_handoff = Rc::clone(&handed_to_composer);
    let on_close: LibraryCloseHook = Rc::new(move |window, cx| {
        if close_after_handoff.replace(false) {
            return;
        }
        defer_focus(closing.clone(), window, cx);
    });
    let hooks = CommandLibraryHooks {
        on_insert_command,
        on_load_in_composer: Some(on_load_in_composer),
        on_close: Some(on_close),
        on_toast: Some(on_toast),
    };
    let backend = command_library_backend(&services);
    cx.new(|cx| CommandLibraryView::new(backend, locale, theme, hooks, cx))
}

/// The library's backend: the app database in production, memory in tests.
fn command_library_backend(services: &Arc<AppServices>) -> Rc<dyn CommandLibraryBackend> {
    #[cfg(test)]
    {
        let _ = services;
        Rc::new(test_backend::TestCommandLibraryBackend::default())
    }
    #[cfg(not(test))]
    {
        Rc::new(ServiceCommandLibraryBackend::new(
            services.shared.runtime.clone(),
        ))
    }
}

/// Focuses the active terminal after the surface that asked closes.
fn defer_focus(workspace: gpui_kit::WeakEntity<Prototype>, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let _ = workspace.update(cx, |prototype, cx| {
            prototype.focus_active_pane(window, cx);
        });
    });
}

impl Prototype {
    /// The title-bar button that opens the command library.
    pub(in crate::app::window) fn command_library_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = self.command_tools_text(cx, keys::command_library::TITLE);
        let hint = self.shortcut_hint(&label, KeymapActionId::CommandLibraryOpen);
        action_button(
            COMMAND_LIBRARY_BUTTON_ID,
            hint,
            COMMAND_CARDS,
            self.ui.theme,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_command_library(window, cx);
        }))
    }

    /// One label with the chord the window binds to `action`, as the
    /// WebView's `withShortcut(...)` tooltips show it.
    pub(in crate::app::window) fn shortcut_hint(
        &self,
        label: &str,
        action: KeymapActionId,
    ) -> String {
        let chord = self
            .factory
            .keymap
            .chord_for(action)
            .map(|chord| format_chord(&chord, cfg!(target_os = "macos")));
        with_shortcut(label, chord.as_deref())
    }

    /// Whether the command library modal is on screen.
    pub(in crate::app::window) fn command_library_is_open(&self, cx: &App) -> bool {
        self.ui.command_tools.library.read(cx).is_open()
    }

    /// Opens the library, or closes it when it is already on screen.
    pub(in crate::app::window) fn toggle_command_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.command_library_is_open(cx) {
            self.dismiss_command_library_escape(window, cx);
            return;
        }
        self.open_command_library_with(None, window, cx);
    }

    /// Opens the library with `query` already in its search field.
    ///
    /// The pane's context menu passes the selected text, so Find in Command
    /// Library searches for the command the user was looking at.
    pub(in crate::app::window) fn open_command_library_with(
        &mut self,
        query: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = self.ui.command_tools.recent.borrow().clone();
        let profile = self.active_library_profile(cx);
        let can_insert = self
            .active_tab_binding()
            .and_then(|binding| binding.session())
            .is_some_and(|session| session.is_live());
        let query = query.unwrap_or_default();
        self.ui.command_tools.library.update(cx, |library, cx| {
            library.open(query, profile, can_insert, recent, window, cx);
        });
    }

    /// Opens the library's editor over a draft of `command`.
    ///
    /// Returns whether the draft held anything, so Save Selected Command only
    /// consumes its chord when there is a command to save.
    pub(in crate::app::window) fn open_command_library_save_draft(
        &mut self,
        command: &str,
        profile: Option<ActiveProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let profile_id = profile.as_ref().map(|profile| profile.id.as_str());
        let draft = create_command_draft(command, profile_id);
        if draft.command_text.is_empty() {
            return false;
        }
        self.ui.command_tools.library.update(cx, |library, cx| {
            library.open_create_draft(draft, profile, window, cx);
        });
        true
    }

    /// The saved profile the active tab's library commands are scoped to.
    fn active_library_profile(&self, cx: &App) -> Option<ActiveProfile> {
        self.library_profile(self.tabs.active_id(), cx)
    }

    /// The saved profile `tab_id`'s library commands are scoped to.
    pub(in crate::app::window) fn library_profile(
        &self,
        tab_id: usize,
        cx: &App,
    ) -> Option<ActiveProfile> {
        let tab = self.tabs.get(tab_id)?;
        let binding = tab.binding.as_ref()?;
        let id = binding.saved_profile_id()?;
        Some(ActiveProfile {
            id,
            name: tab.display_title(self.ui.locale.read(cx)),
        })
    }

    /// Escape closes the topmost library dialog, then the library.
    pub(in crate::app::window) fn dismiss_command_library_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui
            .command_tools
            .library
            .update(cx, |library, cx| library.dismiss_escape(window, cx))
    }

    /// The library modal at the window root, while it is open.
    pub(in crate::app::window) fn command_library_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .command_tools
            .library
            .update(cx, |library, cx| library.overlay(window, cx))
    }

    /// The compose bar under the workspace, while it is open.
    pub(in crate::app::window) fn command_composer_dock(
        &self,
        cx: &App,
    ) -> Option<Entity<CommandComposerView>> {
        let composer = &self.ui.command_tools.composer;
        composer.read(cx).is_open().then(|| composer.clone())
    }

    /// Opens or closes the compose bar.
    pub(in crate::app::window) fn toggle_command_composer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_command_tools(cx);
        self.ui
            .command_tools
            .composer
            .update(cx, |composer, cx| composer.toggle(window, cx));
    }

    /// Tells the compose bar which pane it sends to and how many broadcast
    /// targets exist.
    ///
    /// The setters are called only when a value changed, because the bar marks
    /// itself dirty on every call and Render runs on each frame.
    pub(in crate::app::window) fn sync_command_tools(&mut self, cx: &mut Context<Self>) {
        let target = self.composer_target(cx);
        let count = self.ui.broadcast.manager.read(cx).broadcast_target_count();
        let font = self.factory.resolved_font_family(cx);
        let working = WorkingStyle::from_id(
            &self
                .factory
                .config
                .read(cx)
                .config()
                .tab_agent_indicator
                .working,
        );
        let tools = &self.ui.command_tools;
        if *tools.last_target.borrow() != target {
            let next = target.clone();
            tools
                .composer
                .update(cx, |composer, cx| composer.set_target(next, cx));
            *tools.last_target.borrow_mut() = target;
        }
        tools.set_font_family(font, cx);
        tools.composer.update(cx, |composer, cx| {
            composer.set_broadcast_target_count(count, cx);
            composer.set_working_style(working, cx);
        });
    }

    /// The pane the compose bar sends to, while the active tab has a session.
    pub(in crate::app::window) fn composer_target(&self, cx: &App) -> Option<ComposerTargetInfo> {
        let tab = self.tabs.active();
        let binding = tab.binding.as_ref()?;
        Some(ComposerTargetInfo {
            tab_id: binding.tab_id().to_owned(),
            title: tab.display_title(self.ui.locale.read(cx)),
            can_send: binding.session().is_some_and(|session| session.is_live()),
            is_remote: binding.is_ssh(),
            has_command_marks: binding.has_command_marks(),
        })
    }

    /// Types one saved command into the active term.
    ///
    /// Returns whether it went in, so the library keeps the modal open when the
    /// session is gone.
    fn insert_library_command(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(binding) = self.active_tab_binding() else {
            self.report_send_failure(
                cx,
                keys::command_library::MESSAGE_TERMINAL_UNAVAILABLE,
                None,
            );
            return false;
        };
        match binding.inject_input(
            InjectionPayload::InsertText(text),
            InjectionScope::Interactive,
        ) {
            Ok(()) => {
                self.focus_active_pane(window, cx);
                true
            }
            Err(error) => {
                self.report_send_failure(
                    cx,
                    keys::command_library::MESSAGE_INSERT_FAILED,
                    Some(error),
                );
                false
            }
        }
    }

    /// Sends one composed command to the active term.
    fn send_composed_command(&self, text: &str) -> Result<(), String> {
        let binding = self
            .active_tab_binding()
            .ok_or_else(|| SESSION_GONE.to_owned())?;
        binding.inject_input(
            InjectionPayload::ComposedCommand(text),
            InjectionScope::Interactive,
        )
    }

    /// Writes control keys to the active term.
    fn send_raw_input(&self, bytes: &[u8]) -> Result<(), String> {
        let binding = self
            .active_tab_binding()
            .ok_or_else(|| SESSION_GONE.to_owned())?;
        binding.inject_input(
            InjectionPayload::RawBytes(bytes),
            InjectionScope::Interactive,
        )
    }

    /// Shows one destructive toast for a send that could not happen.
    fn report_send_failure(
        &self,
        cx: &mut Context<Self>,
        key: TranslationKey,
        description: Option<String>,
    ) {
        let title = self.command_tools_text(cx, key);
        self.push_toast(ToastVariant::Destructive, title, description, cx);
    }

    /// Records a command the window just ran and updates both surfaces.
    ///
    /// The updates are deferred because the compose bar's own send handler is
    /// running when the hook fires; updating the bar inside itself would panic.
    fn record_recent_command(&self, command: String, cx: &mut Context<Self>) {
        let profile_id = self
            .active_tab_binding()
            .and_then(|binding| binding.saved_profile_id());
        let profile_name = profile_id
            .as_ref()
            .map(|_| self.tabs.active().saved.title.trim().to_owned());
        let executed = ExecutedCommand {
            command_text: command,
            profile_id,
            profile_name,
            executed_at: tterm_core::ssh::store::now_unix_ms(),
        };
        let next = add_recent_command(&self.ui.command_tools.recent.borrow(), &executed);
        *self.ui.command_tools.recent.borrow_mut() = next.clone();
        let library = self.ui.command_tools.library.clone();
        let composer = self.ui.command_tools.composer.clone();
        cx.defer(move |cx| {
            library.update(cx, |library, cx| {
                library.set_recent_commands(next.clone(), cx);
            });
            composer.update(cx, |composer, cx| composer.set_recent_commands(next, cx));
        });
        #[cfg(not(test))]
        self.persist_recent_command(executed);
    }

    /// Stores a run in the app database, off the UI thread.
    #[cfg(not(test))]
    fn persist_recent_command(&self, executed: ExecutedCommand) {
        let runtime = self.factory.sessions.services().shared.runtime.clone();
        runtime.spawn(async move {
            if let Err(error) =
                tterm_core::command_library::recent_store::record_recent_command(executed).await
            {
                eprintln!("tterm-gpui: failed to record a recent command: {error}");
            }
        });
    }

    /// One command-library label in the window's current language.
    fn command_tools_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a command label: {error}");
            key.as_str().to_owned()
        })
    }
}

/// Loads the commands this client ran before, off the UI thread.
#[cfg(not(test))]
pub(in crate::app::window) fn load_recent_commands(
    services: &Arc<AppServices>,
    cx: &mut Context<Prototype>,
) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    services.shared.runtime.spawn(async move {
        let loaded = tterm_core::command_library::recent_store::load_recent_commands().await;
        let _ = sender.send(loaded);
    });
    cx.spawn(async move |prototype, cx| {
        let Ok(Ok(recent)) = receiver.await else {
            return;
        };
        let _ = prototype.update(cx, |prototype, cx| {
            *prototype.ui.command_tools.recent.borrow_mut() = recent.clone();
            prototype
                .ui
                .command_tools
                .library
                .update(cx, |library, cx| {
                    library.set_recent_commands(recent.clone(), cx);
                });
            prototype
                .ui
                .command_tools
                .composer
                .update(cx, |composer, cx| composer.set_recent_commands(recent, cx));
        });
    })
    .detach();
}
