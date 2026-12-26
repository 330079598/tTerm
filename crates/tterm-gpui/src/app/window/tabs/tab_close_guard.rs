//! The confirmations standing between a tab close and the close itself.
//!
//! Closing a split card takes every session in it, discards unsaved remote
//! files and hides running transfers. Each of those asks first, in the order
//! the WebView asks: the split, then the remote files, then the transfers.

use std::collections::HashSet;

use gpui_kit::base::FocusTrapElement;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, FocusHandle, KeyDownEvent, MouseButton, Role, Window, div, px,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{TranslationKey, TranslationRequest};
use tterm_core::workspace::tab_groups::get_pane_ids;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_max_height, modal_scrim, modal_shadow, modal_surface,
    modal_width,
};
use tterm_ui::tokens::gpui::hsla;

use crate::app::window::Prototype;

/// The dialog's root, which the window tests look for.
pub(in crate::app::window) const CLOSE_GUARD_DIALOG_ID: &str = "tab-close-guard-dialog";
/// The button that runs the close the dialog asked about.
pub(in crate::app::window) const CLOSE_GUARD_CONFIRM_ID: &str = "tab-close-guard-confirm";
/// The button that keeps every tab open.
pub(in crate::app::window) const CLOSE_GUARD_CANCEL_ID: &str = "tab-close-guard-cancel";

const TRAP_ID: &str = "tab-close-guard-focus-trap";
const DIALOG_WIDTH: f32 = 420.0;
const DIALOG_PADDING: f32 = 20.0;
const DIALOG_RADIUS: f32 = 8.0;

/// Which close entry point asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum CloseKind {
    /// The card's close button or its menu row: every pane of the card.
    Card,
    /// One pane, out of a split or from the close shortcut.
    SinglePane,
    /// A menu row that closes several cards at once.
    Batch,
}

/// One question a close asks before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum CloseStage {
    /// The card holds several sessions.
    Split,
    /// A pane holds a remote file with unsaved changes.
    UnsavedEdits,
    /// A pane owns a transfer that is still running.
    Transfers,
}

/// What a guarded close does once the last question passes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::window) enum ClosePurpose {
    /// Closes the panes and records them for Reopen Closed Tab.
    Close,
    /// Puts the panes of these cards away as a collapsed set.
    ///
    /// Collapsing keeps the split it puts away, so it never asks about it,
    /// and it never refuses the window's last tab: a fresh one opens first.
    /// The panes are not recorded for Reopen Closed Tab, because the set
    /// already keeps them.
    Collapse { groups: Vec<String> },
}

/// A close waiting for the user's answer.
pub(in crate::app::window) struct CloseGuard {
    /// What the close does once every question passes.
    purpose: ClosePurpose,
    /// The panes the close would remove.
    panes: Vec<usize>,
    /// The questions to answer, in order.
    stages: Vec<CloseStage>,
    /// The question on screen.
    index: usize,
    /// The dirty remote files the close would discard.
    unsaved_count: usize,
    /// The active transfers the close would hide.
    transfer_count: usize,
    /// Bounds the dialog's focus while it is on screen.
    focus: FocusHandle,
    /// The button that runs the close.
    confirm: FocusHandle,
    /// The button that keeps everything open.
    cancel: FocusHandle,
    /// Where the keyboard returns when the dialog closes.
    restore_focus: Option<FocusHandle>,
}

impl Prototype {
    /// Closes a card of the tab bar, or its pointed pane when the card holds
    /// every pane the window has.
    ///
    /// The window never closes its last tab: a card that is all the window
    /// holds gives up one pane instead, so the close button never traps the
    /// user with a split they cannot leave.
    pub(in crate::app::window) fn close_card(
        &mut self,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let panes = self.splits.card_panes(tab);
        if panes.is_empty() {
            return false;
        }
        if self.tabs.len() > panes.len() {
            self.request_close_panes(CloseKind::Card, panes, window, cx)
        } else {
            self.request_close_panes(CloseKind::SinglePane, vec![tab], window, cx)
        }
    }

