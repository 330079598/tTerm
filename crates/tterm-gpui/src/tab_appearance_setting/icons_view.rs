//! Rendering for the Tab icons group: the two switches and one row per shell.
//!
//! A shell's row shows the icon its tabs would show and a Change button that
//! opens that shell's picker in place, the way the reference page keeps one
//! editing state at a time. The picker is a child [`TabIconPicker`] entity, so
//! its colour row and its option grid repaint on their own.

use gpui_kit::TestSupportExt as _;
use gpui_kit::{Context, Div, ElementId, FocusHandle, SharedString, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::workspace::tab_icons::{
    apply_tab_icon_style, built_in_shell_icon, shell_display_name,
};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::SHAPES;
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;
use crate::tab_icon_picker::{TabIconChangeHandler, TabIconPickerProps};

/// The size a shell's row draws its icon at, matching the reference's
/// `size={14}`.
const SHELL_GLYPH: f32 = 14.0;

/// One row whose trailing control is a switch.
struct SwitchRow {
    row_id: &'static str,
    switch_id: &'static str,
    title: String,
    description: String,
    checked: bool,
    focus: FocusHandle,
    setter: fn(&mut TabAppearanceSetting, bool, &mut Context<TabAppearanceSetting>),
}

impl TabAppearanceSetting {
    /// The Tab icons group: whether icons show, whether an agent's logo shows,
    /// and one row per shell.
    pub(super) fn icons_section(
        &mut self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let mut rows = vec![
            self.icons_switch_row(values, typography, cx)
                .into_any_element(),
        ];
        if values.icons.enabled {
            rows.push(
                self.icons_agents_row(values, typography, cx)
                    .into_any_element(),
            );
            rows.push(
                self.icons_shells_row(values, typography, cx)
                    .into_any_element(),
            );
        }
        settings_section(
            SettingsSectionSpec {
                id: ICONS_SECTION_ID,
                icon: Some(SHAPES),
                title: self.text(cx, keys::tab_appearance::TAB_ICONS_TITLE),
                description: Some(self.text(cx, keys::tab_appearance::TAB_ICONS_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    /// The switch that turns tab icons on and off.
    fn icons_switch_row(
        &self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.switch_row(
            SwitchRow {
                row_id: ICONS_SHOW_ROW_ID,
                switch_id: ICONS_SHOW_SWITCH_ID,
                title: self.text(cx, keys::tab_appearance::TAB_ICONS_SHOW),
                description: self.text(cx, keys::tab_appearance::TAB_ICONS_SHOW_DESC),
                checked: values.icons.enabled,
                focus: self.icons_show_focus.clone(),
                setter: TabAppearanceSetting::set_icons_enabled,
            },
            typography,
            cx,
        )
    }

    /// The switch that shows the running agent's logo in place of the shell's.
    fn icons_agents_row(
        &self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.switch_row(
            SwitchRow {
                row_id: ICONS_AGENTS_ROW_ID,
                switch_id: ICONS_AGENTS_SWITCH_ID,
                title: self.text(cx, keys::tab_appearance::TAB_ICONS_AGENTS),
                description: self.text(cx, keys::tab_appearance::TAB_ICONS_AGENTS_DESC),
                checked: values.icons.agents,
                focus: self.icons_agents_focus.clone(),
                setter: TabAppearanceSetting::set_icons_agents,
            },
            typography,
            cx,
        )
    }

    fn switch_row(
        &self,
        row: SwitchRow,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let SwitchRow {
            row_id,
            switch_id,
            title,
            description,
            checked,
            focus,
            setter,
        } = row;
        let label = title.clone();
        let entity = cx.entity().downgrade();
        let control = switch(
            switch_id,
            SwitchState {
                checked,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| setter(this, next, cx));
            },
        )
        .track_focus(&focus)
        .flex_shrink_0()
        .debug_selector(move || switch_id.to_string())
        .accessibility_label(label);
        settings_row(SettingsRowSpec {
            id: row_id,
            title,
            description: Some(description),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }

    /// The row that lists every shell, each with the icon its tabs show.
    fn icons_shells_row(
        &mut self,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let shells = self.shells(values);
        let mut list = div().id(ICONS_SHELLS_LIST_ID).flex().flex_col();
        for (index, shell) in shells.iter().enumerate() {
            list = list.child(self.shell_row(shell, values, typography, index > 0, cx));
        }
        // Observation wraps the list after its rows, so the tracked focus
        // lands on the observed element and a test can read it.
        let list = list.test_support().track_focus(&self.icons_shells_focus);
        settings_row(SettingsRowSpec {
            id: ICONS_SHELLS_ROW_ID,
            title: self.text(cx, keys::tab_appearance::TAB_ICONS_BY_SHELL),
            description: Some(self.text(cx, keys::tab_appearance::TAB_ICONS_BY_SHELL_DESC)),
            icon: None,
            action: None,
            body: Some(list.into_any_element()),
            theme: self.theme,
            typography,
        })
    }

    /// One shell: the icon its tabs show, its name, the button that opens its
    /// picker, and the picker itself while it is open.
    fn shell_row(
        &self,
        shell: &str,
        values: &TabAppearanceValues,
        typography: UiTypography,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (font_size, line_height) = typography.xs();
        let open = self.icons.editing.as_deref() == Some(shell);
        // The open shell shows what its picker shows, which is the pick the
        // user just made even while its write is still in flight.
        let saved = match self.icons.picker.as_ref().filter(|_| open) {
            Some(picker) => picker.read(cx).value().cloned(),
            None => saved_shell_style(&values.icons, shell),
        };
        let inherited = built_in_shell_icon(shell);
        let shown = apply_tab_icon_style(&inherited, saved.as_ref());
        let glyph = tab_icon_glyph(TabIconGlyphProps {
            icon: &shown.icon,
            color: &shown.color,
            fallback_color: hsla(colors.foreground, 1.0),
            size: SHELL_GLYPH,
            local_badge: false,
            badge_fg: hsla(colors.foreground, 1.0),
            badge_bg: hsla(colors.background, 1.0),
        });
        let row_id = format!("{ICONS_SHELL_ROW_PREFIX}{shell}");
        let mut row = div()
            .id(ElementId::Name(row_id.into()))
            .flex()
            .flex_col()
            .py(px(8.0))
            .when(divided, |this| {
                this.border_t(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(glyph)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(font_size)
                            .line_height(line_height)
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(shell_display_name(shell)),
                    )
                    .child(self.shell_edit_button(shell, open, cx)),
            );
        if open && let Some(picker) = &self.icons.picker {
            row = row.child(div().mt(px(12.0)).pl(px(24.0)).child(picker.clone()));
        }
        row.test_support()
    }

    /// The Change button of one shell, which reads Done while its picker is
    /// open.
    fn shell_edit_button(
        &self,
        shell: &str,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let label = if open {
            self.text(cx, keys::tab_appearance::TAB_ICONS_DONE)
        } else {
            self.text(cx, keys::tab_appearance::TAB_ICONS_CHANGE)
        };
        let debug_id = format!("{ICONS_SHELL_EDIT_PREFIX}{shell}");
        let selector = debug_id.clone();
        let picked = shell.to_string();
        button(
            ElementId::Name(debug_id.into()),
            label,
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled: self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || selector)
        .flex_shrink_0()
        .aria_expanded(open)
        .when(!self.saving, |this| this.cursor_pointer())
        .on_click(cx.listener(move |this, _, _, cx| this.toggle_shell_editor(picked.clone(), cx)))
        .test_support()
    }

    /// Builds the picker of `shell` over the built-in look it inherits.
    pub(super) fn shell_picker(
        &self,
        shell: String,
        value: Option<TabIconStyle>,
        cx: &mut Context<Self>,
    ) -> Entity<TabIconPicker> {
        let typography = self.typography(cx);
        let owner = cx.entity().downgrade();
        let reported = shell.clone();
        let on_change: TabIconChangeHandler = std::rc::Rc::new(move |style, app| {
            // A pick whose section is already gone has nothing to update.
            let _ = owner.update(app, |this, cx| {
                this.set_shell_style(reported.clone(), style, cx);
            });
        });
        let props = TabIconPickerProps {
            id_prefix: SharedString::from(format!("{SHELL_PICKER_PREFIX}{shell}")),
            value,
            inherited: built_in_shell_icon(&shell),
            reset_label: SharedString::from(
                self.text(cx, keys::tab_appearance::TAB_ICONS_RESET_SHELL),
            ),
            locale: self.locale.clone(),
            theme: self.theme,
            typography,
            on_change,
        };
        cx.new(|cx| TabIconPicker::new(props, cx))
    }

    /// Rebuilds the open picker when the palette, the scale or the saved
    /// choice changes, so it never draws an icon the configuration dropped.
    pub(super) fn sync_shell_picker(
        &mut self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) {
        let Some(shell) = self.icons.editing.clone() else {
            return;
        };
        let Some(picker) = self.icons.picker.clone() else {
            return;
        };
        let typography = self.typography(cx);
        let saved = saved_shell_style(&values.icons, &shell);
        let inherited = built_in_shell_icon(&shell);
        let theme = self.theme;
        picker.update(cx, |picker, cx| {
            picker.set_theme(theme, typography, cx);
            picker.set_inherited(inherited, cx);
        });
        // A pick is reported before its write lands, so the picker follows the
        // saved choice only once the configuration actually changed.
        if self.icons.synced != saved {
            let next = saved.clone();
            picker.update(cx, |picker, cx| picker.set_value(next, cx));
            self.icons.synced = saved;
        }
    }
}
