//! The Tab Appearance settings sections: how wide a tab is, whether it shows a
//! tooltip on hover, whether tabs show icons, which icon each shell shows, and
//! how the AI agent badge looks.
//!
//! Every control saves as soon as it changes, the way the reference page does,
//! so the sections keep no Save button and no draft except the standard-width
//! field. That field commits on Enter and on blur: a number is clamped into
//! [`TAB_STANDARD_WIDTH_RANGE`], and a value that is not a number restores the
//! saved width without writing, exactly as the reference page does. A write in
//! flight keeps the route open ([`TabAppearanceSetting::can_close`]) and
//! disables the controls until it reports back. A failed write shows the
//! writer's message and leaves the saved values alone, because the
//! configuration snapshot only changes after the strict config file accepted
//! the edit.
//!
//! Two parts of the page own child entities: the icon picker of the shell
//! being edited and the badge's two colour rows. They are built here and kept
//! in line with the palette, the interface scale and the saved values on every
//! frame, so no child shows a value the configuration no longer holds.
//!
//! The standard-width [`InputState`] needs a [`Window`], but the settings route
//! builds this entity before the page is shown, so the field is created on the
//! first [`TabAppearanceSetting::open_page`].

use std::collections::BTreeMap;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FocusHandle, Subscription, Window};
use tterm_core::config::AppConfig;
use tterm_core::config::limits::TAB_STANDARD_WIDTH_RANGE;
use tterm_core::config::tab_agent_indicator::TabAgentIndicatorConfig;
use tterm_core::config::tab_appearance_file::TabAppearanceEdit;
use tterm_core::config::tab_icons::TabIconConfig;
use tterm_core::config::titlebar_buttons::TitleBarButtonEntry;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::workspace::tab_icons::TabIconStyle;
use tterm_ui::components::color_swatches::ColorSwatches;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

mod agent_view;
mod icons_view;
mod shells;
mod switch_row;
mod toolbar_buttons;
mod toolbar_buttons_view;
mod view;

#[cfg(test)]
mod tests;

use crate::config_state::ConfigState;
use crate::locale::Locale;
use crate::tab_icon_picker::TabIconPicker;
use shells::{found_shell_names, saved_shell_style, saved_style, shells_for_host};

