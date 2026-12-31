//! Rendering for the About modal: the header, the acknowledgements and the
//! footer.
//!
//! The dialog has no license list. It shows the projects the application is
//! built on and sends every click through the entity's opener, so a failure
//! paints a message inside the card rather than a toast nobody can see behind
//! the scrim.

use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::{
    Div, FontWeight, MouseButton, ObjectFit, Role, StatefulInteractiveElement, TestSupportExt as _,
    div, img, px,
};
use tterm_core::i18n::keys;
use tterm_ui::components::animated_icon::AnimatedIconExt as _;
use tterm_ui::components::button::{ButtonSize, ButtonState, Variant, button};
use tterm_ui::components::icons::{ARROW_UP_RIGHT, FOLDER_OPEN, GITHUB, TRIANGLE_ALERT, X, icon};
use tterm_ui::components::scrollbar::ScrollContainer;
use tterm_ui::components::surface::{
    modal_border, modal_foreground, modal_scrim, modal_shadow, modal_surface, modal_viewport_frame,
};
use tterm_ui::tokens::gpui::hsla;

use super::projects::{PROJECTS, Project, REPOSITORY_URL};
use super::*;

/// The card's width, Tauri's `sm:max-w-xl` (36rem).
const CARD_WIDTH: f32 = 576.0;
/// A card taller than the window scrolls its list instead of growing.
const CARD_MAX_HEIGHT: f32 = 680.0;
const CARD_PADDING: f32 = 24.0;
const CARD_RADIUS: f32 = 8.0;
/// The header icon, `size-14` in the reference page.
const ICON_SIZE: f32 = 56.0;
/// Only the acknowledgements scroll, so the header and the footer stay put.
const LIST_MAX_HEIGHT: f32 = 300.0;
/// The title, subtitle and version lines, which tests read by their labels.
const TITLE_ID: &str = "about-dialog-title";
const SUBTITLE_ID: &str = "about-dialog-subtitle";
const VERSION_ID: &str = "about-dialog-version";
/// The acknowledgements list, which the layout tests find.
const LIST_ID: &str = "about-dialog-acknowledgements";

