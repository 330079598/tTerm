//! The directory table: sortable titles above a virtualized list of rows.
//!
//! The rows are painted by `uniform_list`, which lays out only the visible
//! window of a folder. A directory of ten thousand entries therefore costs
//! the same to draw as one of ten, and the controller's `visible_entries`
//! stays the single source of what is on screen.
//!
//! The titles above the rows carry the table's other two controls: the last
//! column stands in as the result summary while a filter or selection mode
//! narrows the rows, and every other column ends in a divider that moves
//! weight between the two columns it separates.

use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, CursorStyle, DispatchPhase, Div, FontWeight, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Role, Stateful, TextAlign, Window, canvas, div,
    px, uniform_list,
};
use std::collections::HashSet;
use std::rc::Rc;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;

use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey};
use tterm_core::sftp::view::sort::{SFTP_SORT_COLUMNS, SftpSortColumn, SftpSortDirection};
use tterm_ui::components::icons::{
    ARROW_DOWN, ARROW_UP, ARROW_UP_FROM_LINE, FILE, FOLDER_PLUS, ROTATE_CCW, TRIANGLE_ALERT, icon,
};
use tterm_ui::components::scrollbar::vertical_scrollbar;
use tterm_ui::components::spinner::spinner;
use tterm_ui::tokens::gpui::hsla;

use super::column_widths::{ColumnResizeDrag, SFTP_COLUMN_COUNT, column_index, resize_column_pair};
use super::panel::{DrawerSnapshot, SftpDrawerView, TABLE_HEADER_HEIGHT};
use super::row::{
    CELL_TEXT, CHECKBOX_SIZE, COLUMN_GAP, ICON_SIZE, KindLabels, ROW_PADDING, RowPaint,
};
use crate::app_window::chrome::shell::content_alpha;

/// The scrollable body of the table.
pub const LIST_ID: &str = "sftp-entry-list";
/// The sortable column titles.
pub const TABLE_HEADER_ID: &str = "sftp-table-header";
/// The count that stands in for the last column's title while a filter or
/// selection mode narrows the rows.
pub const SUMMARY_ID: &str = "sftp-header-summary";
/// The spinner state shown while a first listing arrives.
pub const LOADING_ID: &str = "sftp-drawer-loading";
/// The failure banner above the rows, or the centered failure without any.
pub const ERROR_ID: &str = "sftp-drawer-error";
/// The button that repeats the failed request.
pub const RETRY_ID: &str = "sftp-drawer-retry";
/// The empty-folder state, filtered or not.
pub const EMPTY_ID: &str = "sftp-drawer-empty";
/// The hint card shown while local paths hover the table.
pub const DRAG_OVERLAY_ID: &str = "sftp-drag-overlay";

