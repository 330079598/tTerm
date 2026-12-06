//! The native workspace window and its independently owned terminal sessions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

mod agent_resume;
mod agent_resume_notice;
use agent_resume::controller::{AttachOptions, Controller};
#[cfg(all(feature = "automation", debug_assertions))]
mod automation;
mod background;
mod broadcast_panel;
#[cfg(test)]
mod command_broadcast_tests;
mod command_tools;
mod connection_header;
mod connection_notices;
mod connection_progress;
mod context_menu;
mod drag;
mod events;
mod failed_tab;
mod generation;
mod history;
mod ime_guard;
mod keyboard;
mod launch;
mod launch_dirs;
mod link_open;
mod live_settings;
mod live_theme;
mod local_shell_failed_bar;
mod motion;
pub(super) mod native_bridge;
mod notifications;
mod nudge;
mod overflow;
mod p5_platform;
#[cfg(test)]
mod p5_platform_tests;
#[cfg(test)]
mod pane_host_tests;
mod password_prompt;
mod picker;
pub(super) mod production;
mod profile_launch;
#[cfg(test)]
mod reconnect_tests;
mod remote_agent_dialog;
mod saved_connections;
#[cfg(test)]
mod saved_connections_tests;
pub(super) mod search;
#[cfg(test)]
mod search_workspace_tests;
mod server_monitor_panel;
#[cfg(test)]
mod server_monitor_tests;
mod session_workspace;
mod settings_page;
#[cfg(all(debug_assertions, feature = "automation"))]
pub(super) mod settings_page_capture;
#[cfg(test)]
mod settings_page_tests;
#[cfg(test)]
#[path = "../sftp_drawer/actions_window_tests.rs"]
mod sftp_drawer_actions_tests;
#[cfg(test)]
#[path = "../sftp_drawer/window_tests.rs"]
mod sftp_drawer_tests;
mod sftp_panel;
mod shell_launcher;
#[cfg(test)]
mod split_session_tests;
mod split_state;
mod split_ui;
pub(super) mod ssh_prompts;
pub(super) mod ssh_tui_field;
mod strip;
mod tab_card;
mod tab_context_menu;
mod tabs;
mod template_actions;
mod template_ui;
mod terminal_font;
#[cfg(test)]
mod terminal_font_tests;
mod title;
pub(super) mod toast;
#[cfg(test)]
mod transfer_manager_tests;
mod transfer_panel;
/// The Port Forwarding page, its dialogs and its card actions.
pub(super) mod tunnel_page;
#[cfg(test)]
mod tunnel_page_flow_tests;
#[cfg(test)]
mod tunnel_page_tests;
use failed_tab::{FailedTab, failed, saved_agent_resume};
use history::{history_capacity, subscribe_history};
use live_theme::{Subscriptions, WindowUi, is_dark_appearance};
use tabs::Tabs;

use gpui_kit::prelude::*;
use gpui_kit::{App, Entity, Task, Window, WindowBackgroundAppearance, div, px};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::agent_status::AgentResumeSession;
#[cfg(test)]
use tterm_core::config::AppConfig;
use tterm_core::events::AppEvent;
use tterm_core::i18n::catalogue::Catalogue;
use tterm_core::i18n::keys;
use tterm_core::i18n::language::Language;
use tterm_core::services::AppServices;
use tterm_core::workspace::tab::Tab;
use tterm_core::workspace::tab_attention::TabAttentionStore;
use tterm_terminal::grid::{CellSize, GridSize};
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::snapshot::CursorShape;
use tterm_terminal::terminal::Config;
#[cfg(test)]
use tterm_terminal::terminal::Terminal;
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use self::context_menu::{PaneContextMenu, view_handler};
use super::binding::jump_route::JumpHostRouteInfo;
use super::binding::{SessionManager, TabBinding};
use super::clipboard::{PasteController, local_drop_text};
use super::command::{CommandSpec, TabLaunch};
use super::conpty::log_conpty_source;
use super::intents::DEFAULT_TITLE;
use super::keymap::{KeymapRouter, encoder_config, route_keymap};
use super::session::RefreshWatch;
use crate::app_window::chrome::shell;
use crate::app_window::state;
use crate::app_window::state::WindowGeometry;
use crate::app_window::theme::{self, ResolvedTheme};
use crate::config_state::ConfigState;
use crate::local_shells_setting::LocalShellsSetting;
use crate::locale::{Locale, LocaleGlobal};
use crate::scrollback_setting::ScrollbackSetting;
use saved_connections::SavedConnectionsUi;
use settings_page::SettingsPage;
use template_ui::TemplateUi;
use tunnel_page::TunnelPage;

