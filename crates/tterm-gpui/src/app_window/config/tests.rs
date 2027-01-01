use gpui_kit::{Bounds, WindowBounds, WindowDecorations, point, px, size};

use super::{
    MIN_HEIGHT, MIN_WIDTH, TRAFFIC_LIGHT_SIZE, is_window_blur_supported, plan,
    window_background_for,
};
use crate::app_window::Platform;
use crate::app_window::chrome::BAR_HEIGHT;
use crate::app_window::logical_bounds::{LogicalArea, LogicalBounds};
use crate::app_window::state::{InitialWindowState, SavedWindowState};
use gpui_kit::WindowBackgroundAppearance;

fn default_bounds() -> Bounds<gpui_kit::Pixels> {
    Bounds {
        origin: point(px(120.0), px(120.0)),
        size: size(px(1200.0), px(800.0)),
    }
}

fn initial() -> InitialWindowState {
    InitialWindowState { saved: None }
}

#[test]
fn a_first_run_is_windowed_and_centered_by_the_caller() {
    let window = plan(
        &initial(),
        &[],
        None,
        default_bounds(),
        "com.example.gpui",
        Platform::Windows,
    );
    assert!(matches!(
        window.options.window_bounds,
        Some(WindowBounds::Windowed(bounds)) if bounds == default_bounds()
    ));
}

#[test]
fn the_minimum_size_is_set_for_every_platform() {
    for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
        let window = plan(
            &initial(),
            &[],
            None,
            default_bounds(),
            "com.example.gpui",
            platform,
        );
        let minimum = window.options.window_min_size.expect("minimum size");
        assert_eq!(minimum.width.as_f32(), MIN_WIDTH);
        assert_eq!(minimum.height.as_f32(), MIN_HEIGHT);
        assert_eq!(window.options.app_id.as_deref(), Some("com.example.gpui"));
    }
}

#[test]
fn mac_and_windows_hide_the_native_title_bar() {
    for platform in [Platform::MacOs, Platform::Windows] {
        let window = plan(
            &initial(),
            &[],
            None,
            default_bounds(),
            "com.example.gpui",
            platform,
        );
        let titlebar = window.options.titlebar.expect("custom title bar");
        assert!(titlebar.appears_transparent);
        assert_eq!(window.options.window_decorations, None);
    }
}

#[test]
fn macos_centers_the_traffic_lights_on_the_title_bar() {
    let mac = plan(
        &initial(),
        &[],
        None,
        default_bounds(),
        "com.example.gpui",
        Platform::MacOs,
    );
    let position = mac
        .options
        .titlebar
        .and_then(|titlebar| titlebar.traffic_light_position)
        .expect("macOS positions the traffic lights");
    let center = position.y.as_f32() + TRAFFIC_LIGHT_SIZE / 2.0;
    assert_eq!(center, BAR_HEIGHT / 2.0);

    let windows = plan(
        &initial(),
        &[],
        None,
        default_bounds(),
        "com.example.gpui",
        Platform::Windows,
    );
    let titlebar = windows.options.titlebar.expect("custom title bar");
    assert_eq!(titlebar.traffic_light_position, None);
}

#[test]
fn linux_requests_client_decorations() {
    let window = plan(
        &initial(),
        &[],
        None,
        default_bounds(),
        "com.example.gpui",
        Platform::Linux,
    );
    assert_eq!(
        window.options.window_decorations,
        Some(WindowDecorations::Client)
    );
    assert!(window.options.titlebar.is_none());
}

#[test]
fn saved_logical_bounds_are_restored_without_guessing_a_scale() {
    let saved = SavedWindowState {
        bounds: LogicalBounds {
            x: 300.0,
            y: 200.0,
            width: 800.0,
            height: 600.0,
        },
        maximized: true,
    };
    let state = InitialWindowState { saved: Some(saved) };
    let monitor = LogicalArea {
        x: 0.0,
        y: 0.0,
        width: 2880.0,
        height: 1620.0,
    };
    let window = plan(
        &state,
        &[monitor],
        Some(monitor),
        default_bounds(),
        "com.example.gpui",
        Platform::Windows,
    );
    match window.options.window_bounds.expect("restored bounds") {
        WindowBounds::Maximized(bounds) => {
            assert_eq!(bounds.origin.x.as_f32(), 300.0);
            assert_eq!(bounds.size.width.as_f32(), 800.0);
        }
        other => panic!("maximized state expected, got {other:?}"),
    }
}

#[test]
fn the_planned_window_is_opaque_without_the_saved_blur() {
    assert_eq!(
        window_background_for(false, "acrylic", Platform::MacOs),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(
        window_background_for(false, "mica", Platform::Windows),
        WindowBackgroundAppearance::Opaque
    );
    assert_eq!(
        window_background_for(false, "acrylic", Platform::Linux),
        WindowBackgroundAppearance::Opaque
    );
}

#[test]
fn the_saved_blur_blurs_the_window_on_macos_and_linux() {
    for platform in [Platform::MacOs, Platform::Linux] {
        assert_eq!(
            window_background_for(true, "acrylic", platform),
            WindowBackgroundAppearance::Blurred,
            "{platform:?} leaves the blur to the window system"
        );
        assert_eq!(
            window_background_for(true, "mica", platform),
            WindowBackgroundAppearance::Blurred,
            "{platform:?} has no mica backdrop"
        );
    }
}

#[test]
fn windows_blurs_with_acrylic_and_tints_with_mica() {
    assert_eq!(
        window_background_for(true, "acrylic", Platform::Windows),
        WindowBackgroundAppearance::Blurred
    );
    assert_eq!(
        window_background_for(true, "mica", Platform::Windows),
        WindowBackgroundAppearance::MicaBackdrop
    );
    assert_eq!(
        window_background_for(true, "Mica", Platform::Windows),
        WindowBackgroundAppearance::MicaBackdrop,
        "the stored material is compared without case"
    );
}

#[test]
fn every_platform_supports_the_window_blur() {
    for platform in [Platform::MacOs, Platform::Windows, Platform::Linux] {
        assert!(is_window_blur_supported(platform), "{platform:?}");
    }
}

#[test]
fn a_plan_can_ask_for_the_saved_background() {
    let window = plan(
        &initial(),
        &[],
        None,
        default_bounds(),
        "com.example.gpui",
        Platform::Windows,
    )
    .with_window_background(WindowBackgroundAppearance::MicaBackdrop);
    assert_eq!(
        window.options.window_background,
        WindowBackgroundAppearance::MicaBackdrop
    );
}

#[test]
fn visible_windows_panes_keep_their_cadence_and_power_protection() {
    let defaults = gpui_kit::WindowOptions::default();
    for platform in [Platform::Windows, Platform::MacOs, Platform::Linux] {
        let options = plan(
            &initial(),
            &[],
            None,
            default_bounds(),
            "com.example.gpui",
            platform,
        )
        .options;
        let expected = match platform {
            Platform::Windows => None,
            _ => defaults.inactive_frame_interval,
        };
        assert_eq!(options.inactive_frame_interval, expected);
        assert_eq!(
            options.low_power_frame_interval,
            defaults.low_power_frame_interval
        );
        assert_eq!(
            options.thermal_frame_interval,
            defaults.thermal_frame_interval
        );
    }
}
