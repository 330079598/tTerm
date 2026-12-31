//! The set toolbar and the section around the rule list and editor: choose the
//! set to edit, add, copy, rename and delete sets, and restore the built-in
//! rules.
//!
//! The selector menus are native dropdowns because a saved configuration may
//! hold up to fifty sets, which a row of buttons could not show. A name dialog
//! or a destructive confirmation is opened here and rendered by
//! [`super::dialogs`].

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, ElementId, FocusHandle, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::keyword_highlight::{
    BUILTIN_HIGHLIGHT_SET_ID, KeywordHighlightConfig, MAX_HIGHLIGHT_RULES,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    CHEVRON_DOWN, COPY, LIST_CHECKS, PENCIL, PLUS, ROTATE_CCW, TRASH_2, icon,
};
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::{
    HIGHLIGHT_ADD_RULE_ID, HIGHLIGHT_DELETE_SET_ID, HIGHLIGHT_DUPLICATE_SET_ID,
    HIGHLIGHT_EDITING_SET_SELECT_ID, HIGHLIGHT_NEW_SET_ID, HIGHLIGHT_RENAME_SET_ID,
    HIGHLIGHT_RESTORE_BUILTIN_ID, HIGHLIGHT_SETS_SECTION_ID, HighlightSetting,
};

const SELECT_WIDTH: f32 = 176.0;

impl HighlightSetting {
    /// Renders the sets section: the toolbar, the rules, the add button and the
    /// selected rule's editor.
    pub(super) fn sets_section(
        &mut self,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let editing = self.editing_set(cx);
        let rule_count = editing.rules.len();
        let mut children: Vec<AnyElement> = vec![self.sets_toolbar(cx)];
        children.push(self.rule_list(cx));
        children.push(self.add_rule_button(rule_count, cx));
        if let Some(rule) = self.selected_rule(cx) {
            children.push(
                div()
                    .rounded(px(8.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .p(px(16.0))
                    .child(self.rule_editor(&rule, cx))
                    .into_any_element(),
            );
        }
        let focus = self.sets_focus.clone();
        settings_section(
            SettingsSectionSpec {
                id: HIGHLIGHT_SETS_SECTION_ID,
                icon: Some(LIST_CHECKS),
                title: self.text(cx, keys::highlight::SETS),
                description: Some(self.text(cx, keys::highlight::SETS_DESC)),
                theme: self.theme,
                typography,
            },
            children,
        )
        .track_focus(&focus)
        .test_support()
    }

    /// The editing-set selector and the five set actions.
    fn sets_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let sets = self.sets(cx);
        let editing = self.editing_set(cx);
        let full = sets.len() >= tterm_core::keyword_highlight::MAX_HIGHLIGHT_SETS;
        let labels: Vec<(String, String)> = sets
            .iter()
            .map(|set| (set.id.clone(), self.set_name(set, cx)))
            .collect();
        let selector = self.set_selector(
            HIGHLIGHT_EDITING_SET_SELECT_ID,
            labels,
            editing.id.clone(),
            self.sets_focus.clone(),
            SetSelector::Editing,
            cx,
        );
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(selector);
        row = row.child(self.icon_button(
            HIGHLIGHT_NEW_SET_ID,
            PLUS,
            self.text(cx, keys::highlight::NEW_SET),
            full || self.saving,
            cx,
            |this, window, cx| this.open_new_set_dialog(window, cx),
        ));
        row = row.child(self.icon_button(
            HIGHLIGHT_DUPLICATE_SET_ID,
            COPY,
            self.text(cx, keys::highlight::DUPLICATE_SET),
            full || self.saving,
            cx,
            |this, window, cx| this.open_duplicate_set_dialog(window, cx),
        ));
        row = row.child(self.icon_button(
            HIGHLIGHT_RENAME_SET_ID,
            PENCIL,
            self.text(cx, keys::highlight::RENAME_SET),
            self.saving,
            cx,
            |this, window, cx| this.open_rename_set_dialog(window, cx),
        ));
        row = row.child(self.icon_button(
            HIGHLIGHT_DELETE_SET_ID,
            TRASH_2,
            self.text(cx, keys::highlight::DELETE_SET),
            sets.len() <= 1 || self.saving,
            cx,
            |this, window, cx| this.open_delete_set_dialog(window, cx),
        ));
        if editing.id == BUILTIN_HIGHLIGHT_SET_ID {
            row = row.child(self.icon_button(
                HIGHLIGHT_RESTORE_BUILTIN_ID,
                ROTATE_CCW,
                self.text(cx, keys::highlight::RESTORE_BUILTIN),
                self.saving,
                cx,
                |this, window, cx| this.open_restore_builtin_dialog(window, cx),
            ));
        }
        row.into_any_element()
    }

    /// The button that appends one empty rule.
    fn add_rule_button(&self, rule_count: usize, cx: &mut Context<Self>) -> AnyElement {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::highlight::ADD_RULE);
        button(
            HIGHLIGHT_ADD_RULE_ID,
            "",
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled: rule_count >= MAX_HIGHLIGHT_RULES || self.saving,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(|| HIGHLIGHT_ADD_RULE_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .action_icon_if(
            rule_count < MAX_HIGHLIGHT_RULES && !self.saving,
            PLUS,
            hsla(colors.foreground, 1.0),
            14.0,
        )
        .child(label)
        .on_click(cx.listener(|this, _, _, cx| this.add_rule(cx)))
        .test_support()
        .into_any_element()
    }

    /// A dropdown over `options`, showing `selected`.
    pub(super) fn set_selector(
        &self,
        id: &'static str,
        options: Vec<(String, String)>,
        selected: String,
        focus: FocusHandle,
        selector: SetSelector,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let current = options
            .iter()
            .find(|(value, _)| *value == selected)
            .map(|(_, label)| label.clone())
            .unwrap_or_default();
        let entity = cx.entity().downgrade();
        let trigger = Button::new(id)
            .h(px(32.0))
            .w(px(SELECT_WIDTH))
            .px(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.input, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .text_size(px(12.0))
            .font_weight(gpui_kit::FontWeight(400.0))
            .accessibility_label(current.clone())
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(div().min_w(px(0.0)).truncate().child(current))
                    .child(icon(CHEVRON_DOWN, hsla(colors.muted_foreground, 1.0), 14.0)),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for (value, label) in &options {
                    let value = value.clone();
                    let checked = value == selected;
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(label.clone()).checked(checked).on_click(
                        move |_, _, app| {
                            let _ = entity.update(app, |this, cx| {
                                this.select_set(selector, value.clone(), cx);
                            });
                        },
                    ));
                }
                menu
            });
        div()
            .id(ElementId::Name(id.into()))
            .debug_selector(move || id.to_string())
            .track_focus(&focus)
            .child(trigger)
    }

