//! The tab icon picker: the icon a tab shows, its color, and the way back to
//! what it inherits, from `src/components/TabIconPicker/index.tsx`.
//!
//! The picker edits an optional [`TabIconStyle`]. A missing icon or color
//! keeps the inherited one, so picking what is already inherited drops that
//! part of the choice and a later change to the inherited icon follows
//! again. Picking a shell's, tool's or agent's logo also carries the color
//! that logo brings, which the color row can then change.
//!
//! The color row is a child [`ColorSwatches`] entity. Every path that changes
//! the shown color writes it to that row, so the row never shows a color the
//! picker already replaced. The row reports its own choice back into
//! [`TabIconPicker::choose_color`].

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, Role, SharedString, Stateful,
    StatefulInteractiveElement, WeakEntity, Window, div, px,
};
use tterm_core::agents::status::agent_display_name;
use tterm_core::distro::{DISTRO_IDS, distro_name};
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::tab_appearance::tab_icon_glyph_key;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab_icons::{
    AGENT_LOGO_COLORS, AGENT_LOGO_IDS, ResolvedTabIcon, TAB_ICON_COLORS, TAB_ICON_IDS,
    TabIconStyle, apply_tab_icon_style, is_distro_tab_icon, normalize_tab_icon_style,
    picked_logo_color,
};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::color_swatches::{
    ColorChangeHandler, ColorPickerLabels, ColorSwatches, ColorSwatchesProps,
};
use tterm_ui::components::icons::{BAN, icon};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use crate::locale::Locale;

mod brand_logos;
#[cfg(test)]
mod tests;

/// The edge of one icon option (`h-7 w-7`).
const OPTION: f32 = 28.0;
/// `gap-1` between the options of a row.
const OPTION_GAP: f32 = 4.0;
/// `space-y-3` between two sections.
const SECTION_GAP: f32 = 12.0;
/// `space-y-1.5` between a section's label and its row.
const LABEL_GAP: f32 = 6.0;
/// The size the options draw their icon at, matching the reference's
/// `size={14}`.
const GLYPH: f32 = 14.0;
/// The corner radius of an option (`rounded-md`).
const OPTION_RADIUS: f32 = 6.0;

/// Reports the choice the user made, or `None` for the inherited one.
///
/// The picker calls it once its own state is written, so the owner may write
/// the reported value straight back with [`TabIconPicker::set_value`].
pub(crate) type TabIconChangeHandler = Rc<dyn Fn(Option<TabIconStyle>, &mut App)>;

/// Everything a [`TabIconPicker`] starts from.
pub(crate) struct TabIconPickerProps {
    /// The element identity, and the prefix of every option's debug selector.
    pub id_prefix: SharedString,
    /// The choice being edited; a missing icon or color keeps `inherited`'s.
    pub value: Option<TabIconStyle>,
    /// What shows while nothing is chosen.
    pub inherited: ResolvedTabIcon,
    /// Names the button that drops the choice, shown while there is one.
    pub reset_label: SharedString,
    /// The catalogue labels the picker reads.
    pub locale: Entity<Locale>,
    /// The palette the picker draws in.
    pub theme: Theme,
    /// The interface scale the section labels read.
    pub typography: UiTypography,
    /// Reports the choice the user made, or `None` for the inherited one.
    pub on_change: TabIconChangeHandler,
}

/// Picks an icon and a color for a tab or a shell.
pub(crate) struct TabIconPicker {
    id_prefix: SharedString,
    value: Option<TabIconStyle>,
    inherited: ResolvedTabIcon,
    reset_label: SharedString,
    locale: Entity<Locale>,
    theme: Theme,
    typography: UiTypography,
    on_change: TabIconChangeHandler,
    /// The color row, rebuilt when the palette or the scale changes.
    colors: Entity<ColorSwatches>,
}

