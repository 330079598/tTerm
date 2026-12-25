//! One Tab Appearance row whose trailing control is a switch.
//!
//! The icon switches and the hover tooltip switch only differ in the labels and
//! the setter, so they share this row instead of repeating the reference page's
//! measurements in each view.

use gpui_kit::{
    Context, Div, FocusHandle, InteractiveElement as _, IntoElement as _, Stateful, Styled as _,
};
use tterm_ui::components::settings_layout::{SettingsRowSpec, settings_row};
use tterm_ui::components::switch::{SwitchState, switch};
use tterm_ui::tokens::ui_scale::UiTypography;

use super::TabAppearanceSetting;

/// One row whose trailing control is a switch.
pub(super) struct SwitchRow {
    /// The debug selector of the row.
    pub(super) row_id: &'static str,
    /// The debug selector of the switch inside it.
    pub(super) switch_id: &'static str,
    pub(super) title: String,
    pub(super) description: String,
    pub(super) checked: bool,
    /// The handle the row's search result focuses.
    pub(super) focus: FocusHandle,
    /// The section method that saves the switch's next value.
    pub(super) setter: fn(&mut TabAppearanceSetting, bool, &mut Context<TabAppearanceSetting>),
}

impl TabAppearanceSetting {
    /// Renders one switch row, disabled while a write is in flight.
    pub(super) fn switch_row(
        &self,
        row: SwitchRow,
        typography: UiTypography,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let SwitchRow {
            row_id,
            switch_id,
            title,
            description,
            checked,
            focus,
            setter,
        } = row;
        let label = title.clone();
        let entity = cx.entity().downgrade();
        let control = switch(
            switch_id,
            SwitchState {
                checked,
                disabled: self.saving,
                ..SwitchState::default()
            },
            self.theme,
            move |next, _, _, app| {
                let _ = entity.update(app, |this, cx| setter(this, next, cx));
            },
        )
        .track_focus(&focus)
        .flex_shrink_0()
        .debug_selector(move || switch_id.to_string())
        .accessibility_label(label);
        settings_row(SettingsRowSpec {
            id: row_id,
            title,
            description: Some(description),
            icon: None,
            action: Some(control.into_any_element()),
            body: None,
            theme: self.theme,
            typography,
        })
    }
}