const INITIAL_GRID: GridSize = GridSize {
    columns: 80,
    screen_lines: 24,
};
const INITIAL_CELL: CellSize = CellSize {
    width: 8,
    height: 16,
};

use launch::PrototypeStartup;
#[cfg(test)]
use launch::startup_config;
use password_prompt::controller::PasswordPromptController;

/// The root owns the session manager even when the initial tab fails to open.
pub(super) struct Prototype {
    nudge: Option<(usize, std::time::Instant)>,
    splits: split_state::SplitState,
    drag_layout: drag::DragLayout,
    picker: Option<picker::TabPicker>,
    overflow: overflow::TabViewport,
    tabs: Tabs<WindowTab>,
    workspace: session_workspace::save::WorkspacePersistence,
    workspace_timer: Option<Task<()>>,
    next_saved_tab: u64,
    missing_folders: Vec<String>,
    closing: bool,
    /// Why the last close attempt kept the window open, if it did.
    close_error: Option<String>,
    /// Whether the singleton settings page exists in the tab strip.
    settings_tab_open: bool,
    /// Whether the settings page is the active tab.
    settings_open: bool,
    /// Close and quit requests, the remembered choice and the modal's focus.
    background: background::BackgroundState,
    /// Proxy, host-key and authentication questions waiting for an answer.
    ssh_prompts: ssh_prompts::SshPromptState,
    /// The connection notices each tab's generation already announced.
    connection_notices: connection_notices::ConnectionNotices,
    pending_profile_opens: std::collections::HashSet<String>,
    factory: TabFactory,
    current_title: String,
    system_dark: bool,
    theme_subscriptions: Subscriptions,
    /// The background appearance last handed to the platform window, so a
    /// frame does not reapply it.
    window_background: Option<WindowBackgroundAppearance>,
    ui: WindowUi,
    /// What each tab wants attention for, and how it is announced.
    notifications: notifications::NotificationController,
    /// The agents on an SSH host, while their dialog is open.
    remote_agent_dialog: Option<Entity<remote_agent_dialog::RemoteAgentIntegrationDialog>>,
}

struct TabFactory {
    sessions: Rc<SessionManager>,
    config: Entity<ConfigState>,
    keyboard: tterm_terminal_view::input::keyboard::EncoderConfig,
    keymap: Rc<KeymapRouter>,
    theme: ResolvedTheme,
    /// The runtime font zoom, an offset from the configured size. It lasts as
    /// long as the window and never reaches `config.json`.
    font_zoom: Cell<i32>,
    /// Opens a pane's links through the platform's URL handler.
    link_opener: link_open::Opener,
    /// Where server monitor samples come from; tests install an in-memory
    /// backend here instead of talking to the host.
    monitor_backend_override: Option<Arc<dyn crate::server_monitor::MonitorBackend>>,
}

struct WindowTab {
    saved_id: String,
    saved: Tab,
    restored: bool,
    default_shell: bool,
    may_resume_agent: bool,
    agent_resume: Option<AgentResumeSession>,
    agent_resume_controller: Option<Controller>,
    search: picker::ConnectionLabel,
    fallback_key: tterm_core::i18n::translate::TranslationKey,
    view: Entity<TerminalView>,
    search_bar: Option<Entity<search::SearchBar>>,
    binding: Option<Rc<TabBinding>>,
    title: Arc<Mutex<Option<String>>>,
    program_title: RefCell<Option<String>>,
    paste_controller: Option<Entity<PasteController>>,
    context_menu: Option<Entity<PaneContextMenu>>,
    /// The tab's SSH server monitor; `None` on a tab that has no SSH session.
    server_monitor: Option<Entity<crate::server_monitor::ServerMonitorView>>,
    /// The tab's saved-password offers, feedback and Caps Lock notice.
    password_prompt: PasswordPromptController,
}

impl WindowTab {
    pub(super) fn saved_id(&self) -> &str {
        &self.saved_id
    }

    pub(super) fn saved(&self) -> &Tab {
        &self.saved
    }

