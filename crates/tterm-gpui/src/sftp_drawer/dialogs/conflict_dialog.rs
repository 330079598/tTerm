//! The transfer conflict prompt, from
//! `src/components/SftpDrawer/SftpConflictDialog.tsx`.
//!
//! The prompt names the files that already exist, marks the newer side when
//! both modification times are known, and offers the four policies. The
//! chosen policy is remembered only when the prompt is resolved, so closing it
//! without choosing keeps the previous one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::sftp::conflict::ConflictPolicy;
use tterm_ui::components::button::Variant;
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::dialog_state::{SftpConflictDirection, SftpDialogState};
use super::super::panel::{DrawerSnapshot, SftpDrawerView};
use super::CONFLICT_DIALOG_ID;
use super::conflict_rows::conflict_row;
use super::shell::{ModalParts, footer_button, modal};

/// The height the conflict list scrolls within, matching `max-h-48`.
const LIST_MAX_HEIGHT: f32 = 192.0;
const CELL_TEXT: f32 = 10.0;

/// The policies in the order the prompt offers them.
const POLICIES: [ConflictPolicy; 4] = [
    ConflictPolicy::OverwriteIfNewer,
    ConflictPolicy::Overwrite,
    ConflictPolicy::Skip,
    ConflictPolicy::Rename,
];

/// The upload/download conflict prompt.
pub(super) fn render(
    view: &mut SftpDrawerView,
    snapshot: &DrawerSnapshot,
    cx: &mut Context<SftpDrawerView>,
) -> AnyElement {
    let SftpDialogState::Conflict {
        direction,
        report,
        policy,
    } = &snapshot.dialog
    else {
        return div().into_any_element();
    };
    let theme = view.theme;
    let direction = *direction;
    let policy = *policy;
    let total = report.total;
    let file_count = report.file_count;
    let hidden = total.saturating_sub(report.conflicts.len());
    let title = view.text_with(cx, keys::sftp::CONFLICT_TITLE, Some(total), &[]);
    let files = file_count.to_string();
    let description_key = match direction {
        SftpConflictDirection::Upload => keys::sftp::CONFLICT_UPLOAD_DESCRIPTION,
        SftpConflictDirection::Download => keys::sftp::CONFLICT_DOWNLOAD_DESCRIPTION,
    };
    let description = view.text_with(
        cx,
        description_key,
        Some(total),
        &[("fileCount", ArgumentValue::Text(&files))],
    );
    let mut list = div()
        .id("sftp-conflict-list")
        .max_h(px(LIST_MAX_HEIGHT))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(theme.colors.border, 1.0));
    for (index, conflict) in report.conflicts.iter().enumerate() {
        list = list.child(conflict_row(view, theme, index, conflict, direction, cx));
    }
    if hidden > 0 {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .text_size(px(CELL_TEXT))
                .text_color(hsla(theme.colors.muted_foreground, 1.0))
                .child(view.text_with(cx, keys::sftp::CONFLICT_MORE, Some(hidden), &[])),
        );
    }
    let list = ScrollContainer::with_vertical_scrollbar("sftp-conflict-list-scroll", list);
    let policies = policies(view, policy, cx);
    let body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(list)
        .child(policies)
        .into_any_element();
    let footer = footer(view, cx);
    modal(
        theme,
        ModalParts {
            id: CONFLICT_DIALOG_ID,
            trap: true,
            trap_id: "sftp-conflict-trap",
            title,
            description,
            body,
            footer,
            focus: &view.dialog_focus,
        },
        cx,
        SftpDrawerView::dialog_key,
    )
}

/// The four policy options, each a radio row with a title and a description.
fn policies(
    view: &SftpDrawerView,
    selected: ConflictPolicy,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let theme = view.theme;
    let label = view.text(cx, keys::sftp::CONFLICT_POLICY_LABEL);
    let mut group = div()
        .id("sftp-conflict-policies")
        .flex()
        .flex_col()
        .gap(px(6.0))
        .role(Role::Group)
        .aria_label(label);
    for policy in POLICIES {
        let (title, description) = policy_text(view, policy, cx);
        group = group.child(policy_row(
            theme,
            policy,
            &title,
            &description,
            policy == selected,
            cx,
        ));
    }
    group
}

/// One policy radio row.
fn policy_row(
    theme: Theme,
    policy: ConflictPolicy,
    title: &str,
    description: &str,
    selected: bool,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let id = format!("sftp-conflict-policy-{}", policy_key(policy));
    let aria = title.to_owned();
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .flex()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected { colors.ring } else { colors.border },
            1.0,
        ))
        .when(selected, |row| row.bg(hsla(colors.primary, 0.1)))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(selected)
        .aria_label(aria)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.choose_conflict_policy(policy, cx);
        }))
        .child(
            div()
                .mt(px(2.0))
                .size(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(1.0))
                .border_color(hsla(colors.ring, 1.0))
                .when(selected, |dot| {
                    dot.child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(hsla(colors.primary, 1.0)),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(description.to_owned()),
                ),
        )
}

/// The Cancel Transfer and Continue buttons.
fn footer(view: &SftpDrawerView, cx: &mut Context<SftpDrawerView>) -> Div {
    let theme = view.theme;
    let cancel_label = view.text(cx, keys::sftp::CONFLICT_CANCEL);
    let continue_label = view.text(cx, keys::sftp::CONFLICT_CONTINUE);
    let cancel = footer_button(
        "sftp-conflict-cancel",
        &cancel_label,
        Variant::Outline,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.cancel_dialog(window, cx)));
    let confirm = footer_button(
        "sftp-conflict-continue",
        &continue_label,
        Variant::Default,
        false,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| this.submit_dialog(window, cx)));
    div().flex().gap(px(8.0)).child(cancel).child(confirm)
}

fn policy_text(
    view: &SftpDrawerView,
    policy: ConflictPolicy,
    cx: &mut Context<SftpDrawerView>,
) -> (String, String) {
    let (title, description) = match policy {
        ConflictPolicy::OverwriteIfNewer => (
            keys::sftp::CONFLICT_POLICY_OVERWRITE_IF_NEWER,
            keys::sftp::CONFLICT_POLICY_OVERWRITE_IF_NEWER_DESC,
        ),
        ConflictPolicy::Overwrite => (
            keys::sftp::CONFLICT_POLICY_OVERWRITE,
            keys::sftp::CONFLICT_POLICY_OVERWRITE_DESC,
        ),
        ConflictPolicy::Skip => (
            keys::sftp::CONFLICT_POLICY_SKIP,
            keys::sftp::CONFLICT_POLICY_SKIP_DESC,
        ),
        ConflictPolicy::Rename => (
            keys::sftp::CONFLICT_POLICY_RENAME,
            keys::sftp::CONFLICT_POLICY_RENAME_DESC,
        ),
    };
    (view.text(cx, title), view.text(cx, description))
}

fn policy_key(policy: ConflictPolicy) -> &'static str {
    match policy {
        ConflictPolicy::OverwriteIfNewer => "overwriteIfNewer",
        ConflictPolicy::Overwrite => "overwrite",
        ConflictPolicy::Skip => "skip",
        ConflictPolicy::Rename => "rename",
    }
}
