//! The effective interface theme and the terminal palette.
//!
//! The Tauri client follows the system when `theme_follow_system` is on,
//! otherwise it shows `theme`; an empty or unknown id falls back to `default`
//! (`ThemeContext` and `resolveThemeCache`). A saved id names a preset
//! override, a custom theme, one of the six built-in themes or a theme in the
//! bundled library, which the shared core catalog loads once for the whole
//! process. The interface colors of a preset come from the generated
//! `tterm-ui` tokens, while a library theme uses the colors the shared catalog
//! derives once and a custom theme uses the colors the editor saved; the ANSI
//! colors always come from the shared core theme values, so the two palettes
//! stay separate.

use gpui_kit::Rgba;
use tterm_core::config::AppConfig;
use tterm_core::theme::catalog::load_theme_catalog;
use tterm_core::theme::custom::merge_preset_theme_with_override;
use tterm_core::theme::definitions::{get_preset_theme, resolve_theme_definition};
use tterm_core::theme::derivation::is_dark_palette;
use tterm_core::theme::types::Theme as ThemeDefinition;
use tterm_core::theme::types::{CatalogTheme, CustomTheme, PresetTheme};
use tterm_core::workspace::tab::Tab;
use tterm_terminal::palette::TerminalPalette;
use tterm_terminal::theme::{PaletteText, ThemeColors, parse_hsl};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::{Colors, DARK, FOREST, LIGHT, OCEAN, SUNSET, UBUNTU};
use tterm_ui::tokens::theme::Theme;

/// The built-in theme Tauri uses when a saved id is missing or unknown.
pub const DEFAULT_THEME_ID: &str = "default";

/// The selector id a custom theme's interface palette carries.
///
/// A custom theme's own id is not a selector the stylesheet declares, so the
/// `tterm-ui` theme uses this fixed id and carries the saved colors and
/// darkness instead.
pub const CUSTOM_UI_THEME_ID: &str = "custom";

/// A resolved theme: interface colors for the window and ANSI colors for its
/// terminals.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedTheme {
    /// The resolved theme id, as the configuration names it rather than an
    /// alias. A preset override keeps the preset id; a custom theme keeps the
    /// id the editor saved.
    pub id: String,
    /// The interface palette. It carries either a preset selector, a library
    /// id or [`CUSTOM_UI_THEME_ID`], and its own darkness.
    pub ui: Theme,
    /// The terminal palette from the shared core definitions.
    pub terminal: PaletteText,
}

impl Default for ResolvedTheme {
    fn default() -> Self {
        resolve(&AppConfig::default(), &[], true)
    }
}

/// The dark built-in theme, for callers without a saved configuration such as
/// headless captures and focused tests.
pub fn default_theme() -> ResolvedTheme {
    ResolvedTheme::default()
}

impl ResolvedTheme {
    /// The opaque interface background, painted behind the title bar and the
    /// workspace. The terminal views paint their own background from the
    /// ANSI palette.
    pub fn background(&self) -> Rgba {
        hsla(self.ui.colors.background, 1.0).to_rgb()
    }

    /// The terminal palette for the effective application theme.
    pub fn terminal_palette(&self) -> TerminalPalette {
        self.terminal.to_terminal_palette()
    }

    /// The palette for a tab. A connection theme wins when it names a custom
    /// theme, a preset override, a built-in or bundled library theme; an
    /// unknown value falls back to the application theme, as the Tauri client
    /// does for a connection whose theme no longer exists.
    pub fn terminal_palette_for(
        &self,
        theme_id: Option<&str>,
        custom_themes: &[CustomTheme],
    ) -> TerminalPalette {
        theme_id
            .and_then(|theme_id| theme_palette(theme_id, custom_themes))
            .unwrap_or_else(|| self.terminal_palette())
    }

    /// The palette for a saved tab, including the theme of the connection it
    /// was opened from.
    pub fn palette_for_tab(&self, tab: &Tab, custom_themes: &[CustomTheme]) -> TerminalPalette {
        self.terminal_palette_for(
            tab.connection
                .as_ref()
                .and_then(|connection| connection.terminal_theme.as_deref()),
            custom_themes,
        )
    }

