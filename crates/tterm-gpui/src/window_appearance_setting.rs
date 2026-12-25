//! The Interface and Window groups of the Appearance settings page.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the section keeps no Save button and no draft: the scale slider, the
//! window style and the blur controls each write one [`WindowAppearanceEdit`].
//! The configuration snapshot changes only after the strict config file
//! accepted the edit, so a refused write leaves the saved values alone and
//! shows the writer's message.
//!
//! The Window group is shown on every platform that offers window blur. macOS
//! adds the blur radius, Windows the acrylic-or-mica material, and Linux shows
//! the shared blur switch and opacity so a synchronized blur can be turned off.
//!
//! Slider edits are coalesced while a write is in flight, so dragging a slider
//! previews every value at once and always lands its final value on disk.

use std::ops::RangeInclusive;

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::{
    UI_ISLAND_GAP_RANGE, WINDOW_BLUR_RADIUS_RANGE, WINDOW_OPACITY_PERCENT_RANGE,
};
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
pub(crate) const UI_ISLAND_GAP_ROW_ID: &str = "settings-appearance-ui-island-gap";
pub(crate) const UI_ISLAND_GAP_SLIDER_ID: &str = "settings-appearance-ui-island-gap-slider";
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
pub(crate) const WINDOW_BLUR_CELLS_ROW_ID: &str = "settings-appearance-window-blur-cells";
pub(crate) const WINDOW_BLUR_CELLS_SWITCH_ID: &str = "settings-appearance-window-blur-cells-switch";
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
    /// The space around and between floating panes in the Islands layout.
    ui_island_gap: u8,
    /// Whether what is behind the window is blurred.
    window_blur: bool,
    /// The Windows backdrop: `"acrylic"` or `"mica"`.
    window_blur_material: String,
    /// The blur radius in points.
    window_blur_radius: u8,
    /// The opacity of the theme tint over the blur in percent.
    window_opacity_percent: u8,
    /// Whether the views paint their own backgrounds at the saved opacity.
    window_blur_cells: bool,
}

impl From<&AppConfig> for WindowAppearanceValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            ui_scale_percent: config.ui_scale_percent,
            ui_style: config.ui_style.clone(),
            ui_island_gap: config.ui_island_gap,
            window_blur: config.window_blur,
            window_blur_material: config.window_blur_material.clone(),
            window_blur_radius: config.window_blur_radius,
            window_opacity_percent: config.window_opacity_percent,
            window_blur_cells: config.window_blur_cells,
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
    /// The edit the current write is persisting, previewed until it lands.
    in_flight: Option<WindowAppearanceEdit>,
    /// The newest coalesced edit waiting for the in-flight write to finish.
    pending: Option<WindowAppearanceEdit>,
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
            in_flight: None,
            pending: None,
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

    /// Saves the islands gap the slider reports.
    fn set_ui_island_gap(&mut self, gap: i32, cx: &mut Context<Self>) {
        let saved = self.values(cx).ui_island_gap;
        let gap = stepped_value(gap, UI_ISLAND_GAP_RANGE, saved);
        if saved == gap {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                ui_island_gap: Some(gap),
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

    /// Saves whether the views paint their own backgrounds at the saved
    /// opacity.
    fn set_window_blur_cells(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.values(cx).window_blur_cells == enabled {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                window_blur_cells: Some(enabled),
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

    /// Queues one edit, coalescing it behind the write already in flight.
    fn save(&mut self, edit: WindowAppearanceEdit, cx: &mut Context<Self>) {
        if self.saving {
            self.pending = Some(match self.pending.take() {
                Some(pending) => merge_edit(pending, edit),
                None => edit,
            });
            cx.notify();
            return;
        }
        self.start_save(edit, cx);
    }

    /// Starts one write and keeps the edit visible while it is persisted.
    fn start_save(&mut self, edit: WindowAppearanceEdit, cx: &mut Context<Self>) {
        self.saving = true;
        self.in_flight = Some(edit.clone());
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
        self.in_flight = None;
        if let Some(next) = self.pending.take() {
            self.start_save(next, cx);
            return;
        }
        self.saving = false;
        self.error = result.err();
        cx.notify();
    }

    /// The saved values overlaid with the in-flight and queued previews.
    fn values(&self, cx: &App) -> WindowAppearanceValues {
        let mut values = WindowAppearanceValues::from(self.config.read(cx).config());
        if let Some(edit) = &self.in_flight {
            apply_edit_to_values(&mut values, edit);
        }
        if let Some(edit) = &self.pending {
            apply_edit_to_values(&mut values, edit);
        }
        values
    }

    /// The interface scale every label of the section follows.
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.values(cx).ui_scale_percent)
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a window appearance label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Overlays the fields `edit` sets onto the values the controls render.
fn apply_edit_to_values(values: &mut WindowAppearanceValues, edit: &WindowAppearanceEdit) {
    if let Some(percent) = edit.ui_scale_percent {
        values.ui_scale_percent = percent;
    }
    if let Some(style) = &edit.ui_style {
        values.ui_style.clone_from(style);
    }
    if let Some(gap) = edit.ui_island_gap {
        values.ui_island_gap = gap;
    }
    if let Some(blur) = edit.window_blur {
        values.window_blur = blur;
    }
    if let Some(material) = &edit.window_blur_material {
        values.window_blur_material.clone_from(material);
    }
    if let Some(radius) = edit.window_blur_radius {
        values.window_blur_radius = radius;
    }
    if let Some(opacity) = edit.window_opacity_percent {
        values.window_opacity_percent = opacity;
    }
    if let Some(cells) = edit.window_blur_cells {
        values.window_blur_cells = cells;
    }
}

/// Coalesces `next` into `base`, keeping the latest value of every field.
fn merge_edit(mut base: WindowAppearanceEdit, next: WindowAppearanceEdit) -> WindowAppearanceEdit {
    if next.ui_scale_percent.is_some() {
        base.ui_scale_percent = next.ui_scale_percent;
    }
    if next.ui_style.is_some() {
        base.ui_style = next.ui_style;
    }
    if next.ui_island_gap.is_some() {
        base.ui_island_gap = next.ui_island_gap;
    }
    if next.window_blur.is_some() {
        base.window_blur = next.window_blur;
    }
    if next.window_blur_material.is_some() {
        base.window_blur_material = next.window_blur_material;
    }
    if next.window_blur_radius.is_some() {
        base.window_blur_radius = next.window_blur_radius;
    }
    if next.window_opacity_percent.is_some() {
        base.window_opacity_percent = next.window_opacity_percent;
    }
    if next.window_blur_cells.is_some() {
        base.window_blur_cells = next.window_blur_cells;
    }
    if next.pane_show_headers.is_some() {
        base.pane_show_headers = next.pane_show_headers;
    }
    if next.pane_dim_inactive_percent.is_some() {
        base.pane_dim_inactive_percent = next.pane_dim_inactive_percent;
    }
    if next.pane_templates.is_some() {
        base.pane_templates = next.pane_templates;
    }
    base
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
