//! Moving a pane's view onto the session generation its tab now holds.
//!
//! A reconnect, a retried local shell and a fallback shell all replace the
//! generation behind a tab while keeping the tab, its card and its split slot.
//! The old view, paste controller and agent-resume controller belong to the
//! generation that ended, so they are rebuilt against the new attachment here.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gpui_kit::{Context, Window, prelude::*};
use tterm_terminal_view::view::{TerminalView, TerminalViewConfig};

use super::super::Prototype;
use super::super::session::context_menu::view_handler;
use crate::app::binding::TabBinding;
use crate::app::clipboard::{PasteController, view_gate};
use crate::app::keymap::route_keymap;
use crate::app::session::RefreshWatch;
use crate::app::window::agents::agent_resume::controller::{AttachOptions, Controller};

/// What the new generation resumes, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::app::window) enum GenerationKind {
    /// An SSH generation, whose remote shell may resume an agent.
    Ssh,
    /// A serial generation, which has no shell and so no agent to resume.
    Serial,
    /// A plain TCP transport without a shell controller.
    Network,
    /// A local generation restarted after its shell failed to start.
    Local {
        shell: Option<String>,
        custom_path: Option<String>,
    },
}

impl Prototype {
    /// Draws `binding`'s current session in `tab_id`'s pane.
    ///
    /// Returns whether the pane now shows the new generation; a generation
    /// that could not start leaves the previous view in place and its failure
    /// in the tab's scoped state.
    pub(in crate::app::window) fn install_generation(
        &mut self,
        tab_id: usize,
        binding: Rc<TabBinding>,
        kind: GenerationKind,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(attachment) = binding.attach() else {
            cx.notify();
            return false;
        };
        // A local generation that actually attached is a fresh start, so the
        // tab stops offering to restart the shell that ended before it.
        if matches!(kind, GenerationKind::Local { .. }) {
            binding.set_local_has_exited(false);
            binding.set_waiting_for_local_restart(attachment.session_nonce(), false);
        }
        let font = self.factory.shared_font(cx);
        let padding = self.factory.shared_padding(cx);
        let cursor_animation = self.factory.shared_cursor_animation(cx);
        let initial = self.factory.config.read(cx).config().clone();
        let palette = match self.tabs.get(tab_id) {
            Some(tab) => self.tab_palette(&tab.saved, cx),
            None => return false,
        };
        let palette = self.factory.view_palette(&palette, cx);
        let is_active = self.tabs.active_id() == tab_id;
        let is_visible = self.visible_ids().contains(&tab_id);
        let session_nonce = attachment.session_nonce();
        let ssh = matches!(kind, GenerationKind::Ssh);
        let serial = matches!(kind, GenerationKind::Serial);
        let paste_controller = cx.new(|cx| {
            PasteController::new(
                cx,
                self.ui.locale.clone(),
                self.ui.theme,
                &initial,
                Rc::clone(&binding),
                session_nonce,
            )
        });
        let keymap_route = Rc::clone(&self.factory.keymap);
        let gate = view_gate(&paste_controller, &binding, session_nonce);
        let services = self.factory.sessions.services();
        let model = attachment.model();
        let title = attachment.title();
        let Some(tab) = self.tabs.get_mut(tab_id) else {
            return false;
        };
        let context_menu = tab.context_menu.clone();
        let config = TerminalViewConfig {
            font,
            palette,
            padding,
            cursor_animation,
            input: Some(Rc::new(attachment.input())),
            resize: Some(Rc::new(attachment.resizer())),
            keyboard: self.factory.keyboard,
            keymap: Some(Rc::new(move |event| route_keymap(&keymap_route, event))),
            paste_gate: Some(gate),
            copy_on_select: initial.copy_on_select,
            right_click_paste: initial.right_click_paste,
            context_menu: context_menu.as_ref().map(|menu| view_handler(menu.clone())),
            link_open: Some(super::super::session::link_open::view_handler(
                &self.factory.link_opener,
            )),
            link_open_hint: Some(super::super::session::link_open::hint(
                self.ui.locale.read(cx),
            )),
            ..TerminalViewConfig::default()
        };
        let view = cx.new(|cx| TerminalView::new(cx, model, config));
        tab.view = view.clone();
        tab.paste_controller = Some(paste_controller);
        tab.title = Arc::clone(&title);
        tab.binding = Some(Rc::clone(&binding));
        if let Some(menu) = &tab.context_menu {
            menu.update(cx, |menu, _| menu.set_ssh(ssh));
        }
        super::super::notifications::attach_tab_notifications(&binding, cx);
        if let Some(previous) = tab.agent_resume_controller.take() {
            previous.dispose();
        }
        tab.agent_resume_controller = attach_agent(
            cx,
            &self.factory.config,
            Arc::clone(&self.factory.agent_resume_registry),
            tab_id,
            &binding,
            tab,
            kind,
        );
        tab.password_prompt =
            crate::app::window::connections::password_prompt::attach_password_prompt(
                crate::app::window::connections::password_prompt::AttachOptions {
                    tab: tab_id,
                    binding: &binding,
                    connection: None,
                    session_nonce,
                    config: &initial,
                },
                services,
                cx,
            );
        // The previous generation's observer goes with its session, so the
        // predicted echo follows the attachment rather than the tab.
        tab.predictive_echo = super::super::session::predictive_echo::attach_predictive_echo(
            tab_id, &binding, ssh, &initial, cx,
        );
        spawn_output_wake(tab_id, attachment.subscribe(), title, cx);
        let serial_bar = tab.serial_bar.clone();
        // The monitor follows the new generation only: the connection it
        // sampled ended with the previous one.
        if ssh {
            self.rebind_server_monitor(tab_id, session_nonce, cx);
        }
        // The levels and the repeat timer a serial bar held belong to the
        // generation that ended, so the bar moves onto the new one here.
        if serial && let Some(bar) = serial_bar {
            bar.update(cx, |bar, cx| bar.on_reconnect(Rc::clone(&binding), cx));
        }
        // The tab is no longer touched below, so its borrow ends before the
        // new view takes the keyboard focus.
        if !is_visible {
            view.update(cx, |view, cx| view.set_visible(false, cx));
        } else if is_active
            && let Some(window) = window
            && !self.settings_open
            && !self.tunnel_page_is_open()
            && !self.remote_editor_in_front()
        {
            view.update(cx, |view, cx| view.activate(window, cx));
        }
        cx.notify();
        true
    }
}

