//! The compose bar: a command edited above the workspace and sent to the
//! focused terminal, to the broadcast targets, or line by line.
//!
//! The bar owns the text, the history recall and one line-by-line run per tab;
//! the shell supplies the hooks that write to a session, so the bar never
//! reaches into the tab bindings. Typing waits on nothing: the text is edited
//! locally and goes to the terminal only when Enter is pressed, with
//! [`tterm_core::composer::input::composer_input`] deciding how a paste goes in.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, FocusHandle, Focusable, Subscription, Window};
use tterm_core::command_library::recent::RecentCommand;
use tterm_core::composer::run::{ComposerPromptEvent as CoreComposerPromptEvent, ComposerRun};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::{ArgumentValue, TranslationKey, TranslationRequest};
use tterm_ui::components::spinner::WorkingStyle;
use tterm_ui::tokens::theme::Theme;

use crate::frontend_state;
use crate::locale::Locale;

mod keyboard;
pub mod run_progress;
mod submit;
mod view;

#[cfg(test)]
mod tests;

/// The bar's selector.
pub const COMMAND_COMPOSER_ID: &str = "command-composer";
/// The text field.
pub const COMMAND_COMPOSER_INPUT_ID: &str = "command-composer-input";
/// The ghost suggestion over the text.
pub const COMMAND_COMPOSER_SUGGESTION_ID: &str = "command-composer-suggestion";
/// The error or notice line.
pub const COMMAND_COMPOSER_NOTICE_ID: &str = "command-composer-notice";
/// The Send button.
pub const COMMAND_COMPOSER_SEND_ID: &str = "command-composer-send";
/// The Close button.
pub const COMMAND_COMPOSER_CLOSE_ID: &str = "command-composer-close";
/// The line-by-line switch.
pub const COMMAND_COMPOSER_LINE_BY_LINE_ID: &str = "command-composer-line-by-line";
/// The "current pane" target choice.
pub const COMMAND_COMPOSER_TARGET_PANE_ID: &str = "command-composer-target-pane";
/// The "broadcast" target choice.
pub const COMMAND_COMPOSER_TARGET_BROADCAST_ID: &str = "command-composer-target-broadcast";
/// The confirm-before-send dialog.
pub const COMMAND_COMPOSER_CONFIRM_ID: &str = "command-composer-confirm";
/// The confirm dialog's send button.
pub const COMMAND_COMPOSER_CONFIRM_ACCEPT_ID: &str = "command-composer-confirm-accept";
/// The confirm dialog's cancel button.
pub const COMMAND_COMPOSER_CONFIRM_CANCEL_ID: &str = "command-composer-confirm-cancel";

/// The tab the bar sends to and what that terminal can take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposerTargetInfo {
    /// The focused tab's id.
    pub tab_id: String,
    /// The tab's title, used in the placeholder.
    pub title: String,
    /// The terminal is connected, so what is sent reaches it.
    pub can_send: bool,
    /// An SSH session, whose shell integration is set per connection.
    pub is_remote: bool,
    /// The shell marks when it is back at a prompt, which line-by-line runs
    /// need.
    pub has_command_marks: bool,
}

/// Submits one composed command to the focused pane, with its Enter.
pub type SendSingleHook = Rc<dyn Fn(String, &mut Window, &mut App) -> Result<(), String>>;
/// Writes bytes the terminal reads as keys, such as Ctrl-C.
pub type SendRawHook = Rc<dyn Fn(Vec<u8>, &mut Window, &mut App) -> Result<(), String>>;
/// Sends one command to the broadcast targets, reporting whether it went.
pub type SendBroadcastHook = Rc<dyn Fn(String, &mut Window, &mut App) -> bool>;
/// Subscribes to one tab's shell prompt reports.
pub type SubscribePromptsHook = Rc<
    dyn Fn(
        &str,
        &App,
    )
        -> Option<tokio::sync::broadcast::Receiver<crate::app::injection::ComposerPromptEvent>>,
