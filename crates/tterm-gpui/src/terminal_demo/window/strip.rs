//! Native workspace actions share one focus transition for the mouse and keymap.

use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, KeyDownEvent, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::local_shells::default_shell::default_shell_choice;
use tterm_core::workspace::local_shells::types::ShellConfig;
use tterm_core::workspace::tab_attention::TabAttentionLevel;
use tterm_ui::components::icons::{SQUARE_TERMINAL, icon};
use tterm_ui::tokens::gpui::hsla;

use super::split_state::{Edge, FOCUS_ACTIONS};
use super::{
    CommandSpec, KeymapRouter, Prototype, TabLaunch, TitleUpdate, WindowTab, classify_title_update,
};

pub(super) fn register_actions(router: &KeymapRouter) {
    use KeymapActionId::{
        SettingsOpen, TabsCloseActive, TabsNext, TabsPrev, TabsSwitchToNth, TerminalFind,
        WorkspaceNewTab, WorkspaceRestoreSingleGroup, WorkspaceSplitBelow, WorkspaceSplitRight,
        WorkspaceTogglePaneZoom,
    };
    for action in [
        WorkspaceNewTab,
        TabsNext,
        TabsPrev,
        TabsCloseActive,
        WorkspaceSplitRight,
        WorkspaceSplitBelow,
        WorkspaceRestoreSingleGroup,
        WorkspaceTogglePaneZoom,
        SettingsOpen,
        TerminalFind,
    ]
    .into_iter()
    .chain(FOCUS_ACTIONS)
    {
        router.register(action, Box::new(|_, _| true));
    }
    // A switch chord whose key names no number selects no tab, so the key
    // keeps going to the terminal instead of being swallowed.
    router.register(
        TabsSwitchToNth,
        Box::new(|_, chord| tab_position(&chord.key).is_some()),
    );
}

/// The 1-based tab position a switch-to-nth chord names, taken from the key
/// that matched its binding.
fn tab_position(key: &str) -> Option<usize> {
    key.parse().ok()
}

/// macOS delivers Cmd+Q to the window when no native menu owns it. Route the
/// chord through the shared quit policy instead of the close button's
/// `close_behavior`, so an explicit quit never minimizes to the tray or asks
/// the close preference again, but still runs the final save and exit guard.
fn is_system_quit(event: &KeyDownEvent) -> bool {
    cfg!(target_os = "macos")
        && event.keystroke.modifiers.platform
        && event.keystroke.key.eq_ignore_ascii_case("q")
}

impl WindowTab {
    pub(super) fn live_default_shell(&self) -> bool {
        self.default_shell
            && self
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .is_some_and(|session| session.is_live())
    }

    pub(super) fn leave(&self, cx: &mut Context<Prototype>) {
        self.view.update(cx, |view, cx| view.deactivate(cx));
        if let Some(binding) = &self.binding {
            binding.leave();
        }
    }

    fn enter(&self, window: &mut Window, cx: &mut Context<Prototype>) {
        if let Some(binding) = &self.binding {
            binding.enter();
        }
        self.view.update(cx, |view, cx| view.activate(window, cx));
        cx.notify();
    }
}

impl Prototype {
    pub(super) fn visible_ids(&self) -> Vec<usize> {
        self.splits.visible_ids(self.tabs.active_id())
    }

    /// Keeps the tab collection in the same order as the strip's cards.
    fn sync_tab_order(&mut self) {
        self.tabs.reorder(&self.splits.tab_order());
    }

    pub(super) fn refresh_panes(
        &self,
        previous: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_search_in_other_panes(self.tabs.active_id(), window, cx);
        let visible = self.visible_ids();
        for id in &previous {
            if !visible.contains(id)
                && let Some(tab) = self.tabs.get(*id)
            {
                tab.leave(cx);
            }
        }
        for id in visible {
            if id != self.tabs.active_id()
                && !previous.contains(&id)
                && let Some(tab) = self.tabs.get(id)
            {
                if let Some(binding) = &tab.binding {
                    binding.enter();
                }
                tab.view.update(cx, |view, cx| view.set_visible(true, cx));
            }
        }
        self.tabs.active().enter(window, cx);
    }

    pub(super) fn focus_pane(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if id != self.tabs.active_id() && self.visible_ids().contains(&id) {
            self.select_tab(id, window, cx);
        }
    }

    pub(super) fn split_tab(
        &mut self,
        source: usize,
        target: usize,
        edge: super::split_state::Edge,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.visible_ids();
        if !previous.contains(&target)
            || self.tabs.get(source).is_none()
            || !self.splits.can_split(source, target)
            || !self.splits.split(source, target, edge)
        {
            return;
        }
        self.sync_tab_order();
        self.tabs.select(source);
        self.refresh_panes(previous, window, cx);
        self.mark_workspace_dirty(cx);
    }

