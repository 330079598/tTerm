use super::*;
use crate::components::button::{ButtonSize, ButtonState, Variant, button};
use crate::tokens::palette::{DARK, LIGHT};
use gpui_kit::{
    AppContext as _, Bounds, IntoElement, Modifiers, Pixels, Render, TestAppContext, Window,
};
use std::cell::Cell;
use std::rc::Rc;

struct Probe {
    dark: Entity<InputState>,
    light: Entity<InputState>,
}

impl Render for Probe {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut gpui_kit::Context<Self>,
    ) -> impl IntoElement {
        gpui_kit::div()
            .child(input(
                &self.dark,
                InputOptions {
                    theme: Some(DARK),
                    ..InputOptions::default()
                },
            ))
            .child(input(
                &self.light,
                InputOptions {
                    theme: Some(LIGHT),
                    ..InputOptions::default()
                },
            ))
            .child(button(
                "theme-isolation-button",
                "button",
                Variant::Default,
                ButtonSize::Default,
                ButtonState::default(),
                DARK,
            ))
    }
}

#[gpui_kit::test]
fn simulated_keystrokes_update_the_editable_state(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let state = cx.new(|cx| InputState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        let dark = state;
        let light = cx.new(|cx| InputState::new(window, cx));
        Probe { dark, light }
    });
    cx.simulate_input("hello");
    let value = cx.read(|cx| view.read(cx).dark.read(cx).value());
    assert_eq!(value.as_ref(), "hello");
}

#[test]
fn a_glass_card_keeps_the_field_fill_translucent() {
    assert_eq!(field_fill(DARK).a, 1.0);
    let dark_glass = field_fill(DARK.with_card_alpha(0.4));
    assert!(dark_glass.a > 0.0 && dark_glass.a < 1.0);
    let light_glass = field_fill(LIGHT.with_card_alpha(0.4));
    assert!(light_glass.a > 0.0 && light_glass.a < 1.0);
}

#[test]
fn a_composed_field_keeps_the_page_backdrop_in_light_mode() {
    assert_eq!(
        field_fill(LIGHT),
        hsla(LIGHT.colors.background, 1.0),
        "the light Input is bg-transparent, so the page background shows through"
    );
    assert_ne!(
        field_fill(DARK),
        hsla(DARK.colors.background, 1.0),
        "the dark Input adds bg-input/30 like the production stylesheet"
    );
}

#[gpui_kit::test]
fn rendering_local_themes_does_not_mutate_global_theme(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let before = cx.read(|cx| {
        serde_json::to_string(gpui_kit::component::theme::Theme::global(cx))
            .expect("global theme serializes")
    });
    let (view, visual) = cx.add_window_view(|window, cx| {
        let dark = cx.new(|cx| InputState::new(window, cx));
        let light = cx.new(|cx| InputState::new(window, cx));
        Probe { dark, light }
    });
    visual.update(|window, cx| {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        let probe = view.read(cx);
        let mut dark = input(
            &probe.dark,
            InputOptions {
                theme: Some(DARK),
                ..InputOptions::default()
            },
        );
        let mut dark_style = dark.style().clone();
        let mut light = input(
            &probe.light,
            InputOptions {
                theme: Some(LIGHT),
                ..InputOptions::default()
            },
        );
        assert_ne!(dark_style.text_style(), light.style().text_style());
        assert_eq!(dark_style, dark.style().clone());
    });
    let after = visual.read(|cx| {
        serde_json::to_string(gpui_kit::component::theme::Theme::global(cx))
            .expect("global theme serializes")
    });
    assert_eq!(before, after);
}

#[gpui_kit::test]
fn single_line_text_is_vertically_centered_and_not_double_padded(cx: &mut TestAppContext) {
    struct GeometryProbe {
        regular: Entity<InputState>,
        compact: Entity<InputState>,
        regular_box: Rc<Cell<Option<Bounds<Pixels>>>>,
        compact_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for GeometryProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let regular_box = self.regular_box.clone();
            let compact_box = self.compact_box.clone();
            div()
                .w(px(300.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .on_children_prepainted(move |children, _, _| {
                            regular_box.set(children.first().copied());
                        })
                        .child(input(
                            &self.regular,
                            InputOptions {
                                theme: Some(DARK),
                                ..InputOptions::default()
                            },
                        )),
                )
                .child(
                    div()
                        .on_children_prepainted(move |children, _, _| {
                            compact_box.set(children.first().copied());
                        })
                        .child(input(
                            &self.compact,
                            InputOptions {
                                theme: Some(DARK),
                                height: 28.0,
                                size: Size::Small,
                                ..InputOptions::default()
                            },
                        )),
                )
        }
    }

    cx.update(gpui_kit::init);
    let regular_box = Rc::new(Cell::new(None));
    let compact_box = Rc::new(Cell::new(None));
    let (view, visual) = cx.add_window_view({
        let regular_box = regular_box.clone();
        let compact_box = compact_box.clone();
        move |window, cx| GeometryProbe {
            regular: cx.new(|cx| InputState::new(window, cx).default_value("Production")),
            compact: cx.new(|cx| InputState::new(window, cx).default_value("search")),
            regular_box,
            compact_box,
        }
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));

    let (regular_text, compact_text) = visual.read(|cx| {
        let probe = view.read(cx);
        (
            probe.regular.read(cx).text_bounds().expect("regular text"),
            probe.compact.read(cx).text_bounds().expect("compact text"),
        )
    });
    for (label, field, text) in [
        (
            "regular",
            regular_box.get().expect("regular box"),
            regular_text,
        ),
        (
            "compact",
            compact_box.get().expect("compact box"),
            compact_text,
        ),
    ] {
        let field_center = f32::from(field.center().y);
        let text_center = f32::from(text.center().y);
        assert!(
            (text_center - field_center).abs() <= 0.5,
            "{label} input text center ({text_center}) should match field center ({field_center})"
        );
        assert!(
            text.top() >= field.top() && text.bottom() <= field.bottom(),
            "{label} input text ({text:?}) must stay inside field ({field:?})"
        );
        let expected_left = f32::from(field.left()) + 1.0 + PADDING_X;
        let actual_left = f32::from(text.left());
        assert!(
            (actual_left - expected_left).abs() <= 0.5,
            "{label} input text left ({actual_left}) should start at border + PADDING_X ({expected_left})"
        );
    }
}

