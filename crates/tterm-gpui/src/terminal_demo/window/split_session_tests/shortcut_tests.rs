use super::*;
use crate::terminal_demo::session::Session;
use crate::terminal_demo::window::remote_editor_tabs::FrontTab;
use gpui_kit::{Keystroke, Modifiers};
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{default_keymap_config, resolve_effective_keymap};
use tterm_core::workspace::tab_groups::{PaneNode, SplitOrientation};

fn press_chord(visual: &mut VisualTestContext, chord: &str) {
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_keystrokes(chord);
}

/// The chord the shared keymap currently binds at `index` for an action,
/// named the way GPUI parses keystrokes.
fn default_chord(action: KeymapActionId, index: usize) -> String {
    let bindings = resolve_effective_keymap(&default_keymap_config(), cfg!(target_os = "macos"));
    let chord = bindings[&action]
        .as_ref()
        .expect("the shared keymap binds the tab shortcut by default")[index]
        .clone();
    let chord = chord.replace(
        "mod+",
        if cfg!(target_os = "macos") {
            "cmd-"
        } else {
            "ctrl-"
        },
    );
    chord.replace('+', "-")
}

/// Presses the chord the shared keymap currently binds to a 1-based position.
fn press_default_nth(visual: &mut VisualTestContext, position: usize) {
    let chord = default_chord(KeymapActionId::TabsSwitchToNth, position - 1);
    press_chord(visual, &chord);
}

/// Presses a switch-to-nth chord and reads the workspace in the same update.
///
/// A missing position starts a flash timed from the wall clock, and the draw
/// that ends the update retires it; reading after the press would let a slow
/// machine lose the flash the assertion looks for.
fn press_default_nth_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    position: usize,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    let chord = default_chord(KeymapActionId::TabsSwitchToNth, position - 1);
    press_and_read(visual, root, &chord, read)
}

/// Presses the chord the shared keymap currently binds to a tab action.
fn press_default_tab(visual: &mut VisualTestContext, action: KeymapActionId) {
    let chord = default_chord(action, 0);
    press_chord(visual, &chord);
}

/// Presses a tab action chord and reads the workspace in the same update.
fn press_default_tab_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    action: KeymapActionId,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    let chord = default_chord(action, 0);
    press_and_read(visual, root, &chord, read)
}

fn add_tabs(root: &Entity<Prototype>, visual: &mut VisualTestContext, count: usize) {
    visual.update(|window, cx| {
        root.update(cx, |workspace, cx| {
            for _ in 0..count {
                workspace.new_tab(window, cx);
            }
        })
    });
}

fn tab_sessions(root: &Entity<Prototype>, visual: &mut VisualTestContext) -> [Arc<Session>; 3] {
    visual.update(|_, cx| {
        let workspace = root.read(cx);
        [1, 2, 3].map(|id| {
            workspace
                .tabs
                .get(id)
                .expect("the tab was opened")
                .binding
                .as_ref()
                .expect("the tab has a binding")
                .session()
                .expect("the session is live")
        })
    })
}

fn active_session(root: &Entity<Prototype>, cx: &gpui_kit::App) -> Arc<Session> {
    root.read(cx)
        .tabs
        .active()
        .binding
        .as_ref()
        .expect("the tab has a binding")
        .session()
        .expect("the session is live")
}

fn wait_for_output(model: &Terminal, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !output(model).contains(expected) {
        assert!(
            Instant::now() < deadline,
            "the terminal did not receive {expected}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn with_workspace(
    cx: &mut TestAppContext,
    command: CommandSpec,
    config: AppConfig,
    run: impl FnOnce(Entity<Prototype>, &mut VisualTestContext),
) {
    let mut runtime = test_runtime();
    let events = std::mem::replace(
        &mut runtime.events,
        tokio::sync::mpsc::unbounded_channel().1,
    );
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        tterm_terminal_view::view::bind_keys(cx);
    });
    let (root, visual) =
        cx.add_window_view(|_, cx| make_workspace_with(&runtime, events, command, config, cx));
    visual
        .update(|window, cx| root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx)));
    run(root, visual);
    visual.update(|window, _| window.remove_window());
}

