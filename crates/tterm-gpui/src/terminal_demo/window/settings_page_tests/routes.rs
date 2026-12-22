use gpui_kit::{InputEvent as _, MouseDownEvent, MouseUpEvent};

use super::*;
use crate::terminal_demo::window::nudge::FLASH_ID;
use crate::terminal_demo::window::remote_editor_tabs::FrontTab;
use crate::terminal_demo::window::tunnel_page::{
    CLOSE_BUTTON_ID as TUNNEL_CLOSE_BUTTON_ID, OPEN_BUTTON_ID as TUNNEL_OPEN_BUTTON_ID,
    TAB_ID as TUNNEL_TAB_ID,
};

/// Sends Escape and verifies Settings and its tab stay open without disturbing
/// the underlying split sessions.
fn assert_escape_keeps_settings_open(harness: &mut Harness<'_>, active_pane: usize) {
    let root = harness.root.clone();
    press(harness.visual, "escape");
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open() && workspace.settings_tab_is_open());
        assert_route_open(workspace, &[1, 2], active_pane, window, cx);
        assert_sessions_unchanged(workspace, &harness.first, &harness.second, active_pane);
    });
}

/// Sends the active-tab close chord and verifies Settings closes and restores
/// focus to `active_pane`.
fn close_settings_by_chord(harness: &mut Harness<'_>, active_pane: usize) {
    let root = harness.root.clone();
    press(harness.visual, &format!("{}-shift-w", modifier()));
    assert!(!settings_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_none());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open() && !workspace.settings_tab_is_open());
        assert_panes(workspace, &[1, 2], active_pane, window, cx);
        assert!(pane_focus(workspace, active_pane, cx).is_focused(window));
        assert_sessions_unchanged(workspace, &harness.first, &harness.second, active_pane);
    });
}

