//! The broadcast manager's place in the window.
//!
//! The panel lists the window's session tabs, writes one command to every
//! chosen target, and reads the source tab's keys while a live broadcast runs.
//! This module owns the half the panel cannot know: which binding a tab id
//! names, how a session reports its connection, and the relay that turns a
//! keystroke into one guarded batch write.
//!
//! A keystroke reaches the window on the UI thread but inside a synchronous
//! `InputInterceptor`, so the relay only enqueues it there. A UI task drains the
//! queue into [`BroadcastManagerView::send_live_input`], which writes through
//! the serial queue. When the broadcast paused or stopped between the keystroke
//! and the drain, the relay writes the bytes to the source alone, so no key is
//! ever lost.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::{AnyElement, App, AppContext as _, Context, Entity, WeakEntity, Window};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tterm_core::config::AppConfig;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::keymap::config::{get_shortcut_label, resolve_effective_keymap};
use tterm_core::services::AppServices;
use tterm_ui::tokens::theme::Theme;

use crate::app::binding::TabBinding;
use crate::app::binding::scoped::ConnectionState;
use crate::app::injection::{InjectionPayload, InjectionScope, InputInterceptor};
use crate::app::window::Prototype;
use crate::broadcast::store::{
    BroadcastBatchWriter, BroadcastConnectionState, BroadcastSource, BroadcastTabInfo,
    LiveBroadcastState,
};
use crate::broadcast::{
    ActivateTabHook, BroadcastHooks, BroadcastManagerView, CloseHook, LiveStateHook, ReconnectHook,
    ToastHook,
};
use crate::config_state::ConfigState;
use crate::locale::Locale;

/// The broadcast panel, its trigger and the live relay the window installs.
pub(in crate::app::window) struct BroadcastUi {
    /// The title-bar trigger, the floating panel and the source banner.
    pub(in crate::app::window) manager: Entity<BroadcastManagerView>,
    /// The interceptor state and the live-input queue.
    glue: Rc<BroadcastGlue>,
    /// The tab snapshot the panel was last given.
    synced: RefCell<Option<Snapshot>>,
}

/// The tab snapshot a panel update carries.
#[derive(PartialEq)]
struct Snapshot {
    tabs: Vec<BroadcastTabInfo>,
    active: Option<String>,
}

/// One keystroke waiting for the UI thread to write it to the targets.
struct LiveInput {
    source_tab_id: String,
    bytes: Vec<u8>,
}

/// What the live-state hook and the relay share.
struct BroadcastGlue {
    /// The keystrokes the UI task drains, in order.
    live_input: UnboundedSender<LiveInput>,
    /// Every tab binding, so the hook can reach a session from a weak context.
    bindings: RefCell<Vec<Rc<TabBinding>>>,
    /// The interceptor currently installed on the source tab.
    installed: RefCell<Option<InstalledInterceptor>>,
}

/// The interceptor one live broadcast installed.
struct InstalledInterceptor {
    tab_id: String,
    /// The interceptor reads this before it takes a keystroke over.
    active: Arc<AtomicBool>,
}

impl BroadcastGlue {
    fn new(live_input: UnboundedSender<LiveInput>) -> Self {
        Self {
            live_input,
            bindings: RefCell::new(Vec::new()),
            installed: RefCell::new(None),
        }
    }

    /// Replaces the bindings a hook may install an interceptor on.
    fn set_bindings(&self, bindings: Vec<Rc<TabBinding>>) {
        *self.bindings.borrow_mut() = bindings;
    }

    /// The binding whose session has `tab_id`.
    fn binding(&self, tab_id: &str) -> Option<Rc<TabBinding>> {
        self.bindings
            .borrow()
            .iter()
            .find(|binding| binding.tab_id() == tab_id)
            .cloned()
    }

