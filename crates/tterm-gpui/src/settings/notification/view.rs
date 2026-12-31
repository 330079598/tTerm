//! Rendering for the Notifications page's four cards.
//!
//! The cards follow the reference page: what is announced and its sound, the
//! events that are announced, the AI agents tTerm hooks into, and the bell. The
//! page itself only lays them out, so the lifecycle stays out of the paint code.

use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, Entity, FontWeight, Role, Stateful, Window, div, px};
use tterm_core::config::limits::TOAST_MAX_VISIBLE_RANGE;
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::notification::NotificationPermission;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{
    BELL, BELL_RING, CIRCLE_ALERT, LAYERS, MESSAGE_SQUARE_TEXT, SEND, TIMER, icon,
};
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;

use super::layout::{SwitchRowSpec, choice_button, error_banner};
use super::{
    BELL_CARD_ID, BELL_NOTIFY_SWITCH_ID, BELL_STYLE_ROW_ID, COMMAND_FINISHED_SWITCH_ID,
    COMMAND_MIN_SECS_INPUT_ID, ENABLED_SWITCH_ID, EVENTS_CARD_ID, LOCAL_SHELLS_HINT_ID,
    NOTIFICATIONS_CARD_ID, NotificationSetting, NotificationValues, OPEN_TERMINAL_SETTINGS_ID,
    PERMISSION_ALERT_ID, SECTION_ID, TERMINAL_REQUESTS_SWITCH_ID, TEST_BUTTON_ID, TEST_ROW_ID,
    TOAST_MAX_ROW_ID,
};

/// The bell styles the selector offers, in the reference order.
const BELL_STYLES: [(&str, TranslationKey); 3] = [
    ("visual", keys::notifications::BELL_STYLES_VISUAL),
    ("sound", keys::notifications::BELL_STYLES_SOUND),
    ("none", keys::notifications::BELL_STYLES_NONE),
];

/// The debug selector of one toast-count choice.
pub(super) fn toast_option_id(count: u8) -> String {
    format!("settings-notifications-toast-{count}")
}

/// The debug selector of one bell-style choice.
pub(super) fn bell_option_id(style: &str) -> String {
    format!("settings-notifications-bell-style-{style}")
}