/// Dispatches both halves of a primary click in one update and reads the
/// workspace before the end-of-update draw can retire a wall-clock flash.
fn click_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    id: &str,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    let id: &'static str = Box::leak(id.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(id)
        .unwrap_or_else(|| panic!("{id} should be laid out"));
    let center = bounds.center();
    let root = root.clone();
    visual.update(|window, cx| {
        window.dispatch_event(
            MouseDownEvent {
                position: center,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            MouseUpEvent {
                position: center,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        read(root.read(cx))
    })
}

#[gpui_kit::test]
fn titlebar_click_opens_one_tab_and_close_restores_the_exact_pane(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);
    send_marker(harness.visual, &first_model, "beforefirst");
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.focus_pane(2, window, cx));
    });
    send_marker(harness.visual, &second_model, "beforesecond");
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.focus_pane(1, window, cx);
            assert_panes(workspace, &[1, 2], 1, window, cx);
        });
    });
    let before = settled_outputs(&[first_model.as_ref(), second_model.as_ref()]);
    assert!(before[0].contains("beforefirst"));
    assert!(before[1].contains("beforesecond"));

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
        assert!(workspace.factory.sessions.tab("gpui-1").is_some());
        assert!(Rc::ptr_eq(&first, &tab_binding(workspace, 1)));
        assert!(Rc::ptr_eq(&second, &tab_binding(workspace, 2)));
    });

    click(harness.visual, "session-tab-1");
    assert!(!settings_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
    });

    click(harness.visual, SETTINGS_TAB_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    click(harness.visual, SETTINGS_CLOSE_BUTTON_ID);
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
        assert!(pane_focus(workspace, 1, cx).is_focused(window));
        assert_sessions_unchanged(workspace, &first, &second, 1);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
        assert_eq!(output(&first_model), before[0]);
        assert_eq!(output(&second_model), before[1]);
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    assert_escape_keeps_settings_open(&mut harness, 1);

    close_settings_by_chord(&mut harness, 1);
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
        assert_eq!(output(&first_model), before[0]);
        assert_eq!(output(&second_model), before[1]);
    });

    send_marker(harness.visual, &first_model, "backtopane");
    assert!(!output(&second_model).contains("backtopane"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn keyboard_navigation_visits_the_settings_tab_and_close_removes_it(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config
        .keymap
        .bindings
        .insert("tabs.next".into(), Some(vec!["mod+alt+n".into()]));
    config
        .keymap
        .bindings
        .insert("tabs.prev".into(), Some(vec!["mod+alt+b".into()]));
    config
        .keymap
        .bindings
        .insert("tabs.closeActive".into(), Some(vec!["mod+alt+w".into()]));
    let harness = harness(cx, config);
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);

    press(harness.visual, &format!("{}-,", modifier()));
    let state = harness.visual.update(|_, cx| {
        (
            root.read(cx).settings_is_open(),
            root.read(cx).settings_tab_is_open(),
        )
    });
    assert_eq!(state, (true, true));
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    press(harness.visual, &format!("{}-alt-n", modifier()));
    assert!(!settings_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
    });

    press(harness.visual, &format!("{}-alt-b", modifier()));
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
    });

    press(harness.visual, &format!("{}-alt-w", modifier()));
    assert!(!settings_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_none());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(!workspace.settings_tab_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn keymap_opens_the_singleton_route_and_close_chord_returns_input(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let second_model = Arc::clone(&harness.second_model);
    let first_model = Arc::clone(&harness.first_model);
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.focus_pane(2, window, cx);
            assert_panes(workspace, &[1, 2], 2, window, cx);
        });
    });

    press(harness.visual, &format!("{}-,", modifier()));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 2, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 2);
    });
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 2, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 2);
    });

    press(harness.visual, &format!("{}-,", modifier()));
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 2, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 2);
    });

    assert_escape_keeps_settings_open(&mut harness, 2);
    close_settings_by_chord(&mut harness, 2);

    send_marker(harness.visual, &second_model, "keymapreturn");
    assert!(!output(&first_model).contains("keymapreturn"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn remapped_settings_key_replaces_the_default_chord(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config
        .keymap
        .bindings
        .insert("settings.open".into(), Some(vec!["mod+alt+p".into()]));
    let mut harness = harness(cx, config);
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);

    press(harness.visual, &format!("{}-,", modifier()));
    assert!(!settings_page_visible(harness.visual));
    harness
        .visual
        .update(|_, cx| assert!(!root.read(cx).settings_is_open()));

    let remapped = format!("{}-alt-p", modifier());
    press(harness.visual, &remapped);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });
    assert_eq!(settings_page_count(harness.visual), 1);

    press(harness.visual, &format!("{}-,", modifier()));
    harness
        .visual
        .update(|_, cx| assert!(root.read(cx).settings_is_open()));

    press(harness.visual, &remapped);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    assert_escape_keeps_settings_open(&mut harness, 1);
    close_settings_by_chord(&mut harness, 1);

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    press(harness.visual, &remapped);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });
    assert_escape_keeps_settings_open(&mut harness, 1);
    close_settings_by_chord(&mut harness, 1);
    send_marker(harness.visual, &first_model, "remapreturn");
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn settings_input_does_not_leak_and_background_output_keeps_running(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);
    send_marker(harness.visual, &first_model, "beforeinput");
    let before = settled_outputs(&[first_model.as_ref()])[0].clone();
    let background = Rc::clone(&harness.second);

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert!(!pane_focus(workspace, 1, cx).is_focused(window));
        assert!(!pane_focus(workspace, 2, cx).is_focused(window));
    });

    harness.visual.simulate_input("leakprobe");
    harness.visual.update(|window, cx| window.render_frame(cx));
    std::thread::sleep(Duration::from_millis(250));
    assert!(!output(&first_model).contains("leakprobe"));
    assert!(!output(&second_model).contains("leakprobe"));
    harness.visual.update(|_, cx| {
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).search_query(),
            "leakprobe"
        );
    });

    let probe = if cfg!(windows) {
        "echo bgprobe\r\n"
    } else {
        "echo bgprobe\n"
    };
    background
        .session()
        .expect("the background session")
        .write_input(probe.as_bytes())
        .expect("the background PTY accepts input");
    wait_until("the hidden background session to print bgprobe", || {
        output(&second_model).contains("bgprobe")
    });
    assert!(!output(&first_model).contains("bgprobe"));
    harness
        .visual
        .update(|_, cx| assert!(root.read(cx).settings_is_open()));

    press(harness.visual, "escape");
    assert!(settings_page_visible(harness.visual));
    harness.visual.update(|_, cx| {
        assert_eq!(root.read(cx).ui.settings_page.read(cx).search_query(), "");
    });
    assert_escape_keeps_settings_open(&mut harness, 1);
    close_settings_by_chord(&mut harness, 1);
    assert_eq!(output(&first_model), before);

    send_marker(harness.visual, &first_model, "afterbackground");
    assert!(output(&first_model).contains("afterbackground"));
    assert!(!output(&second_model).contains("afterbackground"));
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn clicking_the_active_session_or_settings_card_flashes_without_reactivating(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    // The fixture's two tabs share one card, so add a standalone card for the
    // first-click-of-another-card case.
    let other = harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.select_tab(1, window, cx);
            id
        })
    });
    let resizes = harness
        .visual
        .update(|_, cx| tab_resizes(root.read(cx), 1, cx));

    // The session card already in front only flashes; its pane is not woken
    // or resized again.
    assert_eq!(
        click_and_read(harness.visual, &root, "session-tab-1", |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        }),
        Some(FrontTab::Session(1))
    );
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_eq!(tab_resizes(workspace, 1, cx), resizes);
        assert!(pane_focus(workspace, 1, cx).is_focused(window));
    });

    // Another card still selects normally on its first click.
    click_id(harness.visual, &format!("session-tab-{other}"));
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert_eq!(workspace.tabs.active_id(), other);
        assert_eq!(workspace.nudge, None);
    });
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx));
    });

    // Repeating the settings tab card or its title-bar entry flashes it and
    // leaves the open route and its focused field alone.
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    for selector in [SETTINGS_TAB_ID, SETTINGS_OPEN_BUTTON_ID] {
        assert_eq!(
            click_and_read(harness.visual, &root, selector, |workspace| {
                workspace.nudge.map(|(tab, _)| tab)
            }),
            Some(FrontTab::Settings),
            "clicking {selector} again flashes the settings card"
        );
        assert_eq!(settings_page_count(harness.visual), 1);
        harness.visual.update(|window, cx| {
            assert!(
                page_search_focused(&root, window, cx),
                "repeating {selector} keeps the settings field focused"
            );
        });
    }

    // A session card is not in front while the page covers it, so the first
    // click on it still takes the ordinary selection route.
    click_id(harness.visual, &format!("session-tab-{other}"));
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert_eq!(workspace.tabs.active_id(), other);
        assert_eq!(workspace.nudge, None);
    });

    harness.visual.update(|window, _| window.remove_window());
}

