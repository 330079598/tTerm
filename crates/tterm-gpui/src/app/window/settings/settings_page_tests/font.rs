use gpui_kit::InputEvent as _;
use gpui_kit::{ScrollDelta, ScrollEvent, point};

use super::*;

#[gpui_kit::test]
fn font_draft_previews_before_the_single_page_save(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&attempts);
    let writer: TerminalFontWriter = Arc::new(move |family, size| {
        recorded
            .lock()
            .expect("font attempts")
            .push((family.clone(), size));
        Ok(tterm_core::config::terminal_font_file::SavedTerminalFont { family, size })
    });
    let mut harness = harness_with_font_writer(
        cx,
        AppConfig {
            font_family: "Menlo, monospace".to_string(),
            font_size: 14,
            ..AppConfig::default()
        },
        writer,
    );
    let root = harness.root.clone();
    let config = harness.config.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(2000.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    type_search(&mut harness, "font family");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        assert!(
            page_font_family_focused(&root, window, cx),
            "the Font Family result should focus the family field"
        );
    });
    replace_focused_text(&mut harness, "\"Fira Code\", monospace");
    click_id(harness.visual, crate::settings::font::SIZE_INPUT_ID);
    replace_focused_text(&mut harness, "18");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.font_values(cx),
            ("\"Fira Code\", monospace".to_string(), "18".to_string())
        );
        assert_eq!(page.font_preview(cx), ("Fira Code".to_string(), 18));
        assert_eq!(config.read(cx).config().font_family, "Menlo, monospace");
        assert_eq!(config.read(cx).config().font_size, 14);
    });

    // The draft stays unpublished until the page is saved, and closing the
    // route without saving discards it rather than writing the focused field.
    press(harness.visual, "enter");
    wait_for_font_save(&mut harness, &root, "18");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(page.page_saved());
        assert_eq!(
            page.font_values(cx),
            ("\"Fira Code\", monospace".to_string(), "18".to_string())
        );
        assert_eq!(
            config.read(cx).config().font_family,
            "\"Fira Code\", monospace"
        );
        assert_eq!(config.read(cx).config().font_size, 18);
        assert!(page.font_error(cx).is_none());
        assert!(!page.page_saving());
    });
    assert_eq!(
        *attempts.lock().expect("font attempts"),
        vec![("\"Fira Code\", monospace".to_string(), 18)]
    );

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn font_save_writes_and_reopening_reads_the_saved_values(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&attempts);
    let writer: TerminalFontWriter = Arc::new(move |family, size| {
        recorded
            .lock()
            .expect("font attempts")
            .push((family.clone(), size));
        Ok(tterm_core::config::terminal_font_file::SavedTerminalFont { family, size })
    });
    let mut harness = harness_with_font_writer(cx, AppConfig::default(), writer);
    let root = harness.root.clone();
    let config = harness.config.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(2000.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    type_search(&mut harness, "font family");
    press(harness.visual, "enter");
    replace_focused_text(&mut harness, "\"Fira Code\", monospace");
    click_id(harness.visual, crate::settings::font::SIZE_INPUT_ID);
    replace_focused_text(&mut harness, "20");
    press(harness.visual, "enter");
    wait_for_font_save(&mut harness, &root, "20");

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(page.font_saved(cx));
        assert!(page.font_error(cx).is_none());
        assert_eq!(
            config.read(cx).config().font_family,
            "\"Fira Code\", monospace"
        );
        assert_eq!(config.read(cx).config().font_size, 20);
        for (_, tab) in root.read(cx).tabs.ordered() {
            let font = tab.view.read(cx).font();
            assert_eq!(font.families, ["Fira Code", "monospace"]);
            assert_eq!(font.size, 20.0);
        }
    });
    assert_eq!(
        *attempts.lock().expect("font attempts"),
        vec![("\"Fira Code\", monospace".to_string(), 20)]
    );

    click(harness.visual, SETTINGS_CLOSE_BUTTON_ID);
    assert!(!settings_page_visible(harness.visual));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.font_values(cx),
            ("\"Fira Code\", monospace".to_string(), "20".to_string())
        );
        assert_eq!(page.font_preview(cx), ("Fira Code".to_string(), 20));
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn font_save_failure_keeps_the_draft_and_retry_succeeds(cx: &mut TestAppContext) {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&attempts);
    let failures = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let remaining = Arc::clone(&failures);
    let writer: TerminalFontWriter = Arc::new(move |family, size| {
        recorded
            .lock()
            .expect("font attempts")
            .push((family.clone(), size));
        if remaining.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) > 0 {
            return Err("the config disk is full".to_string());
        }
        Ok(tterm_core::config::terminal_font_file::SavedTerminalFont { family, size })
    });
    let mut harness = harness_with_font_writer(cx, AppConfig::default(), writer);
    let root = harness.root.clone();
    let config = harness.config.clone();
    let saved_family = harness
        .visual
        .update(|_, cx| config.read(cx).config().font_family.clone());
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(2000.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    type_search(&mut harness, "font size");
    press(harness.visual, "enter");
    replace_focused_text(&mut harness, "5");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.font_values(cx).1, "5");
        assert_eq!(
            page.font_error(cx).as_deref(),
            Some("Font size must be between 6 and 72.")
        );
        assert_eq!(config.read(cx).config().font_size, 14);
    });
    assert!(attempts.lock().expect("font attempts").is_empty());

    click_id(harness.visual, crate::settings::font::SIZE_INPUT_ID);
    replace_focused_text(&mut harness, "18");
    press(harness.visual, "enter");
    wait_for_font_page_error(&mut harness, &root);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.font_values(cx).1, "18");
        assert_eq!(
            page.font_error(cx).as_deref(),
            Some("the config disk is full")
        );
        assert_eq!(config.read(cx).config().font_size, 14);
        for (_, tab) in root.read(cx).tabs.ordered() {
            assert_eq!(tab.view.read(cx).font().size, 14.0);
        }
    });

    press(harness.visual, "enter");
    wait_for_font_save(&mut harness, &root, "18");
    harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        assert!(page.font_error(cx).is_none());
        assert_eq!(page.font_values(cx).1, "18");
        assert_eq!(config.read(cx).config().font_size, 18);
        assert_eq!(config.read(cx).config().font_family, saved_family);
    });
    assert_eq!(attempts.lock().expect("font attempts").len(), 2);

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_font_controls_and_opens_their_fields(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    type_search(&mut harness, "font");
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        let titles = page.result_titles(cx);
        assert!(titles.contains(&"Font Family".to_string()), "{titles:?}");
        assert!(titles.contains(&"Font Size".to_string()), "{titles:?}");
        window.render_frame(cx);
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        assert!(
            page_font_family_focused(&root, window, cx),
            "the first font result should focus the family field"
        );
        assert_eq!(root.read(cx).ui.settings_page.read(cx).search_query(), "");
    });

    click_id(harness.visual, crate::settings::font::FAMILY_INPUT_ID);
    click(
        harness.visual,
        super::settings_page::SETTINGS_SEARCH_FIELD_ID,
    );
    type_search(&mut harness, "font size");
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        assert!(
            page_font_size_focused(&root, window, cx),
            "the Font Size result should focus the custom size field"
        );
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn system_font_picker_filters_and_chooses_a_real_family(cx: &mut TestAppContext) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    let config = harness.config.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(1200.0), gpui_kit::px(2000.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, SETTINGS_TAB_TERMINAL_ID);
    let page = harness
        .visual
        .update(|_, cx| root.read(cx).ui.settings_page.clone());
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.set_font_system_fonts(
                vec![
                    "Menlo".to_string(),
                    "JetBrains Mono Nerd Font".to_string(),
                    "Fira Code Nerd Font".to_string(),
                ],
                cx,
            )
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(crate::settings::font::FONT_LIST_ID)
            .is_some()
    );

    click_id(harness.visual, crate::settings::font::SEARCH_INPUT_ID);
    harness.visual.simulate_input("fira");
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(
            page.font_system_fonts(cx),
            vec![
                "Menlo".to_string(),
                "JetBrains Mono Nerd Font".to_string(),
                "Fira Code Nerd Font".to_string()
            ]
        );
    });
    click_id(
        harness.visual,
        &format!("{}0", crate::settings::font::FONT_ROW_PREFIX),
    );
    harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        assert_eq!(page.font_values(cx).0, "\"Fira Code Nerd Font\", monospace");
        assert_eq!(
            config.read(cx).config().font_family,
            AppConfig::default().font_family
        );
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn chinese_search_finds_the_font_family_and_size(cx: &mut TestAppContext) {
    let mut harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|_, cx| {
        let locale = root.read(cx).ui.locale.clone();
        locale.update(cx, |locale, cx| locale.set_language(Language::Zh, cx));
    });

    type_search(&mut harness, "字体");
    harness.visual.update(|window, cx| {
        let page = root.read(cx).ui.settings_page.read(cx);
        let titles = page.result_titles(cx);
        assert!(titles.contains(&"字体".to_string()), "{titles:?}");
        assert!(titles.contains(&"字体大小".to_string()), "{titles:?}");
        window.render_frame(cx);
    });
    press(harness.visual, "enter");
    harness.visual.update(|window, cx| {
        assert!(page_font_family_focused(&root, window, cx));
        assert_eq!(root.read(cx).ui.settings_page.read(cx).search_query(), "");
    });

    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    harness.visual.update(|window, _| window.remove_window());
}