/// The section, its three groups and the controls the route tests look up.
pub(crate) const SECTION_ID: &str = "settings-appearance-tabs";
pub(crate) const ERROR_ID: &str = "settings-appearance-tabs-error";
pub(crate) const WIDTH_SECTION_ID: &str = "settings-tab-width";
pub(crate) const WIDTH_ADAPTIVE_ID: &str = "settings-tab-width-adaptive";
pub(crate) const WIDTH_STANDARD_ID: &str = "settings-tab-width-standard";
pub(crate) const STANDARD_WIDTH_ROW_ID: &str = "settings-tab-standard-width";
pub(crate) const STANDARD_WIDTH_INPUT_ID: &str = "settings-tab-standard-width-input";
pub(crate) const TOOLTIP_SECTION_ID: &str = "settings-tab-hover-tooltip";
pub(crate) const TOOLTIP_ROW_ID: &str = "settings-tab-hover-tooltip-row";
pub(crate) const TOOLTIP_SWITCH_ID: &str = "settings-tab-hover-tooltip-switch";
pub(crate) const STYLE_SECTION_ID: &str = "settings-tab-style";
pub(crate) const STYLE_CARDS_ID: &str = "settings-tab-style-cards";
pub(crate) const STYLE_FLOATING_ID: &str = "settings-tab-style-floating";
pub(crate) const ACTIVE_INDICATOR_ROW_ID: &str = "settings-tab-active-indicator-row";
pub(crate) const ACTIVE_INDICATOR_SWITCH_ID: &str = "settings-tab-active-indicator-switch";
pub(crate) const ICONS_SECTION_ID: &str = "settings-tab-icons";
pub(crate) const ICONS_SHOW_ROW_ID: &str = "settings-tab-icons-row";
pub(crate) const ICONS_SHOW_SWITCH_ID: &str = "settings-tab-icons-show-switch";
pub(crate) const ICONS_AGENTS_ROW_ID: &str = "settings-tab-icons-agents";
pub(crate) const ICONS_AGENTS_SWITCH_ID: &str = "settings-tab-icons-agents-switch";
pub(crate) const ICONS_SHELLS_ROW_ID: &str = "settings-tab-icons-shells";
pub(crate) const ICONS_SHELLS_LIST_ID: &str = "settings-tab-icons-shells-list";
/// The debug selector of one shell's row, and of its Change button, followed
/// by the shell's key.
pub(crate) const ICONS_SHELL_ROW_PREFIX: &str = "settings-tab-icons-shell-";
pub(crate) const ICONS_SHELL_EDIT_PREFIX: &str = "settings-tab-icons-shell-edit-";
/// The debug selector prefix of one shell's inline picker.
pub(crate) const SHELL_PICKER_PREFIX: &str = "settings-shell-icon-";
pub(crate) const AGENT_SECTION_ID: &str = "settings-tab-agent-indicator";
pub(crate) const AGENT_WORKING_ROW_ID: &str = "settings-agent-working-row";
pub(crate) const AGENT_WORKING_GROUP_ID: &str = "settings-agent-working-styles";
pub(crate) const AGENT_WAITING_ROW_ID: &str = "settings-agent-waiting-row";
pub(crate) const AGENT_WAITING_GROUP_ID: &str = "settings-agent-waiting-styles";
/// The debug selector of one working or waiting style, followed by its id.
pub(crate) const AGENT_WORKING_OPTION_PREFIX: &str = "settings-agent-working-";
pub(crate) const AGENT_WAITING_OPTION_PREFIX: &str = "settings-agent-waiting-";
pub(crate) const AGENT_WORKING_COLOR_ID: &str = "settings-agent-working-color";
pub(crate) const AGENT_WAITING_COLOR_ID: &str = "settings-agent-waiting-color";

/// The stored width mode that gives every tab the same width.
const STANDARD_WIDTH_MODE: &str = "standard";

/// The stored tab style that blends inactive tabs into the title bar.
const FLOATING_TAB_STYLE: &str = "floating";

/// The style id of the crab, the one style that keeps its own colours.
const CRAB: &str = "crab";

/// The saved choices the sections render, read once per frame.
///
/// The mode is kept as the stored string; the reference page treats every
/// value other than `"standard"` as the adaptive choice, so the section shows
/// an active option even for a value this version does not know.
#[derive(Clone, Debug, PartialEq)]
struct TabAppearanceValues {
    /// How wide a tab is: `"adaptive"` or `"standard"`.
    width_mode: String,
    /// The width every tab shares in standard mode, in pixels.
    standard_width: u16,
    /// Whether a tab shows its full title and connection in a tooltip while the
    /// pointer rests on it.
    hover_tooltip: bool,
    /// Whether the active tab shows the horizontal indicator bar along its top
    /// edge.
    active_indicator: bool,
    /// Visual style of tabs in the title bar: `"cards"` or `"floating"`.
    tab_style: String,
    /// Whether a tab shows an icon, whether it shows an agent's logo, and the
    /// look chosen for each shell.
    icons: TabIconConfig,
    /// How a tab shows an agent at work in it or waiting for the user.
    agent: TabAgentIndicatorConfig,
    /// The title bar buttons, their zones and their order.
    titlebar_buttons: Vec<TitleBarButtonEntry>,
}

impl From<&AppConfig> for TabAppearanceValues {
    fn from(config: &AppConfig) -> Self {
        Self {
            width_mode: config.tab_width_mode.clone(),
            standard_width: config.tab_standard_width,
            hover_tooltip: config.tab_hover_tooltip,
            active_indicator: config.tab_active_indicator,
            tab_style: config.tab_style.clone(),
            icons: config.tab_icons.clone(),
            agent: config.tab_agent_indicator.clone(),
            titlebar_buttons: config.titlebar_buttons.clone(),
        }
    }
}

