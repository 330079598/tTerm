//! Rendering for the Updates page's four cards: the release channel, the
//! background download switch, the automatic check frequency and the manual
//! check with its release notes.
//!
//! The cards follow the reference page: a plain surface with its content
//! padded, the current value beside the heading, and the actions below the
//! status line. The page itself only lays them out, so the lifecycle stays out
//! of the paint code.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Stateful, div, px, relative, transparent_black};
use tterm_core::i18n::keys;
use tterm_core::i18n::translate::TranslationKey;
use tterm_core::updater::state::{UpdateChannel, UpdateStatus};
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::badge::{BadgeVariant, badge};
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::card::card;
use tterm_ui::components::icons::{
    CHECK_CIRCLE_2, CLOCK, DOWNLOAD, PACKAGE_OPEN, REFRESH_CW, ROTATE_CCW, SEND, UPLOAD, icon,
};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::spinner::{WorkingStyle, spinner};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::gpui::hsla;

use super::release_notes::render_release_notes;
use super::*;

/// The reference card's `space-y-3` inside `CardContent p-4`.
const CARD_GAP: f32 = 12.0;
const CARD_PAD: f32 = 16.0;
/// `max-h-44` on the release-notes scroll area.
const NOTES_MAX_HEIGHT: f32 = 176.0;
/// `h-2` on the download progress bar.
const PROGRESS_HEIGHT: f32 = 8.0;
/// `w-40` on the frequency selector.
const FREQUENCY_WIDTH: f32 = 160.0;

/// Everything one action button shows and does.
struct ActionSpec<'a> {
    id: &'static str,
    label: String,
    variant: Variant,
    glyph: Option<&'static [u8]>,
    spinning: bool,
    disabled: bool,
    focus: &'a FocusHandle,
    event: UpdatesSettingEvent,
}

impl UpdatesSetting {
    /// Renders the four cards, with the write error above them.
    pub(crate) fn section(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut section = div()
            .id(SECTION_ID)
            .debug_selector(|| SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(CARD_GAP));
        if let Some(error) = self.error.clone() {
            section = section.child(error_banner(self.theme, &error));
        }
        let frequency = self.ensure_frequency_select(cx);
        section
            .child(self.channel_card(cx))
            .child(self.auto_download_card(cx))
            .child(self.frequency_card(&frequency, cx))
            .child(self.manual_card(cx))
    }

