//! Persists a Window Appearance and Pane Appearance edit without replacing
//! other settings with a snapshot the page loaded earlier.
//!
//! Each save starts from the latest `config.json` while holding the shared
//! edit lock and changes only the fields the edit sets, so a setting another
//! client changed just before it, and a key this version does not know, survive
//! the save. The nested `panes` object is merged field by field for the same
//! reason: showing the pane grips again keeps the saved layouts and the
//! dimming beside them. A damaged file is never overwritten with defaults.

use std::{fs, io::ErrorKind, path::Path};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};

use super::AppConfig;
use super::app_config_normalize::normalize_ui_scale_percent;
use super::atomic::atomic_write;
use super::limits::{UI_ISLAND_GAP_RANGE, WINDOW_BLUR_RADIUS_RANGE, WINDOW_OPACITY_PERCENT_RANGE};
use super::panes::PaneLayoutTemplate;
use super::panes_file::canonical_pane_templates;
use super::paths::ensure_config_dir;

/// The deepest dimming a pane without the keyboard takes, in percent, the same
/// choice `src/lib/tabSettings.ts` offers.
const PANE_DIM_INACTIVE_PERCENT_MAX: u8 = 60;

/// One top-level config file field, kept as raw JSON so a value this version
/// does not own is written back byte for byte.
type Fields = IndexMap<String, Box<RawValue>>;

/// The fields of the nested `panes` object, kept as raw JSON so the saved
/// layouts and any future key survive an edit of how the panes look.
type PaneFields = IndexMap<String, Box<RawValue>>;

/// The fields the Window Appearance and Pane Appearance settings edit, with
/// `None` for a field the edit leaves as the file already has it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowAppearanceEdit {
    /// The interface scale in percent, rounded to the nearest ten within
    /// 80..=200.
    pub ui_scale_percent: Option<u16>,
    /// `"classic"`, or `"islands"` for each pane floating as a rounded card.
    pub ui_style: Option<String>,
    /// The space around and between floating panes in the Islands layout, in
    /// pixels, clamped into [`UI_ISLAND_GAP_RANGE`].
    pub ui_island_gap: Option<u8>,
    /// Whether what is behind the window is blurred.
    pub window_blur: Option<bool>,
    /// The Windows backdrop: `"acrylic"` blurs, `"mica"` tints with the
    /// wallpaper.
    pub window_blur_material: Option<String>,
    /// The blur radius in points, clamped into [`WINDOW_BLUR_RADIUS_RANGE`].
    pub window_blur_radius: Option<u8>,
    /// The opacity of the theme tint over the blur in percent, clamped into
    /// [`WINDOW_OPACITY_PERCENT_RANGE`].
    pub window_opacity_percent: Option<u8>,
    /// Whether explicit cell backgrounds painted by TUI programs follow the
    /// window opacity when blur is enabled.
    pub window_blur_cells: Option<bool>,
    /// Whether each pane of a split tab shows a header naming it.
    pub pane_show_headers: Option<bool>,
    /// How much the panes without the keyboard fade, in percent, clamped into
    /// `0..=PANE_DIM_INACTIVE_PERCENT_MAX`; 0 leaves them be.
    pub pane_dim_inactive_percent: Option<u8>,
    /// The saved split layouts, canonicalized before they are stored; an empty
    /// list deletes them all.
    pub pane_templates: Option<Vec<PaneLayoutTemplate>>,
}

/// The edit's choices that must pass validation before any field is applied,
/// already normalized to what the file stores.
#[derive(Debug, Default)]
struct ValidatedChoices {
    /// The stored UI style, `"classic"` or `"islands"`.
    ui_style: Option<&'static str>,
    /// The stored Windows backdrop, `"acrylic"` or `"mica"`.
    window_blur_material: Option<&'static str>,
    /// The layouts with their split shapes rewritten in the shared form.
    pane_templates: Option<Vec<PaneLayoutTemplate>>,
}

impl WindowAppearanceEdit {
    /// Whether this edit sets no field at all.
    pub fn is_empty(&self) -> bool {
        self.ui_scale_percent.is_none()
            && self.ui_style.is_none()
            && self.ui_island_gap.is_none()
            && self.window_blur.is_none()
            && self.window_blur_material.is_none()
            && self.window_blur_radius.is_none()
            && self.window_opacity_percent.is_none()
            && self.window_blur_cells.is_none()
            && self.pane_show_headers.is_none()
            && self.pane_dim_inactive_percent.is_none()
            && self.pane_templates.is_none()
    }

