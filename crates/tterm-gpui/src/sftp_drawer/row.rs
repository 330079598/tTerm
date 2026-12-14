//! One directory row: its icon and its six columns.
//!
//! The row is a fixed-height element so `uniform_list` can lay out only the
//! visible rows. Values are formatted by the same helpers the WebView uses,
//! and the columns grow by the same weights the header reads, so the two
//! always line up however far a divider has been dragged.

use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, Role, Stateful, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::sftp::entry::SftpDirectoryEntry;
use tterm_core::sftp::view::format::{format_bytes, format_timestamp};
use tterm_core::sftp::view::sort::SftpSortColumn;
use tterm_ui::components::icons::{CHECK, FILE, FOLDER, LINK, icon};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::column_widths::SftpColumnWidths;
use super::panel::{ROW_HEIGHT, SftpDrawerView};
use super::search_state::location_under;

/// The column text size.
pub(super) const CELL_TEXT: f32 = 11.0;
/// The file name's text size, one step larger than the metadata.
const NAME_TEXT: f32 = 12.0;
/// The room the row keeps between its icon and the table's edges.
pub(super) const ROW_PADDING: f32 = 14.0;
/// The room between two columns, which the header and the rows share.
pub(super) const COLUMN_GAP: f32 = 10.0;
/// The size of the entry icon, which the header leaves room for.
pub(super) const ICON_SIZE: f32 = 14.0;
/// The size of the selection checkbox, which the header leaves room for.
pub(super) const CHECKBOX_SIZE: f32 = 14.0;
/// The width of the accent bar at the row's left edge.
const ACCENT_BAR_WIDTH: f32 = 3.0;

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
    /// A plain click moves the focus to the row alone and a second one opens
    /// what it names: a folder becomes the drawer's directory and a file opens
    /// in the built-in editor. Cmd/Ctrl-click adds the row to the selection and
    /// Shift-click selects the range from the anchor, and both enter selection
    /// mode the way the WebView does. In selection mode a plain click toggles
    /// the row instead of replacing the selection, and a right-click opens the
    /// row menu at the pointer without disturbing which rows an action
    /// targets.
    pub(super) fn entry_row(
        index: usize,
        entry: &SftpDirectoryEntry,
        paint: RowPaint<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let RowPaint {
            selected,
            active,
            selection_mode,
            theme,
            labels,
            widths,
            root,
        } = paint;
        let colors = theme.colors;
        let (icon_data, icon_color) = entry_icon(entry, theme);
        let click_path = entry.path.clone();
        let open_path = entry.path.clone();
        let menu_path = entry.path.clone();
        let press_path = entry.path.clone();
        let opens_folder = entry.is_dir;
        let mut row = div()
            .id(("sftp-row", index))
            .debug_selector(move || format!("sftp-row-{index}"))
            .relative()
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .px(px(ROW_PADDING))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.3))
            .cursor_pointer()
            .role(Role::ListItem);
        row = apply_highlight(row, active, selected, theme);
        let location = root
            .map(|root| location_under(root, &entry.path))
            .filter(|location| !location.is_empty());
        let mut row = row
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                // The list below the rows clears the selection on a click;
                // this row handled its own, so the event must stop here.
                cx.stop_propagation();
                // A press that swept across rows ends with a click the
                // WebView ignores, so releasing a drag never collapses the
                // selection it just made.
                if this.take_pointer_suppression() {
                    return;
                }
                let modifiers = event.modifiers();
                if modifiers.shift {
                    this.enter_selection_mode(cx);
                    this.select_range_to_row(click_path.clone(), cx);
                    return;
                }
                if modifiers.platform || modifiers.control {
                    // The first modifier click promotes the row the plain
                    // click focused into the selection before it toggles the
                    // clicked row.
                    this.toggle_row_selection(click_path.clone(), cx);
                    return;
                }
                if selection_mode {
                    this.toggle_row_selection(click_path.clone(), cx);
                    return;
                }
                this.select(click_path.clone(), cx);
                if event.click_count() >= 2 && opens_folder {
                    this.navigate_to(open_path.clone(), cx);
                } else if event.click_count() >= 2 {
                    // The editor reads the one entry the drawer targets, so
                    // the row becomes that target before it opens.
                    this.open_remote_file_edit(window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // A suppression left by a drag-out that was released
                    // outside the window would otherwise swallow this press's
                    // click, so every press drops it first.
                    this.clear_drag_out_suppression();
                    // A modifier click decides the selection when it is
                    // released, so it starts no sweep and moves no focus.
                    if event.modifiers.shift || event.modifiers.platform || event.modifiers.control
                    {
                        return;
                    }
                    // A press on a highlighted row drags it, or the whole
                    // selection, out to the file manager; any other row
                    // sweeps a range instead. The entries are read before the
                    // press activates the row, as the WebView does.
                    let drag_entries = this
                        .controller
                        .supports_drag_out()
                        .then(|| this.drag_out_entries_for_press(&press_path))
                        .flatten();
                    if let Some(entries) = drag_entries {
                        this.begin_drag_out_press(event.position, entries, cx);
                    } else {
                        this.begin_row_pointer_sweep(press_path.clone(), cx);
                    }
                    // The press highlights the row before the click decides
                    // the selection, as the WebView's `onMouseDown` does.
                    this.activate_row(press_path.clone(), cx);
                    this.focus.focus(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    // The drawer transfers focus to itself on every mouse
                    // down inside it. The menu took the keyboard when it
                    // opened, so that transfer must not run afterwards.
                    window.prevent_default();
                    // A menu opened on a row makes it the focused row, so the
                    // keyboard that returns after the menu acts on it too.
                    this.activate_row(menu_path.clone(), cx);
                    this.open_context_menu(&menu_path, event.position, window, cx);
                }),
            );
        if selection_mode {
            row = row.child(selection_checkbox(index, entry, selected, theme, cx));
        }
        row.child(icon(icon_data, icon_color, ICON_SIZE))
            .child(name_cell(index, entry, location, selected, widths, theme))
            .children(metadata_cells(entry, labels, widths, theme))
            .children(highlight_bar(active, selected, theme))
    }
}