    pub(super) fn agent_resume(&self) -> Option<&AgentResumeSession> {
        self.agent_resume.as_ref()
    }

    pub(super) fn set_agent_resume(&mut self, resume: Option<AgentResumeSession>) {
        self.agent_resume = resume;
    }

    pub(super) fn may_resume_agent(&self) -> bool {
        self.may_resume_agent
    }
}

impl Prototype {
    fn new(
        cx: &mut Context<Self>,
        startup: PrototypeStartup,
        geometry: Entity<WindowGeometry>,
    ) -> Self {
        let PrototypeStartup {
            command,
            workspace,
            sessions,
            events,
            keyboard,
            keymap,
            locale,
            config,
            theme: app_theme,
        } = startup;
        let theme = app_theme.ui;
        tterm_ui::sync_toolkit_theme(theme, cx);
        let toast_center = live_theme::new_toast_center(theme, &config, &locale, cx);
        let session_workspace::StartupWorkspace {
            load,
            persistence,
            restore,
            legacy,
        } = workspace;
        let setting =
            cx.new(|cx| ScrollbackSetting::new(config.clone(), locale.clone(), theme, cx));
        let local_shells =
            cx.new(|cx| LocalShellsSetting::new(config.clone(), locale.clone(), theme, cx));
        let terminal_palette = app_theme.terminal_palette();
        let page = cx.new(|cx| {
            SettingsPage::new(
                locale.clone(),
                theme,
                terminal_palette,
                setting.clone(),
                local_shells,
                Some(sessions.services()),
                cx,
            )
        });
        let theme_subscriptions = Subscriptions::install(cx, &page, &config);
        cx.observe(&page, |_, _, cx| cx.notify()).detach();
        let template_ui = TemplateUi::for_workspace(config.clone(), locale.clone(), theme, cx);
        let saved_connections =
            SavedConnectionsUi::for_workspace(sessions.services(), locale.clone(), theme, cx);
        let tunnel_page = TunnelPage::new(sessions.services(), locale.clone(), theme, cx);
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        cx.observe(&geometry, |_, _, cx| cx.notify()).detach();
        subscribe_history(cx, &config, &sessions).detach();
        let services = sessions.services();
        let surfaces =
            transfer_panel::new_surfaces(locale.clone(), theme, Arc::clone(&services), &config, cx);
        let ui = WindowUi::new(
            locale.clone(),
            geometry,
            &app_theme,
            live_theme::WindowUiPages::new(page, template_ui, saved_connections, tunnel_page),
            surfaces,
            toast_center,
        );
        native_bridge::install_config_observer(cx, config.clone(), Arc::clone(&services));
        let factory = TabFactory {
            link_opener: link_open::opener(
                Arc::clone(&services),
                ui.toast_center.clone(),
                ui.locale.clone(),
            ),
            font_zoom: Cell::new(0),
            monitor_backend_override: None,
            sessions,
            config,
            keyboard,
            keymap,
            theme: app_theme,
        };
        strip::register_actions(&factory.keymap);
        template_ui::register_actions(&factory.keymap);
        let launch_dirs::StartupTabs {
            tabs,
            splits,
            next_saved_tab,
            missing_folders,
        } = launch_dirs::build_startup_tabs(&factory, command, restore, load, legacy, &locale, cx);
        let notifications =
            notifications::NotificationController::new(factory.sessions.attention());
        let mut prototype = Self {
            tabs,
            splits,
            workspace: persistence,
            workspace_timer: None,
            next_saved_tab,
            missing_folders,
            closing: false,
            close_error: None,
            settings_tab_open: false,
            settings_open: false,
            background: background::BackgroundState::new(cx),
            ssh_prompts: ssh_prompts::SshPromptState::new(Arc::clone(&services.shared.prompts), cx),
            connection_notices: Default::default(),
            pending_profile_opens: Default::default(),
            picker: None,
            overflow: Default::default(),
            drag_layout: Default::default(),
            nudge: None,
            factory,
            current_title: DEFAULT_TITLE.to_string(),
            system_dark: is_dark_appearance(cx.window_appearance()),
            theme_subscriptions,
            window_background: None,
            ui,
            notifications,
            remote_agent_dialog: None,
        };
        prototype.publish_workspace(cx);
        prototype.subscribe_shared_font(cx).detach();
        for subscription in prototype.subscribe_live_settings(cx) {
            subscription.detach();
        }
        #[cfg(not(test))]
        command_tools::load_recent_commands(&services, cx);
        prototype.spawn_event_loop(events, services, cx);
        prototype
    }

