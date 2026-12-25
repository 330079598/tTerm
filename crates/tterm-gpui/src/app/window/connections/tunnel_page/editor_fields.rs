//! The editor dialog's fields, chips and inline validation messages.
//!
//! They live beside the dialog shell so neither file has to hold every control
//! the form draws. Every control reads the editor's cloned snapshot, which
//! keeps the page borrowed only for translations and click handlers.

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, FontWeight, Role, Stateful, Toggled, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::profiles::launch::SavedSshProfileSummary;
use tterm_core::tunnel::types::TunnelKind;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::data::TunnelPageModel;
use super::draft::TunnelDraftError;
use super::editor_dialog::{
    EDITOR_AUTO_START_ID, EDITOR_BIND_HOST_ID, EDITOR_BIND_PORT_ID, EDITOR_DEST_HOST_ID,
    EDITOR_DEST_PORT_ID, EDITOR_KIND_DESCRIPTION_ID, EDITOR_KIND_PREFIX, EDITOR_NAME_ID,
    EDITOR_NO_HOSTS_ID, EDITOR_PROFILE_CHOICES_ID, EDITOR_PROFILE_PREFIX, ERROR_BIND_HOST_ID,
    ERROR_BIND_PORT_ID, ERROR_DEST_HOST_ID, ERROR_DEST_PORT_ID, ERROR_NAME_ID, ERROR_PROFILE_ID,
};
use super::modal::{field, field_error, hint, option_chip, text_input};
use super::view::TunnelPageView;

/// The loopback spellings that keep a bind address private to this device.
const LOOPBACK_HOSTS: [&str; 4] = ["127.0.0.1", "localhost", "::1", "[::1]"];

/// The kinds in the order the dialog offers them.
const KINDS: [TunnelKind; 3] = [TunnelKind::Local, TunnelKind::Remote, TunnelKind::Dynamic];

/// The editor's values, cloned so the body can translate labels while it
/// still borrows the page.
pub(super) struct EditorView {
    pub(super) kind: TunnelKind,
    pub(super) profile_id: String,
    pub(super) auto_start: bool,
    pub(super) name: Entity<InputState>,
    pub(super) bind_address: Entity<InputState>,
    pub(super) bind_port: Entity<InputState>,
    pub(super) target_host: Entity<InputState>,
    pub(super) target_port: Entity<InputState>,
    pub(super) error: Option<TunnelDraftError>,
    pub(super) save_error: Option<String>,
}

pub(super) fn editor_view(page: &TunnelPageView) -> Option<EditorView> {
    let editor = page.editor.as_ref()?;
    Some(EditorView {
        kind: editor.draft.kind,
        profile_id: editor.draft.profile_id.clone(),
        auto_start: editor.draft.auto_start,
        name: editor.inputs.name.clone(),
        bind_address: editor.inputs.bind_address.clone(),
        bind_port: editor.inputs.bind_port.clone(),
        target_host: editor.inputs.target_host.clone(),
        target_port: editor.inputs.target_port.clone(),
        error: editor.error.clone(),
        save_error: editor.save_error.clone(),
    })
}

