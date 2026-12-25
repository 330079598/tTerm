//! UI-side settings normalization without changing the config file reader.

use super::AppConfig;
use super::limits::TERMINAL_LINE_HEIGHT_RANGE;
use crate::workspace::tab_settings::TabSettings;
use tterm_terminal::theme::js::js_round;

mod fields;
mod scalars;
#[cfg(test)]
mod tests;

/// Normalizes a partial UI configuration without reading or writing the settings file.
/// Unknown top-level fields are retained separately by the local save path.
pub fn normalize_config(input: &serde_json::Value) -> serde_json::Result<AppConfig> {
    let mut config = AppConfig::default();
    fields::passthrough(&mut config, input);
    scalars::flags(&mut config, input);
    scalars::choices(&mut config, input);
    scalars::numbers(&mut config, input);
    fields::collections(&mut config, input)?;
    apply_tab_settings(
        &mut config,
        crate::workspace::tab_settings::normalize_tab_settings(input),
    )?;
    Ok(config)
}

/// Normalizes the config a strict reader accepted, as the Tauri client does.
///
/// The Tauri client receives an [`AppConfig`] from `load_config` and runs the
/// frontend's `normalizeConfig` before any view reads it. Native startup uses
/// this entry so the same file produces the same choices in both clients. The
/// strict reader still decides whether the file is readable; a damaged file is
/// not repaired here.
pub fn normalize_loaded_config(config: &AppConfig) -> serde_json::Result<AppConfig> {
    normalize_config(&serde_json::to_value(config)?)
}

/// Rounds UI scale to the nearest ten percent within the supported range.
pub fn normalize_ui_scale_percent(value: Option<f64>) -> u16 {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return 100;
    };
    (js_round(value / 10.0) * 10.0).clamp(80.0, 200.0) as u16
}

/// Rounds the line height to two decimals as in the settings form.
pub fn normalize_terminal_line_height(value: Option<f64>) -> f64 {
    let Some(value) = value.filter(|value| value.is_finite()) else {
        return 1.0;
    };
    (js_round(value * 100.0) / 100.0).clamp(
        *TERMINAL_LINE_HEIGHT_RANGE.start(),
        *TERMINAL_LINE_HEIGHT_RANGE.end(),
    )
}

/// Copies normalized tab settings into their persisted representation, leaving
/// unrelated settings and the destination on conversion failure untouched.
pub fn apply_tab_settings(config: &mut AppConfig, settings: TabSettings) -> serde_json::Result<()> {
    let icons = serde_json::from_value(serde_json::to_value(settings.tab_icons)?)?;
    let indicator = serde_json::from_value(serde_json::to_value(settings.tab_agent_indicator)?)?;
    let panes = serde_json::from_value(serde_json::to_value(settings.panes)?)?;
    config.tab_icons = icons;
    config.tab_agent_indicator = indicator;
    config.panes = panes;
    config.tab_width_mode = settings.tab_width_mode;
    config.tab_standard_width = settings.tab_standard_width;
    config.tab_hover_tooltip = settings.tab_hover_tooltip;
    config.tab_active_indicator = settings.tab_active_indicator;
    config.tab_style = settings.tab_style;
    Ok(())
}