impl TabIconPicker {
    /// Creates the picker over `props`, which decide what it shows first.
    pub(crate) fn new(props: TabIconPickerProps, cx: &mut Context<Self>) -> Self {
        let shown = apply_tab_icon_style(&props.inherited, props.value.as_ref());
        let colors = color_row(
            ColorRowSpec {
                id: SharedString::from(format!("{}-color", props.id_prefix)),
                value: shown.color,
                locale: props.locale.clone(),
                theme: props.theme,
                typography: props.typography,
            },
            cx.entity().downgrade(),
            cx,
        );
        cx.observe(&props.locale, |_, _, cx| cx.notify()).detach();
        Self {
            id_prefix: props.id_prefix,
            value: props.value,
            inherited: props.inherited,
            reset_label: props.reset_label,
            locale: props.locale,
            theme: props.theme,
            typography: props.typography,
            on_change: props.on_change,
            colors,
        }
    }

    /// The choice being edited, or `None` while both parts are inherited.
    pub(crate) fn value(&self) -> Option<&TabIconStyle> {
        self.value.as_ref()
    }

    /// Closes an open custom colour picker on the color row, returning whether
    /// one was open so an owning modal can keep Escape to itself.
    pub(crate) fn dismiss_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.colors.read(cx).picker_open() {
            return false;
        }
        self.colors
            .update(cx, |colors, cx| colors.close_picker(window, cx));
        true
    }

    /// Replaces the choice, as an owner that resets or restores it does.
    pub(crate) fn set_value(&mut self, value: Option<TabIconStyle>, cx: &mut Context<Self>) {
        if self.value == value {
            return;
        }
        self.value = value;
        self.sync_color_row(cx);
        cx.notify();
    }

    /// Replaces what shows while nothing is chosen.
    pub(crate) fn set_inherited(&mut self, inherited: ResolvedTabIcon, cx: &mut Context<Self>) {
        if self.inherited == inherited {
            return;
        }
        self.inherited = inherited;
        self.sync_color_row(cx);
        cx.notify();
    }

    /// Replaces the palette and the interface scale.
    ///
    /// The color row keeps the palette it was built with, so it is rebuilt
    /// with the shown color rather than left to draw in the old one.
    pub(crate) fn set_theme(
        &mut self,
        theme: Theme,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) {
        if self.theme == theme && self.typography == typography {
            return;
        }
        self.theme = theme;
        self.typography = typography;
        let shown = self.shown();
        self.colors = color_row(
            ColorRowSpec {
                id: self.color_row_id(),
                value: shown.color,
                locale: self.locale.clone(),
                theme,
                typography,
            },
            cx.entity().downgrade(),
            cx,
        );
        cx.notify();
    }

    /// The icon and color a tab shows with the current choice applied.
    fn shown(&self) -> ResolvedTabIcon {
        apply_tab_icon_style(&self.inherited, self.value.as_ref())
    }

    /// The debug selector of one icon option.
    fn option_id(&self, icon: &str) -> String {
        format!("{}-icon-{icon}", self.id_prefix)
    }

    /// The element identity of one section's row of options.
    fn row_id(&self, name: &str) -> String {
        format!("{}-{name}", self.id_prefix)
    }

    /// The element identity of the color row.
    fn color_row_id(&self) -> SharedString {
        SharedString::from(format!("{}-color", self.id_prefix))
    }

    /// The debug selector of the color section.
    fn color_section_id(&self) -> String {
        format!("{}-color-section", self.id_prefix)
    }

    /// The debug selector of the reset button.
    fn reset_id(&self) -> String {
        format!("{}-reset", self.id_prefix)
    }

    /// Writes the shown color into the color row.
    fn sync_color_row(&mut self, cx: &mut Context<Self>) {
        let color = self.shown().color;
        self.colors.update(cx, |row, cx| row.set_value(color, cx));
    }

    /// Records `style` as the choice and reports it once the row's borrow is
    /// released, so an owner may write the reported value straight back.
    fn commit(&mut self, style: TabIconStyle, cx: &mut Context<Self>) {
        self.value = normalize(style);
        self.sync_color_row(cx);
        let reported = self.value.clone();
        let on_change = self.on_change.clone();
        cx.notify();
        cx.defer(move |cx| on_change(reported, cx));
    }

    /// Picks `icon`, and the color a logo brings with it.
    ///
    /// Picking the inherited icon drops the icon part of the choice. A logo
    /// carries its own color, which is dropped instead when that is the
    /// inherited color; any other icon keeps the choice's color.
    fn choose_icon(&mut self, icon: &str, cx: &mut Context<Self>) {
        let mut style = self.value.clone().unwrap_or_default();
        style.icon = (icon != self.inherited.icon).then(|| icon.to_string());
        if let Some(logo_color) = picked_logo_color(icon) {
            style.color = (logo_color != self.inherited.color).then_some(logo_color);
        }
        self.commit(style, cx);
    }

    /// Picks `color`, keeping the icon the choice already makes.
    ///
    /// Picking the inherited color drops the color part of the choice.
    fn choose_color(&mut self, color: &str, cx: &mut Context<Self>) {
        let mut style = self.value.clone().unwrap_or_default();
        style.color = (color != self.inherited.color).then(|| color.to_string());
        self.commit(style, cx);
    }

    /// Drops the whole choice, so both parts follow what is inherited.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.value = None;
        self.sync_color_row(cx);
        let on_change = self.on_change.clone();
        cx.notify();
        cx.defer(move |cx| on_change(None, cx));
    }

    /// The catalogue's text for `key`.
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        text(&self.locale, cx, key)
    }

    /// The accessible name of one glyph: the catalogue's name for it, `USB`
    /// for the glyph the catalogue does not name, or the id itself.
    fn glyph_label(&self, id: &str, cx: &App) -> String {
        glyph_name(id, tab_icon_glyph_key(id).map(|key| self.text(cx, key)))
    }

    /// One section: its label above a row of options.
    fn section(&self, label: String, row: impl IntoElement) -> AnyElement {
        let colors = self.theme.colors;
        let (font_size, line_height) = self.typography.xs();
        div()
            .flex()
            .flex_col()
            .gap(px(LABEL_GAP))
            .child(
                div()
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(label),
            )
            .child(row)
            .into_any_element()
    }

    /// The empty row of options a section fills in.
    fn icon_row(&self, id: String, label: String) -> Stateful<Div> {
        div()
            .id(ElementId::Name(id.into()))
            .flex()
            .flex_wrap()
            .gap(px(OPTION_GAP))
            .role(Role::RadioGroup)
            .aria_label(label)
    }

    /// One icon option, drawn as it would look on a tab.
    fn option(&self, option: IconOption, cx: &Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let fallback = hsla(colors.foreground, 1.0);
        let IconOption {
            debug_id,
            icon,
            color,
            label,
            checked,
        } = option;
        let selector = debug_id.clone();
        let picked = icon.clone();
        let glyph = tab_icon_glyph(TabIconGlyphProps {
            icon: &icon,
            color: &color,
            fallback_color: fallback,
            size: GLYPH,
            local_badge: false,
            badge_fg: fallback,
            badge_bg: fallback,
        });
        div()
            .id(ElementId::Name(debug_id.into()))
            .debug_selector(move || selector)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(OPTION))
            .rounded(px(OPTION_RADIUS))
            .border(px(1.0))
            .border_color(if checked {
                hsla(colors.primary, 1.0)
            } else {
                gpui_kit::transparent_black()
            })
            .when(checked, |this| this.bg(hsla(colors.muted, 1.0)))
            .hover(|style| style.bg(hsla(colors.muted, 1.0)))
            .cursor_pointer()
            .role(Role::RadioButton)
            .aria_selected(checked)
            .aria_label(label.clone())
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .child(glyph)
            .on_click(cx.listener(move |this, _, _, cx| this.choose_icon(&picked, cx)))
            .test_support()
    }

    /// The four sections of glyphs, distribution logos, agent logos and brand
    /// logos, in the reference picker's order.
    fn icon_sections(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> [AnyElement; 4] {
        [
            self.glyph_section(shown, cx),
            self.distro_section(shown, cx),
            self.agent_section(shown, cx),
            self.brand_section(shown, cx),
        ]
    }

    /// The Lucide glyphs every tab can show.
    fn glyph_section(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> AnyElement {
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_ICON);
        let mut row = self.icon_row(self.row_id("glyphs"), label.clone());
        for id in TAB_ICON_IDS {
            row = row.child(self.option(
                IconOption {
                    debug_id: self.option_id(id),
                    icon: (*id).to_string(),
                    color: shown.color.clone(),
                    label: self.glyph_label(id, cx),
                    checked: shown.icon == *id,
                },
                cx,
            ));
        }
        self.section(label, row)
    }

    /// The distributions whose logos a tab can show, in their own colors.
    fn distro_section(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> AnyElement {
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_DISTROS);
        let mut row = self.icon_row(self.row_id("distros"), label.clone());
        for distro in DISTRO_IDS {
            let icon = format!("distro:{}", distro.as_str());
            row = row.child(self.option(
                IconOption {
                    debug_id: self.option_id(&icon),
                    icon: icon.clone(),
                    color: String::new(),
                    label: distro_name(distro).to_string(),
                    checked: shown.icon == icon,
                },
                cx,
            ));
        }
        self.section(label, row)
    }

    /// The AI agents with a logo of their own.
    fn agent_section(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> AnyElement {
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_AGENT_LOGOS);
        let mut row = self.icon_row(self.row_id("agents"), label.clone());
        for id in AGENT_LOGO_IDS {
            let icon = format!("agent:{id}");
            row = row.child(self.option(
                IconOption {
                    debug_id: self.option_id(&icon),
                    icon: icon.clone(),
                    color: agent_color(id).to_string(),
                    label: agent_display_name(id),
                    checked: shown.icon == icon,
                },
                cx,
            ));
        }
        self.section(label, row)
    }

    /// The shells and tools whose logos a tab can show.
    fn brand_section(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> AnyElement {
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_LOGOS);
        let mut row = self.icon_row(self.row_id("logos"), label.clone());
        for logo in brand_logos::BRAND_LOGOS {
            let icon = format!("logo:{}", logo.id);
            row = row.child(self.option(
                IconOption {
                    debug_id: self.option_id(&icon),
                    icon: icon.clone(),
                    color: logo.color.to_string(),
                    label: logo.name.to_string(),
                    checked: shown.icon == icon,
                },
                cx,
            ));
        }
        self.section(label, row)
    }

    /// The color row, hidden while a distribution's logo shows: that logo
    /// keeps its own colors.
    fn color_section(&self, shown: &ResolvedTabIcon, cx: &Context<Self>) -> Option<AnyElement> {
        if is_distro_tab_icon(&shown.icon) {
            return None;
        }
        let colors = self.theme.colors;
        let (font_size, line_height) = self.typography.xs();
        let label = self.text(cx, keys::tab_appearance::TAB_ICONS_COLOR);
        let selector = self.color_section_id();
        Some(
            div()
                .id(ElementId::Name(selector.clone().into()))
                .debug_selector(move || selector)
                .flex()
                .flex_col()
                .gap(px(LABEL_GAP))
                .child(
                    div()
                        .text_size(font_size)
                        .line_height(line_height)
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(label),
                )
                .child(self.colors.clone())
                .into_any_element(),
        )
    }

    /// The button that drops the choice, shown while there is one.
    fn reset_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.value.as_ref()?;
        let selector = self.reset_id();
        let debug = selector.clone();
        Some(
            button(
                ElementId::Name(selector.into()),
                self.reset_label.clone(),
                Variant::Ghost,
                ButtonSize::Sm,
                ButtonState::default(),
                self.theme,
            )
            .debug_selector(move || debug)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.reset(cx)))
            .test_support()
            .into_any_element(),
        )
    }
}

