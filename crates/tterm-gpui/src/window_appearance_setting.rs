//! The Interface and Window groups of the Appearance settings page.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the section keeps no Save button and no draft: the scale slider, the
//! window style and the blur controls each write one [`WindowAppearanceEdit`].
//! The configuration snapshot changes only after the strict config file
//! accepted the edit, so a refused write leaves the saved values alone and
//! shows the writer's message.
//!
//! The Window group is shown only where the window system can blur the window
//! behind it. macOS adds the blur radius, Windows the acrylic-or-mica material,
//! and Linux hides the group because its compositor decides, matching
//! `isWindowBlurSupported()` in `src/lib/uiPlatform.ts`.

use std::ops::RangeInclusive;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::{WINDOW_BLUR_RADIUS_RANGE, WINDOW_OPACITY_PERCENT_RANGE};
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::app_window::Platform;
use crate::config_state::ConfigState;
use crate::locale::Locale;

mod view;

#[cfg(test)]
mod tests;

/// The Interface group, its scale and style rows, and its two controls.
pub(crate) const INTERFACE_SECTION_ID: &str = "settings-appearance-interface";
pub(crate) const UI_SCALE_ROW_ID: &str = "settings-appearance-ui-scale";
pub(crate) const UI_SCALE_SLIDER_ID: &str = "settings-appearance-ui-scale-slider";
pub(crate) const UI_SCALE_RESET_ID: &str = "settings-appearance-ui-scale-reset";
pub(crate) const UI_STYLE_ROW_ID: &str = "settings-appearance-ui-style";
pub(crate) const UI_STYLE_CLASSIC_ID: &str = "settings-appearance-ui-style-classic";
pub(crate) const UI_STYLE_ISLANDS_ID: &str = "settings-appearance-ui-style-islands";
/// The Window group and its blur, material, radius and opacity controls.
pub(crate) const WINDOW_SECTION_ID: &str = "settings-appearance-window";
pub(crate) const WINDOW_BLUR_ROW_ID: &str = "settings-appearance-window-blur";
pub(crate) const WINDOW_BLUR_SWITCH_ID: &str = "settings-appearance-window-blur-switch";
pub(crate) const WINDOW_BLUR_MATERIAL_ROW_ID: &str = "settings-appearance-window-blur-material";
pub(crate) const WINDOW_BLUR_MATERIAL_ACRYLIC_ID: &str =
    "settings-appearance-window-blur-material-acrylic";
pub(crate) const WINDOW_BLUR_MATERIAL_MICA_ID: &str =
    "settings-appearance-window-blur-material-mica";
pub(crate) const WINDOW_BLUR_RADIUS_ROW_ID: &str = "settings-appearance-window-blur-radius";
pub(crate) const WINDOW_BLUR_RADIUS_SLIDER_ID: &str =
    "settings-appearance-window-blur-radius-slider";
pub(crate) const WINDOW_OPACITY_ROW_ID: &str = "settings-appearance-window-opacity";
pub(crate) const WINDOW_OPACITY_SLIDER_ID: &str = "settings-appearance-window-opacity-slider";
/// The banner that shows a refused write above the groups.
pub(crate) const ERROR_ID: &str = "settings-window-appearance-error";

/// The stored window style that floats each pane as a rounded card.
const ISLANDS_STYLE: &str = "islands";
/// The stored style that draws the panes edge to edge.
const CLASSIC_STYLE: &str = "classic";
/// The Windows backdrop that tints the window with the desktop wallpaper.
const MICA_MATERIAL: &str = "mica";
/// The Windows backdrop that blurs what is behind the window.
const ACRYLIC_MATERIAL: &str = "acrylic";

/// The interface scale range and step of the reference page's range input.
const UI_SCALE_MIN: i32 = 80;
const UI_SCALE_MAX: i32 = 200;
const UI_SCALE_STEP: i32 = 10;
/// The scale the Reset button returns to.
const UI_SCALE_RESET: u16 = 100;

/// The saved choices the section renders, read once per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowAppearanceValues {
    /// The interface text scale in percent.
    ui_scale_percent: u16,
    /// `"classic"`, or `"islands"` for each pane floating as a rounded card.
    ui_style: String,
    /// Whether what is behind the window is blurred.
    window_blur: bool,
    /// The Windows backdrop: `"acrylic"` or `"mica"`.
    window_blur_material: String,
    /// The blur radius in points.
    window_blur_radius: u8,
    /// The opacity of the theme tint over the blur in percent.
    window_opacity_percent: u8,
}