    /// Dispatches the application events the window owns.
    ///
    /// The task owns the receiver and the services, so the loop ends with the
    /// window instead of keeping a closed one alive.
    fn spawn_event_loop(
        &self,
        mut events: UnboundedReceiver<AppEvent>,
        services: Arc<AppServices>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |prototype, cx| {
            while let Some(event) = events.recv().await {
                let mut will_quit = None;
                let updated = prototype.update_in(cx, |prototype, window, cx| {
                    if prototype.ui.tunnel_page.handle_event(&event, cx) {
                        return;
                    }
                    if prototype.background.record(&event) {
                        will_quit = prototype.background.take_will_quit_for_target();
                        cx.notify();
                        return;
                    }
                    // Launch folders, notification clicks and tray page
                    // requests are not tab-scoped, so they are applied before
                    // the tab lookup would drop them.
                    if prototype.handle_platform_event(&event, window, cx) {
                        return;
                    }
                    // Proxy approval is global, so it is recorded before the
                    // window decides whether the event names a tab.
                    if prototype.ssh_prompts.record_proxy(&event) {
                        cx.notify();
                        return;
                    }
                    // A tunnel is not a tab either, so its host-key questions
                    // are recorded before the tab lookup drops them.
                    if prototype.ssh_prompts.record_tunnel_host_key(&event) {
                        cx.notify();
                        return;
                    }
                    // SFTP deletions report progress through events, so the
                    // drawer follows them even when its tab is not the one in
                    // sight.
                    if let AppEvent::Sftp(event) = &event {
                        prototype.handle_sftp_event(event, cx);
                    }
                    // A failed session log has no surface of its own, so it
                    // reaches the user as a toast above the workspace.
                    if let AppEvent::SessionLog(event) = &event {
                        prototype.report_session_log_event(event, cx);
                    }
                    let tterm_core::events::EventName::TabScoped { tab_id, .. } = event.name()
                    else {
                        return;
                    };
                    let Some(binding) = prototype.factory.sessions.tab(&tab_id) else {
                        return;
                    };
                    prototype.dispatch_tab_event(&binding, event, &services, cx);
                });
                if updated.is_err() {
                    break;
                }
                if let Some(handle) = will_quit {
                    let root = prototype.clone();
                    let _ = handle.update(cx, |_, window, cx| {
                        let _ = root.update(cx, |prototype, cx| {
                            prototype.begin_close(window, cx);
                        });
                    });
                }
            }
        })
        .detach();
    }
}

impl TabFactory {
    fn open_binding(
        &self,
        id: usize,
        connection: Result<tterm_core::core::session::types::PtyConnectionOptions, String>,
        launch: &mut TabLaunch,
        palette: &TerminalPalette,
    ) -> (Option<Rc<TabBinding>>, Option<String>) {
        let saved_profile_id = connection
            .as_ref()
            .ok()
            .and_then(|connection| launch.saved_profile_id(connection));
        let jump_host_route = connection
            .as_ref()
            .ok()
            .and_then(JumpHostRouteInfo::from_options);
        match connection {
            Ok(connection) => {
                let binding = self.sessions.open_with_history(
                    format!("gpui-{id}"),
                    connection,
                    INITIAL_GRID,
                    INITIAL_CELL,
                    palette.clone(),
                    launch.take_restored_history(),
                );
                binding.set_saved_profile_id(saved_profile_id);
                binding.set_quick_connect_target(launch.quick_connection_target().cloned());
                binding.set_jump_host_route(jump_host_route);
                let error = binding.scoped_state().start_error().map(str::to_string);
                (Some(binding), error)
            }
            Err(error) => (None, Some(error)),
        }
    }

    fn open(
        &self,
        id: usize,
        command: CommandSpec,
        locale: &Entity<Locale>,
        cx: &mut Context<Prototype>,
    ) -> WindowTab {
        self.open_launch(
            id,
            TabLaunch::command(format!("tab-{id}"), command),
            locale,
            cx,
        )
    }

