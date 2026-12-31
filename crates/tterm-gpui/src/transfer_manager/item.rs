//! One transfer card in the panel.
//!
//! A card shows its direction and status, the file name and path, the progress
//! figures while it moves, and its outcome once it stops. A folder batch adds
//! a summary row and a disclosure control; the flattened panel list draws the
//! nested files separately, so a hundred running files stay cheap to scroll.

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, ClickEvent, Context, Div, FontWeight, Role, Stateful, StatefulInteractiveElement,
    Window, div, px, relative,
};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationRequest};
use tterm_core::sftp::view::transfer::{
    TransferDirection, TransferPriority, TransferStatus, format_duration_ms, format_eta_secs,
    format_transfer_bytes, format_transfer_speed, is_remote_operation,
};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{
    ARROW_UP, CHEVRON_DOWN, CHEVRON_RIGHT, PAUSE, PLAY, ROTATE_CCW, X, icon,
};
use tterm_ui::tokens::color::Hsl;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::TransferManagerView;
use super::store::TransferTask;

mod badges;
use badges::{direction_icon, direction_key, direction_tint, status_badge, status_key};

/// The prefix of one transfer card.
pub const TRANSFER_ITEM_PREFIX: &str = "transfer-manager-item-";
/// The prefix of a card's pause button.
pub const TRANSFER_ITEM_PAUSE_PREFIX: &str = "transfer-manager-item-pause-";
/// The prefix of a card's resume button.
pub const TRANSFER_ITEM_RESUME_PREFIX: &str = "transfer-manager-item-resume-";
/// The prefix of a card's prioritize button.
pub const TRANSFER_ITEM_PRIORITIZE_PREFIX: &str = "transfer-manager-item-prioritize-";
/// The prefix of a card's cancel button.
pub const TRANSFER_ITEM_CANCEL_PREFIX: &str = "transfer-manager-item-cancel-";
/// The prefix of a card's retry button.
pub const TRANSFER_ITEM_RETRY_PREFIX: &str = "transfer-manager-item-retry-";
/// The prefix of a card's remove button.
pub const TRANSFER_ITEM_REMOVE_PREFIX: &str = "transfer-manager-item-remove-";
/// The prefix of a batch's expand/collapse button.
pub const TRANSFER_ITEM_EXPAND_PREFIX: &str = "transfer-manager-item-expand-";

