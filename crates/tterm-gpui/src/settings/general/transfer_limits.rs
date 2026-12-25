//! The SFTP transfer-channel and bandwidth-limit rows of the General page.
//!
//! The numeric fields commit on Enter or blur instead of every keystroke,
//! because a bandwidth limit applies to running transfers immediately: typing
//! `1024` must not throttle them to 1 KiB/s on the way. The stored value is
//! always KiB/s; the unit only changes how the field reads and how its text
//! parses back, the way `BandwidthLimitInput.tsx` does it.

#[cfg(test)]
use gpui_kit::Focusable;
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Div, Entity, FontWeight, Role, Subscription, Window, div, px};
use tterm_core::config::bandwidth_limit::{
    BandwidthUnit, format_limit, parse_limit, preferred_unit,
};
use tterm_core::config::general_file::GeneralSettingsEdit;
use tterm_core::config::limits::{
    SFTP_DELETE_COMMAND_THRESHOLD_RANGE, SFTP_MAX_CONCURRENT_TRANSFERS_RANGE,
    SFTP_TRANSFER_PARALLELISM_RANGE,
};
use tterm_core::i18n::keys;
use tterm_ui::components::input::{InputOptions, input};
use tterm_ui::tokens::gpui::hsla;
use tterm_ui::tokens::theme::Theme;

use super::GeneralSetting;
use super::GeneralValues;

/// The debug selector of the parallel-channel field.
pub(crate) const SFTP_PARALLELISM_INPUT_ID: &str = "settings-general-sftp-parallelism-input";
/// The debug selector of the per-tab concurrent transfer limit field.
pub(crate) const SFTP_MAX_CONCURRENT_TRANSFERS_INPUT_ID: &str =
    "settings-general-sftp-max-concurrent-transfers-input";
/// The debug selector of the upload-limit field.
pub(crate) const SFTP_UPLOAD_LIMIT_INPUT_ID: &str = "settings-general-sftp-upload-limit-input";
/// The debug selector of the download-limit field.
pub(crate) const SFTP_DOWNLOAD_LIMIT_INPUT_ID: &str = "settings-general-sftp-download-limit-input";
/// The debug selector of the delete-command threshold field.
pub(crate) const SFTP_DELETE_COMMAND_THRESHOLD_INPUT_ID: &str =
    "settings-general-sftp-delete-command-threshold-input";
/// The debug selector of the upload field's KB/s button.
pub(crate) const SFTP_UPLOAD_UNIT_KB_ID: &str = "settings-general-sftp-upload-unit-kb";
/// The debug selector of the upload field's MB/s button.
pub(crate) const SFTP_UPLOAD_UNIT_MB_ID: &str = "settings-general-sftp-upload-unit-mb";
/// The debug selector of the download field's KB/s button.
pub(crate) const SFTP_DOWNLOAD_UNIT_KB_ID: &str = "settings-general-sftp-download-unit-kb";
/// The debug selector of the download field's MB/s button.
pub(crate) const SFTP_DOWNLOAD_UNIT_MB_ID: &str = "settings-general-sftp-download-unit-mb";

/// The field width the number inputs share, in logical pixels.
const NUMBER_FIELD_WIDTH: f32 = 96.0;

/// One of the transfer-limit fields the page owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransferField {
    /// The per-tab SFTP channel budget shared across active transfers.
    Parallelism,
    /// Maximum concurrent SFTP file transfers per tab.
    MaxConcurrentTransfers,
    /// The combined upload cap.
    Upload,
    /// The combined download cap.
    Download,
    /// How many queued deletes an SFTP delete sends as one recursive server
    /// command.
    DeleteCommandThreshold,
}

impl TransferField {
    /// The debug selector of the field's number input.
    fn input_id(self) -> &'static str {
        match self {
            Self::Parallelism => SFTP_PARALLELISM_INPUT_ID,
            Self::MaxConcurrentTransfers => SFTP_MAX_CONCURRENT_TRANSFERS_INPUT_ID,
            Self::Upload => SFTP_UPLOAD_LIMIT_INPUT_ID,
            Self::Download => SFTP_DOWNLOAD_LIMIT_INPUT_ID,
            Self::DeleteCommandThreshold => SFTP_DELETE_COMMAND_THRESHOLD_INPUT_ID,
        }
    }
}