fn chord(suffix: &str) -> String {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-{suffix}")
}

fn press(visual: &mut VisualTestContext, suffix: &str) {
    press_chord(visual, &chord(suffix));
}

/// Presses a chord and reads the workspace in the same update that dispatches
/// the key.
///
/// A nudge is timed from the wall clock, and GPUI's test mode draws a dirty
/// window when the update ends. That draw clears a flash older than `FLASH`, so
/// reading after the press would race how long the machine took to reach the
/// draw. Reading before it observes the shortcut alone.
fn press_and_read<R>(
    visual: &mut VisualTestContext,
    root: &Entity<Prototype>,
    chord: &str,
    read: impl FnOnce(&Prototype) -> R,
) -> R {
    visual.update(|window, cx| window.render_frame(cx));
    let os = visual.read(|cx| cx.platform_info().os);
    let keystroke = Keystroke::parse_with_os(chord, os).expect("the test chord parses");
    let observed = visual.update(|window, cx| {
        window.dispatch_keystroke(keystroke, cx);
        read(root.read(cx))
    });
    visual.run_until_parked();
    observed
}

fn verify_split(cx: &mut TestAppContext, config: AppConfig, key: &str, axis: SplitOrientation) {
    with_workspace(cx, CommandSpec::Shell, config, |root, visual| {
        let source = visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .active()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
        });
        press(visual, key);
        let second = visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1, 2], 2, window, cx);
            match workspace.splits.root(1).expect("split root") {
                PaneNode::Split { orientation, .. } => assert_eq!(*orientation, axis),
                PaneNode::Pane { .. } => panic!("expected a split root"),
            }
            workspace
                .tabs
                .active()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
        });
        assert!(!Arc::ptr_eq(&source, &second));
        send_marker(visual, &second.model(), "newpane");
        assert!(!output(&source.model()).contains("newpane"));
        press(visual, key);
        let third = visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1, 2, 3], 3, window, cx);
            assert_eq!(workspace.tabs.ordered().len(), 3);
            match workspace.splits.root(1).expect("split root") {
                PaneNode::Split { orientation, .. } => assert_eq!(*orientation, axis),
                PaneNode::Pane { .. } => panic!("expected a split root"),
            }
            workspace
                .tabs
                .active()
                .binding
                .as_ref()
                .unwrap()
                .session()
                .unwrap()
        });
        assert!(!Arc::ptr_eq(&second, &third));
        send_marker(visual, &third.model(), "nestedpane");
        assert!(!output(&source.model()).contains("nestedpane"));
        assert!(!output(&second.model()).contains("nestedpane"));
        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| {
                workspace.close_tab(3, window, cx);
                check_visible(workspace, &[1, 2], 2, window, cx);
                workspace.close_tab(2, window, cx);
                check_visible(workspace, &[1], 1, window, cx);
                assert!(workspace.factory.sessions.tab("gpui-2").is_none());
                assert!(workspace.factory.sessions.tab("gpui-3").is_none());
            })
        });
        send_marker(visual, &source.model(), "survivorpane");
    });
}

#[gpui_kit::test]
fn default_shortcut_splits_right(cx: &mut TestAppContext) {
    verify_split(cx, AppConfig::default(), "\\", SplitOrientation::Horizontal);
}