>;
/// Records a command in the recent list.
pub type RecordRecentHook = Rc<dyn Fn(String, &mut App)>;
/// Returns focus to the terminal after the bar closes.
pub type ComposerCloseHook = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the window does when the bar acts.
#[derive(Clone)]
pub struct ComposerHooks {
    /// Submits one command to the focused pane.
    pub on_send_single: SendSingleHook,
    /// Writes control keys to the focused pane.
    pub on_send_raw: SendRawHook,
    /// Sends one command to the broadcast targets.
    pub on_send_broadcast: SendBroadcastHook,
    /// Subscribes to the prompt reports a line-by-line run follows.
    pub on_subscribe_prompts: Option<SubscribePromptsHook>,
    /// Keeps a sent command among the recent ones.
    pub on_record_recent: Option<RecordRecentHook>,
    /// Runs after the bar closes or hands the keyboard back. The hook must
    /// not update the bar again.
    pub on_close: Option<ComposerCloseHook>,
}

/// The compose bar above the workspace.
pub struct CommandComposerView {
    locale: Entity<Locale>,
    theme: Theme,
    /// Whether the window blurs behind the bar.
    pub(super) window_blur: bool,
    /// The saved content opacity the bar follows.
    pub(super) window_opacity_percent: u8,
    hooks: ComposerHooks,

    open: bool,
    text: String,
    line_by_line: bool,
    /// The commands loaded from the library that ask before they run.
    guarded: Vec<String>,
    /// The last draft an MCP client staged, so only that unchanged draft can
    /// be replaced without overwriting text the user typed.
    mcp_staged: Option<String>,
    target: Option<ComposerTargetInfo>,
    broadcast_target_count: usize,
    broadcast_picked: bool,
    recent_commands: Vec<RecentCommand>,
    /// Where the ArrowUp/ArrowDown recall has got to; -1 is the draft.
    history_index: isize,
    history_draft: String,

    /// One run per tab, so switching tabs keeps the strip with its session.
    runs: BTreeMap<String, ComposerRun>,
    /// Prompt reports awaiting the next frame, which supplies the window the
    /// send hooks need.
    pending_prompts: Vec<(String, CoreComposerPromptEvent)>,
    notice: Option<(String, String)>,
    confirm_send: bool,
    sending: bool,
    font_family: Option<String>,
    /// The animation a running line shows, taken from the agent indicator.
    working_style: WorkingStyle,

    input: Option<Entity<TextareaState>>,
    input_subscription: Option<Subscription>,
    /// Claims the keys the field would otherwise use for its own editing.
    key_interceptor: Option<Subscription>,
    focus_handle: FocusHandle,
}