impl Render for TabIconPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown();
        let sections = self.icon_sections(&shown, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(SECTION_GAP))
            .children(sections)
            .children(self.color_section(&shown, cx))
            .children(self.reset_button(cx))
    }
}

/// One icon option: what it draws, what assistive technology calls it, and
/// the debug selector a test finds it by.
struct IconOption {
    debug_id: String,
    icon: String,
    color: String,
    label: String,
    checked: bool,
}

/// The inputs the color row needs besides the report the picker builds.
struct ColorRowSpec {
    id: SharedString,
    value: String,
    locale: Entity<Locale>,
    theme: Theme,
    typography: UiTypography,
}

/// Builds the color row that reports every pick back into `picker`.
fn color_row(
    spec: ColorRowSpec,
    picker: WeakEntity<TabIconPicker>,
    cx: &mut App,
) -> Entity<ColorSwatches> {
    let ColorRowSpec {
        id,
        value,
        locale,
        theme,
        typography,
    } = spec;
    let empty_color = hsla(theme.colors.muted_foreground, 1.0);
    let on_change: ColorChangeHandler = Rc::new(move |color: &str, cx: &mut App| {
        if let Some(picker) = picker.upgrade() {
            picker.update(cx, |this, cx| this.choose_color(color, cx));
        }
    });
    let props = ColorSwatchesProps {
        id,
        value: SharedString::from(value),
        colors: TAB_ICON_COLORS
            .iter()
            .map(|color| SharedString::from(*color))
            .collect(),
        label: SharedString::from(text(&locale, cx, keys::tab_appearance::TAB_ICONS_COLOR)),
        empty_label: SharedString::from(text(
            &locale,
            cx,
            keys::tab_appearance::TAB_ICONS_NO_COLOR,
        )),
        empty_preview: Some(Rc::new(move || {
            icon(BAN, empty_color, 12.0).into_any_element()
        })),
        custom_label: SharedString::from(text(
            &locale,
            cx,
            keys::tab_appearance::TAB_ICONS_CUSTOM_COLOR,
        )),
        picker_labels: color_picker_labels(&locale, cx),
        on_change,
        theme,
        typography,
    };
    cx.new(|cx| ColorSwatches::new(props, cx))
}

