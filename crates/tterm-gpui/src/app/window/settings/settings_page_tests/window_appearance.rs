//! The Window and Pane Appearance groups over the live settings route.
//!
//! Every control saves as it changes, so these scenarios drive the real
//! sidebar and the shared configuration state, and then read the live window
//! to prove an accepted style, scale or blur reaches the frame on the next
//! one.

use std::time::{Duration, Instant};

use tterm_core::config::panes::{PaneConfig, PaneLayoutTemplate};
use tterm_ui::components::toast::ToastVariant;

use super::*;
use crate::app_window::chrome::shell::{ISLANDS_CARD, ISLANDS_FRAME};
use crate::settings::pane_appearance::{
    DIM_OPTION_PREFIX, PANE_HEADERS_SWITCH_ID, TEMPLATE_DELETE_PREFIX, TEMPLATES_EMPTY_ID,
};
use crate::settings::window_appearance::{
    INTERFACE_SECTION_ID, UI_ISLAND_GAP_ROW_ID, UI_ISLAND_GAP_SLIDER_ID, UI_SCALE_RESET_ID,
    UI_SCALE_SLIDER_ID, UI_STYLE_CLASSIC_ID, UI_STYLE_ISLANDS_ID, WINDOW_BLUR_CELLS_SWITCH_ID,
    WINDOW_BLUR_SWITCH_ID, WINDOW_OPACITY_SLIDER_ID,
};

/// The toast stack's container, which `tterm-ui` keeps private.
const TOAST_VIEWPORT_ID: &str = "toast-viewport";

/// A configuration that starts in English whatever locale the host reports.
fn english_config() -> AppConfig {
    AppConfig {
        language: "en".to_string(),
        ..AppConfig::default()
    }
}

/// A saved layout with one horizontal split of two panes.
fn saved_layout(id: &str, name: &str) -> PaneLayoutTemplate {
    PaneLayoutTemplate {
        id: id.to_string(),
        name: name.to_string(),
        root: serde_json::json!({
            "type": "split",
            "orientation": "horizontal",
            "children": [{"type": "pane"}, {"type": "pane"}],
            "sizes": [0.6, 0.4],
        }),
    }
}

/// A configuration with one layout saved from a split tab.
fn config_with_saved_layout() -> AppConfig {
    AppConfig {
        panes: PaneConfig {
            templates: vec![saved_layout("ops", "Ops")],
            ..PaneConfig::default()
        },
        ..english_config()
    }
}

/// A harness tall enough to show every Appearance group, so no click is
/// clipped by the scroll area. The Tab icons and AI agent badge groups are the
/// tallest of them, which is why the page needs more room than the other
/// routes.
fn tall_harness<'a>(cx: &'a mut TestAppContext, config: AppConfig) -> Harness<'a> {
    let harness = harness(cx, config);
    harness
        .visual
        .simulate_resize(gpui_kit::size(gpui_kit::px(900.0), gpui_kit::px(4200.0)));
    harness
}

/// Waits for a condition that a save publishes, pumping the executor between
/// reads because the write runs off the UI thread.
fn wait_for(harness: &mut Harness<'_>, what: &str, mut done: impl FnMut(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if harness.visual.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        harness.visual.run_until_parked();
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the configuration snapshot to hold a value once nothing is pending.
fn wait_for_config(
    harness: &mut Harness<'_>,
    what: &str,
    mut done: impl FnMut(&AppConfig) -> bool,
) {
    let config = harness.config.clone();
    wait_for(harness, what, move |cx| {
        let state = config.read(cx);
        !state.is_save_pending() && done(state.config())
    });
}

/// Opens the route and selects the Appearance tab from the sidebar.
fn open_appearance_tab(harness: &mut Harness<'_>, root: &Entity<Prototype>) {
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    click(harness.visual, settings_page::SETTINGS_TAB_APPEARANCE_ID);
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        assert_eq!(
            root.read(cx).ui.settings_page.read(cx).active_tab(),
            SettingsTab::Appearance
        );
    });
    assert!(
        harness.visual.debug_bounds(INTERFACE_SECTION_ID).is_some(),
        "the interface group should render on the appearance tab"
    );
}

/// Whether the next frame wraps the content in the islands ground.
fn islands_frame(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(ISLANDS_FRAME).is_some()
}

/// Whether the next frame paints the window's toast stack.
fn toast_viewport(visual: &mut VisualTestContext) -> bool {
    visual.update(|window, cx| window.render_frame(cx));
    visual.debug_bounds(TOAST_VIEWPORT_ID).is_some()
}

