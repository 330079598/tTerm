//! Production startup: the window, its services, and the native tray bridge.
//!
//! This lives beside `window.rs` so the root file keeps only the window's
//! state and rendering. The tray host and the window command queue are moved
//! into GPUI foreground tasks here; both queues must be applied on the
//! application thread that owns the native window.

use super::super::*;
use super::*;

use std::cell::RefCell;

use crate::app::conpty::prepare_conpty;
use crate::app::runtime::{StartupFailure, StartupFailureKind, record_startup_warning};
use crate::app::window::lifecycle::startup_error::{
    load_startup_config_with_warnings, run_startup_error_window,
};
use crate::app::window::session::session_workspace;
use crate::app_window::Platform;
use crate::app_window::config::window_background_for;
use crate::app_window::startup;
use tterm_core::config::AppConfig;
use tterm_core::session_restore::workspace::WorkspaceLoad;

/// Runs the application with one prototype window until it closes.
pub(crate) fn run_window(
    command: CommandSpec,
    services: Arc<AppServices>,
    events: UnboundedReceiver<AppEvent>,
    bridge: Option<native_bridge::ProductionBridge>,
    mut startup_warnings: Vec<String>,
) {
    prepare_conpty();
    let app_config = load_startup_config_with_warnings(&mut startup_warnings);
    // Running transfers draw from the shared budgets, so the configured caps
    // apply from the first transfer on, as they do in the Tauri client.
    tterm_core::sftp::internal::api::apply_bandwidth_limits(&app_config);
    native_bridge::apply_startup_background_config(&services, &app_config);
    // Session logging reads its directory and retention settings once per
    // launch, so a restored tab's saved policy has a configured state to join.
    if let Err(error) = services
        .app
        .session_log
        .apply_config(&tterm_core::connection_context::log(&services), &app_config)
    {
        record_startup_warning(
            &mut startup_warnings,
            "Failed to apply terminal logging settings at startup",
            &error,
        );
    }
    if let Err(error) = Catalogue::embedded() {
        // Without the catalogue there is no workspace to label, so the launch
        // stops with the same standalone window a failed database gets.
        run_startup_error_window(StartupFailure {
            kind: StartupFailureKind::Runtime,
            message: format!(
                "Failed to load translations from crates/tterm-core/assets/locales: {error}"
            ),
            data_dir: Some(services.shared.paths.data_dir.clone()),
            log_dir: Some(services.shared.paths.log_dir.clone()),
        });
        return;
    }
    let launch = WindowLaunch::new(
        command,
        services,
        events,
        bridge,
        startup_warnings,
        app_config,
    );
    let application = gpui_kit::application();
    // Clicking the Dock icon restores the application after it was hidden to
    // the background, as the Tauri client's Reopen event does. Reopen is a
    // property of the application, not of the App the closure receives, so it
    // is registered before the event loop takes ownership of the application.
    #[cfg(target_os = "macos")]
    application.on_reopen(|cx| {
        cx.activate(true);
        if let Some(handle) = cx.windows().first().copied() {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    });
    application.run(move |cx: &mut App| run_application(cx, launch));
}

/// Everything the window loop owns once the launch can proceed.
///
/// The fields move together so the setup, the loop, and the entry point each
/// stay within the function length limit.
struct WindowLaunch {
    command: CommandSpec,
    services: Arc<AppServices>,
    events: UnboundedReceiver<AppEvent>,
    bridge: Option<native_bridge::ProductionBridge>,
    startup_warnings: Vec<String>,
    app_config: AppConfig,
    keymap: Rc<KeymapRouter>,
    keyboard: tterm_terminal_view::input::keyboard::EncoderConfig,
    sessions: Rc<SessionManager>,
    lifecycle: state::WindowLifecycle,
    workspace: session_workspace::StartupWorkspace,
    window_background: WindowBackgroundAppearance,
    app_id: String,
    #[cfg(target_os = "macos")]
    app_name: String,
}

impl WindowLaunch {
    /// Builds the sessions, workspace and window options the loop opens with.
    fn new(
        command: CommandSpec,
        services: Arc<AppServices>,
        events: UnboundedReceiver<AppEvent>,
        bridge: Option<native_bridge::ProductionBridge>,
        mut startup_warnings: Vec<String>,
        app_config: AppConfig,
    ) -> Self {
        let mac = cfg!(target_os = "macos");
        let keymap = Rc::new(KeymapRouter::new(&app_config.keymap, mac));
        let keyboard = encoder_config(mac, app_config.mac_option_is_meta);
        let attention = Rc::new(RefCell::new(TabAttentionStore::new()));
        let clipboard_policy =
            crate::app::session::clipboard_write_policy(app_config.osc52_clipboard_write);
        let sessions = Rc::new(
            SessionManager::new(Arc::clone(&services), attention).with_terminal_config(Config {
                clipboard: clipboard_policy,
                scrollback: history_capacity(app_config.scrollback_lines),
                cursor_shape: CursorShape::from_config(&app_config.cursor_style),
                cursor_blinking: app_config.cursor_blink,
                command_marks: app_config.command_marks,
                ..Config::default()
            }),
        );
        let lifecycle = state::WindowLifecycle::start(&services.shared.runtime);
        let workspace = session_workspace::startup(
            &services.shared.runtime,
            command.uses_saved_workspace(),
            app_config.restore_terminal_content,
        );
        collect_workspace_warnings(&workspace.load, &mut startup_warnings);
        let window_background = window_background_for(
            app_config.window_blur,
            &app_config.window_blur_material,
            Platform::current(),
        );
        let app_id = services.shared.identity.identifier.clone();
        #[cfg(target_os = "macos")]
        let app_name = services.shared.identity.name.clone();
        Self {
            command,
            services,
            events,
            bridge,
            startup_warnings,
            app_config,
            keymap,
            keyboard,
            sessions,
            lifecycle,
            workspace,
            window_background,
            app_id,
            #[cfg(target_os = "macos")]
            app_name,
        }
    }
}

/// Records why a saved workspace was not restored, when it was not.
fn collect_workspace_warnings(load: &WorkspaceLoad, warnings: &mut Vec<String>) {
    match load {
        WorkspaceLoad::Unreadable { reason } => record_startup_warning(
            warnings,
            "The saved workspace could not be read, so it was not restored",
            reason,
        ),
        WorkspaceLoad::Future { schema_version } => record_startup_warning(
            warnings,
            "The saved workspace was written by a newer version and was not restored",
            &format!("schema version {schema_version}"),
        ),
        WorkspaceLoad::Empty | WorkspaceLoad::Readable { .. } => {}
    }
}

/// Builds the root window and installs everything that outlives it.
fn run_application(cx: &mut App, launch: WindowLaunch) {
    let WindowLaunch {
        command,
        services,
        events,
        mut bridge,
        mut startup_warnings,
        app_config,
        keymap,
        keyboard,
        sessions,
        lifecycle,
        workspace,
        window_background,
        app_id,
        #[cfg(target_os = "macos")]
        app_name,
    } = launch;
    gpui_kit::init(cx);
    tterm_ui::init(cx);
    let language = Language::from_locale(&app_config.language);
    let locale = cx.new(|_| Locale::new(language));
    #[cfg(target_os = "macos")]
    let menu_app_name = app_name.clone();
    // The theme is part of the first frame, so the saved themes load before
    // the window exists; a failed read keeps the built-in themes instead of
    // delaying the launch.
    let custom_themes = tterm_core::themes::service::load_custom_themes_blocking(None)
        .unwrap_or_else(|error| {
            record_startup_warning(
                &mut startup_warnings,
                "Failed to load custom themes, using none",
                &error,
            );
            Vec::new()
        });
    let startup_custom_themes = custom_themes.clone();
    let theme_config = app_config.clone();
    let config = cx.new(|_| {
        ConfigState::with_custom_themes(app_config, &services.shared.runtime, custom_themes)
    });
    config.update(cx, |state, cx| state.discover_shells(cx));
    LocaleGlobal::set(cx, locale.clone());
    tterm_terminal_view::view::bind_keys(cx);
    let quit_persistence = workspace.persistence.clone();
    crate::server_monitor::archive::install(&services, cx);
    lifecycle.install_quit_flush(cx);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    let open_task = startup::open_with_background(
        cx,
        lifecycle.initial,
        Arc::clone(&lifecycle.geometry),
        lifecycle.queue(),
        &app_id,
        window_background,
        move |cx, geometry, window| {
            let startup = PrototypeStartup {
                command,
                workspace,
                sessions,
                events,
                keyboard,
                keymap,
                locale,
                config,
                theme: theme::resolve(
                    &theme_config,
                    &startup_custom_themes,
                    is_dark_appearance(window.appearance()),
                ),
            };
            cx.new(|cx| Prototype::new(cx, startup, geometry))
        },
    );
    cx.spawn(async move |cx| {
        let opened = match open_task.await {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("tterm-gpui: {error}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        let handle = opened.handle;
        let prototype = opened.root;
        cx.update(|cx| {
            session_workspace::install_quit_flush(quit_persistence, prototype.downgrade(), cx);
            let initial_title = prototype.read(cx).default_window_title(cx);
            let close_root = prototype.clone();
            if let Err(error) = handle.update(cx, |_, window, cx| {
                window.set_window_title(&initial_title);
                prototype.update(cx, |prototype, cx| {
                    prototype.initialize_workspace(window, cx);
                    prototype.set_startup_warnings(startup_warnings, cx);
                    // The vault check runs after the first frame, so a slow credential
                    // store never delays the window; restored SSH tabs and the auto
                    // tunnels wait for its answer.
                    prototype.begin_startup_vault_check(window, cx);
                });
                background::install_close_handler(window, cx, close_root);
                window.activate_window();
            }) {
                eprintln!("tterm-gpui: {error}");
                cx.quit();
            } else {
                if let Some(bridge) = bridge.take() {
                    native_bridge::install(cx, handle, prototype.clone(), bridge);
                }
                #[cfg(target_os = "macos")]
                macos_menu::install(cx, prototype.clone(), menu_app_name);
                crate::app::window::mcp_read::start_mcp(
                    cx,
                    handle,
                    prototype.clone(),
                    Arc::clone(&services),
                );
                #[cfg(all(feature = "automation", debug_assertions))]
                crate::app::automation::start(handle, prototype, cx);
            }
        });
    })
    .detach();
}

/// The native macOS menu bar and Dock reopen handling.
#[cfg(target_os = "macos")]
mod macos_menu {
    use super::*;
    use gpui_kit::{KeyBinding, Menu, MenuItem, OsAction};

    gpui_kit::actions!(
        tterm_gpui_menu,
        [
            OpenSettings,
            OpenAbout,
            QuitApp,
            HideApp,
            HideOthers,
            ShowAll,
            MinimizeWindow,
            ZoomWindow,
            EditCut,
            EditCopy,
            EditPaste,
            EditSelectAll,
            EditUndo,
            EditRedo
        ]
    );

    /// Installs the application, Edit and Window menus. The Quit item and
    /// Cmd+Q both run the window's quit gate; the Dock reopen handler is
    /// registered on the application in [`run_window`].
    pub(in crate::app::window) fn install(cx: &mut App, root: Entity<Prototype>, app_name: String) {
        cx.bind_keys([
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-q", QuitApp, None),
        ]);
        let settings_root = root.clone();
        cx.on_action(move |_: &OpenSettings, cx| {
            with_main_window(cx, &settings_root, |prototype, window, cx| {
                prototype.activate_settings(window, cx);
            });
        });
        let about_root = root.clone();
        cx.on_action(move |_: &OpenAbout, cx| {
            with_main_window(cx, &about_root, |prototype, window, cx| {
                prototype.open_about_dialog(window, cx);
            });
        });
        let quit_root = root.clone();
        cx.on_action(move |_: &QuitApp, cx| {
            with_main_window(cx, &quit_root, |prototype, _window, cx| {
                prototype.handle_quit_requested(cx);
            });
        });
        cx.on_action(|_: &HideApp, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        let minimize_root = root.clone();
        cx.on_action(move |_: &MinimizeWindow, cx| {
            with_main_window(cx, &minimize_root, |_prototype, window, _cx| {
                window.minimize_window();
            });
        });
        let zoom_root = root.clone();
        cx.on_action(move |_: &ZoomWindow, cx| {
            with_main_window(cx, &zoom_root, |_prototype, window, _cx| {
                window.zoom_window();
            });
        });
        // The edit items use AppKit's own selectors; the handlers keep the
        // items enabled while the pane answers the selector.
        cx.on_action(|_: &EditCut, _| {});
        cx.on_action(|_: &EditCopy, _| {});
        cx.on_action(|_: &EditPaste, _| {});
        cx.on_action(|_: &EditSelectAll, _| {});
        cx.on_action(|_: &EditUndo, _| {});
        cx.on_action(|_: &EditRedo, _| {});

        let application = Menu::new(app_name).items([
            MenuItem::action("About tTerm", OpenAbout),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::action("Hide", HideApp),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit", QuitApp),
        ]);
        let edit = Menu::new("Edit").items([
            MenuItem::os_action("Undo", EditUndo, OsAction::Undo),
            MenuItem::os_action("Redo", EditRedo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", EditCut, OsAction::Cut),
            MenuItem::os_action("Copy", EditCopy, OsAction::Copy),
            MenuItem::os_action("Paste", EditPaste, OsAction::Paste),
            MenuItem::os_action("Select All", EditSelectAll, OsAction::SelectAll),
        ]);
        let window = Menu::new("Window").items([
            MenuItem::action("Minimize", MinimizeWindow),
            MenuItem::action("Zoom", ZoomWindow),
        ]);
        cx.set_menus([application, edit, window]);
    }

    /// Runs `action` against the prototype in the first open window.
    fn with_main_window(
        cx: &mut App,
        root: &Entity<Prototype>,
        action: impl FnOnce(&mut Prototype, &mut Window, &mut Context<Prototype>),
    ) {
        let Some(handle) = cx.windows().first().copied() else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            root.update(cx, |prototype, cx| action(prototype, window, cx));
        });
    }
}