    /// Applies every field this edit sets to `config`, normalizing each choice.
    ///
    /// Every fallible field is validated before any field is applied, so a
    /// refused style, backdrop or layout cannot leave a half-applied edit.
    pub fn apply_to_config(&self, config: &mut AppConfig) -> Result<(), String> {
        let choices = self.validate()?;
        if let Some(percent) = self.ui_scale_percent {
            config.ui_scale_percent = normalize_scale_percent(percent);
        }
        if let Some(style) = choices.ui_style {
            config.ui_style = style.to_owned();
        }
        if let Some(gap) = self.ui_island_gap {
            config.ui_island_gap = clamp_ui_island_gap(gap);
        }
        if let Some(blur) = self.window_blur {
            config.window_blur = blur;
        }
        if let Some(material) = choices.window_blur_material {
            config.window_blur_material = material.to_owned();
        }
        if let Some(radius) = self.window_blur_radius {
            config.window_blur_radius = clamp_window_blur_radius(radius);
        }
        if let Some(opacity) = self.window_opacity_percent {
            config.window_opacity_percent = clamp_window_opacity_percent(opacity);
        }
        if let Some(blur_cells) = self.window_blur_cells {
            config.window_blur_cells = blur_cells;
        }
        if let Some(show_headers) = self.pane_show_headers {
            config.panes.show_headers = show_headers;
        }
        if let Some(dim) = self.pane_dim_inactive_percent {
            config.panes.dim_inactive_percent = clamp_pane_dim_inactive_percent(dim);
        }
        if let Some(templates) = choices.pane_templates {
            config.panes.templates = templates;
        }
        Ok(())
    }

    /// Normalizes and checks the choices that can be refused, before any field
    /// is written anywhere.
    fn validate(&self) -> Result<ValidatedChoices, String> {
        Ok(ValidatedChoices {
            ui_style: self
                .ui_style
                .as_deref()
                .map(normalize_ui_style)
                .transpose()?,
            window_blur_material: self
                .window_blur_material
                .as_deref()
                .map(normalize_window_blur_material)
                .transpose()?,
            pane_templates: self
                .pane_templates
                .as_deref()
                .map(canonical_pane_templates)
                .transpose()?,
        })
    }

    /// Replaces the fields this edit sets in an already parsed config file,
    /// leaving every other field, top-level or nested, as the file has it.
    fn write_fields(&self, fields: &mut Fields) -> Result<(), String> {
        let choices = self.validate()?;
        if let Some(percent) = self.ui_scale_percent {
            insert(
                fields,
                "ui_scale_percent",
                &normalize_scale_percent(percent),
            )?;
        }
        if let Some(style) = choices.ui_style {
            insert(fields, "ui_style", style)?;
        }
        if let Some(gap) = self.ui_island_gap {
            insert(fields, "ui_island_gap", &clamp_ui_island_gap(gap))?;
        }
        if let Some(blur) = self.window_blur {
            insert(fields, "window_blur", &blur)?;
        }
        if let Some(material) = choices.window_blur_material {
            insert(fields, "window_blur_material", material)?;
        }
        if let Some(radius) = self.window_blur_radius {
            insert(
                fields,
                "window_blur_radius",
                &clamp_window_blur_radius(radius),
            )?;
        }
        if let Some(opacity) = self.window_opacity_percent {
            insert(
                fields,
                "window_opacity_percent",
                &clamp_window_opacity_percent(opacity),
            )?;
        }
        if let Some(blur_cells) = self.window_blur_cells {
            insert(fields, "window_blur_cells", &blur_cells)?;
        }
        self.write_pane_fields(fields, &choices)
    }

    /// Merges the pane fields this edit sets into `fields`' nested `panes`
    /// object, adding that object when the file has none yet.
    fn write_pane_fields(
        &self,
        fields: &mut Fields,
        choices: &ValidatedChoices,
    ) -> Result<(), String> {
        if self.pane_show_headers.is_none()
            && self.pane_dim_inactive_percent.is_none()
            && choices.pane_templates.is_none()
        {
            return Ok(());
        }
        let mut panes: PaneFields = match fields.get("panes") {
            Some(raw) => serde_json::from_str(raw.get())
                .map_err(|error| format!("The 'panes' settings are not an object: {error}"))?,
            None => PaneFields::new(),
        };
        if let Some(show_headers) = self.pane_show_headers {
            insert(&mut panes, "show_headers", &show_headers)?;
        }
        if let Some(dim) = self.pane_dim_inactive_percent {
            insert(
                &mut panes,
                "dim_inactive_percent",
                &clamp_pane_dim_inactive_percent(dim),
            )?;
        }
        if let Some(templates) = &choices.pane_templates {
            insert(&mut panes, "templates", templates)?;
        }
        insert(fields, "panes", &panes)
    }
}

