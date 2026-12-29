//! The AI access (MCP) one-click setup section: detected clients, add/remove
//! actions, stale-path warnings and repair.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::mcp::setup::{self as core_setup, ClientSetupStatus, McpClient};
use tterm_platform::native::run_blocking;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::BOT;
use tterm_ui::components::settings_layout::SettingsSectionSpec;
use tterm_ui::components::settings_layout::settings_section;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;
use tterm_ui::tokens::ui_scale::UiTypography;

use super::McpSetting;
use super::view::alert;
use super::{
    SETUP_ADD_PREFIX, SETUP_ERROR_ID, SETUP_REMOVE_PREFIX, SETUP_REPAIR_PREFIX, SETUP_ROW_PREFIX,
    SETUP_SECTION_ID, SETUP_STALE_PREFIX,
};

pub(super) fn render(
    page: &mut McpSetting,
    typography: UiTypography,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let mut rows: Vec<AnyElement> = Vec::new();
    if let Some(error) = page.state.setup_error.clone() {
        let text = page.text_argument(
            cx,
            keys::mcp::SETUP_FAILED,
            "error",
            ArgumentValue::Text(error.as_str()),
        );
        rows.push(alert(theme, SETUP_ERROR_ID, &text).into_any_element());
    }
    match page.state.setup.clone() {
        None => {
            let loading = page.text(cx, keys::mcp::LOADING);
            rows.push(muted(theme, loading).into_any_element());
        }
        Some(status) => {
            let detected: Vec<ClientSetupStatus> = status
                .clients
                .into_iter()
                .filter(|status| status.detected)
                .collect();
            if detected.is_empty() {
                let empty = page.text(cx, keys::mcp::SETUP_NONE);
                rows.push(muted(theme, empty).into_any_element());
            } else {
                for status in detected {
                    rows.push(client_row(page, &status, cx).into_any_element());
                }
            }
        }
    }
    settings_section(
        SettingsSectionSpec {
            id: SETUP_SECTION_ID,
            icon: Some(BOT),
            title: page.text(cx, keys::mcp::SETUP_TITLE),
            description: Some(page.text(cx, keys::mcp::SETUP_DESCRIPTION)),
            theme,
            typography,
        },
        rows,
    )
}

fn client_row(
    page: &mut McpSetting,
    status: &ClientSetupStatus,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let client = status.client;
    let row_id = format!("{SETUP_ROW_PREFIX}{}", client.id());
    let description = if let Some(error) = &status.error {
        page.text_argument(
            cx,
            keys::mcp::SETUP_CLIENT_ERROR,
            "error",
            ArgumentValue::Text(error.as_str()),
        )
    } else if status.stale {
        page.text(cx, keys::mcp::SETUP_STALE)
    } else if status.configured {
        page.text(cx, keys::mcp::SETUP_CONFIGURED)
    } else {
        page.text(cx, keys::mcp::SETUP_NOT_CONFIGURED)
    };
    let mut details = div().flex().flex_col().gap(px(4.0)).child(
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(client.display_name().to_string()),
    );
    if status.stale {
        let stale_id = format!("{SETUP_STALE_PREFIX}{}", client.id());
        details = details.child(
            div()
                .id(stale_id.clone())
                .debug_selector(move || stale_id.clone())
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(description),
        );
    } else {
        details = details.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        );
    }
    let actions = client_actions(page, status, cx);
    card(theme)
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .p(px(16.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(details)
        .child(actions)
}

fn client_actions(
    page: &mut McpSetting,
    status: &ClientSetupStatus,
    cx: &mut Context<McpSetting>,
) -> Div {
    let theme = page.theme;
    let client = status.client;
    let disabled = page.state.setup_busy;
    let mut actions = div().flex().flex_none().items_center().gap(px(8.0));
    if status.configured {
        let remove_label = page.text(cx, keys::mcp::SETUP_REMOVE);
        let remove_id = format!("{SETUP_REMOVE_PREFIX}{}", client.id());
        let remove = button(
            remove_id.clone(),
            remove_label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || remove_id.clone())
        .role(Role::Button)
        .aria_label(remove_label)
        .on_click(cx.listener(move |this, _, _, cx| this.setup_remove(client, cx)));
        actions = actions.child(remove);
    } else {
        let add_label = page.text(cx, keys::mcp::SETUP_ADD);
        let add_id = format!("{SETUP_ADD_PREFIX}{}", client.id());
        let add = button(
            add_id.clone(),
            add_label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || add_id.clone())
        .role(Role::Button)
        .aria_label(add_label)
        .on_click(cx.listener(move |this, _, _, cx| this.setup_add(client, cx)));
        actions = actions.child(add);
    }
    if status.stale {
        let repair_label = page.text(cx, keys::mcp::SETUP_REPAIR);
        let repair_id = format!("{SETUP_REPAIR_PREFIX}{}", client.id());
        let repair = button(
            repair_id.clone(),
            repair_label.clone(),
            Variant::Default,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || repair_id.clone())
        .role(Role::Button)
        .aria_label(repair_label)
        .on_click(cx.listener(move |this, _, _, cx| this.setup_repair(client, cx)));
        actions = actions.child(repair);
    }
    actions
}

fn muted(theme: Theme, text: String) -> Div {
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

impl McpSetting {
    /// Reads client detection and configuration state off the UI thread.
    pub(super) fn load_setup(&mut self, cx: &mut Context<Self>) {
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = run_blocking(core_setup::setup_status).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                match result {
                    Ok(status) => {
                        this.state.setup = Some(status);
                        this.state.setup_error = None;
                    }
                    Err(error) => this.state.setup_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn setup_add(&mut self, client: McpClient, cx: &mut Context<Self>) {
        self.run_setup_action(move || core_setup::add_client(client), cx);
    }

    pub(super) fn setup_remove(&mut self, client: McpClient, cx: &mut Context<Self>) {
        self.run_setup_action(move || core_setup::remove_client(client), cx);
    }

    pub(super) fn setup_repair(&mut self, client: McpClient, cx: &mut Context<Self>) {
        self.run_setup_action(move || core_setup::repair_client(client), cx);
    }

    fn run_setup_action(
        &mut self,
        action: impl FnOnce() -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.state.saving || self.state.setup_busy {
            return;
        }
        self.state.setup_busy = true;
        self.state.setup_error = None;
        cx.notify();
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            let result = run_blocking(move || {
                action()?;
                core_setup::setup_status()
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation || !this.open {
                    return;
                }
                this.state.setup_busy = false;
                match result {
                    Ok(status) => {
                        this.state.setup = Some(status);
                        this.state.setup_error = None;
                    }
                    Err(error) => this.state.setup_error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