fn tab_resizes(workspace: &Prototype, id: usize, cx: &App) -> u64 {
    workspace
        .tabs
        .get(id)
        .expect("tab exists")
        .view
        .read(cx)
        .stats()
        .resizes
}

fn tab_visible(workspace: &Prototype, id: usize, cx: &App) -> bool {
    workspace
        .tabs
        .get(id)
        .expect("tab exists")
        .view
        .read(cx)
        .is_visible()
}

#[gpui_kit::test]
fn leaving_settings_for_another_tab_or_tunnels_does_not_wake_covered_panes(
    cx: &mut TestAppContext,
) {
    use tterm_core::workspace::tab_attention::TabAttentionLevel;

    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    // Render tab 3 once so it has measured geometry, then return to tab 1
    // before opening Settings.
    let third = harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            workspace.tabs.push(|id| {
                workspace
                    .factory
                    .open(id, test_shell(), &workspace.ui.locale, cx)
            });
            let id = workspace.tabs.active_id();
            workspace.splits.open(id);
            workspace.select_tab(id, window, cx);
            id
        })
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx));
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(settings_page_visible(harness.visual));
    let (resizes_before_1, resizes_before_3) = harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        tab_binding(workspace, 1).mark_attention(TabAttentionLevel::Bell);
        (
            tab_resizes(workspace, 1, cx),
            tab_resizes(workspace, third, cx),
        )
    });

    // Switch from Settings directly to tab 3: covered tab 1 must not be
    // reactivated, resized, or lose its pending attention mark.
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(third, window, cx));
    });
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_eq!(workspace.tabs.active_id(), third);
        assert_eq!(tab_resizes(workspace, 1, cx), resizes_before_1);
        assert_eq!(
            tab_binding(workspace, 1).attention(),
            Some(TabAttentionLevel::Bell)
        );
        assert!(!tab_visible(workspace, 1, cx));
        assert_eq!(tab_resizes(workspace, third, cx), resizes_before_3 + 1);
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    // Switch to Settings and directly back to tab 3: activation must run once.
    click(harness.visual, SETTINGS_TAB_ID);
    let resizes_before_return = harness
        .visual
        .update(|_, cx| tab_resizes(root.read(cx), third, cx));
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.select_tab(third, window, cx));
    });
    harness.visual.update(|_, cx| {
        assert_eq!(
            tab_resizes(root.read(cx), third, cx),
            resizes_before_return + 1
        );
    });

    // Switch from Settings to Port Forwarding: covered tab 3 must stay hidden
    // until Port Forwarding itself is closed.
    click(harness.visual, SETTINGS_TAB_ID);
    let resizes_before_tunnel = harness
        .visual
        .update(|_, cx| tab_resizes(root.read(cx), third, cx));
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.open_tunnel_page(window, cx));
    });
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert!(workspace.tunnel_page_is_open());
        assert!(!tab_visible(workspace, third, cx));
        assert_eq!(tab_resizes(workspace, third, cx), resizes_before_tunnel);
    });
    harness.visual.update(|window, cx| {
        root.update(cx, |workspace, cx| workspace.close_tunnel_page(window, cx));
    });
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.tunnel_page_is_open());
        assert!(tab_visible(workspace, third, cx));
        assert!(pane_focus(workspace, third, cx).is_focused(window));
    });

    harness.visual.update(|window, _| window.remove_window());
}