/// Which of the badge's two activities a change applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentChoice {
    /// The animation while the agent works.
    Working,
    /// The mark while the agent waits on the user.
    Waiting,
}

/// The shell whose inline icon picker is open, and the picker itself.
#[derive(Default)]
struct ShellIcons {
    /// The key of the shell whose picker is open. Only one picker is open at a
    /// time, as the reference page's single editing state allows.
    editing: Option<String>,
    /// The picker the open shell shows.
    picker: Option<Entity<TabIconPicker>>,
    /// The saved choice the picker was last brought in line with, so a pick
    /// still being written is not undone by the next frame.
    synced: Option<TabIconStyle>,
}

/// The badge's two colour rows and the counter that replays its waiting mark.
struct AgentBadges {
    /// The colour row of the working badge.
    working: Entity<ColorSwatches>,
    /// The colour row of the waiting badge.
    waiting: Entity<ColorSwatches>,
    /// How many times the waiting colour changed. The waiting mark keys its
    /// animation on it, so the ripple and the knock play from the start again.
    replay: u64,
    /// The waiting colour `replay` was last counted for.
    seen: String,
    /// The palette and scale the rows were built with.
    built: (Theme, UiTypography),
}

/// The Tab preferences of the Appearance page, saved one change at a time.
pub(crate) struct TabAppearanceSetting {
    config: Entity<ConfigState>,
    locale: Entity<Locale>,
    theme: Theme,
    saving: bool,
    error: Option<String>,
    open: bool,
    width_input: Option<Entity<InputState>>,
    _width_events: Option<Subscription>,
    _width_observer: Option<Subscription>,
    width_mode_focus: FocusHandle,
    tooltip_show_focus: FocusHandle,
    tab_style_focus: FocusHandle,
    active_indicator_show_focus: FocusHandle,
    icons_show_focus: FocusHandle,
    icons_agents_focus: FocusHandle,
    icons_shells_focus: FocusHandle,
    agent_working_focus: FocusHandle,
    agent_waiting_focus: FocusHandle,
    titlebar_buttons_focus: FocusHandle,
    /// The shells this machine runs, which the icon list adds to its
    /// platform's own.
    shell_names: Vec<String>,
    icons: ShellIcons,
    agent: AgentBadges,
}