impl NotificationSetting {
    /// Renders the four cards, with the write error above them.
    pub(crate) fn section(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(16.0));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, &error));
        }
        section
            .child(self.notifications_card(cx))
            .child(self.events_card(window, cx))
            .child(self.agent_section.render(self, cx))
            .child(self.bell_card(cx))
    }

    /// What is announced, its sound, the toast stack and the test notification.
    fn notifications_card(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let values = self.values(cx);
        let mut card = self
            .card(NOTIFICATIONS_CARD_ID)
            .child(self.card_header(
                BELL,
                keys::notifications::TITLE,
                Some(keys::notifications::DESCRIPTION),
                cx,
            ))
            .child(self.switch_row(
                SwitchRowSpec {
                    switch_id: ENABLED_SWITCH_ID,
                    glyph: BELL_RING,
                    label: self.text(cx, keys::notifications::ENABLED),
                    description: self.text(cx, keys::notifications::ENABLED_DESC),
                    checked: values.notifications_enabled,
                    disabled: self.saving,
                    focus: &self.enabled_focus,
                    extra: None,
                    on_change: NotificationSetting::set_notifications_enabled,
                },
                cx,
            ))
            .child(self.sound_row.render(self, cx))
            .child(self.toast_max_row(&values, cx))
            .child(self.test_row(cx));
        if let Some((title, description)) = permission_warning(self.permission) {
            card = card.child(self.permission_alert(title, description, cx));
        }
        card
    }

    /// The number of in-app toasts that stack at once.
    fn toast_max_row(
        &self,
        values: &NotificationValues,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let range = TOAST_MAX_VISIBLE_RANGE;
        let mut choices = div().flex().items_center().gap(px(6.0));
        for count in *range.start()..=*range.end() {
            let id = toast_option_id(count);
            let label = self.text_count(cx, keys::notifications::TOAST_COUNT, count);
            let entity = cx.entity().downgrade();
            choices = choices.child(choice_button(
                id,
                label,
                values.toast_max_visible == count,
                self.saving,
                self.theme,
                move |_, _, app| {
                    let _ = entity.update(app, |this, cx| this.set_toast_max_visible(count, cx));
                },
            ));
        }
        div()
            .id(TOAST_MAX_ROW_ID)
            .debug_selector(|| TOAST_MAX_ROW_ID.to_string())
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .mt(px(1.0))
                            .id("settings-icon")
                            .action_icon(LAYERS, hsla(colors.muted_foreground, 1.0), 16.0),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                self.field_label(
                                    self.text(cx, keys::notifications::TOAST_MAX_VISIBLE),
                                ),
                            )
                            .child(self.field_description(
                                self.text(cx, keys::notifications::TOAST_MAX_VISIBLE_DESC),
                            )),
                    ),
            )
            .child(choices)
            .test_support()
    }

    /// The test notification row, whose description explains a development
    /// build's fallback delivery.
    fn test_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let description = match self.permission {
            Some(NotificationPermission::Fallback) => {
                self.text(cx, keys::notifications::TEST_DESC_FALLBACK)
            }
            _ => self.text(cx, keys::notifications::TEST_DESC),
        };
        let label = self.text(cx, keys::notifications::TEST);
        let send = self.text(cx, keys::notifications::TEST_BUTTON);
        div()
            .id(TEST_ROW_ID)
            .debug_selector(|| TEST_ROW_ID.to_string())
            .flex()
            .items_start()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_shrink_0()
                            .mt(px(1.0))
                            .id("settings-icon")
                            .action_icon(SEND, hsla(colors.muted_foreground, 1.0), 16.0),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(self.field_label(label))
                            .child(self.field_description(description)),
                    ),
            )
            .child(
                button(
                    TEST_BUTTON_ID,
                    send.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState::default(),
                    self.theme,
                )
                .track_focus(&self.test_focus)
                .flex_shrink_0()
                .debug_selector(|| TEST_BUTTON_ID.to_string())
                .aria_label(send)
                .on_click(cx.listener(|this, _, _, cx| this.send_test(cx)))
                .test_support(),
            )
            .test_support()
    }

    /// Why nothing reaches the user, and what to do about it.
    fn permission_alert(
        &self,
        title: TranslationKey,
        description: TranslationKey,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        div()
            .id(PERMISSION_ALERT_ID)
            .debug_selector(|| PERMISSION_ALERT_ID.to_string())
            .flex()
            .items_start()
            .gap(px(8.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(colors.warning, 0.4))
            .bg(hsla(colors.warning, 0.05))
            .px(px(12.0))
            .py(px(8.0))
            .child(
                div()
                    .flex_shrink_0()
                    .child(icon(CIRCLE_ALERT, hsla(colors.warning, 1.0), 16.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(hsla(colors.warning, 1.0))
                            .child(self.text(cx, title)),
                    )
                    .child(self.field_description(self.text(cx, description))),
            )
            .test_support()
    }

    /// The finished-command, threshold and notification-request rows.
    fn events_card(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let values = self.values(cx);
        let state = self.ensure_min_secs_input(&values, window, cx);
        let marked = self.local_shells_mark_commands(cx);
        let mut extra = div()
            .mt(px(8.0))
            .flex()
            .flex_wrap()
            .items_end()
            .gap(px(12.0))
            .min_w_0()
            .child(self.min_secs_control(&state, &values, cx));
        if values.notify_command_finished && !marked {
            extra = extra.child(self.local_shells_hint(cx));
        }
        self.card(EVENTS_CARD_ID)
            .child(self.card_header(
                MESSAGE_SQUARE_TEXT,
                keys::notifications::EVENTS,
                Some(keys::notifications::EVENTS_DESC),
                cx,
            ))
            .child(self.switch_row(
                SwitchRowSpec {
                    switch_id: COMMAND_FINISHED_SWITCH_ID,
                    glyph: TIMER,
                    label: self.text(cx, keys::notifications::COMMAND_FINISHED_SETTING),
                    description: self.text(cx, keys::notifications::COMMAND_FINISHED_SETTING_DESC),
                    checked: values.notify_command_finished,
                    disabled: self.saving,
                    focus: &self.command_finished_focus,
                    extra: Some(extra.into_any_element()),
                    on_change: NotificationSetting::set_command_finished,
                },
                cx,
            ))
            .child(self.switch_row(
                SwitchRowSpec {
                    switch_id: TERMINAL_REQUESTS_SWITCH_ID,
                    glyph: MESSAGE_SQUARE_TEXT,
                    label: self.text(cx, keys::notifications::TERMINAL_REQUESTS),
                    description: self.text(cx, keys::notifications::TERMINAL_REQUESTS_DESC),
                    checked: values.notify_terminal_requests,
                    disabled: self.saving,
                    focus: &self.terminal_requests_focus,
                    extra: None,
                    on_change: NotificationSetting::set_terminal_requests,
                },
                cx,
            ))
            .test_support()
    }

    /// The threshold field, its caption and the accepted range.
    fn min_secs_control(
        &self,
        state: &Entity<InputState>,
        values: &NotificationValues,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        div()
            .flex()
            .items_end()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .child(self.text(cx, keys::notifications::COMMAND_MIN_SECS)),
                    )
                    .child(
                        input(
                            state,
                            InputOptions {
                                disabled: command_min_secs_disabled(values, self.saving),
                                theme: Some(self.theme),
                                ..InputOptions::default()
                            },
                        )
                        .id(COMMAND_MIN_SECS_INPUT_ID)
                        .debug_selector(|| COMMAND_MIN_SECS_INPUT_ID.to_string())
                        .w(px(96.0))
                        .test_support(),
                    ),
            )
            .child(
                div()
                    .pb(px(8.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.text(cx, keys::notifications::COMMAND_MIN_SECS_RANGE)),
            )
    }

    /// The amber hint that local shells cannot mark their commands yet.
    fn local_shells_hint(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let key = if cfg!(target_os = "windows") {
            keys::notifications::LOCAL_SHELLS_UNMARKED_WINDOWS
        } else {
            keys::notifications::LOCAL_SHELLS_UNMARKED
        };
        let link = self.text(cx, keys::notifications::OPEN_TERMINAL_SETTINGS);
        div()
            .id(LOCAL_SHELLS_HINT_ID)
            .debug_selector(|| LOCAL_SHELLS_HINT_ID.to_string())
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .min_w_0()
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.warning, 1.0))
            .child(self.text(cx, key))
            .child(
                div()
                    .id(OPEN_TERMINAL_SETTINGS_ID)
                    .debug_selector(|| OPEN_TERMINAL_SETTINGS_ID.to_string())
                    .flex_shrink_0()
                    .cursor_pointer()
                    .role(Role::Button)
                    .aria_label(link.clone())
                    .text_color(hsla(colors.primary, 1.0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_terminal_settings(window, cx);
                    }))
                    .child(link)
                    .test_support(),
            )
            .test_support()
    }

    /// What the bell does, and whether an unseen one is announced.
    fn bell_card(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let values = self.values(cx);
        let colors = self.theme.colors;
        let mut choices = div().flex().items_center().gap(px(6.0));
        for (style, key) in BELL_STYLES {
            let id = bell_option_id(style);
            let label = self.text(cx, key);
            let entity = cx.entity().downgrade();
            choices = choices.child(choice_button(
                id,
                label,
                values.bell_style == style,
                self.saving,
                self.theme,
                move |_, _, app| {
                    let _ = entity.update(app, |this, cx| this.set_bell_style(style, cx));
                },
            ));
        }
        self.card(BELL_CARD_ID)
            .child(self.card_header(BELL_RING, keys::notifications::BELL_SECTION, None, cx))
            .child(
                div()
                    .id(BELL_STYLE_ROW_ID)
                    .debug_selector(|| BELL_STYLE_ROW_ID.to_string())
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .mt(px(1.0))
                                    .id("settings-icon")
                                    .action_icon(BELL, hsla(colors.muted_foreground, 1.0), 16.0),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(self.field_label(
                                        self.text(cx, keys::notifications::BELL_STYLE),
                                    ))
                                    .child(self.field_description(
                                        self.text(cx, keys::notifications::BELL_STYLE_DESC),
                                    )),
                            ),
                    )
                    .child(choices)
                    .test_support(),
            )
            .child(self.switch_row(
                SwitchRowSpec {
                    switch_id: BELL_NOTIFY_SWITCH_ID,
                    glyph: BELL_RING,
                    label: self.text(cx, keys::notifications::BELL_NOTIFY),
                    description: self.text(cx, keys::notifications::BELL_NOTIFY_DESC),
                    checked: values.bell_notify,
                    disabled: bell_notify_disabled(&values, self.saving),
                    focus: &self.bell_notify_focus,
                    extra: None,
                    on_change: NotificationSetting::set_bell_notify,
                },
                cx,
            ))
            .test_support()
    }

    /// Creates the finished-command threshold field the first time the card
    /// renders, then follows the stored value when another surface changed it.
    fn ensure_min_secs_input(
        &mut self,
        values: &NotificationValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let state = match &self.min_secs_input {
            Some(state) => state.clone(),
            None => {
                let state = cx.new(|cx| InputState::new(window, cx));
                state.update(cx, |state, cx| {
                    state.set_value(values.notify_command_min_secs.to_string(), window, cx);
                });
                let events = cx.subscribe_in(&state, window, |this, _, event, window, cx| {
                    if commits(event) {
                        this.commit_min_secs(window, cx);
                    }
                });
                self._min_secs_events = Some(events);
                self.min_secs_input = Some(state.clone());
                state
            }
        };
        if self.synced_min_secs != values.notify_command_min_secs {
            self.synced_min_secs = values.notify_command_min_secs;
            state.update(cx, |state, cx| {
                state.set_value(values.notify_command_min_secs.to_string(), window, cx);
            });
        }
        state
    }

    fn set_notifications_enabled(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notifications_enabled: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    fn set_toast_max_visible(&mut self, count: u8, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                toast_max_visible: Some(count),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    fn set_command_finished(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notify_command_finished: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    fn set_terminal_requests(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notify_terminal_requests: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    fn set_bell_style(&mut self, style: &str, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                bell_style: Some(style.to_string()),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }

    fn set_bell_notify(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                bell_notify: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }
}

/// Whether the bell switch is off: a bell that does nothing has nothing to
/// announce.
pub(super) fn bell_notify_disabled(values: &NotificationValues, saving: bool) -> bool {
    saving || values.bell_style == "none"
}

/// Whether the finished-command threshold field is off: it only applies while
/// finished commands are announced.
pub(super) fn command_min_secs_disabled(values: &NotificationValues, saving: bool) -> bool {
    saving || !values.notify_command_finished
}

/// Whether an input event asks the threshold field to commit its draft.
fn commits(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
}

/// The warning a permission reports, or `None` when notifications reach the
/// user.
fn permission_warning(
    permission: Option<NotificationPermission>,
) -> Option<(TranslationKey, TranslationKey)> {
    match permission? {
        NotificationPermission::Denied => Some((
            keys::notifications::DENIED_TITLE,
            keys::notifications::DENIED_DESC,
        )),
        NotificationPermission::BadgeOff => Some((
            keys::notifications::BADGE_OFF_TITLE,
            keys::notifications::BADGE_OFF_DESC,
        )),
        NotificationPermission::TaskbarBadgesOff => Some((
            keys::notifications::TASKBAR_BADGES_OFF_TITLE,
            keys::notifications::TASKBAR_BADGES_OFF_DESC,
        )),
        NotificationPermission::Granted
        | NotificationPermission::NotDetermined
        | NotificationPermission::Fallback => None,
    }
}
