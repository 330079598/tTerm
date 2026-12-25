//! The Split panes and Saved layouts groups of the Appearance settings page.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the panes section keeps no Save button and no draft: the header switch,
//! the dimming choice and a layout's delete button each write one
//! [`WindowAppearanceEdit`]. The configuration snapshot changes only after the
//! strict config file accepted the edit, so a refused write leaves the saved
//! panes alone and shows the writer's message.
//!
//! The saved layouts are the ones a split tab stores from the layout picker;
//! this page only lists and deletes them, because applying one needs a tab.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, div, px};
use tterm_core::config::AppConfig;
use tterm_core::config::panes::PaneLayoutTemplate;
use tterm_core::config::window_appearance_file::WindowAppearanceEdit;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::workspace::pane_templates::{
    LayoutShape, count_template_panes, normalize_layout_shape,
};
use tterm_core::workspace::tab_groups::SplitOrientation;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::config_state::ConfigState;
use crate::locale::Locale;

mod view;

#[cfg(test)]
mod tests;

/// The Split panes group, its two rows and their controls.
pub(crate) const PANES_SECTION_ID: &str = "settings-appearance-panes";
pub(crate) const PANE_HEADERS_ROW_ID: &str = "settings-appearance-pane-headers";
pub(crate) const PANE_HEADERS_SWITCH_ID: &str = "settings-appearance-pane-headers-switch";
pub(crate) const DIM_INACTIVE_ROW_ID: &str = "settings-appearance-dim-inactive";
/// The debug selector of one dimming choice, followed by its percentage.
pub(crate) const DIM_OPTION_PREFIX: &str = "settings-appearance-dim-option-";
/// The Saved layouts group, its empty state and one row per saved layout.
pub(crate) const TEMPLATES_SECTION_ID: &str = "settings-appearance-layout-templates";
pub(crate) const TEMPLATES_EMPTY_ID: &str = "settings-appearance-layout-templates-empty";
/// The debug selector of one saved layout's row, followed by its id.
pub(crate) const TEMPLATE_ROW_PREFIX: &str = "settings-appearance-layout-template-";
/// The debug selector of one saved layout's delete button, followed by its id.
pub(crate) const TEMPLATE_DELETE_PREFIX: &str = "settings-appearance-layout-template-delete-";
/// The banner that shows a refused write above the groups.
pub(crate) const ERROR_ID: &str = "settings-pane-appearance-error";

/// The dimming choices `src/lib/tabSettings.ts` offers, in its order.
const DIM_OPTIONS: [u8; 4] = [0, 15, 30, 45];

/// The saved panes settings the section renders, read once per frame.
#[derive(Clone, Debug, PartialEq)]
struct PaneAppearanceValues {
    /// Whether each pane of a split tab shows a header naming it.
    show_headers: bool,
    /// How much the panes without the keyboard fade, in percent.
    dim_inactive_percent: u8,
    /// The layouts saved from split tabs, in the order the config holds them.
    templates: Vec<PaneLayoutTemplate>,
}

impl From<&AppConfig> for PaneAppearanceValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            show_headers: config.panes.show_headers,
            dim_inactive_percent: config.panes.dim_inactive_percent,
            templates: config.panes.templates.clone(),
        }
    }
}

/// The dimming choices to show: the four presets plus a value set by hand in
/// the config file, sorted ascending so a custom value sits where it belongs.
fn dim_options(current: u8) -> Vec<u8> {
    let mut options = DIM_OPTIONS.to_vec();
    if !options.contains(&current) {
        options.push(current);
        options.sort_unstable();
    }
    options
}

/// The Split panes and Saved layouts preferences of the Appearance page.
pub(crate) struct PaneAppearanceSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    saving: bool,
    error: Option<String>,
}

impl PaneAppearanceSetting {
    /// Creates the section over the shared configuration and locale.
    ///
    /// Both entities are observed, so a layout another surface saved and a
    /// language switch repaint the controls without the section keeping a copy.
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

