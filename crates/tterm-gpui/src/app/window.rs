//! The native workspace window and its independently owned terminal sessions.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

mod agents;
pub(in crate::app) mod chrome;
pub(in crate::app) mod connections;
pub(in crate::app) mod lifecycle;
mod mcp_approval;
mod mcp_handoff;
#[cfg(test)]
mod mcp_handoff_tests;
mod mcp_read;
mod notifications;
mod output_frames;
mod remote;
pub(in crate::app) mod session;
pub(in crate::app) mod settings;
mod tabs;
mod tools;
mod update_manager;
use agents::agent_resume::controller::{AttachOptions, Controller};
#[cfg(test)]
#[path = "../sftp_drawer/actions_window_tests.rs"]
mod sftp_drawer_actions_tests;
#[cfg(test)]
#[path = "../sftp_drawer/window_tests.rs"]
mod sftp_drawer_tests;
use chrome::live_theme;
use chrome::live_theme::{Subscriptions, WindowUi, is_dark_appearance};
use lifecycle::background;
use lifecycle::failed_tab::{FailedTab, failed, saved_agent_resume};
use lifecycle::generation;
use lifecycle::history::{history_capacity, subscribe_history};
use lifecycle::native_bridge;
use session::launch_dirs;
use session::link_open;
use session::predictive_echo::{PredictiveEchoController, attach_predictive_echo};
use session::reconnect;
use session::search;
use session::session_workspace;
use session::split_state;
use tabs::state::Tabs;

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, Entity, Pixels, Task, Window, WindowBackgroundAppearance, div, px};
use tokio::sync::mpsc::UnboundedReceiver;
use tterm_core::agents::status::{AgentResumeSession, AgentTrackerRegistry};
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

use super::binding::jump_route::JumpHostRouteInfo;
use super::binding::{SessionManager, TabBinding};
use super::clipboard::{PasteController, local_drop_text};
use super::command::{CommandSpec, TabLaunch};
use super::conpty::log_conpty_source;
use super::intents::DEFAULT_TITLE;
use super::keymap::{KeymapRouter, encoder_config, route_keymap};
use crate::app_window::chrome::shell::island_corner_radius;
use crate::app_window::state;
use crate::app_window::state::WindowGeometry;
use crate::app_window::theme::{self, ResolvedTheme};
use crate::config_state::ConfigState;
use crate::locale::{Locale, LocaleGlobal};
use crate::settings::local_shells::LocalShellsSetting;
use crate::settings::scrollback::ScrollbackSetting;
use connections::saved_connections::SavedConnectionsUi;
use session::context_menu::{PaneContextMenu, view_handler};
use settings::settings_page::SettingsPage;
use tabs::template_ui::TemplateUi;

const INITIAL_GRID: GridSize = GridSize {
    columns: 80,
    screen_lines: 24,
};
const INITIAL_CELL: CellSize = CellSize {
    width: 8,
    height: 16,
};

use connections::password_prompt::controller::PasswordPromptController;
use connections::remote_agent_dialog::RemoteAgentIntegrationDialog;
use connections::ssh_prompts::SshPromptState;
use connections::tunnel_page::TunnelPage;
use remote::log_library::LogLibrary;
use remote::remote_editor_tabs::{FrontTab, RemoteEditorTabs};
use remote::zmodem::ZmodemController;
use session::launch::PrototypeStartup;
#[cfg(test)]
use session::launch::startup_config;