    /// The palette a terminal view paints with for the saved window blur.
    ///
    /// With blur off, the view keeps its opaque background. With blur on and
    /// the cell background switch off, the view background turns transparent
    /// so the frame's theme tint shows through, matching Tauri's `#rrggbb00`.
    /// With both on, the view paints the background at the saved opacity so
    /// the frame adds no second layer. The RGB channels stay the theme's
    /// because cells that clear to the default background should still see
    /// that color rather than black.
    pub fn view_palette(
        palette: &TerminalPalette,
        window_blur: bool,
        window_blur_cells: bool,
        opacity_percent: u8,
    ) -> TerminalPalette {
        let mut palette = palette.clone();
        let alpha = crate::app_window::chrome::shell::cell_background_alpha(
            window_blur,
            window_blur_cells,
            opacity_percent,
        );
        if alpha != 255 {
            palette.background = palette.background.with_alpha(alpha);
        }
        palette
    }
}

/// Resolves the theme the Tauri client would show for `config`.
///
/// `custom_themes` holds the saved custom themes and preset overrides; an id
/// that names one wins over the unmodified preset or library entry.
/// `system_dark` is the window's current appearance. It only matters when the
/// saved configuration follows the system.
pub fn resolve(
    config: &AppConfig,
    custom_themes: &[CustomTheme],
    system_dark: bool,
) -> ResolvedTheme {
    let configured = if config.theme_follow_system {
        if system_dark {
            &config.theme_dark
        } else {
            &config.theme_light
        }
    } else {
        &config.theme
    };
    let configured = if configured.is_empty() {
        DEFAULT_THEME_ID
    } else {
        configured.as_str()
    };
    resolve_theme(configured, custom_themes).unwrap_or_else(|| default_resolved(custom_themes))
}

/// Resolves a theme id against the saved themes, the presets and the bundled
/// library, without consulting the follow-system slots.
///
/// The settings page uses this for a transient preview: the id is shown while
/// the user browses and is never written by this call.
pub fn resolve_theme_id(theme_id: &str, custom_themes: &[CustomTheme]) -> Option<ResolvedTheme> {
    resolve_theme(theme_id, custom_themes)
}

/// The built-in id behind a saved value. `dark` is an alias used by the
/// generated UI tokens for the default theme; Tauri also resolves it to the
/// default by falling back.
fn preset_id(theme_id: &str) -> Option<&'static str> {
    match theme_id {
        "default" | "dark" => Some("default"),
        "light" => Some("light"),
        "ocean" => Some("ocean"),
        "forest" => Some("forest"),
        "sunset" => Some("sunset"),
        "ubuntu" => Some("ubuntu"),
        _ => None,
    }
}

/// The interface palette for a built-in preset id.
///
/// The settings page previews every preset while the window keeps the theme
/// it started with, so a card needs the palette of a theme it is not showing.
/// A saved override replaces the preview colors without changing the id.
pub fn preset_ui_theme(id: &str, custom_themes: &[CustomTheme]) -> Theme {
    resolve_theme_id(id, custom_themes).map_or_else(
        || ui_theme(preset_id(id).unwrap_or(DEFAULT_THEME_ID)),
        |resolved| resolved.ui,
    )
}

fn ui_theme(id: &str) -> Theme {
    match id {
        "light" => LIGHT,
        "ocean" => OCEAN,
        "forest" => FOREST,
        "sunset" => SUNSET,
        "ubuntu" => UBUNTU,
        _ => DARK,
    }
}

/// Resolves an id against the saved custom themes and preset overrides, then
/// the six presets (and the `dark` alias), then the bundled library. A library
/// id is used exactly as saved.
fn resolve_theme(theme_id: &str, custom_themes: &[CustomTheme]) -> Option<ResolvedTheme> {
    if custom_themes.iter().any(|theme| theme.id == theme_id) {
        return match resolve_theme_definition(theme_id, custom_themes) {
            ThemeDefinition::Custom(theme) => Some(from_custom(theme_id, &theme)),
            // The lookup above found a saved theme, so `resolve_theme_definition`
            // can only return it; an unmodified preset would be a defect there.
            ThemeDefinition::Preset(_) | ThemeDefinition::Catalog(_) => None,
        };
    }
    if let Some(preset) = preset_id(theme_id).and_then(get_preset_theme) {
        return Some(from_preset(preset));
    }
    load_theme_catalog()
        .ok()?
        .iter()
        .find(|theme| theme.id == theme_id)
        .map(from_catalog)
}

/// Builds a saved theme. A preset override keeps the preset selector so the
/// stylesheet treats it as that theme, while its colors and darkness come from
/// the override; a custom theme carries its own id and the custom selector.
fn from_custom(theme_id: &str, custom: &CustomTheme) -> ResolvedTheme {
    match preset_id(theme_id).and_then(get_preset_theme) {
        Some(preset) => {
            let merged = merge_preset_theme_with_override(preset, Some(custom));
            ResolvedTheme {
                id: merged.id,
                ui: Theme::library(
                    preset.id.as_str(),
                    ui_colors(&merged.colors),
                    is_dark_palette(&merged.terminal),
                ),
                terminal: merged.terminal,
            }
        }
        None => ResolvedTheme {
            id: custom.id.clone(),
            ui: Theme::library(
                CUSTOM_UI_THEME_ID,
                ui_colors(&custom.colors),
                is_dark_palette(&custom.terminal),
            ),
            terminal: custom.terminal.clone(),
        },
    }
}

