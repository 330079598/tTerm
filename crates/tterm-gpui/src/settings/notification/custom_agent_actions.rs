//! Adding, editing and deleting custom agents from the Notifications page.
//!
//! Every write goes through [`ConfigState::save_custom_agents`], which
//! validates the whole map and only publishes the new snapshot after the
//! strict config file accepts it. A failed save keeps the draft open with the
//! writer's message so the user can fix it and retry.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, SharedString, Window,
};
use tterm_core::i18n::keys;
use tterm_ui::components::color_swatches::{
    ColorChangeHandler, ColorSwatches, ColorSwatchesProps, TAB_ICON_COLORS,
};
use tterm_ui::components::icons::{BAN, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::NotificationSetting;
use super::custom_agent_editor::{CUSTOM_AGENT_COLOR_ID, CustomAgentEditorState};
use crate::tab_icon_picker::color_picker_labels;

impl NotificationSetting {
    /// Opens a blank editor for a new custom agent.
    pub(crate) fn open_add_custom_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let color_row = self.custom_agent_color_row("", cx);
        self.custom_agent_editor = Some(CustomAgentEditorState::new_blank(color_row, window, cx));
        self.error = None;
        cx.notify();
    }

    /// Opens the editor over the saved custom agent whose key is `key`.
    pub(crate) fn open_edit_custom_agent(
        &mut self,
        key: impl AsRef<str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        let key = key.as_ref();
        let agent = self
            .config
            .read(cx)
            .config()
            .custom_agents
            .get(key)
            .cloned();
        let Some(agent) = agent else {
            return;
        };
        let color_row = self.custom_agent_color_row(&agent.color, cx);
        self.custom_agent_editor = Some(CustomAgentEditorState::from_agent(
            &agent, color_row, window, cx,
        ));
        self.error = None;
        cx.notify();
    }

    /// Closes the inline editor without writing anything.
    pub(crate) fn close_custom_agent_editor(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.custom_agent_editor = None;
        cx.notify();
    }

    /// Dismisses the inline editor on Escape. Returns whether an editor was
    /// open, and keeps it open while a save is in flight so Settings does not
    /// close mid-save. An open color picker closes first, so Escape never
    /// throws away the rest of the draft along with it.
    pub(crate) fn dismiss_custom_agent_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = self.custom_agent_editor.as_ref() else {
            return false;
        };
        let row = editor.color_row.clone();
        if row.read(cx).picker_open() {
            row.update(cx, |row, cx| row.close_picker(window, cx));
            return true;
        }
        if !self.saving {
            self.close_custom_agent_editor(cx);
        }
        true
    }

    /// Validates the draft and saves it as one custom-agent map edit.
    pub(crate) fn save_custom_agent_editor(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(editor) = self.custom_agent_editor.as_ref() else {
            return;
        };
        let agent = match editor.build_custom_agent(cx) {
            Ok(agent) => agent,
            Err(message) => {
                self.set_editor_error(message);
                cx.notify();
                return;
            }
        };
        let adding = editor.editing_key.is_none();
        let mut agents = self.config.read(cx).config().custom_agents.clone();
        if adding && agents.contains_key(&agent.id) {
            self.set_editor_error(format!("The agent id '{}' is already in use.", agent.id));
            cx.notify();
            return;
        }
        agents.insert(agent.id.clone(), agent);
        self.saving = true;
        if let Some(editor) = self.custom_agent_editor.as_mut() {
            editor.error = None;
        }
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_custom_agents(agents, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        this.custom_agent_editor = None;
                        this.refresh_agents(cx);
                    }
                    Err(message) => this.set_editor_error(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Deletes one custom agent from the saved map.
    pub(crate) fn delete_custom_agent(&mut self, key: impl AsRef<str>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let key = key.as_ref().to_string();
        let mut agents = self.config.read(cx).config().custom_agents.clone();
        if agents.remove(&key).is_none() {
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let task = self
            .config
            .update(cx, |config, cx| config.save_custom_agents(agents, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match result {
                    Ok(()) => {
                        let editing_deleted =
                            this.custom_agent_editor.as_ref().is_some_and(|editor| {
                                editor.editing_key.as_deref() == Some(key.as_str())
                            });
                        if editing_deleted {
                            this.custom_agent_editor = None;
                        }
                        this.refresh_agents(cx);
                    }
                    Err(message) => this.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_editor_error(&mut self, message: String) {
        if let Some(editor) = self.custom_agent_editor.as_mut() {
            editor.error = Some(message);
        }
    }
}

impl NotificationSetting {
    /// Builds the editor's color swatches over `value`, in the page's theme.
    ///
    /// The row keeps the chosen color itself; a pick only repaints the page,
    /// so the icon choices preview the new color.
    pub(super) fn custom_agent_color_row(
        &self,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Entity<ColorSwatches> {
        let owner = cx.entity().downgrade();
        let on_change: ColorChangeHandler = Rc::new(move |_, cx| {
            // A pick whose page is already gone has nothing to repaint.
            let _ = owner.update(cx, |_, cx| cx.notify());
        });
        let muted = hsla(self.theme.colors.muted_foreground, 1.0);
        let empty_preview: Rc<dyn Fn() -> AnyElement> =
            Rc::new(move || icon(BAN, muted, 12.0).into_any_element());
        let text = |key| SharedString::from(self.text(cx, key));
        let props = ColorSwatchesProps {
            id: SharedString::from(CUSTOM_AGENT_COLOR_ID),
            value: SharedString::from(value),
            colors: TAB_ICON_COLORS
                .iter()
                .map(|color| SharedString::from(*color))
                .collect(),
            label: text(keys::tab_appearance::TAB_ICONS_COLOR),
            empty_label: text(keys::tab_appearance::TAB_ICONS_NO_COLOR),
            empty_preview: Some(empty_preview),
            custom_label: text(keys::tab_appearance::TAB_ICONS_CUSTOM_COLOR),
            picker_labels: color_picker_labels(&self.locale, cx),
            on_change,
            theme: self.theme,
            typography: UiTypography::for_scale(self.config.read(cx).config().ui_scale_percent),
        };
        cx.new(|cx| ColorSwatches::new(props, cx))
    }
}
