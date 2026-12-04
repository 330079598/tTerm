//! The directory table: sortable titles above a virtualized list of rows.
//!
//! The rows are painted by `uniform_list`, which lays out only the visible
//! window of a folder. A directory of ten thousand entries therefore costs
//! the same to draw as one of ten, and the controller's `visible_entries`
//! stays the single source of what is on screen.

use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, FontWeight, Role, Stateful, Window, div, px, uniform_list};
use std::collections::HashSet;

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::sftp::view::sort::{SFTP_SORT_COLUMNS, SftpSortColumn, SftpSortDirection};
use tterm_ui::components::icons::{TRIANGLE_ALERT, icon};
use tterm_ui::tokens::gpui::hsla;

use super::panel::{DrawerSnapshot, SftpDrawerView, TABLE_HEADER_HEIGHT};
use super::row::{CELL_TEXT, KindLabels, RowPaint, column_weight};

/// The scrollable body of the table.
pub const LIST_ID: &str = "sftp-entry-list";
/// The sortable column titles.
pub const TABLE_HEADER_ID: &str = "sftp-table-header";
/// The spinner state shown while a first listing arrives.
pub const LOADING_ID: &str = "sftp-drawer-loading";
/// The failure banner above the rows.
pub const ERROR_ID: &str = "sftp-drawer-error";
/// The button that repeats the failed request.
pub const RETRY_ID: &str = "sftp-drawer-retry";
/// The empty-folder state, filtered or not.
pub const EMPTY_ID: &str = "sftp-drawer-empty";

/// Which rows one paint highlights: the selection, the focused row and
/// whether selection mode is on.
struct RowHighlights {
    selected: HashSet<String>,
    active: Option<String>,
    selection_mode: bool,
}

impl RowHighlights {
    fn new(snapshot: &DrawerSnapshot) -> Self {
        Self {
            selected: snapshot.selected_paths.iter().cloned().collect(),
            active: snapshot.active_path.clone(),
            selection_mode: snapshot.selection_mode,
        }
    }

    fn is_selected(&self, path: &str) -> bool {
        self.selected.contains(path)
    }

    fn is_active(&self, path: &str) -> bool {
        self.active.as_deref() == Some(path)
    }
}

impl SftpDrawerView {
    /// Builds the table header, any failure banner, and the row list or its
    /// loading and empty states.
    pub(super) fn table(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let mut body = div().flex().flex_col().flex_1().min_h(px(0.0)).w_full();
        body = body.child(self.table_header(snapshot, cx));
        if let Some(error) = snapshot.error.clone() {
            body = body.child(self.error_banner(error, cx));
        }
        if snapshot.loading && snapshot.visible_count == 0 {
            body = body.child(self.state_message(keys::sftp::LOADING, LOADING_ID, cx));
        } else if snapshot.visible_count == 0 {
            body = body.child(self.empty_state(snapshot, cx));
        } else {
            body = body.child(self.entry_list(snapshot, cx));
        }
        body
    }