#[gpui_kit::test]
fn pane_zoom_preserves_the_pair_and_routes_focus_only_to_visible_panes(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            press(visual, "\\");
            let models = visual.update(|_, cx| {
                root.update(cx, |workspace, _| {
                    assert!(workspace.splits.resize(1, &[], &[0.35, 0.65]));
                    ["gpui-1", "gpui-2"].map(|id| {
                        workspace
                            .factory
                            .sessions
                            .tab(id)
                            .unwrap()
                            .session()
                            .unwrap()
                            .model()
                    })
                })
            });
            let check = |visual: &mut VisualTestContext, visible, focused| {
                visual.update(|window, cx| {
                    let workspace = root.read(cx);
                    check_visible(workspace, visible, focused, window, cx);
                    assert_eq!(workspace.splits.split_sizes(1, &[]), Some(vec![0.35, 0.65]));
                })
            };
            press(visual, "alt-enter");
            check(visual, &[2], 2);
            press(visual, "alt-left");
            check(visual, &[2], 2);
            send_marker(visual, &models[1], "zoomedpane");
            assert!(!output(&models[0]).contains("zoomedpane"));
            press(visual, "alt-enter");
            check(visual, &[1, 2], 2);
            press(visual, "alt-enter");
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    workspace.new_tab(window, cx);
                    workspace.select_tab(2, window, cx);
                    workspace.close_tab(3, window, cx);
                })
            });
            check(visual, &[2], 2);
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx))
            });
            check(visual, &[1, 2], 1);
            send_marker(visual, &models[0], "revealedpane");
        },
    );
}

#[gpui_kit::test]
fn default_shortcut_splits_below(cx: &mut TestAppContext) {
    verify_split(
        cx,
        AppConfig::default(),
        "shift-\\",
        SplitOrientation::Vertical,
    );
}

#[gpui_kit::test]
fn split_honors_custom_binding(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config.keymap.bindings.insert(
        "workspace.splitBelow".into(),
        Some(vec!["mod+alt+y".into()]),
    );
    verify_split(cx, config, "alt-y", SplitOrientation::Vertical);
}

#[gpui_kit::test]
fn split_does_not_duplicate_exec_programs(cx: &mut TestAppContext) {
    with_workspace(cx, shell(), AppConfig::default(), |root, visual| {
        press(visual, "\\");
        visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1], 1, window, cx);
            assert!(workspace.factory.sessions.tab("gpui-2").is_none());
        });
    });
}

#[gpui_kit::test]
fn switch_to_nth_selects_one_based_display_positions(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            add_tabs(&root, visual, 2);
            let sessions = tab_sessions(&root, visual);
            for (position, tab) in [(1, 1), (3, 3), (2, 2), (9, 3)] {
                press_default_nth(visual, position);
                visual.update(|window, cx| {
                    let workspace = root.read(cx);
                    check_visible(workspace, &[tab], tab, window, cx);
                    assert!(
                        Arc::ptr_eq(&active_session(&root, cx), &sessions[tab - 1]),
                        "position {position} selected tab {tab}"
                    );
                });
            }
        },
    );
}

#[gpui_kit::test]
fn switch_to_nth_follows_reordered_tabs_and_keeps_their_sessions(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            add_tabs(&root, visual, 2);
            let sessions = tab_sessions(&root, visual);
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    assert!(workspace.move_card(3, 1, cx));
                    workspace.select_tab(1, window, cx);
                    assert_eq!(
                        workspace
                            .tabs
                            .ordered()
                            .map(|(id, _)| id)
                            .collect::<Vec<_>>(),
                        [3, 1, 2]
                    );
                })
            });

            press_default_nth(visual, 1);
            visual.update(|window, cx| {
                let workspace = root.read(cx);
                check_visible(workspace, &[3], 3, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[2]));
            });

            press_default_nth(visual, 3);
            visual.update(|window, cx| {
                let workspace = root.read(cx);
                check_visible(workspace, &[2], 2, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[1]));
            });
        },
    );
}

#[gpui_kit::test]
fn switch_to_nth_without_a_target_keeps_focus_and_input(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            add_tabs(&root, visual, 1);
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx))
            });
            let models = visual.update(|_, cx| {
                let workspace = root.read(cx);
                [1, 2].map(|id| {
                    workspace
                        .tabs
                        .get(id)
                        .expect("the tab was opened")
                        .binding
                        .as_ref()
                        .expect("the tab has a binding")
                        .session()
                        .expect("the session is live")
                        .model()
                })
            });

            let flashed = press_default_nth_and_read(visual, &root, 5, |workspace| {
                workspace.nudge.map(|(tab, _)| tab)
            });
            assert_eq!(
                flashed,
                Some(FrontTab::Session(1)),
                "a missing position flashes the active tab"
            );
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[1], 1, window, cx);
            });

            send_marker(visual, &models[0], "stillfocused");
            assert!(output(&models[0]).contains("stillfocused"));
            assert!(!output(&models[1]).contains("stillfocused"));
        },
    );
}

