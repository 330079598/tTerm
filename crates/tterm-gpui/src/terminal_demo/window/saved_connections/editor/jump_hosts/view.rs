//! The jump-host cards, source chips and manual credential fields.
//!
//! The controls are built from the row state in [`state`] and route every
//! change back to the picker that owns the open editor. The manual address and
//! credential fields live in [`credentials`].

use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Entity, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::super::super::SavedConnectionsUi;
use super::super::state::Editor;
use super::super::view::{field_hint, section_label, toggle_row};
use super::state::JumpHostRowState;
use super::{
    JUMP_HOST_ADD_ID, JUMP_HOSTS_TOGGLE_ID, jump_host_candidate, jump_host_candidates,
    jump_host_field_id, jump_host_source_id, jump_toggle,
};

/// The explanation under the chain heading.
pub(super) const JUMP_HOST_CHAIN_HINT_ID: &str = "saved-connections-editor-jump-host-chain-hint";

mod credentials;

impl SavedConnectionsUi {
    /// The chain switch and, while it is on, every hop.
    pub(crate) fn editor_jump_hosts_section(&self, cx: &mut Context<Self>, editor: &Editor) -> Div {
        let theme = self.theme;
        let state = &editor.jump_hosts;
        let disabled = editor.saving;
        let mut section = div().flex().flex_col().gap(px(8.0)).child(toggle_row(
            JUMP_HOSTS_TOGGLE_ID,
            self.text(cx, keys::JUMP_HOST_ENABLE),
            self.text(cx, keys::JUMP_HOST_CHAIN_DESCRIPTION),
            state.enabled,
            disabled,
            theme,
            jump_toggle(cx, |this, enabled, window, cx| {
                this.set_editor_jump_hosts_enabled(enabled, window, cx)
            }),
        ));
        if state.enabled {
            section = section.child(self.jump_host_chain(cx, editor, disabled));
        }
        section
    }

    /// The chain's heading, its Add button and every hop card.
    fn jump_host_chain(&self, cx: &mut Context<Self>, editor: &Editor, disabled: bool) -> Div {
        let theme = self.theme;
        let mut chain = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .pl(px(8.0))
            .border_l(px(2.0))
            .border_color(hsla(theme.colors.border, 1.0))
            .child(self.jump_host_chain_header(cx, disabled));
        for (index, row) in editor.jump_hosts.rows.iter().enumerate() {
            chain = chain.child(self.jump_host_card(cx, editor, index, row, disabled));
        }
        chain
    }

    /// The chain label, its explanation and the button that adds a hop.
    fn jump_host_chain_header(&self, cx: &mut Context<Self>, disabled: bool) -> Div {
        let theme = self.theme;
        let add_label = self.text(cx, keys::JUMP_HOST_ADD);
        let add = button(
            JUMP_HOST_ADD_ID,
            add_label.clone(),
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .flex_shrink_0()
        .debug_selector(|| JUMP_HOST_ADD_ID.to_string())
        .role(Role::Button)
        .aria_label(add_label)
        .when(!disabled, |control| {
            control.on_click(cx.listener(|this, _, window, cx| {
                this.add_editor_jump_host(window, cx);
            }))
        });
        div()
            .flex()
            .items_start()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(section_label(theme, self.text(cx, keys::JUMP_HOST_CHAIN)))
                    .child(field_hint(
                        JUMP_HOST_CHAIN_HINT_ID,
                        self.text(cx, keys::JUMP_HOST_CHAIN_DESCRIPTION),
                        theme,
                    )),
            )
            .child(add)
    }

