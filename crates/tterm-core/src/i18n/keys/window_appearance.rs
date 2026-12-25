//! Catalogue keys for the Window Appearance and Pane Appearance settings:
//! the interface scale and style, the window's blur and opacity, how the
//! panes look, and the theme descriptions shown beside them.
//!
//! These keys sit in their own module because the registry in [`super`] is at
//! its size limit; the catalogue test checks both lists.

use super::super::translate::TranslationKey;

translation_keys! {
    // The interface scale and its two styles.
    INTERFACE => "settings.interface",
    INTERFACE_SCALE => "settings.interfaceScale",
    INTERFACE_SCALE_DESC => "settings.interfaceScaleDesc",
    INTERFACE_SCALE_RANGE => "settings.interfaceScaleRange",
    RESET_SCALE => "settings.resetScale",
    UI_STYLE => "settings.uiStyle",
    UI_STYLE_DESC => "settings.uiStyleDesc",
    UI_STYLE_CLASSIC => "settings.uiStyleClassic",
    UI_STYLE_ISLANDS => "settings.uiStyleIslands",
    UI_ISLAND_GAP => "settings.uiIslandGap",
    UI_ISLAND_GAP_DESC => "settings.uiIslandGapDesc",
    // The window's backdrop, blur and opacity.
    WINDOW => "settings.window",
    WINDOW_BLUR => "settings.windowBlur",
    WINDOW_BLUR_DESC => "settings.windowBlurDesc",
    WINDOW_BLUR_MATERIAL => "settings.windowBlurMaterial",
    WINDOW_BLUR_MATERIAL_DESC => "settings.windowBlurMaterialDesc",
    WINDOW_BLUR_MATERIAL_ACRYLIC => "settings.windowBlurMaterialAcrylic",
    WINDOW_BLUR_MATERIAL_MICA => "settings.windowBlurMaterialMica",
    WINDOW_BLUR_RADIUS => "settings.windowBlurRadius",
    WINDOW_BLUR_RADIUS_DESC => "settings.windowBlurRadiusDesc",
    WINDOW_OPACITY => "settings.windowOpacity",
    WINDOW_OPACITY_DESC => "settings.windowOpacityDesc",
    WINDOW_BLUR_CELLS => "settings.windowBlurCells",
    WINDOW_BLUR_CELLS_DESC => "settings.windowBlurCellsDesc",
    // How the panes of a split tab look.
    PANES => "settings.panes",
    PANES_DESC => "settings.panesDesc",
    PANE_HEADERS => "settings.paneHeaders",
    PANE_HEADERS_DESC => "settings.paneHeadersDesc",
    DIM_INACTIVE_PANES => "settings.dimInactivePanes",
    DIM_INACTIVE_PANES_DESC => "settings.dimInactivePanesDesc",
    DIM_INACTIVE_PANES_OFF => "settings.dimInactivePanesOff",
    LAYOUT_TEMPLATES_DESC => "settings.layoutTemplatesDesc",
    // The theme library's heading and the descriptions of the built-in themes.
    THEME_RECOMMENDED => "theme.workbenchRecommended",
    THEME_EXPRESSIVE => "theme.expressive",
    THEME_PRESETS => "themeEditor.presetThemes",
    THEME_SHOW_MORE => "themeEditor.showMorePresets",
    THEME_SHOW_FEWER => "themeEditor.showFewerPresets",
    THEME_DEFAULT_DESC => "theme.defaultDesc",
    THEME_LIGHT_DESC => "theme.lightDesc",
    THEME_OCEAN_DESC => "theme.oceanDesc",
    THEME_FOREST_DESC => "theme.forestDesc",
    THEME_SUNSET_DESC => "theme.sunsetDesc",
    THEME_UBUNTU_DESC => "theme.ubuntuDesc",
}
