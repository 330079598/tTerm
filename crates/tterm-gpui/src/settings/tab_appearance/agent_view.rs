//! Rendering for the AI agent badge group: the animation while the agent
//! works, the mark while it waits, and the colour of each.
//!
//! Every choice is a radio button that draws the badge as a tab would, so the
//! comparison is between moving samples rather than between names. The two
//! colour rows are child [`ColorSwatches`] entities, rebuilt when the palette
//! or the interface scale changes and kept in line with the saved colour on
//! every frame. The crab keeps its own colours, so choosing it hides the row.

use std::rc::Rc;

use gpui_kit::TestSupportExt as _;
use gpui_kit::{
    AnyElement, App, Context, Div, ElementId, Entity, IntoElement, Role, SharedString, Stateful,
    div, px,
};
use tterm_core::config::tab_agent_indicator::TabAgentIndicatorConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::keys::tab_appearance::{waiting_style_key, working_style_key};
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab_agent_indicator::{
    TAB_AGENT_WAITING_STYLES, TAB_AGENT_WORKING_STYLES, TabAgentWaitingStyle, TabAgentWorkingStyle,
};
use tterm_ui::components::agent_badge::{
    AgentActivity, TabAgentBadgeProps, WaitingStyle, tab_agent_badge,
};
use tterm_ui::components::color_swatches::{
    ColorChangeHandler, ColorSwatches, ColorSwatchesProps, TAB_ICON_COLORS,
};
use tterm_ui::components::icons::BOT;
use tterm_ui::components::settings_layout::{
    SettingsRowSpec, SettingsSectionSpec, settings_row, settings_section,
};
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::*;
use crate::tab_icon_picker::color_picker_labels;

/// `gap-1.5` between the choices of a style group.
const CHOICE_GAP: f32 = 6.0;
/// `h-3`, the height of the sample beside a choice's name.
const SAMPLE: f32 = 12.0;
/// The empty colour's dot, `h-4 w-4` in the reference swatches.
const THEME_DOT: f32 = 16.0;

/// One choice of a style group: the badge as a tab draws it and its name.
struct BadgeOption {
    debug_id: String,
    label: String,
    active: bool,
    badge: AnyElement,
    choice: AgentChoice,
    style: &'static str,
}

impl AgentBadges {
    /// Builds both colour rows of the badge, which report into `setting`.
    pub(super) fn new(
        values: &TabAgentIndicatorConfig,
        theme: Theme,
        typography: UiTypography,
        locale: &Entity<Locale>,
        cx: &mut Context<TabAppearanceSetting>,
    ) -> Self {
        Self {
            working: color_row(
                AgentChoice::Working,
                &values.working_color,
                theme,
                typography,
                locale,
                cx,
            ),
            waiting: color_row(
                AgentChoice::Waiting,
                &values.waiting_color,
                theme,
                typography,
                locale,
                cx,
            ),
            replay: 0,
            seen: values.waiting_color.clone(),
            built: (theme, typography),
        }
    }

    /// The colour row of `choice`.
    fn row(&self, choice: AgentChoice) -> Entity<ColorSwatches> {
        match choice {
            AgentChoice::Working => self.working.clone(),
            AgentChoice::Waiting => self.waiting.clone(),
        }
    }
}

impl TabAppearanceSetting {
    /// The AI agent badge group: the working animation and the waiting mark.
    pub(super) fn agent_section(
        &mut self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let typography = self.typography(cx);
        let rows = vec![
            self.agent_row(AgentChoice::Working, values, typography, cx)
                .into_any_element(),
            self.agent_row(AgentChoice::Waiting, values, typography, cx)
                .into_any_element(),
        ];
        settings_section(
            SettingsSectionSpec {
                id: AGENT_SECTION_ID,
                icon: Some(BOT),
                title: self.text(cx, keys::tab_appearance::AGENT_INDICATOR_TITLE),
                description: Some(self.text(cx, keys::tab_appearance::AGENT_INDICATOR_DESC)),
                theme: self.theme,
                typography,
            },
            rows,
        )
        .test_support()
    }

    /// One row of the group: its title, the description, the style choices and
    /// the colour they draw in.
    fn agent_row(
        &self,
        choice: AgentChoice,
        values: &TabAppearanceValues,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (row_id, title, description) = match choice {
            AgentChoice::Working => (
                AGENT_WORKING_ROW_ID,
                keys::tab_appearance::AGENT_INDICATOR_WORKING,
                keys::tab_appearance::AGENT_INDICATOR_WORKING_DESC,
            ),
            AgentChoice::Waiting => (
                AGENT_WAITING_ROW_ID,
                keys::tab_appearance::AGENT_INDICATOR_WAITING,
                keys::tab_appearance::AGENT_INDICATOR_WAITING_DESC,
            ),
        };
        settings_row(SettingsRowSpec {
            id: row_id,
            title: self.text(cx, title),
            description: Some(self.text(cx, description)),
            icon: None,
            action: None,
            body: Some(self.agent_choices(choice, values, cx)),
            theme: self.theme,
            typography,
        })
    }