    fn open_launch(
        &self,
        id: usize,
        mut launch: TabLaunch,
        locale: &Entity<Locale>,
        cx: &mut Context<Prototype>,
    ) -> WindowTab {
        let fallback_key = if launch.is_ssh() {
            keys::TAB_SSH
        } else {
            keys::TAB_TERMINAL
        };
        let connection = launch.connection_options();
        let search =
            picker::ConnectionLabel::new_parts(launch.search_kind(), connection.as_ref().ok());
        let saved = launch.saved().clone();
        let saved_id = launch.saved_id().to_string();
        let palette = self.theme.palette_for_tab(&saved);
        let restored = launch.is_restored();
        let default_shell = launch.is_default_shell();
        let may_resume_agent = launch.may_resume_agent();
        let is_ssh = launch.is_ssh();
        let local_shell = launch.local_shell().map(str::to_owned);
        let local_custom_path = launch.local_custom_path().map(str::to_owned);
        let agent_resume = saved_agent_resume(&saved);
        let drop_text = connection.as_ref().ok().and_then(local_drop_text);
        let initial = self.config.read(cx).config().clone();
        let services = self.sessions.services();
        let (binding, open_error) = self.open_binding(id, connection, &mut launch, &palette);
        let font = self.shared_font(cx);
        let attachment = binding.as_ref().and_then(|binding| binding.attach());
        let Some(attachment) = attachment else {
            let error = open_error.unwrap_or_else(|| "Failed to start terminal".to_string());
            return failed(
                cx,
                FailedTab {
                    saved_id,
                    saved,
                    restored,
                    default_shell,
                    may_resume_agent,
                    agent_resume,
                    binding,
                    fallback_key,
                    search,
                },
                error,
                font,
                palette.clone(),
                Arc::clone(&services),
                &initial,
            );
        };
        log_conpty_source();
        let model = attachment.model();
        let title = attachment.title();
        let session_nonce = attachment.session_nonce();
        let Some(binding) = binding else {
            return failed(
                cx,
                FailedTab {
                    saved_id,
                    saved,
                    restored,
                    default_shell,
                    may_resume_agent,
                    agent_resume,
                    binding: None,
                    fallback_key,
                    search,
                },
                "The terminal tab was not registered".to_string(),
                font,
                palette,
                services,
                &initial,
            );
        };
        notifications::attach_tab_notifications(&binding, cx);
        let agent_resume_controller = binding.session().and_then(|session| {
            Controller::attach(
                cx.weak_entity(),
                AttachOptions {
                    tab: id,
                    binding: Rc::clone(&binding),
                    session,
                    restored: agent_resume.clone(),
                    may_resume: may_resume_agent,
                    is_ssh,
                    local_shell,
                    local_custom_path,
                    config: self.config.clone(),
                },
                cx,
            )
        });
        let server_monitor = self.server_monitor(&binding, &saved, session_nonce, &initial, cx);
        let keymap_route = Rc::clone(&self.keymap);
        let paste_controller = cx.new(|cx| {
            PasteController::new(
                cx,
                locale.clone(),
                &initial,
                Rc::clone(&binding),
                session_nonce,
            )
        });
        let paste_gate = super::clipboard::view_gate(&paste_controller, &binding, session_nonce);
        let root = cx.weak_entity();
        let context_menu = cx.new(move |_| {
            PaneContextMenu::new(self.theme.ui, link_open::menu_handler(&self.link_opener))
                .with_remote_agent_dialog(root, id, is_ssh)
        });
        let config = TerminalViewConfig {
            font,
            palette,
            keyword_highlight: live_settings::resolve_tab_highlight_policy(
                &initial.keyword_highlight,
                live_settings::tab_highlight_choice(&saved),
            ),
            padding: self.shared_padding(cx),
            input: Some(Rc::new(attachment.input())),
            resize: Some(Rc::new(attachment.resizer())),
            keyboard: self.keyboard,
            keymap: Some(Rc::new(move |event| route_keymap(&keymap_route, event))),
            paste_gate: Some(paste_gate),
            copy_on_select: initial.copy_on_select,
            right_click_paste: initial.right_click_paste,
            context_menu: Some(view_handler(context_menu.clone())),
            link_open: Some(link_open::view_handler(&self.link_opener)),
            link_open_hint: Some(link_open::hint(locale.read(cx))),
            drop_text,
            ..TerminalViewConfig::default()
        };
        let view = cx.new(|cx| TerminalView::new(cx, model, config));
        Self::spawn_output_wake(id, attachment.subscribe(), Arc::clone(&title), cx);
        WindowTab {
            saved_id,
            saved,
            restored,
            default_shell,
            may_resume_agent,
            agent_resume,
            agent_resume_controller,
            search,
            fallback_key,
            view,
            search_bar: None,
            // Built before the binding moves into the tab.
            password_prompt: self.password_prompt(id, &binding, session_nonce, &initial, cx),
            binding: Some(binding),
            title,
            program_title: RefCell::default(),
            paste_controller: Some(paste_controller),
            context_menu: Some(context_menu),
            server_monitor,
        }
    }

