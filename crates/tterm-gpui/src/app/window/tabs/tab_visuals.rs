//! The icon and the mark a session card leads and trails with.
//!
//! Ported from `TabIcon.tsx` and `TabAttentionDot.tsx`. The icon follows the
//! shell a local tab runs, the distribution an SSH host reported, or a choice
//! of the user's, and an AI agent running in the tab takes it over while
//! `tab_icons.agents` is on. The mark after the title prefers a password
//! prompt, then what an agent does in any of the card's panes, then the news
//! dot whose level picks its colour.
//!
//! The rules themselves live in `tterm-core`; this module translates the saved
//! settings into the shape those rules read and turns the answer into
//! elements.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Hsla, SharedString, div, px};
use std::collections::BTreeMap;
use tterm_core::agents::custom::CustomAgent;
use tterm_core::agents::status::agent_display_name_with_custom;
use tterm_core::config::tab_icons::TabIconConfig as SavedTabIconConfig;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_core::workspace::tab::Tab;
use tterm_core::workspace::tab_attention::{
    AgentActivity as StoreAgentActivity, TabAttentionLevel,
};
use tterm_core::workspace::tab_icons::{
    ResolvedTabIcon, TabIconConfig, TabIconStyle, has_local_badge,
    resolve_tab_icon_with_custom_agents,
};
use tterm_ui::components::agent_badge::{
    AgentActivity, TabAgentBadgeProps, WaitingStyle, tab_agent_badge,
};
use tterm_ui::components::icons::{EYE, icon};
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::components::tab_icons::{TabIconGlyphProps, tab_icon_glyph};
use tterm_ui::tokens::gpui::hsla;

use crate::app::window::Prototype;

#[cfg(test)]
mod tests;

impl Prototype {
    /// The icon a card's tab shows and whether it carries the local-shell
    /// badge, or `None` while icons are off or the tab is gone.
    ///
    /// `pane_ids` are the card's panes; the card's own tab is looked at first
    /// because the WebView lists the active pane's id first in its `paneIds`.
    pub(in crate::app::window) fn resolved_tab_icon(
        &self,
        id: usize,
        pane_ids: &[usize],
        cx: &App,
    ) -> Option<(ResolvedTabIcon, bool)> {
        let tab = self.tabs.get(id)?;
        let binding_ids = self.card_binding_ids(id, pane_ids);
        let running_agent = self
            .factory
            .sessions
            .attention()
            .borrow()
            .tab_running_agent(&binding_ids)
            .map(str::to_owned);
        let app_config = self.factory.config.read(cx).config();
        let config = workspace_icon_config(&app_config.tab_icons);
        icon_for(
            &tab.saved,
            &config,
            running_agent.as_deref(),
            &app_config.custom_agents,
        )
    }

    /// The icon in front of a card's title, wrapped so a test can find it.
    pub(in crate::app::window) fn render_tab_icon(
        &self,
        id: usize,
        pane_ids: &[usize],
        fallback_color: Hsla,
        size: f32,
        cx: &App,
    ) -> Option<AnyElement> {
        let (icon, local_badge) = self.resolved_tab_icon(id, pane_ids, cx)?;
        let colors = self.ui.theme.colors;
        Some(
            div()
                .debug_selector(move || format!("tab-card-icon-{id}"))
                .flex_none()
                .flex()
                .items_center()
                .child(tab_icon_glyph(TabIconGlyphProps {
                    icon: &icon.icon,
                    color: &icon.color,
                    fallback_color,
                    size,
                    local_badge,
                    badge_fg: hsla(colors.background, 1.0),
                    badge_bg: hsla(colors.foreground, 1.0),
                }))
                .into_any_element(),
        )
    }

    /// The mark after a card's title, or `None` when the tab has nothing to
    /// show.
    ///
    /// The order is `TabAttentionDot.tsx`'s: a password prompt holds up
    /// whatever runs in the tab, an agent at work or waiting comes next, and
    /// the news dot last.
    pub(in crate::app::window) fn render_tab_mark(
        &self,
        id: usize,
        pane_ids: &[usize],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(badge) = self.password_prompt_badge(id, pane_ids, cx) {
            return Some(badge.into_any_element());
        }
        let binding_ids = self.card_binding_ids(id, pane_ids);
        if let Some(mark) = self.mcp_read_mark_badge(&binding_ids, cx) {
            return Some(mark);
        }
        if let Some(badge) = self.agent_badge(id, &binding_ids, cx) {
            return Some(badge);
        }
        self.attention_dot(&binding_ids)
    }