#[gpui_kit::test]
fn choosing_the_window_style_saves_it_and_repaints_the_live_frame(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);
    assert!(
        islands_frame(harness.visual),
        "the saved islands style should frame the window on the first frame"
    );

    click(harness.visual, UI_STYLE_CLASSIC_ID);
    wait_for_config(&mut harness, "the saved classic style", |config| {
        config.ui_style == "classic"
    });
    assert!(
        !islands_frame(harness.visual),
        "the classic frame draws the panes edge to edge"
    );

    click(harness.visual, UI_STYLE_ISLANDS_ID);
    wait_for_config(&mut harness, "the saved islands style", |config| {
        config.ui_style == "islands"
    });
    assert!(
        islands_frame(harness.visual),
        "the accepted style should float the panes again without a restart"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_scale_slider_steps_to_110_and_the_reset_returns_to_100(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click_id(harness.visual, &format!("{UI_SCALE_SLIDER_ID}-inc"));
    wait_for_config(&mut harness, "the saved 110% scale", |config| {
        config.ui_scale_percent == 110
    });

    click(harness.visual, UI_SCALE_RESET_ID);
    wait_for_config(&mut harness, "the reset 100% scale", |config| {
        config.ui_scale_percent == 100
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_blur_switch_reveals_the_opacity_slider_and_saves_its_steps(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(WINDOW_OPACITY_SLIDER_ID)
            .is_none(),
        "the opacity follows the blur switch"
    );

    click(harness.visual, WINDOW_BLUR_SWITCH_ID);
    wait_for_config(&mut harness, "the saved window blur", |config| {
        config.window_blur
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness
            .visual
            .debug_bounds(WINDOW_OPACITY_SLIDER_ID)
            .is_some(),
        "the enabled blur reveals the opacity slider"
    );

    click_id(harness.visual, &format!("{WINDOW_OPACITY_SLIDER_ID}-inc"));
    wait_for_config(&mut harness, "the saved 75% opacity", |config| {
        config.window_opacity_percent == 75
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_island_gap_slider_resizes_the_live_card_and_follows_the_style(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_some(),
        "the islands style shows the island gap row"
    );
    let card = harness
        .visual
        .debug_bounds(ISLANDS_CARD)
        .expect("the settings content floats on one island card");
    assert!((f32::from(card.origin.x) - 6.0).abs() < 0.5);

    click_id(harness.visual, &format!("{UI_ISLAND_GAP_SLIDER_ID}-inc"));
    wait_for_config(&mut harness, "the saved 7px island gap", |config| {
        config.ui_island_gap == 7
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    let card = harness
        .visual
        .debug_bounds(ISLANDS_CARD)
        .expect("the island card after the gap change");
    assert!(
        (f32::from(card.origin.x) - 7.0).abs() < 0.5,
        "the card margin follows the saved island gap"
    );

    click(harness.visual, UI_STYLE_CLASSIC_ID);
    wait_for_config(&mut harness, "the saved classic style", |config| {
        config.ui_style == "classic"
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_none(),
        "the classic style hides the island gap row"
    );

    click(harness.visual, UI_STYLE_ISLANDS_ID);
    wait_for_config(&mut harness, "the saved islands style", |config| {
        config.ui_style == "islands"
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(UI_ISLAND_GAP_ROW_ID).is_some(),
        "choosing islands again brings the gap row back"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn enabling_blur_makes_the_live_view_palette_transparent(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    let config = harness.config.clone();
    open_appearance_tab(&mut harness, &root);

    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let card_alpha = root.read(cx).ui.settings_page.read(cx).theme().card_alpha();
        assert!(
            (card_alpha - 1.0).abs() < 1e-6,
            "an opaque window keeps the settings cards opaque"
        );
    });

    click(harness.visual, WINDOW_BLUR_SWITCH_ID);
    wait_for_config(&mut harness, "the saved window blur", |config| {
        config.window_blur
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let resolved = crate::app_window::theme::resolve(
            config.read(cx).config(),
            config.read(cx).custom_themes(),
            workspace.system_dark,
        );
        let opaque = resolved.terminal_palette();
        let tab = workspace.tabs.get(1).expect("the first tab exists");
        let view_palette = tab.view.read(cx).palette();
        assert_eq!(
            view_palette.background.a, 179,
            "the default cell background mode paints 70% as 179/255"
        );
        assert_eq!(
            (
                view_palette.background.r,
                view_palette.background.g,
                view_palette.background.b,
            ),
            (
                opaque.background.r,
                opaque.background.g,
                opaque.background.b,
            ),
            "the translucent view background keeps the theme RGB"
        );
        let binding = tab.binding.as_ref().expect("the first tab has a binding");
        assert_eq!(
            binding.session().expect("the session is live").palette(),
            opaque,
            "the session and binding palette stay opaque for OSC replies"
        );
        let card_alpha = workspace.ui.settings_page.read(cx).theme().card_alpha();
        assert!(
            card_alpha < 1.0,
            "the settings cards turn translucent over the window blur"
        );
    });

    click(harness.visual, WINDOW_BLUR_CELLS_SWITCH_ID);
    wait_for_config(&mut harness, "the cleared blur cells switch", |config| {
        !config.window_blur_cells
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let tab = workspace.tabs.get(1).expect("the first tab exists");
        let view_palette = tab.view.read(cx).palette();
        assert_eq!(
            view_palette.background.a, 0,
            "with the cell background switch off the frame paints the tint"
        );
        assert!(
            workspace.ui.settings_page.read(cx).theme().card_alpha() < 1.0,
            "the blur still makes the settings cards translucent"
        );
    });

    click(harness.visual, WINDOW_BLUR_SWITCH_ID);
    wait_for_config(&mut harness, "the cleared window blur", |config| {
        !config.window_blur
    });
    harness.visual.update(|window, cx| {
        window.render_frame(cx);
        let workspace = root.read(cx);
        let resolved = crate::app_window::theme::resolve(
            config.read(cx).config(),
            config.read(cx).custom_themes(),
            workspace.system_dark,
        );
        let tab = workspace.tabs.get(1).expect("the first tab exists");
        assert_eq!(tab.view.read(cx).palette(), &resolved.terminal_palette());
        let card_alpha = workspace.ui.settings_page.read(cx).theme().card_alpha();
        assert!(
            (card_alpha - 1.0).abs() < 1e-6,
            "turning the blur off restores opaque settings cards"
        );
    });

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn the_pane_controls_save_and_deleting_a_layout_leaves_the_empty_state(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, config_with_saved_layout());
    let root = harness.root.clone();
    open_appearance_tab(&mut harness, &root);

    click(harness.visual, PANE_HEADERS_SWITCH_ID);
    wait_for_config(&mut harness, "the hidden pane grips", |config| {
        !config.panes.show_headers
    });

    click_id(harness.visual, &format!("{DIM_OPTION_PREFIX}30"));
    wait_for_config(&mut harness, "the 30% pane dimming", |config| {
        config.panes.dim_inactive_percent == 30
    });

    click_id(harness.visual, &format!("{TEMPLATE_DELETE_PREFIX}ops"));
    wait_for_config(&mut harness, "the deleted saved layout", |config| {
        config.panes.templates.is_empty()
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds(TEMPLATES_EMPTY_ID).is_some(),
        "the last deleted layout should leave the empty state"
    );

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn search_finds_the_new_appearance_settings_and_opens_their_page(cx: &mut TestAppContext) {
    let mut harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);

    for (query, title) in [
        ("Islands", "Window style"),
        ("Window style", "Window style"),
        ("Island gap", "Island gap"),
        (
            "Apply opacity to app backgrounds",
            "Apply opacity to app backgrounds",
        ),
        ("Dim inactive panes", "Dim inactive panes"),
    ] {
        click(harness.visual, settings_page::SETTINGS_SEARCH_FIELD_ID);
        type_search(&mut harness, query);
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            assert_eq!(
                root.read(cx)
                    .ui
                    .settings_page
                    .read(cx)
                    .result_titles(cx)
                    .first()
                    .map(String::as_str),
                Some(title),
                "{query} should find {title} first"
            );
        });
        press(harness.visual, "enter");
        harness.visual.update(|window, cx| {
            window.render_frame(cx);
            let page = root.read(cx).ui.settings_page.read(cx);
            assert_eq!(page.search_query(), "");
            assert_eq!(page.active_tab(), SettingsTab::Appearance);
        });
        assert!(
            harness.visual.debug_bounds(INTERFACE_SECTION_ID).is_some(),
            "selecting {query} should open the appearance page"
        );
    }

    harness.visual.update(|window, _| window.remove_window());
}

#[gpui_kit::test]
fn a_pushed_toast_renders_on_the_live_window_and_its_dismiss_removes_it(cx: &mut TestAppContext) {
    let harness = tall_harness(cx, english_config());
    let root = harness.root.clone();
    click(harness.visual, SETTINGS_OPEN_BUTTON_ID);
    assert!(!toast_viewport(harness.visual), "the stack starts empty");

    harness.visual.update(|_, cx| {
        root.update(cx, |prototype, cx| {
            prototype.push_toast(
                ToastVariant::Default,
                "Settings saved".to_string(),
                None,
                cx,
            );
        });
    });
    harness.visual.update(|window, cx| window.render_frame(cx));
    assert!(
        harness.visual.debug_bounds("toast-item-1").is_some(),
        "the pushed toast should render on the live window"
    );

    click_id(harness.visual, "toast-dismiss-1");
    assert!(
        !toast_viewport(harness.visual),
        "the dismiss button should remove the toast"
    );

    harness.visual.update(|window, _| window.remove_window());
}
