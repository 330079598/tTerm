//! The broadcast manager: a title-bar trigger, a centered modal panel and the
//! source tab's control banner.
//!
//! The store is a pure state machine (see [`store`]); this module owns the
//! window-facing half: the hooks the window supplies, the panels it mounts and
//! the entry points a terminal pane, a command composer or an input
//! interceptor calls. A live broadcast is installed by the window through
//! [`BroadcastHooks::on_live_state_changed`], so the source tab's input
//! interceptor can be added and removed without the panel knowing how tabs
//! bind input.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::TextareaState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Context, Entity, FontWeight, Role, Subscription, Window, div, px};
use tterm_core::core::batch_write::PtyWriteResult;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::dialog::presentation::OVERLAY_OPACITY;
use tterm_ui::components::toast::ToastVariant;
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use self::store::{
    BroadcastBatchWriter, BroadcastSource, BroadcastStore, BroadcastTabInfo, BroadcastWriteQueue,
    BroadcastWriteRequest, LiveBroadcastState, command_payload, is_multiline,
};
use crate::locale::Locale;

pub mod controls;
mod layout;
pub mod panel;
pub mod store;
pub mod trigger;

#[cfg(test)]
mod tests;

/// Installs or clears the input interceptor of the tab a live broadcast reads.
pub type LiveStateHook =
    Rc<dyn Fn(Option<BroadcastSource>, LiveBroadcastState, &mut App) + 'static>;
/// Brings one tab to the front, so the primary input is the visible one.
pub type ActivateTabHook = Rc<dyn Fn(String, &mut Window, &mut App) + 'static>;
/// Re-opens the sessions of the tabs the user asked to reconnect.
pub type ReconnectHook = Rc<dyn Fn(Vec<String>, &mut Window, &mut App) + 'static>;
/// Shows one toast; the title, the optional description and the variant.
pub type ToastHook = Rc<dyn Fn(ToastVariant, String, Option<String>, &mut App) + 'static>;
/// Returns the keyboard focus to the terminal once the panel closes.
pub type CloseHook = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// What the window does when the panel asks for it.
///
/// The view never owns a session, a tab or a toast stack: the window passes
/// these callbacks in and the panel reports through them.
#[derive(Clone)]
pub struct BroadcastHooks {
    /// Writes one batch of bytes to the PTY of every target.
    pub write_batch: BroadcastBatchWriter,
    /// Installs or clears the source tab's input interceptor.
    pub on_live_state_changed: Option<LiveStateHook>,
    /// Brings the primary input tab to the front.
    pub on_activate_tab: Option<ActivateTabHook>,
    /// Re-opens the selected sessions, or every listed tab when none is picked.
    pub on_reconnect_targets: Option<ReconnectHook>,
    /// Shows one toast.
    pub on_toast: Option<ToastHook>,
    /// Runs after the panel closes. The hook must not update the panel again.
    pub on_close: Option<CloseHook>,
}

impl BroadcastHooks {
    /// Hooks that only know how to write, which is what a test supplies.
    pub fn new(write_batch: BroadcastBatchWriter) -> Self {
        Self {
            write_batch,
            on_live_state_changed: None,
            on_activate_tab: None,
            on_reconnect_targets: None,
            on_toast: None,
            on_close: None,
        }
    }
}

/// The modal the panel is waiting on before it writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BroadcastConfirm {
    /// The command spans several lines, so it needs confirmation first.
    MultilineCommand,
    /// A live broadcast is about to read every key of the primary input.
    StartLive,
}

/// The confirmation card above the panel, which no panel edge can clip.
pub const BROADCAST_DIALOG_ID: &str = "broadcast-dialog";
/// The confirmation card's primary button.
pub const BROADCAST_DIALOG_CONFIRM_ID: &str = "broadcast-dialog-confirm";
/// The confirmation card's cancel button.
pub const BROADCAST_DIALOG_CANCEL_ID: &str = "broadcast-dialog-cancel";

/// The confirmation card's width.
const DIALOG_WIDTH: f32 = 420.0;

/// The command field's default and minimum height, matching `min-height: 72px`.
const COMMAND_FIELD_MIN_HEIGHT: f32 = 72.0;