fn wheel_at(
    visual: &mut VisualTestContext,
    position: gpui_kit::Point<gpui_kit::Pixels>,
    delta: ScrollDelta,
) {
    visual.update(|window, cx| {
        window.dispatch_event(
            ScrollEvent {
                position,
                delta,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

fn drag_font_list_scrollbar(visual: &mut VisualTestContext, delta_y: f32) {
    let list = page_bounds(visual, crate::settings::font::FONT_LIST_ID);
    let start = point(
        list.origin.x + list.size.width - gpui_kit::px(13.0),
        list.origin.y + gpui_kit::px(20.0),
    );
    let end = start + point(gpui_kit::px(0.0), gpui_kit::px(delta_y));
    visual.simulate_mouse_down(
        start,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::default(),
    );
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_mouse_move(
        end,
        Some(gpui_kit::MouseButton::Left),
        gpui_kit::Modifiers::default(),
    );
    visual.update(|window, cx| window.render_frame(cx));
    visual.simulate_mouse_up(
        end,
        gpui_kit::MouseButton::Left,
        gpui_kit::Modifiers::default(),
    );
    visual.update(|window, cx| window.render_frame(cx));
}

fn visible_font_rows_in_page(visual: &mut VisualTestContext) -> Vec<usize> {
    (0..40)
        .filter(|index| {
            let selector: &'static str = Box::leak(
                format!("{}{}", crate::settings::font::FONT_ROW_PREFIX, index).into_boxed_str(),
            );
            visual.debug_bounds(selector).is_some()
        })
        .collect()
}

fn open_final_page_with_fonts(
    cx: &mut TestAppContext,
    fonts: Vec<String>,
) -> (Harness<'_>, Entity<SettingsPage>) {
    let harness = harness(cx, AppConfig::default());
    let root = harness.root.clone();
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(636.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, SETTINGS_TAB_TERMINAL_ID);
    let page = harness
        .visual
        .update(|_, cx| root.read(cx).ui.settings_page.clone());
    harness.visual.update(|_, cx| {
        page.update(cx, |page, cx| page.set_font_system_fonts(fonts, cx));
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    (harness, page)
}

#[gpui_kit::test]
fn mouse_wheel_scrolls_the_font_list_without_moving_the_settings_panel(cx: &mut TestAppContext) {
    let fonts: Vec<String> = (0..500).map(|index| format!("Font {index:03}")).collect();
    let (harness, _page) = open_final_page_with_fonts(cx, fonts);

    let list = page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID);
    let section = page_bounds(harness.visual, crate::settings::font::SECTION_ID);
    let initial_rows = visible_font_rows_in_page(harness.visual);
    assert_eq!(initial_rows.first(), Some(&0), "{initial_rows:?}");
    assert!(!initial_rows.contains(&30), "{initial_rows:?}");
    let initial_last = *initial_rows
        .last()
        .expect("the first font rows are visible");

    wheel_at(
        harness.visual,
        list.center(),
        ScrollDelta::Lines(point(0.0, -3.0)),
    );
    let lines_rows = visible_font_rows_in_page(harness.visual);
    assert!(
        !lines_rows.contains(&0),
        "row 0 should scroll out: {lines_rows:?}"
    );
    assert!(
        lines_rows.iter().any(|index| *index > initial_last),
        "later rows should appear: before={initial_rows:?}, after={lines_rows:?}"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID).origin,
        list.origin,
        "the font list should stay inside the unscrolled panel"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::SECTION_ID).origin,
        section.origin,
        "the settings panel content should not move"
    );

    wheel_at(
        harness.visual,
        list.center(),
        ScrollDelta::Pixels(point(gpui_kit::px(0.0), gpui_kit::px(-100.0))),
    );
    let pixels_rows = visible_font_rows_in_page(harness.visual);
    assert!(
        !pixels_rows.contains(&0),
        "row 0 should stay out: {pixels_rows:?}"
    );
    assert!(
        pixels_rows.iter().any(|index| *index > initial_last),
        "later rows should still be visible: {pixels_rows:?}"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID).origin,
        list.origin,
        "pixel wheel deltas should not move the settings panel either"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::SECTION_ID).origin,
        section.origin,
        "the settings panel content should stay in place"
    );
}

#[gpui_kit::test]
fn dragging_the_font_list_scrollbar_scrolls_only_the_list(cx: &mut TestAppContext) {
    let fonts: Vec<String> = (0..500).map(|index| format!("Font {index:03}")).collect();
    let (harness, _page) = open_final_page_with_fonts(cx, fonts);

    let list = page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID);
    let section = page_bounds(harness.visual, crate::settings::font::SECTION_ID);
    let initial_rows = visible_font_rows_in_page(harness.visual);
    assert_eq!(initial_rows.first(), Some(&0), "{initial_rows:?}");
    let initial_last = *initial_rows
        .last()
        .expect("the first font rows are visible");

    drag_font_list_scrollbar(harness.visual, 5.0);
    let rows = visible_font_rows_in_page(harness.visual);
    assert!(!rows.contains(&0), "row 0 should scroll out: {rows:?}");
    assert!(
        rows.iter().any(|index| *index > initial_last),
        "later rows should appear: before={initial_rows:?}, after={rows:?}"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID).origin,
        list.origin,
        "the font list viewport should stay in place inside the panel"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::SECTION_ID).origin,
        section.origin,
        "dragging the font scrollbar should not move the settings content"
    );
}