/// Updates the Window Appearance and Pane Appearance settings in the shared
/// file format, or creates a complete first config.
pub fn save_window_appearance(edit: &WindowAppearanceEdit) -> Result<(), String> {
    save_at(&ensure_config_dir()?.join("config.json"), edit)
}

/// Updates the Window Appearance and Pane Appearance settings in the
/// `config.json` of `config_dir`, or creates a complete first config there.
pub fn save_window_appearance_in(
    config_dir: &Path,
    edit: &WindowAppearanceEdit,
) -> Result<(), String> {
    save_at(&config_dir.join("config.json"), edit)
}

fn save_at(path: &Path, edit: &WindowAppearanceEdit) -> Result<(), String> {
    let _edit = super::edit::lock()?;
    let previous = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let mut config = AppConfig::default();
            edit.apply_to_config(&mut config)?;
            return super::compatible_file::save_at(path, &config);
        }
        Err(error) => {
            return Err(format!(
                "Cannot read settings at '{}': {error}",
                path.display()
            ));
        }
    };
    serde_json::from_str::<AppConfig>(&previous).map_err(|error| {
        format!(
            "Repair the settings at '{}' before saving: {error}",
            path.display()
        )
    })?;
    let mut fields: Fields = serde_json::from_str(&previous)
        .map_err(|error| format!("Cannot read settings fields: {error}"))?;
    edit.write_fields(&mut fields)?;
    let bytes = serde_json::to_vec_pretty(&fields).map_err(|error| error.to_string())?;
    serde_json::from_slice::<AppConfig>(&bytes).map_err(|error| {
        format!(
            "The edited settings for '{}' are not valid: {error}",
            path.display()
        )
    })?;
    atomic_write(path, bytes)
}

/// Stores `value` as the JSON for `field`, leaving every other field as it was.
fn insert<T>(fields: &mut Fields, field: &str, value: &T) -> Result<(), String>
where
    T: Serialize + ?Sized,
{
    let raw = to_raw_value(value).map_err(|error| error.to_string())?;
    fields.insert(field.to_owned(), raw);
    Ok(())
}

/// The stored UI style for `value`, or an error naming the two choices.
fn normalize_ui_style(value: &str) -> Result<&'static str, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "classic" => Ok("classic"),
        "islands" => Ok("islands"),
        _ => Err(format!(
            "The interface style '{value}' is not 'classic' or 'islands'; choose one of them."
        )),
    }
}

/// The stored Windows backdrop for `value`, or an error naming the two choices.
fn normalize_window_blur_material(value: &str) -> Result<&'static str, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "acrylic" => Ok("acrylic"),
        "mica" => Ok("mica"),
        _ => Err(format!(
            "The window blur material '{value}' is not 'acrylic' or 'mica'; choose one of them."
        )),
    }
}

/// `percent` rounded to the nearest ten the settings page accepts.
fn normalize_scale_percent(percent: u16) -> u16 {
    normalize_ui_scale_percent(Some(f64::from(percent)))
}

/// `radius` limited to the blur radii the settings page accepts.
fn clamp_window_blur_radius(radius: u8) -> u8 {
    radius.clamp(
        *WINDOW_BLUR_RADIUS_RANGE.start(),
        *WINDOW_BLUR_RADIUS_RANGE.end(),
    )
}

/// `gap` limited to the island gaps the settings page accepts.
fn clamp_ui_island_gap(gap: u8) -> u8 {
    gap.clamp(*UI_ISLAND_GAP_RANGE.start(), *UI_ISLAND_GAP_RANGE.end())
}

/// `percent` limited to the window opacities the settings page accepts.
fn clamp_window_opacity_percent(percent: u8) -> u8 {
    percent.clamp(
        *WINDOW_OPACITY_PERCENT_RANGE.start(),
        *WINDOW_OPACITY_PERCENT_RANGE.end(),
    )
}

/// `percent` limited to the dimming the settings page offers a pane.
fn clamp_pane_dim_inactive_percent(percent: u8) -> u8 {
    percent.min(PANE_DIM_INACTIVE_PERCENT_MAX)
}

#[cfg(test)]
mod tests;