    /// One hop: its heading and actions, its source and, when it is typed in,
    /// its address and sign-in fields.
    fn jump_host_card(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        index: usize,
        row: &JumpHostRowState,
        disabled: bool,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let colors = theme.colors;
        let hop = self.text_with(
            cx,
            keys::JUMP_HOST_HOP,
            &[("index", ArgumentValue::Number((index + 1) as f64))],
        );
        let card_id = jump_host_field_id(index, "card");
        let card_selector = card_id.clone();
        div()
            .id(card_id)
            .debug_selector(move || card_selector.clone())
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui_kit::FontWeight(500.0))
                                    .child(hop),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hsla(colors.muted_foreground, 1.0))
                                    .child(row.endpoint(cx)),
                            ),
                    )
                    .child(self.jump_host_actions(
                        cx,
                        index,
                        editor.jump_hosts.rows.len(),
                        disabled,
                    )),
            )
            .child(self.jump_host_source(cx, editor, index, row, disabled))
            .when(row.draft.profile_id.is_empty(), |card| {
                card.child(self.jump_host_manual(cx, index, row, disabled))
            })
    }

    /// The up, down and remove buttons of one hop.
    fn jump_host_actions(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        count: usize,
        disabled: bool,
    ) -> Div {
        let theme = self.theme;
        div()
            .flex()
            .flex_shrink_0()
            .gap(px(4.0))
            .child(self.jump_action(
                cx,
                jump_host_field_id(index, "move-up"),
                self.text(cx, keys::JUMP_HOST_MOVE_UP),
                !disabled && index > 0,
                theme,
                move |this, _, cx| this.move_editor_jump_host(index, -1, cx),
            ))
            .child(self.jump_action(
                cx,
                jump_host_field_id(index, "move-down"),
                self.text(cx, keys::JUMP_HOST_MOVE_DOWN),
                !disabled && index + 1 < count,
                theme,
                move |this, _, cx| this.move_editor_jump_host(index, 1, cx),
            ))
            .child(self.jump_action(
                cx,
                jump_host_field_id(index, "remove"),
                self.text(cx, keys::JUMP_HOST_REMOVE),
                !disabled,
                theme,
                move |this, _, cx| this.remove_editor_jump_host(index, cx),
            ))
    }

    /// One small chain action button.
    fn jump_action(
        &self,
        cx: &mut Context<Self>,
        id: String,
        label: String,
        enabled: bool,
        theme: Theme,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let selector = id.clone();
        let aria_label = label.clone();
        let disabled = !enabled;
        button(
            id,
            label,
            if enabled {
                Variant::Outline
            } else {
                Variant::Ghost
            },
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .when(enabled, |control| {
            control.on_click(cx.listener(move |this, _, window, cx| {
                action(this, window, cx);
            }))
        })
    }

    /// Whether the hop is typed in or logs in as a saved connection.
    fn jump_host_source(
        &self,
        cx: &mut Context<Self>,
        editor: &Editor,
        index: usize,
        row: &JumpHostRowState,
        disabled: bool,
    ) -> Div {
        let theme = self.theme;
        let selected = row.draft.profile_id.clone();
        let mut options = div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .child(self.jump_source_chip(
                cx,
                index,
                "",
                self.text(cx, keys::JUMP_HOST_SOURCE_MANUAL),
                selected.is_empty(),
                disabled,
            ));
        for profile in jump_host_candidates(&self.profiles, editor.id.as_deref()) {
            let label = format!("{} ({})", profile.name, profile.endpoint());
            options = options.child(self.jump_source_chip(
                cx,
                index,
                &profile.id,
                label,
                selected == profile.id,
                disabled,
            ));
        }
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_label(theme, self.text(cx, keys::JUMP_HOST_SOURCE)))
            .child(options);
        if !selected.is_empty() {
            if jump_host_candidate(&self.profiles, editor.id.as_deref(), &selected).is_some() {
                column = column.child(jump_field_hint(
                    jump_host_field_id(index, "saved-hint"),
                    self.text(cx, keys::JUMP_HOST_SAVED_CONNECTION_HINT),
                    theme,
                ));
            } else {
                column = column.child(destructive_hint(
                    jump_host_field_id(index, "missing"),
                    self.text(cx, keys::JUMP_HOST_SAVED_CONNECTION_MISSING),
                    theme,
                ));
            }
        }
        column
    }

    /// One source chip: manual entry or a saved connection.
    fn jump_source_chip(
        &self,
        cx: &mut Context<Self>,
        index: usize,
        profile_id: &str,
        label: String,
        selected: bool,
        disabled: bool,
    ) -> Stateful<Div> {
        let theme = self.theme;
        let id = jump_host_source_id(index, profile_id);
        let selector = id.clone();
        let aria_label = label.clone();
        let profile_id = profile_id.to_string();
        button(
            id,
            label,
            if selected {
                Variant::Default
            } else {
                Variant::Outline
            },
            ButtonSize::Xs,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(move || selector.clone())
        .role(Role::Button)
        .aria_label(aria_label)
        .aria_selected(selected)
        .when(!disabled, |control| {
            control.on_click(cx.listener(move |this, _, window, cx| {
                if profile_id.is_empty() {
                    this.select_editor_jump_host_manual(index, cx);
                } else {
                    this.select_editor_jump_host_profile(index, profile_id.clone(), window, cx);
                }
            }))
        })
    }
}

fn jump_labeled_input(id: String, label: String, state: &Entity<InputState>, theme: Theme) -> Div {
    jump_labeled_control(
        id,
        label,
        input(
            state,
            InputOptions {
                theme: Some(theme),
                ..InputOptions::default()
            },
        )
        .into_any_element(),
        theme,
    )
}

/// A field label above any control, with a selector that is built per hop.
fn jump_labeled_control(id: String, label: String, control: AnyElement, theme: Theme) -> Div {
    let selector = id.clone();
    let aria_label = label.clone();
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_label(theme, label))
        .child(
            div()
                .id(id)
                .debug_selector(move || selector.clone())
                .aria_label(aria_label)
                .child(control),
        )
}

/// An explanation under a hop field.
fn jump_field_hint(id: String, text: String, theme: Theme) -> Stateful<Div> {
    let selector = id.clone();
    let aria_label = text.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .aria_label(aria_label)
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.muted_foreground, 1.0))
        .child(text)
}

/// A warning under a hop field, such as a saved connection that is gone.
fn destructive_hint(id: String, text: String, theme: Theme) -> Stateful<Div> {
    let selector = id.clone();
    let aria_label = text.clone();
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .aria_label(aria_label)
        .role(Role::Alert)
        .text_size(px(12.0))
        .text_color(hsla(theme.colors.destructive, 1.0))
        .child(text)
}