#[gpui_kit::test]
fn dragging_a_short_font_list_scrollbar_does_not_scroll(cx: &mut TestAppContext) {
    let fonts = vec![
        "Menlo".to_string(),
        "Fira Code".to_string(),
        "JetBrains Mono".to_string(),
    ];
    let (harness, _page) = open_final_page_with_fonts(cx, fonts);
    let list = page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID);
    let section = page_bounds(harness.visual, crate::settings::font::SECTION_ID);
    let row0_id: &'static str =
        Box::leak(format!("{}0", crate::settings::font::FONT_ROW_PREFIX).into_boxed_str());
    let row0 = page_bounds(harness.visual, row0_id);

    drag_font_list_scrollbar(harness.visual, 40.0);
    assert_eq!(
        page_bounds(harness.visual, row0_id).origin,
        row0.origin,
        "a short font list has no thumb to drag"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID).origin,
        list.origin,
        "the short font list viewport should stay in place"
    );
    assert_eq!(
        page_bounds(harness.visual, crate::settings::font::SECTION_ID).origin,
        section.origin,
        "dragging the short font list edge should not move the settings content"
    );
    assert!(visible_font_rows_in_page(harness.visual).contains(&2));
}

#[gpui_kit::test]
fn mouse_wheel_over_a_short_font_list_scrolls_the_settings_panel(cx: &mut TestAppContext) {
    let fonts = vec![
        "Menlo".to_string(),
        "Fira Code".to_string(),
        "JetBrains Mono".to_string(),
    ];
    let (harness, _page) = open_final_page_with_fonts(cx, fonts);

    let list = page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID);
    let panel = page_bounds(harness.visual, super::settings_page::SETTINGS_PANEL_ID);
    wheel_at(
        harness.visual,
        list.center(),
        ScrollDelta::Lines(point(0.0, -3.0)),
    );
    let list_after = page_bounds(harness.visual, crate::settings::font::FONT_LIST_ID);
    assert!(
        list_after.origin.y < list.origin.y - gpui_kit::px(1.0),
        "a short font list should let the panel scroll: before={}, after={}",
        list.origin.y.as_f32(),
        list_after.origin.y.as_f32()
    );
    assert_eq!(
        page_bounds(harness.visual, super::settings_page::SETTINGS_PANEL_ID)
            .origin
            .y,
        panel.origin.y,
        "the scroll panel itself stays fixed in the viewport"
    );
}
