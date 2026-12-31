//! The follow-system slot dropdowns on the Appearance page.
//!
//! When Following is on, the page names one theme for each system appearance.
//! Each select lists the themes of its own tone: the presets and overrides,
//! the user's custom themes, the starred library themes and, when it is none
//! of those, whichever theme the slot saves today. Choosing a theme for the
//! appearance the window is not showing writes that slot and reports it, the
//! way the reference page does.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, SharedString, Subscription, div, px};
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::theme::catalog::load_theme_catalog;
use tterm_core::theme::types::PRESET_THEME_IDS;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::select::{Select, SelectChanged};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::{ThemeSetting, ThemeSlot, theme_is_dark};

/// The debug selector of each slot select.
pub(crate) const LIGHT_SLOT_ID: &str = "settings-theme-slot-light";
pub(crate) const DARK_SLOT_ID: &str = "settings-theme-slot-dark";
/// The icon and label size of a slot row.
const LABEL_WIDTH: f32 = 112.0;
const ICON_SIZE: f32 = 14.0;

/// One choice a slot select offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlotOption {
    pub(crate) id: String,
    pub(crate) name: String,
}

/// The choices of both slots, in the order the reference page builds them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SlotOptions {
    pub(crate) light: Vec<SlotOption>,
    pub(crate) dark: Vec<SlotOption>,
}

impl SlotOptions {
    /// The choices of one slot.
    pub(crate) fn for_slot(&self, slot: ThemeSlot) -> &[SlotOption] {
        match slot {
            ThemeSlot::Light => &self.light,
            ThemeSlot::Dark => &self.dark,
            ThemeSlot::Single => &[],
        }
    }
}

/// The select entities and the list they were built from.
///
/// `Select` keeps its choice list private, so a change to the choices or to
/// the live palette rebuilds the entity rather than editing it in place.
pub(crate) struct SlotSelects {
    pub(crate) light: Option<Entity<Select>>,
    pub(crate) dark: Option<Entity<Select>>,
    pub(crate) options: SlotOptions,
    pub(crate) theme: Option<Theme>,
    signature: u64,
    _changes: Vec<Subscription>,
}

impl SlotSelects {
    /// The empty state, before the first build in `ThemeSetting::new`.
    pub(crate) fn new() -> Self {
        Self {
            light: None,
            dark: None,
            options: SlotOptions::default(),
            theme: None,
            signature: 0,
            _changes: Vec::new(),
        }
    }

    fn entity(&self, slot: ThemeSlot) -> Option<&Entity<Select>> {
        match slot {
            ThemeSlot::Light => self.light.as_ref(),
            ThemeSlot::Dark => self.dark.as_ref(),
            ThemeSlot::Single => None,
        }
    }
}

impl ThemeSetting {
    /// Rebuilds the slot selects when their choices, choice or palette moved.
    ///
    /// The selects are recreated instead of edited because the toolkit's
    /// `Select` publishes no setters; a rebuild happens only when the page's
    /// own state changed, so it never runs twice for the same frame.
    pub(super) fn sync_slot_selects(&mut self, cx: &mut Context<Self>) {
        let options = self.slot_options(cx);
        let light = selected_index(&options.light, &self.draft.theme_light);
        let dark = selected_index(&options.dark, &self.draft.theme_dark);
        let signature = signature(&options, light, dark);
        if self.slot_selects.signature == signature
            && self.slot_selects.theme == Some(self.theme)
            && self.slot_selects.light.is_some()
            && self.slot_selects.dark.is_some()
        {
            return;
        }
        self.rebuild_slot_selects(options, light, dark, signature, cx);
    }

    fn rebuild_slot_selects(
        &mut self,
        options: SlotOptions,
        light: usize,
        dark: usize,
        signature: u64,
        cx: &mut Context<Self>,
    ) {
        let theme = self.theme;
        let light_labels = labels(&options.light);
        let dark_labels = labels(&options.dark);
        let light_select = cx.new(|cx| Select::new(LIGHT_SLOT_ID, light_labels, light, theme, cx));
        let dark_select = cx.new(|cx| Select::new(DARK_SLOT_ID, dark_labels, dark, theme, cx));
        let mut changes = Vec::new();
        changes.push(
            cx.subscribe(&light_select, |this, _, event: &SelectChanged, cx| {
                this.choose_slot_option(ThemeSlot::Light, event.0, cx);
            }),
        );
        changes.push(
            cx.subscribe(&dark_select, |this, _, event: &SelectChanged, cx| {
                this.choose_slot_option(ThemeSlot::Dark, event.0, cx);
            }),
        );
        self.slot_selects = SlotSelects {
            light: Some(light_select),
            dark: Some(dark_select),
            options,
            theme: Some(theme),
            signature,
            _changes: changes,
        };
    }