/// The root owns the session manager even when the initial tab fails to open.
pub(crate) struct Prototype {
    /// The tab a shortcut flashed, and when, while the flash is still running.
    nudge: Option<(FrontTab, std::time::Instant)>,
    output_frames: output_frames::OutputFrames,
    splits: split_state::SplitState,
    drag_layout: tabs::drag::DragLayout,
    picker: Option<tabs::picker::TabPicker>,
    /// The toolbar TabPicker button's last laid-out bounds, for anchoring the
    /// picker panel below it.
    tab_picker_trigger_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    overflow: tabs::overflow::TabViewport,
    tabs: Tabs<WindowTab>,
    /// The remote file editor tabs, which have no session of their own.
    remote_editors: RemoteEditorTabs,
    workspace: session_workspace::save::WorkspacePersistence,
    workspace_timer: Option<Task<()>>,
    next_saved_tab: u64,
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
    ssh_prompts: SshPromptState,
    /// MCP tool-call approval requests waiting for the user.
    mcp_approvals: crate::mcp::approval::McpApprovalState,
    /// The title-bar MCP activity snapshot and popover state.
    pub(crate) mcp_indicator: crate::mcp::indicator::McpIndicatorState,
    /// Tabs an MCP client recently read, shown with a short mark.
    pub(crate) mcp_read_marks: crate::mcp::read_mark::ReadMarks,
    /// The connection notices each tab's generation already announced.
    connection_notices: connections::connection_notices::ConnectionNotices,
    /// The tab whose jump-host route popover is open, if any.
    jump_route_popover_tab: Option<usize>,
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
    remote_agent_dialog: Option<Entity<RemoteAgentIntegrationDialog>>,
    /// The session log library overlay, while it is open.
    log_library: Option<Entity<LogLibrary>>,
    /// The user's home directory, which an automatically named local tab shows
    /// as `~`.
    home_directory: Option<String>,
    /// The command each automatically named local tab runs, shown as its title
    /// while it runs.
    running_commands: tabs::tab_titles::RunningCommands,
    /// The seam every ZMODEM send and the transfer panel go through.
    zmodem: ZmodemController,
}

struct TabFactory {
    sessions: Rc<SessionManager>,
    /// The session ownership shared by this window's agent-resume trackers.
    agent_resume_registry: Arc<AgentTrackerRegistry>,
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
    /// A profile edit must not redirect the running session's SFTP or monitor.
    pending_connection: Option<Box<tterm_core::core::session::types::PtyConnectionOptions>>,
    saved_id: String,
    saved: Tab,
    /// Whether the user named this tab, so its title outranks the shell's.
    custom_title: bool,
    default_shell: bool,
    may_resume_agent: bool,
    agent_resume: Option<AgentResumeSession>,
    agent_resume_controller: Option<Controller>,
    search: tabs::picker::ConnectionLabel,
    fallback_key: tterm_core::i18n::translate::TranslationKey,
    view: Entity<TerminalView>,
    search_bar: Option<Entity<search::SearchBar>>,
    binding: Option<Rc<TabBinding>>,
    /// The latest OSC 0/2 title the program set. It never names the tab.
    title: Arc<Mutex<Option<String>>>,
    paste_controller: Option<Entity<PasteController>>,
    context_menu: Option<Entity<PaneContextMenu>>,
    /// The tab's SSH server monitor; `None` on a tab that has no SSH session.
    server_monitor: Option<Entity<crate::server_monitor::ServerMonitorView>>,
    /// The tab's serial control and send bars; `None` on every other tab.
    serial_bar: Option<Entity<connections::serial::SerialTabBar>>,
    /// The tab's saved-password offers, feedback and Caps Lock notice.
    password_prompt: PasswordPromptController,
    /// The tab's predicted echo of typing at a remote shell.
    predictive_echo: PredictiveEchoController,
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
        let can_save = workspace.can_save();
        let toast_center = live_theme::new_toast_center(theme, &config, &locale, cx);
        let setting =
            cx.new(|cx| ScrollbackSetting::new(config.clone(), locale.clone(), theme, cx));
        let local_shells =
            cx.new(|cx| LocalShellsSetting::new(config.clone(), locale.clone(), theme, cx));
        let root = cx.weak_entity();
        let page = cx.new(|cx| {
            let mut page = SettingsPage::new(
                locale.clone(),
                theme,
                app_theme.terminal_palette(),
                setting.clone(),
                local_shells,
                Some(sessions.services()),
                cx,
            );
            page.set_on_sync_applied(
                settings::settings_page::sync_applied_hook(root.clone()),
                workspace.persistence.imported.clone(),
                cx,
            );
            page
        });
        let theme_subscriptions = Subscriptions::install(cx, &page, &config);
        cx.observe(&page, |prototype, _, cx| {
            if prototype.settings_open {
                cx.notify();
            }
        })
        .detach();
        let template_ui = TemplateUi::for_workspace(config.clone(), locale.clone(), theme, cx);
        let saved_connections =
            SavedConnectionsUi::for_workspace(sessions.services(), locale.clone(), theme, cx);
        let tunnel_page = TunnelPage::new(sessions.services(), locale.clone(), theme, cx);
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        cx.observe(&geometry, |_, _, cx| cx.notify()).detach();
        subscribe_history(cx, &config, &sessions).detach();
        let services = sessions.services();
        let about_dialog = live_theme::new_about_dialog(theme, &locale, &services, cx);
        let mut ui = WindowUi::new(
            locale.clone(),
            geometry,
            &app_theme,
            live_theme::WindowUiPages::new(
                page,
                template_ui,
                saved_connections,
                tunnel_page,
                about_dialog,
                Arc::clone(&services),
            ),
            remote::transfer_panel::new_surfaces(
                locale.clone(),
                theme,
                Arc::clone(&services),
                &config,
                toast_center.clone(),
                can_save,
                cx,
            ),
            toast_center,
            cx,
        );
        native_bridge::install_config_observer(cx, config.clone(), Arc::clone(&services));
        let factory = TabFactory {
            agent_resume_registry: Arc::new(AgentTrackerRegistry::new()),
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
        tabs::strip::register_actions(&factory.keymap);
        tabs::template_ui::register_actions(&factory.keymap);
        let launch_dirs::StartupTabs {
            tabs,
            splits,
            next_saved_tab,
            missing_folders,
            deferred_ssh,
            persistence,
        } = launch_dirs::build_startup_tabs(&factory, command, workspace, &locale, cx);
        ui.startup_unlock.deferred_ssh = deferred_ssh;
        let notifications =
            notifications::NotificationController::new(factory.sessions.attention());
        let mut prototype = Self {
            tabs,
            remote_editors: remote::remote_editor_tabs::RemoteEditorTabs::default(),
            splits,
            workspace: persistence,
            workspace_timer: None,
            next_saved_tab,
            closing: false,
            close_error: None,
            settings_tab_open: false,
            settings_open: false,
            background: background::BackgroundState::new(cx),
            ssh_prompts: SshPromptState::new(Arc::clone(&services.shared.prompts), cx),
            mcp_approvals: crate::mcp::approval::McpApprovalState::new(cx),
            mcp_indicator: Default::default(),
            mcp_read_marks: Default::default(),
            connection_notices: Default::default(),
            jump_route_popover_tab: None,
            pending_profile_opens: Default::default(),
            picker: None,
            tab_picker_trigger_bounds: Rc::new(Cell::new(None)),
            overflow: Default::default(),
            drag_layout: Default::default(),
            nudge: None,
            output_frames: output_frames::OutputFrames::default(),
            factory,
            current_title: DEFAULT_TITLE.to_string(),
            system_dark: is_dark_appearance(cx.window_appearance()),
            theme_subscriptions,
            window_background: None,
            ui,
            notifications,
            remote_agent_dialog: None,
            log_library: None,
            home_directory: tabs::tab_titles::home_directory(),
            running_commands: Default::default(),
            zmodem: Default::default(),
        };
        prototype.finish_startup(&missing_folders, events, services, cx);
        prototype
    }