#[gpui_kit::test]
fn switch_to_nth_focuses_the_card_that_holds_the_named_pane(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            press(visual, "\\");
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    check_visible(workspace, &[1, 2], 2, window, cx);
                    workspace.new_tab(window, cx);
                    check_visible(workspace, &[3], 3, window, cx);
                })
            });

            // The first card is the split; its focused pane is still 2, so
            // the shortcut restores the card instead of selecting pane 1.
            press_default_nth(visual, 1);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[1, 2], 2, window, cx);
            });

            // The standalone tab is the second card, so position two names it
            // even though it is the third tab in the strip.
            press_default_nth(visual, 2);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
            });

            // Only two cards exist, so position three names none and the
            // chord only flashes the card in front.
            let flashed = press_default_nth_and_read(visual, &root, 3, |workspace| {
                workspace.nudge.map(|(tab, _)| tab)
            });
            assert_eq!(flashed, Some(FrontTab::Session(3)));
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
            });

            // Position nine is the last card, the standalone tab.
            press_default_nth(visual, 1);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[1, 2], 2, window, cx);
            });
            press_default_nth(visual, 9);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
            });
        },
    );
}

#[gpui_kit::test]
fn switch_to_nth_keeps_card_positions_after_a_tab_drag(cx: &mut TestAppContext) {
    // An automatic title arrives while this test runs, and a card's width
    // follows its label in the adaptive mode; fixed cards keep the measured
    // positions comparable.
    let config = AppConfig {
        tab_width_mode: "standard".to_string(),
        ..AppConfig::default()
    };
    with_workspace(cx, CommandSpec::Shell, config, |root, visual| {
        press(visual, "\\");
        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| {
                workspace.new_tab(window, cx);
                assert!(workspace.move_card(3, 2, cx));
                assert_eq!(
                    workspace
                        .tabs
                        .ordered()
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>(),
                    [3, 1, 2]
                );
            })
        });

        visual.update(|window, cx| window.render_frame(cx));
        assert!(visual.debug_bounds("session-tab-1").is_none());
        let tab2 = visual.debug_bounds("session-tab-2").unwrap();
        let tab3 = visual.debug_bounds("session-tab-3").unwrap();
        assert!(tab3.origin.x < tab2.origin.x);
        let group_x = tab2.origin.x;

        press_default_nth(visual, 1);
        visual.update(|window, cx| {
            check_visible(root.read(cx), &[3], 3, window, cx);
        });
        press_default_nth(visual, 2);
        visual.update(|window, cx| {
            check_visible(root.read(cx), &[1, 2], 2, window, cx);
        });

        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx))
        });
        // Focusing the card's other pane renames the target, not the slot.
        visual.update(|window, cx| window.render_frame(cx));
        assert!(visual.debug_bounds("session-tab-2").is_none());
        let tab1 = visual.debug_bounds("session-tab-1").unwrap();
        assert_eq!(tab1.origin.x, group_x);
        let flashed = press_default_nth_and_read(visual, &root, 2, |workspace| {
            workspace.nudge.map(|(tab, _)| tab)
        });
        assert_eq!(flashed, Some(FrontTab::Session(1)));
        visual.update(|window, cx| {
            check_visible(root.read(cx), &[1, 2], 1, window, cx);
        });

        press_default_nth(visual, 1);
        visual.update(|window, cx| {
            check_visible(root.read(cx), &[3], 3, window, cx);
        });
    });
}