/// Attaches the agent-resume controller the new generation needs.
fn attach_agent(
    cx: &mut Context<Prototype>,
    config: &gpui_kit::Entity<crate::config_state::ConfigState>,
    registry: Arc<tterm_core::agents::status::AgentTrackerRegistry>,
    tab_id: usize,
    binding: &Rc<TabBinding>,
    tab: &mut super::super::WindowTab,
    kind: GenerationKind,
) -> Option<Controller> {
    let session = binding.session()?;
    let (is_ssh, local_shell, local_custom_path) = match kind {
        GenerationKind::Ssh => (true, None, None),
        // A serial port carries no shell, so there is no agent to resume.
        GenerationKind::Serial | GenerationKind::Network => return None,
        GenerationKind::Local { shell, custom_path } => (false, shell, custom_path),
    };
    Controller::attach(
        cx.weak_entity(),
        AttachOptions {
            tab: tab_id,
            binding: Rc::clone(binding),
            session,
            restored: tab.agent_resume.clone(),
            may_resume: tab.may_resume_agent,
            is_ssh,
            local_shell,
            local_custom_path,
            config: config.clone(),
            registry,
        },
        cx,
    )
}

/// Repaints a pane, and reconciles its predicted echo, for as long as the new
/// generation reports output.
///
/// This is the one wake loop both a fresh tab and a replaced generation use,
/// so the two cannot drift apart. The task owns the wake subscription, so it
/// stops with the session and never keeps a closed tab's view alive.
pub(in crate::app::window) fn spawn_output_wake(
    tab_id: usize,
    mut wake: RefreshWatch,
    title: Arc<Mutex<Option<String>>>,
    cx: &mut Context<Prototype>,
) {
    cx.spawn(async move |prototype, cx| {
        while wake.changed().await {
            let redraw = wake.acknowledge();
            let updated = prototype.update(cx, |prototype, cx| {
                if let Some(tab) = prototype.tabs.get(tab_id) {
                    // A queued frame resolves the whole split tree once. Only
                    // immediate updates need to walk it on this wake.
                    let immediate = redraw && !prototype.output_frames.defer(tab.view.entity_id());
                    #[cfg(windows)]
                    if redraw && !immediate {
                        prototype
                            .output_frames
                            .late_paint
                            .on_output(cx, |cx| tab.view.read(cx).is_visible());
                    }
                    let prompt = tab.password_prompt.has_prompt();
                    if redraw
                        && !immediate
                        && !prompt
                        && !tab.predictive_echo.observes_output()
                        && let Some(deadline) = prototype.output_frames.wake_deadline()
                    {
                        wake.queued_until(deadline);
                    }
                    if (immediate || prompt) && prototype.visible_ids().contains(&tab_id) {
                        if immediate {
                            tab.view.update(cx, |view, cx| view.notify_output(cx));
                        }
                        // Password feedback moves the cursor. Keep the key
                        // overlay aligned even between paced output frames.
                        if prompt {
                            cx.notify();
                        }
                    }
                }
                // The echo a guess waits for arrives whether or not the pane
                // is in sight, so the prediction is checked for a hidden tab
                // too; a local tab and a tab with nothing waiting return at
                // once.
                prototype.observe_predictive_echo_output(tab_id, cx);
                if title.lock().is_ok_and(|title| title.is_some()) {
                    cx.notify();
                }
            });
            if updated.is_err() {
                break;
            }
        }
    })
    .detach();
}
