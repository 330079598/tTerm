//! The create and edit tunnel dialog.
//!
//! The form is the same for both: a new draft has no id and an edit keeps the
//! rule's, so a save retried after an error updates the same rule. A field's
//! inline message appears only after a save stopped on it, matching the Tauri
//! dialog, which validates on submit rather than on every keystroke.
//!
//! The controls themselves live in [`super::editor_fields`].

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, KeyDownEvent, Role, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::tunnel::types::TunnelKind;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};

use super::data::TunnelPageModel;
use super::draft::TunnelRuleDraft;
use super::editor_fields::{
    auto_start_row, bind_fields, exposes_bind_address, kind_choices, name_field, profile_picker,
    target_fields,
};
use super::modal::{ModalParts, alert, modal, warning};
use super::view::TunnelPageView;

/// The create and edit dialog and its controls.
pub(crate) const EDITOR_DIALOG_ID: &str = "tunnel-editor-dialog";
pub(crate) const EDITOR_TRAP_ID: &str = "tunnel-editor-focus-trap";
pub(crate) const EDITOR_NAME_ID: &str = "tunnel-editor-name";
pub(crate) const EDITOR_PROFILE_PREFIX: &str = "tunnel-editor-profile-";
pub(crate) const EDITOR_PROFILE_CHOICES_ID: &str = "tunnel-editor-profiles";
pub(crate) const EDITOR_NO_HOSTS_ID: &str = "tunnel-editor-no-hosts";
pub(crate) const EDITOR_KIND_PREFIX: &str = "tunnel-editor-kind-";
pub(crate) const EDITOR_KIND_DESCRIPTION_ID: &str = "tunnel-editor-kind-description";
pub(crate) const EDITOR_BIND_HOST_ID: &str = "tunnel-editor-bind-host";
pub(crate) const EDITOR_BIND_PORT_ID: &str = "tunnel-editor-bind-port";
pub(crate) const EDITOR_DEST_HOST_ID: &str = "tunnel-editor-dest-host";
pub(crate) const EDITOR_DEST_PORT_ID: &str = "tunnel-editor-dest-port";
pub(crate) const EDITOR_AUTO_START_ID: &str = "tunnel-editor-auto-start";
pub(crate) const EDITOR_ERROR_ID: &str = "tunnel-editor-error";
pub(crate) const EDITOR_CANCEL_ID: &str = "tunnel-editor-cancel";
pub(crate) const EDITOR_SAVE_ID: &str = "tunnel-editor-save";

pub(super) const ERROR_NAME_ID: &str = "tunnel-editor-error-name";
pub(super) const ERROR_PROFILE_ID: &str = "tunnel-editor-error-profile";
pub(super) const ERROR_BIND_HOST_ID: &str = "tunnel-editor-error-bind-host";
pub(super) const ERROR_BIND_PORT_ID: &str = "tunnel-editor-error-bind-port";
pub(super) const ERROR_DEST_HOST_ID: &str = "tunnel-editor-error-dest-host";
pub(super) const ERROR_DEST_PORT_ID: &str = "tunnel-editor-error-dest-port";
pub(super) const EXPOSED_BIND_ID: &str = "tunnel-editor-exposed-warning";

pub(super) fn render(
    page: &TunnelPageView,
    model: &TunnelPageModel,
    cx: &mut Context<TunnelPageView>,
) -> AnyElement {
    let theme = page.theme;
    let title = page.text(
        cx,
        if page
            .editor
            .as_ref()
            .is_some_and(|editor| editor.draft.is_editing())
        {
            keys::tunnels::EDIT_TITLE
        } else {
            keys::tunnels::NEW_TITLE
        },
    );
    let description = page.text(cx, keys::tunnels::DIALOG_DESCRIPTION);
    let body = body(page, model, cx);
    let footer = footer(page, cx);
    let focus = page.focus.clone();
    modal(
        theme,
        ModalParts {
            id: EDITOR_DIALOG_ID,
            trap_id: EDITOR_TRAP_ID,
            title,
            description,
            body: body.into_any_element(),
            footer,
            focus: &focus,
        },
        cx,
        TunnelPageView::editor_key,
    )
}

impl TunnelPageView {
    /// Escape closes the editor, Enter saves it; both wait for a running save.
    fn editor_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.as_ref().is_some_and(|editor| editor.saving) {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                window.prevent_default();
                cx.stop_propagation();
                self.close_editor(window, cx);
            }
            "enter" => {
                window.prevent_default();
                cx.stop_propagation();
                self.submit_editor(window, cx);
            }
            _ => {}
        }
    }
}

fn body(page: &TunnelPageView, model: &TunnelPageModel, cx: &mut Context<TunnelPageView>) -> Div {
    let theme = page.theme;
    let Some(view) = super::editor_fields::editor_view(page) else {
        return div();
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(kind_choices(page, &view, cx));
    column = column.child(profile_picker(page, model, &view, cx));
    column = column.child(name_field(page, &view, cx));
    column = column.child(bind_fields(page, &view, cx));
    if view.kind != TunnelKind::Dynamic {
        column = column.child(target_fields(page, &view, cx));
    }
    if exposes_bind_address(&view, cx) {
        column = column.child(warning(
            theme,
            EXPOSED_BIND_ID,
            page.text(cx, keys::tunnels::FORM_EXPOSED_WARNING),
        ));
    }
    column = column.child(auto_start_row(page, &view, cx));
    if let Some(message) = view.save_error.clone() {
        column = column.child(alert(theme, EDITOR_ERROR_ID, &message));
    }
    column
}

fn footer(page: &TunnelPageView, cx: &mut Context<TunnelPageView>) -> Div {
    let theme = page.theme;
    let saving = page.editor.as_ref().is_some_and(|editor| editor.saving);
    let cancel = page.text(cx, keys::COMMON_CANCEL);
    let save = page.text(cx, keys::COMMON_SAVE);
    let cancel_button = button(
        EDITOR_CANCEL_ID,
        cancel.clone(),
        Variant::Outline,
        ButtonSize::Sm,
        ButtonState::default(),
        theme,
    )
    .debug_selector(|| EDITOR_CANCEL_ID.to_string())
    .role(Role::Button)
    .aria_label(cancel)
    .on_click(cx.listener(|this, _, window, cx| this.close_editor(window, cx)));
    let mut save_button = button(
        EDITOR_SAVE_ID,
        save.clone(),
        Variant::Default,
        ButtonSize::Sm,
        ButtonState {
            disabled: saving,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(|| EDITOR_SAVE_ID.to_string())
    .role(Role::Button)
    .aria_label(save);
    if !saving {
        save_button =
            save_button.on_click(cx.listener(|this, _, window, cx| this.submit_editor(window, cx)));
    }
    div()
        .flex()
        .gap(px(6.0))
        .child(cancel_button)
        .child(save_button)
}

/// The draft a new dialog starts with, defaulting to the first saved host.
pub(super) fn new_draft(profiles: &[SavedSshProfileSummary]) -> TunnelRuleDraft {
    TunnelRuleDraft::for_new(profiles.first().map(|profile| profile.id.clone()))
}
