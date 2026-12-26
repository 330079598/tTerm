//! Validation and headless tests for the cursor and padding drafts.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::InputEvent as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    Context, Entity, IntoElement, Modifiers, MouseButton, Render, TestAppContext,
    VisualTestContext, Window,
};
use tterm_core::config::AppConfig;
use tterm_core::config::terminal_font_file::TerminalPageSettings;
use tterm_core::i18n::language::Language;
use tterm_ui::tokens::palette::DARK;

use super::*;
use crate::config_state::ConfigState;
use crate::locale::Locale;

/// A view that renders only the cursor section, so a click finds its selector.
struct Probe {
    setting: Entity<AppearanceSetting>,
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.setting
            .update(cx, |setting, cx| setting.cursor_section(cx))
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("test runtime")
}

fn click_selector(visual: &mut VisualTestContext, selector: &str) {
    let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
    visual.update(|window, cx| window.render_frame(cx));
    let bounds = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} should be laid out"));
    let center = bounds.center();
    visual.update(|window, cx| {
        window.dispatch_event(
            gpui_kit::MouseDownEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            gpui_kit::MouseUpEvent {
                button: MouseButton::Left,
                position: center,
                modifiers: Modifiers::default(),
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    });
}

#[test]
fn padding_accepts_the_saved_range_and_trims_spaces() {
    assert_eq!(parse_padding("0"), Ok(0));
    assert_eq!(parse_padding(" 12 "), Ok(12));
    assert_eq!(parse_padding("80"), Ok(80));
}

#[test]
fn padding_refuses_empty_fractional_negative_and_large_values() {
    assert_eq!(parse_padding(""), Err(PaddingError::Required));
    assert_eq!(parse_padding("  "), Err(PaddingError::Required));
    assert_eq!(parse_padding("1.5"), Err(PaddingError::Invalid));
    assert_eq!(parse_padding("-1"), Err(PaddingError::Invalid));
    assert_eq!(parse_padding("eighty"), Err(PaddingError::Invalid));
    assert_eq!(parse_padding("81"), Err(PaddingError::Range));
}

#[test]
fn cursor_style_keeps_a_known_shape_and_falls_back_to_block() {
    assert_eq!(cursor_style("bar"), "bar");
    assert_eq!(cursor_style("underline"), "underline");
    assert_eq!(cursor_style("block"), "block");
    assert_eq!(cursor_style("beam"), "block");
}

#[test]
fn cursor_smooth_animation_keeps_a_known_mode_and_falls_back_to_off() {
    assert_eq!(cursor_smooth_animation("off"), "off");
    assert_eq!(cursor_smooth_animation("explicit"), "explicit");
    assert_eq!(cursor_smooth_animation("on"), "on");
    assert_eq!(cursor_smooth_animation("auto"), "off");
    assert_eq!(cursor_smooth_animation(""), "off");
}

#[gpui_kit::test]
async fn draft_edits_modes_and_trail_and_reloads_from_saved(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| {
        ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| AppearanceSetting::new(config.clone(), locale, DARK, cx));
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        setting: setting.clone(),
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
    });

    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.cursor_smooth_animation(), "off");
        assert!(!setting.cursor_trail());
        assert!(setting.cursor_blink());
    });
    click_selector(visual, CURSOR_BLINK_SWITCH_ID);
    visual.update(|_, cx| assert!(!setting.read(cx).cursor_blink()));
    click_selector(visual, CURSOR_BLINK_SWITCH_ID);
    visual.update(|_, cx| assert!(setting.read(cx).cursor_blink()));
    click_selector(visual, &format!("{CURSOR_SMOOTH_OPTION_PREFIX}explicit"));
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).cursor_smooth_animation(), "explicit");
        assert!(!setting.read(cx).cursor_trail());
    });
    click_selector(visual, CURSOR_TRAIL_SWITCH_ID);
    visual.update(|_, cx| assert!(setting.read(cx).cursor_trail()));

    // Switching smooth movement off keeps the saved trail boolean, while the
    // disabled switch ignores clicks until movement is on again.
    click_selector(visual, &format!("{CURSOR_SMOOTH_OPTION_PREFIX}off"));
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).cursor_smooth_animation(), "off");
        assert!(setting.read(cx).cursor_trail());
    });
    click_selector(visual, CURSOR_TRAIL_SWITCH_ID);
    visual.update(|_, cx| assert!(setting.read(cx).cursor_trail()));
    click_selector(visual, &format!("{CURSOR_SMOOTH_OPTION_PREFIX}on"));
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).cursor_smooth_animation(), "on");
    });
    click_selector(visual, CURSOR_TRAIL_SWITCH_ID);
    visual.update(|_, cx| assert!(!setting.read(cx).cursor_trail()));

    // A successful page save reloads the values the file reported.
    let saved = visual.update(|_, cx| {
        config.update(cx, |state, cx| {
            let mut page = TerminalPageSettings::from(state.config());
            page.cursor_smooth_animation = "explicit".to_string();
            page.cursor_trail = true;
            page.cursor_blink = false;
            state.save_terminal_page(page, cx)
        })
    });
    saved
        .await
        .expect("the isolated writer accepts the cursor animation");
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| {
            setting.page_save_result(Ok(()), window, cx)
        });
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.cursor_smooth_animation(), "explicit");
        assert!(setting.cursor_trail());
        assert!(!setting.cursor_blink());
    });

    // Closing drops the open state, and reopening reloads the saved values
    // instead of keeping the abandoned draft.
    click_selector(visual, &format!("{CURSOR_SMOOTH_OPTION_PREFIX}off"));
    visual.update(|_, cx| {
        assert_eq!(setting.read(cx).cursor_smooth_animation(), "off");
        assert!(setting.update(cx, |setting, cx| setting.close_page(cx)));
        assert!(!setting.read(cx).open);
    });
    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(setting.open);
        assert_eq!(setting.cursor_smooth_animation(), "explicit");
        assert!(setting.cursor_trail());
        assert!(!setting.cursor_blink());
    });
}