impl From<&AppConfig> for WindowAppearanceValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            ui_scale_percent: config.ui_scale_percent,
            ui_style: config.ui_style.clone(),
            window_blur: config.window_blur,
            window_blur_material: config.window_blur_material.clone(),
            window_blur_radius: config.window_blur_radius,
            window_opacity_percent: config.window_opacity_percent,
        }
    }
}

/// A slider value limited to `range`, with `fallback` for a value that cannot
/// be represented as a byte.
fn stepped_value(value: i32, range: RangeInclusive<u8>, fallback: u8) -> u8 {
    let clamped = value.clamp(i32::from(*range.start()), i32::from(*range.end()));
    u8::try_from(clamped).unwrap_or(fallback)
}

/// The Interface and Window preferences of the Appearance page.
pub(crate) struct WindowAppearanceSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    platform: Platform,
    saving: bool,
    error: Option<String>,
}

impl WindowAppearanceSetting {
    /// Creates the section over the shared configuration and locale.
    ///
    /// Both entities are observed, so a change another surface wrote — a new
    /// scale from the window's own commands, a language switch — repaints the
    /// controls without the section keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |_, _, cx| cx.notify()).detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            config,
            locale,
            theme,
            platform: Platform::current(),
            saving: false,
            error: None,
        }
    }

    /// Replaces the interface palette without touching a write in flight.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Saves the interface scale the slider reports.
    fn set_ui_scale(&mut self, percent: i32, cx: &mut Context<Self>) {
        let percent =
            u16::try_from(percent.clamp(UI_SCALE_MIN, UI_SCALE_MAX)).unwrap_or(UI_SCALE_RESET);
        if self.values(cx).ui_scale_percent == percent {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                ui_scale_percent: Some(percent),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the window style the user chose.
    fn set_ui_style(&mut self, style: &'static str, cx: &mut Context<Self>) {
        if self.values(cx).ui_style == style {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                ui_style: Some(style.to_string()),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves whether the window blurs what is behind it.
    fn set_window_blur(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.values(cx).window_blur == enabled {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                window_blur: Some(enabled),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the Windows backdrop the user chose.
    fn set_window_blur_material(&mut self, material: &'static str, cx: &mut Context<Self>) {
        if self.values(cx).window_blur_material == material {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                window_blur_material: Some(material.to_string()),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the blur radius the slider reports.
    fn set_window_blur_radius(&mut self, radius: i32, cx: &mut Context<Self>) {
        let saved = self.values(cx).window_blur_radius;
        let radius = stepped_value(radius, WINDOW_BLUR_RADIUS_RANGE, saved);
        if saved == radius {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                window_blur_radius: Some(radius),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the opacity the slider reports.
    fn set_window_opacity(&mut self, percent: i32, cx: &mut Context<Self>) {
        let saved = self.values(cx).window_opacity_percent;
        let percent = stepped_value(percent, WINDOW_OPACITY_PERCENT_RANGE, saved);
        if saved == percent {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                window_opacity_percent: Some(percent),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Queues one edit and shows its result, then enables the controls again.
    fn save(&mut self, edit: WindowAppearanceEdit, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_window_appearance(edit, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| this.finish_save(result, cx));
        })
        .detach();
    }

    fn finish_save(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        self.saving = false;
        match result {
            Ok(()) => self.error = None,
            Err(message) => self.error = Some(message),
        }
        cx.notify();
    }

    fn values(&self, cx: &App) -> WindowAppearanceValues {
        WindowAppearanceValues::from(self.config.read(cx).config())
    }

    /// The interface scale every label of the section follows.
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a window appearance label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Test access to the platform the section shows and to a pending write.
#[cfg(test)]
impl WindowAppearanceSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Picks the platform whose blur controls the section draws.
    pub(crate) fn set_platform(&mut self, platform: Platform, cx: &mut Context<Self>) {
        if self.platform == platform {
            return;
        }
        self.platform = platform;
        cx.notify();
    }
}