fn from_preset(preset: &'static PresetTheme) -> ResolvedTheme {
    let id = preset.id.as_str();
    ResolvedTheme {
        id: id.to_string(),
        ui: ui_theme(id),
        terminal: preset.terminal.clone(),
    }
}

fn from_catalog(theme: &'static CatalogTheme) -> ResolvedTheme {
    let id = theme.id.as_str();
    ResolvedTheme {
        id: id.to_string(),
        ui: Theme::library(id, ui_colors(theme.colors()), theme.is_dark()),
        terminal: theme.terminal().clone(),
    }
}

/// The fallback for an empty or unknown id. The default preset is part of the
/// shared definitions; the empty palette only covers a broken preset table.
fn default_resolved(custom_themes: &[CustomTheme]) -> ResolvedTheme {
    // An override of the default theme still applies when another id falls
    // back to it, matching the Tauri client's `resolveThemeCache` fallback.
    if custom_themes
        .iter()
        .any(|theme| theme.id == DEFAULT_THEME_ID)
        && let Some(resolved) = resolve_theme(DEFAULT_THEME_ID, custom_themes)
    {
        return resolved;
    }
    get_preset_theme(DEFAULT_THEME_ID).map_or_else(
        || ResolvedTheme {
            id: DEFAULT_THEME_ID.to_string(),
            ui: DARK,
            terminal: PaletteText::default(),
        },
        from_preset,
    )
}

/// The ANSI palette of a saved theme, a preset or a library theme, or `None`
/// for an unknown id.
fn theme_palette(theme_id: &str, custom_themes: &[CustomTheme]) -> Option<TerminalPalette> {
    if let Some(custom) = custom_themes.iter().find(|theme| theme.id == theme_id) {
        return Some(custom.terminal.to_terminal_palette());
    }
    if let Some(preset) = preset_id(theme_id).and_then(get_preset_theme) {
        return Some(preset.terminal.to_terminal_palette());
    }
    load_theme_catalog()
        .ok()?
        .iter()
        .find(|theme| theme.id == theme_id)
        .map(|theme| theme.terminal().to_terminal_palette())
}

/// Converts the saved interface colors of a custom theme, or the derived
/// colors of a library theme, to the shared interface tokens.
fn ui_colors(colors: &ThemeColors) -> Colors {
    Colors {
        background: ui_hsl(&colors.background),
        foreground: ui_hsl(&colors.foreground),
        card: ui_hsl(&colors.card),
        card_foreground: ui_hsl(&colors.card_foreground),
        popover: ui_hsl(&colors.popover),
        popover_foreground: ui_hsl(&colors.popover_foreground),
        primary: ui_hsl(&colors.primary),
        primary_foreground: ui_hsl(&colors.primary_foreground),
        secondary: ui_hsl(&colors.secondary),
        secondary_foreground: ui_hsl(&colors.secondary_foreground),
        muted: ui_hsl(&colors.muted),
        muted_foreground: ui_hsl(&colors.muted_foreground),
        accent: ui_hsl(&colors.accent),
        accent_foreground: ui_hsl(&colors.accent_foreground),
        destructive: ui_hsl(&colors.destructive),
        destructive_foreground: ui_hsl(&colors.destructive_foreground),
        success: ui_hsl(&colors.success),
        success_foreground: ui_hsl(&colors.success_foreground),
        warning: ui_hsl(&colors.warning),
        warning_foreground: ui_hsl(&colors.warning_foreground),
        border: ui_hsl(&colors.border),
        input: ui_hsl(&colors.input),
        ring: ui_hsl(&colors.ring),
        tab_background: ui_hsl(&colors.tab_background),
        tab_active: ui_hsl(&colors.tab_active),
        tab_active_border: ui_hsl(&colors.tab_active_border),
        tab_hover: ui_hsl(&colors.tab_hover),
        titlebar: ui_hsl(&colors.titlebar),
    }
}

/// One HSL token in the token layer's own precision.
fn ui_hsl(value: &str) -> Hsl {
    parse_hsl(value).map_or(Hsl::new(0.0, 0.0, 0.0), |color| {
        Hsl::new(color.h as f32, color.s as f32, color.l as f32)
    })
}

#[cfg(test)]
mod tests;