    /// Saves whether each pane of a split tab shows a header.
    fn set_show_headers(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.values(cx).show_headers == enabled {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                pane_show_headers: Some(enabled),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves how much the panes without the keyboard fade.
    fn set_dim_inactive_percent(&mut self, percent: u8, cx: &mut Context<Self>) {
        if self.values(cx).dim_inactive_percent == percent {
            return;
        }
        self.save(
            WindowAppearanceEdit {
                pane_dim_inactive_percent: Some(percent),
                ..WindowAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Deletes one saved layout and keeps the others.
    fn delete_template(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut templates = self.values(cx).templates;
        templates.retain(|template| template.id != id);
        self.save(
            WindowAppearanceEdit {
                pane_templates: Some(templates),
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

    fn values(&self, cx: &App) -> PaneAppearanceValues {
        PaneAppearanceValues::from(self.config.read(cx).config())
    }

    /// The interface scale every label of the section follows.
    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.translate(cx, TranslationRequest::new(key))
    }

    /// A label with a plural count, such as the pane count of a layout.
    fn text_count(&self, cx: &App, key: TranslationKey, count: usize) -> String {
        self.translate(cx, TranslationRequest::new(key).count(count as f64))
    }

    /// A label with one named argument, such as a layout's delete button.
    fn text_argument(&self, cx: &App, key: TranslationKey, name: &str, value: &str) -> String {
        self.translate(
            cx,
            TranslationRequest::new(key).arguments(&[(name, ArgumentValue::Text(value))]),
        )
    }

    fn translate(&self, cx: &App, request: TranslationRequest<'_>) -> String {
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a pane appearance label: {error}");
                request.key.as_str().to_string()
            })
    }
}

/// Test access to a pending write and to the values the section shows.
#[cfg(test)]
impl PaneAppearanceSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn values_for_test(&self, cx: &App) -> (bool, u8, Vec<String>) {
        let values = self.values(cx);
        (
            values.show_headers,
            values.dim_inactive_percent,
            values
                .templates
                .iter()
                .map(|template| template.id.clone())
                .collect(),
        )
    }
}

/// A miniature drawing of one saved layout's split shape.
///
/// The pane boxes are the same `primary` tint the layout picker draws, at the
/// 36 x 24 size the settings row reserves for the preview.
fn layout_shape(shape: &LayoutShape, theme: Theme) -> Div {
    div()
        .flex()
        .size_full()
        .overflow_hidden()
        .child(shape_node(shape, theme))
}

fn shape_node(shape: &LayoutShape, theme: Theme) -> Div {
    let colors = theme.colors;
    match shape {
        LayoutShape::Pane => div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .rounded(px(2.0))
            .border(px(1.0))
            .border_color(hsla(colors.primary, 0.45))
            .bg(hsla(colors.primary, 0.12)),
        LayoutShape::Split {
            orientation,
            children,
            sizes,
        } => {
            let horizontal = *orientation == SplitOrientation::Horizontal;
            let fallback = if children.is_empty() {
                1.0
            } else {
                1.0 / children.len() as f64
            };
            let mut split = div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .gap(px(2.0))
                .when(!horizontal, |split| split.flex_col());
            for (index, child) in children.iter().enumerate() {
                let grow = sizes
                    .get(index)
                    .copied()
                    .filter(|size| size.is_finite() && *size > 0.0)
                    .unwrap_or(fallback);
                split = split.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex_basis(px(0.0))
                        .flex_grow(grow as f32)
                        .child(shape_node(child, theme)),
                );
            }
            split
        }
    }
}

/// The layout shape of a saved template, or `None` when the stored JSON is not
/// one this version understands.
fn template_shape(template: &PaneLayoutTemplate) -> Option<LayoutShape> {
    normalize_layout_shape(&template.root)
}

/// The number of panes a saved template holds.
fn template_pane_count(template: &PaneLayoutTemplate) -> usize {
    template_shape(template)
        .as_ref()
        .map_or(0, count_template_panes)
}