#[gpui_kit::test]
async fn cursor_preview_blinks_only_the_selected_style(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    cx.executor().allow_parking();
    let runtime = runtime();
    let config = cx.new(|_| {
        ConfigState::with_writer(AppConfig::default(), runtime.handle(), Arc::new(|_| Ok(())))
    });
    let locale = cx.new(|_| Locale::new(Language::En));
    let setting = cx.new(|cx| AppearanceSetting::new(config.clone(), locale, DARK, cx));
    let (_, visual) = cx.add_window_view(|_, _| Probe {
        setting: setting.clone(),
    });

    // A closed page schedules no timer and always draws its samples solid.
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.cursor_blink_running());
        assert!(setting.cursor_blink_visible());
        assert!(setting.cursor_sample_visible("block"));
    });

    visual.update(|window, cx| {
        setting.update(cx, |setting, cx| setting.open_page(window, cx));
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(setting.cursor_blink_running());
        assert!(setting.cursor_blink_visible());
        assert_eq!(setting.cursor_style(), "block");
        assert!(setting.cursor_sample_visible("block"));
    });

    visual
        .executor()
        .advance_clock(CURSOR_PREVIEW_BLINK_INTERVAL + Duration::from_millis(10));
    visual.run_until_parked();
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.cursor_blink_visible());
        assert!(!setting.cursor_sample_visible("block"));
        assert!(setting.cursor_sample_visible("bar"));
        assert!(setting.cursor_sample_visible("underline"));
    });

    visual
        .executor()
        .advance_clock(CURSOR_PREVIEW_BLINK_INTERVAL + Duration::from_millis(10));
    visual.run_until_parked();
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(setting.cursor_blink_visible());
        assert!(setting.cursor_sample_visible("block"));
    });

    // Selecting another style while the old one is hidden shows it immediately
    // and keeps blinking it, rather than starting the new selection hidden.
    visual
        .executor()
        .advance_clock(CURSOR_PREVIEW_BLINK_INTERVAL + Duration::from_millis(10));
    visual.run_until_parked();
    visual.update(|_, cx| assert!(!setting.read(cx).cursor_blink_visible()));
    click_selector(visual, &format!("{CURSOR_OPTION_PREFIX}bar"));
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert_eq!(setting.cursor_style(), "bar");
        assert!(setting.cursor_blink_visible());
        assert!(setting.cursor_sample_visible("bar"));
        assert!(setting.cursor_sample_visible("block"));
        assert!(setting.cursor_blink_running());
    });

    // Turning blink off stops the timer and keeps the selected sample solid.
    click_selector(visual, CURSOR_BLINK_SWITCH_ID);
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.cursor_blink());
        assert!(!setting.cursor_blink_running());
        assert!(setting.cursor_blink_visible());
    });
    visual
        .executor()
        .advance_clock(CURSOR_PREVIEW_BLINK_INTERVAL + Duration::from_millis(10));
    visual.run_until_parked();
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.cursor_blink_running());
        assert!(setting.cursor_blink_visible());
        assert!(setting.cursor_sample_visible("bar"));
    });

    // Closing while the preview is blinking cancels the timer and resets the
    // phase so a later visit starts visible.
    click_selector(visual, CURSOR_BLINK_SWITCH_ID);
    visual
        .executor()
        .advance_clock(CURSOR_PREVIEW_BLINK_INTERVAL + Duration::from_millis(10));
    visual.run_until_parked();
    visual.update(|_, cx| {
        {
            let setting = setting.read(cx);
            assert!(setting.cursor_blink_running());
            assert!(!setting.cursor_blink_visible());
        }
        assert!(setting.update(cx, |setting, cx| setting.close_page(cx)));
    });
    visual.update(|_, cx| {
        let setting = setting.read(cx);
        assert!(!setting.cursor_blink_running());
        assert!(setting.cursor_blink_visible());
    });
}