impl AboutDialog {
    /// The centred scrim and card, or nothing while the dialog is closed.
    pub(crate) fn element(&self) -> Option<AnyElement> {
        if !self.open {
            return None;
        }
        Some(
            div()
                .id(OVERLAY_ID)
                .debug_selector(|| OVERLAY_ID.to_string())
                .absolute()
                .inset_0()
                .occlude()
                .bg(modal_scrim(self.theme))
                .on_mouse_down(MouseButton::Left, {
                    let this = self.this.clone();
                    move |_, window, cx| {
                        let _ = this.update(cx, |dialog, cx| dialog.close(window, cx));
                    }
                })
                .capture_key_down({
                    let this = self.this.clone();
                    move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |dialog, cx| {
                            if dialog.handle_key_down(event, window, cx) {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        });
                    }
                })
                .child(modal_viewport_frame(self.card()))
                .test_support()
                .into_any_element(),
        )
    }

    /// The dialog's card, trapping focus and the keyboard while it is open.
    fn card(&self) -> impl IntoElement {
        let card = div()
            .id(DIALOG_ID)
            .debug_selector(|| DIALOG_ID.to_string())
            .role(Role::Dialog)
            .relative()
            .flex()
            .flex_col()
            .w(px(CARD_WIDTH))
            .max_w_full()
            .min_w_0()
            .max_h(px(CARD_MAX_HEIGHT))
            .min_h_0()
            .gap(px(16.0))
            .p(px(CARD_PADDING))
            .rounded(px(CARD_RADIUS))
            .border(px(1.0))
            .border_color(modal_border(self.theme, false))
            .bg(modal_surface(self.theme))
            .text_color(modal_foreground(self.theme))
            .shadow(modal_shadow(self.theme))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.header())
            .child(self.acknowledgements())
            .children(self.error_banner())
            .child(self.footer())
            .test_support();
        // The trap is the card's parent so the card keeps its own place in the
        // element tree, which is what the layout tests find it by.
        div()
            .max_w_full()
            .max_h_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(card)
            .focus_trap(TRAP_ID, &self.focus)
    }

    /// The icon, the application's name, its subtitle and its version.
    fn header(&self) -> Div {
        let colors = self.theme.colors;
        let title = self.text(keys::APP_TITLE);
        let subtitle = self.text(keys::APP_SUBTITLE);
        let version = self.text_args(
            keys::about::APP_VERSION,
            &[("version", ArgumentValue::Text(self.version.as_ref()))],
        );
        let close_label = self.text(keys::COMMON_CLOSE);
        let close = button(
            CLOSE_ID,
            "",
            Variant::Ghost,
            ButtonSize::IconXs,
            ButtonState::default(),
            self.theme,
        )
        .debug_selector(|| CLOSE_ID.to_string())
        .role(Role::Button)
        .aria_label(close_label)
        .on_click({
            let this = self.this.clone();
            move |_, window, cx| {
                let _ = this.update(cx, |dialog, cx| dialog.close(window, cx));
            }
        })
        .action_icon(X, hsla(colors.muted_foreground, 1.0), 14.0)
        .test_support();
        div()
            .flex()
            .items_start()
            .gap(px(16.0))
            .child(self.app_icon())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id(TITLE_ID)
                            .text_size(px(16.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight(600.0))
                            .aria_label(title.clone())
                            .child(title)
                            .test_support(),
                    )
                    .child(
                        div()
                            .id(SUBTITLE_ID)
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .aria_label(subtitle.clone())
                            .child(subtitle)
                            .test_support(),
                    )
                    .child(
                        div()
                            .id(VERSION_ID)
                            .font_family("monospace")
                            .text_size(px(12.0))
                            .line_height(px(16.0))
                            .text_color(hsla(colors.muted_foreground, 1.0))
                            .aria_label(version.clone())
                            .child(version)
                            .test_support(),
                    ),
            )
            .child(div().flex_none().child(close))
    }

    /// The embedded application icon, decoded once when the dialog was built.
    fn app_icon(&self) -> Div {
        div()
            .flex_none()
            .w(px(ICON_SIZE))
            .h(px(ICON_SIZE))
            .rounded(px(12.0))
            .overflow_hidden()
            .child(
                img(Arc::clone(&self.icon))
                    .size(px(ICON_SIZE))
                    .object_fit(ObjectFit::Contain),
            )
    }

    /// The heading, its description and the scrollable list of projects.
    fn acknowledgements(&self) -> Div {
        let colors = self.theme.colors;
        let heading = self.text(keys::about::ACKNOWLEDGEMENTS);
        let description = self.text(keys::about::ACKNOWLEDGEMENTS_DESC);
        let mut list = div()
            .id(LIST_ID)
            .debug_selector(|| LIST_ID.to_string())
            .flex()
            .flex_col()
            .gap(px(4.0))
            .max_h(px(LIST_MAX_HEIGHT));
        for (row, pair) in PROJECTS.chunks(2).enumerate() {
            let mut cards = div().flex().gap(px(4.0));
            for (offset, project) in pair.iter().enumerate() {
                cards = cards.child(self.acknowledgement_card(row * 2 + offset, project));
            }
            list = list.child(cards);
        }
        let list =
            ScrollContainer::with_vertical_scrollbar("about-dialog-acknowledgements-scroll", list);
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(16.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(18.0))
                    .font_weight(FontWeight(500.0))
                    .child(heading),
            )
            .child(
                div()
                    .whitespace_normal()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .child(list)
    }

    /// One project card: its name, the link arrow and what it does.
    fn acknowledgement_card(&self, index: usize, project: &Project) -> impl IntoElement {
        let colors = self.theme.colors;
        let id = format!("{ACKNOWLEDGEMENT_PREFIX}{index}");
        let name = project.name.to_string();
        let description = self.text(project.description);
        let url = project.url;
        // The arrow only shows while the card is hovered, the way the
        // reference reveals its link affordance.
        let group = format!("about-acknowledgement-{index}");
        let reveal = group.clone();
        let tooltip = url.to_string();
        div()
            .id(id.clone())
            .debug_selector(move || id)
            .group(group)
            .flex()
            .flex_1()
            .flex_col()
            .items_start()
            .min_w_0()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(name.clone())
            .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
            .on_click({
                let this = self.this.clone();
                move |_, _, cx| {
                    let _ = this.update(cx, |dialog, cx| dialog.launch_url(url, cx));
                }
            })
            .hover(|style| style.bg(hsla(colors.muted, 0.6)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .font_weight(FontWeight(500.0))
                            .child(name),
                    )
                    .child(
                        div()
                            .flex_none()
                            .opacity(0.0)
                            .group_hover(reveal, |style| style.opacity(1.0))
                            .child(icon(
                                ARROW_UP_RIGHT,
                                hsla(colors.muted_foreground, 1.0),
                                14.0,
                            )),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(hsla(colors.muted_foreground, 1.0))
                    .child(description),
            )
            .test_support()
    }

    /// The footer's buttons: the repository link and the crash report folder.
    fn footer(&self) -> Div {
        let colors = self.theme.colors;
        let crash_reports = self.text(keys::about::CRASH_REPORTS);
        div()
            .flex()
            .items_center()
            .justify_between()
            .border_t(px(1.0))
            .border_color(hsla(colors.border, 1.0))
            .pt(px(16.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        button(
                            GITHUB_ID,
                            "",
                            Variant::Ghost,
                            ButtonSize::Sm,
                            ButtonState::default(),
                            self.theme,
                        )
                        .debug_selector(|| GITHUB_ID.to_string())
                        .role(Role::Button)
                        .aria_label("GitHub")
                        .on_click({
                            let this = self.this.clone();
                            move |_, _, cx| {
                                let _ = this.update(cx, |dialog, cx| {
                                    dialog.launch_url(REPOSITORY_URL, cx);
                                });
                            }
                        })
                        .action_icon(GITHUB, hsla(colors.foreground, 1.0), 16.0)
                        .child("GitHub")
                        .test_support(),
                    )
                    .child(
                        // The folder holds the reports a GitHub issue asks
                        // for, so the button opens it instead of uploading
                        // anything.
                        button(
                            CRASH_REPORTS_ID,
                            "",
                            Variant::Ghost,
                            ButtonSize::Sm,
                            ButtonState::default(),
                            self.theme,
                        )
                        .debug_selector(|| CRASH_REPORTS_ID.to_string())
                        .role(Role::Button)
                        .aria_label(crash_reports.clone())
                        .on_click({
                            let this = self.this.clone();
                            move |_, _, cx| {
                                let _ = this.update(cx, |dialog, cx| {
                                    dialog.open_crash_reports(cx);
                                });
                            }
                        })
                        .action_icon(FOLDER_OPEN, hsla(colors.foreground, 1.0), 16.0)
                        .child(crash_reports)
                        .test_support(),
                    ),
            )
    }

    /// The reason the last open failed, when one did.
    fn error_banner(&self) -> Option<AnyElement> {
        let error = self.error.as_deref()?;
        let colors = self.theme.colors;
        Some(
            div()
                .id(ERROR_ID)
                .debug_selector(|| ERROR_ID.to_string())
                .role(Role::Alert)
                .aria_label(error.to_string())
                .flex()
                .items_start()
                .gap(px(8.0))
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(colors.destructive, 0.4))
                .bg(hsla(colors.destructive, 0.1))
                .px(px(12.0))
                .py(px(8.0))
                .child(div().flex_none().child(icon(
                    TRIANGLE_ALERT,
                    hsla(colors.destructive, 1.0),
                    14.0,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(12.0))
                        .line_height(px(16.0))
                        .text_color(hsla(colors.destructive, 1.0))
                        .child(error.to_string()),
                )
                .test_support()
                .into_any_element(),
        )
    }
}