/// The modifier the default keymap gives the switch-to-tab digits.
fn switch_modifier() -> &'static str {
    if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "alt"
    }
}

fn page_nudge(visual: &mut VisualTestContext, root: &Entity<Prototype>) -> Option<FrontTab> {
    visual.update(|_, cx| root.read(cx).nudge.map(|(tab, _)| tab))
}

/// Asserts the settings card itself paints the current nudge flash.
fn assert_settings_tab_flash(visual: &mut VisualTestContext) {
    visual.update(|window, cx| window.render_frame(cx));
    let flash = visual
        .debug_bounds(FLASH_ID)
        .expect("the settings tab paints its nudge flash");
    let tab = visual
        .debug_bounds(SETTINGS_TAB_ID)
        .expect("the settings tab stays in the strip");
    assert!(
        tab.contains(&flash.center()),
        "the nudge flash is painted on the settings tab"
    );
}

fn tunnel_page_visible(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds("tunnel-page").is_some()
}

#[gpui_kit::test]
fn a_background_tunnel_tab_survives_settings_and_closes_without_stealing_focus(
    cx: &mut TestAppContext,
) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);

    // The title bar adds the singleton page without replacing the sessions.
    click(harness.visual, TUNNEL_OPEN_BUTTON_ID);
    assert!(tunnel_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(TUNNEL_TAB_ID).is_some());
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_none());
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
        assert!(!workspace.settings_tab_is_open());
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    // Settings takes the window while the hidden tunnel tab stays in the
    // strip beside it.
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(!tunnel_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(TUNNEL_TAB_ID).is_some());
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert!(!workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    // The tunnel is second after the single session card. Naming it brings
    // the same page back and leaves Settings in the strip.
    press(harness.visual, &format!("{}-2", switch_modifier()));
    assert!(tunnel_page_visible(harness.visual));
    assert!(!settings_page_visible(harness.visual));
    assert!(harness.visual.debug_bounds(TUNNEL_TAB_ID).is_some());
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
        assert!(!workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    // No second tunnel tab was added: Settings is still third, so its own
    // number selects it again.
    press(harness.visual, &format!("{}-3", switch_modifier()));
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(!tunnel_page_visible(harness.visual));
    harness.visual.update(|_, cx| {
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert!(!workspace.tunnel_page_is_open());
        assert!(workspace.tunnel_tab_is_open());
    });

    // Closing the hidden tunnel tab leaves Settings in front with its panes
    // still covered.
    click(harness.visual, TUNNEL_CLOSE_BUTTON_ID);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert!(harness.visual.debug_bounds(TUNNEL_TAB_ID).is_none());
    assert!(harness.visual.debug_bounds(SETTINGS_TAB_ID).is_some());
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert!(workspace.settings_tab_is_open());
        assert!(!workspace.tunnel_tab_is_open());
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert!(
            workspace
                .ui
                .settings_page
                .read(cx)
                .search_focus(cx)
                .is_some_and(|focus| focus.is_focused(window)),
            "closing the hidden tunnel tab keeps the settings field focused"
        );
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn chords_that_name_the_active_settings_tab_flash_it(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();

    press(harness.visual, &format!("{}-,", modifier()));
    assert_eq!(settings_page_count(harness.visual), 1);
    assert_eq!(page_nudge(harness.visual, &root), None);

    // Settings is already the active tab, so the settings chord again only
    // flashes it, like naming the active session card does.
    press(harness.visual, &format!("{}-,", modifier()));
    assert_settings_tab_flash(harness.visual);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert_eq!(page_nudge(harness.visual, &root), Some(FrontTab::Settings));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(workspace.settings_is_open());
        assert_eq!(
            workspace.nudge.map(|(tab, _)| tab),
            Some(FrontTab::Settings),
            "the page tab owns the flash instead of a session card"
        );
        assert!(
            page_search_focused(&root, window, cx),
            "repeating the settings chord keeps the search field focused"
        );
    });

    // Position nine is the last tab, which is Settings itself.
    harness.visual.update(|_, cx| {
        root.update(cx, |workspace, _| workspace.nudge = None);
    });
    press(harness.visual, &format!("{}-9", switch_modifier()));
    assert_settings_tab_flash(harness.visual);
    assert_eq!(settings_page_count(harness.visual), 1);
    assert_eq!(page_nudge(harness.visual, &root), Some(FrontTab::Settings));
    harness.visual.update(|window, cx| {
        assert!(
            page_search_focused(&root, window, cx),
            "naming the active settings tab keeps the search field focused"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}