    /// Clears the previous interceptor and installs one for a live broadcast.
    ///
    /// The clear happens for every state, so pausing or stopping lets the
    /// source session write its own input again. The installed flag is cleared
    /// before the interceptor is removed, so a clone already taken by an input
    /// path reports `false` instead of forwarding one last keystroke.
    fn apply_live_state(&self, source: Option<BroadcastSource>, state: LiveBroadcastState) {
        if let Some(installed) = self.installed.borrow_mut().take() {
            installed.active.store(false, Ordering::Release);
            if let Some(binding) = self.binding(&installed.tab_id) {
                let _ = binding.clear_input_interceptor();
            }
        }
        let (Some(source), LiveBroadcastState::Active) = (source, state) else {
            return;
        };
        let Some(binding) = self.binding(&source.tab_id) else {
            return;
        };
        let active = Arc::new(AtomicBool::new(true));
        let interceptor = live_interceptor(
            self.live_input.clone(),
            Arc::clone(&active),
            source.tab_id.clone(),
        );
        if binding.set_input_interceptor(interceptor).is_ok() {
            *self.installed.borrow_mut() = Some(InstalledInterceptor {
                tab_id: source.tab_id,
                active,
            });
        }
    }
}

/// Builds the interceptor that enqueues a keystroke for the live broadcast.
fn live_interceptor(
    live_input: UnboundedSender<LiveInput>,
    active: Arc<AtomicBool>,
    source_tab_id: String,
) -> InputInterceptor {
    Arc::new(move |bytes| {
        if !active.load(Ordering::Acquire) || bytes.is_empty() {
            return false;
        }
        live_input
            .send(LiveInput {
                source_tab_id: source_tab_id.clone(),
                bytes: bytes.to_vec(),
            })
            .is_ok()
    })
}

/// Builds the broadcast panel and the relay behind its live mode.
pub(in crate::app::window) fn new_surfaces(
    services: Arc<AppServices>,
    locale: Entity<Locale>,
    theme: Theme,
    config: &Entity<ConfigState>,
    cx: &mut Context<Prototype>,
) -> BroadcastUi {
    let (sender, receiver) = unbounded_channel();
    let glue = Rc::new(BroadcastGlue::new(sender));
    let hooks = hooks_for(Arc::clone(&services), Rc::clone(&glue), cx);
    let shortcut = shortcut_label(config.read(cx).config());
    let manager = cx.new(|cx| {
        let mut manager = BroadcastManagerView::new(locale, theme, hooks, cx);
        manager.set_shortcut_label(shortcut, cx);
        manager
    });
    forward_live_input(manager.clone(), receiver, cx);
    BroadcastUi {
        manager,
        glue,
        synced: RefCell::new(None),
    }
}

/// The window's answers to the panel's buttons.
fn hooks_for(
    services: Arc<AppServices>,
    glue: Rc<BroadcastGlue>,
    cx: &mut Context<Prototype>,
) -> BroadcastHooks {
    let workspace = cx.weak_entity();
    let live_hook: LiveStateHook = {
        let glue = Rc::clone(&glue);
        Rc::new(move |source, state, _cx| glue.apply_live_state(source, state))
    };
    let activating = workspace.clone();
    let on_activate_tab: ActivateTabHook = Rc::new(move |tab_id, window, cx| {
        let _ = activating.update(cx, |prototype, cx| {
            prototype.activate_tab_named(&tab_id, window, cx);
        });
    });
    let reconnecting = workspace.clone();
    let on_reconnect_targets: ReconnectHook = Rc::new(move |tab_ids, _window, cx| {
        let _ = reconnecting.update(cx, |prototype, cx| {
            prototype.reconnect_named_tabs(&tab_ids, cx);
        });
    });
    let toasting = workspace.clone();
    let on_toast: ToastHook = Rc::new(move |variant, title, description, cx| {
        let _ = toasting.update(cx, |prototype, cx| {
            prototype.push_toast(variant, title, description, cx);
        });
    });
    let on_close: CloseHook = Rc::new(move |window, cx| {
        defer_focus(workspace.clone(), window, cx);
    });
    BroadcastHooks {
        write_batch: BroadcastBatchWriter::from_services(services),
        on_live_state_changed: Some(live_hook),
        on_activate_tab: Some(on_activate_tab),
        on_reconnect_targets: Some(on_reconnect_targets),
        on_toast: Some(on_toast),
        on_close: Some(on_close),
    }
}