/// A bandwidth limit field: its text, its unit and the stored rate the text was
/// last synchronized from.
struct BandwidthField {
    input: Entity<InputState>,
    unit: BandwidthUnit,
    /// The KiB/s the field last showed, so an external change can be told from
    /// a draft the user is still typing.
    synced: u32,
}

impl BandwidthField {
    /// Creates the field showing `value` in its preferred unit.
    fn new(value: u32, window: &mut Window, cx: &mut Context<GeneralSetting>) -> Self {
        let unit = preferred_unit(value);
        let input = number_input(format_limit(value, unit), window, cx);
        Self {
            input,
            unit,
            synced: value,
        }
    }

    /// Follows the stored rate when a save or another surface changed it.
    ///
    /// The unit returns to the one the new rate reads best in, so a stored
    /// megabyte rate never stays shown as a long kilobyte number.
    fn sync(&mut self, value: u32, window: &mut Window, cx: &mut Context<GeneralSetting>) {
        if self.synced == value {
            return;
        }
        self.synced = value;
        self.unit = preferred_unit(value);
        write_text(&self.input, format_limit(value, self.unit), window, cx);
    }
}

/// The transfer-limit fields and the subscriptions that commit them.
pub(crate) struct TransferLimits {
    parallelism: Entity<InputState>,
    max_concurrent: Entity<InputState>,
    upload: BandwidthField,
    download: BandwidthField,
    delete_command_threshold: Entity<InputState>,
    /// The stored channel count the field last showed.
    synced_parallelism: u16,
    /// The stored per-tab concurrent transfer count the field last showed.
    synced_max_concurrent: u16,
    /// The stored delete-command threshold the field last showed.
    synced_delete_command_threshold: u32,
    _events: Vec<Subscription>,
}

impl TransferLimits {
    /// Creates every field from the saved values and subscribes to commits.
    fn new(values: &GeneralValues, window: &mut Window, cx: &mut Context<GeneralSetting>) -> Self {
        let parallelism = number_input(values.sftp_transfer_parallelism.to_string(), window, cx);
        let max_concurrent =
            number_input(values.sftp_max_concurrent_transfers.to_string(), window, cx);
        let upload = BandwidthField::new(values.sftp_upload_limit_kib, window, cx);
        let download = BandwidthField::new(values.sftp_download_limit_kib, window, cx);
        let delete_command_threshold =
            number_input(values.sftp_delete_command_threshold.to_string(), window, cx);
        let mut events = Vec::new();
        for field in [
            TransferField::Parallelism,
            TransferField::MaxConcurrentTransfers,
            TransferField::Upload,
            TransferField::Download,
            TransferField::DeleteCommandThreshold,
        ] {
            let input = match field {
                TransferField::Parallelism => &parallelism,
                TransferField::MaxConcurrentTransfers => &max_concurrent,
                TransferField::Upload => &upload.input,
                TransferField::Download => &download.input,
                TransferField::DeleteCommandThreshold => &delete_command_threshold,
            };
            events.push(
                cx.subscribe_in(input, window, move |this, _, event, window, cx| {
                    if commits(event) {
                        this.commit_transfer_limit(field, window, cx);
                    }
                }),
            );
        }
        Self {
            parallelism,
            max_concurrent,
            upload,
            download,
            delete_command_threshold,
            synced_parallelism: values.sftp_transfer_parallelism,
            synced_max_concurrent: values.sftp_max_concurrent_transfers,
            synced_delete_command_threshold: values.sftp_delete_command_threshold,
            _events: events,
        }
    }

    /// The number input one field edits.
    fn input(&self, field: TransferField) -> &Entity<InputState> {
        match field {
            TransferField::Parallelism => &self.parallelism,
            TransferField::MaxConcurrentTransfers => &self.max_concurrent,
            TransferField::Upload => &self.upload.input,
            TransferField::Download => &self.download.input,
            TransferField::DeleteCommandThreshold => &self.delete_command_threshold,
        }
    }

    /// The unit state of a bandwidth field; the channel count has none.
    fn bandwidth(&self, field: TransferField) -> Option<&BandwidthField> {
        match field {
            TransferField::Parallelism
            | TransferField::MaxConcurrentTransfers
            | TransferField::DeleteCommandThreshold => None,
            TransferField::Upload => Some(&self.upload),
            TransferField::Download => Some(&self.download),
        }
    }

