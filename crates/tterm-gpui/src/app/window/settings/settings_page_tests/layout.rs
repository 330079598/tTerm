use super::*;

fn assert_header(visual: &mut VisualTestContext) {
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_HEADER_ID,
        0.0,
        36.0,
        800.0,
        73.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_SEARCH_FIELD_ID,
        496.0,
        60.0,
        256.0,
        32.0,
    );
}

fn assert_static_layout(visual: &mut VisualTestContext) {
    // The 36px window title bar sits above the 800x600 settings content area.
    assert_page_box(visual, SETTINGS_PAGE_ID, 0.0, 36.0, 800.0, 600.0);
    assert_header(visual);
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_SIDEBAR_ID,
        0.0,
        109.0,
        192.0,
        527.0,
    );
    // The Workspace group sits above Experience and lists Groups first, then
    // Connection and Proxies, the order the reference sidebar uses.
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_PROFILE_GROUPS_ID,
        12.0,
        139.0,
        159.0,
        32.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_CONNECTION_ID,
        12.0,
        173.0,
        159.0,
        32.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_PROXIES_ID,
        12.0,
        207.0,
        159.0,
        32.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_APPEARANCE_ID,
        12.0,
        273.0,
        159.0,
        32.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_TERMINAL_ID,
        12.0,
        307.0,
        159.0,
        32.0,
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_TAB_NOTIFICATIONS_ID,
        12.0,
        409.0,
        159.0,
        32.0,
    );
    // The Experience group lists all twelve pages in the reference order, so
    // Notifications sits between Highlighting and Shortcuts.
    let highlight = page_bounds(visual, super::settings_page::SETTINGS_TAB_HIGHLIGHT_ID);
    let notifications = page_bounds(visual, super::settings_page::SETTINGS_TAB_NOTIFICATIONS_ID);
    let keymap = page_bounds(visual, super::settings_page::SETTINGS_TAB_KEYMAP_ID);
    assert!(
        highlight.origin.y < notifications.origin.y && notifications.origin.y < keymap.origin.y,
        "Notifications is listed between Highlighting and Shortcuts"
    );
    assert_page_box(
        visual,
        super::settings_page::SETTINGS_PANEL_ID,
        192.0,
        109.0,
        608.0,
        527.0,
    );
    // The page shows text rendering first, then the cursor samples, the
    // clipboard switches, the command-mark rows that continue them, scrollback,
    // padding, the preview and one Save last.
    // The font section is taller than the viewport, so the later sections are
    // laid out below it rather than hidden by a second save action.
    assert_page_box(
        visual,
        crate::settings::font::SECTION_ID,
        216.0,
        133.0,
        536.0,
        626.0,
    );
    assert_page_box(
        visual,
        crate::settings::font::LINE_HEIGHT_INPUT_ID,
        216.0,
        289.0,
        262.0,
        36.0,
    );
    assert_page_box(
        visual,
        crate::settings::font::LETTER_SPACING_INPUT_ID,
        490.0,
        289.0,
        262.0,
        36.0,
    );
}

fn assert_later_sections(visual: &mut VisualTestContext) {
    let cursor = page_bounds(visual, crate::settings::appearance::CURSOR_SECTION_ID);
    let clipboard = page_bounds(visual, crate::settings::clipboard::SECTION_ID);
    assert_eq!(clipboard.origin.x.as_f32(), 216.0);
    assert_eq!(clipboard.size.width.as_f32(), 536.0);
    assert!(
        clipboard.origin.y > cursor.origin.y + cursor.size.height,
        "the clipboard switches follow the cursor choices"
    );
    let scrollback = page_bounds(visual, super::settings_page::SETTINGS_SCROLLBACK_SECTION_ID);
    let marks = page_bounds(visual, crate::settings::command_marks::SECTION_ID);
    assert_eq!(marks.origin.x.as_f32(), 216.0);
    assert_eq!(marks.size.width.as_f32(), 536.0);
    assert_eq!(
        marks.origin.y,
        clipboard.origin.y + clipboard.size.height,
        "the command-mark rows continue the clipboard section without a gap"
    );
    assert_eq!(scrollback.origin.x.as_f32(), 216.0);
    assert_eq!(scrollback.size.width.as_f32(), 536.0);
    assert_eq!(scrollback.size.height.as_f32(), 111.0);
    assert_eq!(
        scrollback.origin.y,
        marks.origin.y + marks.size.height + gpui_kit::px(24.0),
        "the scrollback section follows the command-mark rows with one section gap"
    );
    let scrollback_input = page_bounds(visual, super::settings_page::SETTINGS_SCROLLBACK_INPUT_ID);
    assert_eq!(scrollback_input.origin.x.as_f32(), 216.0);
    assert_eq!(scrollback_input.size.width.as_f32(), 536.0);
    assert_eq!(scrollback_input.size.height.as_f32(), 36.0);
    assert_eq!(
        scrollback_input.origin.y,
        scrollback.origin.y + gpui_kit::px(22.0)
    );
    let padding = page_bounds(visual, crate::settings::appearance::PADDING_SECTION_ID);
    assert!(
        padding.origin.y > scrollback.origin.y + scrollback.size.height,
        "the padding section follows the scrollback section"
    );
    let preview = page_bounds(visual, crate::settings::font::PREVIEW_ID);
    assert_eq!(preview.origin.x.as_f32(), 216.0);
    assert_eq!(preview.size.width.as_f32(), 536.0);
    assert_eq!(preview.size.height.as_f32(), 40.0);
    assert!(
        preview.origin.y > padding.origin.y,
        "the preview follows the padding section"
    );
    let save = page_bounds(visual, super::settings_page::SETTINGS_SAVE_ID);
    assert_eq!(save.origin.x.as_f32(), 216.0);
    assert_eq!(save.size.width.as_f32(), 536.0);
    assert_eq!(save.size.height.as_f32(), 36.0);
    assert!(
        save.origin.y > preview.origin.y + preview.size.height,
        "the one Save stays below the last section"
    );
    assert!(
        visual.debug_bounds("settings-scrollback-save").is_none(),
        "the scrollback field must not keep an orphan save button"
    );
}

