//! One conflict row and the values it formats.
//!
//! The row names the file both sides share, shows each side's size and
//! modification time, and marks the strictly newer one when that can be told.
//! A target that is a folder says so instead of showing its metadata.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::sftp::internal::api::conflict::TransferConflict;
use tterm_core::sftp::view::format::{format_bytes, format_timestamp};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::dialog_state::{SftpConflictDirection, SftpNewerSide, newer_side};
use super::super::panel::SftpDrawerView;

const CELL_TEXT: f32 = 10.0;

/// One conflicting file: its name, target path and both sides' details.
pub(super) fn conflict_row(
    view: &SftpDrawerView,
    theme: Theme,
    index: usize,
    conflict: &TransferConflict,
    direction: SftpConflictDirection,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let newer = newer_side(conflict);
    let (source_key, target_key) = match direction {
        SftpConflictDirection::Upload => (keys::sftp::CONFLICT_LOCAL, keys::sftp::CONFLICT_REMOTE),
        SftpConflictDirection::Download => {
            (keys::sftp::CONFLICT_REMOTE, keys::sftp::CONFLICT_LOCAL)
        }
    };
    let source_label = view.text(cx, source_key);
    let target_label = view.text(cx, target_key);
    let source_newer = newer == Some(SftpNewerSide::Source);
    let target_newer = newer == Some(SftpNewerSide::Target);
    let newer_label = view.text(cx, keys::sftp::CONFLICT_NEWER);
    let folder_label = view.text(cx, keys::sftp::CONFLICT_TARGET_IS_FOLDER);
    let name = base_name(&conflict.target_path);
    let mut target = div()
        .flex()
        .gap(px(8.0))
        .text_size(px(CELL_TEXT))
        .text_color(hsla(colors.muted_foreground, 1.0));
    if conflict.target_is_dir {
        target = target.child(
            div()
                .text_color(hsla(colors.destructive, 1.0))
                .child(folder_label),
        );
    } else {
        target = target
            .child(format_bytes(Some(conflict.target_size)))
            .child(format_mtime(conflict.target_mtime));
        if target_newer {
            target = target.child(newer_badge(theme, index, "target", &newer_label));
        }
    }
    let mut source = div()
        .flex()
        .gap(px(8.0))
        .text_size(px(CELL_TEXT))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(format_bytes(Some(conflict.source_size)))
        .child(format_mtime(conflict.source_mtime));
    if source_newer {
        source = source.child(newer_badge(theme, index, "source", &newer_label));
    }
    div()
        .id(("sftp-conflict-row", index))
        .debug_selector(move || format!("sftp-conflict-row-{index}"))
        .px(px(12.0))
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .border_b(px(1.0))
        .border_color(hsla(colors.border, 1.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui_kit::FontWeight(500.0))
                .truncate()
                .child(name),
        )
        .child(
            div()
                .text_size(px(CELL_TEXT))
                .text_color(hsla(colors.muted_foreground, 0.8))
                .truncate()
                .child(conflict.target_path.clone()),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(52.0))
                        .text_size(px(CELL_TEXT))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(source_label),
                )
                .child(source),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(52.0))
                        .text_size(px(CELL_TEXT))
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(target_label),
                )
                .child(target),
        )
}

fn newer_badge(theme: Theme, index: usize, side: &str, label: &str) -> Stateful<Div> {
    let colors = theme.colors;
    let id = format!("sftp-conflict-newer-{index}-{side}");
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .text_size(px(CELL_TEXT))
        .font_weight(gpui_kit::FontWeight(500.0))
        .text_color(hsla(colors.primary, 1.0))
        .child(label.to_owned())
}

/// The file name at the end of a path, ignoring a trailing separator.
fn base_name(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rsplit(['/', '\\']).next() {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// A conflict's modification time, which the report carries in seconds.
fn format_mtime(seconds: Option<i64>) -> String {
    format_timestamp(seconds.map(|seconds| seconds.saturating_mul(1000)))
}