    fn table_header(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let mut header = div()
            .id(TABLE_HEADER_ID)
            .debug_selector(|| TABLE_HEADER_ID.to_string())
            .h(px(TABLE_HEADER_HEIGHT))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(6.0))
            .bg(hsla(colors.background, 1.0))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            // The rows lead with a 14 px entry icon; the titles keep its room
            // so every column starts on the same edge. Selection mode adds a
            // checkbox ahead of the icon and keeps the same room for it.
            .when(snapshot.selection_mode, |header| {
                header.child(div().flex_none().w(px(12.0)))
            })
            .child(div().flex_none().w(px(14.0)));
        for column in SFTP_SORT_COLUMNS {
            header = header.child(self.sort_button(column, snapshot, cx));
        }
        header
    }

    fn sort_button(
        &self,
        column: SftpSortColumn,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, column_label(column));
        let sorted = snapshot.preferences.sort.column == column;
        let ascending = snapshot.preferences.sort.direction == SftpSortDirection::Asc;
        let id = column_selector(column);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_grow(column_weight(column))
            .flex_basis(px(0.0))
            .min_w_0()
            .items_center()
            .gap(px(2.0))
            .h_full()
            .px(px(4.0))
            .rounded(px(3.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_sort(column, cx);
            }))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(CELL_TEXT))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(
                        colors.muted_foreground,
                        if sorted { 1.0 } else { 0.8 },
                    ))
                    .child(label),
            )
            .when(sorted, |button| {
                button.child(
                    div()
                        .flex_none()
                        .text_size(px(CELL_TEXT))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(if ascending { "↑" } else { "↓" }),
                )
            })
    }

    fn entry_list(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab_id = snapshot.tab_id.clone();
        let highlights = RowHighlights::new(snapshot);
        let count = snapshot.visible_count;
        let render = cx.processor(
            move |view: &mut SftpDrawerView,
                  range: std::ops::Range<usize>,
                  _window: &mut Window,
                  cx: &mut Context<Self>| {
                view.rows(&tab_id, &highlights, range, cx)
            },
        );
        div()
            .id(LIST_ID)
            .debug_selector(|| LIST_ID.to_string())
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .relative()
            .overflow_hidden()
            .on_click(cx.listener(|this, _, window, cx| {
                // A click here missed every row, so it clears what the
                // selection holds and leaves selection mode.
                this.clear_selection_from_blank(window, cx);
            }))
            .child(
                uniform_list("sftp-entry-rows", count, render)
                    .size_full()
                    .track_scroll(&self.list_scroll),
            )
    }

    /// The visible rows of one paint, cloned out of the controller's listing.
    fn rows(
        &mut self,
        tab_id: &str,
        highlights: &RowHighlights,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let entries = self
            .controller
            .with_state(tab_id, |state| {
                range
                    .filter_map(|index| {
                        state
                            .visible_entries
                            .get(index)
                            .cloned()
                            .map(|entry| (index, entry))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let labels = KindLabels::new(self, cx);
        let theme = self.theme;
        let selection_mode = highlights.selection_mode;
        entries
            .into_iter()
            .map(|(index, entry)| {
                let paint = RowPaint {
                    selected: highlights.is_selected(&entry.path),
                    active: highlights.is_active(&entry.path),
                    selection_mode,
                    theme,
                    labels: &labels,
                };
                Self::entry_row(index, &entry, paint, cx)
            })
            .collect()
    }

    fn error_banner(&self, error: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let retry = self.text(cx, keys::sftp::RETRY);
        div()
            .id(ERROR_ID)
            .debug_selector(|| ERROR_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .py(px(6.0))
            .bg(hsla(colors.destructive, 0.15))
            .border_b(px(1.0))
            .border_color(hsla(colors.destructive, 0.4))
            .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(CELL_TEXT))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(error),
            )
            .child(
                div()
                    .id(RETRY_ID)
                    .debug_selector(|| RETRY_ID.to_string())
                    .flex_none()
                    .px(px(8.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .rounded(px(4.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(retry.clone())
                    .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                    .child(retry),
            )
    }

    fn empty_state(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let filtered = snapshot.raw_count > 0;
        let title = self.text(
            cx,
            if filtered {
                keys::sftp::EMPTY_FILTERED
            } else {
                keys::sftp::EMPTY
            },
        );
        let hint = self.text(
            cx,
            if filtered {
                keys::sftp::EMPTY_FILTERED_HINT
            } else {
                keys::sftp::EMPTY_HINT
            },
        );
        div()
            .id(EMPTY_ID)
            .debug_selector(|| EMPTY_ID.to_string())
            .flex()
            .flex_1()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .p(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 0.9))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(260.0))
                    .text_size(px(CELL_TEXT))
                    .line_height(px(15.0))
                    .child(hint),
            )
    }

    fn state_message(&self, key: TranslationKey, id: &'static str, cx: &App) -> Stateful<Div> {
        let colors = self.theme.colors;
        let text = self.text(cx, key);
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .p(px(16.0))
            .text_size(px(CELL_TEXT))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(text)
    }
}

fn column_label(column: SftpSortColumn) -> TranslationKey {
    match column {
        SftpSortColumn::Name => keys::sftp::COLUMN_NAME,
        SftpSortColumn::Modified => keys::sftp::COLUMN_MODIFIED,
        SftpSortColumn::Size => keys::sftp::COLUMN_SIZE,
        SftpSortColumn::Kind => keys::sftp::COLUMN_KIND,
        SftpSortColumn::Permissions => keys::sftp::COLUMN_PERMISSIONS,
        SftpSortColumn::Owner => keys::sftp::COLUMN_OWNER,
    }
}

fn column_selector(column: SftpSortColumn) -> &'static str {
    match column {
        SftpSortColumn::Name => "sftp-sort-name",
        SftpSortColumn::Modified => "sftp-sort-modified",
        SftpSortColumn::Size => "sftp-sort-size",
        SftpSortColumn::Kind => "sftp-sort-kind",
        SftpSortColumn::Permissions => "sftp-sort-permissions",
        SftpSortColumn::Owner => "sftp-sort-owner",
    }
}