/// Focuses the active terminal after the panel closes.
fn defer_focus(workspace: WeakEntity<Prototype>, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        let _ = workspace.update(cx, |prototype, cx| {
            prototype.focus_active_pane(window, cx);
        });
    });
}

/// Drains the relayed keystrokes on the UI thread, in the order they were typed.
fn forward_live_input(
    manager: Entity<BroadcastManagerView>,
    mut receiver: UnboundedReceiver<LiveInput>,
    cx: &mut Context<Prototype>,
) {
    let workspace = cx.weak_entity();
    cx.spawn(async move |_, cx| {
        while let Some(input) = receiver.recv().await {
            let LiveInput {
                source_tab_id,
                bytes,
            } = input;
            let accepted = manager.update(cx, |manager, cx| {
                manager.send_live_input(&source_tab_id, bytes.clone(), cx)
            });
            if accepted {
                continue;
            }
            // The broadcast stopped between the keystroke and this drain, so
            // the source still owns the bytes the interceptor took over.
            let _ = workspace.update(cx, |prototype, cx| {
                prototype.write_local_input(&source_tab_id, &bytes, cx);
            });
        }
    })
    .detach();
}

impl BroadcastUi {
    /// Keeps the bindings current and tells the panel about changed tabs.
    ///
    /// The shortcut is set on every call, because the setter ignores an
    /// unchanged value, while `sync_tabs` repaints and is called only when the
    /// snapshot actually changed.
    fn apply(
        &self,
        bindings: Vec<Rc<TabBinding>>,
        tabs: Vec<BroadcastTabInfo>,
        active: Option<String>,
        shortcut: Option<String>,
        cx: &mut Context<Prototype>,
    ) {
        self.glue.set_bindings(bindings);
        self.manager
            .update(cx, |manager, cx| manager.set_shortcut_label(shortcut, cx));
        let snapshot = Snapshot {
            tabs: tabs.clone(),
            active: active.clone(),
        };
        if self.synced.borrow().as_ref() == Some(&snapshot) {
            return;
        }
        *self.synced.borrow_mut() = Some(snapshot);
        self.manager
            .update(cx, |manager, cx| manager.sync_tabs(tabs, active, cx));
    }
}