#[gpui_kit::test]
fn page_layout_matches_the_reference_metrics(cx: &mut TestAppContext) {
    // The reference metrics describe the full-bleed page: `parity/screens.json`
    // captures the settings screens in the classic style only, so the test
    // renders that style instead of the islands frame's rounded card.
    let mut harness = harness(
        cx,
        AppConfig {
            ui_style: "classic".to_string(),
            ..AppConfig::default()
        },
    );
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(800.0), gpui_kit::px(636.0)));
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, SETTINGS_TAB_TERMINAL_ID);
    // CI runners have no Nerd Fonts installed, while developer machines may
    // have one installed as the default font. Seed a fixed list where the
    // default chain resolves to "JetBrains Mono" while another Nerd Font is
    // installed, so both the Nerd Font filter row (+32px) and warning row
    // (+40px) render deterministically across macOS, Linux, and Windows.
    let root = harness.root.clone();
    harness.visual.update(|_, cx| {
        let page = root.read(cx).ui.settings_page.clone();
        page.update(cx, |page, cx| {
            page.set_font_system_fonts(
                vec![
                    "JetBrains Mono".to_string(),
                    "FiraCode Nerd Font".to_string(),
                ],
                cx,
            );
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));

    assert_static_layout(harness.visual);
    assert_later_sections(harness.visual);

    if std::env::var_os("TTERM_GPUI_WRITE_SETTINGS_LAYOUT").is_some() {
        write_layout_json(harness.visual, "layout.json", &LAYOUT_IDS);
    }

    click(
        harness.visual,
        super::settings_page::SETTINGS_SEARCH_FIELD_ID,
    );
    type_search(&mut harness, "scrollback");
    assert_page_box(
        harness.visual,
        super::settings_page::SETTINGS_SEARCH_RESULT_0_ID,
        216.0,
        154.0,
        560.0,
        40.0,
    );
    if std::env::var_os("TTERM_GPUI_WRITE_SETTINGS_LAYOUT").is_some() {
        write_layout_json(harness.visual, "layout-search.json", &SEARCH_LAYOUT_IDS);
    }

    press(harness.visual, "escape");
    type_search(&mut harness, "zzz");
    if std::env::var_os("TTERM_GPUI_WRITE_SETTINGS_LAYOUT").is_some() {
        write_layout_json(harness.visual, "layout-empty.json", &EMPTY_LAYOUT_IDS);
    }

    harness.visual.update(|window, _| window.remove_window());
}

const LAYOUT_IDS: [&str; 10] = [
    SETTINGS_PAGE_ID,
    super::settings_page::SETTINGS_HEADER_ID,
    super::settings_page::SETTINGS_TITLE_ID,
    super::settings_page::SETTINGS_SEARCH_FIELD_ID,
    super::settings_page::SETTINGS_SIDEBAR_ID,
    super::settings_page::SETTINGS_TAB_TERMINAL_ID,
    super::settings_page::SETTINGS_PANEL_ID,
    super::settings_page::SETTINGS_SCROLLBACK_SECTION_ID,
    super::settings_page::SETTINGS_SCROLLBACK_INPUT_ID,
    super::settings_page::SETTINGS_SAVE_ID,
];

const SEARCH_LAYOUT_IDS: [&str; 6] = [
    SETTINGS_PAGE_ID,
    super::settings_page::SETTINGS_SEARCH_FIELD_ID,
    super::settings_page::SETTINGS_SEARCH_RESULTS_ID,
    super::settings_page::SETTINGS_SEARCH_COUNT_ID,
    super::settings_page::SETTINGS_SEARCH_RESULT_0_ID,
    super::settings_page::SETTINGS_SIDEBAR_ID,
];

const EMPTY_LAYOUT_IDS: [&str; 4] = [
    SETTINGS_PAGE_ID,
    super::settings_page::SETTINGS_SEARCH_FIELD_ID,
    super::settings_page::SETTINGS_SEARCH_EMPTY_ID,
    super::settings_page::SETTINGS_SIDEBAR_ID,
];
