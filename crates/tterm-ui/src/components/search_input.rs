//! Reusable search field with an embedded magnifier, custom caret and optional
//! trailing clear button.

use crate::components::icons::{SEARCH, X, icon};
use crate::components::input::caret::caret_overlay;
use crate::components::input::field_fill;
use crate::tokens::gpui::hsla;
use crate::tokens::theme::Theme;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, Div, Entity, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    Role, StatefulInteractiveElement as _, Styled, Window, div, px,
};

/// Presentation options for a composed search field.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchInputOptions {
    pub theme: Theme,
    pub size: Size,
    /// Outer field height in logical pixels; defaults to 30 px.
    pub height: f32,
    /// Magnifier glyph size in logical pixels; defaults to 14 px.
    pub icon_size: f32,
    /// Horizontal outer padding in logical pixels; defaults to 10 px.
    pub padding_x: f32,
    pub focused: bool,
    pub disabled: bool,
    /// Optional id and debug selector placed on the inner `flex_1` input wrapper.
    pub input_id: Option<&'static str>,
    /// Optional accessible label passed directly to `Input::aria_label`.
    pub aria_label: Option<String>,
}

impl SearchInputOptions {
    /// Builds the default presentation for `theme`.
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            size: Size::Small,
            height: 30.0,
            icon_size: 14.0,
            padding_x: 10.0,
            focused: false,
            disabled: false,
            input_id: None,
            aria_label: None,
        }
    }
}

/// The boxed click handler run when a search field's clear button is pressed.
pub type SearchClearHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Optional clear button painted on the trailing edge of a search field.
pub struct SearchClearButton {
    pub id: &'static str,
    pub aria_label: String,
    pub on_click: SearchClearHandler,
}

