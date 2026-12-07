//! The segmented choice rows the General page uses instead of the reference
//! page's selects: the SFTP start directory, the external upload mode, the
//! close behavior and the macOS background throttling mode.
//!
//! The markup lives here rather than in `view.rs` because that file is at its
//! size limit; only the rows that put a control beside their label stay there.

use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{Context, Div, FontWeight, Role, div, px};
use tterm_core::background::CloseBehavior;
use tterm_core::config::sftp_start_directory::SftpStartDirectory;
use tterm_core::i18n::language::Language;
use tterm_ui::components::icons::{CHECK, icon};
use tterm_ui::tokens::gpui::hsla;

use super::{FocusHandle, GeneralSetting};

/// One button of a segmented choice row.
pub(super) struct ChoiceOption {
    pub(super) id: &'static str,
    pub(super) label: String,
    pub(super) active: bool,
    pub(super) choice: Choice,
}

/// The save a choice button performs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Language(Language),
    SftpStartDirectory(SftpStartDirectory),
    ExternalUpload(&'static str),
    CloseBehavior(CloseBehavior),
    BackgroundThrottling(&'static str),
}

/// A labelled row whose control is one of several choice buttons.
pub(super) struct ControlRow<'a> {
    pub(super) label: String,
    pub(super) description: String,
    pub(super) focus: &'a FocusHandle,
    pub(super) options: Vec<ChoiceOption>,
}

impl GeneralSetting {
    /// The label, the choice buttons and the description under them.
    pub(super) fn control_row(&self, row: ControlRow<'_>, cx: &mut Context<Self>) -> Div {
        let mut segments = div()
            .flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .track_focus(row.focus);
        for option in row.options {
            segments = segments.child(self.segment(option, cx));
        }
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
                    .child(self.field_label(row.label))
                    .child(segments),
            )
            .child(self.field_description(row.description))
    }

    /// One choice button, with a check mark on the active one.
    fn segment(&self, option: ChoiceOption, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        let colors = self.theme.colors;
        let ChoiceOption {
            id,
            label,
            active,
            choice,
        } = option;
        let text = label.clone();
        let mut segment = div()
            .id(id)
            .debug_selector(move || id.to_string())
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .min_w_0()
            .px(px(12.0))
            .py(px(6.0))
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
            .aria_label(label)
            .on_click(cx.listener(move |this, _, _, cx| this.apply_choice(choice, cx)))
            .child(
                div()
                    .truncate()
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
                    .child(text),
            );
        if active {
            segment = segment.child(div().flex_shrink_0().child(icon(
                CHECK,
                hsla(colors.primary, 1.0),
                14.0,
            )));
        } else {
            segment = segment.hover(|style| style.bg(hsla(colors.muted, 0.6)));
        }
        segment.test_support()
    }
}