    pub(super) fn select_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tunnel_page_is_open() {
            self.close_tunnel_page(window, cx);
        }
        if !self.deactivate_settings(window, cx) {
            return;
        }
        let previous = self.visible_ids();
        if self.tabs.get(id).is_none() {
            return;
        }
        let changed = self.tabs.select(id);
        self.splits.focus(id);
        self.refresh_panes(previous, window, cx);
        if changed {
            self.mark_workspace_dirty(cx);
        }
    }

    /// Moves through the session cards and the singleton page tabs, wrapping
    /// at either end. Returns whether it found another tab to activate.
    fn navigate_tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let cards = self.splits.card_active_ids();
        let tunnel_open = self.tunnel_page_is_open();
        let settings_open = self.settings_tab_is_open();
        let tunnel_index = cards.len();
        let settings_index = tunnel_index + usize::from(tunnel_open);
        let tab_count = cards.len() + usize::from(tunnel_open) + usize::from(settings_open);
        if tab_count <= 1 {
            return false;
        }
        let current = if self.settings_is_open() {
            settings_index
        } else if tunnel_open {
            tunnel_index
        } else {
            cards
                .iter()
                .position(|id| *id == self.tabs.active_id())
                .unwrap_or(0)
        };
        let next = if forward {
            (current + 1) % tab_count
        } else {
            (current + tab_count - 1) % tab_count
        };
        if next < cards.len() {
            self.select_tab(cards[next], window, cx);
        } else if tunnel_open && next == tunnel_index {
            self.open_tunnel_page(window, cx);
        } else if settings_open {
            self.open_settings(window, cx);
        }
        true
    }

    fn select_tab_at_position(
        &mut self,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cards = self.splits.card_active_ids();
        let tunnel_open = self.tunnel_page_is_open();
        let settings_open = self.settings_tab_is_open();
        let position = if position == 9 {
            cards.len() + usize::from(tunnel_open) + usize::from(settings_open)
        } else {
            position
        };
        let Some(index) = position.checked_sub(1) else {
            return false;
        };
        if let Some(id) = cards.get(index) {
            if *id == self.tabs.active_id() && !tunnel_open && !self.settings_is_open() {
                return false;
            }
            self.select_tab(*id, window, cx);
            return true;
        }
        if tunnel_open && index == cards.len() {
            self.open_tunnel_page(window, cx);
            return true;
        }
        if settings_open && index == cards.len() + usize::from(tunnel_open) {
            self.open_settings(window, cx);
            return true;
        }
        false
    }

    pub(super) fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choice =
            default_shell_choice(&ShellConfig::from(self.factory.config.read(cx).config()));
        self.open_shell_choice(choice, None, window, cx);
    }

    /// Moves a whole card and keeps the saved tab order in step with it.
    pub(super) fn move_card(
        &mut self,
        source: usize,
        target: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.splits.move_card(source, target) {
            return false;
        }
        self.sync_tab_order();
        self.mark_workspace_dirty(cx);
        true
    }

    fn split_shell(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
        let original = self.tabs.active_id();
        if !self.tabs.active().live_default_shell() || self.splits.is_split(original) {
            self.nudge_active_tab(cx);
            return;
        }
        let previous = self.visible_ids();
        let saved_id = self.next_saved_id();
        self.tabs.push(|id| {
            self.factory.open_launch(
                id,
                TabLaunch::command(saved_id, CommandSpec::Shell),
                &self.ui.locale,
                cx,
            )
        });
        let new = self.tabs.active_id();
        if new == original {
            return;
        }
        self.splits.open(new);
        if self.tabs.active().live_default_shell() && self.splits.split(new, original, edge) {
            self.sync_tab_order();
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.splits.close(new);
            self.release_tab(new, cx);
            self.tabs.select(original);
            self.nudge_active_tab(cx);
        }
    }

    fn restore_single_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.visible_ids();
        if self.splits.ungroup(self.tabs.active_id()) {
            self.sync_tab_order();
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.nudge_active_tab(cx);
        }
    }

    fn toggle_pane_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.visible_ids();
        if self.splits.toggle_zoom(self.tabs.active_id()) {
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.nudge_active_tab(cx);
        }
    }

    pub(super) fn close_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.neighbour(true).is_none() {
            return;
        }
        let page_open = self.settings_is_open() || self.tunnel_page_is_open();
        let previous = self.visible_ids();
        let was_active = id == self.tabs.active_id();
        let peer = self.splits.close(id);
        self.release_tab(id, cx);
        self.sync_tab_order();
        if was_active {
            if let Some(peer) = peer {
                self.tabs.select(peer);
                self.splits.focus(self.tabs.active_id());
            }
            if page_open {
                self.tabs.active().leave(cx);
                cx.notify();
            } else {
                self.refresh_panes(previous, window, cx);
            }
        } else {
            cx.notify();
        }
        self.mark_workspace_dirty(cx);
    }

    fn release_tab(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(closed) = self.tabs.close(id)
            && let Some(binding) = closed.binding
        {
            let tab_id = binding.tab_id().to_owned();
            if let Some(drawer) = self.ui.sftp_drawer.clone() {
                drawer.update(cx, |drawer, cx| drawer.remove_tab(&tab_id, cx));
            }
            self.ssh_prompts.clear_tab(&tab_id);
            if let Err(error) = self.factory.sessions.close_tab(&tab_id) {
                eprintln!("Failed to close terminal tab: {error}");
            }
        }
    }

    pub(super) fn workspace_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.background_modal_key(event, window, cx) {
            return;
        }
        if self.proxy_command_modal_key(event, window, cx) {
            return;
        }
        if self.tunnel_host_key_modal_key(event, window, cx) {
            return;
        }
        if self.host_key_modal_key(event, window, cx) {
            return;
        }
        if self.auth_modal_key(event, window, cx) {
            return;
        }
        if self.jump_info_modal_key(event, window, cx) {
            return;
        }
        if is_system_quit(event) {
            self.handle_quit_requested(cx);
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if matches!(self.picker, Some(super::picker::TabPicker::Launcher(_))) {
            return;
        }
        if self.tunnel_page_is_open() {
            if event.keystroke.key == "escape"
                || self.factory.keymap.dispatch(event) == Some(KeymapActionId::TabsCloseActive)
            {
                // A dialog owns Escape first: it closes the dialog, not the page.
                if !self.ui.tunnel_page.dismiss_dialog(window, cx) {
                    self.close_tunnel_page(window, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
            } else if let Some(action) = self.factory.keymap.dispatch(event) {
                match action {
                    KeymapActionId::SettingsOpen => self.open_settings(window, cx),
                    KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                        self.navigate_tab(action == KeymapActionId::TabsNext, window, cx);
                    }
                    KeymapActionId::WorkspaceNewTab => self.new_tab(window, cx),
                    KeymapActionId::TabsSwitchToNth => {
                        if let Some(position) = tab_position(&event.keystroke.key) {
                            self.select_tab_at_position(position, window, cx);
                        }
                    }
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.settings_open {
            if event.keystroke.key == "escape" {
                let cleared = self
                    .ui
                    .settings_page
                    .update(cx, |page, cx| page.clear_search(window, cx));
                if cleared || self.deactivate_settings(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            } else if let Some(action) = self.factory.keymap.dispatch(event) {
                match action {
                    KeymapActionId::TabsNext | KeymapActionId::TabsPrev => {
                        self.navigate_tab(action == KeymapActionId::TabsNext, window, cx);
                    }
                    KeymapActionId::TabsCloseActive => {
                        self.close_settings(window, cx);
                    }
                    KeymapActionId::TabsSwitchToNth => {
                        if let Some(position) = tab_position(&event.keystroke.key) {
                            self.select_tab_at_position(position, window, cx);
                        }
                    }
                    KeymapActionId::WorkspaceNewTab => self.new_tab(window, cx),
                    KeymapActionId::SettingsOpen => self.open_settings(window, cx),
                    // Finding belongs to a terminal pane; the settings page has
                    // its own search field, so leave that chord alone there.
                    KeymapActionId::TerminalFind => return,
                    _ => {}
                }
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        }
        if self.handle_sftp_key(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if !event.prefer_character_input
            && event.keystroke.key == "escape"
            && self.close_active_search(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" && cx.stop_active_drag(window) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if !self
            .tabs
            .active()
            .view
            .read(cx)
            .focus_handle()
            .is_focused(window)
        {
            return;
        }
        match self.factory.keymap.dispatch(event) {
            Some(KeymapActionId::WorkspaceTogglePaneZoom) => self.toggle_pane_zoom(window, cx),
            Some(KeymapActionId::WorkspaceNewTab) => self.new_tab(window, cx),
            Some(KeymapActionId::WorkspaceSplitRight) => self.split_shell(Edge::Right, window, cx),
            Some(KeymapActionId::WorkspaceSplitBelow) => self.split_shell(Edge::Bottom, window, cx),
            Some(KeymapActionId::WorkspaceRestoreSingleGroup) => {
                self.restore_single_group(window, cx)
            }
            Some(KeymapActionId::WorkspaceChooseLayout) => self.open_layout_templates(window, cx),
            Some(KeymapActionId::SettingsOpen) => self.open_settings(window, cx),
            Some(KeymapActionId::TerminalFind) => self.open_search(window, cx),
            Some(KeymapActionId::TabsCloseActive) => {
                self.close_tab(self.tabs.active_id(), window, cx)
            }
            Some(action @ (KeymapActionId::TabsNext | KeymapActionId::TabsPrev)) => {
                // A single card, or no card at all, leaves focus where it is;
                // the flash still shows the chord was received.
                if !self.navigate_tab(action == KeymapActionId::TabsNext, window, cx) {
                    self.nudge_active_tab(cx);
                }
            }
            Some(KeymapActionId::TabsSwitchToNth) => {
                let position = tab_position(&event.keystroke.key);
                // Naming the active tab, or no card at all, leaves focus where
                // it is; the flash still shows the chord was received.
                if !position
                    .is_some_and(|position| self.select_tab_at_position(position, window, cx))
                {
                    self.nudge_active_tab(cx);
                }
            }
            Some(action) if FOCUS_ACTIONS.contains(&action) => {
                let active = self.tabs.active_id();
                if let Some(id) = self.splits.focus_target(active, action) {
                    self.focus_pane(id, window, cx);
                } else {
                    self.nudge_active_tab(cx);
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn advance_drag(&mut self, window: &Window, cx: &Context<Self>) {
        if self.drag_layout.gesture.get().is_some() {
            if cx.has_active_drag() {
                super::drag::advance_scroll(&self.overflow.handle, window);
            } else {
                self.drag_layout.gesture.set(None);
                self.drag_layout.motion = Default::default();
            }
        }
    }

    pub(super) fn tab_strip(&mut self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.advance_drag(window, cx);
        let placement = self.placement(window);
        let now = std::time::Instant::now();
        let mut flash = self.tab_flash(window, now);
        let colors = self.ui.theme.colors;
        let mut strip = div()
            .flex()
            .items_center()
            .gap(px(4.))
            // React's .tab-list has 3px 4px padding; the tab bar itself is
            // already inset by the traffic lights.
            .px(px(4.))
            .py(px(3.))
            .text_sm()
            .text_color(hsla(colors.foreground, 1.));
        let config = self.factory.config.read(cx).config();
        let width = (config.tab_width_mode == "standard").then_some(config.tab_standard_width);
        let icons = config.tab_icons.enabled;
        let locale = self.ui.locale.read(cx);
        let new = locale.text(keys::TAB_NEW).unwrap_or_else(|_| "+".into());
        let close = locale.text(keys::TAB_CLOSE).unwrap_or_else(|_| "×".into());
        let cards = self.splits.card_active_ids();
        let closable = self.tabs.len() > 1;
        let page_open = self.tunnel_page_is_open() || self.settings_is_open();
        for (position, id) in cards.iter().copied().enumerate() {
            let Some(tab) = self.tabs.get(id) else {
                continue;
            };
            let pending = tab.title.lock().ok().and_then(|mut title| title.take());
            if let Some(update) = classify_title_update(pending) {
                *tab.program_title.borrow_mut() = match update {
                    TitleUpdate::Program(title) => Some(title),
                    TitleUpdate::Default => None,
                };
            }
            let label = tab.display_title(self.ui.locale.read(cx));
            let number = position + 1;
            let active = !page_open && self.tabs.active_id() == id;
            let group = format!("session-tab-{id}");
            let number_selector = format!("tab-card-number-{number}-{id}");
            let title_selector = format!("tab-card-title-{id}-{label}");
            let pane_count = self.splits.card_panes(id).len();
            let pane_count_selector = format!("tab-card-pane-count-{id}");
            let mut item = div()
                .id(("session-tab", id))
                .debug_selector(move || format!("session-tab-{id}"))
                .group(group.clone())
                .relative()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .pl(px(9.))
                .pr(px(7.))
                .rounded(px(5.))
                // React's .tab-item keeps a 1px transparent border, which is
                // what insets the active indicator by one more pixel.
                .border(px(1.))
                .border_color(gpui_kit::transparent_black())
                .min_w(px(96.))
                .max_w(px(220.))
                .text_color(hsla(colors.foreground, if active { 1. } else { 0.8 }))
                .cursor_pointer()
                .bg(hsla(
                    if active {
                        colors.tab_active
                    } else {
                        colors.tab_background
                    },
                    1.,
                ))
                .when(!active, |item| {
                    item.hover(|style| style.bg(hsla(colors.tab_hover, 1.)))
                })
                .when_some(width, |item, width| {
                    let width = px(f32::from(width));
                    item.w(width).min_w(width).max_w(width)
                })
                .when(active, |item| {
                    item.children(flash.take()).child(
                        div()
                            .absolute()
                            .top_0()
                            .left(px(5.))
                            .right(px(5.))
                            .h(px(2.5))
                            .bg(hsla(colors.tab_active_border, 1.)),
                    )
                })
                .child(
                    div()
                        .debug_selector(move || number_selector.clone())
                        .min_w(px(12.))
                        .text_size(px(11.))
                        .opacity(if active { 0.72 } else { 0.55 })
                        .child(number.to_string()),
                )
                .when(icons, |item| {
                    item.child(icon(
                        SQUARE_TERMINAL,
                        hsla(colors.foreground, if active { 1. } else { 0.8 }),
                        13.,
                    ))
                })
                .child(
                    div()
                        .debug_selector(move || title_selector.clone())
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(13.))
                        .when(active, |label| label.font_weight(FontWeight(500.)))
                        .child(label.clone()),
                )
                .when(pane_count > 1, |item| {
                    item.child(
                        div()
                            .debug_selector(move || pane_count_selector.clone())
                            .text_size(px(10.))
                            .opacity(0.7)
                            .child(pane_count.to_string()),
                    )
                })
                .when_some(self.attention_dot(tab), |item, dot| item.child(dot))
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx)));
            if closable {
                item =
                    super::drag::reorderable(item, id, label, self.ui.theme, &self.drag_layout, cx);
                item = item.child(self.close_button(id, active, group, close.clone(), cx));
            }
            let shift = placement
                .as_ref()
                .map_or(0., |layout| layout.displacement(position));
            let offset = self.drag_layout.motion.offset(id, shift, now);
            let hidden = self
                .drag_layout
                .gesture
                .get()
                .is_some_and(|(dragged, _)| dragged == id);
            strip = strip.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .child(item.left(px(offset)).when(hidden, |item| item.opacity(0.))),
            );
        }
        self.finish_strip(strip, &cards, new, cx)
    }

    fn finish_strip(
        &mut self,
        mut strip: Div,
        cards: &[usize],
        new: String,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        let tunnel_open = self.tunnel_page_is_open();
        if tunnel_open {
            strip = strip.child(self.tunnel_page_tab(cx));
        }
        if self.settings_tab_is_open() {
            strip = strip.child(self.settings_page_tab(cx));
        }
        let focus_index = if self.settings_is_open() {
            cards.len() + usize::from(tunnel_open)
        } else if tunnel_open {
            cards.len()
        } else {
            cards
                .iter()
                .position(|card| *card == self.tabs.active_id())
                .unwrap_or(0)
        };
        let viewport = self.overflow.wrap(
            super::drag::drop_target(strip, cx),
            self.tabs.active_id(),
            focus_index,
            &self.ui.locale,
            cx,
        );
        div()
            .flex()
            .min_w_0()
            .items_center()
            .text_color(hsla(colors.foreground, 1.))
            .child(viewport)
            .child(
                div()
                    .debug_selector(|| "new-shell-menu".into())
                    // React's .tab-add-button has 0 4px padding.
                    .pl(px(4.))
                    .child(self.shell_launcher(new, cx)),
            )
    }

    fn attention_dot(&self, tab: &WindowTab) -> Option<Div> {
        let binding = tab.binding.as_ref()?;
        if binding.attention() != Some(TabAttentionLevel::Bell) {
            return None;
        }
        let tab_id = binding.tab_id().to_string();
        Some(
            div()
                .debug_selector(move || format!("tab-attention-dot-{tab_id}"))
                .flex_none()
                .w(px(6.))
                .h(px(6.))
                .rounded_full()
                .bg(hsla(self.ui.theme.colors.warning, 1.)),
        )
    }

    fn close_button(
        &self,
        id: usize,
        active: bool,
        group: String,
        label: String,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = self.ui.theme.colors.muted;
        div()
            .id(("close-session-tab", id))
            .debug_selector(move || format!("close-session-tab-{id}"))
            .aria_label(label)
            .size(px(18.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.))
            .when(!active, |button| {
                button
                    .opacity(0.)
                    .group_hover(group, |style| style.opacity(1.))
            })
            .hover(move |style| style.bg(hsla(muted, 0.82)))
            .child("×")
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_tab(id, window, cx);
            }))
    }
}
