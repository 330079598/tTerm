//! Rendering for the Title bar buttons group on the Tab Appearance page.
//!
//! The group lists both title-bar zones as compact cards: every button has a
//! visibility checkbox, its glyph and localized name, its shortcut and hints,
//! and controls for moving it to the other zone or within its own.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, TestSupportExt as _, div, px};
use tterm_core::config::titlebar_buttons::{
    TitleBarButtonId, TitleBarButtonZone, buttons_in_zone, default_titlebar_buttons,
};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    ARROW_DOWN, ARROW_UP, CHECK, LOCK, PANELS_TOP_LEFT, ROTATE_CCW, icon,
};
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::TabAppearanceSetting;
use super::TabAppearanceValues;
use super::toolbar_buttons::{
    TITLEBAR_BUTTONS_RESET_ID, TITLEBAR_BUTTONS_ROW_ID, TITLEBAR_BUTTONS_SECTION_ID,
    titlebar_button_checkbox_id, titlebar_button_down_id, titlebar_button_meta,
    titlebar_button_up_id, titlebar_button_zone_id,
};

/// The size of a title-bar button's visibility checkbox.
const CHECKBOX_SIZE: f32 = 16.0;
/// The size of a button's glyph in the list.
const ROW_ICON_SIZE: f32 = 15.0;
/// The arrow glyph size of a move control.
const MOVE_ICON_SIZE: f32 = 14.0;

/// One button's placement in the list.
struct ButtonRowSpec {
    id: TitleBarButtonId,
    visible: bool,
    zone: TitleBarButtonZone,
    index: usize,
    count: usize,
    shortcut: Option<String>,
}

/// One move control's visual and action.
struct MoveButtonSpec {
    id: String,
    offset: isize,
    disabled: bool,
    glyph: &'static [u8],
    aria_label: String,
}

/// The debug selector of one zone's group.
fn zone_group_id(zone: TitleBarButtonZone) -> &'static str {
    match zone {
        TitleBarButtonZone::AfterTabs => "settings-tab-titlebar-buttons-zone-after-tabs",
        TitleBarButtonZone::Right => "settings-tab-titlebar-buttons-zone-right",
    }
}