    /// The mutable unit state of a bandwidth field.
    fn bandwidth_mut(&mut self, field: TransferField) -> Option<&mut BandwidthField> {
        match field {
            TransferField::Parallelism
            | TransferField::MaxConcurrentTransfers
            | TransferField::DeleteCommandThreshold => None,
            TransferField::Upload => Some(&mut self.upload),
            TransferField::Download => Some(&mut self.download),
        }
    }

    /// Follows every stored value that changed since the last render.
    fn sync(
        &mut self,
        values: &GeneralValues,
        window: &mut Window,
        cx: &mut Context<GeneralSetting>,
    ) {
        if self.synced_parallelism != values.sftp_transfer_parallelism {
            self.synced_parallelism = values.sftp_transfer_parallelism;
            write_text(
                &self.parallelism,
                values.sftp_transfer_parallelism.to_string(),
                window,
                cx,
            );
        }
        if self.synced_max_concurrent != values.sftp_max_concurrent_transfers {
            self.synced_max_concurrent = values.sftp_max_concurrent_transfers;
            write_text(
                &self.max_concurrent,
                values.sftp_max_concurrent_transfers.to_string(),
                window,
                cx,
            );
        }
        self.upload.sync(values.sftp_upload_limit_kib, window, cx);
        self.download
            .sync(values.sftp_download_limit_kib, window, cx);
        if self.synced_delete_command_threshold != values.sftp_delete_command_threshold {
            self.synced_delete_command_threshold = values.sftp_delete_command_threshold;
            write_text(
                &self.delete_command_threshold,
                values.sftp_delete_command_threshold.to_string(),
                window,
                cx,
            );
        }
    }
}

/// Whether an input event asks the field to commit its draft.
fn commits(event: &InputEvent) -> bool {
    matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
}

/// Creates a single-line number field that already holds `value`.
fn number_input(
    value: String,
    window: &mut Window,
    cx: &mut Context<GeneralSetting>,
) -> Entity<InputState> {
    let input = cx.new(|cx| InputState::new(window, cx));
    write_text(&input, value, window, cx);
    input
}

/// Replaces a field's text without moving focus or saving.
fn write_text(
    input: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<GeneralSetting>,
) {
    input.update(cx, |state, cx| state.set_value(value, window, cx));
}

impl GeneralSetting {
    /// The three transfer-limit rows, in the reference page's order.
    pub(super) fn transfer_rows(
        &mut self,
        values: &GeneralValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.ensure_transfer_limits(values, window, cx);
        let Some(transfer) = self.transfer.as_ref() else {
            return div();
        };
        let parallelism = number_field(
            &transfer.parallelism,
            TransferField::Parallelism,
            self.saving,
            self.theme,
        );
        let max_concurrent = number_field(
            &transfer.max_concurrent,
            TransferField::MaxConcurrentTransfers,
            self.saving,
            self.theme,
        );
        let upload = self.bandwidth_action(TransferField::Upload, transfer, cx);
        let download = self.bandwidth_action(TransferField::Download, transfer, cx);
        let delete_command_threshold = number_field(
            &transfer.delete_command_threshold,
            TransferField::DeleteCommandThreshold,
            self.saving,
            self.theme,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.transfer_row(
                self.text(cx, keys::general::SFTP_TRANSFER_PARALLELISM),
                self.text(cx, keys::general::SFTP_TRANSFER_PARALLELISM_DESC),
                parallelism,
            ))
            .child(self.transfer_row(
                self.text(cx, keys::general::SFTP_MAX_CONCURRENT_TRANSFERS),
                self.text(cx, keys::general::SFTP_MAX_CONCURRENT_TRANSFERS_DESC),
                max_concurrent,
            ))
            .child(self.transfer_row(
                self.text(cx, keys::general::SFTP_UPLOAD_LIMIT),
                self.text(cx, keys::general::SFTP_UPLOAD_LIMIT_DESC),
                upload,
            ))
            .child(self.transfer_row(
                self.text(cx, keys::general::SFTP_DOWNLOAD_LIMIT),
                self.text(cx, keys::general::SFTP_DOWNLOAD_LIMIT_DESC),
                download,
            ))
            .child(self.transfer_row(
                self.text(cx, keys::general::SFTP_DELETE_COMMAND_THRESHOLD),
                self.text(cx, keys::general::SFTP_DELETE_COMMAND_THRESHOLD_DESC),
                delete_command_threshold,
            ))
    }