impl TransferManagerView {
    /// One transfer card, with its progress and outcome.
    pub(super) fn task_card(&self, id: &str, nested: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(task) = self.store.task(id).cloned() else {
            return div().into_any_element();
        };
        let children = self.store.children_of(&task.id);
        let can_expand = matches!(
            task.direction,
            TransferDirection::Upload | TransferDirection::Download
        ) && !children.is_empty();
        let expanded = self.store.is_batch_expanded(&task.id);
        let colors = self.theme.colors;
        let selector = format!("{TRANSFER_ITEM_PREFIX}{}", task.id);
        let mut card = card(self.theme)
            .id(selector.clone())
            .debug_selector(move || selector.clone())
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(12.0));
        if nested {
            // The reference hangs a batch's files off a left guide line.
            card = card
                .border_l(px(1.0))
                .border_color(hsla(colors.border, 0.7))
                .pl(px(10.0))
                .ml(px(10.0));
        }
        let header = self.task_header(&task, can_expand, expanded, cx);
        card = card.child(header);
        if task.status == TransferStatus::Transferring {
            card = card.child(self.task_progress(&task, cx));
        } else {
            card = card.child(self.task_outcome(&task, cx));
        }
        if can_expand {
            card = card.child(self.batch_summary(&task, &children, expanded, cx));
        }
        card.into_any_element()
    }

    /// The direction, name, path and action buttons of one card.
    fn task_header(
        &self,
        task: &TransferTask,
        can_expand: bool,
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut header = div().flex().items_center().gap(px(8.0));
        if can_expand {
            header = header.child(self.expand_button(&task.id, expanded, cx));
        } else if task.batch_id.is_some() {
            header = header.child(div().w(px(20.0)).flex_none());
        }
        header = header
            .child(self.direction_icon(task, cx))
            .child(self.task_identity(task))
            .child(self.task_actions(task, cx));
        header
    }

    /// The folder disclosure control in a card's header.
    fn expand_button(&self, id: &str, expanded: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let key = if expanded {
            keys::transfer::COLLAPSE_FOLDER
        } else {
            keys::transfer::EXPAND_FOLDER
        };
        let label = self.text(cx, key);
        let selector = format!("{TRANSFER_ITEM_EXPAND_PREFIX}{id}");
        let debug_selector = selector.clone();
        let target = id.to_owned();
        div()
            .id(selector)
            .debug_selector(move || debug_selector.clone())
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.0))
            .flex_none()
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(expanded)
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_expanded(&target, cx);
            }))
            .action_icon(
                if expanded {
                    CHEVRON_DOWN
                } else {
                    CHEVRON_RIGHT
                },
                hsla(colors.muted_foreground, 1.0),
                12.0,
            )
    }

    /// The tinted direction badge with the status on its corner.
    fn direction_icon(&self, task: &TransferTask, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let tint = direction_tint(task.direction, self.theme);
        let background = if task.direction == TransferDirection::Delete {
            hsla(colors.muted, 1.0)
        } else {
            hsla(tint, 0.15)
        };
        let label = self.direction_status_label(task, cx);
        let mut badge = div()
            .id(format!("transfer-direction-{}", task.id))
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(24.0))
            .rounded(px(4.0))
            .bg(background)
            .text_color(hsla(tint, 1.0))
            .role(Role::Image)
            .aria_label(label)
            .child(icon(direction_icon(task.direction), hsla(tint, 1.0), 14.0));
        if let Some((status_icon, status_color)) = status_badge(task, self.theme) {
            badge = badge.child(
                div()
                    .absolute()
                    .right(px(-4.0))
                    .bottom(px(-4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(12.0))
                    .rounded(px(6.0))
                    .bg(hsla(colors.card, 1.0))
                    .child(icon(status_icon, hsla(status_color, 1.0), 10.0)),
            );
        }
        badge
    }

    /// The localized direction and status description of a card's badge.
    fn direction_status_label(&self, task: &TransferTask, cx: &Context<Self>) -> String {
        let direction = self.text(cx, direction_key(task.direction));
        let status = if task.status == TransferStatus::Completed && task.skipped {
            self.text(cx, keys::transfer::SKIPPED_SHORT)
        } else {
            self.text(cx, status_key(task.status))
        };
        let arguments = [
            ("direction", ArgumentValue::Text(&direction)),
            ("status", ArgumentValue::Text(&status)),
        ];
        let request =
            TranslationRequest::new(keys::transfer::DIRECTION_STATUS).arguments(&arguments);
        self.text_with(cx, request)
    }

    /// The file name, optional server host badge, and the path the subtitle shows.
    fn task_identity(&self, task: &TransferTask) -> Div {
        let colors = self.theme.colors;
        let path = match task.direction {
            TransferDirection::Download => task.local_path.clone(),
            _ => task.remote_path.clone(),
        };
        let mut title_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w(px(0.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(FontWeight(500.0))
                    .text_color(hsla(colors.foreground, 1.0))
                    .child(task.file_name.clone()),
            );
        if let Some(host) = self.tab_hosts.get(&task.tab_id) {
            title_row = title_row.child(
                div()
                    .flex_none()
                    .max_w(px(140.0))
                    .truncate()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(4.0))
                    .bg(hsla(colors.muted, 0.85))
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(host.clone()),
            );
        }
        let mut identity = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.0))
            .child(title_row);
        if !path.is_empty() {
            identity = identity.child(
                div()
                    .truncate()
                    .font_family("monospace")
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(path),
            );
        }
        identity
    }

    /// Pause/Prioritize/Cancel while active, Resume/Cancel while paused, Retry/Remove once finished.
    fn task_actions(&self, task: &TransferTask, cx: &mut Context<Self>) -> Div {
        let colors = self.theme.colors;
        let mut actions = div().flex().flex_none().items_center().gap(px(2.0));
        if task.status.is_active() {
            if self.store.can_prioritize(&task.id) {
                actions = actions.child(self.prioritize_action(&task.id, cx));
            }
            if self.store.can_pause(&task.id) {
                let label = self.text(cx, keys::transfer::PAUSE);
                let selector = format!("{TRANSFER_ITEM_PAUSE_PREFIX}{}", task.id);
                let target = task.id.clone();
                actions = actions.child(icon_action(
                    selector,
                    PAUSE,
                    label,
                    colors.foreground,
                    cx.listener(move |this, _, _, cx| this.pause_task(&target, cx)),
                ));
            }
            let label = self.text(cx, keys::transfer::CANCEL);
            let selector = format!("{TRANSFER_ITEM_CANCEL_PREFIX}{}", task.id);
            let target = task.id.clone();
            return actions.child(icon_action(
                selector,
                X,
                label,
                colors.foreground,
                cx.listener(move |this, _, _, cx| this.cancel_task(&target, cx)),
            ));
        }
        if task.status == TransferStatus::Paused {
            if self.store.can_prioritize(&task.id) {
                actions = actions.child(self.prioritize_action(&task.id, cx));
            }
            if self.store.resume_target(&task.id).is_some() || self.store.is_stopping(&task.id) {
                let label = self.text(cx, keys::transfer::RESUME);
                let selector = format!("{TRANSFER_ITEM_RESUME_PREFIX}{}", task.id);
                let target = task.id.clone();
                actions = actions.child(icon_action(
                    selector,
                    PLAY,
                    label,
                    colors.primary,
                    cx.listener(move |this, _, _, cx| this.resume_task(&target, cx)),
                ));
            }
            let label = self.text(cx, keys::transfer::CANCEL);
            let selector = format!("{TRANSFER_ITEM_CANCEL_PREFIX}{}", task.id);
            let target = task.id.clone();
            return actions.child(icon_action(
                selector,
                X,
                label,
                colors.foreground,
                cx.listener(move |this, _, _, cx| this.cancel_task(&target, cx)),
            ));
        }
        if self.store.retry_target(&task.id).is_some() || self.store.is_stopping(&task.id) {
            let label = self.text(cx, keys::transfer::RETRY);
            let selector = format!("{TRANSFER_ITEM_RETRY_PREFIX}{}", task.id);
            let target = task.id.clone();
            actions = actions.child(icon_action(
                selector,
                ROTATE_CCW,
                label,
                colors.foreground,
                cx.listener(move |this, _, _, cx| this.retry_task(&target, cx)),
            ));
        }
        let label = self.text(cx, keys::transfer::REMOVE);
        let selector = format!("{TRANSFER_ITEM_REMOVE_PREFIX}{}", task.id);
        let target = task.id.clone();
        actions.child(icon_action(
            selector,
            X,
            label,
            colors.foreground,
            cx.listener(move |this, _, window, cx| {
                this.remove_task(&target, window, cx);
            }),
        ))
    }

    /// The prioritize action button for a single SFTP transfer card.
    fn prioritize_action(&self, id: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.text(cx, keys::transfer::PRIORITIZE);
        let selector = format!("{TRANSFER_ITEM_PRIORITIZE_PREFIX}{id}");
        let target = id.to_owned();
        icon_action(
            selector,
            ARROW_UP,
            label,
            self.theme.colors.primary,
            cx.listener(move |this, _, _, cx| this.prioritize_task(&target, cx)),
        )
    }

    /// The progress bar and figures of a running transfer.
    fn task_progress(&self, task: &TransferTask, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let section = div().flex().flex_col().gap(px(6.0));
        if is_remote_operation(task.direction) {
            return section.child(progress_bar(None, self.theme)).child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::transfer::RUNNING_ON_SERVER)),
            );
        }
        if task.size_unknown {
            let mut figures = div().flex().items_center().justify_between().gap(px(8.0));
            figures = figures.child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(format_transfer_bytes(task.transferred)),
            );
            if task.speed > 0.0 {
                figures = figures.child(self.speed_text(task, cx));
            }
            figures = figures.child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::transfer::SIZE_UNKNOWN)),
            );
            return section.child(progress_bar(None, self.theme)).child(figures);
        }
        let fraction = progress_fraction(task);
        let counts = if task.direction == TransferDirection::Delete {
            format!(
                "{} / {}",
                self.item_count_text(cx, task.transferred),
                self.item_count_text(cx, task.file_size)
            )
        } else {
            format!(
                "{} / {}",
                format_transfer_bytes(task.transferred),
                format_transfer_bytes(task.file_size)
            )
        };
        let percent = fraction * 100.0;
        let mut figures = div().flex().items_center().justify_between().gap(px(8.0));
        figures = figures.child(
            div()
                .text_size(px(10.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(counts),
        );
        let mut meta = div().flex().items_center().gap(px(8.0));
        if task.speed > 0.0 {
            meta = meta.child(self.speed_text(task, cx));
        }
        if task.direction != TransferDirection::Delete
            && task.speed > 0.0
            && task.file_size > task.transferred
            && let Some(eta) = format_eta_secs(task.file_size - task.transferred, task.speed)
        {
            meta = meta.child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(eta),
            );
        }
        if task.parallelism > 1 {
            meta = meta.child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(format!("{}x", task.parallelism)),
            );
        }
        if task.resumed_from > 0 {
            meta = meta.child(
                div()
                    .text_size(px(10.0))
                    .text_color(hsla(colors.primary, 1.0))
                    .child(self.text(cx, keys::transfer::RESUMED)),
            );
        }
        meta = meta.child(
            div()
                .text_size(px(10.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(format!("{percent:.1}%")),
        );
        figures = figures.child(meta);
        section
            .child(progress_bar(Some(fraction), self.theme))
            .child(figures)
    }

    /// The speed or item-rate label of a running transfer.
    fn speed_text(&self, task: &TransferTask, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        let label = if task.direction == TransferDirection::Delete {
            format!("{}/s", self.item_count_text(cx, speed_items(task.speed)))
        } else {
            format_transfer_speed(task.speed)
        };
        div()
            .text_size(px(10.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(label)
    }

    /// The pending, completed, failed or cancelled footer.
    fn task_outcome(&self, task: &TransferTask, cx: &Context<Self>) -> Div {
        let colors = self.theme.colors;
        match task.status {
            TransferStatus::Pending => {
                let mut footer = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::transfer::PENDING));
                if task.priority == TransferPriority::High {
                    footer = footer.child(div().text_color(hsla(colors.primary, 1.0)).child(
                        format!("[{}]", self.text(cx, keys::transfer::HIGH_PRIORITY)),
                    ));
                }
                if !is_remote_operation(task.direction) {
                    let size = if task.direction == TransferDirection::Delete {
                        self.item_count_text(cx, task.file_size)
                    } else {
                        format_transfer_bytes(task.file_size)
                    };
                    footer = footer.child(format!(" - {size}"));
                }
                footer
            }
            TransferStatus::Paused => {
                let mut footer = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::transfer::PAUSED));
                if task.file_size > 0 {
                    footer = footer.child(format!(
                        " - {} / {}",
                        format_transfer_bytes(task.transferred),
                        format_transfer_bytes(task.file_size)
                    ));
                }
                footer
            }
            TransferStatus::Completed => {
                let duration = task
                    .end_ms
                    .unwrap_or(task.start_ms)
                    .saturating_sub(task.start_ms);
                let mut footer = div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .text_size(px(10.0))
                    .text_color(hsla(colors.muted_foreground, 1.0));
                if task.skipped {
                    footer = footer.child(self.text(cx, keys::transfer::SKIPPED));
                } else {
                    footer = footer.child(
                        div()
                            .text_color(hsla(colors.success, 1.0))
                            .child(self.text(cx, keys::transfer::COMPLETED)),
                    );
                }
                footer = footer.child(format_duration_ms(duration));
                if !is_remote_operation(task.direction) {
                    let size = if task.direction == TransferDirection::Delete {
                        self.item_count_text(cx, task.file_size)
                    } else if task.size_unknown {
                        format_transfer_bytes(task.transferred)
                    } else {
                        format_transfer_bytes(task.file_size)
                    };
                    footer = footer.child(size);
                }
                footer
            }
            TransferStatus::Failed => div()
                .text_size(px(10.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(
                    task.error
                        .clone()
                        .unwrap_or_else(|| self.text(cx, keys::transfer::FAILED)),
                ),
            TransferStatus::Cancelled => div()
                .text_size(px(10.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(self.text(cx, keys::transfer::CANCELLED)),
            TransferStatus::Transferring => div(),
        }
    }

    /// The folder row with its child counts, and the control that toggles the
    /// nested cards below it.
    fn batch_summary(
        &self,
        task: &TransferTask,
        children: &[&TransferTask],
        expanded: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let colors = self.theme.colors;
        let label = if expanded {
            self.text(cx, keys::transfer::COLLAPSE_FOLDER)
        } else {
            self.text(cx, keys::transfer::EXPAND_FOLDER)
        };
        let completed = children
            .iter()
            .filter(|child| child.status == TransferStatus::Completed && !child.skipped)
            .count();
        let skipped = children
            .iter()
            .filter(|child| child.status == TransferStatus::Completed && child.skipped)
            .count();
        let failed = children
            .iter()
            .filter(|child| child.status == TransferStatus::Failed)
            .count();
        let cancelled = children
            .iter()
            .filter(|child| child.status == TransferStatus::Cancelled)
            .count();
        let mut counts = div().flex().items_center().gap(px(8.0));
        if completed > 0 {
            counts = counts.child(div().text_color(hsla(colors.success, 1.0)).child(format!(
                "{completed} {}",
                self.text(cx, keys::transfer::COMPLETED_SHORT)
            )));
        }
        if skipped > 0 {
            counts = counts.child(format!(
                "{skipped} {}",
                self.text(cx, keys::transfer::SKIPPED_SHORT)
            ));
        }
        if failed > 0 {
            counts = counts.child(
                div()
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(format!(
                        "{failed} {}",
                        self.text(cx, keys::transfer::FAILED_SHORT)
                    )),
            );
        }
        if cancelled > 0 {
            counts = counts.child(format!(
                "{cancelled} {}",
                self.text(cx, keys::transfer::CANCELLED_SHORT)
            ));
        }
        let target = task.id.clone();
        let selector = format!("{TRANSFER_ITEM_EXPAND_PREFIX}{}-summary", task.id);
        let debug_selector = selector.clone();
        div()
            .id(selector)
            .debug_selector(move || debug_selector.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .px(px(4.0))
            .py(px(4.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(label.clone())
            .aria_expanded(expanded)
            .text_size(px(10.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .hover(move |style| style.bg(hsla(colors.muted, 1.0)))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_expanded(&target, cx);
            }))
            .child(self.text_count(cx, keys::transfer::FOLDER_ITEMS, children.len()))
            .child(counts)
    }

    /// The count label for delete transfers and item speeds.
    fn item_count_text(&self, cx: &Context<Self>, count: u64) -> String {
        self.text_count(cx, keys::transfer::ITEM_COUNT, count as usize)
    }
}

/// A small icon-only action button with a stable selector.
fn icon_action(
    selector: String,
    icon_data: &'static [u8],
    label: String,
    color: Hsl,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui_kit::App) + 'static,
) -> Stateful<Div> {
    let debug_selector = selector.clone();
    let tooltip = label.clone();
    div()
        .id(selector)
        .debug_selector(move || debug_selector.clone())
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label)
        .text_color(hsla(color, 1.0))
        .hover(move |style| style.bg(hsla(color, 0.12)))
        .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
        .on_click(on_click)
        .action_icon(icon_data, hsla(color, 1.0), 12.0)
}

/// A thin track with a filled portion, or an indeterminate bar when the total is
/// unknown.
fn progress_bar(fraction: Option<f32>, theme: Theme) -> Div {
    let colors = theme.colors;
    let fill = fraction.unwrap_or(0.35).clamp(0.0, 1.0);
    let alpha = if fraction.is_some() { 1.0 } else { 0.6 };
    div()
        .h(px(4.0))
        .w_full()
        .rounded(px(2.0))
        .overflow_hidden()
        .bg(hsla(colors.muted, 1.0))
        .child(
            div()
                .h_full()
                .w(relative(fill))
                .rounded(px(2.0))
                .bg(hsla(colors.primary, alpha)),
        )
}

/// How much of a transfer's planned size has moved, as a fraction.
fn progress_fraction(task: &TransferTask) -> f32 {
    if task.file_size == 0 {
        return 0.0;
    }
    (task.transferred as f64 / task.file_size as f64).clamp(0.0, 1.0) as f32
}

/// The rounded item rate of a delete, which counts items rather than bytes.
fn speed_items(speed: f64) -> u64 {
    if !speed.is_finite() || speed <= 0.0 {
        return 0;
    }
    speed.round() as u64
}
