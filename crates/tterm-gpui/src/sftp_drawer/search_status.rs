//! The two strips directly under the header: the drawer's error and what a
//! search of subfolders is doing, from `SftpErrorAlert.tsx` and
//! `SftpSearchStatus.tsx`.
//!
//! Both sit between the header and the table, so a failure or a running search
//! never covers the rows it concerns. The error offers the way past a refusal
//! through sudo, and the search strip reports what the server found so far,
//! with the button that stops it or closes its results.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Div, Role, Stateful, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_core::sftp::view::paths::is_permission_denied;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::icons::{FOLDER_TREE, SHIELD_ALERT, SQUARE, TRIANGLE_ALERT, X, icon};
use tterm_ui::components::spinner::spinner;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::palette::Colors;

use super::panel::{DrawerSnapshot, SftpDrawerView};
use super::search_state::{RecursiveSearchState, RecursiveSearchStatus, SearchMethod};

/// The banner a failed request shows.
pub const ERROR_ALERT_ID: &str = "sftp-error-alert";
/// The button that reopens the refused folder as root.
pub const OPEN_AS_ROOT_ID: &str = "sftp-open-as-root";
/// The strip above the results of a search of subfolders.
pub const SEARCH_STATUS_ID: &str = "sftp-search-status";
/// The button that stops a running search.
pub const SEARCH_STOP_ID: &str = "sftp-search-stop";
/// The button that closes a finished search's results.
pub const SEARCH_CLOSE_ID: &str = "sftp-search-close";

const STRIP_HEIGHT: f32 = 30.0;

impl SftpDrawerView {
    /// The drawer's error, with a way past it through sudo when the account
    /// lacked the permission.
    pub(super) fn error_alert(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(error) = snapshot.error.clone() else {
            return div().into_any_element();
        };
        let colors = self.theme.colors;
        let mut row = div()
            .id(ERROR_ALERT_ID)
            .debug_selector(|| ERROR_ALERT_ID.to_string())
            .flex_none()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(6.0))
            .bg(hsla(colors.destructive, 0.1))
            .border_b(px(1.0))
            .border_color(hsla(colors.destructive, 0.35))
            .role(Role::Alert)
            .child(icon(TRIANGLE_ALERT, hsla(colors.destructive, 1.0), 14.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(error),
            );
        // Only a drawer working as the user can offer root, and only when the
        // server refused for lack of permission.
        if !snapshot.sudo_mode && is_permission_denied(snapshot.error.as_deref()) {
            row = row.child(self.open_as_root_button(snapshot, cx));
        }
        row.into_any_element()
    }

