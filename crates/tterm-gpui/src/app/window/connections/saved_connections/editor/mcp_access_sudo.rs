//! The editor's per-host MCP sudo switch and its inline risk confirmation.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Role, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::tokens::gpui::hsla;

use super::super::super::SavedConnectionsUi;
use super::super::super::profile::ProfileKind;
use super::super::view::{field_hint, toggle_row};
use super::{
    EDITOR_MCP_SUDO_CANCEL_ID, EDITOR_MCP_SUDO_CONFIRM_ID, EDITOR_MCP_SUDO_SWITCH_ID,
    McpAccessEditorState,
};

const EDITOR_MCP_SUDO_NOTE_ID: &str = "saved-connections-editor-mcp-sudo-note";

/// Renders the MCP sudo switch and the inline confirmation while one is open.
pub(super) fn render(
    ui: &SavedConnectionsUi,
    cx: &mut Context<SavedConnectionsUi>,
    state: &McpAccessEditorState,
    effective_protected: bool,
    disabled: bool,
) -> Div {
    let theme = ui.theme;
    let entity = cx.entity().downgrade();
    let mut column = div().flex().flex_col().gap(px(6.0)).child(toggle_row(
        EDITOR_MCP_SUDO_SWITCH_ID,
        ui.text(cx, keys::mcp::EDITOR_SUDO_LABEL),
        ui.text(cx, keys::mcp::EDITOR_SUDO_DESC),
        state.sudo_override && !effective_protected,
        disabled || effective_protected,
        theme,
        move |next, _, _, app| {
            let _ = entity.update(app, |this, cx| {
                this.request_editor_mcp_sudo(next, cx);
            });
        },
    ));
    if effective_protected {
        let note = ui.text(cx, keys::mcp::HOST_SUDO_PROTECTED_NOTE);
        column = column.child(field_hint(EDITOR_MCP_SUDO_NOTE_ID, note, theme));
    }
    if state.confirming_sudo && !effective_protected && !disabled {
        column = column.child(confirmation_box(ui, cx));
    }
    column
}

fn confirmation_box(ui: &SavedConnectionsUi, cx: &mut Context<SavedConnectionsUi>) -> Div {
    let theme = ui.theme;
    let colors = theme.colors;
    let prompt = ui.text(cx, keys::mcp::EDITOR_SUDO_CONFIRM_PROMPT);
    let confirm_label = ui.text(cx, keys::mcp::EDITOR_SUDO_CONFIRM_BUTTON);
    let cancel_label = ui.text(cx, keys::mcp::EDITOR_SUDO_CANCEL_BUTTON);
    let cancel = button(
        EDITOR_MCP_SUDO_CANCEL_ID.to_string(),
        cancel_label.clone(),
        Variant::Outline,
        ButtonSize::Xs,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| EDITOR_MCP_SUDO_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel_label)
    .on_click(cx.listener(|this, _, _, cx| this.cancel_editor_mcp_sudo(cx)));
    let confirm = button(
        EDITOR_MCP_SUDO_CONFIRM_ID.to_string(),
        confirm_label.clone(),
        Variant::Destructive,
        ButtonSize::Xs,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| EDITOR_MCP_SUDO_CONFIRM_ID.to_string())
    .role(Role::Button)
    .aria_label(confirm_label)
    .on_click(cx.listener(|this, _, _, cx| this.confirm_editor_mcp_sudo(cx)));
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.5))
        .bg(hsla(colors.destructive, 0.1))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(hsla(colors.foreground, 1.0))
                .child(prompt),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .gap(px(6.0))
                .child(cancel)
                .child(confirm),
        )
}

impl SavedConnectionsUi {
    /// Handles the editor's MCP sudo switch, opening the inline confirmation first.
    pub(super) fn request_editor_mcp_sudo(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh || editor.loading || editor.load_failed || editor.saving
        {
            return;
        }
        let group_path = editor.group_path.read(cx).value().to_string();
        let state = &mut editor.mcp_access;
        if !state.loaded || state.load_error.is_some() {
            return;
        }
        let resolution = state.resolution(&group_path);
        let effective_protected = state.protected_override || resolution.inherited_protected;
        if next {
            if effective_protected {
                state.confirming_sudo = false;
                cx.notify();
                return;
            }
            state.confirming_sudo = true;
            editor.error = None;
            cx.notify();
            return;
        }
        state.sudo_override = false;
        state.confirming_sudo = false;
        state.dirty = true;
        editor.error = None;
        cx.notify();
    }

    /// Enables MCP sudo for this host after the inline confirmation.
    pub(super) fn confirm_editor_mcp_sudo(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.kind != ProfileKind::Ssh || editor.loading || editor.load_failed || editor.saving
        {
            return;
        }
        let group_path = editor.group_path.read(cx).value().to_string();
        let state = &mut editor.mcp_access;
        if !state.loaded || state.load_error.is_some() || !state.confirming_sudo {
            return;
        }
        let resolution = state.resolution(&group_path);
        let effective_protected = state.protected_override || resolution.inherited_protected;
        state.confirming_sudo = false;
        if effective_protected {
            state.sudo_override = false;
            cx.notify();
            return;
        }
        state.sudo_override = true;
        state.dirty = true;
        editor.error = None;
        cx.notify();
    }

    /// Closes the inline MCP sudo confirmation without changing the grant.
    pub(super) fn cancel_editor_mcp_sudo(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let state = &mut editor.mcp_access;
        if !state.confirming_sudo {
            return;
        }
        state.confirming_sudo = false;
        cx.notify();
    }
}
