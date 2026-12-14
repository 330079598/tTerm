//! Native workspace actions share one focus transition for the mouse and keymap.

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, MouseButton, MouseDownEvent, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::keymap::actions::KeymapActionId;
use tterm_core::workspace::local_shells::default_shell::default_shell_choice;
use tterm_core::workspace::local_shells::types::ShellConfig;
use tterm_ui::tokens::gpui::hsla;

use super::keyboard::tab_position;
use super::nudge::TabFlash;
use super::remote_editor_tabs::FrontTab;
use super::split_state::{Edge, FOCUS_ACTIONS};
use super::tab_card::{self, SessionCardSpec};
use super::tab_context_menu::TabMenuTarget;
use super::{CommandSpec, KeymapRouter, Prototype, TabLaunch, WindowTab};
use crate::app_window::chrome::shell::ISLAND_MARGIN;
use crate::terminal_demo::binding::TabBinding;

pub(super) fn register_actions(router: &KeymapRouter) {
    use KeymapActionId::{
        BroadcastTogglePanel, CommandLibraryOpen, EditorSave, SettingsOpen, TabsCloseActive,
        TabsDuplicateActive, TabsNext, TabsPrev, TabsRenameActive, TabsReopenClosed,
        TabsSwitchToNth, TerminalClear, TerminalCopyLastCommandOutput, TerminalFillSavedPassword,
        TerminalFind, TerminalNextCommand, TerminalPreviousCommand, TerminalReset,
        TerminalSaveSelection, TerminalToggleComposer, TerminalZoomIn, TerminalZoomOut,
        TerminalZoomReset, WorkspaceMovePaneToNewTab, WorkspaceNewTab, WorkspaceRestoreSingleGroup,
        WorkspaceSplitBelow, WorkspaceSplitRight, WorkspaceTogglePaneZoom, ZmodemReceiveFiles,
        ZmodemSendFiles,
    };
    for action in [
        WorkspaceNewTab,
        TabsNext,
        TabsPrev,
        TabsCloseActive,
        TabsRenameActive,
        TabsDuplicateActive,
        TabsReopenClosed,
        WorkspaceSplitRight,
        WorkspaceSplitBelow,
        WorkspaceRestoreSingleGroup,
        WorkspaceTogglePaneZoom,
        WorkspaceMovePaneToNewTab,
        SettingsOpen,
        EditorSave,
        TerminalFind,
        TerminalZoomIn,
        TerminalZoomOut,
        TerminalZoomReset,
        CommandLibraryOpen,
        BroadcastTogglePanel,
        TerminalToggleComposer,
        TerminalFillSavedPassword,
        TerminalClear,
        TerminalReset,
        TerminalSaveSelection,
        TerminalPreviousCommand,
        TerminalNextCommand,
        TerminalCopyLastCommandOutput,
        ZmodemSendFiles,
        ZmodemReceiveFiles,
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

impl WindowTab {
    pub(super) fn live_default_shell(&self) -> bool {
        self.default_shell
            && self
                .binding
                .as_ref()
                .and_then(|binding| binding.session())
                .is_some_and(|session| session.is_live())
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

    /// The binding of the tab whose session has `tab_id`.
    pub(super) fn tab_binding(&self, tab_id: &str) -> Option<Rc<TabBinding>> {
        self.tabs.ordered().find_map(|(_, tab)| {
            tab.binding
                .as_ref()
                .filter(|binding| binding.tab_id() == tab_id)
                .cloned()
        })
    }

    /// The position of the tab whose session has `tab_id`.
    pub(super) fn tab_index_for(&self, tab_id: &str) -> Option<usize> {
        self.tabs.ordered().find_map(|(id, tab)| {
            tab.binding
                .as_ref()
                .is_some_and(|binding| binding.tab_id() == tab_id)
                .then_some(id)
        })
    }

    /// Keeps the tab collection in the same order as the strip's cards.
    pub(super) fn sync_tab_order(&mut self) {
        self.tabs.reorder(&self.splits.tab_order());
    }

    pub(super) fn refresh_panes(
        &self,
        previous: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_search_in_other_panes(self.tabs.active_id(), window, cx);
        // A pane that keeps rendering in a split still loses the keyboard when
        // focus moves, so its preedit has to go before the new pane takes it.
        let active = self.tabs.active_id();
        let outgoing = previous
            .iter()
            .copied()
            .filter(|id| *id != active)
            .collect::<Vec<_>>();
        self.cancel_pane_composition(&outgoing, window, cx);
        let visible = self.visible_ids();
        for id in &previous {
            if !visible.contains(id)
                && let Some(tab) = self.tabs.get(*id)
            {
                tab.leave(window, cx);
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
        // Every pane change can move a monitor in or out of sight.
        self.sync_server_monitor_activity(cx);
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

    /// Hides any full-window page or editor and returns the workspace panes
    /// that were visible before the upcoming switch.
    ///
    /// Leaving a full-window page through this helper avoids waking, resizing
    /// and polling the previously active tab only to tear it back down when
    /// another tab is selected on the next line. The editor keeps its text and
    /// caret, but stops owning the keyboard and the content area.
    pub(super) fn leave_overlay_pages(&mut self, cx: &mut Context<Self>) -> Vec<usize> {
        let was_tunnel = self.hide_tunnel_page(cx);
        let was_settings = self.hide_settings_page();
        self.deactivate_remote_editor(cx);
        if was_tunnel || was_settings {
            Vec::new()
        } else {
            self.visible_ids()
        }
    }

    pub(super) fn select_tab(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.get(id).is_none() {
            return;
        }
        self.clear_tab_flash();
        // Leaving the overlay pages also deactivates the editor, keeping its
        // text and caret for the next visit.
        let previous = self.leave_overlay_pages(cx);
        let changed = self.tabs.select(id);
        self.splits.focus(id);
        self.refresh_panes(previous, window, cx);
        self.clear_selected_tab_notifications(cx);
        if changed {
            self.mark_workspace_dirty(cx);
        }
    }

    /// Moves through the session cards and the singleton page tabs, wrapping
    /// at either end. Returns whether it found another tab to activate.
    pub(super) fn navigate_tab(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cards = self.splits.card_active_ids();
        let editors = self.remote_editors.ids().collect::<Vec<_>>();
        let tunnel_open = self.tunnel_tab_is_open();
        let settings_open = self.settings_tab_is_open();
        let tunnel_index = cards.len() + editors.len();
        let settings_index = tunnel_index + usize::from(tunnel_open);
        let tab_count =
            cards.len() + editors.len() + usize::from(tunnel_open) + usize::from(settings_open);
        if tab_count <= 1 {
            return false;
        }
        let current = if self.settings_is_open() {
            settings_index
        } else if self.tunnel_page_is_open() {
            tunnel_index
        } else if let Some(id) = self.remote_editors.active_id() {
            cards.len() + editors.iter().position(|editor| *editor == id).unwrap_or(0)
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
        } else if next < cards.len() + editors.len() {
            self.select_remote_editor(editors[next - cards.len()], window, cx);
        } else if tunnel_open && next == tunnel_index {
            self.open_tunnel_page(window, cx);
        } else if settings_open {
            self.open_settings(window, cx);
        }
        true
    }

    pub(super) fn select_tab_at_position(
        &mut self,
        position: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cards = self.splits.card_active_ids();
        let editors = self.remote_editors.ids().collect::<Vec<_>>();
        let tunnel_open = self.tunnel_tab_is_open();
        let settings_open = self.settings_tab_is_open();
        let page_open = self.tunnel_page_is_open() || self.settings_is_open();
        let session_in_front = match self.front_tab() {
            FrontTab::Session(id) => Some(id),
            _ => None,
        };
        let position = if position == 9 {
            cards.len() + editors.len() + usize::from(tunnel_open) + usize::from(settings_open)
        } else {
            position
        };
        let Some(index) = position.checked_sub(1) else {
            return false;
        };
        if let Some(id) = cards.get(index) {
            if session_in_front == Some(*id) && !page_open {
                return false;
            }
            self.select_tab(*id, window, cx);
            return true;
        }
        let editor_offset = index.checked_sub(cards.len());
        if let Some(id) = editor_offset
            .and_then(|offset| editors.get(offset))
            .copied()
        {
            if self.remote_editors.active_id() == Some(id) && !page_open {
                return false;
            }
            self.select_remote_editor(id, window, cx);
            return true;
        }
        // Naming the page that is already active changes nothing, like naming
        // the active session card, so the caller flashes it instead of
        // opening or refreshing the page again.
        if tunnel_open && index == cards.len() + editors.len() {
            if self.tunnel_page_is_open() {
                return false;
            }
            self.open_tunnel_page(window, cx);
            return true;
        }
        if settings_open && index == cards.len() + editors.len() + usize::from(tunnel_open) {
            if self.settings_is_open() {
                return false;
            }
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

    pub(super) fn split_shell(&mut self, edge: Edge, window: &mut Window, cx: &mut Context<Self>) {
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
        self.refresh_local_titles(cx);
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

    pub(super) fn restore_single_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.visible_ids();
        if self.splits.ungroup(self.tabs.active_id()) {
            self.sync_tab_order();
            self.refresh_panes(previous, window, cx);
            self.mark_workspace_dirty(cx);
        } else {
            self.nudge_active_tab(cx);
        }
    }

    pub(super) fn toggle_pane_zoom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.clear_tab_flash();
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
                self.tabs.active().leave(window, cx);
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
        if let Some(closed) = self.tabs.close(id) {
            // The command a closed tab ran is no tab's business any more, and
            // the tabs left may no longer need setting apart.
            self.forget_tab_title_state(closed.saved().id.as_str());
            self.refresh_local_titles(cx);
            // The monitor owns a pooled SSH session and two tasks; a closed
            // tab must not leave either behind.
            self.shutdown_server_monitor(&closed, cx);
            if let Some(binding) = closed.binding {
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
            .pr(px(4.))
            // The title bar reserves the macOS traffic lights while windowed,
            // so the strip pads to the island margin only elsewhere.
            .pl(px(
                if cfg!(target_os = "macos") && !window.is_fullscreen() {
                    0.
                } else if self.uses_islands(cx) {
                    ISLAND_MARGIN
                } else {
                    0.
                },
            ))
            .py(px(3.))
            .text_sm()
            .text_color(hsla(colors.foreground, 1.));
        let config = self.factory.config.read(cx).config();
        let width = (config.tab_width_mode == "standard").then_some(config.tab_standard_width);
        let locale = self.ui.locale.read(cx);
        let new = locale.text(keys::TAB_NEW).unwrap_or_else(|_| "+".into());
        let close = locale.text(keys::TAB_CLOSE).unwrap_or_else(|_| "×".into());
        let cards = self.splits.card_active_ids();
        let closable = self.tabs.len() > 1;
        let pages_open = self.tunnel_page_is_open() || self.settings_is_open();
        // An editor in front replaces the session panes, so no session card is
        // the one the content area shows even though its session stays active.
        let editor_front = self.remote_editor_in_front();
        let session_inactive = pages_open || editor_front;
        for (position, id) in cards.iter().copied().enumerate() {
            let shift = placement
                .as_ref()
                .map_or(0., |layout| layout.displacement(position));
            let offset = self.drag_layout.motion.offset(id, shift, now);
            let hidden = self
                .drag_layout
                .gesture
                .get()
                .is_some_and(|(dragged, _)| dragged == id);
            let spec = SessionCardSpec {
                id,
                position,
                width,
                closable,
                page_open: session_inactive,
                close_label: close.clone(),
                offset,
                hidden,
            };
            // Only the card a shortcut named paints the flash, so it takes
            // the element and every other card gets none.
            let card_flash = if !session_inactive && self.tabs.active_id() == id {
                flash
                    .as_mut()
                    .and_then(|flash| flash.take_for(FrontTab::Session(id)))
            } else {
                None
            };
            if let Some(card) = self.session_tab_card(spec, card_flash, cx) {
                strip = strip.child(card);
            }
        }
        // The editor cards follow every session card, before the page tabs.
        strip = self.remote_editor_cards(strip, cards.len(), width, &mut flash, cx);
        self.finish_strip(strip, &cards, width, &mut flash, new, cx)
    }

    /// Builds one session card, or nothing when its tab is already gone.
    fn session_tab_card(
        &self,
        spec: SessionCardSpec,
        flash: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let SessionCardSpec {
            id,
            position,
            width,
            closable,
            page_open,
            close_label,
            offset,
            hidden,
        } = spec;
        let tab = self.tabs.get(id)?;
        let colors = self.ui.theme.colors;
        let label = self.card_label(tab, cx);
        let number = position + 1;
        let active = !page_open && self.tabs.active_id() == id;
        let group = format!("session-tab-{id}");
        let number_selector = format!("tab-card-number-{number}-{id}");
        let title_selector = format!("tab-card-title-{id}-{label}");
        let pane_ids = self.splits.card_panes(id);
        let pane_count = pane_ids.len();
        let zoomed = self
            .splits
            .group_for(id)
            .is_some_and(|group| group.zoomed_tab_id.is_some());
        let pane_count_label =
            tab_card::pane_count_aria_label(self.ui.locale.read(cx), pane_count, zoomed);
        let theme = self.ui.theme;
        let icon_color = hsla(colors.foreground, if active { 1. } else { 0.8 });
        let mark = self.render_tab_mark(id, &pane_ids, cx);
        // React marks a tab out of sight that waits at a password prompt, so
        // the key is not the only thing that has to be noticed.
        let password_waiting = !active && self.password_prompt_waiting(&pane_ids);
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
            .when(password_waiting, |item| {
                item.bg(hsla(colors.primary, 0.22))
                    .border_color(hsla(colors.primary, 0.55))
            })
            .when(!active, |item| {
                item.hover(|style| style.bg(hsla(colors.tab_hover, 1.)))
            })
            .when_some(width, |item, width| {
                let width = px(f32::from(width));
                item.w(width).min_w(width).max_w(width)
            })
            .when(active, |item| {
                item.children(flash).child(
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
            .when_some(
                self.render_tab_icon(id, &pane_ids, icon_color, 13., cx),
                |item, icon| item.child(icon),
            )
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
            .when(pane_count > 1, move |item| {
                item.child(tab_card::pane_count_badge(
                    id,
                    pane_count,
                    zoomed,
                    pane_count_label,
                    theme,
                ))
            })
            .when_some(
                self.render_tab_log_indicator(id, &pane_ids, cx),
                |item, indicator| item.child(indicator),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate_front_tab(FrontTab::Session(id), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_tab_context_menu(
                        TabMenuTarget::Session(id),
                        (event.position.x.as_f32(), event.position.y.as_f32()),
                        window,
                        cx,
                    );
                }),
            );
        if let Some(tooltip) = self.card_tooltip(id, &pane_ids, cx) {
            item = item.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
        }
        // A card that is the only one still draws its close button, which the
        // close guard turns into giving up its pointed pane; only the drag
        // reordering needs other cards to move against.
        if closable {
            item = super::drag::reorderable(item, id, label, self.ui.theme, &self.drag_layout, cx);
        }
        let mark_present = mark.is_some();
        let end = tab_card::tab_end_slot(
            group.clone(),
            mark,
            self.close_button(id, active && !mark_present, group, close_label, cx),
        );
        item = item.child(end);
        Some(
            div()
                .flex()
                .flex_shrink_0()
                .child(item.left(px(offset)).when(hidden, |item| item.opacity(0.))),
        )
    }

    fn finish_strip(
        &mut self,
        mut strip: Div,
        cards: &[usize],
        width: Option<u16>,
        flash: &mut Option<TabFlash>,
        new: String,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.ui.theme.colors;
        // The page tabs stay in the strip while a session card is active.
        let tunnel_open = self.tunnel_tab_is_open();
        let editor_count = self.remote_editors.ids().count();
        let tunnel_number = cards.len() + editor_count + 1;
        let settings_number = cards.len() + editor_count + usize::from(tunnel_open) + 1;
        if tunnel_open {
            let page_flash = flash
                .as_mut()
                .and_then(|flash| flash.take_for(FrontTab::Tunnels));
            let tab = self.tunnel_page_tab(tunnel_number, width, page_flash, cx);
            strip = strip.child(tab);
        }
        if self.settings_tab_is_open() {
            let page_flash = flash
                .as_mut()
                .and_then(|flash| flash.take_for(FrontTab::Settings));
            let tab = self.settings_page_tab(settings_number, width, page_flash, cx);
            strip = strip.child(tab);
        }
        let focus_index = self.strip_focus_index(cards);
        let viewport = self.overflow.wrap(
            super::drag::drop_target(strip, cx),
            self.strip_active_key(),
            focus_index,
            self.ui.theme,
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
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(2.))
                    .px(px(4.))
                    // React keeps the plus and the saved-connections entry in
                    // one `.tab-add-button`; the selector stays on the plus
                    // alone so the launcher tests keep clicking the button.
                    .child(
                        div()
                            .debug_selector(|| "new-shell-menu".into())
                            .child(self.shell_launcher(new, cx)),
                    )
                    .child(self.saved_connections_button(cx))
                    // The title bar keeps these next to the tabs and before
                    // the drag space, as `TitleBarTabs.tsx` does.
                    .child(self.command_library_button(cx))
                    .children(self.transfer_trigger(cx))
                    .child(self.broadcast_trigger(cx)),
            )
    }

    fn close_button(
        &self,
        id: usize,
        active: bool,
        group: String,
        label: String,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        tab_card::session_tab_close_button(id, active, group, label, self.ui.theme).on_click(
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.close_card(id, window, cx);
            }),
        )
    }
}