    /// Completes window startup after `Prototype` is constructed: reports
    /// missing launch folders, subscribes to live settings and starts
    /// background event loops.
    fn finish_startup(
        &mut self,
        missing_folders: &[String],
        events: UnboundedReceiver<AppEvent>,
        services: Arc<AppServices>,
        cx: &mut Context<Self>,
    ) {
        // A folder the command line named but that is gone is reported once
        // the toast stack exists, as the platform's later launch folders are.
        for path in missing_folders {
            self.report_missing_launch_directory(path, cx);
        }
        // A restored shell may already know its directory, which names its tab.
        self.refresh_local_titles(cx);
        self.publish_workspace(cx);
        self.subscribe_shared_font(cx).detach();
        for subscription in self.subscribe_live_settings(cx) {
            subscription.detach();
        }
        #[cfg(not(test))]
        tools::command_tools::load_recent_commands(&services, cx);
        self.spawn_event_loop(events, services, cx);
        self.start_mcp_indicator(cx);
        self.start_collapsed_load(cx);
        self.refresh_tab_log_status(cx);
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
                    // MCP approvals are global too, so they are recorded before
                    // the tab-scoped lookup can drop them.
                    if prototype.record_mcp_approval(&event, window, cx) {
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
                        prototype.handle_session_log_event(event, cx);
                    }
                    // A host's distribution is a static event, not a
                    // tab-scoped one, so it is applied before the lookup.
                    if prototype.handle_tab_icon_event(&event, &services, cx) {
                        return;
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
                    launch.take_replay(),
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
        let search = tabs::picker::ConnectionLabel::new_parts(
            launch.search_kind(),
            connection.as_ref().ok(),
        );
        let (saved, custom_title) = tabs::tab_titles::named_launch_tab(
            tabs::tab_icons_sync::shell_named(launch.saved().clone(), connection.as_ref().ok()),
            launch.is_restored(),
        );
        let saved_id = launch.saved_id().to_string();
        let palette = self.palette_for_tab(&saved, cx);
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
        let attached = binding.as_ref().and_then(|binding| {
            binding
                .attach()
                .map(|attachment| (Rc::clone(binding), attachment))
        });
        let Some((binding, attachment)) = attached else {
            // A serial tab keeps its bar even though its port never opened, so
            // the controls that reopen it stay in reach.
            let serial_bar = binding
                .as_ref()
                .and_then(|binding| self.serial_bar_for(binding, id, locale, cx));
            let press_any_key_hint = binding
                .as_ref()
                .is_some_and(|binding| binding.is_ssh() || binding.is_serial())
                .then(|| reconnect::press_any_key_hint_for_locale(locale.read(cx)));
            return failed(
                cx,
                FailedTab {
                    saved_id,
                    saved,
                    custom_title,
                    default_shell,
                    may_resume_agent,
                    agent_resume,
                    binding,
                    fallback_key,
                    search,
                    serial_bar,
                    press_any_key_hint,
                },
                open_error.unwrap_or_else(|| "Failed to start terminal".to_string()),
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
                    registry: Arc::clone(&self.agent_resume_registry),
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
                self.theme.ui,
                &initial,
                Rc::clone(&binding),
                session_nonce,
            )
        });
        let paste_gate = super::clipboard::view_gate(&paste_controller, &binding, session_nonce);
        let root = cx.weak_entity();
        let context_menu = cx.new(move |_| {
            PaneContextMenu::new(self.theme.ui, link_open::menu_handler(&self.link_opener))
                .with_workspace(root, id, is_ssh)
        });
        let config = TerminalViewConfig {
            font,
            palette: self.view_palette(&palette, cx),
            keyword_highlight: settings::live_settings::resolve_tab_highlight_policy(
                &initial.keyword_highlight,
                settings::live_settings::tab_highlight_choice(&saved),
            ),
            padding: self.shared_padding(cx),
            cursor_animation: self.shared_cursor_animation(cx),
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
        generation::spawn_output_wake(id, attachment.subscribe(), Arc::clone(&title), cx);
        WindowTab {
            pending_connection: None,
            saved_id,
            saved,
            custom_title,
            default_shell,
            may_resume_agent,
            agent_resume,
            agent_resume_controller,
            search,
            fallback_key,
            view,
            search_bar: None,
            // Built before the binding moves into the tab.
            serial_bar: self.serial_bar_for(&binding, id, locale, cx),
            password_prompt: self.password_prompt(id, &binding, session_nonce, &initial, cx),
            predictive_echo: attach_predictive_echo(id, &binding, is_ssh, &initial, cx),
            binding: Some(binding),
            title,
            paste_controller: Some(paste_controller),
            context_menu: Some(context_menu),
            server_monitor,
        }
    }
}

impl Render for Prototype {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_keymap_suppression(cx);
        self.sync_caps_lock_notice(window, cx);
        self.sync_window_appearance(window, cx);
        self.observe_theme(window, cx);
        self.install_drag_guard(window, cx);
        self.subscribe_settings_page(window, cx);
        self.sync_layout_template_target(cx);
        self.sync_broadcast_tabs(cx);
        self.sync_collapsed_tabs(cx);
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
            let radius = island_corner_radius(surface.island_gap);
            let clip = (surface.islands
                && surface.round_content
                && radius > 0.0
                && !self.remote_editor_in_front())
            .then(|| TerminalView::background_clip(self.tabs.active().view.clone(), px(radius)));
            div()
                .size_full()
                .flex()
                .flex_col()
                .min_h(px(0.0))
                .children(clip)
                .children(self.agent_resume_notice(cx))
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
            .capture_key_down(cx.listener(Self::workspace_key_with_log_library))
            .on_modifiers_changed(cx.listener(Self::password_prompt_modifiers_changed))
            .size_full()
            .relative()
            .child(self.drag_pointer_guard(cx))
            .child(self.styled_frame(titlebar, content, surface, cx))
            .children(self.workspace_overlays(window, cx))
            .children(self.log_library_overlay())
            .child(self.ui.toast_center.clone())
    }
}

#[cfg(test)]
mod tests;