#[gpui_kit::test]
fn switch_to_nth_honors_a_custom_binding(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config
        .keymap
        .bindings
        .insert("tabs.switchToNth".into(), Some(vec!["ctrl+alt+2".into()]));
    with_workspace(cx, CommandSpec::Shell, config, |root, visual| {
        add_tabs(&root, visual, 2);
        press_chord(visual, "ctrl-alt-2");
        visual.update(|window, cx| {
            check_visible(root.read(cx), &[2], 2, window, cx);
        });

        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx))
        });
        // The overridden default is no longer bound, so it does not even
        // flash the active tab.
        press_default_nth(visual, 2);
        visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1], 1, window, cx);
            assert!(workspace.nudge.is_none());
        });
    });
}

#[gpui_kit::test]
fn unbound_switch_to_nth_leaves_the_chord_to_the_terminal(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config
        .keymap
        .bindings
        .insert("tabs.switchToNth".into(), None);
    with_workspace(cx, CommandSpec::Shell, config, |root, visual| {
        add_tabs(&root, visual, 1);
        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx))
        });

        press_default_nth(visual, 2);
        visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1], 1, window, cx);
            assert!(workspace.nudge.is_none(), "the unbound action never ran");
        });
    });
}

#[gpui_kit::test]
fn switch_to_nth_declines_a_chord_whose_key_is_not_a_number(cx: &mut TestAppContext) {
    let mut config = AppConfig::default();
    config
        .keymap
        .bindings
        .insert("tabs.switchToNth".into(), Some(vec!["shift+p".into()]));
    with_workspace(cx, CommandSpec::Shell, config, |root, visual| {
        add_tabs(&root, visual, 1);
        visual.update(|window, cx| {
            root.update(cx, |workspace, cx| workspace.select_tab(1, window, cx))
        });
        let model = visual.update(|_, cx| {
            root.read(cx)
                .tabs
                .active()
                .binding
                .as_ref()
                .expect("the tab has a binding")
                .session()
                .expect("the session is live")
                .model()
        });

        visual.update(|window, cx| {
            window.dispatch_keystroke(
                Keystroke {
                    modifiers: Modifiers {
                        shift: true,
                        ..Modifiers::default()
                    },
                    key: "p".into(),
                    key_char: Some("P".into()),
                },
                cx,
            );
        });
        visual.simulate_keystrokes("z z q");

        wait_for_output(&model, "Pzzq");
        visual.update(|window, cx| {
            let workspace = root.read(cx);
            check_visible(workspace, &[1], 1, window, cx);
            assert!(
                workspace.nudge.is_none(),
                "the declined chord did not run the tab shortcut"
            );
        });
    });
}

#[gpui_kit::test]
fn next_and_prev_tab_cycle_cards_by_their_last_focused_pane(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            // A two-pane card focused on its second pane, then a standalone
            // tab: the strip holds three tabs but only two cards.
            press(visual, "\\");
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    check_visible(workspace, &[1, 2], 2, window, cx);
                    workspace.new_tab(window, cx);
                    check_visible(workspace, &[3], 3, window, cx);
                    workspace.select_tab(2, window, cx);
                    check_visible(workspace, &[1, 2], 2, window, cx);
                })
            });
            let sessions = tab_sessions(&root, visual);

            press_default_tab(visual, KeymapActionId::TabsNext);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[2]));
            });
            press_default_tab(visual, KeymapActionId::TabsNext);
            visual.update(|window, cx| {
                // The card comes back showing its second pane, not its first.
                check_visible(root.read(cx), &[1, 2], 2, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[1]));
            });

            press_default_tab(visual, KeymapActionId::TabsPrev);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[2]));
            });
            press_default_tab(visual, KeymapActionId::TabsPrev);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[1, 2], 2, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[1]));
            });

            // Focusing the card's first pane changes what the card shows, so
            // both directions come back to pane 1 instead of pane 2.
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.focus_pane(1, window, cx))
            });
            press_default_tab(visual, KeymapActionId::TabsNext);
            visual.update(|window, cx| {
                check_visible(root.read(cx), &[3], 3, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[2]));
            });
            press_default_tab(visual, KeymapActionId::TabsPrev);
            visual.update(|window, cx| {
                let workspace = root.read(cx);
                check_visible(workspace, &[1, 2], 1, window, cx);
                assert!(Arc::ptr_eq(&active_session(&root, cx), &sessions[0]));
                assert_eq!(
                    workspace
                        .tabs
                        .ordered()
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>(),
                    [1, 2, 3]
                );
            });
        },
    );
}