impl CommandComposerView {
    /// Builds the bar over the shared language.
    pub fn new(
        locale: Entity<Locale>,
        theme: Theme,
        hooks: ComposerHooks,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&locale, |_, _, cx| cx.notify()).detach();
        Self {
            locale,
            theme,
            window_blur: false,
            window_opacity_percent: 100,
            hooks,
            open: frontend_state::load_command_composer_open(),
            text: String::new(),
            line_by_line: frontend_state::load_command_composer_line_by_line(),
            guarded: Vec::new(),
            mcp_staged: None,
            target: None,
            broadcast_target_count: 0,
            broadcast_picked: false,
            recent_commands: Vec::new(),
            history_index: -1,
            history_draft: String::new(),
            runs: BTreeMap::new(),
            pending_prompts: Vec::new(),
            notice: None,
            confirm_send: false,
            sending: false,
            font_family: None,
            working_style: WorkingStyle::Ring,
            input: None,
            input_subscription: None,
            key_interceptor: None,
            focus_handle: cx.focus_handle(),
        }
    }

    /// Shows the bar when it is hidden, or hides it when it is shown.
    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
        } else {
            self.open(window, cx);
        }
    }

    /// Shows the bar and puts the keyboard in it.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.open;
        self.open = true;
        self.notice = None;
        self.ensure_input(window, cx);
        self.ensure_key_interceptor(window, cx);
        self.focus(window, cx);
        if !was_open {
            frontend_state::persist_command_composer_open(true);
        }
        cx.notify();
    }

    /// Hides the bar, cancelling a confirmation and returning focus.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        self.open = false;
        self.confirm_send = false;
        self.notice = None;
        frontend_state::persist_command_composer_open(false);
        cx.notify();
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
    }

    /// Returns the keyboard to the terminal, keeping the bar and its text.
    ///
    /// The window owns the pane bindings, so the bar hands focus back through
    /// the same hook that runs when it closes.
    pub(crate) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(hook) = self.hooks.on_close.clone() {
            hook(window, cx);
        }
        cx.notify();
    }

    /// Whether the bar is on screen.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Sets whether a multi-line command runs one line at a time.
    pub fn set_line_by_line(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.line_by_line = checked;
        frontend_state::persist_command_composer_line_by_line(checked);
        cx.notify();
    }

    /// Restores the flags a previous session left, for the restored-open
    /// rendering test. Saves nothing, so a test never reaches the database.
    #[cfg(test)]
    pub(crate) fn restore_flags_for_test(&mut self, open: bool, line_by_line: bool) {
        self.open = open;
        self.line_by_line = line_by_line;
    }

    /// Whether the bar or its text field holds the keyboard.
    ///
    /// The window keeps the workspace chords for the terminal alone, but the
    /// chords that open or close a surface must also work from here.
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        if !self.open {
            return false;
        }
        self.focus_handle.is_focused(window)
            || self
                .input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    /// Puts `text` in the bar, on its own line after what is there already,
    /// and shows it. `guarded` marks a saved command that asks before it runs.
    pub fn load_text(
        &mut self,
        text: impl Into<String>,
        guarded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        let combined = if self.text.trim().is_empty() {
            text.clone()
        } else {
            format!("{}\n{}", self.text.trim_end_matches('\n'), text)
        };
        if guarded && !self.guarded.contains(&text) {
            self.guarded.push(text);
        }
        if !self.open {
            frontend_state::persist_command_composer_open(true);
        }
        self.open = true;
        self.notice = None;
        self.ensure_input(window, cx);
        self.ensure_key_interceptor(window, cx);
        self.set_text(combined, window, cx);
        self.focus(window, cx);
        cx.notify();
    }

    /// Places an MCP-staged command in the composer without running it.
    ///
    /// An unchanged MCP draft may be replaced, and an empty composer accepts
    /// a new draft. Text the user typed or edited is never overwritten; the
    /// error tells the agent to ask the user to clear or send it first. The
    /// draft is guarded so Run asks for confirmation, and `focus` is false
    /// when the window is in the background so keyboard focus stays put.
    pub(crate) fn stage_mcp_draft(
        &mut self,
        command: String,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.text.is_empty() && self.mcp_staged.as_deref() != Some(self.text.as_str()) {
            return Err(
                "The command composer already contains a draft the user typed or edited. Ask the user to clear or send the current draft before staging another command."
                    .to_string(),
            );
        }
        self.history_index = -1;
        self.history_draft.clear();
        if !self.open {
            frontend_state::persist_command_composer_open(true);
        }
        self.open = true;
        self.notice = None;
        self.ensure_input(window, cx);
        self.ensure_key_interceptor(window, cx);
        self.guarded.clear();
        if !command.is_empty() {
            self.guarded.push(command.clone());
        }
        self.mcp_staged = Some(command.clone());
        self.set_text(command, window, cx);
        if focus {
            self.focus(window, cx);
        }
        cx.notify();
        Ok(())
    }

    /// Sets the terminal the bar sends to, or clears it when no pane can take a
    /// command.
    pub fn set_target(&mut self, target: Option<ComposerTargetInfo>, cx: &mut Context<Self>) {
        let changed = self.target.as_ref().map(|target| target.tab_id.as_str())
            != target.as_ref().map(|target| target.tab_id.as_str());
        self.target = target;
        if changed {
            self.notice = None;
            self.confirm_send = false;
        }
        cx.notify();
    }

    /// Sets how many broadcast targets are picked; zero hides the choice.
    pub fn set_broadcast_target_count(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.broadcast_target_count == count {
            return;
        }
        self.broadcast_target_count = count;
        if count == 0 {
            self.broadcast_picked = false;
        }
        cx.notify();
    }

    /// Replaces the commands the history offers.
    pub fn set_recent_commands(&mut self, recent: Vec<RecentCommand>, cx: &mut Context<Self>) {
        self.recent_commands = recent;
        cx.notify();
    }

    /// Repaints with a new palette.
    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        if self.theme == theme {
            return;
        }
        self.theme = theme;
        cx.notify();
    }

    /// Applies the window's saved blur and content opacity to the bar.
    pub fn set_window_appearance(
        &mut self,
        window_blur: bool,
        opacity_percent: u8,
        cx: &mut Context<Self>,
    ) {
        if self.window_blur == window_blur && self.window_opacity_percent == opacity_percent {
            return;
        }
        self.window_blur = window_blur;
        self.window_opacity_percent = opacity_percent;
        cx.notify();
    }

    /// Sets the font the command is edited in, taken from the terminal settings.
    pub fn set_font_family(&mut self, family: String, cx: &mut Context<Self>) {
        if self.font_family.as_deref() == Some(family.as_str()) {
            return;
        }
        self.font_family = Some(family);
        cx.notify();
    }

    /// Sets the animation a running line's spinner draws, taken from the
    /// agent indicator settings.
    pub fn set_working_style(&mut self, style: WorkingStyle, cx: &mut Context<Self>) {
        if self.working_style == style {
            return;
        }
        self.working_style = style;
        cx.notify();
    }

    /// Puts the keyboard in the bar's field.
    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_input(window, cx);
        if let Some(input) = &self.input {
            input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.focus_handle.focus(window, cx);
        }
    }

    /// The text the bar holds.
    pub fn text_value(&self) -> &str {
        &self.text
    }

    /// Whether the next send asks for a confirmation first.
    pub fn is_guarded(&self) -> bool {
        !self.guarded.is_empty()
    }

    /// Creates the text field and mirrors its text into the bar.
    fn ensure_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input.is_some() {
            return;
        }
        let input = cx.new(|cx| TextareaState::new(window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let value = this
                .input
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            if value == this.text {
                return;
            }
            this.history_index = -1;
            this.notice = None;
            if value.is_empty() {
                this.guarded.clear();
            }
            this.text = value;
            cx.notify();
        });
        self.input_subscription = Some(subscription);
        self.input = Some(input);
    }

    /// Replaces the text and writes it into the field.
    fn set_text(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.text = text;
        let value = self.text.clone();
        if let Some(input) = &self.input {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        cx.notify();
    }

    /// Empties the bar after a send.
    fn clear_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_index = -1;
        self.history_draft.clear();
        self.guarded.clear();
        self.mcp_staged = None;
        self.notice = None;
        self.set_text(String::new(), window, cx);
    }
}