/// The name cell, with the folder a search of subfolders found it in.
fn name_cell(
    index: usize,
    entry: &SftpDirectoryEntry,
    location: Option<String>,
    selected: bool,
    widths: SftpColumnWidths,
    theme: Theme,
) -> Div {
    let colors = theme.colors;
    let name_weight = if selected { 600.0 } else { 400.0 };
    let mut name = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .flex_grow(widths.weight(SftpSortColumn::Name))
        .flex_basis(px(0.0))
        .min_w(px(0.0))
        .px(px(4.0))
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(NAME_TEXT))
                .font_weight(FontWeight(name_weight))
                .text_color(hsla(colors.foreground, 1.0))
                .child(entry.name.clone()),
        );
    if let Some(location) = location {
        // A search of subfolders names the folder a match sits in, so two
        // files of the same name stay apart.
        name = name.child(
            div()
                .id(("sftp-entry-location", index))
                .debug_selector(|| "sftp-entry-location".to_string())
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .text_size(px(CELL_TEXT))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(location),
        );
    }
    name
}

/// The five metadata cells, in the order the column titles sort them.
fn metadata_cells(
    entry: &SftpDirectoryEntry,
    labels: &KindLabels,
    widths: SftpColumnWidths,
    theme: Theme,
) -> [Div; 5] {
    let color = hsla(theme.colors.muted_foreground, 1.0);
    [
        column(
            widths.weight(SftpSortColumn::Modified),
            format_timestamp(entry.modified_at),
            color,
            CELL_TEXT,
        ),
        column(
            widths.weight(SftpSortColumn::Size),
            entry_size(entry),
            color,
            CELL_TEXT,
        ),
        column(
            widths.weight(SftpSortColumn::Kind),
            labels.kind(entry).to_owned(),
            color,
            CELL_TEXT,
        ),
        column(
            widths.weight(SftpSortColumn::Permissions),
            entry
                .permissions
                .clone()
                .unwrap_or_else(|| "----------".to_owned()),
            color,
            CELL_TEXT,
        ),
        column(
            widths.weight(SftpSortColumn::Owner),
            owner_label(entry),
            color,
            CELL_TEXT,
        ),
    ]
}

