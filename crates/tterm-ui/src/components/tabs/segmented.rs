//! Wrapping page tabs and compact single-choice controls.

use gpui_kit::base::Button;
use gpui_kit::prelude::*;
use gpui_kit::{
    App, ClickEvent, FontWeight, IntoElement, MouseButton, RenderOnce, Role, Window, div, px,
};

use crate::components::icons::icon;
use crate::components::surface::{css_color, shadow_sm};
use crate::tokens::theme::Theme;
use crate::tokens::ui_scale::UiTypography;

const KEY_CONTEXT: &str = "SegmentedControl";

/// A single choice. The caller owns the selection and any disabled state.
pub struct Segment {
    id: String,
    label: String,
    selected: bool,
    disabled: bool,
    icon: Option<&'static [u8]>,
    count: Option<usize>,
}

impl Segment {
    /// The ID also identifies this choice to the UI test harness.
    pub fn new(id: impl Into<String>, label: String, selected: bool) -> Self {
        Self {
            id: id.into(),
            label,
            selected,
            disabled: false,
            icon: None,
            count: None,
        }
    }

    /// Skips activation and keyboard traversal while disabled.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a leading icon and a count when there are matching items.
    pub fn with_count(mut self, icon: &'static [u8], count: usize) -> Self {
        self.icon = Some(icon);
        self.count = (count > 0).then_some(count);
        self
    }
}

#[derive(Clone, Copy)]
enum Size {
    Standard,
    Compact,
    Toolbar,
}

/// A themed group of native buttons. Long groups wrap between buttons.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: &'static str,
    theme: Theme,
    typography: UiTypography,
    size: Size,
    options: Vec<(Segment, Button)>,
}

impl SegmentedControl {
    /// Navigation between views, with a 36 px minimum row height.
    pub fn standard(id: &'static str, theme: Theme, typography: UiTypography) -> Self {
        Self {
            id,
            theme,
            typography,
            size: Size::Standard,
            options: Vec::new(),
        }
    }

    /// In-place filters and settings, with a 30 px minimum row height.
    pub fn compact(id: &'static str, theme: Theme, typography: UiTypography) -> Self {
        Self {
            size: Size::Compact,
            ..Self::standard(id, theme, typography)
        }
    }

    /// Single-line page tabs for a scrollable toolbar that keeps focus on the workspace.
    pub fn toolbar(id: &'static str, theme: Theme) -> Self {
        Self {
            size: Size::Toolbar,
            ..Self::standard(id, theme, UiTypography::default())
        }
    }

    /// Lets ancestor dialogs defer their Enter shortcut to a focused option.
    pub fn has_focus(window: &Window) -> bool {
        window
            .context_stack()
            .iter()
            .any(|context| context.contains(KEY_CONTEXT))
    }

    /// Appends a choice with the same activation handler for mouse and keyboard.
    pub fn option(
        mut self,
        segment: Segment,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        let button = Button::new(segment.id.clone()).on_click(on_click);
        self.options.push((segment, button));
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let colors = self.theme.colors;
        let toolbar = matches!(self.size, Size::Toolbar);
        let (metrics, height, padding, inset, radius, group_role, role) = match self.size {
            Size::Standard => {
                // Leave room for longer labels beside the settings sidebar.
                let padding = if window.viewport_size().width < px(840.0) {
                    10.0
                } else {
                    16.0
                };
                (
                    self.typography.body(),
                    30.0,
                    padding,
                    3.0,
                    8.0,
                    Role::TabList,
                    Role::Tab,
                )
            }
            Size::Toolbar => (
                (px(12.0), px(16.0)),
                28.0,
                8.0,
                2.0,
                6.0,
                Role::TabList,
                Role::Tab,
            ),
            Size::Compact => (
                self.typography.xs(),
                26.0,
                10.0,
                2.0,
                6.0,
                Role::Group,
                Role::Button,
            ),
        };
        let (font_size, line_height) = metrics;
        let height = (line_height.as_f32().ceil() + 10.0).max(height);
        let mut row = div()
            .id(self.id)
            .debug_selector(|| self.id.to_string())
            .role(group_role)
            .key_context(KEY_CONTEXT)
            .flex()
            .flex_none()
            .when(!toolbar, |row| row.flex_wrap().self_start().max_w_full())
            .p(px(inset))
            .gap(px(2.0))
            .rounded(px(radius))
            .bg(css_color(colors.muted, 1.0));
        for (item, button) in self.options {
            let foreground = css_color(
                if item.selected {
                    colors.foreground
                } else {
                    colors.muted_foreground
                },
                1.0,
            );
            let button = button
                .debug_selector(|| item.id)
                .role(role)
                .aria_selected(item.selected)
                .accessibility_label(item.label.clone())
                .disabled(item.disabled)
                .flex_none()
                .when(!toolbar, |b| b.max_w_full())
                .when(toolbar, |b| {
                    b.whitespace_nowrap()
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                })
                .min_h(px(height))
                .px(px(padding - 1.0))
                .gap(px(4.0))
                .rounded(px(radius - 2.0))
                .border_1()
                .border_color(gpui_kit::transparent_black())
                .focus_visible(|style| style.border_color(css_color(colors.ring, 1.0)))
                .text_size(font_size)
                .line_height(line_height)
                .font_weight(FontWeight::MEDIUM)
                .text_color(foreground)
                .when(item.disabled, |button| button.opacity(0.5))
                .when(item.selected, |button| {
                    button
                        .bg(css_color(colors.background, 1.0))
                        .shadow(shadow_sm(1.0))
                })
                .when(!item.selected && !item.disabled, |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(css_color(colors.background, 0.55)))
                })
                .when_some(item.icon, |button, data| {
                    button.child(icon(data, foreground, font_size.as_f32()))
                })
                .child(item.label)
                .when_some(item.count, |button, count| {
                    button.child(
                        div()
                            .text_size(self.typography.px(10.0))
                            .child(count.to_string()),
                    )
                });
            row = row.child(button);
        }
        row
    }
}