    /// Applies the choice a slot select reports.
    pub(super) fn choose_slot_option(
        &mut self,
        slot: ThemeSlot,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(option) = self.slot_selects.options.for_slot(slot).get(index) else {
            return;
        };
        let id = option.id.clone();
        self.select_theme(slot, id, cx);
    }

    /// Builds both choice lists from the live configuration.
    fn slot_options(&self, cx: &App) -> SlotOptions {
        let config = self.config.read(cx);
        let custom_themes = config.custom_themes();
        let mut candidates: Vec<SlotOption> = Vec::new();
        for id in PRESET_THEME_IDS {
            candidates.push(SlotOption {
                id: id.to_string(),
                name: self.preset_name(cx, id),
            });
        }
        for theme in config.standalone_custom_themes() {
            candidates.push(SlotOption {
                id: theme.id,
                name: theme.name,
            });
        }
        if let Ok(catalog) = load_theme_catalog() {
            for id in &config.config().favorite_themes {
                if let Some(theme) = catalog.iter().find(|theme| &theme.id == id) {
                    candidates.push(SlotOption {
                        id: theme.id.clone(),
                        name: theme.name.clone(),
                    });
                }
            }
        }
        let mut options = SlotOptions::default();
        for candidate in candidates {
            if theme_is_dark(&candidate.id, custom_themes) {
                push_unique(&mut options.dark, candidate);
            } else {
                push_unique(&mut options.light, candidate);
            }
        }
        prepend_missing(
            &mut options.light,
            &self.draft.theme_light,
            self.slot_theme_name(cx, &self.draft.theme_light),
        );
        prepend_missing(
            &mut options.dark,
            &self.draft.theme_dark,
            self.slot_theme_name(cx, &self.draft.theme_dark),
        );
        options
    }

    /// The name a slot select shows for an id that is not in its list yet.
    fn slot_theme_name(&self, cx: &App, id: &str) -> String {
        if PRESET_THEME_IDS.contains(&id) {
            return self.preset_name(cx, id);
        }
        let config = self.config.read(cx);
        if let Some(theme) = config.custom_themes().iter().find(|theme| theme.id == id) {
            return theme.name.clone();
        }
        load_theme_catalog()
            .ok()
            .and_then(|catalog| {
                catalog
                    .iter()
                    .find(|theme| theme.id == id)
                    .map(|theme| theme.name.clone())
            })
            .unwrap_or_else(|| id.to_string())
    }

    /// One select's row: the icon and label, then the dropdown.
    pub(super) fn slot_select_row(
        &self,
        slot: ThemeSlot,
        icon_bytes: &'static [u8],
        label_key: TranslationKey,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let label = self.text(cx, label_key);
        let mut row = div().flex().items_center().gap(px(12.0)).w_full().child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .w(px(LABEL_WIDTH))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.foreground, 1.0))
                .id(match slot {
                    ThemeSlot::Dark => "dark-slot-icon",
                    _ => "light-slot-icon",
                })
                .action_icon(icon_bytes, hsla(colors.muted_foreground, 1.0), ICON_SIZE)
                .child(label),
        );
        if let Some(select) = self.slot_selects.entity(slot) {
            let selector = match slot {
                ThemeSlot::Dark => DARK_SLOT_ID,
                _ => LIGHT_SLOT_ID,
            };
            row = row.child(
                div()
                    .id(selector)
                    .debug_selector(move || selector.to_string())
                    .min_w(px(0.0))
                    .flex_1()
                    .child(select.clone()),
            );
        }
        row
    }
}

/// The index a select starts on, or the first choice when the saved id is
/// unknown.
pub(super) fn selected_index(options: &[SlotOption], id: &str) -> usize {
    options
        .iter()
        .position(|option| option.id == id)
        .unwrap_or(0)
}

/// The labels a `Select` paints in its control and its open list.
fn labels(options: &[SlotOption]) -> Vec<SharedString> {
    options
        .iter()
        .map(|option| SharedString::from(option.name.clone()))
        .collect()
}

fn push_unique(options: &mut Vec<SlotOption>, option: SlotOption) {
    if !options.iter().any(|existing| existing.id == option.id) {
        options.push(option);
    }
}

/// Puts the saved value first when the candidates did not contain it, so the
/// control never shows an empty label.
pub(super) fn prepend_missing(options: &mut Vec<SlotOption>, id: &str, name: String) {
    if options.iter().any(|option| option.id == id) {
        return;
    }
    options.insert(
        0,
        SlotOption {
            id: id.to_string(),
            name,
        },
    );
}

/// A stable fingerprint of the choice lists and their chosen rows.
pub(super) fn signature(options: &SlotOptions, light: usize, dark: usize) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for list in [&options.light, &options.dark] {
        list.len().hash(&mut hasher);
        for option in list {
            option.id.hash(&mut hasher);
            option.name.hash(&mut hasher);
        }
    }
    light.hash(&mut hasher);
    dark.hash(&mut hasher);
    hasher.finish()
}