impl TabAppearanceSetting {
    /// Creates the section over the shared configuration and locale.
    ///
    /// Both entities are observed, so a change another surface wrote — a new
    /// width mode, a width edit from the tab strip's menu, a language switch —
    /// repaints every control without the section keeping a copy.
    pub(crate) fn new(
        config: Entity<ConfigState>,
        locale: Entity<Locale>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&config, |this, _, cx| {
            this.shell_names = found_shell_names(this.config.read(cx).config());
            cx.notify();
        })
        .detach();
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        let (typography, shell_names, saved_agent) = {
            let saved = config.read(cx).config();
            (
                UiTypography::for_scale(saved.ui_scale_percent),
                found_shell_names(saved),
                saved.tab_agent_indicator.clone(),
            )
        };
        let agent = AgentBadges::new(&saved_agent, theme, typography, &locale, cx);
        Self {
            config,
            locale,
            theme,
            saving: false,
            error: None,
            open: false,
            width_input: None,
            _width_events: None,
            _width_observer: None,
            width_mode_focus: cx.focus_handle(),
            tooltip_show_focus: cx.focus_handle(),
            tab_style_focus: cx.focus_handle(),
            active_indicator_show_focus: cx.focus_handle(),
            icons_show_focus: cx.focus_handle(),
            icons_agents_focus: cx.focus_handle(),
            icons_shells_focus: cx.focus_handle(),
            agent_working_focus: cx.focus_handle(),
            agent_waiting_focus: cx.focus_handle(),
            titlebar_buttons_focus: cx.focus_handle(),
            shell_names,
            icons: ShellIcons::default(),
            agent,
        }
    }

    /// Replaces the interface palette without touching a write in flight.
    ///
    /// The child entities follow on the next frame, where the palette and the
    /// scale are compared before anything is rebuilt.
    pub(crate) fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Shows the section for this settings visit with the saved values.
    ///
    /// The standard-width field is created here because it needs a window; a
    /// second call for the same visit keeps the user's draft.
    pub(crate) fn open_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            return;
        }
        self.open = true;
        self.error = None;
        self.shell_names = found_shell_names(self.config.read(cx).config());
        let initial = self.config.read(cx).config().tab_standard_width.to_string();
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |state, cx| state.set_value(initial, window, cx));
        let events = cx.subscribe_in(&input, window, |this, _input, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                this.commit_standard_width(window, cx);
            }
        });
        let observer = cx.observe(&input, |_, _, cx| cx.notify());
        self.width_input = Some(input);
        self._width_events = Some(events);
        self._width_observer = Some(observer);
        cx.notify();
    }

    /// Hides the section and drops the field. A write in flight keeps the
    /// route open instead, because closing it would hide the writer's answer
    /// from the user.
    pub(crate) fn close_page(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.open {
            return true;
        }
        if self.saving {
            return false;
        }
        self.open = false;
        self.error = None;
        self.width_input = None;
        self._width_events = None;
        self._width_observer = None;
        self.icons = ShellIcons::default();
        cx.notify();
        true
    }

    /// Whether the route may close without dropping a pending write.
    pub(crate) fn can_close(&self) -> bool {
        !self.saving
    }

    /// Closes an open custom colour picker on Escape. Returns whether one was
    /// open, checking the badge rows before the shell picker because only the
    /// open shell mounts its picker.
    pub(crate) fn dismiss_hex(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.agent.working.read(cx).picker_open() {
            self.agent
                .working
                .update(cx, |row, cx| row.close_picker(window, cx));
            return true;
        }
        if self.agent.waiting.read(cx).picker_open() {
            self.agent
                .waiting
                .update(cx, |row, cx| row.close_picker(window, cx));
            return true;
        }
        let Some(picker) = self.icons.picker.clone() else {
            return false;
        };
        picker.update(cx, |picker, cx| picker.dismiss_hex(window, cx))
    }

    /// Focuses the control a settings search result names.
    ///
    /// A group title lands on that group's first control, so the result always
    /// opens where the user can act on it. The standard-width result lands on
    /// the field when it is shown and on the mode choice otherwise. Returns
    /// whether the title named a control on this section.
    pub(crate) fn focus_search_result(
        &self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.text(cx, keys::tab_appearance::TAB_STANDARD_WIDTH) == title {
            if self.standard_mode(cx)
                && let Some(input) = &self.width_input
            {
                input.update(cx, |state, cx| state.focus(window, cx));
                return true;
            }
            self.width_mode_focus.focus(window, cx);
            return true;
        }
        // A hidden row cannot take focus, so its result lands on the switch
        // that reveals it instead.
        let icons_enabled = self.config.read(cx).config().tab_icons.enabled;
        let agents_focus = if icons_enabled {
            &self.icons_agents_focus
        } else {
            &self.icons_show_focus
        };
        let shells_focus = if icons_enabled {
            &self.icons_shells_focus
        } else {
            &self.icons_show_focus
        };
        let targets = [
            (keys::tab_appearance::TAB_WIDTH, &self.width_mode_focus),
            (keys::tab_appearance::TAB_WIDTH_MODE, &self.width_mode_focus),
            (
                keys::tab_appearance::TAB_HOVER_TOOLTIP,
                &self.tooltip_show_focus,
            ),
            (
                keys::tab_appearance::TAB_HOVER_TOOLTIP_SHOW,
                &self.tooltip_show_focus,
            ),
            (keys::tab_appearance::TAB_STYLE, &self.tab_style_focus),
            (keys::tab_appearance::TAB_STYLE_MODE, &self.tab_style_focus),
            (
                keys::tab_appearance::TAB_ACTIVE_INDICATOR_SHOW,
                &self.active_indicator_show_focus,
            ),
            (
                keys::tab_appearance::TAB_ICONS_TITLE,
                &self.icons_show_focus,
            ),
            (keys::tab_appearance::TAB_ICONS_SHOW, &self.icons_show_focus),
            (keys::tab_appearance::TAB_ICONS_AGENTS, agents_focus),
            (keys::tab_appearance::TAB_ICONS_BY_SHELL, shells_focus),
            (
                keys::tab_appearance::AGENT_INDICATOR_TITLE,
                &self.agent_working_focus,
            ),
            (
                keys::tab_appearance::AGENT_INDICATOR_WORKING,
                &self.agent_working_focus,
            ),
            (
                keys::tab_appearance::AGENT_INDICATOR_WAITING,
                &self.agent_waiting_focus,
            ),
            (
                keys::tab_appearance::TITLEBAR_BUTTONS,
                &self.titlebar_buttons_focus,
            ),
        ];
        for (key, focus) in targets {
            if self.text(cx, key) == title {
                focus.focus(window, cx);
                return true;
            }
        }
        false
    }

    /// Saves the width mode the user chose.
    pub(crate) fn set_width_mode(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_width_mode: Some(mode.to_string()),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the field's width, normalized to the accepted range.
    ///
    /// A value that is not a number restores the saved width and writes
    /// nothing, the way the reference page's `Number.parseInt` check does. A
    /// failed write restores the field from the snapshot, which a failed edit
    /// never changes.
    pub(crate) fn commit_standard_width(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(input) = self.width_input.clone() else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        let saved = self.config.read(cx).config().tab_standard_width;
        let Ok(parsed) = raw.trim().parse::<u16>() else {
            self.write_width_input(saved.to_string(), window, cx);
            cx.notify();
            return;
        };
        let normalized = parsed.clamp(
            *TAB_STANDARD_WIDTH_RANGE.start(),
            *TAB_STANDARD_WIDTH_RANGE.end(),
        );
        self.write_width_input(normalized.to_string(), window, cx);
        if normalized == saved {
            cx.notify();
            return;
        }
        self.begin_save();
        cx.notify();
        let task = self.config.update(cx, |config, cx| {
            config.save_tab_appearance(
                TabAppearanceEdit {
                    tab_standard_width: Some(normalized),
                    ..TabAppearanceEdit::default()
                },
                cx,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = cx.update(|window, app| {
                let _ = this.update(app, |this, cx| this.finish_width_save(result, window, cx));
            });
        })
        .detach();
    }

    /// Saves whether a tab shows its full title and connection on hover.
    pub(crate) fn set_hover_tooltip(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_hover_tooltip: Some(enabled),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves whether the active tab shows the horizontal indicator bar along
    /// its top edge.
    pub(crate) fn set_active_indicator(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_active_indicator: Some(enabled),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the tab card style the user chose (`"cards"` or `"floating"`).
    pub(crate) fn set_tab_style(&mut self, style: &'static str, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_style: Some(style.to_string()),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves whether tabs show their shell's or host's icon.
    pub(crate) fn set_icons_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_icons_enabled: Some(enabled),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves whether a tab shows the logo of the agent running in it.
    pub(crate) fn set_icons_agents(&mut self, agents: bool, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.save(
            TabAppearanceEdit {
                tab_icons_agents: Some(agents),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Opens the inline picker of `shell`, or closes it when it is already the
    /// open one.
    ///
    /// The picker starts from the saved choice and the shell's built-in look,
    /// so resetting it drops only this shell's choice.
    pub(crate) fn toggle_shell_editor(&mut self, shell: String, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        if self.icons.editing.as_deref() == Some(shell.as_str()) {
            self.icons = ShellIcons::default();
            cx.notify();
            return;
        }
        let saved = saved_shell_style(&self.config.read(cx).config().tab_icons, &shell);
        let picker = self.shell_picker(shell.clone(), saved.clone(), cx);
        self.icons = ShellIcons {
            editing: Some(shell),
            picker: Some(picker),
            synced: saved,
        };
        cx.notify();
    }

    /// Saves the icon and colour chosen for `shell`; `None` restores the
    /// shell's built-in look.
    pub(crate) fn set_shell_style(
        &mut self,
        shell: String,
        style: Option<TabIconStyle>,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let saved = style.map(saved_style);
        self.save(
            TabAppearanceEdit {
                tab_icons_shells: Some(BTreeMap::from([(shell, saved)])),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the animation or mark chosen for `choice`.
    pub(crate) fn set_agent_style(
        &mut self,
        choice: AgentChoice,
        style: &'static str,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let mut next = self.config.read(cx).config().tab_agent_indicator.clone();
        match choice {
            AgentChoice::Working => next.working = style.to_string(),
            AgentChoice::Waiting => next.waiting = style.to_string(),
        }
        self.save(
            TabAppearanceEdit {
                tab_agent_indicator: Some(next),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// Saves the colour chosen for `choice`; an empty colour follows the
    /// theme's own.
    pub(crate) fn set_agent_color(
        &mut self,
        choice: AgentChoice,
        color: &str,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let mut next = self.config.read(cx).config().tab_agent_indicator.clone();
        match choice {
            AgentChoice::Working => next.working_color = color.to_string(),
            AgentChoice::Waiting => next.waiting_color = color.to_string(),
        }
        self.save(
            TabAppearanceEdit {
                tab_agent_indicator: Some(next),
                ..TabAppearanceEdit::default()
            },
            cx,
        );
    }

    /// The shells the icon list shows, in the order the group lists them.
    fn shells(&self, values: &TabAppearanceValues) -> Vec<String> {
        shells_for_host(&self.shell_names, values)
    }

    fn standard_mode(&self, cx: &App) -> bool {
        self.config.read(cx).config().tab_width_mode == STANDARD_WIDTH_MODE
    }

    /// Writes the field's text without moving the caret or saving.
    fn write_width_input(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.width_input {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
    }

    fn begin_save(&mut self) {
        self.saving = true;
        self.error = None;
    }

    /// Queues one edit and shows its result, then enables the controls again.
    fn save(&mut self, edit: TabAppearanceEdit, cx: &mut Context<Self>) {
        self.begin_save();
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_tab_appearance(edit, cx));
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

    /// Applies a width write's result, putting the saved value back in the
    /// field when the file refused the edit.
    fn finish_width_save(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let failed = result.is_err();
        self.finish_save(result, cx);
        if failed {
            let saved = self.config.read(cx).config().tab_standard_width;
            self.write_width_input(saved.to_string(), window, cx);
        }
    }

    fn values(&self, cx: &App) -> TabAppearanceValues {
        TabAppearanceValues::from(self.config.read(cx).config())
    }

    fn typography(&self, cx: &App) -> UiTypography {
        UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent)
    }

    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a tab appearance label: {error}");
            key.as_str().to_string()
        })
    }
}

/// Test access to the section's pending write, its error and its choices.
#[cfg(test)]
impl TabAppearanceSetting {
    pub(crate) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The shells the icon list shows, in order.
    pub(crate) fn shell_keys(&self, cx: &App) -> Vec<String> {
        self.shells(&self.values(cx))
    }

    /// The shell whose inline picker is open.
    pub(crate) fn editing_shell(&self) -> Option<&str> {
        self.icons.editing.as_deref()
    }

    /// How many waiting colours have started the waiting mark over.
    pub(crate) fn waiting_replay(&self) -> u64 {
        self.agent.replay
    }

    /// The colour the waiting row shows.
    pub(crate) fn waiting_row_value(&self, cx: &App) -> String {
        self.agent.waiting.read(cx).value().to_string()
    }
}