pub(super) fn kind_choices(
    page: &TunnelPageView,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Div {
    let theme = page.theme;
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for kind in KINDS {
        chips = chips.child(option_chip(
            theme,
            format!("{EDITOR_KIND_PREFIX}{}", kind_suffix(kind)),
            page.text(cx, kind_title(kind)),
            kind == view.kind,
            false,
            cx,
            move |this, window, cx| this.set_editor_kind(kind, window, cx),
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(FontWeight(500.0))
                .child(page.text(cx, keys::tunnels::FORM_TYPE)),
        )
        .child(chips)
        .child(
            div()
                .id(EDITOR_KIND_DESCRIPTION_ID)
                .debug_selector(|| EDITOR_KIND_DESCRIPTION_ID.to_string())
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(page.text(cx, kind_description(view.kind))),
        )
}

pub(super) fn profile_picker(
    page: &TunnelPageView,
    model: &TunnelPageModel,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Div {
    let theme = page.theme;
    let mut chips = div().flex().flex_wrap().gap(px(6.0));
    for profile in &model.profiles {
        let id = profile.id.clone();
        chips = chips.child(option_chip(
            theme,
            format!("{EDITOR_PROFILE_PREFIX}{id}"),
            profile_label(profile),
            id == view.profile_id,
            false,
            cx,
            move |this, _, cx| this.set_editor_profile(id.clone(), cx),
        ));
    }
    let mut field = div()
        .flex()
        .flex_col()
        .child(
            div()
                .mb(px(5.0))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .font_weight(FontWeight(500.0))
                .child(page.text(cx, keys::tunnels::FORM_HOST)),
        )
        .child(
            // A long host list scrolls here instead of stretching the dialog.
            ScrollContainer::with_vertical_scrollbar(
                EDITOR_PROFILE_CHOICES_ID,
                div()
                    .id(EDITOR_PROFILE_CHOICES_ID)
                    .debug_selector(|| EDITOR_PROFILE_CHOICES_ID.to_string())
                    .max_h(px(72.0))
                    .child(chips),
            ),
        );
    if model.profiles.is_empty() {
        field = field.child(
            div()
                .id(EDITOR_NO_HOSTS_ID)
                .debug_selector(|| EDITOR_NO_HOSTS_ID.to_string())
                .child(hint(theme, page.text(cx, keys::tunnels::FORM_NO_HOSTS))),
        );
    }
    field.children(field_message(
        theme,
        view,
        TunnelDraftError::Profile,
        ERROR_PROFILE_ID,
        page,
        cx,
    ))
}

pub(super) fn name_field(
    page: &TunnelPageView,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Stateful<Div> {
    let theme = page.theme;
    field(
        theme,
        EDITOR_NAME_ID,
        page.text(cx, keys::tunnels::FORM_NAME),
        text_input(theme, &view.name),
        field_message(theme, view, TunnelDraftError::Name, ERROR_NAME_ID, page, cx),
    )
}

pub(super) fn bind_fields(
    page: &TunnelPageView,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Div {
    let theme = page.theme;
    let bind_label = page.text(
        cx,
        if view.kind == TunnelKind::Remote {
            keys::tunnels::FORM_REMOTE_BIND
        } else {
            keys::tunnels::FORM_LOCAL_BIND
        },
    );
    div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(field(
                theme,
                EDITOR_BIND_HOST_ID,
                bind_label,
                div()
                    .font_family("monospace")
                    .child(text_input(theme, &view.bind_address)),
                field_message(
                    theme,
                    view,
                    TunnelDraftError::BindAddress,
                    ERROR_BIND_HOST_ID,
                    page,
                    cx,
                ),
            )),
        )
        .child(
            div().w(px(112.0)).child(field(
                theme,
                EDITOR_BIND_PORT_ID,
                page.text(cx, keys::tunnels::FORM_PORT),
                div()
                    .font_family("monospace")
                    .child(text_input(theme, &view.bind_port)),
                field_message(
                    theme,
                    view,
                    TunnelDraftError::BindPort,
                    ERROR_BIND_PORT_ID,
                    page,
                    cx,
                ),
            )),
        )
}

pub(super) fn target_fields(
    page: &TunnelPageView,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Div {
    let theme = page.theme;
    let dest_label = page.text(
        cx,
        if view.kind == TunnelKind::Remote {
            keys::tunnels::FORM_REMOTE_DEST
        } else {
            keys::tunnels::FORM_LOCAL_DEST
        },
    );
    div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(field(
                theme,
                EDITOR_DEST_HOST_ID,
                dest_label,
                div()
                    .font_family("monospace")
                    .child(text_input(theme, &view.target_host)),
                field_message(
                    theme,
                    view,
                    TunnelDraftError::TargetHost,
                    ERROR_DEST_HOST_ID,
                    page,
                    cx,
                ),
            )),
        )
        .child(
            div().w(px(112.0)).child(field(
                theme,
                EDITOR_DEST_PORT_ID,
                page.text(cx, keys::tunnels::FORM_PORT),
                div()
                    .font_family("monospace")
                    .child(text_input(theme, &view.target_port)),
                field_message(
                    theme,
                    view,
                    TunnelDraftError::TargetPort,
                    ERROR_DEST_PORT_ID,
                    page,
                    cx,
                ),
            )),
        )
}

pub(super) fn auto_start_row(
    page: &TunnelPageView,
    view: &EditorView,
    cx: &mut Context<TunnelPageView>,
) -> Stateful<Div> {
    let theme = page.theme;
    let colors = theme.colors;
    let checked = view.auto_start;
    let label = page.text(cx, keys::tunnels::FORM_AUTO_START);
    div()
        .id(EDITOR_AUTO_START_ID)
        .debug_selector(|| EDITOR_AUTO_START_ID.to_string())
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .flex()
        .items_start()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .cursor_pointer()
        .on_click(cx.listener(|this, _, _, cx| this.toggle_editor_auto_start(cx)))
        .child(
            div()
                .size(px(16.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border(px(1.0))
                .border_color(hsla(colors.border, 1.0))
                .when(checked, |checkbox| {
                    checkbox
                        .bg(hsla(colors.primary, 1.0))
                        .text_color(hsla(colors.primary_foreground, 1.0))
                        .child("✓")
                }),
        )
        .child(
            div()
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .font_weight(FontWeight(500.0))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(page.text(cx, keys::tunnels::FORM_AUTO_START_DESCRIPTION)),
                ),
        )
}

/// The inline message for one field, shown only while that field stopped the
/// last save.
fn field_message(
    theme: Theme,
    view: &EditorView,
    field: TunnelDraftError,
    id: &'static str,
    page: &TunnelPageView,
    cx: &App,
) -> Option<Stateful<Div>> {
    if view.error.as_ref() != Some(&field) {
        return None;
    }
    let key = field.message_key()?;
    Some(field_error(theme, id, page.text(cx, key)))
}

pub(super) fn exposes_bind_address(view: &EditorView, cx: &App) -> bool {
    if view.kind == TunnelKind::Remote {
        return false;
    }
    let address = view.bind_address.read(cx).value().to_string();
    let address = address.trim();
    !address.is_empty() && !LOOPBACK_HOSTS.contains(&address)
}

fn kind_title(kind: TunnelKind) -> TranslationKey {
    match kind {
        TunnelKind::Local => keys::tunnels::KIND_LOCAL_TITLE,
        TunnelKind::Remote => keys::tunnels::KIND_REMOTE_TITLE,
        TunnelKind::Dynamic => keys::tunnels::KIND_DYNAMIC_TITLE,
    }
}

fn kind_description(kind: TunnelKind) -> TranslationKey {
    match kind {
        TunnelKind::Local => keys::tunnels::KIND_LOCAL_DESCRIPTION,
        TunnelKind::Remote => keys::tunnels::KIND_REMOTE_DESCRIPTION,
        TunnelKind::Dynamic => keys::tunnels::KIND_DYNAMIC_DESCRIPTION,
    }
}

fn kind_suffix(kind: TunnelKind) -> &'static str {
    match kind {
        TunnelKind::Local => "local",
        TunnelKind::Remote => "remote",
        TunnelKind::Dynamic => "dynamic",
    }
}

fn profile_label(profile: &SavedSshProfileSummary) -> String {
    let endpoint = profile.endpoint();
    if profile.name.trim().is_empty() {
        return endpoint;
    }
    if endpoint.is_empty() {
        return profile.name.clone();
    }
    format!("{} — {endpoint}", profile.name)
}
