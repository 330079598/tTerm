//! The compose bar's rendering: the run strip, the notice, the text field
//! with its ghost suggestion, the target choice and the confirm panel.

use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, Role, Stateful, Window, div, px};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::ArgumentValue;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{SEND, X};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::run_progress;
use super::{
    COMMAND_COMPOSER_CLOSE_ID, COMMAND_COMPOSER_CONFIRM_ACCEPT_ID,
    COMMAND_COMPOSER_CONFIRM_CANCEL_ID, COMMAND_COMPOSER_CONFIRM_ID, COMMAND_COMPOSER_ID,
    COMMAND_COMPOSER_INPUT_ID, COMMAND_COMPOSER_LINE_BY_LINE_ID, COMMAND_COMPOSER_NOTICE_ID,
    COMMAND_COMPOSER_SEND_ID, COMMAND_COMPOSER_SUGGESTION_ID, COMMAND_COMPOSER_TARGET_BROADCAST_ID,
    COMMAND_COMPOSER_TARGET_PANE_ID, CommandComposerView,
};
use crate::app_window::chrome::shell::titlebar_alpha;

/// The most rows the field grows to before it scrolls.
const MAX_ROWS: usize = 6;
/// One row's height in the field.
const ROW_HEIGHT: f32 = 18.0;
/// The field's vertical padding, matching the text it draws.
const FIELD_PADDING: f32 = 6.0;

impl Render for CommandComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drain_prompt_events(window, cx);
        if !self.open || self.target.is_none() {
            return div().into_any_element();
        }
        // A bar restored open has no field yet, so the first frame builds it
        // and installs its key handling before the field is drawn.
        if self.input.is_none() {
            self.ensure_input(window, cx);
            self.ensure_key_interceptor(window, cx);
        }
        let theme = self.theme;
        let colors = theme.colors;
        let mut bar = div()
            .id(COMMAND_COMPOSER_ID)
            .debug_selector(|| COMMAND_COMPOSER_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(12.0))
            .py(px(6.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 0.8))
            .bg(hsla(
                colors.titlebar,
                titlebar_alpha(self.window_blur, self.window_opacity_percent),
            ))
            .text_color(hsla(colors.foreground, 1.0));
        if let Some(run) = run_progress::render(self, cx) {
            bar = bar.child(run);
        }
        if let Some((_, notice)) = self.notice.clone() {
            bar = bar.child(
                div()
                    .id(COMMAND_COMPOSER_NOTICE_ID)
                    .debug_selector(|| COMMAND_COMPOSER_NOTICE_ID.to_string())
                    .role(Role::Alert)
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.destructive, 1.0))
                    .child(notice),
            );
        }
        if self.confirm_send {
            bar = bar.child(self.confirm_panel(cx));
        }
        let input = self.input_row(cx);
        bar.child(input).into_any_element()
    }
}