impl Prototype {
    /// The title-bar broadcast trigger.
    pub(in crate::app::window) fn broadcast_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.trigger(cx))
    }

    /// The broadcast panel and its confirmations, while it is open.
    pub(in crate::app::window) fn broadcast_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.overlay(window, cx))
    }

    /// The banner above `tab_id`'s pane while it is the live source.
    pub(in crate::app::window) fn broadcast_source_controls(
        &self,
        tab_id: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let binding = self.tabs.get(tab_id)?.binding.as_ref()?;
        let tab_id = binding.tab_id().to_owned();
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.source_controls_for(&tab_id, cx))
    }

    /// Opens the panel, or closes it when it is already on screen.
    pub(in crate::app::window) fn toggle_broadcast_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_broadcast_tabs(cx);
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.toggle_panel(window, cx));
        true
    }

    /// Escape closes the panel's confirmation first, then the panel.
    pub(in crate::app::window) fn dismiss_broadcast_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.dismiss_escape(window, cx))
    }

    /// Tells the panel which tabs the window shows and how they are connected.
    pub(in crate::app::window) fn sync_broadcast_tabs(&self, cx: &mut Context<Self>) {
        let visible = self.visible_ids();
        let mut bindings = Vec::new();
        let mut tabs = Vec::new();
        for (id, tab) in self.tabs.ordered() {
            let Some(binding) = tab.binding.as_ref() else {
                continue;
            };
            bindings.push(Rc::clone(binding));
            tabs.push(BroadcastTabInfo {
                tab_id: binding.tab_id().to_owned(),
                session_nonce: binding
                    .session()
                    .map_or(0, |session| session.session_nonce()),
                title: tab.display_title(self.ui.locale.read(cx)),
                is_ssh: binding.is_ssh(),
                is_visible: visible.contains(&id),
                connection_state: broadcast_connection_state(binding),
            });
        }
        let active = self
            .active_tab_binding()
            .map(|binding| binding.tab_id().to_owned());
        let shortcut = shortcut_label(self.factory.config.read(cx).config());
        self.ui
            .broadcast
            .apply(bindings, tabs, active, shortcut, cx);
    }

    /// Re-reads the chord the panel's trigger names.
    pub(in crate::app::window) fn refresh_broadcast_shortcut(&self, cx: &mut Context<Self>) {
        let shortcut = shortcut_label(self.factory.config.read(cx).config());
        self.ui
            .broadcast
            .manager
            .update(cx, |manager, cx| manager.set_shortcut_label(shortcut, cx));
    }

    /// Stops a live broadcast whose source shows a secret prompt.
    pub(in crate::app::window) fn stop_broadcast_for_secret_prompt(
        &mut self,
        tab_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.ui.broadcast.manager.update(cx, |manager, cx| {
            manager.handle_sensitive_prompt(tab_id, cx);
        });
    }

    /// Writes bytes the live interceptor took over to the source alone.
    fn write_local_input(&mut self, tab_id: &str, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(binding) = self.tab_binding(tab_id) {
            let _ =
                binding.inject_input(InjectionPayload::RawBytes(bytes), InjectionScope::LocalOnly);
        }
        cx.notify();
    }

    /// Brings the tab whose session has `tab_id` to the front.
    fn activate_tab_named(&mut self, tab_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.tab_index_for(tab_id) {
            self.select_tab(id, window, cx);
            self.focus_active_pane(window, cx);
        }
    }

    /// Starts a fresh session generation for each named tab.
    fn reconnect_named_tabs(&mut self, tab_ids: &[String], cx: &mut Context<Self>) {
        for tab_id in tab_ids {
            if let Some(id) = self.tab_index_for(tab_id) {
                self.reconnect_tab(id, None, cx);
            }
        }
    }
}

/// The connection state the panel shows for one tab.
fn broadcast_connection_state(binding: &TabBinding) -> BroadcastConnectionState {
    let Some(session) = binding.session() else {
        return BroadcastConnectionState::Disconnected;
    };
    if !session.is_live() {
        return BroadcastConnectionState::Disconnected;
    }
    match binding.scoped_state().connection_state() {
        ConnectionState::Reconnecting => BroadcastConnectionState::Reconnecting,
        ConnectionState::Disconnected | ConnectionState::Error => {
            BroadcastConnectionState::Disconnected
        }
        // Only an SSH session reports progress, so a live local shell is
        // connected even though its scoped state never left `Connecting`.
        ConnectionState::Connecting if binding.is_ssh() => BroadcastConnectionState::Connecting,
        _ => BroadcastConnectionState::Connected,
    }
}

/// The chord that opens the panel, as the trigger's tooltip shows it.
fn shortcut_label(config: &AppConfig) -> Option<String> {
    let bindings = tterm_core::keymap::config::KeymapConfig {
        bindings: config.keymap.bindings.clone(),
    };
    let effective = resolve_effective_keymap(&bindings, cfg!(target_os = "macos"));
    get_shortcut_label(
        &effective,
        KeymapActionId::BroadcastTogglePanel,
        cfg!(target_os = "macos"),
    )
}