    /// Repaints the tab for as long as its session reports output.
    ///
    /// The task owns the wake subscription, so it stops with the session and
    /// never keeps a closed tab's view alive.
    fn spawn_output_wake(
        id: usize,
        mut wake: RefreshWatch,
        wake_title: Arc<Mutex<Option<String>>>,
        cx: &mut Context<Prototype>,
    ) {
        cx.spawn(async move |prototype, cx| {
            while wake.changed().await {
                wake.acknowledge();
                let updated = prototype.update(cx, |prototype, cx| {
                    if prototype.visible_ids().contains(&id)
                        && let Some(tab) = prototype.tabs.get(id)
                    {
                        tab.view.update(cx, |view, cx| view.notify_output(cx));
                    }
                    if wake_title.lock().is_ok_and(|title| title.is_some()) {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Prototype {
    /// Switches the shared locale for this session only. Persisting the
    /// choice stays with the configuration settings (P3-02).
    #[cfg(all(feature = "automation", debug_assertions))]
    pub(super) fn set_language(&mut self, language: Language, cx: &mut Context<Self>) {
        self.ui
            .locale
            .update(cx, |locale, cx| locale.set_language(language, cx));
        cx.notify();
    }
}

impl Render for Prototype {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_keymap_suppression(cx);
        self.sync_caps_lock_notice(window, cx);
        self.sync_window_appearance(window, cx);
        self.observe_theme(window, cx);
        self.sync_layout_template_target(cx);
        self.sync_broadcast_tabs(cx);
        self.sync_command_tools(cx);
        let settings_open = self.settings_is_open();
        let tunnel_page_open = self.tunnel_page_is_open();
        let page_open = settings_open || tunnel_page_open;
        let strip = self.tab_strip(window, cx);
        let title = self.logical_window_title(cx);
        self.apply_window_title(window, title);
        // The frame decides whether the bar's fill is opaque or lets the blur
        // through, so the bar paints the same alpha the ground does.
        let surface = self.frame_surface(cx);
        let titlebar = self.title_bar(strip, surface, window, cx);
        let content = if self.settings_is_open() {
            self.settings_page(window, cx)
        } else if tunnel_page_open {
            self.tunnel_page(window, cx)
        } else {
            let composer = (!page_open)
                .then(|| self.command_composer_dock(cx))
                .flatten();
            div()
                .size_full()
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .children(self.agent_resume_notice(cx))
                .children(self.launch_dir_notice(cx))
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .child(self.workspace_with_sftp(window, cx)),
                )
                .children(composer)
                .into_any_element()
        };
        div()
            .capture_key_down(cx.listener(Self::workspace_key))
            .on_modifiers_changed(cx.listener(Self::password_prompt_modifiers_changed))
            .size_full()
            .relative()
            .child(shell::styled_frame(titlebar, content, surface))
            .children(self.ui.tab_context_menu.element())
            .children(
                (!page_open)
                    .then(|| self.tabs.active().paste_controller.clone())
                    .flatten(),
            )
            .children(
                (!page_open)
                    .then(|| self.picker_panel(window, cx))
                    .flatten(),
            )
            .children((!page_open).then(|| self.ui.template_ui.clone()))
            .children((!page_open).then(|| self.ui.saved_connections.clone()))
            .children(self.sftp_overlay(window, cx))
            .children(self.transfer_overlay(window, cx))
            .children(self.broadcast_overlay(window, cx))
            .children(self.command_library_overlay(window, cx))
            .children(self.background_prompt(window, cx))
            .children(self.proxy_command_prompt(window, cx))
            .children(self.tunnel_host_key_prompt(window, cx))
            .children(self.ssh_prompt(window, cx))
            .children(self.remote_agent_dialog.clone())
            .child(self.ui.toast_center.clone())
    }
}

#[cfg(test)]
mod tests;