/// The catalogue text for one key in the current language.
impl CommandComposerView {
    fn text(&self, cx: &App, key: TranslationKey) -> String {
        self.locale.read(cx).text(key).unwrap_or_else(|error| {
            eprintln!("tterm-gpui: failed to translate a composer label: {error}");
            key.as_str().to_string()
        })
    }

    fn text_argument(
        &self,
        cx: &App,
        key: TranslationKey,
        name: &'static str,
        value: ArgumentValue<'_>,
    ) -> String {
        self.text_arguments(cx, key, &[(name, value)])
    }

    /// One translated template with any number of interpolated arguments.
    fn text_arguments(
        &self,
        cx: &App,
        key: TranslationKey,
        arguments: &[(&'static str, ArgumentValue<'_>)],
    ) -> String {
        let request = TranslationRequest::new(key).arguments(arguments);
        self.locale
            .read(cx)
            .translate(request)
            .unwrap_or_else(|error| {
                eprintln!("tterm-gpui: failed to translate a composer template: {error}");
                key.as_str().to_string()
            })
    }

    /// The bar's placeholder for the current target.
    fn placeholder(&self, cx: &App) -> String {
        let Some(target) = &self.target else {
            return self.text(cx, keys::composer::UNAVAILABLE);
        };
        if self.to_broadcast() {
            return self.text_argument(
                cx,
                keys::composer::PLACEHOLDER_BROADCAST,
                "count",
                ArgumentValue::Number(self.broadcast_target_count as f64),
            );
        }
        if !target.can_send {
            return self.text_argument(
                cx,
                keys::composer::UNAVAILABLE,
                "name",
                ArgumentValue::Text(&target.title),
            );
        }
        self.text_argument(
            cx,
            keys::composer::PLACEHOLDER,
            "name",
            ArgumentValue::Text(&target.title),
        )
    }
}
