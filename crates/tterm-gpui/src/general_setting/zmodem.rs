//! The ZMODEM section of the General page, between the SFTP and Startup
//! sections, matching `GeneralSettingsTab.tsx`: the auto-detect switch and the
//! download directory.
//!
//! The section lives here because `view.rs` is at its size limit; it reuses the
//! page's header and switch-row layout.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, div, px};
use tterm_core::i18n::keys;
use tterm_ui::components::icons::ARROW_DOWN_UP;
use tterm_ui::tokens::gpui::hsla;

use super::view::{SwitchRow, Toggle};
use super::{GeneralSetting, GeneralValues};

/// The ZMODEM section and the debug selector of its auto-detect switch.
pub(crate) const ZMODEM_SECTION_ID: &str = "settings-general-zmodem";
/// The debug selector of the ZMODEM auto-detect switch.
pub(crate) const ZMODEM_AUTO_DETECT_SWITCH_ID: &str = "settings-general-zmodem-auto-detect-switch";

impl GeneralSetting {
    /// The ZMODEM section: its heading, the auto-detect switch and the
    /// download directory row.
    pub(super) fn zmodem_section(
        &self,
        values: &GeneralValues,
        cx: &mut Context<Self>,
    ) -> impl gpui_kit::IntoElement {
        let colors = self.theme.colors;
        let section = div()
            .id(ZMODEM_SECTION_ID)
            .debug_selector(|| ZMODEM_SECTION_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(12.0))
            .child(self.header(
                ARROW_DOWN_UP,
                keys::general::ZMODEM_TITLE,
                Some(keys::general::ZMODEM_DESC),
                cx,
            ))
            .child(self.switch_row(
                SwitchRow {
                    switch_id: ZMODEM_AUTO_DETECT_SWITCH_ID,
                    label: self.text(cx, keys::general::ZMODEM_AUTO_DETECT),
                    description: self.text(cx, keys::general::ZMODEM_AUTO_DETECT_DESC),
                    checked: values.zmodem_auto_detect_enabled,
                    disabled: self.saving,
                    focus: &self.zmodem_auto_detect_focus,
                    toggle: Toggle::ZmodemAutoDetect,
                },
                cx,
            ))
            .child(self.zmodem_download_row(values, cx));
        section.test_support()
    }
}