impl TabAppearanceSetting {
    /// The Title bar buttons group: both zones, every button and the reset.
    pub(super) fn toolbar_buttons_section(
        &mut self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let note = self.text(cx, keys::tab_appearance::TITLEBAR_NEW_TAB_PINNED_NOTE);
        let reset = self.titlebar_reset_button(values, typography, cx);
        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(typography.xs().0)
                    .line_height(typography.xs().1)
                    .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
                    .whitespace_normal()
                    .child(note.clone()),
            )
            .child(self.titlebar_zone_group(values, TitleBarButtonZone::AfterTabs, typography, cx))
            .child(self.titlebar_zone_group(values, TitleBarButtonZone::Right, typography, cx))
            .child(reset);
        let row = settings_row(SettingsRowSpec {
            id: TITLEBAR_BUTTONS_ROW_ID,
            title: self.text(cx, keys::tab_appearance::TITLEBAR_BUTTONS),
            description: None,
            icon: None,
            action: None,
            body: Some(body.into_any_element()),
            theme: self.theme,
            typography,
        });
        settings_section(
            SettingsSectionSpec {
                id: TITLEBAR_BUTTONS_SECTION_ID,
                icon: Some(PANELS_TOP_LEFT),
                title: self.text(cx, keys::tab_appearance::TITLEBAR_BUTTONS),
                description: Some(self.text(cx, keys::tab_appearance::TITLEBAR_BUTTONS_DESC)),
                theme: self.theme,
                typography,
            },
            vec![row.into_any_element()],
        )
        .test_support()
        .track_focus(&self.titlebar_buttons_focus)
    }

    /// One zone's heading and its buttons in their saved order.
    fn titlebar_zone_group(
        &self,
        values: &TabAppearanceValues,
        zone: TitleBarButtonZone,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let entries = buttons_in_zone(&values.titlebar_buttons, zone);
        let count = entries.len();
        let label_key = match zone {
            TitleBarButtonZone::AfterTabs => keys::tab_appearance::TITLEBAR_ZONE_AFTER_TABS,
            TitleBarButtonZone::Right => keys::tab_appearance::TITLEBAR_ZONE_RIGHT,
        };
        let heading = self.text(cx, label_key);
        let mut list = div().id(zone_group_id(zone)).flex().flex_col().gap(px(8.0));
        for (index, entry) in entries.iter().enumerate() {
            let Some(id) = TitleBarButtonId::parse(&entry.id) else {
                continue;
            };
            let spec = ButtonRowSpec {
                id,
                visible: entry.visible || id.is_required(),
                zone,
                index,
                count,
                shortcut: self.titlebar_shortcut(id, cx),
            };
            list = list.child(self.titlebar_button_row(spec, typography, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(typography.xs().0)
                    .line_height(typography.xs().1)
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .text_color(hsla(self.theme.colors.muted_foreground, 1.0))
                    .child(heading),
            )
            .child(list)
    }

    /// One button card: checkbox, glyph, name, metadata and placement controls.
    fn titlebar_button_row(
        &self,
        spec: ButtonRowSpec,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let meta = titlebar_button_meta(spec.id);
        let title = self.text(cx, meta.label);
        let checkbox = self.titlebar_button_checkbox(&spec, &title, typography, cx);
        let identity = self.titlebar_button_identity(&spec, meta.icon, &title, typography, cx);
        let controls = self.titlebar_button_controls(&spec, &title, typography, cx);
        let row_id = format!("settings-tab-titlebar-buttons-{}-row", spec.id.as_str());
        div()
            .id(row_id)
            .flex()
            .items_center()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .px(px(8.0))
            .py(px(6.0))
            .role(Role::ListItem)
            .when(!spec.visible, |row| row.opacity(0.62))
            .child(checkbox)
            .child(identity)
            .child(controls)
    }

    /// The visibility checkbox, locked on for the required Settings button.
    fn titlebar_button_checkbox(
        &self,
        spec: &ButtonRowSpec,
        title: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let required = spec.id.is_required();
        let disabled = required || self.saving;
        let aria = if required {
            format!(
                "{title} ({})",
                self.text(cx, keys::tab_appearance::TITLEBAR_REQUIRED_BADGE)
            )
        } else {
            title.to_string()
        };
        let id = titlebar_button_checkbox_id(spec.id);
        let selector = id.clone();
        let mut checkbox = div()
            .id(id)
            .debug_selector(move || selector.clone())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(CHECKBOX_SIZE))
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(
                if spec.visible || required {
                    colors.primary
                } else {
                    colors.input
                },
                1.0,
            ))
            .bg(hsla(
                colors.primary,
                if required {
                    0.18
                } else if spec.visible {
                    1.0
                } else {
                    0.0
                },
            ))
            .role(Role::CheckBox)
            .aria_label(aria)
            .aria_selected(spec.visible)
            .when(disabled && !required, |view| view.opacity(0.5));
        let glyph = if required {
            icon(LOCK, hsla(colors.primary, 1.0), 11.0)
        } else if spec.visible {
            icon(CHECK, hsla(colors.primary_foreground, 1.0), 12.0)
        } else {
            icon(CHECK, hsla(colors.background, 0.0), 12.0)
        };
        checkbox = checkbox.child(glyph);
        if !disabled {
            let id = spec.id;
            checkbox = checkbox
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_titlebar_button(id, cx);
                }));
        }
        checkbox.text_size(typography.xs().0).test_support()
    }

    /// The glyph and localized name, followed by compact metadata.
    fn titlebar_button_identity(
        &self,
        spec: &ButtonRowSpec,
        glyph: &'static [u8],
        title: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (body_size, body_line) = typography.sm();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_shrink_0().child(icon(
                glyph,
                hsla(colors.muted_foreground, 1.0),
                ROW_ICON_SIZE,
            )))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(body_size)
                            .line_height(body_line)
                            .font_weight(gpui_kit::FontWeight(500.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(title.to_string()),
                    )
                    .when(spec.id.is_required(), |meta| {
                        meta.child(self.titlebar_badge(
                            self.text(cx, keys::tab_appearance::TITLEBAR_REQUIRED_BADGE),
                            typography,
                        ))
                    })
                    .when(spec.id.is_dynamic(), |meta| {
                        meta.child(
                            div()
                                .text_size(typography.xs().0)
                                .line_height(typography.xs().1)
                                .text_color(hsla(colors.muted_foreground, 1.0))
                                .child(self.text(
                                    cx,
                                    keys::tab_appearance::TITLEBAR_TRANSFERS_DYNAMIC_HINT,
                                )),
                        )
                    })
                    .when_some(spec.shortcut.clone(), |meta, chord| {
                        meta.child(self.titlebar_shortcut_pill(chord, typography))
                    }),
            )
    }

    /// A small muted badge such as the required-button label.
    fn titlebar_badge(&self, text: String, typography: UiTypography) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(px(4.0))
            .bg(hsla(colors.muted, 1.0))
            .px(px(5.0))
            .py(px(1.0))
            .text_size(typography.xs().0)
            .line_height(typography.xs().1)
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(text)
    }

    /// A compact monospace pill that shows a button's bound shortcut chord.
    fn titlebar_shortcut_pill(
        &self,
        chord: String,
        typography: UiTypography,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded(px(4.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.card, 1.0))
            .px(px(5.0))
            .py(px(1.0))
            .font_family("monospace")
            .text_size(typography.xs().0)
            .line_height(typography.xs().1)
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(chord)
    }

    /// The zone switch and the two within-zone move controls.
    fn titlebar_button_controls(
        &self,
        spec: &ButtonRowSpec,
        title: &str,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (next_zone, zone_label_key) = match spec.zone {
            TitleBarButtonZone::AfterTabs => (
                TitleBarButtonZone::Right,
                keys::tab_appearance::TITLEBAR_MOVE_TO_RIGHT,
            ),
            TitleBarButtonZone::Right => (
                TitleBarButtonZone::AfterTabs,
                keys::tab_appearance::TITLEBAR_MOVE_TO_AFTER_TABS,
            ),
        };
        let zone_label = self.text(cx, zone_label_key);
        let zone_button = self.titlebar_zone_button(spec.id, next_zone, zone_label, typography, cx);
        let up_label = self.text(cx, keys::tab_appearance::TITLEBAR_MOVE_UP);
        let down_label = self.text(cx, keys::tab_appearance::TITLEBAR_MOVE_DOWN);
        let up = self.titlebar_move_button(
            spec.id,
            MoveButtonSpec {
                id: titlebar_button_up_id(spec.id),
                offset: -1,
                disabled: spec.index == 0 || self.saving,
                glyph: ARROW_UP,
                aria_label: format!("{up_label} {title}"),
            },
            typography,
            cx,
        );
        let down = self.titlebar_move_button(
            spec.id,
            MoveButtonSpec {
                id: titlebar_button_down_id(spec.id),
                offset: 1,
                disabled: spec.index + 1 >= spec.count || self.saving,
                glyph: ARROW_DOWN,
                aria_label: format!("{down_label} {title}"),
            },
            typography,
            cx,
        );
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .child(zone_button)
            .child(up)
            .child(down)
    }

    /// The button that sends one entry to the other zone.
    fn titlebar_zone_button(
        &self,
        id: TitleBarButtonId,
        next_zone: TitleBarButtonZone,
        label: String,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let disabled = self.saving;
        let selector = titlebar_button_zone_id(id);
        let debug = selector.clone();
        let tooltip = label.clone();
        let mut zone = button(
            selector,
            label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || debug.clone())
        .role(Role::Button)
        .aria_label(label)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .text_size(typography.xs().0);
        if !disabled {
            zone = zone
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_titlebar_button_zone(id, next_zone, cx);
                }));
        }
        zone.test_support()
    }

    /// One icon-only move control, disabled at the edge of its zone.
    fn titlebar_move_button(
        &self,
        id: TitleBarButtonId,
        spec: MoveButtonSpec,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let MoveButtonSpec {
            id: selector,
            offset,
            disabled,
            glyph,
            aria_label,
        } = spec;
        let debug = selector.clone();
        let tooltip = aria_label.clone();
        let mut control = button(
            selector,
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || debug.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .child(icon(
            glyph,
            hsla(
                if disabled {
                    colors.muted_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ),
            MOVE_ICON_SIZE,
        ))
        .text_size(typography.xs().0);
        if !disabled {
            control = control
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.move_titlebar_button(id, offset, cx);
                }));
        }
        control.test_support()
    }

    /// The Restore defaults button, disabled while the layout is already default.
    fn titlebar_reset_button(
        &self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::tab_appearance::TITLEBAR_RESTORE_DEFAULTS);
        let disabled = self.saving || values.titlebar_buttons == default_titlebar_buttons();
        let mut reset = button(
            TITLEBAR_BUTTONS_RESET_ID,
            "",
            Variant::Ghost,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| TITLEBAR_BUTTONS_RESET_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .child(icon(
            ROTATE_CCW,
            hsla(
                if disabled {
                    colors.muted_foreground
                } else {
                    colors.foreground
                },
                1.0,
            ),
            MOVE_ICON_SIZE,
        ))
        .child(label)
        .text_size(typography.xs().0)
        .test_support();
        if !disabled {
            reset = reset
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.reset_titlebar_buttons(cx)));
        }
        reset
    }
}