    /// The style choices of one activity, with the colour row below them.
    fn agent_choices(
        &self,
        choice: AgentChoice,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (group_id, focus, current) = match choice {
            AgentChoice::Working => (
                AGENT_WORKING_GROUP_ID,
                &self.agent_working_focus,
                values.agent.working.clone(),
            ),
            AgentChoice::Waiting => (
                AGENT_WAITING_GROUP_ID,
                &self.agent_waiting_focus,
                values.agent.waiting.clone(),
            ),
        };
        let mut group = self.choices_group(group_id, cx);
        for option in self.badge_options(choice, values, &current, cx) {
            group = group.child(self.badge_option(option, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            // Observation wraps the group after its choices, so the tracked
            // focus lands on the observed element and a test can read it.
            .child(group.test_support().track_focus(focus))
            .child(self.color_block(choice, &current, cx))
            .into_any_element()
    }

    /// The radio group the choices of one activity sit in.
    fn choices_group(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .flex_wrap()
            .gap(px(CHOICE_GAP))
            .role(Role::RadioGroup)
            .aria_label(self.text(cx, keys::tab_appearance::AGENT_INDICATOR_STYLE))
    }

    /// Every choice of `choice`'s activity, as a tab would draw it.
    fn badge_options(
        &self,
        choice: AgentChoice,
        values: &TabAppearanceValues,
        current: &str,
        cx: &App,
    ) -> Vec<BadgeOption> {
        let colors = self.theme.colors;
        match choice {
            AgentChoice::Working => TAB_AGENT_WORKING_STYLES
                .iter()
                .map(|style| {
                    let id = working_id(*style);
                    let debug_id = format!("{AGENT_WORKING_OPTION_PREFIX}{id}");
                    let badge = tab_agent_badge(TabAgentBadgeProps {
                        id: ElementId::Name(debug_id.clone().into()),
                        activity: AgentActivity::Processing,
                        working_style: WorkingStyle::from_id(id),
                        waiting_style: WaitingStyle::Bars,
                        color: &values.agent.working_color,
                        primary_color: hsla(colors.primary, 1.0),
                        warning_color: hsla(colors.warning, 1.0),
                        label: SharedString::default(),
                        replay_nonce: 0,
                    });
                    BadgeOption {
                        debug_id,
                        label: self.style_label(cx, working_style_key(id), id),
                        active: current == id,
                        badge,
                        choice,
                        style: id,
                    }
                })
                .collect(),
            AgentChoice::Waiting => TAB_AGENT_WAITING_STYLES
                .iter()
                .map(|style| {
                    let id = waiting_id(*style);
                    let debug_id = format!("{AGENT_WAITING_OPTION_PREFIX}{id}");
                    let badge = tab_agent_badge(TabAgentBadgeProps {
                        id: ElementId::Name(debug_id.clone().into()),
                        activity: AgentActivity::Waiting,
                        working_style: WorkingStyle::Ring,
                        waiting_style: WaitingStyle::from_id(id),
                        color: &values.agent.waiting_color,
                        primary_color: hsla(colors.primary, 1.0),
                        warning_color: hsla(colors.warning, 1.0),
                        label: SharedString::default(),
                        replay_nonce: self.agent.replay,
                    });
                    BadgeOption {
                        debug_id,
                        label: self.style_label(cx, waiting_style_key(id), id),
                        active: current == id,
                        badge,
                        choice,
                        style: id,
                    }
                })
                .collect(),
        }
    }

    /// The catalogue's name for a style, or its id when the catalogue has none.
    fn style_label(&self, cx: &App, key: Option<TranslationKey>, id: &str) -> String {
        key.map(|key| self.text(cx, key))
            .unwrap_or_else(|| id.to_string())
    }

    /// One style choice: the moving sample beside its name.
    fn badge_option(
        &self,
        option: BadgeOption,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let colors = self.theme.colors;
        let (font_size, line_height) = self.typography(cx).xs();
        let BadgeOption {
            debug_id,
            label,
            active,
            badge,
            choice,
            style,
        } = option;
        let selector = debug_id.clone();
        let accessible = label.clone();
        div()
            .id(ElementId::Name(debug_id.into()))
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if active {
                    colors.primary
                } else {
                    colors.border
                },
                if active { 0.5 } else { 1.0 },
            ))
            .when(active, |this| this.bg(hsla(colors.primary, 0.1)))
            .hover(|this| this.bg(hsla(colors.muted, 0.6)))
            .cursor_pointer()
            .role(Role::RadioButton)
            .aria_selected(active)
            .aria_label(accessible)
            .child(div().flex().items_center().h(px(SAMPLE)).child(badge))
            .child(
                div()
                    .text_size(font_size)
                    .line_height(line_height)
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(label),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_agent_style(choice, style, cx);
            }))
            .test_support()
    }

    /// The colour row of one activity, or the note that the crab keeps its own
    /// colours.
    fn color_block(
        &self,
        choice: AgentChoice,
        current: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let colors = self.theme.colors;
        let (font_size, line_height) = self.typography(cx).xs();
        let note = div()
            .text_size(font_size)
            .line_height(line_height)
            .text_color(hsla(colors.muted_foreground, 1.0));
        if current == CRAB {
            return note
                .child(self.text(cx, keys::tab_appearance::AGENT_INDICATOR_CRAB_COLORS))
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(note.child(self.text(cx, keys::tab_appearance::AGENT_INDICATOR_COLOR)))
            .child(self.agent.row(choice))
            .into_any_element()
    }

    /// Brings the badge's colour rows in line with the palette, the scale and
    /// the saved colours before they are drawn.
    ///
    /// The counter that replays the waiting mark moves with the colour, the way
    /// the reference page's `key={color}` restarts the animation.
    pub(super) fn sync_agent_colors(
        &mut self,
        values: &TabAppearanceValues,
        cx: &mut Context<Self>,
    ) {
        let typography = self.typography(cx);
        if self.agent.built != (self.theme, typography) {
            self.agent = AgentBadges::new(&values.agent, self.theme, typography, &self.locale, cx);
        }
        let working = values.agent.working_color.clone();
        self.agent
            .working
            .update(cx, |row, cx| row.set_value(&working, cx));
        let waiting = values.agent.waiting_color.clone();
        self.agent
            .waiting
            .update(cx, |row, cx| row.set_value(&waiting, cx));
        if self.agent.seen != waiting {
            self.agent.seen = waiting;
            self.agent.replay = self.agent.replay.wrapping_add(1);
        }
    }
}

