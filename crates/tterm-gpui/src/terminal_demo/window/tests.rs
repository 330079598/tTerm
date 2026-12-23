use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, TestAppContext, VisualTestContext};
use tterm_core::config::AppConfig;
use tterm_core::events::ssh::SshConnectionProgressPayload;

use super::Prototype;
use super::events::{attempt_ended, connection_state};
use super::startup_config;
use super::tab_context_menu::TabMenuTarget;
use crate::terminal_demo::binding::scoped::ConnectionState;
use crate::terminal_demo::clipboard::PasteTarget;
use crate::terminal_demo::runtime::{GpuiRuntime, test_runtime};
use crate::terminal_demo::test_support::quiet_child;
use crate::terminal_demo::window::split_session_tests::make_workspace_with;

#[test]
fn connection_progress_maps_to_the_scoped_connection_state() {
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new("ready", "ready")),
        ConnectionState::Connected
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new("retrying", "retrying")),
        ConnectionState::Reconnecting
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new(
            "retry_exhausted",
            "exhausted"
        )),
        ConnectionState::Error
    );
    assert_eq!(
        connection_state(&SshConnectionProgressPayload::new(
            "host_key_checking",
            "checking"
        )),
        ConnectionState::Connecting
    );
}

/// A claim survives ordinary progress and is dropped only by the two phases
/// the core emits when an attempt fails or hands over to an automatic retry.
/// `failed` exists only in the state mapping above, so no producer can use it
/// to end a claim.
#[test]
fn only_a_failure_or_an_automatic_retry_ends_a_quick_connect_claim() {
    for phase in ["retrying", "retry_exhausted"] {
        assert!(attempt_ended(phase), "{phase} ends the explicit attempt");
    }
    for phase in [
        "connecting",
        "proxy_connecting",
        "jump_connecting",
        "jump_authenticating",
        "jump_connected",
        "tunnel_opening",
        "target_host_key_checking",
        "target_connecting",
        "target_authenticating",
        "target_authenticated",
        "ready",
    ] {
        assert!(!attempt_ended(phase), "{phase} must keep the claim");
    }
    assert!(
        !attempt_ended("failed"),
        "`failed` is not emitted by the core, so it cannot guard the claim"
    );
}

#[test]
fn startup_config_normalizes_before_views_read_it() {
    let loaded = AppConfig {
        ui_style: "floating".to_string(),
        ui_scale_percent: 85,
        close_behavior: "close".to_string(),
        ..AppConfig::default()
    };

    let config = startup_config(Ok(loaded));

    assert_eq!(config.ui_style, "classic");
    assert_eq!(config.ui_scale_percent, 90);
    assert_eq!(config.close_behavior, "ask");
}

#[test]
fn startup_config_uses_normalized_defaults_when_reading_fails() {
    let config = startup_config(Err("damaged config".to_string()));

    assert_eq!(config.ui_style, "islands");
    assert_eq!(config.secret_storage_mode, "system");
}

#[test]
fn saved_and_new_tabs_resolve_their_connection_theme() {
    use tterm_core::workspace::tab::{Tab, TabConnection, TabType};

    use crate::app_window::theme::{ResolvedTheme, resolve};

    let theme = resolve(&AppConfig::default(), &[], true);
    let mut connection = TabConnection::default();
    connection.set_terminal_theme(Some("ocean".to_string()));
    let mut saved = Tab::new("saved", "Saved", TabType::Terminal);
    saved.set_connection(Some(connection));

    assert_eq!(
        theme.palette_for_tab(&saved, &[]),
        theme.terminal_palette_for(Some("ocean"), &[])
    );
    assert_eq!(
        theme.palette_for_tab(&Tab::new("new", "New", TabType::Terminal), &[]),
        theme.terminal_palette()
    );

    let mut missing = TabConnection::default();
    missing.set_terminal_theme(Some("missing".to_string()));
    let mut saved = Tab::new("missing", "Missing", TabType::Terminal);
    saved.set_connection(Some(missing));
    assert_eq!(theme.palette_for_tab(&saved, &[]), theme.terminal_palette());
    assert_eq!(ResolvedTheme::default(), theme);
}