/// What one paint knows about a row before it is built.
pub(super) struct RowPaint<'a> {
    /// Whether the row is part of the selection.
    pub(super) selected: bool,
    /// Whether the row carries the keyboard focus.
    pub(super) active: bool,
    /// Whether a plain click toggles instead of replacing the selection.
    pub(super) selection_mode: bool,
    /// The palette the row is drawn in.
    pub(super) theme: Theme,
    /// The three localized kind names, resolved once per paint.
    pub(super) labels: &'a KindLabels,
    /// The column weights the table's header currently has.
    pub(super) widths: SftpColumnWidths,
    /// The folder a search of subfolders started from, while its matches are
    /// the rows; each row then names the folder it sits in.
    pub(super) root: Option<&'a str>,
}

/// Tints a row by what it is: the focused row, one of the selection's, or
/// both, and a hover while it is neither.
fn apply_highlight(
    mut row: Stateful<Div>,
    active: bool,
    selected: bool,
    theme: Theme,
) -> Stateful<Div> {
    let colors = theme.colors;
    if !active && !selected {
        return row.hover(move |style| style.bg(hsla(colors.accent, 0.16)));
    }
    let background = match (active, selected) {
        (true, true) => hsla(colors.primary, 0.28),
        (true, false) => hsla(colors.accent, 0.24),
        _ => hsla(colors.primary, 0.20),
    };
    row = row.bg(background);
    row
}

/// The bar at the row's left edge that marks the states a tint alone would
/// not separate enough, as `.sftp-row::before` does in the WebView.
fn highlight_bar(active: bool, selected: bool, theme: Theme) -> Option<Div> {
    let color = highlight_bar_color(active, selected, theme)?;
    Some(
        div()
            .absolute()
            .left_0()
            .top(px(4.0))
            .bottom(px(4.0))
            .w(px(ACCENT_BAR_WIDTH))
            .rounded(px(ACCENT_BAR_WIDTH))
            .bg(hsla(color, 1.0)),
    )
}

/// The tint of the left accent bar for one row's state.
///
/// A selected row takes precedence over the focused one, as
/// `.sftp-row-selected::before` follows `.sftp-row-active::before` in the
/// WebView's stylesheet.
pub(super) fn highlight_bar_color(active: bool, selected: bool, theme: Theme) -> Option<Hsl> {
    match (active, selected) {
        (_, true) => Some(theme.colors.primary),
        (true, false) => Some(theme.colors.accent),
        (false, false) => None,
    }
}

/// The checkbox a row shows in selection mode.
///
/// Its press stops at the box so the row below it starts no pointer sweep;
/// its own click toggles the row and takes the keyboard, which the stopped
/// press skips the way the WebView's checkbox does.
fn selection_checkbox(
    index: usize,
    entry: &SftpDirectoryEntry,
    selected: bool,
    theme: Theme,
    cx: &mut Context<SftpDrawerView>,
) -> Stateful<Div> {
    let colors = theme.colors;
    let label = entry.name.clone();
    let toggle_path = entry.path.clone();
    div()
        .id(("sftp-row-check", index))
        .debug_selector(move || format!("sftp-row-check-{index}"))
        .flex_none()
        .size(px(CHECKBOX_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.0))
        .border(px(1.0))
        .border_color(hsla(
            if selected {
                colors.primary
            } else {
                colors.border
            },
            1.0,
        ))
        .when(selected, move |box_| box_.bg(hsla(colors.primary, 1.0)))
        .role(Role::CheckBox)
        .aria_label(label)
        .aria_selected(selected)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| {
                // The press stops at the box, so the row below it starts no
                // pointer sweep; the click toggles the row itself.
                cx.stop_propagation();
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.focus.focus(window, cx);
            this.toggle_row_selection(toggle_path.clone(), cx);
        }))
        .when(selected, move |box_| {
            box_.child(icon(CHECK, hsla(colors.primary_foreground, 1.0), 10.0))
        })
}

fn column(grow: f32, text: String, color: gpui_kit::Hsla, size: f32) -> Div {
    div()
        .flex_grow(grow)
        .flex_basis(px(0.0))
        .min_w(px(0.0))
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
        "--".to_owned()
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