#[gpui_kit::test]
fn focused_input_resolves_a_two_pixel_centered_caret(cx: &mut TestAppContext) {
    struct FocusProbe {
        state: Entity<InputState>,
        field_box: Rc<Cell<Option<Bounds<Pixels>>>>,
    }

    impl Render for FocusProbe {
        fn render(
            &mut self,
            _window: &mut Window,
            _cx: &mut gpui_kit::Context<Self>,
        ) -> impl IntoElement {
            let field_box = self.field_box.clone();
            div().w(px(240.0)).child(
                div()
                    .on_children_prepainted(move |children, _, _| {
                        field_box.set(children.first().copied());
                    })
                    .child(input(
                        &self.state,
                        InputOptions {
                            theme: Some(DARK),
                            ..InputOptions::default()
                        },
                    )),
            )
        }
    }

    cx.update(gpui_kit::init);
    let field_box = Rc::new(Cell::new(None));
    let (view, visual) = cx.add_window_view({
        let field_box = field_box.clone();
        move |window, cx| {
            let state = cx.new(|cx| InputState::new(window, cx).default_value("host"));
            state.update(cx, |state, cx| state.focus(window, cx));
            FocusProbe { state, field_box }
        }
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));

    let (field, caret_bounds) = visual.read(|cx| {
        let state = view.read(cx).state.read(cx);
        (
            field_box.get().expect("field box"),
            caret::resolve_caret_bounds(state, 2.0).expect("focused caret bounds"),
        )
    });
    assert_eq!(f32::from(caret_bounds.size.width), caret::CARET_WIDTH);
    assert!(
        (f32::from(caret_bounds.center().y) - f32::from(field.center().y)).abs() <= 0.5,
        "caret center ({:?}) should match field center ({:?})",
        caret_bounds.center().y,
        field.center().y
    );
    assert!(
        caret_bounds.top() >= field.top() && caret_bounds.bottom() <= field.bottom(),
        "caret ({caret_bounds:?}) must stay inside field ({field:?})"
    );
    visual.update(|window, _| window.remove_window());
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
        let clear = self.show_clear.then(|| InputClearButton {
            id: "input-clear-button",
            aria_label: "Clear".into(),
            on_click: Box::new(move |_, _, _| clicks.set(clicks.get() + 1)),
        });
        let options = InputOptions {
            disabled: self.disabled,
            theme: Some(DARK),
            ..InputOptions::default()
        };
        div()
            .w(px(300.0))
            .child(input_with_clear(&self.state, options, clear))
    }
}

#[gpui_kit::test]
fn input_clear_button_is_absent_when_none_is_passed(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let clicks = Rc::new(Cell::new(0));
    let (_probe, visual) = cx.add_window_view({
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
        visual.debug_bounds("input-clear-button").is_none(),
        "no clear button is drawn without a callback"
    );
}

#[gpui_kit::test]
fn input_clear_button_renders_and_runs_callback(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let clicks = Rc::new(Cell::new(0));
    let (_probe, visual) = cx.add_window_view({
        let clicks = clicks.clone();
        move |window, cx| ClearProbe {
            state: cx.new(|cx| InputState::new(window, cx)),
            show_clear: true,
            disabled: false,
            clicks,
        }
    });
    visual.update(|window, cx| window.draw(cx).clear(cx));
    let bounds = visual
        .debug_bounds("input-clear-button")
        .expect("clear button is drawn");
    visual.simulate_click(bounds.center(), Modifiers::default());
    visual.read(|_| assert_eq!(clicks.get(), 1, "clear callback ran once"));
}

#[gpui_kit::test]
fn disabled_input_suppresses_the_clear_button(cx: &mut TestAppContext) {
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
        visual.debug_bounds("input-clear-button").is_none(),
        "a disabled field does not draw the clear button"
    );
}