struct WindowHarness<'a> {
    _runtime: GpuiRuntime,
    root: Entity<Prototype>,
    visual: &'a mut VisualTestContext,
}

impl Drop for WindowHarness<'_> {
    fn drop(&mut self) {
        let visual = &mut *self.visual;
        let handle = gpui_kit::VisualContext::window_handle(visual);
        let _ = gpui_kit::AppContext::update_window(visual, handle, |_, window, _| {
            window.remove_window();
        });
    }
}

fn window_harness<'a>(cx: &'a mut TestAppContext) -> WindowHarness<'a> {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_ui::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) = cx.add_window_view(|_, cx| {
        make_workspace_with(&runtime, events, quiet_child(), AppConfig::default(), cx)
    });
    WindowHarness {
        _runtime: runtime,
        root,
        visual,
    }
}

#[gpui_kit::test]
fn escape_closes_a_paste_dialog_before_the_terminal_search(cx: &mut TestAppContext) {
    let harness = window_harness(cx);
    let root = harness.root.clone();
    let delivered = Rc::new(Cell::new(false));
    let recorded = Rc::clone(&delivered);
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_search(window, cx);
            let controller = workspace
                .tabs
                .active()
                .paste_controller
                .clone()
                .expect("the active tab has a paste controller");
            let target = PasteTarget {
                session_nonce: 1,
                is_current: Rc::new(|_| true),
                delivery: Rc::new(move |_, _| recorded.set(true)),
            };
            assert!(
                controller.update(cx, |controller, cx| {
                    controller.request("one\ntwo".to_string(), false, target, window, cx)
                }),
                "a multiline paste opens the confirmation dialog"
            );
            assert!(controller.read(cx).is_open(cx));
        });
        window.render_frame(cx);
    });

    harness.visual.simulate_keystrokes("escape");
    harness.visual.run_until_parked();
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let controller = workspace
            .tabs
            .active()
            .paste_controller
            .clone()
            .expect("the active tab has a paste controller");
        assert!(
            !controller.read(cx).is_open(cx),
            "Escape closes the paste confirmation"
        );
        assert!(
            workspace
                .tabs
                .active()
                .search_bar
                .as_ref()
                .is_some_and(|bar| bar.read(cx).is_open()),
            "the terminal search stays open behind the dialog"
        );
        assert!(!delivered.get(), "a cancelled paste delivers no text");
    });
}

#[gpui_kit::test]
fn escape_closes_the_tab_context_menu_over_settings_with_or_without_menu_focus(
    cx: &mut TestAppContext,
) {
    let harness = window_harness(cx);
    let root = harness.root.clone();
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_settings(window, cx);
            assert!(workspace.settings_is_open());
            workspace.open_tab_context_menu(TabMenuTarget::Session(1), (40.0, 40.0), window, cx);
            assert!(workspace.ui.tab_context_menu.is_open(cx));
        });
        window.render_frame(cx);
    });

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(
            !workspace.ui.tab_context_menu.is_open(cx),
            "Escape closes the tab context menu while it owns the keyboard"
        );
        assert!(
            workspace.settings_is_open(),
            "the settings page stays open behind the menu"
        );
    });

    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.open_tab_context_menu(TabMenuTarget::Session(1), (40.0, 40.0), window, cx);
            assert!(workspace.ui.tab_context_menu.is_open(cx));
            // Move keyboard focus onto the settings page behind the menu so
            // TTermContextMenu's own Cancel binding does not handle Escape.
            workspace
                .ui
                .settings_page
                .update(cx, |page, cx| page.focus(window, cx));
        });
        window.render_frame(cx);
    });

    harness.visual.simulate_keystrokes("escape");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        assert!(
            !workspace.ui.tab_context_menu.is_open(cx),
            "the root fallback closes the tab context menu when focus is elsewhere"
        );
        assert!(
            workspace.settings_is_open(),
            "the root fallback leaves the settings page open"
        );
    });
}