    /// Closes `panes` after asking whatever the close would destroy.
    ///
    /// Returns whether the close or its first question started; a window that
    /// would lose its last tab and a pane that is already gone report `false`
    /// so the chord keeps going to the term.
    pub(in crate::app::window) fn request_close_panes(
        &mut self,
        kind: CloseKind,
        panes: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.request_close(ClosePurpose::Close, kind, panes, window, cx)
    }

    /// Puts the cards `groups` away after asking what the close would destroy.
    ///
    /// The set keeps the split it puts away, so that is the one question this
    /// close never asks. Returns whether the collapse or its first question
    /// started.
    pub(in crate::app::window) fn request_collapse_groups(
        &mut self,
        groups: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let panes = self.groups_panes(&groups);
        self.request_close(
            ClosePurpose::Collapse { groups },
            CloseKind::Batch,
            panes,
            window,
            cx,
        )
    }

    /// Every pane of the cards whose ids are `groups`, in strip order.
    fn groups_panes(&self, groups: &[String]) -> Vec<usize> {
        self.splits
            .groups()
            .iter()
            .filter(|group| groups.contains(&group.id))
            .flat_map(|group| get_pane_ids(&group.root))
            .filter_map(|id| id.parse().ok())
            .collect()
    }

    /// Runs one close or collapse after the questions it needs.
    fn request_close(
        &mut self,
        purpose: ClosePurpose,
        kind: CloseKind,
        panes: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let panes = panes
            .into_iter()
            .filter(|id| self.tabs.get(*id).is_some())
            .collect::<Vec<_>>();
        if panes.is_empty() || self.ui.lifecycle.close.is_some() {
            return false;
        }
        // Collapsing the last tab opens a fresh one first, so only a plain
        // close has to keep the window's tab collection non-empty here.
        if purpose == ClosePurpose::Close && self.tabs.len() <= 1 {
            return false;
        }
        let (stages, unsaved_count, transfer_count) = self.close_stages(&purpose, kind, &panes, cx);
        if stages.is_empty() {
            return self.run_guarded_close(&purpose, &panes, window, cx);
        }
        let restore_focus = window.focused(cx);
        self.ui.lifecycle.close = Some(CloseGuard {
            purpose,
            panes,
            stages,
            index: 0,
            unsaved_count,
            transfer_count,
            focus: cx.focus_handle(),
            confirm: cx.focus_handle(),
            cancel: cx.focus_handle(),
            restore_focus,
        });
        self.focus_guard_cancel(window, cx);
        cx.notify();
        true
    }

    /// Carries out one answered close or collapse.
    fn run_guarded_close(
        &mut self,
        purpose: &ClosePurpose,
        panes: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match purpose {
            ClosePurpose::Close => self.finalize_close_panes(panes, window, cx),
            ClosePurpose::Collapse { groups } => {
                self.finalize_collapse_groups(groups, window, cx);
                true
            }
        }
    }

    /// The questions a close has to ask, and the counts they name.
    fn close_stages(
        &self,
        purpose: &ClosePurpose,
        kind: CloseKind,
        panes: &[usize],
        cx: &App,
    ) -> (Vec<CloseStage>, usize, usize) {
        let mut stages = Vec::new();
        if !matches!(purpose, ClosePurpose::Collapse { .. })
            && kind == CloseKind::Card
            && panes.len() >= 2
        {
            stages.push(CloseStage::Split);
        }
        let ids = self.binding_ids(panes);
        let unsaved = self.unsaved_remote_edits(&ids, cx);
        if unsaved > 0 {
            stages.push(CloseStage::UnsavedEdits);
        }
        let transfers = self.active_transfers(&ids, cx);
        if transfers > 0 {
            stages.push(CloseStage::Transfers);
        }
        (stages, unsaved, transfers)
    }