/// Builds the colour row of one badge, reporting every pick into `choice`.
fn color_row(
    choice: AgentChoice,
    value: &str,
    theme: Theme,
    typography: UiTypography,
    locale: &Entity<Locale>,
    cx: &mut Context<TabAppearanceSetting>,
) -> Entity<ColorSwatches> {
    let colors = theme.colors;
    let (id, tint) = match choice {
        AgentChoice::Working => (AGENT_WORKING_COLOR_ID, hsla(colors.primary, 1.0)),
        AgentChoice::Waiting => (AGENT_WAITING_COLOR_ID, hsla(colors.warning, 1.0)),
    };
    let empty_preview: Rc<dyn Fn() -> AnyElement> = Rc::new(move || {
        div()
            .flex_none()
            .size(px(THEME_DOT))
            .rounded_full()
            .bg(tint)
            .into_any_element()
    });
    let owner = cx.entity().downgrade();
    let on_change: ColorChangeHandler = Rc::new(move |color, app| {
        let color = color.to_string();
        // A pick whose section is already gone has nothing to update.
        let _ = owner.update(app, |this, cx| this.set_agent_color(choice, &color, cx));
    });
    let props = ColorSwatchesProps {
        id: SharedString::from(id),
        value: SharedString::from(value),
        colors: TAB_ICON_COLORS
            .iter()
            .map(|color| SharedString::from(*color))
            .collect(),
        label: SharedString::from(label(
            locale,
            cx,
            keys::tab_appearance::AGENT_INDICATOR_COLOR,
        )),
        empty_label: SharedString::from(label(
            locale,
            cx,
            keys::tab_appearance::AGENT_INDICATOR_THEME_COLOR,
        )),
        empty_preview: Some(empty_preview),
        custom_label: SharedString::from(label(
            locale,
            cx,
            keys::tab_appearance::AGENT_INDICATOR_CUSTOM_COLOR,
        )),
        picker_labels: color_picker_labels(locale, cx),
        on_change,
        theme,
        typography,
    };
    cx.new(|cx| ColorSwatches::new(props, cx))
}

/// The catalogue's text for `key`, or the key itself when the catalogue cannot
/// answer.
fn label(locale: &Entity<Locale>, cx: &App, key: TranslationKey) -> String {
    locale.read(cx).text(key).unwrap_or_else(|error| {
        eprintln!("tterm-gpui: failed to translate an AI agent badge label: {error}");
        key.as_str().to_string()
    })
}

/// The id the working animation is stored under.
fn working_id(style: TabAgentWorkingStyle) -> &'static str {
    match style {
        TabAgentWorkingStyle::Ring => "ring",
        TabAgentWorkingStyle::Disc => "disc",
        TabAgentWorkingStyle::Comet => "comet",
        TabAgentWorkingStyle::Orbit => "orbit",
        TabAgentWorkingStyle::Pulse => "pulse",
        TabAgentWorkingStyle::Dots => "dots",
        TabAgentWorkingStyle::Braille => "braille",
        TabAgentWorkingStyle::Crab => CRAB,
        TabAgentWorkingStyle::Logo => "logo",
    }
}

/// The id the waiting mark is stored under.
fn waiting_id(style: TabAgentWaitingStyle) -> &'static str {
    match style {
        TabAgentWaitingStyle::Bars => "bars",
        TabAgentWaitingStyle::Ring => "ring",
        TabAgentWaitingStyle::Still => "still",
        TabAgentWaitingStyle::Crab => CRAB,
        TabAgentWaitingStyle::Logo => "logo",
    }
}
