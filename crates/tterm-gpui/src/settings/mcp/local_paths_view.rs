//! The allowed local directories section under the MCP default policy controls.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::FOLDER;
use tterm_ui::components::settings_layout::{SettingsSectionSpec, settings_section};
use tterm_ui::tokens::gpui::hsla;

use super::McpSetting;
use super::{
    LOCAL_PATHS_ADD_ID, LOCAL_PATHS_EMPTY_ID, LOCAL_PATHS_SECTION_ID, local_path_remove_id,
    local_path_row_id,
};

impl McpSetting {
    /// The allowed local directories section shown at the bottom of the policy
    /// section.
    pub(super) fn local_paths_section(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let typography = self.typography(cx);
        let paths = self
            .state
            .settings
            .as_ref()
            .map(|settings| settings.allowed_local_paths.clone())
            .unwrap_or_default();
        let disabled = self.state.saving;
        let add_label = self.text(cx, keys::mcp::LOCAL_PATHS_ADD);
        let add = button(
            LOCAL_PATHS_ADD_ID,
            add_label.clone(),
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| LOCAL_PATHS_ADD_ID.to_string())
        .role(Role::Button)
        .aria_label(add_label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.pick_allowed_local_path(window, cx);
        }));
        let mut content = card(theme)
            .p(px(14.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(div().flex().justify_end().child(add));
        if paths.is_empty() {
            let empty = self.text(cx, keys::mcp::LOCAL_PATHS_EMPTY);
            content = content.child(
                div()
                    .id(LOCAL_PATHS_EMPTY_ID)
                    .debug_selector(|| LOCAL_PATHS_EMPTY_ID.to_string())
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(empty),
            );
        } else {
            for (index, path) in paths.into_iter().enumerate() {
                content = content.child(local_path_row(self, index, path, cx));
            }
        }
        settings_section(
            SettingsSectionSpec {
                id: LOCAL_PATHS_SECTION_ID,
                icon: Some(FOLDER),
                title: self.text(cx, keys::mcp::LOCAL_PATHS_TITLE),
                description: Some(self.text(cx, keys::mcp::LOCAL_PATHS_DESCRIPTION)),
                theme,
                typography,
            },
            vec![content.into_any_element()],
        )
    }
}

fn local_path_row(
    page: &mut McpSetting,
    index: usize,
    path: String,
    cx: &mut Context<McpSetting>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let row_id = local_path_row_id(index);
    let remove_id = local_path_remove_id(index);
    let remove_label = page.text(cx, keys::mcp::LOCAL_PATHS_REMOVE);
    let disabled = page.state.saving;
    let target = path.clone();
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
    .on_click(cx.listener(move |this, _, _, cx| {
        this.remove_allowed_local_path(target.clone(), cx);
    }));
    div()
        .id(row_id.clone())
        .debug_selector(move || row_id.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .pt(px(8.0))
        .border_t(px(1.0))
        .border_color(hsla(colors.border, 0.6))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .font_family("monospace")
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(hsla(colors.foreground, 1.0))
                .truncate()
                .child(path),
        )
        .child(div().flex_none().child(remove))
}
