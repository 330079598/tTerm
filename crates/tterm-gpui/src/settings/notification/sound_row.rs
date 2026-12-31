//! The sound row of the Notifications page: whether a notification makes a
//! sound, which one, and the file a custom choice plays.
//!
//! The row is disabled while nothing is announced, and the choice and its
//! preview are also disabled while the sound switch is off, the way the
//! reference page nests its controls. The preview never writes; choosing a
//! sound saves it and plays it.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FocusHandle, Stateful, div, px};
use tterm_core::config::limits::NOTIFICATION_SOUND_NAMES;
use tterm_core::config::notification_file::NotificationSettingsEdit;
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{PLAY, VOLUME_2};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::layout::choice_button;
use super::{CUSTOM_SOUND, NotificationSetting, is_system_sound};

/// The row, its switch, its preview and its file controls.
pub(crate) const SOUND_ROW_ID: &str = "settings-notifications-sound";
pub(crate) const SOUND_SWITCH_ID: &str = "settings-notifications-sound-switch";
pub(crate) const SOUND_PREVIEW_ID: &str = "settings-notifications-sound-preview";
pub(crate) const SOUND_FILE_ID: &str = "settings-notifications-sound-file";
pub(crate) const SOUND_BROWSE_ID: &str = "settings-notifications-sound-browse";

/// The debug selector of one sound choice.
pub(crate) fn sound_option_id(name: &str) -> String {
    format!("settings-notifications-sound-{name}")
}

/// The catalogue key that names one sound.
fn sound_key(name: &str) -> TranslationKey {
    match name {
        "chime" => keys::notifications::SOUNDS_CHIME,
        "ding" => keys::notifications::SOUNDS_DING,
        "pop" => keys::notifications::SOUNDS_POP,
        "rise" => keys::notifications::SOUNDS_RISE,
        CUSTOM_SOUND => keys::notifications::SOUNDS_CUSTOM,
        _ => keys::notifications::SOUNDS_SYSTEM,
    }
}

/// The sound of a system notification.
pub(crate) struct NotificationSoundRow {
    /// The focus stop of the row's switch, shared with the settings search.
    pub(crate) focus: FocusHandle,
}

impl NotificationSoundRow {
    /// Creates the row's focus handle.
    pub(crate) fn new(cx: &mut Context<NotificationSetting>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }

    /// Renders the switch, the sound choices, the preview and, for a custom
    /// sound, the copied file's name and the Browse button.
    pub(crate) fn render(
        &self,
        page: &NotificationSetting,
        cx: &mut Context<NotificationSetting>,
    ) -> Stateful<Div> {
        let theme = page.theme;
        let colors = theme.colors;
        let values = page.values(cx);
        let disabled = sound_switch_disabled(&values);
        let choice_disabled = sound_controls_disabled(&values);
        let label = page.text(cx, keys::notifications::SOUND);
        let description = page.text(cx, keys::notifications::SOUND_DESC);
        let entity = cx.entity().downgrade();
        let switch_label = label.clone();
        let control = switch(
            SOUND_SWITCH_ID,
            SwitchState {
                checked: values.notify_sound,
                disabled,
                ..SwitchState::default()
            },
            theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| this.save_sound(next, cx));
            },
        )
        .track_focus(&self.focus)
        .flex_shrink_0()
        .debug_selector(|| SOUND_SWITCH_ID.to_string())
        .accessibility_label(switch_label);
        let mut choices = div().flex().flex_wrap().items_center().gap(px(6.0));
        for name in NOTIFICATION_SOUND_NAMES {
            let id = sound_option_id(name);
            let text = page.text(cx, sound_key(name));
            let active = values.notify_sound_name == name;
            let entity = cx.entity().downgrade();
            let choice = name.to_string();
            choices = choices.child(choice_button(
                id,
                text,
                active,
                choice_disabled,
                theme,
                move |_, window, app| {
                    let _ = entity.update(app, |this, cx| {
                        this.choose_sound(choice.clone(), window, cx);
                    });
                },
            ));
        }
        let preview_disabled = preview_disabled(&values);
        let preview_label = page.text(cx, keys::notifications::SOUND_PREVIEW);
        let preview = button(
            SOUND_PREVIEW_ID,
            String::new(),
            Variant::Ghost,
            ButtonSize::IconSm,
            ButtonState {
                disabled: preview_disabled,
                ..ButtonState::default()
            },
            theme,
        )
        .debug_selector(|| SOUND_PREVIEW_ID.to_string())
        .aria_label(preview_label)
        .action_icon_if(!preview_disabled, PLAY, hsla(colors.foreground, 1.0), 14.0)
        .on_click(cx.listener(|this, _, _, cx| this.preview_sound(cx)))
        .test_support();
        let mut details = div().mt(px(8.0)).flex().flex_col().gap(px(8.0)).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(choices)
                .child(preview),
        );
        if values.notify_sound_name == CUSTOM_SOUND {
            details = details.child(self.custom_file(page, &values, choice_disabled, cx));
        }
        div()
            .id(SOUND_ROW_ID)
            .debug_selector(|| SOUND_ROW_ID.to_string())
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
                            .action_icon(VOLUME_2, hsla(colors.muted_foreground, 1.0), 16.0),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(page.field_label(label))
                            .child(page.field_description(description))
                            .child(details),
                    ),
            )
            .child(control)
    }

    /// The copied file's name and the Browse button a custom sound shows.
    fn custom_file(
        &self,
        page: &NotificationSetting,
        values: &super::NotificationValues,
        disabled: bool,
        cx: &mut Context<NotificationSetting>,
    ) -> impl IntoElement {
        let theme = page.theme;
        let file = values.notify_sound_file.trim();
        let name = if file.is_empty() {
            page.text(cx, keys::notifications::SOUND_FILE_NONE)
        } else {
            page.text_with(cx, keys::notifications::SOUND_FILE_COPIED, file)
        };
        let browse = page.text(cx, keys::notifications::SOUND_FILE_BROWSE);
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(theme.colors.muted_foreground, 1.0))
                    .debug_selector(|| SOUND_FILE_ID.to_string())
                    .child(name),
            )
            .child(
                button(
                    SOUND_BROWSE_ID,
                    browse.clone(),
                    Variant::Outline,
                    ButtonSize::Sm,
                    ButtonState {
                        disabled,
                        ..ButtonState::default()
                    },
                    theme,
                )
                .debug_selector(|| SOUND_BROWSE_ID.to_string())
                .aria_label(browse)
                .on_click(cx.listener(|this, _, window, cx| this.pick_sound_file(window, cx)))
                .test_support(),
            )
    }
}

impl NotificationSetting {
    /// Saves the sound switch.
    fn save_sound(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_edit(
            NotificationSettingsEdit {
                notify_sound: Some(checked),
                ..NotificationSettingsEdit::default()
            },
            cx,
        );
    }
}

/// Whether the sound switch is off because nothing is announced.
pub(super) fn sound_switch_disabled(values: &super::NotificationValues) -> bool {
    !values.notifications_enabled
}

/// Whether the sound choice and its Browse button are off because the sound
/// switch is off or nothing is announced.
pub(super) fn sound_controls_disabled(values: &super::NotificationValues) -> bool {
    sound_switch_disabled(values) || !values.notify_sound
}

/// Whether the preview button is off: the choice cannot play, or it plays the
/// system's own sound, which only the OS can make.
pub(super) fn preview_disabled(values: &super::NotificationValues) -> bool {
    sound_controls_disabled(values) || is_system_sound(values)
}