    /// A labelled row whose control sits beside the label, like the reference
    /// page; the description spans the full row below them so it wraps into as
    /// few lines as the page width allows.
    fn transfer_row(&self, label: String, description: String, action: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.0))
                    .child(self.field_label(label))
                    .child(action),
            )
            .child(self.field_description(description))
    }

    /// The number field and the two unit buttons of a bandwidth limit.
    fn bandwidth_action(
        &self,
        field: TransferField,
        transfer: &TransferLimits,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(limit) = transfer.bandwidth(field) else {
            return div();
        };
        let Some((kb_id, mb_id)) = unit_ids(field) else {
            return div();
        };
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(4.0))
            .child(number_field(&limit.input, field, self.saving, self.theme))
            .child(self.unit_button(field, kb_id, BandwidthUnit::Kb, limit.unit, cx))
            .child(self.unit_button(field, mb_id, BandwidthUnit::Mb, limit.unit, cx))
    }

    /// One half of the unit toggle of a bandwidth limit.
    fn unit_button(
        &self,
        field: TransferField,
        id: &'static str,
        unit: BandwidthUnit,
        current: BandwidthUnit,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let colors = self.theme.colors;
        let active = current == unit;
        let label = match unit {
            BandwidthUnit::Kb => "KB/s",
            BandwidthUnit::Mb => "MB/s",
        };
        let aria = self.text(cx, keys::general::SFTP_BANDWIDTH_UNIT);
        let mut button = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .items_center()
            .justify_center()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .border(px(1.0))
            .border_color(hsla(
                if active {
                    colors.primary
                } else {
                    colors.border
                },
                1.0,
            ))
            .bg(hsla(colors.primary, if active { 0.1 } else { 0.0 }))
            .cursor_pointer()
            .role(Role::Button)
            .aria_selected(active)
            .aria_label(aria)
            .on_click(
                cx.listener(move |this, _, window, cx| this.switch_unit(field, unit, window, cx)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .font_weight(if active {
                        FontWeight(500.0)
                    } else {
                        FontWeight(400.0)
                    })
                    .text_color(hsla(
                        if active {
                            colors.primary
                        } else {
                            colors.foreground
                        },
                        1.0,
                    ))
                    .child(label),
            );
        if !active {
            button = button.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        button.test_support()
    }

    /// Creates the transfer-limit fields the first time the page renders.
    fn ensure_transfer_limits(
        &mut self,
        values: &GeneralValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.transfer.is_none() {
            self.transfer = Some(TransferLimits::new(values, window, cx));
        }
        if let Some(transfer) = self.transfer.as_mut() {
            transfer.sync(values, window, cx);
        }
    }

    /// Focuses the field a settings search result names.
    ///
    /// The fields exist only after a render, so a result that names one
    /// creates it first; the whole draft is selected so the next typed digit
    /// replaces the saved value instead of appending to it.
    pub(super) fn focus_transfer_limit(
        &mut self,
        title: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(field) = self.transfer_field(title, cx) else {
            return false;
        };
        self.ensure_transfer_limits(&self.values(cx), window, cx);
        let Some(transfer) = self.transfer.as_ref() else {
            return false;
        };
        transfer.input(field).update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
        true
    }

    /// The field a translated search title names, if it names one.
    fn transfer_field(&self, title: &str, cx: &App) -> Option<TransferField> {
        [
            (
                keys::general::SFTP_TRANSFER_PARALLELISM,
                TransferField::Parallelism,
            ),
            (
                keys::general::SFTP_MAX_CONCURRENT_TRANSFERS,
                TransferField::MaxConcurrentTransfers,
            ),
            (keys::general::SFTP_UPLOAD_LIMIT, TransferField::Upload),
            (keys::general::SFTP_DOWNLOAD_LIMIT, TransferField::Download),
            (
                keys::general::SFTP_DELETE_COMMAND_THRESHOLD,
                TransferField::DeleteCommandThreshold,
            ),
        ]
        .into_iter()
        .find(|(key, _)| self.text(cx, *key) == title)
        .map(|(_, field)| field)
    }

    /// Commits one field when the user presses Enter or leaves it.
    fn commit_transfer_limit(
        &mut self,
        field: TransferField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.saving {
            return;
        }
        match field {
            TransferField::Parallelism => self.commit_parallelism(window, cx),
            TransferField::MaxConcurrentTransfers => self.commit_max_concurrent(window, cx),
            TransferField::DeleteCommandThreshold => {
                self.commit_delete_command_threshold(window, cx);
            }
            TransferField::Upload | TransferField::Download => {
                self.commit_bandwidth(field, window, cx);
            }
        }
    }

    /// Saves the channel count, clamped to the accepted range.
    ///
    /// Text that is not a number restores the saved count and writes nothing,
    /// and a count that normalizes to the saved one skips the write.
    fn commit_parallelism(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.config.read(cx).config().sftp_transfer_parallelism;
        let Some(transfer) = self.transfer.as_ref() else {
            return;
        };
        let input = transfer.parallelism.clone();
        let draft = input.read(cx).value().to_string();
        let Ok(parsed) = draft.trim().parse::<u16>() else {
            write_text(&input, saved.to_string(), window, cx);
            return;
        };
        let range = SFTP_TRANSFER_PARALLELISM_RANGE;
        let normalized = parsed.clamp(*range.start(), *range.end());
        write_text(&input, normalized.to_string(), window, cx);
        if normalized == saved {
            return;
        }
        self.save_edit(
            GeneralSettingsEdit {
                sftp_transfer_parallelism: Some(normalized),
                ..GeneralSettingsEdit::default()
            },
            cx,
        );
    }

    /// Saves the per-tab concurrent transfer file count, clamped to the accepted range.
    fn commit_max_concurrent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.config.read(cx).config().sftp_max_concurrent_transfers;
        let Some(transfer) = self.transfer.as_ref() else {
            return;
        };
        let input = transfer.max_concurrent.clone();
        let draft = input.read(cx).value().to_string();
        let Ok(parsed) = draft.trim().parse::<u16>() else {
            write_text(&input, saved.to_string(), window, cx);
            return;
        };
        let range = SFTP_MAX_CONCURRENT_TRANSFERS_RANGE;
        let normalized = parsed.clamp(*range.start(), *range.end());
        write_text(&input, normalized.to_string(), window, cx);
        if normalized == saved {
            return;
        }
        self.save_edit(
            GeneralSettingsEdit {
                sftp_max_concurrent_transfers: Some(normalized),
                ..GeneralSettingsEdit::default()
            },
            cx,
        );
    }

    /// Saves the delete-command threshold, clamped to the accepted range.
    ///
    /// Text that is not a number restores the saved threshold and writes
    /// nothing, and a threshold that normalizes to the saved one skips the
    /// write.
    fn commit_delete_command_threshold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.config.read(cx).config().sftp_delete_command_threshold;
        let Some(transfer) = self.transfer.as_ref() else {
            return;
        };
        let input = transfer.delete_command_threshold.clone();
        let draft = input.read(cx).value().to_string();
        let Ok(parsed) = draft.trim().parse::<u32>() else {
            write_text(&input, saved.to_string(), window, cx);
            return;
        };
        let range = SFTP_DELETE_COMMAND_THRESHOLD_RANGE;
        let normalized = parsed.clamp(*range.start(), *range.end());
        write_text(&input, normalized.to_string(), window, cx);
        if normalized == saved {
            return;
        }
        self.save_edit(
            GeneralSettingsEdit {
                sftp_delete_command_threshold: Some(normalized),
                ..GeneralSettingsEdit::default()
            },
            cx,
        );
    }

    /// Saves a bandwidth limit from the field's draft.
    ///
    /// An untouched display of the stored rate must not re-save it: 100 KiB/s
    /// shown as `0.1` MB/s would otherwise become 102 KiB/s. Text that is not
    /// a number restores the saved rate, and a rate that rounds back to the
    /// saved one only normalizes the draft.
    fn commit_bandwidth(
        &mut self,
        field: TransferField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.bandwidth_limit(field, cx);
        let Some(limit) = self.transfer.as_ref().and_then(|t| t.bandwidth(field)) else {
            return;
        };
        let unit = limit.unit;
        let input = limit.input.clone();
        let draft = input.read(cx).value().to_string();
        if draft == format_limit(saved, unit) {
            return;
        }
        let Some(kib) = parse_limit(&draft, unit) else {
            write_text(&input, format_limit(saved, unit), window, cx);
            return;
        };
        if kib == saved {
            write_text(&input, format_limit(saved, unit), window, cx);
            return;
        }
        self.save_bandwidth_limit(field, kib, cx);
    }

    /// Switches a bandwidth field's unit, converting the draft in place.
    ///
    /// Switching units keeps the rate and only changes how it reads, so it
    /// never writes; the text converts through the saved rate when the draft
    /// is not a number.
    fn switch_unit(
        &mut self,
        field: TransferField,
        unit: BandwidthUnit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let saved = self.bandwidth_limit(field, cx);
        let Some(limit) = self.transfer.as_mut().and_then(|t| t.bandwidth_mut(field)) else {
            return;
        };
        if limit.unit == unit {
            return;
        }
        let draft = limit.input.read(cx).value().to_string();
        let kib = parse_limit(&draft, limit.unit).unwrap_or(saved);
        limit.unit = unit;
        write_text(&limit.input, format_limit(kib, unit), window, cx);
        cx.notify();
    }

    /// The stored KiB/s one bandwidth field shows.
    fn bandwidth_limit(&self, field: TransferField, cx: &App) -> u32 {
        let config = self.config.read(cx).config();
        match field {
            TransferField::Upload => config.sftp_upload_limit_kib,
            TransferField::Download => config.sftp_download_limit_kib,
            // Non-bandwidth fields have no bandwidth draft of their own.
            TransferField::Parallelism
            | TransferField::MaxConcurrentTransfers
            | TransferField::DeleteCommandThreshold => 0,
        }
    }

    /// Saves one bandwidth cap through the shared General settings write.
    fn save_bandwidth_limit(&mut self, field: TransferField, kib: u32, cx: &mut Context<Self>) {
        let mut edit = GeneralSettingsEdit::default();
        match field {
            TransferField::Upload => edit.sftp_upload_limit_kib = Some(kib),
            TransferField::Download => edit.sftp_download_limit_kib = Some(kib),
            TransferField::Parallelism
            | TransferField::MaxConcurrentTransfers
            | TransferField::DeleteCommandThreshold => return,
        }
        self.save_edit(edit, cx);
    }
}

