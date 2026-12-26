use gpui_kit::{
    Bounds, ClickEvent, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, StyleRefinement, Styled, accesskit,
};

use super::*;

#[cfg(test)]
mod tests;

pub(super) fn card(theme: Theme) -> Div {
    let colors = theme.colors;
    let alpha = theme.card_alpha();
    div()
        .p(px(14.0))
        .rounded(px(8.0))
        .border(px(1.0))
        .border_color(hsla(colors.border, if alpha < 1.0 { 0.55 } else { 1.0 }))
        .bg(hsla(colors.card, alpha))
        .text_color(hsla(colors.card_foreground, 1.0))
}

pub(super) fn card_heading(theme: Theme, title: String, description: String) -> Div {
    let colors = theme.colors;
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(18.0))
                .font_weight(FontWeight(600.0))
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(hsla(colors.muted_foreground, 1.0))
                .child(description),
        )
}

pub(super) fn label(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .font_weight(FontWeight(500.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

pub(super) fn hint(theme: Theme, text: String) -> Div {
    let colors = theme.colors;
    div()
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child(text)
}

pub(super) fn field(theme: Theme, label_text: String, control: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(label(theme, label_text))
        .child(control)
}

pub(super) fn text_input(
    theme: Theme,
    state: &Entity<InputState>,
    unavailable: bool,
) -> AnyElement {
    input(
        state,
        InputOptions {
            theme: Some(theme),
            disabled: unavailable,
            ..InputOptions::default()
        },
    )
    .into_any_element()
}

pub(super) fn read_only_path(theme: Theme, value: String) -> Div {
    let colors = theme.colors;
    div()
        .h(px(32.0))
        .w_full()
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(colors.input, 1.0))
        .text_size(px(11.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .truncate()
        .child(value)
}

pub(super) fn loading_text(theme: Theme) -> Div {
    let colors = theme.colors;
    div()
        .text_size(px(12.0))
        .text_color(hsla(colors.muted_foreground, 1.0))
        .child("Loading…")
}

pub(super) fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub(super) fn format_timestamp(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp_millis(timestamp)
        .map(|value| value.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

pub(super) fn action_button(
    theme: Theme,
    id: impl Into<ElementId>,
    label_text: String,
    variant: Variant,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(
        &mut DataMigrationSetting,
        &mut gpui_kit::Window,
        &mut Context<DataMigrationSetting>,
    ) + 'static,
) -> impl Styled + IntoElement {
    let button = action_button_element(theme, id, label_text, variant, disabled);
    let button = attach_enabled_click(button, disabled, || {
        cx.listener(move |this, _, window, cx| on_click(this, window, cx))
    });
    DisabledSemantics::new(button, disabled)
}

fn action_button_element(
    theme: Theme,
    id: impl Into<ElementId>,
    label_text: String,
    variant: Variant,
    disabled: bool,
) -> Stateful<Div> {
    let id = id.into();
    let selector = id.to_string();
    button(
        id,
        label_text.clone(),
        variant,
        ButtonSize::Sm,
        ButtonState {
            disabled,
            ..ButtonState::default()
        },
        theme,
    )
    .debug_selector(move || selector)
    .role(Role::Button)
    .aria_label(label_text)
}

/// Registers the click handler only while the button is enabled.
fn attach_enabled_click<F>(
    button: Stateful<Div>,
    disabled: bool,
    listener: impl FnOnce() -> F,
) -> Stateful<Div>
where
    F: Fn(&ClickEvent, &mut gpui_kit::Window, &mut App) + 'static,
{
    if disabled {
        button
    } else {
        button.on_click(listener())
    }
}

/// Marks the wrapped element's accessibility node disabled without changing its visuals.
struct DisabledSemantics<E> {
    inner: E,
    disabled: bool,
}

impl<E> DisabledSemantics<E> {
    fn new(inner: E, disabled: bool) -> Self {
        Self { inner, disabled }
    }
}

impl<E: Styled> Styled for DisabledSemantics<E> {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl<E: Element> IntoElement for DisabledSemantics<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: Element> Element for DisabledSemantics<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut gpui_kit::Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut gpui_kit::Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut gpui_kit::Window,
        cx: &mut App,
    ) {
        self.inner
            .paint(id, inspector, bounds, layout, prepaint, window, cx)
    }

    fn a11y_role(&self) -> Option<Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
        if self.disabled {
            node.set_disabled();
        }
    }

    fn a11y_synthetic_children(
        &mut self,
        prepaint: &mut Self::PrepaintState,
        builder: &mut gpui_kit::A11ySubtreeBuilder,
    ) {
        self.inner.a11y_synthetic_children(prepaint, builder)
    }
}

pub(super) fn category_chip(
    theme: Theme,
    id: String,
    label_text: String,
    checked: bool,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(&mut DataMigrationSetting, &mut Window, &mut Context<DataMigrationSetting>)
    + 'static,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id.clone())
        .debug_selector(move || id.clone())
        .min_h(px(34.0))
        .px(px(10.0))
        .py(px(6.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(if checked { colors.ring } else { colors.border }, 1.0))
        .when(checked, |chip| chip.bg(hsla(colors.primary, 0.08)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(checked)
        .aria_label(label_text.clone())
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .child(
            div()
                .size(px(14.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.0))
                .border(px(1.0))
                .border_color(hsla(
                    if checked {
                        colors.primary
                    } else {
                        colors.input
                    },
                    1.0,
                ))
                .when(checked, |check| {
                    check.bg(hsla(colors.primary, 1.0)).child(
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(colors.primary_foreground, 1.0))
                            .child("✓"),
                    )
                }),
        )
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.0))
                .child(label_text),
        )
}

pub(super) fn frequency_chips(
    theme: Theme,
    selected: &str,
    labels: [(&'static str, String); 3],
    cx: &mut Context<DataMigrationSetting>,
    on_select: impl Fn(&mut DataMigrationSetting, &'static str, &mut Context<DataMigrationSetting>)
    + Clone
    + 'static,
) -> AnyElement {
    let colors = theme.colors;
    let mut row = div().flex().gap(px(4.0));
    for (value, label) in labels {
        let checked = selected == value;
        let id = format!("settings-data-migration-frequency-{value}");
        row = row.child(
            div()
                .id(id.clone())
                .debug_selector(move || id.clone())
                .h(px(30.0))
                .px(px(9.0))
                .flex()
                .items_center()
                .rounded(px(6.0))
                .border(px(1.0))
                .border_color(hsla(if checked { colors.ring } else { colors.border }, 1.0))
                .when(checked, |chip| chip.bg(hsla(colors.primary, 0.1)))
                .cursor_pointer()
                .role(Role::Button)
                .aria_selected(checked)
                .on_click({
                    let on_select = on_select.clone();
                    cx.listener(move |this, _, _, cx| on_select(this, value, cx))
                })
                .child(label),
        );
    }
    row.into_any_element()
}

fn choice_chip_shell(
    theme: Theme,
    id: &'static str,
    label: String,
    checked: bool,
    disabled: bool,
) -> Stateful<Div> {
    let colors = theme.colors;
    div()
        .id(id)
        .debug_selector(move || id.to_string())
        .h(px(30.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(if checked { colors.ring } else { colors.border }, 1.0))
        .when(checked, |chip| chip.bg(hsla(colors.primary, 0.1)))
        .when(disabled, |chip| chip.opacity(0.5))
        .cursor_pointer()
        .role(Role::Button)
        .aria_selected(checked)
        .aria_label(label.clone())
        .child(label)
}

pub(super) fn choice_chip(
    theme: Theme,
    id: &'static str,
    label: String,
    checked: bool,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(&mut DataMigrationSetting, &mut Context<DataMigrationSetting>) + 'static,
) -> AnyElement {
    choice_chip_shell(theme, id, label, checked, disabled)
        .on_click(cx.listener(move |this, _, _, cx| {
            if !disabled {
                on_click(this, cx);
            }
        }))
        .into_any_element()
}

pub(super) fn choice_chip_with_window(
    theme: Theme,
    id: &'static str,
    label: String,
    checked: bool,
    disabled: bool,
    cx: &mut Context<DataMigrationSetting>,
    on_click: impl Fn(
        &mut DataMigrationSetting,
        &mut gpui_kit::Window,
        &mut Context<DataMigrationSetting>,
    ) + 'static,
) -> AnyElement {
    choice_chip_shell(theme, id, label, checked, disabled)
        .on_click(cx.listener(move |this, _, window, cx| {
            if !disabled {
                on_click(this, window, cx);
            }
        }))
        .into_any_element()
}