    /// The outline button that turns sudo on and reopens the refused folder.
    fn open_as_root_button(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = self.text(cx, keys::sftp::SUDO_OPEN_AS_ROOT);
        // The button reopens the folder the failed request named, or the one on
        // screen when the request named none; say which in its label.
        let target = snapshot
            .failed_path
            .clone()
            .unwrap_or_else(|| snapshot.current_path.clone());
        div()
            .id(OPEN_AS_ROOT_ID)
            .debug_selector(|| OPEN_AS_ROOT_ID.to_string())
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(22.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.destructive, 0.5))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(format!("{label}: {target}"))
            .hover(move |style| style.bg(hsla(colors.destructive, 0.15)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_as_root(cx);
            }))
            .action_icon(SHIELD_ALERT, hsla(colors.destructive, 1.0), 12.0)
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(14.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(label),
            )
    }

    /// What a search of subfolders is doing, above the results it found.
    pub(super) fn search_status(
        &self,
        snapshot: &DrawerSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(recursive) = snapshot.search.recursive.as_ref() else {
            return div().into_any_element();
        };
        let colors = self.theme.colors;
        let count = recursive.entries.len();
        let notes = self.search_notes(recursive, cx);
        let (summary, tint) = match recursive.status {
            RecursiveSearchStatus::Failed => (
                recursive.error.clone().unwrap_or_default(),
                hsla(colors.destructive, 1.0),
            ),
            // While the server walks the folders the count grows, so the strip
            // already says what it has found so far.
            RecursiveSearchStatus::Searching => (
                self.text_with(
                    cx,
                    keys::sftp::SEARCH_SEARCHING,
                    Some(count),
                    &[("query", ArgumentValue::Text(&recursive.query))],
                ),
                hsla(colors.foreground, 1.0),
            ),
            RecursiveSearchStatus::Done => (
                self.text_with(
                    cx,
                    keys::sftp::SEARCH_FOUND,
                    Some(count),
                    &[("query", ArgumentValue::Text(&recursive.query))],
                ),
                hsla(colors.foreground, 1.0),
            ),
        };
        let scanned = (recursive.status == RecursiveSearchStatus::Searching
            && recursive.scanned_folders > 0)
            .then(|| {
                self.text_with(
                    cx,
                    keys::sftp::SEARCH_SCANNED_FOLDERS,
                    Some(recursive.scanned_folders),
                    &[],
                )
            });
        // The summary truncates while the notes keep their room, so the count
        // the user acts on never scrolls out of sight.
        let mut detail = div()
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .text_size(px(11.0))
            .line_height(px(15.0));
        if recursive.status == RecursiveSearchStatus::Failed {
            detail = detail.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(tint)
                    .child(summary),
            );
        } else {
            detail = detail.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(tint)
                    .child(summary),
            );
            let mut muted = scanned.into_iter().collect::<Vec<_>>();
            muted.extend(notes);
            if !muted.is_empty() {
                detail = detail.child(self.search_note(muted.join(" · ")));
            }
        }
        div()
            .id(SEARCH_STATUS_ID)
            .debug_selector(|| SEARCH_STATUS_ID.to_string())
            .flex_none()
            .w_full()
            .min_h(px(STRIP_HEIGHT))
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(2.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .bg(hsla(colors.muted, 0.4))
            .border_b(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .role(Role::Status)
            .child(self.search_status_mark(snapshot, recursive, colors))
            .child(detail)
            .child(self.search_status_button(recursive, cx))
            .into_any_element()
    }

    /// The mark before the search summary: a spinner while the server walks
    /// the folders, and the folder glyph once it is done or has failed.
    fn search_status_mark(
        &self,
        snapshot: &DrawerSnapshot,
        recursive: &RecursiveSearchState,
        colors: Colors,
    ) -> AnyElement {
        let muted = hsla(colors.muted_foreground, 1.0);
        if recursive.status != RecursiveSearchStatus::Searching {
            return icon(FOLDER_TREE, muted, 14.0).into_any_element();
        }
        spinner(
            format!("sftp-search-spinner-{}", snapshot.tab_id),
            self.working_style,
            13.0,
            muted,
        )
    }

    /// One muted piece of the search strip's line, after the summary.
    fn search_note(&self, text: String) -> Div {
        let colors = self.theme.colors;
        div()
            .flex_none()
            .max_w(px(280.0))
            .truncate()
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(text)
    }

    /// The notes a finished search adds to its summary.
    fn search_notes(&self, recursive: &RecursiveSearchState, cx: &App) -> Vec<String> {
        let Some(summary) = &recursive.summary else {
            return Vec::new();
        };
        let mut notes = Vec::new();
        if summary.truncated {
            let note = self.text_with(
                cx,
                keys::sftp::SEARCH_TRUNCATED,
                Some(recursive.entries.len()),
                &[],
            );
            notes.push(note);
        }
        if summary.cancelled {
            notes.push(self.text(cx, keys::sftp::SEARCH_STOPPED));
        }
        if summary.method == SearchMethod::Sftp {
            notes.push(self.text(cx, keys::sftp::SEARCH_USED_SFTP));
        }
        if summary.skipped_folders > 0 {
            let note = self.text_with(
                cx,
                keys::sftp::SEARCH_SKIPPED_FOLDERS,
                Some(summary.skipped_folders),
                &[],
            );
            notes.push(note);
        }
        notes
    }

    /// The strip's one button: Stop while the server works, Close once it
    /// answered.
    fn search_status_button(
        &self,
        recursive: &RecursiveSearchState,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        if recursive.is_running() {
            let label = self.text(cx, keys::sftp::SEARCH_STOP);
            return div()
                .id(SEARCH_STOP_ID)
                .debug_selector(|| SEARCH_STOP_ID.to_string())
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(label.clone())
                .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.stop_recursive_search(cx);
                }))
                .action_icon(SQUARE, hsla(colors.muted_foreground, 1.0), 11.0)
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(14.0))
                        .text_color(hsla(colors.foreground, 1.0))
                        .child(label),
                );
        }
        let label = self.text(cx, keys::sftp::SEARCH_CLOSE_RESULTS);
        self.icon_button(SEARCH_CLOSE_ID, label, X, true, false)
            .size(px(20.0))
            .on_click(cx.listener(|this, _, window, cx| {
                this.clear_search_query(window, cx);
            }))
    }
}