/// The title-bar broadcast button, its modal panel and the source banner.
pub struct BroadcastManagerView {
    /// The selection and the live broadcast.
    pub(super) store: BroadcastStore,
    /// The serial queue every write goes through.
    pub(super) queue: Arc<BroadcastWriteQueue>,
    /// The language every label is read in.
    pub(super) locale: Entity<Locale>,
    /// The palette the trigger, the panel and the banner draw with.
    pub(super) theme: Theme,
    /// The font the command field edits in.
    pub(super) font_family: String,
    /// The key that opens the panel, for the trigger's tooltip.
    pub(super) shortcut_label: Option<String>,
    /// Whether the modal panel is on screen.
    open: bool,
    /// Whether the primary-input chooser is expanded.
    pub(super) primary_open: bool,
    /// The confirmation that is open, if any.
    pub(super) confirm: Option<BroadcastConfirm>,
    /// The command waiting for its confirmation.
    pub(super) pending_command: Option<String>,
    /// The command field, created the first time the panel renders.
    pub(super) command: Option<Entity<TextareaState>>,
    /// The height the command field was dragged to.
    pub(super) command_height: f32,
    /// The pointer y and field height where a command-resize drag started.
    pub(super) command_resize_origin: Option<(f32, f32)>,
    /// Repaints the panel when the command field's text changes, so the Send
    /// button's disabled state follows it.
    command_subscription: Option<Subscription>,
    /// The live state the window was last told about.
    published: Option<(Option<BroadcastSource>, LiveBroadcastState)>,
    /// What the buttons ask the window to do.
    pub(super) hooks: BroadcastHooks,
}

impl BroadcastManagerView {
    /// Builds the view with no tabs and no selection.
    pub fn new(
        locale: Entity<Locale>,
        theme: Theme,
        hooks: BroadcastHooks,
        _cx: &mut Context<Self>,
    ) -> Self {
        let queue = Arc::new(BroadcastWriteQueue::new(hooks.write_batch.clone()));
        Self {
            store: BroadcastStore::new(),
            queue,
            locale,
            theme,
            font_family: "monospace".to_owned(),
            shortcut_label: None,
            open: false,
            primary_open: false,
            confirm: None,
            pending_command: None,
            command: None,
            command_height: COMMAND_FIELD_MIN_HEIGHT,
            command_resize_origin: None,
            command_subscription: None,
            published: None,
            hooks,
        }
    }

    /// Repaints with a new palette without touching any broadcast state.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Sets the font the command field edits in, as the settings do.
    pub fn set_font_family(&mut self, font_family: String, cx: &mut Context<Self>) {
        if self.font_family == font_family {
            return;
        }
        self.font_family = font_family;
        cx.notify();
    }

    /// Sets the shortcut the trigger's tooltip names.
    pub fn set_shortcut_label(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        if self.shortcut_label == label {
            return;
        }
        self.shortcut_label = label;
        cx.notify();
    }

    /// Whether the modal panel is on screen.
    pub fn is_panel_open(&self) -> bool {
        self.open
    }

    /// The live broadcast state the banner and the trigger show.
    #[cfg(test)]
    pub fn live_state_for_test(&self) -> LiveBroadcastState {
        self.store.live_state()
    }

