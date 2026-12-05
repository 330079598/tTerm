//! Production startup: the window, its services, and the native tray bridge.
//!
//! This lives beside `window.rs` so the root file keeps only the window's
//! state and rendering. The tray host and the window command queue are moved
//! into GPUI foreground tasks here; both queues must be applied on the
//! application thread that owns the native window.

use super::*;

use crate::app_window::Platform;
use crate::app_window::config::window_background_for;
use crate::app_window::startup;
use crate::terminal_demo::conpty::prepare_conpty;
use crate::terminal_demo::window::launch::load_startup_config;
use crate::terminal_demo::window::tunnel_page::actions;

/// Runs the application with one prototype window until it closes.
pub(crate) fn run_window(
    command: CommandSpec,
    services: Arc<AppServices>,
    events: UnboundedReceiver<AppEvent>,
    bridge: Option<native_bridge::ProductionBridge>,
) {
    prepare_conpty();
    let app_config = load_startup_config();
    // Running transfers draw from the shared budgets, so the configured caps
    // apply from the first transfer on, as they do in the Tauri client.
    tterm_core::sftp::internal::api::apply_bandwidth_limits(&app_config);
    native_bridge::apply_startup_background_config(&services, &app_config);
    if let Err(error) = Catalogue::embedded() {
        eprintln!("tterm-gpui: failed to load translations from src/i18n/locales: {error}");
        return;
    }
    let language = Language::from_locale(&app_config.language);
    let mac = cfg!(target_os = "macos");
    let keymap = Rc::new(KeymapRouter::new(&app_config.keymap, mac));
    let keyboard = encoder_config(mac, app_config.mac_option_is_meta);
    let attention = Rc::new(RefCell::new(TabAttentionStore::new()));
    let clipboard_policy =
        crate::terminal_demo::session::clipboard_write_policy(app_config.osc52_clipboard_write);
    let sessions = Rc::new(
        SessionManager::new(Arc::clone(&services), attention).with_terminal_config(Config {
            clipboard: clipboard_policy,
            scrollback: history_capacity(app_config.scrollback_lines),
            cursor_shape: CursorShape::from_config(&app_config.cursor_style),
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
    let theme_config = app_config.clone();
    let window_background = window_background_for(
        app_config.window_blur,
        &app_config.window_blur_material,
        Platform::current(),
    );
    let app_id = services.shared.identity.identifier.clone();
    let mut bridge = bridge;
    gpui_kit::application().run(move |cx: &mut App| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        let locale = cx.new(|_| Locale::new(language));
        let config = cx.new(|_| ConfigState::new(app_config, &services.shared.runtime));
        config.update(cx, |state, cx| state.discover_shells(cx));
        LocaleGlobal::set(cx, locale.clone());
        tterm_terminal_view::view::bind_keys(cx);
        lifecycle.install_quit_flush(cx);
        session_workspace::install_quit_flush(workspace.persistence.clone(), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let opened = match startup::open_with_background(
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
                    theme: theme::resolve(&theme_config, is_dark_appearance(window.appearance())),
                };
                cx.new(|cx| Prototype::new(cx, startup, geometry))
            },
        ) {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("tterm-gpui: {error}");
                cx.quit();
                return;
            }
        };
        let handle = opened.handle;
        let prototype = opened.root;
        let initial_title = prototype.read(cx).default_window_title(cx);
        let close_root = prototype.clone();
        if let Err(error) = handle.update(cx, |_, window, cx| {
            window.set_window_title(&initial_title);
            prototype.update(cx, |prototype, cx| {
                prototype.initialize_workspace(window, cx);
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
            start_auto_tunnels(cx, &prototype);
            #[cfg(all(feature = "automation", debug_assertions))]
            if crate::terminal_demo::field::is_armed() {
                crate::terminal_demo::field::after_window(handle, prototype, cx);
            } else {
                crate::terminal_demo::automation::start(handle, prototype, cx);
            }
        }
    });
}

/// Starts the tunnels flagged `auto_start`, once the window that shows their
/// host-key questions exists. The core runs this once per launch, so a window
/// rebuilt while the app keeps running starts nothing a second time.
fn start_auto_tunnels(cx: &mut App, prototype: &Entity<Prototype>) {
    let services = prototype.read(cx).factory.sessions.services();
    cx.spawn(async move |_| {
        if let Err(error) = actions::auto_start_tunnels(&services).await {
            eprintln!("tterm-gpui: failed to auto-start the tunnels: {error}");
        }
    })
    .detach();
}