#[gpui_kit::test]
fn next_and_prev_tab_keep_the_only_card_and_flash_its_focused_pane(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            // One card with two panes, focused on the second: there is no
            // other card to move to, so the shortcut only flashes.
            press(visual, "\\");
            let focused = visual.update(|_, cx| active_session(&root, cx));
            for action in [KeymapActionId::TabsNext, KeymapActionId::TabsPrev] {
                let flashed = press_default_tab_and_read(visual, &root, action, |workspace| {
                    workspace.nudge.map(|(tab, _)| tab)
                });
                assert_eq!(flashed, Some(FrontTab::Session(2)));
                visual.update(|window, cx| {
                    let workspace = root.read(cx);
                    check_visible(workspace, &[1, 2], 2, window, cx);
                    assert!(
                        Arc::ptr_eq(&focused, &active_session(&root, cx)),
                        "{action:?} changed the pane's session"
                    );
                });
            }

            // A lone tab is a single card too, so it also only flashes.
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| workspace.close_tab(2, window, cx))
            });
            let lone = visual.update(|_, cx| active_session(&root, cx));
            for action in [KeymapActionId::TabsNext, KeymapActionId::TabsPrev] {
                let flashed = press_default_tab_and_read(visual, &root, action, |workspace| {
                    workspace.nudge.map(|(tab, _)| tab)
                });
                assert_eq!(flashed, Some(FrontTab::Session(1)));
                visual.update(|window, cx| {
                    let workspace = root.read(cx);
                    check_visible(workspace, &[1], 1, window, cx);
                    assert!(Arc::ptr_eq(&lone, &active_session(&root, cx)));
                });
            }
        },
    );
}

#[gpui_kit::test]
fn restoring_single_panes_keeps_both_sessions_and_the_active_tab(cx: &mut TestAppContext) {
    with_workspace(
        cx,
        CommandSpec::Shell,
        AppConfig::default(),
        |root, visual| {
            press(visual, "\\");
            let ids = ["gpui-1", "gpui-2"];
            let original = visual.update(|_, cx| {
                ids.map(|id| {
                    root.read(cx)
                        .factory
                        .sessions
                        .tab(id)
                        .unwrap()
                        .session()
                        .unwrap()
                })
            });
            press(visual, "alt-\\");
            visual.update(|window, cx| {
                let workspace = root.read(cx);
                check_visible(workspace, &[2], 2, window, cx);
                assert_eq!(
                    workspace
                        .tabs
                        .ordered()
                        .map(|(id, _)| id)
                        .collect::<Vec<_>>(),
                    [1, 2]
                );
                for (id, previous) in ids.into_iter().zip(&original) {
                    let session = workspace
                        .factory
                        .sessions
                        .tab(id)
                        .unwrap()
                        .session()
                        .unwrap();
                    assert!(Arc::ptr_eq(previous, &session));
                }
            });
            send_marker(visual, &original[1].model(), "secondalone");
            let nudged =
                press_and_read(visual, &root, &chord("alt-\\"), |workspace| workspace.nudge);
            assert_eq!(nudged.map(|(tab, _)| tab), Some(FrontTab::Session(2)));
            visual.update(|window, cx| {
                root.update(cx, |workspace, cx| {
                    workspace.select_tab(1, window, cx);
                    check_visible(workspace, &[1], 1, window, cx);
                })
            });
            send_marker(visual, &original[0].model(), "firstalone");
            assert!(!output(&original[1].model()).contains("firstalone"));
            assert!(!output(&original[0].model()).contains("secondalone"));
        },
    );
}
