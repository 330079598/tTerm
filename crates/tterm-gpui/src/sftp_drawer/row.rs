//! One directory row: its icon and its six columns.
//!
//! The row is a fixed-height element so `uniform_list` can lay out only the
//! visible rows. Values are formatted by the same helpers the WebView uses,
//! and the columns share the header's weights so the two always line up.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, MouseButton, MouseDownEvent, Role, Stateful, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::view::format::{format_bytes, format_timestamp};
use tterm_core::sftp::view::sort::SftpSortColumn;
use tterm_ui::components::icons::{FILE, FOLDER, LINK, icon};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::panel::{ROW_HEIGHT, SftpDrawerView};

/// The column text size.
pub(super) const CELL_TEXT: f32 = 11.0;
/// The file name's text size, one step larger than the metadata.
const NAME_TEXT: f32 = 12.0;

pub(super) const NAME_WEIGHT: f32 = 0.3;
pub(super) const MODIFIED_WEIGHT: f32 = 0.24;
pub(super) const SIZE_WEIGHT: f32 = 0.1;
pub(super) const KIND_WEIGHT: f32 = 0.1;
pub(super) const PERMISSIONS_WEIGHT: f32 = 0.14;
pub(super) const OWNER_WEIGHT: f32 = 0.12;

/// The three localized kind names, resolved once per paint.
pub(super) struct KindLabels {
    file: String,
    folder: String,
    symlink: String,
}

impl KindLabels {
    pub(super) fn new(view: &SftpDrawerView, cx: &App) -> Self {
        Self {
            file: view.text(cx, keys::sftp::KIND_FILE),
            folder: view.text(cx, keys::sftp::KIND_FOLDER),
            symlink: view.text(cx, keys::sftp::KIND_SYMLINK),
        }
    }

    fn kind(&self, entry: &SftpDirectoryEntry) -> &str {
        if entry.is_symlink {
            &self.symlink
        } else if entry.is_dir {
            &self.folder
        } else {
            &self.file
        }
    }
}

impl SftpDrawerView {
    /// The row at `index` in the visible listing.
    ///
    /// A plain click selects the row alone; Cmd/Ctrl-click adds it to the
    /// selection and Shift-click selects the range from the anchor. A second
    /// click on a folder opens it, and a right-click opens the row menu at the
    /// pointer without disturbing which rows an action would target.
    pub(super) fn entry_row(
        index: usize,
        entry: &SftpDirectoryEntry,
        selected: bool,
        active: bool,
        theme: Theme,
        labels: &KindLabels,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = theme.colors;
        let (icon_data, icon_color) = entry_icon(entry, theme);
        let click_path = entry.path.clone();
        let open_path = entry.path.clone();
        let menu_path = entry.path.clone();
        let opens_folder = entry.is_dir;
        div()
            .id(("sftp-row", index))
            .debug_selector(move || format!("sftp-row-{index}"))
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .cursor_pointer()
            .role(Role::ListItem)
            .hover(move |style| style.bg(hsla(colors.muted, 0.6)))
            .when(selected, move |row| row.bg(hsla(colors.accent, 0.3)))
            .when(active, move |row| {
                row.bg(hsla(colors.accent, 0.45))
                    .border_l(px(2.0))
                    .border_color(hsla(colors.primary, 1.0))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let modifiers = event.modifiers();
                if modifiers.shift {
                    this.select_range_to_row(click_path.clone(), cx);
                    return;
                }
                if modifiers.platform || modifiers.control {
                    this.toggle_row_selection(click_path.clone(), cx);
                    return;
                }
                this.select(click_path.clone(), cx);
                if event.click_count() >= 2 && opens_folder {
                    this.navigate_to(open_path.clone(), cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The drawer transfers focus to itself on every mouse
                    // down inside it. The menu took the keyboard when it
                    // opened, so that transfer must not run afterwards.
                    window.prevent_default();
                    this.open_context_menu(&menu_path, event.position, window, cx);
                }),
            )
            .child(icon(icon_data, icon_color, 14.0))
            .child(column(
                NAME_WEIGHT,
                entry.name.clone(),
                hsla(colors.foreground, 1.0),
                NAME_TEXT,
            ))
            .child(column(
                MODIFIED_WEIGHT,
                format_timestamp(entry.modified_at),
                hsla(colors.muted_foreground, 1.0),
                CELL_TEXT,
            ))
            .child(column(
                SIZE_WEIGHT,
                entry_size(entry),
                hsla(colors.muted_foreground, 1.0),
                CELL_TEXT,
            ))
            .child(column(
                KIND_WEIGHT,
                labels.kind(entry).to_owned(),
                hsla(colors.muted_foreground, 1.0),
                CELL_TEXT,
            ))
            .child(column(
                PERMISSIONS_WEIGHT,
                entry.permissions.clone().unwrap_or_else(|| "--".to_owned()),
                hsla(colors.muted_foreground, 1.0),
                CELL_TEXT,
            ))
            .child(column(
                OWNER_WEIGHT,
                owner_label(entry),
                hsla(colors.muted_foreground, 1.0),
                CELL_TEXT,
            ))
    }
}

/// The weight of `column` in the header and in every row.
pub(super) fn column_weight(column: SftpSortColumn) -> f32 {
    match column {
        SftpSortColumn::Name => NAME_WEIGHT,
        SftpSortColumn::Modified => MODIFIED_WEIGHT,
        SftpSortColumn::Size => SIZE_WEIGHT,
        SftpSortColumn::Kind => KIND_WEIGHT,
        SftpSortColumn::Permissions => PERMISSIONS_WEIGHT,
        SftpSortColumn::Owner => OWNER_WEIGHT,
    }
}

fn column(grow: f32, text: String, color: gpui_kit::Hsla, size: f32) -> Div {
    div()
        .flex_grow(grow)
        .flex_basis(px(0.0))
        .min_w_0()
        .px(px(4.0))
        .truncate()
        .text_size(px(size))
        .text_color(color)
        .child(text)
}

fn entry_icon(entry: &SftpDirectoryEntry, theme: Theme) -> (&'static [u8], gpui_kit::Hsla) {
    let colors = theme.colors;
    if entry.is_symlink {
        (LINK, hsla(colors.warning, 1.0))
    } else if entry.is_dir {
        (FOLDER, hsla(colors.primary, 1.0))
    } else {
        (FILE, hsla(colors.muted_foreground, 1.0))
    }
}

fn entry_size(entry: &SftpDirectoryEntry) -> String {
    if entry.is_dir {
        "—".to_owned()
    } else {
        format_bytes(entry.size)
    }
}

/// `owner/group`, or whichever of the two the server reported.
fn owner_label(entry: &SftpDirectoryEntry) -> String {
    let owner = entry.owner.as_deref().map(str::trim).unwrap_or_default();
    let group = entry.group.as_deref().map(str::trim).unwrap_or_default();
    match (owner.is_empty(), group.is_empty()) {
        (false, false) => format!("{owner}/{group}"),
        (false, true) => owner.to_owned(),
        (true, false) => group.to_owned(),
        (true, true) => "--".to_owned(),
    }
}