    /// The brief mark an MCP `read_session` read leaves on a tab.
    fn mcp_read_mark_badge(&self, binding_ids: &[String], cx: &App) -> Option<AnyElement> {
        let tab_id = self.mcp_read_marks.marked(binding_ids)?.to_string();
        let locale = self.ui.locale.read(cx);
        let label = locale
            .text(keys::mcp::INDICATOR_READ_MARK)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a read mark label: {error}");
                keys::mcp::INDICATOR_READ_MARK.as_str().to_string()
            });
        let tooltip_label = label.clone();
        let selector = format!("tab-mcp-read-mark-{tab_id}");
        let selector_text = selector.clone();
        let element_id: SharedString = selector.into();
        let colors = self.ui.theme.colors;
        Some(
            div()
                .id(element_id)
                .debug_selector(move || selector_text.clone())
                .flex_none()
                .flex()
                .items_center()
                .aria_label(label)
                .tooltip(move |window, cx| Tooltip::new(tooltip_label.clone()).build(window, cx))
                .child(icon(EYE, hsla(colors.primary, 1.0), 12.0))
                .into_any_element(),
        )
    }

    /// The badge for an AI agent at work or waiting in one of the card's panes.
    fn agent_badge(&self, id: usize, binding_ids: &[String], cx: &App) -> Option<AnyElement> {
        let status = self
            .factory
            .sessions
            .attention()
            .borrow()
            .tab_agent_status(binding_ids)
            .cloned()?;
        let config = self.factory.config.read(cx).config();
        let indicator = &config.tab_agent_indicator;
        let activity = match status.activity {
            StoreAgentActivity::Processing => AgentActivity::Processing,
            StoreAgentActivity::Waiting => AgentActivity::Waiting,
        };
        let (key, color) = match activity {
            AgentActivity::Processing => (
                keys::notifications::AGENT_ACTIVITY_PROCESSING,
                indicator.working_color.as_str(),
            ),
            AgentActivity::Waiting => (
                keys::notifications::AGENT_ACTIVITY_WAITING,
                indicator.waiting_color.as_str(),
            ),
        };
        let label = badge_label(self, cx, key, &status.agent);
        let colors = self.ui.theme.colors;
        Some(
            div()
                .debug_selector(move || format!("tab-agent-badge-{id}"))
                .flex_none()
                .flex()
                .items_center()
                .child(tab_agent_badge(TabAgentBadgeProps {
                    id: ("tab-agent-badge", id).into(),
                    activity,
                    working_style: WorkingStyle::from_id(&indicator.working),
                    waiting_style: WaitingStyle::from_id(&indicator.waiting),
                    color,
                    primary_color: hsla(colors.primary, 1.0),
                    warning_color: hsla(colors.warning, 1.0),
                    label: label.into(),
                    replay_nonce: 0,
                }))
                .into_any_element(),
        )
    }

    /// The news dot for the strongest mark among the card's panes, carrying
    /// the id of the pane whose mark it shows.
    fn attention_dot(&self, binding_ids: &[String]) -> Option<AnyElement> {
        let colors = self.ui.theme.colors;
        let store = self.factory.sessions.attention();
        let store = store.borrow();
        let level = store.tab_attention(binding_ids)?;
        let tab_id = binding_ids
            .iter()
            .find(|tab_id| store.get_tab_attention(tab_id) == Some(level))?
            .clone();
        drop(store);
        // The stylesheet gives each level its own colour: a bell warns, a
        // notification takes the primary colour, and new output stays muted.
        let color = match level {
            TabAttentionLevel::Bell => colors.warning,
            TabAttentionLevel::Notification => colors.primary,
            TabAttentionLevel::Activity => colors.muted_foreground,
        };
        Some(
            div()
                .debug_selector(move || format!("tab-attention-dot-{tab_id}"))
                .flex_none()
                .w(px(6.))
                .h(px(6.))
                .rounded_full()
                .bg(hsla(color, 1.))
                .into_any_element(),
        )
    }

    /// The binding tab ids of a card's panes, the card's own tab first.
    pub(in crate::app::window) fn card_binding_ids(
        &self,
        id: usize,
        pane_ids: &[usize],
    ) -> Vec<String> {
        let mut panes = Vec::with_capacity(pane_ids.len() + 1);
        panes.push(id);
        panes.extend(pane_ids.iter().copied().filter(|pane| *pane != id));
        panes
            .iter()
            .filter_map(|pane| self.tabs.get(*pane))
            .filter_map(|tab| tab.binding.as_ref())
            .map(|binding| binding.tab_id().to_owned())
            .collect()
    }
}

/// The icon `tab` shows, and whether a distribution logo carries the local
/// shell's badge.
fn icon_for(
    tab: &Tab,
    config: &TabIconConfig,
    agent: Option<&str>,
    custom_agents: &BTreeMap<String, CustomAgent>,
) -> Option<(ResolvedTabIcon, bool)> {
    let resolved = resolve_tab_icon_with_custom_agents(tab, config, agent, custom_agents)?;
    let local_badge = has_local_badge(tab.tab_type.clone(), tab.shell_name.as_deref(), &resolved);
    Some((resolved, local_badge))
}

/// The icon settings in the shape the resolver reads.
///
/// `tterm-core` keeps the settings it saves apart from the rules that resolve
/// them, so a card translates between the two. A window has a handful of
/// shells at most, so the map stays small enough to clone per card.
fn workspace_icon_config(config: &SavedTabIconConfig) -> TabIconConfig {
    TabIconConfig {
        enabled: config.enabled,
        agents: config.agents,
        shells: config
            .shells
            .iter()
            .map(|(key, style)| {
                (
                    key.clone(),
                    TabIconStyle {
                        icon: style.icon.clone(),
                        color: style.color.clone(),
                    },
                )
            })
            .collect(),
    }
}

/// The accessible name of an agent badge: what the agent does, and its name.
fn badge_label(prototype: &Prototype, cx: &App, key: TranslationKey, agent: &str) -> String {
    let name = agent_display_name_with_custom(
        agent,
        &prototype.factory.config.read(cx).config().custom_agents,
    );
    let arguments = [("agent", ArgumentValue::Text(&name))];
    let request = TranslationRequest::new(key).arguments(&arguments);
    prototype
        .ui
        .locale
        .read(cx)
        .translate(request)
        .unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate an agent badge label: {error}");
            key.as_str().to_string()
        })
}
