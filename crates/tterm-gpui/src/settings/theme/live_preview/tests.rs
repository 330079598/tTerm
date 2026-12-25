//! Pure contrast rules and the painted preview over a test window.

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Context, IntoElement, Render, TestAppContext, VisualTestContext, Window};
use tterm_terminal::theme::{PaletteText, ThemeColors};
use tterm_ui::tokens::palette::DARK;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;

fn labels() -> ThemeLivePreviewLabels {
    ThemeLivePreviewLabels {
        title: "Live preview".to_string(),
        description: "UI, tabs and terminal in one place.".to_string(),
        window_title: "Theme Lab".to_string(),
        local_tab: "Local".to_string(),
        ssh_tab: "SSH".to_string(),
        connection_settings: "Connection settings".to_string(),
        connection_description: "Preview the surfaces together.".to_string(),
        connect: "Connect".to_string(),
        cancel: "Cancel".to_string(),
        success: "Success".to_string(),
        warning: "Warning".to_string(),
        danger: "Danger".to_string(),
        ready_in: "ready in".to_string(),
        updated: "theme preview updated".to_string(),
        contrast_text: "Text".to_string(),
        contrast_primary: "Primary".to_string(),
        contrast_card: "Card".to_string(),
    }
}

fn spec(colors: ThemeColors, terminal: PaletteText) -> ThemeLivePreviewSpec {
    ThemeLivePreviewSpec {
        colors,
        terminal,
        theme: DARK,
        typography: UiTypography::for_scale(100),
        labels: labels(),
    }
}

struct Host {
    spec: ThemeLivePreviewSpec,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        render_theme_live_preview(self.spec.clone())
    }
}

fn probe(cx: &mut TestAppContext, spec: ThemeLivePreviewSpec) -> &mut VisualTestContext {
    cx.update(gpui_kit::init);
    let (_root, visual) = cx.add_window_view(|_, _| Host { spec });
    visual.update(|window, cx| window.render_frame(cx));
    visual
}

#[test]
fn contrast_levels_follow_the_wcag_thresholds() {
    assert_eq!(ContrastLevel::classify(Some(21.0)), ContrastLevel::Aaa);
    assert_eq!(ContrastLevel::classify(Some(7.0)), ContrastLevel::Aaa);
    assert_eq!(ContrastLevel::classify(Some(6.99)), ContrastLevel::Aa);
    assert_eq!(ContrastLevel::classify(Some(4.5)), ContrastLevel::Aa);
    assert_eq!(ContrastLevel::classify(Some(4.49)), ContrastLevel::AaLarge);
    assert_eq!(ContrastLevel::classify(Some(3.0)), ContrastLevel::AaLarge);
    assert_eq!(ContrastLevel::classify(Some(2.99)), ContrastLevel::Low);
    assert_eq!(ContrastLevel::classify(None), ContrastLevel::Low);
}

#[test]
fn the_level_badges_spell_the_reference_levels() {
    assert_eq!(ContrastLevel::Aaa.label(), "AAA");
    assert_eq!(ContrastLevel::Aa.label(), "AA");
    assert_eq!(ContrastLevel::AaLarge.label(), "AA Large");
    assert_eq!(ContrastLevel::Low.label(), "Fail");
}

#[test]
fn the_ratio_keeps_one_decimal_and_marks_an_unreadable_pair() {
    assert_eq!(format_contrast_ratio(Some(12.34)), "12.3:1");
    assert_eq!(format_contrast_ratio(Some(21.0)), "21.0:1");
    assert_eq!(format_contrast_ratio(Some(1.0)), "1.0:1");
    assert_eq!(format_contrast_ratio(Some(4.45)), "4.5:1");
    assert_eq!(format_contrast_ratio(None), "--:1");
}

#[test]
fn the_checks_read_hsl_tokens_and_hex_alike() {
    let white_on_black =
        preview_contrast("#000000", "0 0% 100%").expect("both are colours the editor accepts");
    assert!((white_on_black - 21.0).abs() < 0.01, "{white_on_black}");
    let dark_text = preview_contrast("220 13% 12%", "#d7dde8").expect("an HSL token and a hex");
    assert!(dark_text > 7.0, "{dark_text}");
    assert_eq!(preview_contrast("not a colour", "#ffffff"), None);
    assert_eq!(preview_contrast("#ffffff", ""), None);
}

#[gpui_kit::test]
fn the_preview_paints_the_chrome_and_the_three_checks(cx: &mut TestAppContext) {
    let visual = probe(
        cx,
        spec(ThemeColors::dark_default(), PaletteText::default()),
    );

    assert!(
        visual.debug_bounds(LIVE_PREVIEW_ID).is_some(),
        "the preview frame is laid out"
    );
    for id in [CONTRAST_TEXT_ID, CONTRAST_PRIMARY_ID, CONTRAST_CARD_ID] {
        assert!(visual.debug_bounds(id).is_some(), "{id} is laid out");
    }
}

#[gpui_kit::test]
fn an_empty_candidate_still_paints_with_the_fallback_colours(cx: &mut TestAppContext) {
    let colors = ThemeColors {
        background: String::new(),
        foreground: String::new(),
        primary: String::new(),
        card: String::new(),
        ..ThemeColors::dark_default()
    };
    let visual = probe(cx, spec(colors, PaletteText::default()));

    assert!(
        visual.debug_bounds(LIVE_PREVIEW_ID).is_some(),
        "a draft with empty colours still paints"
    );
    assert!(visual.debug_bounds(CONTRAST_TEXT_ID).is_some());
}