    /// The session ids of the panes, which is how the SFTP drawer and the
    /// transfer list name their work.
    fn binding_ids(&self, panes: &[usize]) -> Vec<String> {
        panes
            .iter()
            .filter_map(|id| self.tabs.get(*id))
            .filter_map(|tab| {
                tab.binding
                    .as_ref()
                    .map(|binding| binding.tab_id().to_owned())
            })
            .collect()
    }

    /// How many distinct remote files with unsaved changes a close of `ids`
    /// would drop.
    ///
    /// A file can be open both in the drawer's fallback dialog and in an
    /// editor tab, so the pairs are collected in a set and counted once.
    fn unsaved_remote_edits(&self, ids: &[String], cx: &App) -> usize {
        let mut files = HashSet::new();
        if let Some(drawer) = self.ui.sftp_drawer.as_ref() {
            files.extend(drawer.read(cx).unsaved_remote_edit_entries_for_tabs(ids));
        }
        files.extend(self.remote_editors.dirty_entries_for_tabs(ids, cx));
        files.len()
    }

    fn active_transfers(&self, ids: &[String], cx: &App) -> usize {
        self.ui
            .transfer_manager
            .read(cx)
            .active_transfer_count_for_tabs(ids)
    }

    /// Answers the question on screen, closing once the last one passes.
    pub(in crate::app::window) fn confirm_close_guard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(guard) = self.ui.lifecycle.close.as_mut() else {
            return;
        };
        guard.index += 1;
        if guard.index < guard.stages.len() {
            self.focus_guard_cancel(window, cx);
            cx.notify();
            return;
        }
        let Some(guard) = self.ui.lifecycle.close.take() else {
            return;
        };
        self.run_guarded_close(&guard.purpose, &guard.panes, window, cx);
        cx.notify();
    }

    /// Abandons the close and returns the keyboard to the pane that had it.
    pub(in crate::app::window) fn cancel_close_guard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(guard) = self.ui.lifecycle.close.take() else {
            return;
        };
        let restore = guard
            .restore_focus
            .or_else(|| Some(self.tabs.active().view.read(cx).focus_handle()));
        if let Some(focus) = restore {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    fn focus_guard_cancel(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(guard) = self.ui.lifecycle.close.as_ref() {
            guard.cancel.focus(window, cx);
        }
    }

    /// Escape cancels the close, Enter runs it, and no other key reaches the
    /// workspace behind the dialog.
    pub(in crate::app::window) fn close_guard_modal_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.ui.lifecycle.close.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" => self.cancel_close_guard(window, cx),
            "enter" => self.confirm_close_guard(window, cx),
            _ => {}
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    /// The question on screen, for the window tests.
    #[cfg(test)]
    pub(in crate::app::window) fn close_guard_stage(&self) -> Option<CloseStage> {
        let guard = self.ui.lifecycle.close.as_ref()?;
        guard.stages.get(guard.index).copied()
    }

    /// How many dirty files the question on screen would discard, for the
    /// window tests.
    #[cfg(test)]
    pub(in crate::app::window) fn close_guard_unsaved_count(&self) -> Option<usize> {
        self.ui
            .lifecycle
            .close
            .as_ref()
            .map(|guard| guard.unsaved_count)
    }

    /// The question on screen, while one is open.
    pub(in crate::app::window) fn close_guard_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let viewport = window.viewport_size();
        let theme = self.ui.theme;
        let colors = theme.colors;
        let (stage, count, focus, cancel_focus, confirm_focus) = {
            let guard = self.ui.lifecycle.close.as_ref()?;
            let stage = guard.stages.get(guard.index).copied()?;
            let count = match stage {
                CloseStage::Split => guard.panes.len(),
                CloseStage::UnsavedEdits => guard.unsaved_count,
                CloseStage::Transfers => guard.transfer_count,
            };
            (
                stage,
                count,
                guard.focus.clone(),
                guard.cancel.clone(),
                guard.confirm.clone(),
            )
        };
        let (title_key, description_key, confirm_key) = stage_keys(stage);
        let title = self.close_guard_text(title_key, count, cx);
        let description = self.close_guard_text(description_key, count, cx);
        let confirm_label = self.close_guard_text(confirm_key, 0, cx);
        let cancel_label = self.close_guard_text(keys::COMMON_CANCEL, 0, cx);

        let cancel = button(
            CLOSE_GUARD_CANCEL_ID,
            cancel_label.clone(),
            Variant::Outline,
            ButtonSize::Default,
            ButtonState {
                focused: cancel_focus.is_focused(window),
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| CLOSE_GUARD_CANCEL_ID.to_string())
        .role(Role::Button)
        .aria_label(cancel_label)
        .track_focus(&cancel_focus)
        .on_click(cx.listener(|this, _, window, cx| {
            this.cancel_close_guard(window, cx);
        }));
        let confirm = button(
            CLOSE_GUARD_CONFIRM_ID,
            confirm_label.clone(),
            Variant::Destructive,
            ButtonSize::Default,
            ButtonState {
                focused: confirm_focus.is_focused(window),
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| CLOSE_GUARD_CONFIRM_ID.to_string())
        .role(Role::Button)
        .aria_label(confirm_label)
        .track_focus(&confirm_focus)
        .on_click(cx.listener(|this, _, window, cx| {
            this.confirm_close_guard(window, cx);
        }));

        let card = div()
            .id(CLOSE_GUARD_DIALOG_ID)
            .debug_selector(|| CLOSE_GUARD_DIALOG_ID.to_string())
            .role(Role::AlertDialog)
            .aria_label(title.clone())
            .w(modal_width(viewport, DIALOG_WIDTH))
            .max_h(modal_max_height(viewport, f32::from(viewport.height)))
            .p(px(DIALOG_PADDING))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .rounded(px(DIALOG_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(theme, true))
            .bg(modal_surface(theme))
            .text_color(modal_foreground(theme))
            .shadow(modal_shadow(theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .child(cancel)
                    .child(confirm),
            );
        let trapped = card.focus_trap(TRAP_ID, &focus);
        Some(
            div()
                .id("tab-close-guard-overlay")
                .debug_selector(|| "tab-close-guard-overlay".to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(theme))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.cancel_close_guard(window, cx)),
                )
                .child(trapped)
                .into_any_element(),
        )
    }

    fn close_guard_text(&self, key: TranslationKey, count: usize, cx: &App) -> String {
        let locale = self.ui.locale.read(cx);
        let request = TranslationRequest::new(key);
        let request = if count > 0 {
            request.count(count as f64)
        } else {
            request
        };
        locale.translate(request).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a close confirmation: {error}");
            key.as_str().to_string()
        })
    }
}

/// The title, description and confirm label one question shows.
fn stage_keys(stage: CloseStage) -> (TranslationKey, TranslationKey, TranslationKey) {
    match stage {
        CloseStage::Split => (
            keys::window::WORKSPACE_CLOSE_SPLIT_TAB_TITLE,
            keys::window::WORKSPACE_CLOSE_SPLIT_TAB_DESCRIPTION,
            keys::window::WORKSPACE_CLOSE_SPLIT_TAB_CONFIRM,
        ),
        CloseStage::UnsavedEdits => (
            keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_TITLE,
            keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_DESCRIPTION,
            keys::sftp::REMOTE_EDITOR_CLOSE_UNSAVED_CONFIRM,
        ),
        CloseStage::Transfers => (
            keys::window::TABS_CLOSE_ACTIVE_TRANSFER_TITLE,
            keys::window::TABS_CLOSE_ACTIVE_TRANSFER_DESCRIPTION,
            keys::window::TABS_CLOSE_ACTIVE_TRANSFER_CONFIRM,
        ),
    }
}
