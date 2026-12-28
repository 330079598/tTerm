//! The main window's creation plan: geometry, title bar and platform options.
//!
//! The plan is built before `gpui_kit::open_window`; it contains no database
//! or window work. The window background is the appearance the saved blur
//! settings ask the platform for; the blur radius and the theme tint are
//! painted by the views, not claimed here.

use super::Platform;
use super::chrome::BAR_HEIGHT;
use super::logical_bounds::LogicalArea;
use super::state::{InitialWindowState, SavedWindowState};
use gpui_kit::{
    App, Bounds, Pixels, Point, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowOptions, point, px, size,
};

/// The first-run size. It preserves the prototype's existing window.
pub const DEFAULT_WIDTH: f32 = 1200.0;
pub const DEFAULT_HEIGHT: f32 = 800.0;
/// The smallest useful window: room for the title bar and a terminal.
pub const MIN_WIDTH: f32 = 640.0;
pub const MIN_HEIGHT: f32 = 400.0;

/// The height of AppKit's traffic-light buttons on macOS 26 and later.
const TRAFFIC_LIGHT_SIZE: f32 = 14.0;
/// AppKit's default distance from the window's left edge to the close button.
const TRAFFIC_LIGHT_LEFT: f32 = 9.0;

/// Everything `open_window` needs before it creates the window.
pub struct MainWindowPlan {
    pub options: WindowOptions,
    pub saved: Option<SavedWindowState>,
}

impl MainWindowPlan {
    /// Asks the platform for `appearance` behind the window instead of the
    /// opaque background a first launch plans.
    pub fn with_window_background(mut self, appearance: WindowBackgroundAppearance) -> Self {
        self.options.window_background = appearance;
        self
    }
}

/// The window background the saved blur settings ask the platform for.
///
/// Without the blur the window stays opaque. Windows 11 can tint the blur with
/// the desktop wallpaper instead of blurring it; every other supported window
/// system, including a Linux compositor that offers it, gets the plain blur.
pub fn window_background_for(
    window_blur: bool,
    material: &str,
    platform: Platform,
) -> WindowBackgroundAppearance {
    if !window_blur {
        return WindowBackgroundAppearance::Opaque;
    }
    if platform == Platform::Windows && material.eq_ignore_ascii_case("mica") {
        WindowBackgroundAppearance::MicaBackdrop
    } else {
        WindowBackgroundAppearance::Blurred
    }
}

/// Whether the platform's window system can blur what is behind the window.
///
/// Every desktop target supports it: macOS and Windows through their native
/// window backdrops, and Linux through the Wayland background-effect protocol,
/// the KDE blur protocol or a plain transparent X11 window. The setting stays
/// visible on Linux so a synchronized blur can still be turned off or tuned.
pub fn is_window_blur_supported(platform: Platform) -> bool {
    matches!(
        platform,
        Platform::MacOs | Platform::Windows | Platform::Linux
    )
}

/// Builds the plan from GPUI's current display list. This keeps monitor and
/// first-run bounds work out of `window.rs`.
pub fn plan_for(
    cx: &App,
    initial: &InitialWindowState,
    app_id: &str,
    platform: Platform,
) -> MainWindowPlan {
    let default_bounds = Bounds::centered(None, size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)), cx);
    let monitors: Vec<LogicalArea> = cx
        .displays()
        .iter()
        .map(|display| LogicalArea::from_bounds(display.visible_bounds()))
        .collect();
    let primary = cx
        .primary_display()
        .map(|display| LogicalArea::from_bounds(display.visible_bounds()));
    plan(
        initial,
        &monitors,
        primary,
        default_bounds,
        app_id,
        platform,
    )
}

/// Builds the options. `monitors` are GPUI logical visible areas and
/// `default_bounds` is GPUI's first-run centered bounds.
pub fn plan(
    initial: &InitialWindowState,
    monitors: &[LogicalArea],
    primary: Option<LogicalArea>,
    default_bounds: Bounds<Pixels>,
    app_id: &str,
    platform: Platform,
) -> MainWindowPlan {
    let saved = initial.saved.map(SavedWindowState::sanitized);
    let window_bounds = saved.map_or(WindowBounds::Windowed(default_bounds), |saved| {
        super::state::resolve_window_bounds(saved, monitors, primary, default_bounds)
    });
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar: titlebar_options(platform),
        window_background: WindowBackgroundAppearance::Opaque,
        app_id: Some(app_id.to_string()),
        window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
        window_decorations: decorations(platform),
        app_owns_titlebar_drag: matches!(platform, Platform::MacOs),
        ..WindowOptions::default()
    };
    MainWindowPlan { options, saved }
}

fn titlebar_options(platform: Platform) -> Option<TitlebarOptions> {
    match platform {
        Platform::MacOs => Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: Some(traffic_light_position()),
        }),
        Platform::Windows => Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: None,
        }),
        // Linux uses window decorations, not the macOS/Windows title-bar flag.
        Platform::Linux => None,
    }
}

/// Where the macOS close button sits, centered on the title bar.
///
/// AppKit's default origin is 9 by 9 points, which leaves the lights two
/// points above the middle of the 36 point bar. GPUI centers the buttons in a
/// container `2 * y` points taller than they are, so `y` is half the space
/// the bar leaves around a button. The left edge keeps AppKit's default so the
/// lights still end inside `TRAFFIC_LIGHT_INSET`.
fn traffic_light_position() -> Point<Pixels> {
    point(
        px(TRAFFIC_LIGHT_LEFT),
        px((BAR_HEIGHT - TRAFFIC_LIGHT_SIZE) / 2.0),
    )
}

fn decorations(platform: Platform) -> Option<WindowDecorations> {
    match platform {
        Platform::Linux => Some(WindowDecorations::Client),
        Platform::MacOs | Platform::Windows => None,
    }
}

#[cfg(test)]
mod tests {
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
}