/// The words a swatch row's custom colour picker shows, shared with the
/// theme editor's picker so both read the same.
pub(crate) fn color_picker_labels(locale: &Entity<Locale>, cx: &App) -> ColorPickerLabels {
    let text = |key| SharedString::from(text(locale, cx, key));
    ColorPickerLabels {
        hue: text(keys::theme_editor::THEME_EDITOR_COLOR_PICKER_HUE),
        saturation_lightness: text(
            keys::theme_editor::THEME_EDITOR_COLOR_PICKER_SATURATION_LIGHTNESS,
        ),
        cancel: text(keys::COMMON_CANCEL),
        done: text(keys::theme_editor::THEME_EDITOR_COLOR_PICKER_DONE),
    }
}

/// The catalogue's text for `key`, or the key itself when the catalogue cannot
/// answer.
fn text(locale: &Entity<Locale>, cx: &App, key: TranslationKey) -> String {
    locale.read(cx).text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate a tab icon label: {error}");
        key.as_str().to_string()
    })
}

/// The label of a glyph whose catalogue text is `translated`.
///
/// The catalogue names every glyph but `usb`, which the picker still calls
/// `USB`; any other unnamed glyph falls back to its id.
fn glyph_name(id: &str, translated: Option<String>) -> String {
    match translated {
        Some(text) => text,
        None if id == "usb" => "USB".to_string(),
        None => id.to_string(),
    }
}

/// The color an agent's logo brings, or an empty one for an agent without a
/// color of its own.
fn agent_color(id: &str) -> &'static str {
    AGENT_LOGO_COLORS
        .iter()
        .find_map(|(agent, color)| (*agent == id).then_some(*color))
        .unwrap_or_default()
}

/// `style` with icons this version does not know and malformed colors left
/// out, or `None` when nothing is left.
fn normalize(style: TabIconStyle) -> Option<TabIconStyle> {
    serde_json::to_value(style)
        .ok()
        .and_then(|value| normalize_tab_icon_style(&value))
}