    /// One toolbar action, drawn as an outlined icon button.
    fn icon_button(
        &self,
        id: &'static str,
        glyph: &'static [u8],
        label: String,
        disabled: bool,
        cx: &mut Context<Self>,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let colors = self.theme.colors;
        button(
            id,
            "",
            Variant::Outline,
            ButtonSize::IconSm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .debug_selector(move || id.to_string())
        .role(Role::Button)
        .aria_label(label)
        .action_icon_if(!disabled, glyph, hsla(colors.foreground, 1.0), 14.0)
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .test_support()
        .into_any_element()
    }
}

impl HighlightSetting {
    /// Shows `set_id`'s rules and clears the rule selection.
    pub(super) fn select_editing_set(&mut self, set_id: String, cx: &mut Context<Self>) {
        if self.editing_set_id == set_id {
            return;
        }
        self.editing_set_id = set_id;
        self.selected_rule_id = None;
        self.pattern_synced = None;
        self.selection_synced = None;
        cx.notify();
    }

    /// Saves `set_id` as the default set.
    pub(super) fn select_default_set(&mut self, set_id: String, cx: &mut Context<Self>) {
        self.edit(cx, |current| KeywordHighlightConfig {
            default_set: set_id.clone(),
            ..current.clone()
        });
    }

    /// Saves the choice of the selector a menu item came from.
    fn select_set(&mut self, selector: SetSelector, set_id: String, cx: &mut Context<Self>) {
        match selector {
            SetSelector::Default => self.select_default_set(set_id, cx),
            SetSelector::Editing => self.select_editing_set(set_id, cx),
        }
    }

    /// Saves whether highlighting applies to every terminal tab.
    pub(super) fn toggle_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.edit(cx, |current| KeywordHighlightConfig {
            enabled,
            ..current.clone()
        });
    }

    /// Saves whether full-screen programs are highlighted too.
    pub(super) fn toggle_alternate_screen(
        &mut self,
        alternate_screen: bool,
        cx: &mut Context<Self>,
    ) {
        self.edit(cx, |current| KeywordHighlightConfig {
            alternate_screen,
            ..current.clone()
        });
    }
}

/// The set selector a click on a menu item edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetSelector {
    /// The default set every connection without a choice uses.
    Default,
    /// The set whose rules the page lists.
    Editing,
}