    /// Opens or closes the panel.
    pub fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close_panel(window, cx);
            return;
        }
        self.open = true;
        cx.notify();
    }

    /// Closes the panel and every modal above it, then repaints.
    pub fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_modals();
        self.command_resize_origin = None;
        if !self.open {
            return;
        }
        self.open = false;
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
    }

    /// Closes the confirmation first and the panel second.
    ///
    /// Returns whether the key was consumed, so the window can hand Escape to
    /// the focused pane when no broadcast surface was open.
    pub fn dismiss_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.dismiss_modals() {
            cx.notify();
            return true;
        }
        if !self.open {
            return false;
        }
        self.close_panel(window, cx);
        true
    }

    /// Drops the open confirmation and its pending command.
    pub(super) fn dismiss_modals(&mut self) -> bool {
        let confirmed = self.confirm.take().is_some();
        let pending = self.pending_command.take().is_some();
        self.primary_open = false;
        confirmed || pending
    }

    /// Replaces the tab snapshot the panel lists.
    ///
    /// A running broadcast stops when its source closed or changed session, so
    /// the window learns about it through the live-state hook and can clear the
    /// interceptor the source tab held.
    pub fn sync_tabs(
        &mut self,
        tabs: Vec<BroadcastTabInfo>,
        active_tab_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let stopped = self.store.sync_tabs(tabs, active_tab_id);
        if stopped && self.confirm == Some(BroadcastConfirm::StartLive) {
            self.dismiss_modals();
        }
        self.publish_live_state(cx);
        cx.notify();
    }

    /// The title-bar button that opens the panel.
    pub fn trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        self.trigger_element(cx)
    }

    /// The modal panel and its confirmations, while either is open.
    pub fn overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.overlay_element(window, cx)
    }

    /// The banner above `tab_id`'s pane while it is the live source.
    pub fn source_controls_for(&self, tab_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.controls_element(tab_id, cx)
    }

    /// How many targets a command composer should send to.
    ///
    /// While a live broadcast runs the composer's output already reaches the
    /// targets through the source tab, so the count is zero.
    pub fn broadcast_target_count(&self) -> usize {
        if self.store.live_state() == LiveBroadcastState::Idle {
            return self.store.selected_tab_ids().len();
        }
        0
    }

    /// Sends one command now, as the command composer does when it targets the
    /// broadcast panel.
    ///
    /// A command that spans several lines opens the confirmation instead of
    /// writing, so this reports `false` until the user confirms it.
    pub fn send_command_now(&mut self, command: String, cx: &mut Context<Self>) -> bool {
        if is_multiline(&command) {
            self.open_multiline_confirm(command, cx);
            return false;
        }
        self.dispatch_command(command, cx)
    }

    /// Writes one live batch from the primary input, if it is the live source.
    ///
    /// Returns `false` while the broadcast is paused or from any other tab, so
    /// the caller writes the bytes to that tab alone and typing never stalls.
    pub fn send_live_input(
        &mut self,
        source_tab_id: &str,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.store.accepts_live_input(source_tab_id) {
            return false;
        }
        let Some(source) = self.store.source().cloned() else {
            return false;
        };
        let targets = self.store.writable_targets();
        let generation = self.store.generation();
        let request = BroadcastWriteRequest::guarded(targets, source.target(), bytes);
        let queue = Arc::clone(&self.queue);
        cx.spawn(async move |this, cx| {
            let results = queue.submit(request).await;
            let _ = this.update(cx, |this, cx| {
                this.finish_live_write(generation, &source.tab_id, results, cx);
            });
        })
        .detach();
        true
    }

    /// Stops the broadcast when `tab_id` shows a prompt whose answer is secret.
    pub fn handle_sensitive_prompt(&mut self, tab_id: &str, cx: &mut Context<Self>) {
        if !self.store.stop_for_sensitive_prompt(tab_id) {
            return;
        }
        self.publish_live_state(cx);
        let title = self.text(cx, keys::broadcast::STOPPED_FOR_PROMPT_TITLE);
        let description = self.text(cx, keys::broadcast::STOPPED_FOR_PROMPT_DESCRIPTION);
        self.toast(cx, ToastVariant::Default, title, Some(description));
        cx.notify();
    }

    /// Folds one live batch result into the store and reports it.
    pub(super) fn finish_live_write(
        &mut self,
        generation: u64,
        source_tab_id: &str,
        results: Vec<PtyWriteResult>,
        cx: &mut Context<Self>,
    ) {
        if !self.store.is_live_generation(generation) {
            return;
        }
        let outcome = self.store.apply_live_results(source_tab_id, &results);
        self.publish_live_state(cx);
        if outcome.source_stopped {
            let title = self.text(cx, keys::broadcast::SOURCE_UNAVAILABLE_TITLE);
            let description = self.text(cx, keys::broadcast::SOURCE_UNAVAILABLE_DESCRIPTION);
            self.toast(cx, ToastVariant::Default, title, Some(description));
        } else if !outcome.failed_targets.is_empty() {
            let title = self.text(cx, keys::broadcast::PARTIAL_FAILURE_TITLE);
            let description =
                self.partial_failure_description(outcome.failed_targets.len(), outcome.total, cx);
            self.toast(cx, ToastVariant::Destructive, title, Some(description));
        }
        cx.notify();
    }

    /// The "N of M targets were removed" line.
    fn partial_failure_description(
        &self,
        failed: usize,
        total: usize,
        cx: &Context<Self>,
    ) -> String {
        let arguments = [
            ("failed", ArgumentValue::Number(failed as f64)),
            ("total", ArgumentValue::Number(total as f64)),
        ];
        let request = TranslationRequest::new(keys::broadcast::PARTIAL_FAILURE_DESCRIPTION)
            .arguments(&arguments);
        self.text_with(cx, request)
    }

    /// Opens the confirmation for a command that spans several lines.
    pub(super) fn open_multiline_confirm(&mut self, command: String, cx: &mut Context<Self>) {
        self.confirm = Some(BroadcastConfirm::MultilineCommand);
        self.pending_command = Some(command);
        cx.notify();
    }

    /// Writes one command line to every writable target, adding its newline.
    pub(super) fn dispatch_command(&mut self, command: String, cx: &mut Context<Self>) -> bool {
        if self.store.is_preparing() {
            return false;
        }
        let command = command.trim_end_matches(['\r', '\n']).to_owned();
        if command.trim().is_empty() {
            return false;
        }
        let targets = self.store.writable_targets();
        if targets.is_empty() {
            return false;
        }
        let data = command_payload(&command).into_bytes();
        let request = BroadcastWriteRequest::unguarded(targets, data);
        let queue = Arc::clone(&self.queue);
        self.dismiss_modals();
        cx.spawn(async move |this, cx| {
            let results = queue.submit(request).await;
            let _ = this.update(cx, |this, cx| this.finish_command_write(results, cx));
        })
        .detach();
        cx.notify();
        true
    }

    /// Folds one command batch into the store and reports it as a toast.
    pub(super) fn finish_command_write(
        &mut self,
        results: Vec<PtyWriteResult>,
        cx: &mut Context<Self>,
    ) {
        let outcome = self.store.apply_command_results(&results);
        let title_key = if outcome.written > 0 {
            keys::broadcast::SENT_TITLE
        } else {
            keys::broadcast::SEND_FAILED_TITLE
        };
        let title = self.text(cx, title_key);
        let arguments = [
            ("written", ArgumentValue::Number(outcome.written as f64)),
            ("total", ArgumentValue::Number(outcome.total as f64)),
        ];
        let request =
            TranslationRequest::new(keys::broadcast::SENT_DESCRIPTION).arguments(&arguments);
        let description = self.text_with(cx, request);
        let variant = if outcome.written > 0 {
            ToastVariant::Default
        } else {
            ToastVariant::Destructive
        };
        self.toast(cx, variant, title, Some(description));
        cx.notify();
    }

    /// Clears the command field once its text has been sent.
    pub(super) fn clear_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(command) = self.command.clone() else {
            return;
        };
        command.update(cx, |state, cx| state.set_value("", window, cx));
    }

    /// Stops any broadcast and asks the window to re-open the targets.
    pub(super) fn request_reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let targets = self.store.selected_tab_ids().to_vec();
        let tab_ids: Vec<String> = if targets.is_empty() {
            self.store
                .tabs()
                .iter()
                .map(|tab| tab.tab_id.clone())
                .collect()
        } else {
            targets
        };
        if tab_ids.is_empty() {
            return;
        }
        self.store.stop_for_reconnect();
        self.store.prepare_reconnect(&tab_ids);
        self.primary_open = false;
        self.publish_live_state(cx);
        if let Some(hook) = self.hooks.on_reconnect_targets.clone() {
            hook(tab_ids, window, cx);
        }
        cx.notify();
    }

    /// Starts the live broadcast from `source_tab_id` and activates its tab.
    pub(super) fn start_live(
        &mut self,
        source_tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let started = match self.store.start_live(source_tab_id) {
            Ok(source) => source,
            Err(error) => {
                let title = self.text(cx, keys::broadcast::SEND_FAILED_TITLE);
                self.toast(cx, ToastVariant::Destructive, title, Some(error));
                return false;
            }
        };
        self.dismiss_modals();
        self.open = false;
        self.command_resize_origin = None;
        self.publish_live_state(cx);
        if let Some(hook) = self.hooks.on_activate_tab.clone() {
            hook(started.tab_id.clone(), window, cx);
        }
        cx.notify();
        true
    }

    /// Tells the window about a changed live broadcast.
    ///
    /// The window installs the source tab's input interceptor while a broadcast
    /// runs and clears it when the broadcast stops, pauses or changes source.
    pub(super) fn publish_live_state(&mut self, cx: &mut Context<Self>) {
        let current = (self.store.source().cloned(), self.store.live_state());
        if self.published.as_ref() == Some(&current) {
            return;
        }
        self.published = Some(current.clone());
        if let Some(hook) = self.hooks.on_live_state_changed.clone() {
            hook(current.0, current.1, cx);
        }
    }

    /// Shows one toast through the window's stack.
    pub(super) fn toast(
        &self,
        cx: &mut Context<Self>,
        variant: ToastVariant,
        title: String,
        description: Option<String>,
    ) {
        if let Some(hook) = self.hooks.on_toast.clone() {
            hook(variant, title, description, cx);
        }
    }

    /// Translates one label in the window's current language.
    pub(super) fn text(&self, cx: &Context<Self>, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a broadcast label: {error}");
            key.as_str().to_owned()
        })
    }

    /// Translates one plural label with its count.
    pub(super) fn text_count(
        &self,
        cx: &Context<Self>,
        key: TranslationKey,
        count: usize,
    ) -> String {
        self.text_with(cx, TranslationRequest::new(key).count(count as f64))
    }

    /// Translates one request with interpolation arguments.
    pub(super) fn text_with(&self, cx: &Context<Self>, request: TranslationRequest<'_>) -> String {
        let key = request.key;
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a broadcast label: {error}");
                key.as_str().to_owned()
            })
    }

    pub(super) fn dialog_element(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let confirm = self.confirm?;
        let colors = self.theme.colors;
        let (title, description, action) = self.dialog_text(confirm, cx);
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let cancel = button(
            BROADCAST_DIALOG_CANCEL_ID,
            cancel_label,
            Variant::Outline,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| BROADCAST_DIALOG_CANCEL_ID.to_string())
        .role(Role::Button)
        .on_click(cx.listener(|this, _, _, cx| {
            this.dismiss_modals();
            cx.notify();
        }));
        let accept = button(
            BROADCAST_DIALOG_CONFIRM_ID,
            action.clone(),
            Variant::Destructive,
            ButtonSize::Sm,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| BROADCAST_DIALOG_CONFIRM_ID.to_string())
        .role(Role::Button)
        .on_click(cx.listener(|this, _, window, cx| this.accept_confirm(window, cx)));
        let card = div()
            .id(BROADCAST_DIALOG_ID)
            .debug_selector(|| BROADCAST_DIALOG_ID.to_string())
            .relative()
            .w(px(DIALOG_WIDTH))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.background, 1.0))
            .text_color(hsla(colors.foreground, 1.0))
            .occlude()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(20.0))
                    .py(px(16.0))
                    .border_b(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight(600.0))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(description),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.0))
                    .px(px(20.0))
                    .py(px(12.0))
                    .child(cancel)
                    .child(accept),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(colors.background, 1.0).opacity(OVERLAY_OPACITY))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(card),
                )
                .into_any_element(),
        )
    }

    /// The title, description and primary label of one confirmation.
    fn dialog_text(
        &self,
        confirm: BroadcastConfirm,
        cx: &Context<Self>,
    ) -> (String, String, String) {
        match confirm {
            BroadcastConfirm::MultilineCommand => {
                let count = self.store.selected_tab_ids().len();
                (
                    self.text(cx, keys::broadcast::MULTILINE_COMMAND_TITLE),
                    self.text_count(cx, keys::broadcast::MULTILINE_COMMAND_DESCRIPTION, count),
                    self.text(cx, keys::broadcast::SEND_ANYWAY),
                )
            }
            BroadcastConfirm::StartLive => (
                self.text(cx, keys::broadcast::LIVE_CONFIRM_TITLE),
                self.text(cx, keys::broadcast::LIVE_CONFIRM_DESCRIPTION),
                self.text(cx, keys::broadcast::START_LIVE),
            ),
        }
    }

    /// Runs the confirmation's action and closes it.
    fn accept_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.confirm else {
            return;
        };
        self.confirm = None;
        match confirm {
            BroadcastConfirm::MultilineCommand => {
                let Some(command) = self.pending_command.take() else {
                    return;
                };
                if self.dispatch_command(command, cx) {
                    self.clear_command(window, cx);
                }
            }
            BroadcastConfirm::StartLive => {
                let primary = self
                    .store
                    .effective_primary_input_tab_id()
                    .map(str::to_owned);
                if let Some(primary) = primary {
                    self.start_live(&primary, window, cx);
                }
            }
        }
        cx.notify();
    }
}