/// Composes a search field around a shared [`InputState`].
///
/// The outer surface carries the border, fill and padding, while the input
/// itself is reset to fill the interior so the magnifier, text and optional
/// clear button stay vertically aligned at every height.
pub fn search_input(
    state: &Entity<InputState>,
    options: SearchInputOptions,
    clear: Option<SearchClearButton>,
) -> Div {
    let colors = options.theme.colors;
    let border = if options.focused {
        colors.ring
    } else {
        colors.input
    };

    let editor = Input::new(state)
        .disabled(options.disabled)
        .with_size(options.size)
        .appearance(false)
        .bordered(false)
        .focus_bordered(false)
        .size_full()
        .min_w_0()
        .p_0()
        .text_color(hsla(colors.foreground, 1.0))
        .when_some(options.aria_label, |input, label| input.aria_label(label));

    let wrapper = div()
        .relative()
        .h_full()
        .min_w_0()
        .flex_1()
        .flex()
        .items_center()
        .child(editor)
        .child(caret_overlay(state, options.theme, options.disabled));

    let middle = if let Some(id) = options.input_id {
        wrapper
            .id(id)
            .debug_selector(move || id.to_string())
            .into_any_element()
    } else {
        wrapper.into_any_element()
    };

    let mut row = div()
        .h(px(options.height))
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(options.padding_x))
        .rounded(px(6.0))
        .border(px(1.0))
        .border_color(hsla(border, 1.0))
        .bg(field_fill(options.theme))
        .when(options.disabled, |row| row.opacity(0.5))
        .child(div().flex_none().child(icon(
            SEARCH,
            hsla(colors.muted_foreground, 1.0),
            options.icon_size,
        )))
        .child(middle);

    if let Some(clear) = clear.filter(|_| !options.disabled) {
        let SearchClearButton {
            id,
            aria_label,
            on_click,
        } = clear;
        row = row.child(
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(16.0))
                .h(px(16.0))
                .cursor_pointer()
                .role(Role::Button)
                .aria_label(aria_label)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |event, window, app| on_click(event, window, app))
                .rounded_full()
                .bg(hsla(colors.input, 1.0))
                .hover(move |style| style.bg(hsla(colors.accent, 0.8)))
                .child(icon(X, hsla(colors.muted_foreground, 1.0), 10.0)),
        );
    }

    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokens::palette::DARK;
    use gpui_kit::{AppContext as _, Bounds, Modifiers, Pixels, Render, TestAppContext};
    use std::cell::Cell;
    use std::rc::Rc;

    struct HeightProbe {
        state: Entity<InputState>,
        height: f32,
        field_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for HeightProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let field_box = self.field_box.clone();
            let options = SearchInputOptions {
                height: self.height,
                input_id: Some("search-input-field"),
                ..SearchInputOptions::new(DARK)
            };
            div().w(px(300.0)).child(
                div()
                    .on_children_prepainted(move |children, _, _| {
                        field_box.set(children.first().copied());
                    })
                    .child(search_input(&self.state, options, None)),
            )
        }
    }

    #[gpui_kit::test]
    fn renders_with_input_id_and_expected_height(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for height in [30.0, 32.0] {
            let field_box = Rc::new(Cell::new(None));
            let (probe, visual) = cx.add_window_view({
                let field_box = field_box.clone();
                move |window, cx| HeightProbe {
                    state: cx.new(|cx| InputState::new(window, cx)),
                    height,
                    field_box,
                }
            });
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let bounds = field_box.get().expect("search field bounds");
            assert!(
                (f32::from(bounds.size.height) - height).abs() <= 0.5,
                "field height {} should match configured {height}",
                f32::from(bounds.size.height)
            );
            assert!(
                visual.debug_bounds("search-input-field").is_some(),
                "the input wrapper carries the configured id"
            );
            let _ = probe;
            visual.update(|window, _| window.remove_window());
        }
    }

    struct ClearProbe {
        state: Entity<InputState>,
        show_clear: bool,
        disabled: bool,
        clicks: Rc<Cell<usize>>,
    }

    impl Render for ClearProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let clicks = self.clicks.clone();
            let clear = self.show_clear.then(|| SearchClearButton {
                id: "search-clear-button",
                aria_label: "Clear".into(),
                on_click: Box::new(move |_, _, _| clicks.set(clicks.get() + 1)),
            });
            let options = SearchInputOptions {
                disabled: self.disabled,
                ..SearchInputOptions::new(DARK)
            };
            div()
                .w(px(300.0))
                .child(search_input(&self.state, options, clear))
        }
    }

    #[gpui_kit::test]
    fn clear_button_renders_only_when_provided_and_runs_callback(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let clicks = Rc::new(Cell::new(0));
        let (probe, visual) = cx.add_window_view({
            let clicks = clicks.clone();
            move |window, cx| ClearProbe {
                state: cx.new(|cx| InputState::new(window, cx)),
                show_clear: false,
                disabled: false,
                clicks,
            }
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            visual.debug_bounds("search-clear-button").is_none(),
            "no clear button is drawn without a callback"
        );

        visual.update(|_, cx| {
            probe.update(cx, |probe, cx| {
                probe.show_clear = true;
                cx.notify();
            });
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual
            .debug_bounds("search-clear-button")
            .expect("clear button is drawn");
        visual.simulate_click(bounds.center(), Modifiers::default());
        visual.read(|_| assert_eq!(clicks.get(), 1, "clear callback ran once"));
    }

    #[gpui_kit::test]
    fn disabled_search_field_suppresses_the_clear_button(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let clicks = Rc::new(Cell::new(0));
        let (_probe, visual) = cx.add_window_view({
            let clicks = clicks.clone();
            move |window, cx| ClearProbe {
                state: cx.new(|cx| InputState::new(window, cx)),
                show_clear: true,
                disabled: true,
                clicks,
            }
        });
        visual.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            visual.debug_bounds("search-clear-button").is_none(),
            "a disabled field does not draw the clear button"
        );
    }
}
