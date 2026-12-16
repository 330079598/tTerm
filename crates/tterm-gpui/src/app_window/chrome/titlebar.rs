//! The top bar: slot content, drag space, tools and platform controls.
//!
//! macOS keeps its traffic lights and reserves 78 logical pixels for them
//! while the window is not fullscreen, which clears the native controls while
//! staying tighter than the old 84 pixels. macOS fullscreen hides the lights,
//! so the reserve drops to zero there. Windows uses non-client hit testing so
//! the OS provides minimize, toggle-maximize, close, double-click and Snap
//! Layout. Linux draws and handles the buttons itself; when the compositor
//! reports server decorations, the bar drops its title and buttons so the OS
//! title is not duplicated.

use gpui_kit::{
    AnyElement, Decorations, Div, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, WindowControlArea, deferred, div, px,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::Platform;
use super::{ActionHandler, BAR_HEIGHT, buttons};

/// The room macOS's traffic lights take at the left of the title bar.
///
/// The lights end at about 69 pixels, so 78 leaves a 9 pixel gap after the
/// green button and still clears the native controls without dead space.
pub(crate) const TRAFFIC_LIGHT_INSET: f32 = 78.0;
const SIDE_PADDING: f32 = 12.0;

/// Starts a native window drag from the title bar.
#[cfg(not(test))]
fn start_window_move(window: &mut Window) {
    window.start_window_move();
}

#[cfg(test)]
thread_local! {
    static WINDOW_MOVE_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Records a title-bar drag start without calling the test window's
/// unimplemented native move hook.
#[cfg(test)]
fn start_window_move(_window: &mut Window) {
    WINDOW_MOVE_HITS.with(|hits| hits.set(hits.get() + 1));
}

/// Returns and clears how many title-bar drags reached the platform hook.
#[cfg(test)]
pub(crate) fn take_window_move_hits() -> usize {
    WINDOW_MOVE_HITS.with(|hits| hits.replace(0))
}

/// The title bar's content. The slot is the P3-07 tab-bar hand-off; until
/// then the current title is shown on Windows and Linux.
pub struct TitleBar {
    title: SharedString,
    theme: Theme,
    slot: Option<AnyElement>,
    tools: Option<AnyElement>,
    on_action: Option<ActionHandler>,
    control_labels: Option<buttons::ControlLabels>,
    background_alpha: f32,
}

impl TitleBar {
    pub fn new(title: impl Into<SharedString>, theme: Theme) -> Self {
        Self {
            title: title.into(),
            theme,
            slot: None,
            tools: None,
            on_action: None,
            control_labels: None,
            background_alpha: 1.0,
        }
    }

    /// Replaces the placeholder title with the P3-07 tab strip.
    pub fn slot(mut self, slot: impl IntoElement) -> Self {
        self.slot = Some(slot.into_any_element());
        self
    }

    /// Adds the right-side tools (settings, tunnels, transfers) later.
    pub fn tools(mut self, tools: impl IntoElement) -> Self {
        self.tools = Some(tools.into_any_element());
        self
    }

    /// Sets the localized names and hover tooltips of the window-control
    /// buttons.
    pub fn control_labels(mut self, labels: buttons::ControlLabels) -> Self {
        self.control_labels = Some(labels);
        self
    }

    pub fn on_action(mut self, handler: ActionHandler) -> Self {
        self.on_action = Some(handler);
        self
    }

    /// Sets how opaque the bar's fill is. A window that blurs behind it paints
    /// the bar at the saved bar opacity so the tint reads over the desktop;
    /// an opaque window keeps the default of `1.0`.
    pub fn background_alpha(mut self, alpha: f32) -> Self {
        self.background_alpha = alpha.clamp(0.0, 1.0);
        self
    }

    pub fn render(self, window: &Window) -> Div {
        let Self {
            title,
            theme,
            slot,
            tools,
            on_action,
            control_labels,
            background_alpha,
        } = self;
        let platform = Platform::current();
        let server_decorations = matches!(platform, Platform::Linux)
            && matches!(window.window_decorations(), Decorations::Server);
        let layout = layout(platform, server_decorations, window.is_fullscreen());

        let mut left = div()
            .min_w_0()
            .h(px(BAR_HEIGHT))
            .flex()
            .items_center()
            .overflow_hidden();
        if layout.traffic_light_inset > 0.0 {
            left = left.pl(px(layout.traffic_light_inset));
        } else if slot.is_none() {
            left = left.pl(px(SIDE_PADDING));
        }
        if let Some(slot) = slot {
            left = left.child(slot);
        } else if layout.show_title {
            left = left.child(
                div()
                    .max_w(px(480.0))
                    .text_sm()
                    .text_ellipsis()
                    .text_color(hsla(theme.colors.foreground, 1.0))
                    .child(title),
            );
        }

        let drag = div()
            .id("window-drag-region")
            .debug_selector(|| "window-drag-region".to_string())
            .h(px(BAR_HEIGHT))
            .min_w(px(28.))
            .flex_1();
        let drag = if layout.drag {
            let drag = match platform {
                Platform::Windows => drag.window_control_area(WindowControlArea::Drag),
                Platform::MacOs => drag
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        start_window_move(window);
                    })
                    .on_click(|event, window, _| {
                        if event.click_count() == 2 {
                            window.titlebar_double_click();
                        }
                    }),
                Platform::Linux => drag
                    .on_mouse_down(MouseButton::Left, |_, window, _| {
                        start_window_move(window);
                    })
                    .on_click(|event, window, _| {
                        if event.click_count() == 2 {
                            window.zoom_window();
                        }
                    }),
            };
            // The blank title-bar drag space must stay above the transfer
            // panel's full-window backdrop and other in-app masks so dragging
            // there never dismisses or activates them. Deferring the same drag
            // element at the highest priority lifts its paint and hit-testing
            // without changing its flex layout.
            deferred(drag.occlude())
                .with_priority(usize::MAX)
                .into_any_element()
        } else {
            drag.into_any_element()
        };

        let mut right = div()
            .h(px(BAR_HEIGHT))
            .flex()
            .flex_shrink_0()
            .items_center();
        if let Some(tools) = tools {
            right = right.child(div().flex().items_center().pr(px(4.0)).child(tools));
        }
        if layout.show_buttons {
            right = right.child(buttons::controls(
                theme,
                window.is_maximized(),
                layout.native_buttons,
                on_action,
                &control_labels.unwrap_or_default(),
            ));
        }

        div()
            .w_full()
            .h(px(BAR_HEIGHT))
            .flex()
            .items_center()
            .bg(hsla(theme.colors.titlebar, background_alpha))
            .child(left)
            .child(drag)
            .child(right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ChromeLayout {
    pub traffic_light_inset: f32,
    pub show_title: bool,
    pub show_buttons: bool,
    pub native_buttons: bool,
    pub drag: bool,
}

/// The bar's parts for a platform. macOS fullscreen hides the traffic lights,
/// so its reserve is only taken while the window is not fullscreen.
pub(crate) fn layout(
    platform: Platform,
    server_decorations: bool,
    fullscreen: bool,
) -> ChromeLayout {
    match platform {
        Platform::MacOs => ChromeLayout {
            traffic_light_inset: if fullscreen { 0.0 } else { TRAFFIC_LIGHT_INSET },
            show_title: false,
            show_buttons: false,
            native_buttons: false,
            drag: true,
        },
        Platform::Windows => ChromeLayout {
            traffic_light_inset: 0.0,
            show_title: true,
            show_buttons: true,
            native_buttons: true,
            drag: true,
        },
        Platform::Linux if server_decorations => ChromeLayout {
            traffic_light_inset: 0.0,
            show_title: false,
            show_buttons: false,
            native_buttons: false,
            drag: false,
        },
        Platform::Linux => ChromeLayout {
            traffic_light_inset: 0.0,
            show_title: true,
            show_buttons: true,
            native_buttons: false,
            drag: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{TRAFFIC_LIGHT_INSET, TitleBar, layout};
    use crate::app_window::Platform;
    use crate::app_window::chrome::BAR_HEIGHT;
    use tterm_ui::tokens::palette::DARK;

    #[test]
    fn the_bar_is_opaque_until_a_translucent_alpha_is_set() {
        assert_eq!(TitleBar::new("title", DARK).background_alpha, 1.0);
        assert_eq!(
            TitleBar::new("title", DARK)
                .background_alpha(0.75)
                .background_alpha,
            0.75
        );
        assert_eq!(
            TitleBar::new("title", DARK)
                .background_alpha(-0.5)
                .background_alpha,
            0.0
        );
        assert_eq!(
            TitleBar::new("title", DARK)
                .background_alpha(1.5)
                .background_alpha,
            1.0
        );
    }

    #[test]
    fn macos_reserves_the_traffic_lights_without_app_buttons() {
        let chrome = layout(Platform::MacOs, false, false);
        assert_eq!(chrome.traffic_light_inset, TRAFFIC_LIGHT_INSET);
        assert!(!chrome.show_title);
        assert!(!chrome.show_buttons);
        assert!(chrome.drag);
    }

    #[test]
    fn macos_fullscreen_drops_the_traffic_light_inset() {
        let chrome = layout(Platform::MacOs, false, true);
        assert_eq!(chrome.traffic_light_inset, 0.0);
        assert!(!chrome.show_title);
        assert!(!chrome.show_buttons);
        assert!(chrome.drag);
    }

    #[test]
    fn windows_shows_native_hit_test_buttons() {
        let chrome = layout(Platform::Windows, false, false);
        assert_eq!(chrome.traffic_light_inset, 0.0);
        assert!(chrome.show_title);
        assert!(chrome.show_buttons);
        assert!(chrome.native_buttons);
        assert!(chrome.drag);
    }

    #[test]
    fn linux_client_decorations_draw_app_buttons() {
        let chrome = layout(Platform::Linux, false, false);
        assert!(chrome.show_title);
        assert!(chrome.show_buttons);
        assert!(!chrome.native_buttons);
        assert!(chrome.drag);
    }

    #[test]
    fn linux_server_decorations_do_not_duplicate_the_title() {
        let chrome = layout(Platform::Linux, true, false);
        assert!(!chrome.show_title);
        assert!(!chrome.show_buttons);
        assert!(!chrome.drag);
    }

    #[test]
    fn the_bar_height_matches_the_stylesheet() {
        assert_eq!(BAR_HEIGHT, 36.0);
    }
}