/// The divider at the right edge of one column.
fn resizer_id(index: usize) -> String {
    format!("sftp-col-resizer-{index}")
}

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
    /// Builds the table: its titles, the rows or the loading, failure and
    /// empty states, and the drop hint above them.
    pub(super) fn table(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Div {
        let mut body = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .w_full();
        if shows_table_header(snapshot) {
            body = body.child(self.table_header(snapshot, cx));
        }
        if snapshot.loading && snapshot.visible_count == 0 {
            body = body.child(self.loading_state(snapshot, cx));
        } else if let Some(error) = snapshot.error.clone()
            && snapshot.visible_count == 0
        {
            body = body.child(self.failure_state(error, cx));
        } else if snapshot.visible_count == 0 && !searching_subfolders(snapshot) {
            body = body.child(self.empty_state(snapshot, cx));
        } else if snapshot.visible_count > 0 {
            body = body.child(self.entry_list(snapshot, cx));
        }
        body = body.child(self.resize_tracker(cx));
        if self.drag_over {
            body = body.child(self.drop_hint(snapshot, cx));
        }
        body
    }

    /// The column titles, which sort by their column and can be dragged
    /// wider from their right edge.
    fn table_header(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let summary = self.result_summary(snapshot, cx);
        let mut header = div()
            .id(TABLE_HEADER_ID)
            .debug_selector(|| TABLE_HEADER_ID.to_string())
            .h(px(TABLE_HEADER_HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(COLUMN_GAP))
            .px(px(ROW_PADDING))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 0.48))
            // The rows lead with a checkbox in selection mode and then an
            // entry icon; the titles keep both rooms so every column starts on
            // the same edge as the values below it.
            .when(snapshot.selection_mode, |header| {
                header.child(div().flex_none().w(px(CHECKBOX_SIZE)))
            })
            .child(div().flex_none().w(px(ICON_SIZE)));
        for column in SFTP_SORT_COLUMNS {
            header = header.child(self.header_cell(column, snapshot, summary.as_deref(), cx));
        }
        header
    }

    /// One column title, which the last column trades for the result summary
    /// while a filter or selection mode is on.
    fn header_cell(
        &self,
        column: SftpSortColumn,
        snapshot: &DrawerSnapshot,
        summary: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let is_last = column == SftpSortColumn::Owner;
        let cell = div()
            .relative()
            .flex()
            .items_center()
            .flex_grow(snapshot.column_widths.weight(column))
            .flex_basis(px(0.0))
            .min_w(px(0.0))
            .h_full()
            .px(px(CELL_PADDING));
        if let Some(summary) = summary.filter(|_| is_last) {
            // The summary is a count, not a column title, so it never sorts.
            return cell.justify_end().child(
                div()
                    .id(SUMMARY_ID)
                    .debug_selector(|| SUMMARY_ID.to_string())
                    .min_w(px(0.0))
                    .truncate()
                    .text_align(TextAlign::Right)
                    .text_size(px(CELL_TEXT))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.muted_foreground, 0.78))
                    .child(summary.to_owned()),
            );
        }
        let mut cell = cell.child(self.sort_button(column, snapshot, cx));
        if !is_last {
            cell = cell.child(self.column_resizer(column, snapshot, cx));
        }
        cell
    }

    fn sort_button(
        &self,
        column: SftpSortColumn,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, column_label(column)).to_uppercase();
        let sorted = snapshot.preferences.sort.column == column;
        let ascending = snapshot.preferences.sort.direction == SftpSortDirection::Asc;
        let id = column_selector(column);
        let tint = if sorted {
            hsla(colors.foreground, 1.0)
        } else {
            hsla(colors.muted_foreground, 1.0)
        };
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .group(id)
            .flex()
            .items_center()
            .gap(px(4.0))
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_sort(column, cx);
            }))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(CELL_TEXT))
                    .font_weight(FontWeight(700.0))
                    .text_color(tint)
                    // The WebView lights the title up on hover and keeps it
                    // lit while it sorts; the label cannot restyle itself
                    // from its parent, so the button names the hover group.
                    .group_hover(id, move |style| {
                        style.text_color(hsla(colors.foreground, 1.0))
                    })
                    .child(label),
            )
            .when(sorted, move |button| {
                let arrow = if ascending { ARROW_UP } else { ARROW_DOWN };
                button.action_icon(arrow, hsla(colors.foreground, 1.0), 11.0)
            })
    }

    /// The divider on the right edge of one column, which a drag moves.
    fn column_resizer(
        &self,
        column: SftpSortColumn,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let index = column_index(column);
        let id = resizer_id(index);
        let group = format!("{id}-track");
        let name = self.text(cx, column_label(column));
        let label = self.text_with(
            cx,
            keys::sftp::COLUMN_RESIZE,
            None,
            &[("column", ArgumentValue::Text(&name))],
        );
        let start_weights = snapshot.column_widths.weights();
        let pixels_per_weight = self.pixels_per_weight(snapshot);
        let dragging = self.column_resize.is_some_and(|drag| drag.index == index);
        div()
            .id(id.clone())
            .debug_selector(move || id.clone())
            .group(group.clone())
            // The handle reaches past the title's own box so the divider stays
            // under the pointer while it is dragged, as the WebView's does.
            .absolute()
            .top(px(-4.0))
            .bottom(px(-4.0))
            .right(px(-5.0))
            .w(px(12.0))
            .flex()
            .items_center()
            .justify_end()
            .cursor(CursorStyle::ResizeLeftRight)
            .role(Role::Button)
            .aria_label(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.begin_column_resize(
                        index,
                        event.position.x.into(),
                        start_weights,
                        pixels_per_weight,
                        cx,
                    );
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .w(px(2.0))
                    .h(px(16.0))
                    .rounded(px(999.0))
                    .bg(hsla(colors.foreground, 0.34))
                    .when(dragging, move |pill| pill.bg(hsla(colors.primary, 1.0)))
                    .group_hover(group, move |style| style.bg(hsla(colors.primary, 1.0))),
            )
    }

    /// The label the last column shows instead of its title, or `None` while
    /// the column titles are the whole header.
    fn result_summary(&self, snapshot: &DrawerSnapshot, cx: &App) -> Option<String> {
        if snapshot.loading || snapshot.error.is_some() || snapshot.raw_count == 0 {
            return None;
        }
        let filtering = !snapshot.search.query.trim().is_empty()
            && snapshot.search.recursive.is_none()
            && !snapshot.search.options.recursive;
        if filtering {
            return Some(self.text_with(
                cx,
                keys::sftp::SEARCH_RESULT_SUMMARY,
                Some(snapshot.visible_count),
                &[("total", ArgumentValue::Number(snapshot.raw_count as f64))],
            ));
        }
        snapshot
            .selection_mode
            .then(|| self.text_with(cx, keys::sftp::ITEM_SUMMARY, Some(snapshot.raw_count), &[]))
    }

    /// Measures the table on every paint and keeps a divider drag alive past
    /// the handle's own bounds.
    ///
    /// The window delivers mouse moves and releases to a listener registered
    /// while painting, so the drag continues even when the pointer leaves the
    /// narrow handle it started on.
    fn resize_tracker(&self, cx: &mut Context<Self>) -> AnyElement {
        let room = Rc::clone(&self.table_room);
        let moving = cx.entity().downgrade();
        let releasing = moving.clone();
        canvas(
            move |bounds, _, _| room.set(bounds.size.width.into()),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let Ok(Some(drag)) = moving.update(cx, |this, _| this.column_resize) else {
                        return;
                    };
                    let released = event.pressed_button != Some(MouseButton::Left);
                    let _ = moving.update(cx, |this, cx| {
                        if released {
                            this.column_resize = None;
                            cx.notify();
                        } else {
                            this.drag_column_divider(drag, event.position.x.into(), cx);
                        }
                    });
                    cx.stop_propagation();
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let ended = releasing
                        .update(cx, |this, _| this.column_resize.take().is_some())
                        .unwrap_or(false);
                    if ended {
                        cx.stop_propagation();
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// How many pixels one unit of column weight takes on the table as it is
    /// laid out.
    ///
    /// Every cell starts at no width and grows by its weight into the room the
    /// row's padding, icon, gaps and checkbox leave, so the measured table
    /// width less those fixed parts is what the weights share.
    fn pixels_per_weight(&self, snapshot: &DrawerSnapshot) -> f32 {
        let mut fixed =
            2.0 * ROW_PADDING + ICON_SIZE + (SFTP_COLUMN_COUNT as f32 - 1.0) * COLUMN_GAP;
        if snapshot.selection_mode {
            fixed += CHECKBOX_SIZE + COLUMN_GAP;
        }
        let total = snapshot.column_widths.total_weight();
        let shared = self.table_room.get() - fixed;
        if shared <= 0.0 || total <= 0.0 {
            // A table measured as empty leaves the drag with a one-to-one
            // mapping, so it still moves instead of dividing by zero.
            return 1.0;
        }
        (shared / total).max(0.1)
    }

    /// Records the press that starts a divider drag.
    fn begin_column_resize(
        &mut self,
        index: usize,
        start_x: f32,
        start_weights: [f32; SFTP_COLUMN_COUNT],
        pixels_per_weight: f32,
        cx: &mut Context<Self>,
    ) {
        self.column_resize = Some(ColumnResizeDrag {
            index,
            start_x,
            start_weights,
            pixels_per_weight,
        });
        cx.notify();
    }

    /// Moves the divider `drag` holds to the pointer at `x`, keeping the pair
    /// of columns it separates at their shared width.
    fn drag_column_divider(&mut self, drag: ColumnResizeDrag, x: f32, cx: &mut Context<Self>) {
        let Some(tab_id) = self.active_tab_id.clone() else {
            return;
        };
        let target = resize_column_pair(
            drag.start_weights,
            drag.index,
            (x - drag.start_x) / drag.pixels_per_weight,
        );
        let current = self
            .controller
            .with_state(&tab_id, |state| state.column_widths.weights());
        if let Some(current) = current {
            // The controller moves weight from where the columns are now, and
            // the target is already inside both minimums, so the step lands
            // exactly on it.
            let step = target[drag.index] - current[drag.index];
            if step != 0.0 {
                self.controller
                    .resize_column_pair(&tab_id, drag.index, step);
            }
        }
        cx.notify();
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
                // A press that swept rows ends with a click the WebView
                // ignores, so releasing a drag keeps the selection it made.
                if this.take_pointer_suppression() {
                    return;
                }
                // A click here missed every row, so it clears what the
                // selection holds and leaves selection mode.
                this.clear_selection_from_blank(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    // A row started its own sweep and stopped no propagation,
                    // so the flag is what keeps this press from also
                    // clearing what the sweep is about to select.
                    if this.pointer_sweep.is_some() || this.drag_out.has_pending() {
                        return;
                    }
                    if event.modifiers.shift || event.modifiers.platform || event.modifiers.control
                    {
                        return;
                    }
                    this.begin_blank_pointer_sweep(window, cx);
                }),
            )
            .child(
                uniform_list("sftp-entry-rows", count, render)
                    .size_full()
                    .track_scroll(&self.list_scroll),
            )
            .child(vertical_scrollbar(
                "sftp-entry-rows-scrollbar",
                &self.list_scroll,
            ))
            .child(self.pointer_selection_tracker(cx))
    }

    /// The visible rows of one paint, cloned out of the controller's listing.
    fn rows(
        &mut self,
        tab_id: &str,
        highlights: &RowHighlights,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let (entries, root, widths) = self
            .controller
            .with_state(tab_id, |state| {
                let entries = range
                    .filter_map(|index| {
                        state
                            .visible_entries
                            .get(index)
                            .cloned()
                            .map(|entry| (index, entry))
                    })
                    .collect::<Vec<_>>();
                let root = state
                    .search
                    .recursive
                    .as_ref()
                    .map(|search| search.root_path.clone());
                (entries, root, state.column_widths)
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
                    widths,
                    root: root.as_deref(),
                };
                Self::entry_row(index, &entry, paint, cx)
            })
            .collect()
    }

    /// The centered failure a listing with no rows to fall back on shows.
    fn failure_state(&self, error: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let retry = self.text(cx, keys::sftp::RETRY);
        div()
            .id(ERROR_ID)
            .debug_selector(|| ERROR_ID.to_string())
            .flex()
            .flex_1()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .p(px(24.0))
            .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 24.0))
            .child(
                div()
                    .max_w(px(320.0))
                    .text_align(TextAlign::Center)
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error),
            )
            .child(self.retry_button(retry, cx))
    }

    /// The outline button that repeats the failed request.
    fn retry_button(&self, label: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        div()
            .id(RETRY_ID)
            .debug_selector(|| RETRY_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(24.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
            .action_icon(ROTATE_CCW, hsla(colors.muted_foreground, 1.0), 12.0)
            .child(
                div()
                    .text_size(px(CELL_TEXT))
                    .line_height(px(15.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(label),
            )
    }

    fn empty_state(&self, snapshot: &DrawerSnapshot, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        // A search of subfolders replaced the listing, so one that found
        // nothing is a filter with no hits rather than an empty folder.
        let filtered = snapshot.raw_count > 0 || snapshot.search.recursive.is_some();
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
        let (mark, mark_color) = if filtered {
            (FILE, colors.muted_foreground)
        } else {
            (FOLDER_PLUS, colors.muted_foreground)
        };
        div()
            .id(EMPTY_ID)
            .debug_selector(|| EMPTY_ID.to_string())
            .flex()
            .flex_1()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(24.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(icon(mark, hsla(mark_color, 1.0), 24.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight(600.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(title),
            )
            .child(
                div()
                    .max_w(px(320.0))
                    .text_align(TextAlign::Center)
                    .text_size(px(CELL_TEXT))
                    .line_height(px(16.0))
                    .child(hint),
            )
    }

    /// The spinner and label shown while a first listing arrives.
    fn loading_state(&self, snapshot: &DrawerSnapshot, cx: &App) -> Stateful<Div> {
        let colors = self.theme.colors;
        let text = self.text(cx, keys::sftp::LOADING);
        div()
            .id(LOADING_ID)
            .debug_selector(|| LOADING_ID.to_string())
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .p(px(16.0))
            .text_size(px(CELL_TEXT))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(spinner(
                format!("sftp-loading-spinner-{}", snapshot.tab_id),
                self.working_style,
                13.0,
                hsla(colors.muted_foreground, 1.0),
            ))
            .child(text)
    }

    /// The card that says what a drag of local files would do, drawn over the
    /// table while the pointer is on it.
    fn drop_hint(&self, snapshot: &DrawerSnapshot, cx: &App) -> Stateful<Div> {
        let colors = self.theme.colors;
        let title = self.text(cx, keys::sftp::DROP_FILES);
        let description = self.text(cx, keys::sftp::DROP_FILES_TARGET);
        div()
            .id(DRAG_OVERLAY_ID)
            .debug_selector(|| DRAG_OVERLAY_ID.to_string())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(colors.primary, 0.1))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .p(px(28.0))
                    .rounded(px(12.0))
                    .border(px(2.0))
                    .border_dashed()
                    .border_color(hsla(colors.primary, 0.9))
                    .bg(hsla(
                        colors.background,
                        content_alpha(self.window_blur, self.window_opacity_percent),
                    ))
                    .child(icon(ARROW_UP_FROM_LINE, hsla(colors.primary, 1.0), 36.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight(600.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description),
                    )
                    .child(
                        div()
                            .max_w(px(360.0))
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(snapshot.current_path.clone()),
                    ),
            )
    }
}

/// Whether the column titles are on screen, as the WebView's
/// `showTableHeader` decides: never while loading, on a failure with nothing
/// to show, or before the first listing. A filter that matches none of the
/// rows keeps the header, so its `0 of N items` summary stays in sight.
fn shows_table_header(snapshot: &DrawerSnapshot) -> bool {
    !snapshot.loading
        && !(snapshot.error.is_some() && snapshot.raw_count == 0)
        && snapshot.raw_count > 0
}

/// Whether a search of subfolders is still walking them.
///
/// Its strip above the table already says so, so an empty table under it says
/// nothing instead of claiming the filter matched no files.
fn searching_subfolders(snapshot: &DrawerSnapshot) -> bool {
    snapshot
        .search
        .recursive
        .as_ref()
        .is_some_and(|search| search.is_running())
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

/// The room one cell keeps between its text and the divider beside it.
const CELL_PADDING: f32 = 4.0;
