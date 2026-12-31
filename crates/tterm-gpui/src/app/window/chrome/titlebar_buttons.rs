//! The customisable title-bar buttons, rendered in the zone their saved
//! placement names.
//!
//! Every button keeps its stable selector so tests and the reference styles
//! can find it. The New Tab button stays outside this list, permanently first
//! in the after-tabs zone, exactly as the settings page describes.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, ParentElement, Window, div, px};
use tterm_core::config::titlebar_buttons::{
    TitleBarButtonId, TitleBarButtonZone, is_titlebar_button_visible, visible_buttons_in_zone,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::updater::state::UpdateStatus;
use tterm_core::workspace::tab::TabType;
use tterm_ui::components::icons::{
    CIRCLE_FADING_ARROW_UP, CODE, LAYERS, LAYOUT_TEMPLATE, LOG_LINES, ROTATE_CCW, SEARCH,
    SPLIT_DOWN, SPLIT_RIGHT,
};
use tterm_ui::tokens::gpui::hsla;

use super::super::Prototype;
use super::super::remote::remote_editor_tabs::FrontTab;
use super::super::session::split_state::Edge;
use super::super::settings::settings_page::tabs::SettingsTab;
use super::super::tabs::picker::TabPicker;
use crate::app_window::chrome::actions::{ActionButtonState, action_button_with_state};

/// The log-library action in the title bar.
pub(in crate::app::window) const LOG_LIBRARY_BUTTON_ID: &str = "log-library-open";
/// The layout-template action in the title bar.
pub(in crate::app::window) const LAYOUT_TEMPLATES_BUTTON_ID: &str = "layout-template-open";
/// The command-composer toggle in the title bar.
pub(in crate::app::window) const COMMAND_COMPOSER_BUTTON_ID: &str = "command-composer-toggle";
/// The find action in the title bar.
pub(in crate::app::window) const TERMINAL_FIND_BUTTON_ID: &str = "terminal-find-open";
/// The split-right action in the title bar.
pub(in crate::app::window) const SPLIT_RIGHT_BUTTON_ID: &str = "split-right-action";
/// The split-down action in the title bar.
pub(in crate::app::window) const SPLIT_DOWN_BUTTON_ID: &str = "split-down-action";
/// The reopen-closed-tab action in the title bar.
pub(in crate::app::window) const REOPEN_CLOSED_TAB_BUTTON_ID: &str = "reopen-closed-tab-action";
/// The toolbar tab-picker action.
pub(in crate::app::window) const TAB_PICKER_BUTTON_ID: &str = "tab-picker-toolbar-open";
/// The updates action in the title bar.
pub(in crate::app::window) const UPDATES_BUTTON_ID: &str = "updates-toolbar-open";

impl Prototype {
    /// The visible buttons of one zone, in their saved order.
    pub(in crate::app::window) fn titlebar_zone_buttons(
        &self,
        zone: TitleBarButtonZone,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let buttons = {
            let config = self.factory.config.read(cx);
            let entries = &config.config().titlebar_buttons;
            let collapsed_visible =
                is_titlebar_button_visible(entries, TitleBarButtonId::CollapsedTabs);
            let buttons = visible_buttons_in_zone(entries, zone);
            if !collapsed_visible {
                self.ui.collapsed_tabs.view.read(cx).clear_trigger_bounds();
            }
            buttons
        };
        buttons
            .into_iter()
            .filter_map(|id| self.titlebar_button(id, cx))
            .collect()
    }

    /// Whether the toolbar places the TabPicker button in either zone.
    pub(in crate::app::window) fn has_toolbar_tab_picker(&self, cx: &App) -> bool {
        let entries = &self.factory.config.read(cx).config().titlebar_buttons;
        let visible = is_titlebar_button_visible(entries, TitleBarButtonId::TabPicker);
        if !visible {
            self.tab_picker_trigger_bounds.set(None);
        }
        visible
    }

    /// Renders one title-bar button, or nothing when its surface has nothing
    /// to show.
    fn titlebar_button(&self, id: TitleBarButtonId, cx: &mut Context<Self>) -> Option<AnyElement> {
        match id {
            TitleBarButtonId::SavedConnections => {
                Some(self.saved_connections_button(cx).into_any_element())
            }
            TitleBarButtonId::CommandLibrary => {
                Some(self.command_library_button(cx).into_any_element())
            }
            TitleBarButtonId::Tunnels => Some(self.tunnel_page_button(cx).into_any_element()),
            TitleBarButtonId::Transfers => self.transfer_trigger(cx),
            TitleBarButtonId::Broadcast => Some(self.broadcast_trigger(cx)),
            TitleBarButtonId::LogLibrary => Some(self.log_library_button(cx)),
            TitleBarButtonId::LayoutTemplates => Some(self.layout_templates_button(cx)),
            TitleBarButtonId::CommandComposer => Some(self.command_composer_button(cx)),
            TitleBarButtonId::TerminalFind => Some(self.terminal_find_button(cx)),
            TitleBarButtonId::SplitRight => Some(self.split_button(Edge::Right, cx)),
            TitleBarButtonId::SplitDown => Some(self.split_button(Edge::Bottom, cx)),
            TitleBarButtonId::ReopenClosedTab => Some(self.reopen_closed_tab_button(cx)),
            TitleBarButtonId::CollapsedTabs => Some(self.collapsed_tabs_trigger(cx)),
            TitleBarButtonId::TabPicker => Some(self.tab_picker_toolbar_button(cx)),
            TitleBarButtonId::Updates => Some(self.updates_toolbar_button(cx)),
            TitleBarButtonId::Settings => Some(self.settings_button(cx).into_any_element()),
        }
    }

    /// Translates one title-bar label in the window's language.
    fn titlebar_text(&self, cx: &App, key: TranslationKey) -> String {
        self.ui.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a title-bar label: {error}");
            key.as_str().to_owned()
        })
    }

    /// The log-library action.
    fn log_library_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_LOG_LIBRARY);
        let hint = self.shortcut_hint(&label, KeymapActionId::LogLibraryOpen);
        let state = ActionButtonState {
            active: self.log_library.is_some(),
            disabled: false,
        };
        action_button_with_state(LOG_LIBRARY_BUTTON_ID, hint, LOG_LINES, self.ui.theme, state)
            .on_click(cx.listener(|this, _, _window, cx| this.open_log_library(None, cx)))
            .into_any_element()
    }

    /// The layout-template picker action.
    fn layout_templates_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_LAYOUT_TEMPLATES);
        let hint = self.shortcut_hint(&label, KeymapActionId::WorkspaceChooseLayout);
        action_button_with_state(
            LAYOUT_TEMPLATES_BUTTON_ID,
            hint,
            LAYOUT_TEMPLATE,
            self.ui.theme,
            ActionButtonState::default(),
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_layout_templates(window, cx)))
        .into_any_element()
    }

    /// The command-composer toggle.
    fn command_composer_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !matches!(self.front_tab(), FrontTab::Session(_))
            || matches!(self.tabs.active().saved.tab_type, TabType::Serial)
            || self.composer_target(cx).is_none();
        let active = !disabled && self.ui.command_tools.composer.read(cx).is_open();
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_COMMAND_COMPOSER);
        let hint = self.shortcut_hint(&label, KeymapActionId::TerminalToggleComposer);
        let state = ActionButtonState { active, disabled };
        let button =
            action_button_with_state(COMMAND_COMPOSER_BUTTON_ID, hint, CODE, self.ui.theme, state);
        if disabled {
            button.into_any_element()
        } else {
            button
                .on_click(
                    cx.listener(|this, _, window, cx| this.toggle_command_composer(window, cx)),
                )
                .into_any_element()
        }
    }

    /// The find action for the active terminal.
    fn terminal_find_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !matches!(self.front_tab(), FrontTab::Session(_));
        let active = !disabled && self.active_search_is_open(cx);
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_TERMINAL_FIND);
        let hint = self.shortcut_hint(&label, KeymapActionId::TerminalFind);
        let state = ActionButtonState { active, disabled };
        let button =
            action_button_with_state(TERMINAL_FIND_BUTTON_ID, hint, SEARCH, self.ui.theme, state);
        if disabled {
            button.into_any_element()
        } else {
            button
                .on_click(cx.listener(|this, _, window, cx| this.open_search(window, cx)))
                .into_any_element()
        }
    }

    /// One of the two split actions.
    fn split_button(&self, edge: Edge, cx: &mut Context<Self>) -> AnyElement {
        let disabled =
            !matches!(self.front_tab(), FrontTab::Session(_)) || !self.tabs.active().can_split();
        let (id, label_key, action, icon_data) = match edge {
            Edge::Bottom => (
                SPLIT_DOWN_BUTTON_ID,
                keys::tab_appearance::TITLEBAR_BUTTON_SPLIT_DOWN,
                KeymapActionId::WorkspaceSplitBelow,
                SPLIT_DOWN,
            ),
            _ => (
                SPLIT_RIGHT_BUTTON_ID,
                keys::tab_appearance::TITLEBAR_BUTTON_SPLIT_RIGHT,
                KeymapActionId::WorkspaceSplitRight,
                SPLIT_RIGHT,
            ),
        };
        let label = self.titlebar_text(cx, label_key);
        let hint = self.shortcut_hint(&label, action);
        let state = ActionButtonState {
            active: false,
            disabled,
        };
        let button = action_button_with_state(id, hint, icon_data, self.ui.theme, state);
        if disabled {
            button.into_any_element()
        } else {
            button
                .on_click(
                    cx.listener(move |this, _, window, cx| this.split_shell(edge, window, cx)),
                )
                .into_any_element()
        }
    }

    /// The reopen-closed-tab action.
    fn reopen_closed_tab_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !self.has_closed_tabs();
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_REOPEN_CLOSED_TAB);
        let hint = self.shortcut_hint(&label, KeymapActionId::TabsReopenClosed);
        let state = ActionButtonState {
            active: false,
            disabled,
        };
        let button = action_button_with_state(
            REOPEN_CLOSED_TAB_BUTTON_ID,
            hint,
            ROTATE_CCW,
            self.ui.theme,
            state,
        );
        if disabled {
            button.into_any_element()
        } else {
            button
                .on_click(cx.listener(|this, _, window, cx| {
                    this.reopen_closed_tab(window, cx);
                }))
                .into_any_element()
        }
    }

    /// The toolbar tab-picker button, anchored below its own bounds when open.
    fn tab_picker_toolbar_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let active = matches!(self.picker, Some(TabPicker::Tabs { .. }));
        let label = self.titlebar_text(cx, keys::tab_appearance::TITLEBAR_BUTTON_TAB_PICKER);
        let hint = self.shortcut_hint(&label, KeymapActionId::TabPickerOpen);
        let state = ActionButtonState {
            active,
            disabled: false,
        };
        let button =
            action_button_with_state(TAB_PICKER_BUTTON_ID, hint, LAYERS, self.ui.theme, state)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_tab_picker(window, cx)));
        let view = cx.entity().downgrade();
        let measured = Rc::clone(&self.tab_picker_trigger_bounds);
        div()
            .on_children_prepainted(move |children, _, cx| {
                let next = children.first().copied();
                if measured.replace(next) != next {
                    let _ = view.update(cx, |view, cx| {
                        if matches!(view.picker, Some(TabPicker::Tabs { .. })) {
                            cx.notify();
                        }
                    });
                }
            })
            .child(button)
            .into_any_element()
    }

    /// The updater action, whose indicator and tint follow the update state.
    fn updates_toolbar_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let status = self.ui.update_manager.read(cx).state().status;
        let (active, show_dot, label_key) = match status {
            UpdateStatus::Available => (
                false,
                true,
                keys::tab_appearance::TITLEBAR_UPDATES_AVAILABLE,
            ),
            UpdateStatus::Downloaded => (
                false,
                true,
                keys::tab_appearance::TITLEBAR_UPDATES_DOWNLOADED,
            ),
            UpdateStatus::Downloading | UpdateStatus::Installing => {
                (true, false, keys::tab_appearance::TITLEBAR_UPDATES_CHECK)
            }
            UpdateStatus::Checking => (true, false, keys::tab_appearance::TITLEBAR_UPDATES_CHECK),
            UpdateStatus::Idle
            | UpdateStatus::NotAvailable
            | UpdateStatus::Ready
            | UpdateStatus::Error => (false, false, keys::tab_appearance::TITLEBAR_UPDATES_CHECK),
        };
        let label = self.titlebar_text(cx, label_key);
        let theme = self.ui.theme;
        let state = ActionButtonState {
            active,
            disabled: false,
        };
        let dot = show_dot.then(|| {
            div()
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .size(px(6.))
                .rounded_full()
                .bg(hsla(theme.colors.primary, 1.0))
        });
        action_button_with_state(
            UPDATES_BUTTON_ID,
            label,
            CIRCLE_FADING_ARROW_UP,
            theme,
            state,
        )
        .relative()
        .children(dot)
        .on_click(cx.listener(|this, _, window, cx| this.open_updates_from_toolbar(window, cx)))
        .into_any_element()
    }

    /// Opens the update modal when it still waits for an answer, otherwise
    /// Settings on the Updates page.
    pub(in crate::app::window) fn open_updates_from_toolbar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let status = self.ui.update_manager.read(cx).state().status;
        let reopened = matches!(status, UpdateStatus::Available | UpdateStatus::Downloaded)
            && self
                .ui
                .update_manager
                .update(cx, |manager, cx| manager.reopen_modal(cx));
        if reopened {
            return;
        }
        self.open_settings(window, cx);
        self.ui.settings_page.update(cx, |page, cx| {
            page.open_tab(SettingsTab::Updates, window, cx);
        });
    }
}
