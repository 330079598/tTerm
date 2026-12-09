//! The AI-agents card of the Notifications page: one row per agent tTerm hooks
//! into, and the two switches that decide which of an agent's reports are
//! announced.
//!
//! The rows come from the statuses the page read through its
//! [`super::AgentIntegrationBackend`], so the card itself never touches an
//! agent's config.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FocusHandle, Stateful};
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::keys;
use tterm_ui::components::icons::{BOT, CHECK_CIRCLE_2, HOURGLASS};

use super::NotificationSetting;
use super::agent_row::AgentIntegrationRow;
use super::layout::SwitchRowSpec;

/// The card and its two announcement switches.
pub(crate) const AGENT_SECTION_ID: &str = "settings-notifications-agents";
pub(crate) const AGENTS_WAITING_SWITCH_ID: &str = "settings-notifications-agents-waiting";
pub(crate) const AGENTS_DONE_SWITCH_ID: &str = "settings-notifications-agents-done";

/// The card's own focus handles, shared with the settings search.
pub(crate) struct AgentIntegrationSection {
    pub(crate) waiting_focus: FocusHandle,
    pub(crate) done_focus: FocusHandle,
}

impl AgentIntegrationSection {
    /// Creates the two focus handles.
    pub(crate) fn new(cx: &mut Context<NotificationSetting>) -> Self {
        Self {
            waiting_focus: cx.focus_handle(),
            done_focus: cx.focus_handle(),
        }
    }

    /// Renders the card, every agent row and the two switches.
    pub(crate) fn render(
        &self,
        page: &NotificationSetting,
        cx: &mut Context<NotificationSetting>,
    ) -> Stateful<Div> {
        let values = page.values(cx);
        let mut card = page.card(AGENT_SECTION_ID).child(page.card_header(
            BOT,
            keys::notifications::AGENTS_TITLE,
            Some(keys::notifications::AGENTS_DESCRIPTION),
            cx,
        ));
        for status in page.statuses() {
            card = card.child(AgentIntegrationRow::render(page, status, cx));
        }
        card.child(page.switch_row(
            SwitchRowSpec {
                switch_id: AGENTS_WAITING_SWITCH_ID,
                glyph: HOURGLASS,
                label: page.text(cx, keys::notifications::AGENTS_NOTIFY_WAITING),
                description: page.text(cx, keys::notifications::AGENTS_NOTIFY_WAITING_DESC),
                checked: values.notify_agent_waiting,
                disabled: page.is_saving(),
                focus: &self.waiting_focus,
                extra: None,
                on_change: NotificationSetting::set_agent_waiting,
            },
            cx,
        ))
        .child(page.switch_row(
            SwitchRowSpec {
                switch_id: AGENTS_DONE_SWITCH_ID,
                glyph: CHECK_CIRCLE_2,
                label: page.text(cx, keys::notifications::AGENTS_NOTIFY_DONE),
                description: page.text(cx, keys::notifications::AGENTS_NOTIFY_DONE_DESC),
                checked: values.notify_agent_done,
                disabled: page.is_saving(),
                focus: &self.done_focus,
                extra: None,
                on_change: NotificationSetting::set_agent_done,
            },
            cx,
        ))
    }
}

impl NotificationSetting {
    /// Saves whether an agent waiting for the user is announced.
    fn set_agent_waiting(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notify_agent_waiting: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    /// Saves whether an agent finishing its turn is announced.
    fn set_agent_done(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notify_agent_done: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }
}