impl CommandComposerView {
    /// The text field, its ghost suggestion and the controls beside it.
    fn input_row(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let colors = theme.colors;
        let suggestion = self.suggestion();
        let rows = self.text.split('\n').count().clamp(1, MAX_ROWS);
        let height = rows as f32 * ROW_HEIGHT + FIELD_PADDING * 2.0;
        let font = self
            .font_family
            .clone()
            .unwrap_or_else(|| "monospace".to_owned());
        let placeholder = self.placeholder(cx);
        let Some(input) = self.input.clone() else {
            return div();
        };
        let font_for_suggestion = font.clone();
        let typed = self.text.clone();
        let placeholder_overlay = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .px(px(FIELD_PADDING))
            .py(px(FIELD_PADDING))
            .text_size(px(12.0))
            .line_height(px(ROW_HEIGHT))
            .font_family(font.clone())
            .text_color(hsla(colors.muted_foreground, 0.8))
            .child(placeholder);
        let suggestion_overlay = suggestion.map(|suggestion| {
            let rest = suggestion
                .strip_prefix(typed.as_str())
                .map(str::to_owned)
                .unwrap_or_default();
            div()
                .id(COMMAND_COMPOSER_SUGGESTION_ID)
                .debug_selector(|| COMMAND_COMPOSER_SUGGESTION_ID.to_string())
                .absolute()
                .inset_0()
                .overflow_hidden()
                .flex()
                .items_start()
                .px(px(FIELD_PADDING))
                .py(px(FIELD_PADDING))
                .text_size(px(12.0))
                .line_height(px(ROW_HEIGHT))
                .font_family(font_for_suggestion)
                .child(div().opacity(0.0).child(typed.clone()))
                .child(
                    div()
                        .text_color(hsla(colors.muted_foreground, 1.0))
                        .child(rest),
                )
        });
        let field = div()
            .id(COMMAND_COMPOSER_INPUT_ID)
            .debug_selector(|| COMMAND_COMPOSER_INPUT_ID.to_string())
            .relative()
            .flex_1()
            .min_w(px(0.0))
            .h(px(height))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.input, 1.0))
            .bg(hsla(colors.input, 0.3))
            .children((self.text.is_empty()).then_some(placeholder_overlay))
            .children(suggestion_overlay)
            .child(
                Textarea::new(&input)
                    .appearance(false)
                    .bordered(false)
                    .size_full()
                    .p(px(FIELD_PADDING))
                    .text_size(px(12.0))
                    .line_height(px(ROW_HEIGHT))
                    .font_family(font)
                    .text_color(hsla(colors.foreground, 1.0)),
            );
        let mut row = div().flex().items_end().gap(px(6.0)).child(field);
        if self.broadcast_target_count > 0 {
            row = row.child(self.target_choices(cx));
        }
        let switch_label = self.text(cx, keys::composer::LINE_BY_LINE);
        let entity = cx.entity().downgrade();
        let line_by_line = switch(
            COMMAND_COMPOSER_LINE_BY_LINE_ID,
            SwitchState {
                checked: self.line_by_line,
                ..SwitchState::default()
            },
            theme,
            move |checked, _, _, app| {
                let _ = entity.update(app, |this, cx| {
                    this.set_line_by_line(checked, cx);
                });
            },
        )
        .debug_selector(|| COMMAND_COMPOSER_LINE_BY_LINE_ID.to_string())
        .accessibility_label(switch_label.clone());
        row = row
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .pb(px(4.0))
                    .child(line_by_line)
                    .child(
                        div()
                            .text_size(px(10.0))
                            .line_height(px(14.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(switch_label),
                    ),
            )
            .child(self.send_button(cx))
            .child(self.close_button(cx));
        row
    }

    /// The current pane and broadcast target choices.
    fn target_choices(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = self.theme;
        let colors = theme.colors;
        let to_broadcast = self.broadcast_picked && self.broadcast_target_count > 0;
        let pane_label = self.text(cx, keys::composer::TARGET_PANE);
        let broadcast_label = self.text_argument(
            cx,
            keys::composer::TARGET_BROADCAST,
            "count",
            ArgumentValue::Number(self.broadcast_target_count as f64),
        );
        let row = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .pb(px(2.0))
            .child(chip(
                theme,
                COMMAND_COMPOSER_TARGET_PANE_ID,
                pane_label,
                !to_broadcast,
                cx,
                |this, _, cx| {
                    this.broadcast_picked = false;
                    cx.notify();
                },
            ))
            .child(chip(
                theme,
                COMMAND_COMPOSER_TARGET_BROADCAST_ID,
                broadcast_label,
                to_broadcast,
                cx,
                |this, _, cx| {
                    this.broadcast_picked = true;
                    cx.notify();
                },
            ));
        let _ = colors;
        row
    }

    /// The Send button, disabled while the bar cannot send.
    fn send_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let label = self.text(cx, keys::composer::SEND);
        button(
            COMMAND_COMPOSER_SEND_ID,
            "",
            Variant::Default,
            ButtonSize::Xs,
            ButtonState {
                disabled: !self.can_submit(),
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| COMMAND_COMPOSER_SEND_ID.to_string())
        .role(Role::Button)
        .aria_label(label.clone())
        .mb(px(2.0))
        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
        .action_icon_if(
            self.can_submit(),
            SEND,
            hsla(theme.colors.primary_foreground, 1.0),
            12.0,
        )
        .child(label)
    }

    /// The Close button.
    fn close_button(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = self.theme;
        let label = self.text(cx, keys::composer::CLOSE);
        button(
            COMMAND_COMPOSER_CLOSE_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| COMMAND_COMPOSER_CLOSE_ID.to_string())
        .role(Role::Button)
        .aria_label(label)
        .mb(px(2.0))
        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx)))
        .action_icon(X, hsla(theme.colors.muted_foreground, 1.0), 12.0)
    }

    /// The confirmation a guarded command asks before it is sent.
    fn confirm_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme;
        let colors = theme.colors;
        let title = self.text(cx, keys::composer::CONFIRM_SEND_TITLE);
        let names = self
            .guarded
            .iter()
            .map(|name| format!("“{name}”"))
            .collect::<Vec<_>>()
            .join(", ");
        let arguments = [
            ("count", ArgumentValue::Number(self.guarded.len() as f64)),
            ("names", ArgumentValue::Text(&names)),
        ];
        let description =
            self.text_arguments(cx, keys::composer::CONFIRM_SEND_DESCRIPTION, &arguments);
        let cancel_label = self.text(cx, keys::COMMON_CANCEL);
        let send_label = self.text(cx, keys::composer::SEND);
        let cancel = button(
            COMMAND_COMPOSER_CONFIRM_CANCEL_ID,
            cancel_label,
            Variant::Outline,
            ButtonSize::Xs,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| COMMAND_COMPOSER_CONFIRM_CANCEL_ID.to_string())
        .on_click(cx.listener(|this, _, _, cx| {
            this.confirm_send = false;
            cx.notify();
        }));
        let accept = button(
            COMMAND_COMPOSER_CONFIRM_ACCEPT_ID,
            send_label,
            Variant::Default,
            ButtonSize::Xs,
            ButtonState::default(),
            theme,
        )
        .debug_selector(|| COMMAND_COMPOSER_CONFIRM_ACCEPT_ID.to_string())
        .on_click(cx.listener(|this, _, window, cx| this.confirm_and_send(window, cx)));
        div()
            .id(COMMAND_COMPOSER_CONFIRM_ID)
            .debug_selector(|| COMMAND_COMPOSER_CONFIRM_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .bg(hsla(colors.muted, 0.4))
            .text_color(hsla(colors.foreground, 1.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight(600.0))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.0))
                    .child(cancel)
                    .child(accept),
            )
            .into_any_element()
    }
}

/// One target choice as a small pill.
fn chip(
    theme: Theme,
    id: &'static str,
    label: String,
    chosen: bool,
    cx: &mut Context<CommandComposerView>,
    on_click: impl Fn(&mut CommandComposerView, &mut Window, &mut Context<CommandComposerView>)
    + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .flex()
        .items_center()
        .h(px(20.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .border(px(1.0))
        .cursor_pointer()
        .role(Role::Button)
        .aria_label(label.clone())
        .text_size(px(10.0))
        .line_height(px(13.0))
        .when(chosen, |this| {
            this.border_color(hsla(colors.primary, 1.0))
                .bg(hsla(colors.primary, 0.12))
                .text_color(hsla(colors.primary, 1.0))
        })
        .when(!chosen, |this| {
            this.border_color(hsla(colors.border, 1.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
        })
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .child(label)
}
