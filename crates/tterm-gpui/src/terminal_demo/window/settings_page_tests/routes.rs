use super::*;

#[gpui_kit::test]
fn titlebar_click_opens_one_tab_and_close_restores_the_exact_pane(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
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
    press(harness.visual, "escape");
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
        let focus = pane_focus(workspace, 1, cx);
        assert!(focus.is_focused(window));
        assert_sessions_unchanged(workspace, &first, &second, 1);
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
fn keymap_opens_the_singleton_route_and_escape_returns_input(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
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

    press(harness.visual, "escape");
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_panes(workspace, &[1, 2], 2, window, cx);
        assert!(pane_focus(workspace, 2, cx).is_focused(window));
        assert_sessions_unchanged(workspace, &first, &second, 2);
    });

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
    let harness = harness(cx, config);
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

    press(harness.visual, "escape");
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
        assert!(pane_focus(workspace, 1, cx).is_focused(window));
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    press(harness.visual, &remapped);
    assert_eq!(settings_page_count(harness.visual), 1);
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert_route_open(workspace, &[1, 2], 1, window, cx);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });
    press(harness.visual, "escape");
    assert!(!settings_page_visible(harness.visual));
    send_marker(harness.visual, &first_model, "remapreturn");
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn settings_input_does_not_leak_and_background_output_keeps_running(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let first_model = Arc::clone(&harness.first_model);
    let second_model = Arc::clone(&harness.second_model);
    send_marker(harness.visual, &first_model, "beforeinput");
    let before = settled_outputs(&[first_model.as_ref()])[0].clone();
    let background = Rc::clone(&harness.second);
    let first = Rc::clone(&harness.first);
    let second = Rc::clone(&harness.second);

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
    press(harness.visual, "escape");
    assert!(!settings_page_visible(harness.visual));
    harness.visual.update(|window, cx| {
        let workspace = root.read(cx);
        assert!(!workspace.settings_is_open());
        assert_panes(workspace, &[1, 2], 1, window, cx);
        assert!(pane_focus(workspace, 1, cx).is_focused(window));
        assert_eq!(output(&first_model), before);
        assert_sessions_unchanged(workspace, &first, &second, 1);
    });

    send_marker(harness.visual, &first_model, "afterbackground");
    assert!(output(&first_model).contains("afterbackground"));
    assert!(!output(&second_model).contains("afterbackground"));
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