    /// The selected channel with the two choices below it.
    fn channel_card(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let channel = self.channel(cx);
        let selection = div()
            .flex()
            .gap(px(8.0))
            .child(self.channel_button("stable", CHANNEL_STABLE_ID, cx))
            .child(self.channel_button("beta-dev", CHANNEL_BETA_ID, cx));
        self.card_surface(CHANNEL_CARD_ID)
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(16.0))
                    .child(self.card_header(
                        UPLOAD,
                        keys::updates::CHANNEL,
                        Some(keys::updates::CHANNEL_DESC),
                        cx,
                    ))
                    .child(
                        badge(
                            channel,
                            BadgeVariant::Outline,
                            self.theme,
                            self.typography(cx),
                        )
                        .debug_selector(|| CHANNEL_BADGE_ID.to_string()),
                    ),
            )
            .child(selection)
    }

    /// One channel choice: filled when selected, outlined otherwise.
    fn channel_button(
        &self,
        channel: &'static str,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.channel(cx) == channel;
        let disabled = self.busy();
        let label = self.text(
            cx,
            CHANNELS
                .iter()
                .find(|(value, _)| *value == channel)
                .map_or(keys::updates::STABLE, |(_, key)| *key),
        );
        let label_text = label.clone();
        let mut view = button(
            id,
            label,
            if selected {
                Variant::Default
            } else {
                Variant::Outline
            },
            ButtonSize::Default,
            ButtonState {
                disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .flex_1()
        .debug_selector(move || id.to_string())
        .aria_label(label_text);
        if channel == "stable" {
            view = view.track_focus(&self.channel_stable_focus);
        } else {
            view = view.track_focus(&self.channel_beta_focus);
        }
        if !disabled {
            view = view.on_click(cx.listener(move |this, _, _, cx| {
                this.save_channel(channel.to_string(), cx);
            }));
        }
        view.test_support()
    }

    /// The background download switch.
    fn auto_download_card(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let checked = self.config.read(cx).config().auto_download_updates;
        let disabled = self.busy();
        let label = self.text(cx, keys::updates::AUTO_DOWNLOAD);
        let switch_label = label.clone();
        let page = cx.entity().downgrade();
        let control = switch(
            AUTO_DOWNLOAD_SWITCH_ID,
            SwitchState {
                checked,
                disabled,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = page.update(app, |this, cx| this.save_auto_download(next, cx));
            },
        )
        .track_focus(&self.auto_download_focus)
        .flex_shrink_0()
        .debug_selector(|| AUTO_DOWNLOAD_SWITCH_ID.to_string())
        .accessibility_label(switch_label);
        self.card_surface(AUTO_DOWNLOAD_CARD_ID).child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .mt(px(1.0))
                                .id("settings-icon")
                                .action_icon(DOWNLOAD, hsla(colors.muted_foreground, 1.0), 16.0),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w(px(0.0))
                                .child(self.field_label(label))
                                .child(self.field_description(
                                    self.text(cx, keys::updates::AUTO_DOWNLOAD_DESC),
                                )),
                        ),
                )
                .child(control),
        )
    }

    /// The automatic check interval, with the last check below its description.
    fn frequency_card(&self, select: &Entity<Select>, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let mut description = div()
            .flex()
            .flex_col()
            .min_w(px(0.0))
            .child(self.field_description(self.text(cx, keys::updates::CHECK_FREQUENCY_DESC)));
        if let Some(at) = self.last_update_check_at() {
            description = description.child(
                div()
                    .id(LAST_CHECKED_ID)
                    .debug_selector(|| LAST_CHECKED_ID.to_string())
                    .mt(px(2.0))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(self.time_text(cx, keys::updates::LAST_CHECKED, &format_timestamp(at))),
            );
        }
        self.card_surface(FREQUENCY_CARD_ID).child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .mt(px(1.0))
                                .id("settings-icon")
                                .action_icon(CLOCK, hsla(colors.muted_foreground, 1.0), 16.0),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w(px(0.0))
                                .child(
                                    self.field_label(self.text(cx, keys::updates::CHECK_FREQUENCY)),
                                )
                                .child(description),
                        ),
                )
                .child(
                    div()
                        .id(FREQUENCY_SELECT_ID)
                        .track_focus(&self.frequency_focus)
                        .debug_selector(|| FREQUENCY_SELECT_ID.to_string())
                        .w(px(FREQUENCY_WIDTH))
                        .flex_shrink_0()
                        .child(select.clone()),
                ),
        )
    }

    /// The updater state, its release notes, the progress bar and the actions.
    fn manual_card(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let colors = self.theme.colors;
        let typography = self.typography(cx);
        let version = self.current_version();
        let mut card = self.card_surface(MANUAL_CARD_ID).child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .flex_shrink_0()
                                .mt(px(1.0))
                                .id("settings-icon")
                                .action_icon(REFRESH_CW, hsla(colors.muted_foreground, 1.0), 16.0),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w(px(0.0))
                                .child(self.field_label(self.text(cx, keys::updates::MANUAL_CHECK)))
                                .child(
                                    div()
                                        .id(STATUS_ID)
                                        .debug_selector(|| STATUS_ID.to_string())
                                        .mt(px(2.0))
                                        .whitespace_normal()
                                        .text_size(px(12.0))
                                        .line_height(px(16.0))
                                        .text_color(hsla(colors.muted_foreground, 1.0))
                                        .child(self.status_text(cx)),
                                ),
                        ),
                )
                .child(
                    badge(
                        format!("v{version}"),
                        BadgeVariant::Secondary,
                        self.theme,
                        typography,
                    )
                    .debug_selector(|| CURRENT_VERSION_ID.to_string()),
                ),
        );
        if let Some(notes) = self.release_notes().map(str::to_string) {
            let url_callback = open_url_callback(cx.entity().downgrade());
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .border(px(1.0))
                    .border_color(hsla(colors.border, 1.0))
                    .bg(hsla(colors.muted, 0.5))
                    .p(px(12.0))
                    .child(
                        div()
                            .text_size(typography.px(12.0))
                            .line_height(typography.px(16.0))
                            .font_weight(FontWeight(500.0))
                            .text_color(hsla(colors.foreground, 1.0))
                            .child(self.text(cx, keys::updates::RELEASE_NOTES)),
                    )
                    .child(
                        ScrollContainer::with_vertical_scrollbar(
                            "updates-release-notes-scroll",
                            div()
                                .id(RELEASE_NOTES_ID)
                                .debug_selector(|| RELEASE_NOTES_ID.to_string())
                                .min_w(px(0.0))
                                .max_h(px(NOTES_MAX_HEIGHT))
                                .child(render_release_notes(
                                    &notes,
                                    RELEASE_NOTES_BODY_ID,
                                    self.theme,
                                    typography,
                                    url_callback,
                                )),
                        )
                        .stop_scroll_propagation(),
                    ),
            );
        }
        if self.update_state().map(|state| state.status) == Some(UpdateStatus::Downloading) {
            card = card.child(self.progress());
        }
        card.child(self.actions(cx))
    }

    /// The download progress bar and its byte line.
    fn progress(&self) -> Div {
        let colors = self.theme.colors;
        let (downloaded, total) = self
            .update_state()
            .map(|state| (state.downloaded_bytes, state.total_bytes))
            .unwrap_or((0, None));
        let ratio = progress_percent(downloaded, total) as f32 / 100.0;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .id(PROGRESS_ID)
                    .debug_selector(|| PROGRESS_ID.to_string())
                    .h(px(PROGRESS_HEIGHT))
                    .w_full()
                    .rounded_full()
                    .overflow_hidden()
                    .bg(hsla(colors.muted, 1.0))
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(hsla(colors.primary, 1.0)),
                    ),
            )
            .child(
                div()
                    .id(PROGRESS_TEXT_ID)
                    .debug_selector(|| PROGRESS_TEXT_ID.to_string())
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(progress_text(downloaded, total)),
            )
    }

    /// The action row below the status line.
    fn actions(&self, cx: &mut Context<Self>) -> Div {
        let status = self.update_state().map(|state| state.status);
        let busy = self.busy();
        let channel = self
            .update_state()
            .map(|state| state.channel)
            .unwrap_or(UpdateChannel::Stable);
        let can_retry = self
            .update_state()
            .is_some_and(|state| state.status == UpdateStatus::Error && state.can_retry);
        let check_label = self.text(cx, keys::updates::CHECK_NOW);
        let mut row =
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(self.action_button(
                    ActionSpec {
                        id: CHECK_NOW_ID,
                        label: check_label,
                        variant: Variant::Outline,
                        glyph: None,
                        spinning: status == Some(UpdateStatus::Checking),
                        disabled: busy,
                        focus: &self.check_now_focus,
                        event: UpdatesSettingEvent::CheckNow,
                    },
                    cx,
                ));
        if status == Some(UpdateStatus::Available) {
            row = row.child(self.action_button(
                ActionSpec {
                    id: DOWNLOAD_INSTALL_ID,
                    label: self.text(cx, keys::updates::DOWNLOAD_INSTALL),
                    variant: Variant::Default,
                    glyph: Some(DOWNLOAD),
                    spinning: false,
                    disabled: busy,
                    focus: &self.install_focus,
                    event: UpdatesSettingEvent::DownloadAndInstall,
                },
                cx,
            ));
        }
        if status == Some(UpdateStatus::Downloaded) {
            row = row.child(self.action_button(
                ActionSpec {
                    id: INSTALL_ID,
                    label: self.text(cx, keys::updates::INSTALL),
                    variant: Variant::Default,
                    glyph: Some(PACKAGE_OPEN),
                    spinning: false,
                    disabled: false,
                    focus: &self.install_focus,
                    event: UpdatesSettingEvent::InstallDownloaded(channel),
                },
                cx,
            ));
        }
        if status == Some(UpdateStatus::Installing) {
            row = row.child(self.action_button(
                ActionSpec {
                    id: INSTALLING_ID,
                    label: self.text(cx, keys::updates::INSTALLING),
                    variant: Variant::Default,
                    glyph: None,
                    spinning: true,
                    disabled: true,
                    focus: &self.install_focus,
                    event: UpdatesSettingEvent::InstallDownloaded(channel),
                },
                cx,
            ));
        }
        if status == Some(UpdateStatus::Ready) {
            row = row.child(self.action_button(
                ActionSpec {
                    id: RESTART_ID,
                    label: self.text(cx, keys::updates::RESTART),
                    variant: Variant::Default,
                    glyph: Some(ROTATE_CCW),
                    spinning: false,
                    disabled: false,
                    focus: &self.restart_focus,
                    event: UpdatesSettingEvent::RequestRestart,
                },
                cx,
            ));
        }
        if can_retry {
            row = row.child(self.action_button(
                ActionSpec {
                    id: RETRY_ID,
                    label: self.text(cx, keys::COMMON_RETRY),
                    variant: Variant::Default,
                    glyph: Some(REFRESH_CW),
                    spinning: false,
                    disabled: false,
                    focus: &self.retry_focus,
                    event: UpdatesSettingEvent::Retry,
                },
                cx,
            ));
        }
        if status == Some(UpdateStatus::NotAvailable) {
            row = row.child(self.hint(
                LATEST_ID,
                CHECK_CIRCLE_2,
                self.text(cx, keys::updates::LATEST),
            ));
        }
        if self.channel(cx) == "beta-dev" {
            row = row.child(self.hint(BETA_HINT_ID, SEND, self.text(cx, keys::updates::BETA_HINT)));
        }
        row
    }

    /// One action button, with its spinner or icon before the label.
    fn action_button(&self, spec: ActionSpec<'_>, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.theme.colors;
        let foreground = match spec.variant {
            Variant::Outline => colors.foreground,
            _ => colors.primary_foreground,
        };
        let label = spec.label.clone();
        let mut view = button(
            spec.id,
            "",
            spec.variant,
            ButtonSize::Default,
            ButtonState {
                disabled: spec.disabled,
                ..ButtonState::default()
            },
            self.theme,
        )
        .track_focus(spec.focus)
        .debug_selector(move || spec.id.to_string())
        .aria_label(spec.label);
        if spec.spinning {
            view = view.child(spinner(
                spec.id,
                WorkingStyle::Ring,
                14.0,
                hsla(foreground, 1.0),
            ));
        } else if let Some(glyph) = spec.glyph {
            view = view.action_icon_if(!spec.disabled, glyph, hsla(foreground, 1.0), 14.0);
        }
        view = view.child(label);
        if !spec.disabled {
            let event = spec.event;
            view = view.on_click(cx.listener(move |_this, _, _, cx| {
                cx.emit(event.clone());
            }));
        }
        view.test_support()
    }

    /// A muted inline hint, such as the latest-version marker.
    fn hint(&self, id: &'static str, glyph: &'static [u8], label: String) -> Stateful<Div> {
        let colors = self.theme.colors;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(icon(glyph, hsla(colors.muted_foreground, 1.0), 14.0))
            .child(label)
    }

    /// One card: the surface, border and padding the reference page uses.
    fn card_surface(&self, id: &'static str) -> Stateful<Div> {
        card(self.theme)
            .id(id)
            .debug_selector(move || id.to_string())
            .border_color(transparent_black())
            .p(px(CARD_PAD))
            .flex()
            .flex_col()
            .gap(px(CARD_GAP))
    }

    /// A card's heading: an icon, a title and an optional description.
    fn card_header(
        &self,
        glyph: &'static [u8],
        title_key: TranslationKey,
        description_key: Option<TranslationKey>,
        cx: &mut Context<Self>,
    ) -> Div {
        let colors = self.theme.colors;
        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .min_w(px(0.0))
            .child(self.field_label(self.text(cx, title_key)));
        if let Some(key) = description_key {
            column = column.child(self.field_description(self.text(cx, key)));
        }
        div()
            .flex()
            .items_start()
            .gap(px(8.0))
            .min_w(px(0.0))
            .child(
                div()
                    .flex_shrink_0()
                    .mt(px(1.0))
                    .id("settings-icon")
                    .action_icon(glyph, hsla(colors.muted_foreground, 1.0), 16.0),
            )
            .child(column)
    }

    fn field_label(&self, label: String) -> Div {
        let colors = self.theme.colors;
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight(500.0))
            .text_color(hsla(colors.foreground, 1.0))
            .child(label)
    }

    fn field_description(&self, description: String) -> Div {
        let colors = self.theme.colors;
        div()
            .mt(px(2.0))
            .whitespace_normal()
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(hsla(colors.muted_foreground, 1.0))
            .child(description)
    }
}

/// The banner that shows a failed write above the cards.
fn error_banner(theme: Theme, message: &str) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(ERROR_ID)
        .debug_selector(|| ERROR_ID.to_string())
        .flex()
        .items_start()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.destructive, 0.4))
        .bg(hsla(colors.destructive, 0.1))
        .px(px(12.0))
        .py(px(8.0))
        .child(div().flex_shrink_0().child(icon(
            tterm_ui::components::icons::TRIANGLE_ALERT,
            hsla(colors.destructive, 1.0),
            14.0,
        )))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.destructive, 1.0))
                .child(message.to_string()),
        )
}