/// The numeric input of one transfer field.
fn number_field(
    state: &Entity<InputState>,
    field: TransferField,
    disabled: bool,
    theme: Theme,
) -> impl IntoElement {
    let id = field.input_id();
    input(
        state,
        InputOptions {
            disabled,
            theme: Some(theme),
            ..InputOptions::default()
        },
    )
    .id(id)
    .debug_selector(move || id.to_string())
    .w(px(NUMBER_FIELD_WIDTH))
    .test_support()
}

/// The debug selectors of a bandwidth field's KB/s and MB/s buttons.
fn unit_ids(field: TransferField) -> Option<(&'static str, &'static str)> {
    match field {
        TransferField::Upload => Some((SFTP_UPLOAD_UNIT_KB_ID, SFTP_UPLOAD_UNIT_MB_ID)),
        TransferField::Download => Some((SFTP_DOWNLOAD_UNIT_KB_ID, SFTP_DOWNLOAD_UNIT_MB_ID)),
        // Non-bandwidth fields have no unit, so their rows never build a button.
        TransferField::Parallelism
        | TransferField::MaxConcurrentTransfers
        | TransferField::DeleteCommandThreshold => None,
    }
}

/// Test access to the three fields the page commits.
#[cfg(test)]
impl GeneralSetting {
    /// One field's draft text, or `None` before the page rendered.
    pub(crate) fn transfer_text(&self, field: TransferField, cx: &App) -> Option<String> {
        self.transfer
            .as_ref()
            .map(|transfer| transfer.input(field).read(cx).value().to_string())
    }

    /// One bandwidth field's unit, or `None` for the channel count.
    pub(crate) fn transfer_unit(&self, field: TransferField, _cx: &App) -> Option<BandwidthUnit> {
        self.transfer
            .as_ref()
            .and_then(|transfer| transfer.bandwidth(field))
            .map(|limit| limit.unit)
    }

    /// One field's focus handle, for the search-focus assertions.
    pub(crate) fn transfer_focus(
        &self,
        field: TransferField,
        cx: &App,
    ) -> Option<gpui_kit::FocusHandle> {
        self.transfer
            .as_ref()
            .map(|transfer| transfer.input(field).read(cx).focus_handle(cx).clone())
    }
}
